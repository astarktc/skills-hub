use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::environment::HostRoots;
use serde::Serialize;
use specta::Type;

use super::artifact_removal::{recorded_artifacts, RowRef};
use super::content_identity::{self, Source};
use super::errors::{DestinationRefusal, SignalError};
use super::manifest::{find_skill_md, parse_skill_md};
use super::removal_fence::EntryId;
use super::skill_discovery::InvalidManifestReason;
use super::skill_files::is_ignored;
use super::skill_store::SkillStore;
use super::tool_adapters::{
    catalog_rows, is_installed_in, scan_tool_dir, skills_dir_in, DetectedSkill, ToolAdapter,
};

#[derive(Clone, Debug, Serialize, Type)]
pub struct OnboardingVariant {
    /// The harness it was found for: the first one scanned, in registry order.
    pub tool: String,
    /// The other scanned harnesses whose folder it is in too (several deploy to
    /// `~/.agents/skills`, or a folder is a link to another's): one copy, one variant.
    pub also_in: Vec<String>,
    pub name: String,
    pub path: PathBuf,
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

impl OnboardingVariant {
    /// Every scanned harness whose folder holds it.
    pub(crate) fn tools(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.tool).chain(&self.also_in)
    }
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
    /// Copies across every group: one per folder on disk, however many scanned
    /// Tools it is found for (`total_tools_scanned` counts those).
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

/// Every place a live Deployment records, global or a project's (a project's folder can
/// be a global one too: the home folder registered as a project): what is there is the
/// app's, never an original. By the recorded path, and by the entry there, each read
/// once: an alias spells it another way.
#[derive(Debug, Default)]
pub(crate) struct RecordedDeployments(Vec<Recorded>);

#[derive(Debug)]
struct Recorded {
    path: PathBuf,
    id: Option<EntryId>,
    skill_id: String,
    in_project: bool,
}

impl RecordedDeployments {
    pub(crate) fn read(store: &SkillStore, roots: &HostRoots) -> Result<Self> {
        let mut recorded = Vec::new();
        for artifact in recorded_artifacts(store, roots)? {
            // One that cannot be read is still known by its path.
            let id = EntryId::of(&artifact.path).ok().flatten();
            recorded.extend(artifact.rows.iter().map(|row| {
                let (skill_id, in_project) = match row {
                    RowRef::GlobalTarget { skill_id, .. } => (skill_id, false),
                    RowRef::Assignment { skill_id, .. } => (skill_id, true),
                };
                Recorded {
                    path: artifact.path.clone(),
                    id,
                    skill_id: skill_id.clone(),
                    in_project,
                }
            }));
        }
        Ok(Self(recorded))
    }

    /// Those at `path`. An entry that cannot be read may be any of them.
    fn at<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a Recorded> {
        let there = EntryId::of(path);
        self.0.iter().filter(move |recorded| {
            recorded.path == path
                || match &there {
                    Ok(id) => id.is_some() && recorded.id == *id,
                    Err(_) => true,
                }
        })
    }

    /// Whether one of them is at `path`.
    fn hold(&self, path: &Path) -> bool {
        self.at(path).next().is_some()
    }

    /// Why an import of `skill_id` leaves `path` alone: a project's Deployment is there,
    /// or another skill's global one. (Its own global one is the deploy's to settle.)
    pub(crate) fn refusal(&self, path: &Path, skill_id: &str) -> Option<SignalError> {
        let recorded = self
            .at(path)
            .filter(|recorded| recorded.in_project || recorded.skill_id != skill_id)
            .max_by_key(|recorded| recorded.in_project)?;
        Some(SignalError::DestinationRefused {
            path: path.to_string_lossy().into_owned(),
            resolved: recorded.path.to_string_lossy().into_owned(),
            reason: if recorded.in_project {
                DestinationRefusal::ProjectDeployment
            } else {
                DestinationRefusal::RecordedDeployment
            },
            relative_source_of: None,
        })
    }
}

/// Scan the Tools in `scope` under `roots` for unmanaged skills, excluding
/// anything already living in (or linked into) `central_dir` and what a live
/// Deployment records.
pub fn build_onboarding_plan(
    roots: &HostRoots,
    central_dir: &Path,
    store: &SkillStore,
    scope: &OnboardingScanScope,
) -> Result<OnboardingPlan> {
    let managed_names = managed_names(store)?;
    let mut plan = build_onboarding_plan_in_home(
        roots,
        scope,
        Some(central_dir),
        &RecordedDeployments::read(store, roots)?,
        &managed_names,
    )?;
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

/// What a scan met so far, each physical entry once: where it is in the list kept of
/// them. One that cannot be identified is known by its path.
#[derive(Default)]
struct Met {
    by_id: HashMap<EntryId, usize>,
    by_path: HashMap<PathBuf, usize>,
}

impl Met {
    /// Where the entry at `path` is in the list, when it was met before; `next`, where
    /// it is about to be added, is remembered for it otherwise.
    fn before(&mut self, path: &Path, next: usize) -> Option<usize> {
        let seen = match EntryId::of(path) {
            Ok(Some(id)) => self.by_id.entry(id).or_insert(next),
            _ => self.by_path.entry(path.to_path_buf()).or_insert(next),
        };
        (*seen != next).then_some(*seen)
    }
}

fn build_onboarding_plan_in_home(
    roots: &HostRoots,
    scope: &OnboardingScanScope,
    exclude_root: Option<&Path>,
    deployed: &RecordedDeployments,
    managed_names: &HashMap<String, String>,
) -> Result<OnboardingPlan> {
    // The registry rows (shadow-aware in tests, like every catalog).
    let adapters: Vec<&'static ToolAdapter> = catalog_rows().collect();
    // Each copy once, with every other scanned Tool it is found for.
    let mut all_detected: Vec<(DetectedSkill, Vec<String>)> = Vec::new();
    let mut met = Met::default();
    let mut invalid: Vec<OnboardingInvalidEntry> = Vec::new();
    let mut met_invalid = Met::default();
    let mut scanned = 0usize;
    // The same exclusions for both: a path the app owns is never reported, valid or not.
    let unmanaged =
        |skill: &DetectedSkill| !deployed.hold(&skill.path) && is_unmanaged(skill, exclude_root);

    for adapter in adapters {
        if !scope.includes(roots, adapter) {
            continue;
        }
        scanned += 1;
        let scan = scan_tool_dir(adapter, &skills_dir_in(roots, adapter))?;
        for skill in scan.skills.into_iter().filter(unmanaged) {
            match met.before(&skill.path, all_detected.len()) {
                Some(index) => all_detected[index].1.push(adapter.key().to_string()),
                None => all_detected.push((skill, Vec::new())),
            }
        }
        for dir in scan.invalid.into_iter().filter(|dir| unmanaged(&dir.entry)) {
            if met_invalid.before(&dir.entry.path, invalid.len()).is_none() {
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
    for (skill, also_in) in all_detected.iter() {
        let fingerprint = content_identity::read(Source::Directory(&skill.path));
        let entry = grouped.entry(skill.name.clone()).or_default();
        entry.push(OnboardingVariant {
            tool: skill.tool.as_key().to_string(),
            also_in: also_in.clone(),
            name: skill.name.clone(),
            path: skill.path.clone(),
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

/// Not inside (or linked into) the central repo.
fn is_unmanaged(skill: &DetectedSkill, exclude_root: Option<&Path>) -> bool {
    let Some(exclude_root) = exclude_root else {
        return true;
    };
    !is_under(&skill.path, exclude_root)
        && !skill
            .link_target
            .as_ref()
            .is_some_and(|target| is_under(target, exclude_root))
}

fn is_under(path: &Path, base: &Path) -> bool {
    path.starts_with(base)
}

#[cfg(test)]
#[path = "tests/onboarding.rs"]
mod tests;
