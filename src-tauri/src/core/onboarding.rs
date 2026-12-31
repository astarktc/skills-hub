use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::artifact_removal::recorded_target_paths;
use super::environment::HostRoots;
use serde::Serialize;
use specta::Type;

use super::content_identity::{self, Source};
use super::manifest::{find_skill_md, parse_skill_md};
use super::removal_fence::{EntryId, Place};
use super::skill_discovery::InvalidManifestReason;
use super::skill_files::is_ignored;
use super::skill_store::SkillStore;
use super::tool_adapters::{
    catalog_rows, former_skills_dirs_in, is_installed_in, scan_tool_dir, skills_dir_in,
    DetectedSkill, ToolAdapter,
};

#[derive(Clone, Debug, Serialize, Type)]
pub struct OnboardingVariant {
    pub tool: String,
    pub name: String,
    pub path: PathBuf,
    /// The copy is in a folder `tool` was deployed to before a correction
    /// (`ToolAdapter::former_skills_dirs`), not the one it is now: a deploy
    /// never lands on this copy, and an import leaves it there.
    pub former_dir: bool,
    pub fingerprint: Option<String>,
    pub is_link: bool,
    pub link_target: Option<PathBuf>,
    /// The copy's `SKILL.md` `description`, so the review can tell two copies
    /// of a conflict apart before the operator chooses one.
    pub description: Option<String>,
    /// The newest modification time among the copy's files (ms since the
    /// epoch); `None` when the filesystem cannot say.
    pub modified_at: Option<i64>,
    /// Managed-name groups only: whether this copy is byte-identical to the
    /// Managed skill holding the name (the content identity rule — the
    /// copy's fingerprint against the skill's stored identity). `None` when
    /// the name is not managed or either identity is unknown.
    pub same_as_managed: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct OnboardingGroup {
    pub name: String,
    pub variants: Vec<OnboardingVariant>,
    pub has_conflict: bool,
    /// A Managed skill already carries this name: importing the group would
    /// collide. The review offers "Replace this Tool's copy with the managed
    /// skill" (the selection's `replace`) or "Leave" instead of an import.
    pub name_is_managed: bool,
    /// The Managed skill holding the name; `Some` exactly when
    /// `name_is_managed`.
    pub managed_skill_id: Option<String>,
}

/// A directory in a scanned Tool's skills dir that is not an importable
/// skill: listed so the review can show it disabled, with the reason.
#[derive(Clone, Debug, Serialize, Type)]
pub struct OnboardingInvalidEntry {
    pub tool: String,
    pub name: String,
    pub path: PathBuf,
    pub reason: InvalidManifestReason,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct OnboardingPlan {
    pub total_tools_scanned: usize,
    /// Name-groups ("skills") in `groups`.
    pub group_count: usize,
    /// Copies across every group: one per (Tool, directory) variant.
    pub copy_count: usize,
    /// Sorted by name.
    pub groups: Vec<OnboardingGroup>,
    /// Directories the `SKILL.md` gate refused, in scan order; never part of
    /// a group and never importable.
    pub invalid: Vec<OnboardingInvalidEntry>,
}

/// Which Tools the onboarding scan visits. Resolved at the command seam
/// from the "only scan selected tools" setting and the global selection;
/// core applies it and reports the scope's size as `total_tools_scanned`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OnboardingScanScope {
    /// Every detected Tool (the setting is off, or on with no saved selection).
    #[default]
    Installed,
    /// Exactly these registry keys, detected or not: an absent skills dir
    /// simply scans to nothing, and the selection is the operator's word.
    Selected(Vec<String>),
}

impl OnboardingScanScope {
    fn includes(&self, roots: &HostRoots, adapter: &ToolAdapter) -> bool {
        match self {
            OnboardingScanScope::Installed => is_installed_in(roots, adapter),
            OnboardingScanScope::Selected(keys) => keys.iter().any(|k| k == adapter.key()),
        }
    }
}

/// Scan the Tools in `scope` under `roots` for unmanaged skills, each in its
/// skills dir and its former ones, excluding what is ours ([`Ours`]).
pub fn build_onboarding_plan(
    roots: &HostRoots,
    central_dir: &Path,
    store: &SkillStore,
    scope: &OnboardingScanScope,
) -> Result<OnboardingPlan> {
    let ours = Ours::read(store, roots, central_dir)?;
    let managed_names = managed_names(store)?;
    let mut plan = build_onboarding_plan_in_home(roots, scope, &ours, &managed_names)?;
    compare_with_managed(store, &mut plan.groups);
    Ok(plan)
}

/// A managed-name group's copies against the Managed skill: one stored
/// identity read per skill, compared with each copy's fingerprint (never a
/// second hash of the copy).
fn compare_with_managed(store: &SkillStore, groups: &mut [OnboardingGroup]) {
    for group in groups.iter_mut() {
        let Some(skill_id) = group.managed_skill_id.as_deref() else {
            continue;
        };
        let managed = content_identity::read(Source::Managed { store, skill_id });
        for variant in group.variants.iter_mut() {
            variant.same_as_managed = match (&managed, &variant.fingerprint) {
                (Some(managed), Some(copy)) => Some(managed == copy),
                _ => None,
            };
        }
    }
}

/// The newest modification time among a copy's files (ignored names and
/// internal symlinks excluded, as content identity excludes them), else the
/// directory's own.
fn newest_modified(dir: &Path) -> Option<i64> {
    let millis = |meta: std::fs::Metadata| {
        meta.modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|since| since.as_millis() as i64)
    };
    let files = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !is_ignored(entry))
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| entry.metadata().ok().and_then(millis))
        .max();
    files.or_else(|| std::fs::metadata(dir).ok().and_then(millis))
}

/// Every name a Managed skill holds → its id: the record's name and its
/// central directory's name (the one finalize's collision check reads).
fn managed_names(store: &SkillStore) -> Result<HashMap<String, String>> {
    let mut names = HashMap::new();
    for skill in store.list_skills()? {
        if let Some(dir_name) = Path::new(&skill.central_path).file_name() {
            names
                .entry(dir_name.to_string_lossy().into_owned())
                .or_insert_with(|| skill.id.clone());
        }
        names.insert(skill.name.clone(), skill.id.clone());
    }
    Ok(names)
}

fn build_onboarding_plan_in_home(
    roots: &HostRoots,
    scope: &OnboardingScanScope,
    ours: &Ours,
    managed_names: &HashMap<String, String>,
) -> Result<OnboardingPlan> {
    // The registry rows (shadow-aware in tests, like every catalog).
    let adapters: Vec<&'static ToolAdapter> = catalog_rows()
        .filter(|adapter| scope.includes(roots, adapter))
        .collect();
    let scanned = adapters.len();
    let current = adapters
        .iter()
        .map(|adapter| (*adapter, skills_dir_in(roots, adapter), false));
    let former = adapters.iter().flat_map(|adapter| {
        former_skills_dirs_in(roots, adapter)
            .into_iter()
            .map(|dir| (*adapter, dir, true))
    });
    let mut all_detected: Vec<(DetectedSkill, bool)> = Vec::new();
    let mut invalid: Vec<OnboardingInvalidEntry> = Vec::new();
    // Every scanned harness's own folder first: an entry in a former dir that
    // was seen there (another harness deploys to the folder now, as Amp to
    // Kimi's old one, or the old folder is an alias of the new) is that
    // folder's, never listed again as the one that left.
    let mut seen: HashSet<EntryId> = HashSet::new();
    for (adapter, dir, former_dir) in current.chain(former) {
        let scan = scan_tool_dir(adapter, &dir)?;
        // Each entry's identity is read once, for both questions.
        let mut lists = |path: &Path| {
            let id = EntryId::of(path);
            let new = match &id {
                Ok(Some(id)) => seen.insert(*id) || !former_dir,
                _ => true,
            };
            new && ours.admits(path, &id)
        };
        // The same exclusions for both: a path the app owns is never
        // reported, valid or not.
        for skill in scan.skills {
            if lists(&skill.path) {
                all_detected.push((skill, former_dir));
            }
        }
        for dir in scan.invalid {
            if lists(&dir.entry.path) {
                invalid.push(OnboardingInvalidEntry {
                    tool: dir.entry.tool.as_key().to_string(),
                    name: dir.entry.name,
                    path: dir.entry.path,
                    reason: dir.reason,
                });
            }
        }
    }

    let mut grouped: HashMap<String, Vec<OnboardingVariant>> = HashMap::new();
    for (skill, former_dir) in all_detected.iter() {
        let fingerprint = content_identity::read(Source::Directory(&skill.path));
        let entry = grouped.entry(skill.name.clone()).or_default();
        entry.push(OnboardingVariant {
            tool: skill.tool.as_key().to_string(),
            name: skill.name.clone(),
            path: skill.path.clone(),
            former_dir: *former_dir,
            fingerprint,
            is_link: skill.is_link,
            link_target: skill.link_target.clone(),
            description: find_skill_md(&skill.path)
                .and_then(|md| parse_skill_md(&md))
                .and_then(|(_, description)| description),
            modified_at: newest_modified(&skill.path),
            same_as_managed: None,
        });
    }

    let mut groups: Vec<OnboardingGroup> = grouped
        .into_iter()
        .map(|(name, variants)| {
            let mut uniq = variants
                .iter()
                .filter_map(|v| v.fingerprint.as_ref())
                .collect::<std::collections::HashSet<_>>()
                .len();
            if uniq == 0 {
                uniq = 1;
            }
            let managed_skill_id = managed_names.get(&name).cloned();
            OnboardingGroup {
                name,
                has_conflict: uniq > 1,
                variants,
                name_is_managed: managed_skill_id.is_some(),
                managed_skill_id,
            }
        })
        .collect();
    groups.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(OnboardingPlan {
        total_tools_scanned: scanned,
        group_count: groups.len(),
        copy_count: all_detected.len(),
        groups,
        invalid,
    })
}

/// What the scan leaves out because the app put it there: the Library, and
/// every link into it, by **physical identity** (where an entry resolves,
/// never how its path or its link text is spelled); and every place a
/// Deployment of either scope is recorded at ([`Recorded`]), whichever key its
/// row carries — one the redeploy has not moved out of a former dir included. A
/// recorded place stays out even when something else occupies it now: that
/// folder is the overwrite ask's question, not an original to import. A row that
/// never materialised (a pair marker, a "Keep existing" decline) records
/// nothing, so a folder there is listed.
#[derive(Debug, Default)]
struct Ours {
    /// The configured Library folder and every recorded copy (one a split
    /// library keeps elsewhere).
    library: Vec<Place>,
    recorded: Recorded,
}

impl Ours {
    fn read(store: &SkillStore, roots: &HostRoots, central_dir: &Path) -> Result<Self> {
        let mut copies = vec![central_dir.to_path_buf()];
        for skill in store.list_skills()? {
            copies.push(PathBuf::from(skill.central_path));
        }
        Ok(Self {
            library: copies
                .iter()
                .filter(|copy| copy.is_absolute())
                .map(|copy| Place::of(copy))
                .collect::<Result<_>>()?,
            recorded: Recorded::from_readings(
                recorded_target_paths(store, roots)?
                    .into_iter()
                    .map(|path| (EntryId::of(&path), path)),
            ),
        })
    }

    /// Whether the entry at `path`, whose identity read `id`, may be listed.
    fn admits(&self, path: &Path, id: &std::io::Result<Option<EntryId>>) -> bool {
        let in_library = Place::of(path)
            .ok()
            .map(|place| self.library.iter().any(|copy| place.within(copy)));
        let admitted = self.recorded.admits(path, id, in_library);
        if id.is_err() || in_library.is_none() {
            log::warn!("[onboarding] cannot place {path:?}; not listed");
        }
        admitted
    }
}

/// Every place a Deployment is recorded at, as reading each once answered.
#[derive(Debug, Default)]
struct Recorded {
    paths: HashSet<PathBuf>,
    ids: HashSet<EntryId>,
    /// The names of those that could not be read: what they are is unknown.
    unread: HashSet<std::ffi::OsString>,
}

impl Recorded {
    fn from_readings(
        readings: impl IntoIterator<Item = (std::io::Result<Option<EntryId>>, PathBuf)>,
    ) -> Self {
        let mut recorded = Self::default();
        for (id, path) in readings {
            match id {
                Ok(id) => recorded.ids.extend(id),
                Err(_) => recorded
                    .unread
                    .extend(path.file_name().map(|name| name.to_os_string())),
            }
            recorded.paths.insert(path);
        }
        recorded
    }

    /// Whether an entry may be an original to import, from what reading it
    /// answered: known not to be in the Library, nor a recorded Deployment. The
    /// recorded path is compared as spelled as well as by identity, so a
    /// reading that failed never lists the app's own; and an entry of the same
    /// name as a recorded place that could not be read may be that place by
    /// another spelling. Anything unknown is not listed: it could not be
    /// compared, taken over or removed either.
    fn admits(
        &self,
        path: &Path,
        id: &std::io::Result<Option<EntryId>>,
        in_library: Option<bool>,
    ) -> bool {
        let Ok(Some(id)) = id else {
            return false;
        };
        in_library == Some(false)
            && !self.paths.contains(path)
            && !self.ids.contains(id)
            && !path
                .file_name()
                .is_some_and(|name| self.unread.contains(name))
    }
}

#[cfg(test)]
#[path = "tests/onboarding.rs"]
mod tests;
