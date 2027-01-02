//! Placement: where and how a Deployment should live.
//!
//! One pure answer, per scope, over the registry (its rows, their read facts
//! and capabilities), the settings and the installed set. Nothing here reads
//! the store or the filesystem: the caller hands in the [`InstalledSet`]
//! (`tool_adapters::installed_set_in` detects it) and, at global scope, the
//! [`PlacementSettings`] (`settings::placement_settings` loads them), and every
//! write path asks here instead of re-deriving a folder from a harness.
//!
//! **Two questions, two doors.** They have different answers once the
//! shared-folder preference is on, and a caller that asks the wrong one loses or
//! duplicates a Deployment:
//!
//! - **Identity** — "which folder is this row in?": [`row_folder`], from the
//!   registry alone. What acts on a stored row asks this. (Where its artifact is,
//!   is the row's recorded path.) It is the harness's own folder ([`own_folder`])
//!   unless the registry has moved the harness into a folder others share since:
//!   its rows stayed behind ([`former_folder`]).
//! - **Policy** — "which folder should serve this harness?": a [`Placement`],
//!   built from the settings, read once per operation, and what is detected when
//!   it is taken ([`place`]; `settings::global_layout`). What
//!   decides where a new Deployment goes, or which row has to move, asks this,
//!   and only through the layout. The saved selection, which only names the folders,
//!   asks the rule itself ([`global_serving_folder`]).
//!
//! - A **Deployment folder** is one distinct skills dir at one scope. Its
//!   **folder key** is a registry entry key: `agents_skills` for `.agents`,
//!   `claude_code` for `.claude`, the harness's own key otherwise; a dir several
//!   entries share takes the virtual group entry that owns it, else the first
//!   entry in registry order ([`own_folder`]). Rows, the saved selection and the
//!   catalogs carry folder keys; the frontend never derives one from a path.
//! - **Which folder serves a harness** is the serving rule ([`serving_folder`],
//!   spec Q15/Q16): with the shared-folder preference on, a shared folder the
//!   harness reads by default; otherwise, and always in a project, its own.
//! - **Per folder** ([`place`]): its path, its deploy mode (today the registry
//!   capability) and who sees it — the detected harnesses it serves, the other
//!   detected harnesses that read it by default, the detected reader-only
//!   harnesses it serves, and every undetected member kept apart for the
//!   Harnesses pane.
//!
//! Stored rows are read through [`row_folder`] (a row describes the folder of
//! the dir it was written to) and one rule, [`is_folder_row`]: a row keyed by
//! its own folder key is a **folder row** (reachable through any installed
//! harness its folder serves or belongs to, [`Placement::row_reachable`]); a row
//! with any other key is a **legacy row**
//! and keeps 1.3.4's meaning in every mutation — its own harness's
//! installedness, Enable's lifecycle, project-tool removal — until the
//! redeploy converts it (ADR-0007). For display and counting only, the rows
//! of one folder are folded by [`fold_folder_rows`] / [`fold_status`] into
//! facts about the whole folder ([`FolderFacts`]), so rows written once per
//! shared-dir sibling before 1.4.0 (Amp and Kimi on `~/.config/agents/skills`)
//! read as one folder. Mutations never group rows: each acts on every stored
//! row by itself, with its own ownership and settlement.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use super::assignment_paths::{dir_in_1_3_6, dirs_in_1_3_6};
use super::environment::HostRoots;
use super::errors::SignalError;
use super::settings::{PlacementSettings, SharedFolder};
use super::skill_store::{
    ProjectSkillAssignmentRecord, SkillProjectDeploymentRecord, SkillTargetRecord,
};
use super::sync_status::{SyncMode, SyncStatus};
use super::tool_adapters::reads::{
    DuplicateBehaviour, ReadFacts, SharedRead, AGENTS_PROJECT_DIR, AGENTS_SKILLS,
    CLAUDE_PROJECT_DIR, CLAUDE_SKILLS,
};
use super::tool_adapters::{
    adapter_by_key, catalog_rows, current_key, deletable_skills_dirs_in, former_skills_dirs_in,
    is_retired_key, join_relative, project_skills_dir_in, reader_only_harnesses, skills_dir_in,
    RegistryPath, ToolAdapter, ToolId,
};

/// The two deployment scopes, without their roots (folder identity needs none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeKind {
    Global,
    Project,
}

/// A scope with the root its folder paths resolve under and the settings that
/// apply there.
#[derive(Clone, Copy, Debug)]
pub enum PlacementScope<'a> {
    /// Under the operator's host roots, by the global settings.
    Global {
        roots: &'a HostRoots,
        settings: &'a PlacementSettings,
    },
    /// Under one project's root folder. It takes no settings: a project deploys
    /// to each harness's own project folder whatever the global preference says,
    /// until ticket 15 gives projects settings of their own.
    Project(&'a Path),
}

impl PlacementScope<'_> {
    pub fn kind(&self) -> ScopeKind {
        match self {
            PlacementScope::Global { .. } => ScopeKind::Global,
            PlacementScope::Project(_) => ScopeKind::Project,
        }
    }
}

/// The detected registry entries and reader-only harnesses, by key — an input,
/// never probed here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstalledSet {
    keys: BTreeSet<String>,
}

impl InstalledSet {
    pub fn from_keys<I, S>(keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            keys: keys.into_iter().map(Into::into).collect(),
        }
    }

    /// Whether the harness `key` names is detected (a retired key's successor,
    /// `tool_adapters::current_key`).
    pub fn contains(&self, key: &str) -> bool {
        self.keys.contains(current_key(key))
    }
}

/// Whether what is recorded under `key` — a row, a journal entry, a project's
/// harness entry, a place in the saved selection — stays exactly as it is
/// because `key` is a **retired** harness's and the harness it became is not
/// detected: only the old install, if there is one, can be reading its old
/// folder, and it knows nothing of the new one. The one predicate of that rule;
/// every consumer of a retired key that would move, remove, rewrite or offer
/// anything asks here.
pub fn waits_for_successor(key: &str, installed: &InstalledSet) -> bool {
    is_retired_key(key) && !installed.contains(key)
}

/// How a folder is deployed into: a link into the Library (symlink, junction on
/// Windows, copy as the last fallback) or a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeployMode {
    Link,
    Copy,
}

impl DeployMode {
    /// The Sync mode a deploy in this mode tries first — what a row that never
    /// materialised records.
    pub fn first_attempt(self) -> SyncMode {
        match self {
            DeployMode::Link => SyncMode::Symlink,
            DeployMode::Copy => SyncMode::Copy,
        }
    }
}

/// One harness's answer: the folder that serves it, and its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessPlacement {
    pub key: &'static str,
    /// The folder serving it.
    pub folder_key: &'static str,
    pub path: PathBuf,
    /// Its own folder ([`own_folder`]): where its rows are until the redeploy
    /// moves them, when another folder serves it.
    pub own_key: &'static str,
    pub own_path: PathBuf,
    /// The folder its rows were left in when its own was corrected to one others
    /// share ([`former_folder`]), by key and path.
    pub former: Option<(&'static str, PathBuf)>,
}

impl HarnessPlacement {
    /// Whether the folder keyed `key` is, or was until a correction, its own: where
    /// a row of it may be.
    fn owns(&self, key: &str) -> bool {
        self.own_key == key
            || self
                .former
                .as_ref()
                .is_some_and(|(former, _)| *former == key)
    }
}

/// One Deployment folder at one scope, with everyone who sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeploymentFolder {
    pub key: &'static str,
    pub path: PathBuf,
    pub mode: DeployMode,
    /// Detected registry entries this folder serves, in registry order.
    pub served: Vec<&'static str>,
    /// Other detected entries and reader-only harnesses that read this folder
    /// by default while another folder serves them, in registry order: who sees what is
    /// deployed here, so none that loads no links where links are ([`loads_deployments`]).
    pub readers: Vec<&'static str>,
    /// Detected reader-only harnesses served through this folder.
    pub reader_only: Vec<&'static str>,
    /// Undetected entries and reader-only harnesses this folder serves (the
    /// Harnesses pane keeps them reachable; no other surface names them).
    pub undetected: Vec<&'static str>,
}

/// Placement's answer for one scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub scope: ScopeKind,
    /// Every registry entry the scope admits, in registry order.
    pub harnesses: Vec<HarnessPlacement>,
    /// Every folder serving at least one of them, in order of first use. A
    /// harness's own folder is not among them while it serves nobody.
    pub folders: Vec<DeploymentFolder>,
    /// The detected set it was computed over.
    installed: InstalledSet,
}

impl Placement {
    /// The folder serving `harness`, `None` for a key the scope does not admit.
    pub fn folder_of(&self, harness: &str) -> Option<&DeploymentFolder> {
        let harness = current_key(harness);
        let placed = self.harnesses.iter().find(|h| h.key == harness)?;
        self.folder(placed.folder_key)
    }

    pub fn folder(&self, key: &str) -> Option<&DeploymentFolder> {
        self.folders.iter().find(|folder| folder.key == key)
    }

    /// The detected set it was computed over.
    pub fn installed(&self) -> &InstalledSet {
        &self.installed
    }

    /// Where the folder keyed `key` is, whether it serves anyone or only is, or was,
    /// a harness's own; `None` for a key that is no folder of this scope.
    pub fn folder_path(&self, key: &str) -> Option<&Path> {
        self.harnesses.iter().find_map(|harness| {
            if harness.folder_key == key {
                return Some(harness.path.as_path());
            }
            if harness.own_key == key {
                return Some(harness.own_path.as_path());
            }
            let (former, path) = harness.former.as_ref()?;
            (*former == key).then_some(path.as_path())
        })
    }

    /// Whether the folder keyed `folder` is reachable on this machine: an
    /// installed harness is served by it, **or** it is an installed harness's own
    /// folder, now or before a correction. The second half is what reaches a row
    /// another folder should be serving by now: with the first alone no mutation
    /// would touch it and the redeploy would never move it. What a **folder row** is
    /// gated on.
    pub fn folder_reachable(&self, folder: &str) -> bool {
        self.harnesses.iter().any(|harness| {
            (harness.folder_key == folder || harness.owns(folder))
                && self.installed.contains(harness.key)
        })
    }

    /// Whether the stored row keyed `key` is reachable for a mutation: a folder
    /// row through its folder ([`Self::folder_reachable`]), a legacy row through
    /// its own harness — exactly as before rows were per folder. A global rule in
    /// use: a project deploys to its configured harnesses, detected or not, so
    /// nothing asks it at project scope.
    pub fn row_reachable(&self, key: &str) -> bool {
        if is_folder_row(self.scope, key) {
            self.folder_reachable(key)
        } else {
            self.installed.contains(key)
        }
    }

    /// The harnesses whose reachable rows belong in `folder` while they are in
    /// another one: served by it, with rows of their own elsewhere ([`row_folder`]).
    /// A Deployment recorded under one of these keys is one the redeploy moves into
    /// `folder`.
    pub fn arrivals(&self, folder: &str) -> Vec<&'static str> {
        self.harnesses
            .iter()
            .filter(|harness| harness.folder_key == folder)
            .filter(|harness| harness.own_key != folder || harness.former.is_some())
            .filter(|harness| self.row_reachable(harness.key))
            .map(|harness| harness.key)
            .collect()
    }
}

/// Placement for one scope: each harness → its folder, each folder → its path,
/// mode and who sees it.
pub fn place(scope: PlacementScope<'_>, installed: &InstalledSet) -> Placement {
    let kind = scope.kind();
    let rows = scope_rows(kind);
    let mut harnesses = Vec::new();
    let mut folders: Vec<DeploymentFolder> = Vec::new();
    let folder_at = |key: &'static str| {
        let path = adapter_by_key(key).and_then(|entry| folder_path(&scope, entry))?;
        Some((key, path))
    };
    for adapter in &rows {
        let Some((folder_key, path)) = serving_folder(&scope, adapter.key()).and_then(folder_at)
        else {
            continue;
        };
        let Some((own_key, own_path)) = own_folder(kind, adapter.key()).and_then(folder_at) else {
            continue;
        };
        harnesses.push(HarnessPlacement {
            key: adapter.key(),
            folder_key,
            path: path.clone(),
            own_key,
            own_path,
            former: match &scope {
                PlacementScope::Global { roots, .. } => {
                    former_folder(kind, adapter.key()).map(|(key, dir)| (key, dir.resolve(roots)))
                }
                PlacementScope::Project(_) => None,
            },
        });
        let index = match folders.iter().position(|f| f.key == folder_key) {
            Some(index) => index,
            None => {
                folders.push(DeploymentFolder {
                    key: folder_key,
                    path,
                    mode: folder_mode(kind, folder_key),
                    served: Vec::new(),
                    readers: Vec::new(),
                    reader_only: Vec::new(),
                    undetected: Vec::new(),
                });
                folders.len() - 1
            }
        };
        let folder = &mut folders[index];
        if installed.contains(adapter.key()) {
            folder.served.push(adapter.key());
        } else {
            folder.undetected.push(adapter.key());
        }
    }

    let readers = reader_only_harnesses();
    for reader in &readers {
        let group_entry = reader.group.entry_id().as_key();
        let Some(folder_key) = serving_folder(&scope, group_entry) else {
            continue;
        };
        if let Some(folder) = folders.iter_mut().find(|f| f.key == folder_key) {
            if installed.contains(reader.key) {
                folder.reader_only.push(reader.key);
            } else {
                folder.undetected.push(reader.key);
            }
        }
    }

    // Who reads a folder follows from each harness's read facts and its **own**
    // dir, whichever folder serves it, and from what is deployed there.
    for folder in &mut folders {
        let Some(entry) = adapter_by_key(folder.key) else {
            continue;
        };
        for adapter in &rows {
            if installed.contains(adapter.key())
                && serving_folder(&scope, adapter.key()) != Some(folder.key)
                && reads_folder(kind, &adapter.reads, entry, adapter)
                && loads_deployments(adapter.key(), folder.mode)
            {
                folder.readers.push(adapter.key());
            }
        }
        for reader in &readers {
            let group_entry = reader.group.entry_id().as_key();
            let Some(group) = adapter_by_key(group_entry) else {
                continue;
            };
            if installed.contains(reader.key)
                && serving_folder(&scope, group_entry) != Some(folder.key)
                && reads_folder(kind, &reader.reads, entry, group)
            {
                folder.readers.push(reader.key);
            }
        }
    }

    Placement {
        scope: kind,
        harnesses,
        folders,
        installed: installed.clone(),
    }
}

/// The serving rule (spec Q15/Q16): the folder that serves `harness` in `scope`.
/// `None` for a key the registry does not know, or a harness with no skills dir
/// at that scope.
///
/// With the shared-folder preference on, a harness is served by the shared folder
/// it reads **by default**: `.agents`, `.claude`, or the both-folders choice when
/// it reads both. A conditional, opt-in, absent or unknown read is not one
/// (`SharedRead::Yes` alone is), so with neither it keeps its own folder, as every
/// harness does with the preference off and in every project.
///
/// A copy-only harness (`supports_symlink: false`) is not served by a shared
/// folder that is deployed into as links, which it could not read: it keeps its
/// own folder (spec Q21).
///
/// Private: whoever deploys or moves reads the answer from a [`Placement`].
fn serving_folder(scope: &PlacementScope<'_>, harness: &str) -> Option<&'static str> {
    match scope {
        PlacementScope::Global { settings, .. } => global_serving_folder(settings, harness),
        PlacementScope::Project(_) => own_folder(ScopeKind::Project, harness),
    }
}

/// [`serving_folder`] at global scope, which depends on no root and no detection: what
/// the saved selection means (`core::settings`), read where no layout is taken.
pub(crate) fn global_serving_folder(
    settings: &PlacementSettings,
    harness: &str,
) -> Option<&'static str> {
    let own = own_folder(ScopeKind::Global, harness)?;
    if !settings.prefers_shared_folders() {
        return Some(own);
    }
    let adapter = adapter_by_key(harness)?;
    let reads = adapter.reads.global;
    let shared = match (
        reads.agents == SharedRead::Yes,
        reads.claude == SharedRead::Yes,
    ) {
        (true, true) => settings.both_folders(),
        (true, false) => SharedFolder::Agents,
        (false, true) => SharedFolder::Claude,
        (false, false) => return Some(own),
    };
    let shared = match shared {
        SharedFolder::Agents => ToolId::AgentsStandard.as_key(),
        SharedFolder::Claude => ToolId::ClaudeCode.as_key(),
    };
    let readable = loads_deployments(harness, folder_mode(ScopeKind::Global, shared));
    Some(if readable { shared } else { own })
}

/// Whether `harness` loads what is deployed in `mode` to a folder it reads: a copy-only
/// one (`supports_symlink: false`) loads no link out of its skills folders, and a link
/// is what is deployed there. About what the app plans to deploy: what else is in the
/// folder, or a copy a failed link fell back to, it reads like anyone
/// ([`readers_of_global_dir`]).
pub(crate) fn loads_deployments(harness: &str, mode: DeployMode) -> bool {
    mode == DeployMode::Copy || adapter_by_key(harness).is_none_or(|entry| entry.supports_symlink)
}

/// The folder key of `key`'s own skills dir at `scope` — the identity of the
/// folder a row keyed `key` was written to. `None` for an unknown key, or a
/// harness with no skills dir at that scope.
pub fn own_folder(scope: ScopeKind, key: &str) -> Option<&'static str> {
    let adapter = adapter_by_key(key)?;
    if scope == ScopeKind::Project && adapter.project_skills_dir.is_none() {
        return None;
    }
    if is_agents_dir(scope, adapter) {
        return Some(ToolId::AgentsStandard.as_key());
    }
    if is_claude_dir(scope, adapter) {
        return Some(ToolId::ClaudeCode.as_key());
    }
    let sharers = sharers_of(scope, adapter);
    sharers
        .iter()
        .find(|a| a.as_virtual_group().is_some())
        .or(sharers.first())
        .map(|a| a.key())
        .or(Some(adapter.key()))
}

/// Whether the global folder keyed `key` is one of the two shared ones the serving
/// rule gives harnesses whose folder it is not: where the operator may keep skills of
/// their own, and where a deploy can go for a harness that never had it there.
pub(crate) fn is_shared_folder(key: &str) -> bool {
    [ToolId::AgentsStandard, ToolId::ClaudeCode]
        .iter()
        .any(|shared| shared.as_key() == key)
}

/// The folder a stored row describes: [`own_folder`] of its key, or the key
/// itself when the registry does not know it (an unknown key stays tolerated
/// and stands for itself) or when the harness's rows were left in the folder it had
/// before ([`former_folder`]).
pub fn row_folder(scope: ScopeKind, key: &str) -> String {
    if let Some((former, _)) = former_folder(scope, key) {
        return former.to_string();
    }
    own_folder(scope, key)
        .map(str::to_string)
        .unwrap_or_else(|| key.to_string())
}

/// The folder a harness's global rows were left in when the registry corrected its
/// own to one other entries share (Codex: `~/.codex/skills`, now
/// `~/.agents/skills`), by its key, which is the harness's own. What is deployed to
/// the shared folder is recorded under **that** folder's key, so a row keyed by such
/// a harness can only be an older one, in the folder it was written to: reading it as
/// a row of the shared folder would let a deploy, a Disable or an Enable there act on
/// an artifact that is elsewhere. It waits for the redeploy like any row another
/// folder serves by now ([`Placement::arrivals`]).
///
/// `None` for a harness that is the one its folder is keyed by (a corrected Kilo row
/// is that folder's own row, at its old path), one that shared its folder when it
/// wrote its rows, and a retired key, which is no harness's.
fn former_folder(scope: ScopeKind, key: &str) -> Option<(&'static str, RegistryPath)> {
    if scope != ScopeKind::Global || is_retired_key(key) {
        return None;
    }
    let adapter = adapter_by_key(key)?;
    if own_folder(scope, key) == Some(adapter.key()) {
        return None;
    }
    let dir = adapter.former_skills_dirs.first()?;
    Some((adapter.key(), *dir))
}

/// The skills folders a global row keyed `key` may lie in — the only places
/// the app removes or replaces its folder (ADR-0007: "only inside a skills
/// folder it manages"): the current and former registry skills dirs of the
/// row's own harness and of the folder it describes ([`row_folder`]). A key
/// the registry no longer knows names no folder of its own, so its row may
/// lie in any registry skills dir (`tool_adapters::deletable_skills_dirs_in`,
/// the registry's deletion rule). The removal and replacement fences claim
/// these physically (`removal_fence::Claim::Within`).
pub fn managed_global_dirs(roots: &HostRoots, key: &str) -> Vec<PathBuf> {
    let folder = row_folder(ScopeKind::Global, key);
    let entries: Vec<&ToolAdapter> = [adapter_by_key(key), adapter_by_key(&folder)]
        .into_iter()
        .flatten()
        .collect();
    if entries.is_empty() {
        return deletable_skills_dirs_in(roots);
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    for entry in entries {
        for dir in
            std::iter::once(skills_dir_in(roots, entry)).chain(former_skills_dirs_in(roots, entry))
        {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

/// The skills folders an assignment row keyed `key` may lie in under
/// `project_root`: the project counterpart of [`managed_global_dirs`]. The
/// project skills dirs of the row's own harness and of the folder it describes,
/// as the registry has them now and as 1.3.6 had them
/// (`assignment_paths::dir_in_1_3_6`: a row records where its Deployment was
/// written, which a corrected dir no longer names). A key nothing knows names
/// no folder of its own, so its row may lie in any of them. The removal and
/// replacement fences claim these physically; which one a row's artifact is in
/// is the row's recorded path alone.
pub fn managed_project_dirs(project_root: &Path, key: &str) -> Vec<PathBuf> {
    let folder = row_folder(ScopeKind::Project, key);
    let dirs = under_project(
        project_root,
        project_dirs_of(key).chain(project_dirs_of(&folder)),
    );
    if dirs.is_empty() {
        return every_project_dir(project_root);
    }
    dirs
}

/// Every project skills folder under `project_root` the app deploys to, or
/// deployed to before a correction or a retirement: the claim of a row whose
/// key nothing knows ([`managed_project_dirs`]), and where Move Library folder
/// never puts the Library.
pub fn every_project_dir(project_root: &Path) -> Vec<PathBuf> {
    under_project(
        project_root,
        catalog_rows()
            .filter_map(|adapter| adapter.project_skills_dir)
            .chain(dirs_in_1_3_6()),
    )
}

/// `key`'s project skills dir now, and the one 1.3.6 deployed it into.
fn project_dirs_of(key: &str) -> impl Iterator<Item = &'static str> {
    let current = adapter_by_key(key).and_then(|entry| entry.project_skills_dir);
    [current, dir_in_1_3_6(key)].into_iter().flatten()
}

/// Project-relative dirs under `project_root`, each once, in order.
fn under_project(project_root: &Path, rels: impl Iterator<Item = &'static str>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in rels.map(|rel| join_relative(project_root, rel)) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The `INVALID_PATH` reason [`deployment_path`] refuses a name with.
pub(crate) const NOT_A_FOLDER_NAME: &str = "not_a_folder_name";

/// Whether `name` can name a Deployment's folder: exactly one normal path
/// component, spelled as itself — not empty, not `.` or `..`, not absolute or
/// drive-relative, and with no separator of any platform (`/`, `\`) or NUL.
/// The one skill-name rule: the Library applies it too, from install onward
/// (`install_finalize::library_path`, `unlocatable::unlocatable_state`).
pub(crate) fn is_folder_name(name: &str) -> bool {
    if name.contains(['/', '\\', '\0']) {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(only)), None) if only == OsStr::new(name)
    )
}

/// Where the skill (or project assignment) named `name` lives in the skills
/// folder `skills_dir`: the one place a name becomes a Deployment's path, so a
/// derived destination is always a direct child of the folder it was derived
/// in (ADR-0007: "only inside a skills folder it manages"). A name that is not
/// one folder name ([`is_folder_name`] — `../../Documents/alpha`, an absolute
/// path) is refused before anything touches the disk: the typed
/// `InvalidPath { reason: "not_a_folder_name" }`, whose `path` is the place
/// the name would have reached, joined lexically for the report only
/// ([`refused_place`]) — never a destination.
pub(crate) fn deployment_path(skills_dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    if is_folder_name(name) {
        return Ok(skills_dir.join(name));
    }
    anyhow::bail!(SignalError::InvalidPath {
        path: skills_dir.join(name).to_string_lossy().into_owned(),
        reason: NOT_A_FOLDER_NAME.to_string(),
    })
}

/// The place a [`deployment_path`] refusal names, when `err` is one: what a
/// report shows for the refused row, and what a protection set ("keep what
/// this reaches") may include to stay cautious. Never a write or removal
/// destination.
pub(crate) fn refused_place(err: &anyhow::Error) -> Option<PathBuf> {
    match err.downcast_ref::<SignalError>() {
        Some(SignalError::InvalidPath { path, reason }) if reason == NOT_A_FOLDER_NAME => {
            Some(PathBuf::from(path))
        }
        _ => None,
    }
}

/// The registry entry whose capability governs how `folder_key`'s folder is
/// deployed into: a virtual group's own entry for a folder it owns (a group's
/// capability is its own fact, never its constituents'), the harness's own for a
/// folder it left ([`former_folder`]), otherwise the first copy-only entry sharing
/// the dir, else the folder's own entry.
pub fn capability_entry(scope: ScopeKind, folder_key: &str) -> Option<&'static ToolAdapter> {
    let entry = adapter_by_key(folder_key)?;
    if entry.as_virtual_group().is_some() || former_folder(scope, folder_key).is_some() {
        return Some(entry);
    }
    Some(
        sharers_of(scope, entry)
            .into_iter()
            .find(|a| !a.supports_symlink)
            .unwrap_or(entry),
    )
}

/// The deploy mode of `folder_key`'s folder: today the registry capability
/// ([`capability_entry`]).
pub fn folder_mode(scope: ScopeKind, folder_key: &str) -> DeployMode {
    match capability_entry(scope, folder_key) {
        Some(adapter) if !adapter.supports_symlink => DeployMode::Copy,
        _ => DeployMode::Link,
    }
}

/// The registry rows a scope admits, in registry order (shadow-aware in tests).
fn scope_rows(scope: ScopeKind) -> Vec<&'static ToolAdapter> {
    catalog_rows()
        .filter(|a| scope == ScopeKind::Global || a.project_skills_dir.is_some())
        .collect()
}

/// The entries whose skills dir at `scope` is `adapter`'s, in registry order.
fn sharers_of(scope: ScopeKind, adapter: &ToolAdapter) -> Vec<&'static ToolAdapter> {
    scope_rows(scope)
        .into_iter()
        .filter(|a| match scope {
            ScopeKind::Global => a.skills_dir.same_location(&adapter.skills_dir),
            ScopeKind::Project => a.project_skills_dir == adapter.project_skills_dir,
        })
        .collect()
}

fn is_agents_dir(scope: ScopeKind, adapter: &ToolAdapter) -> bool {
    match scope {
        ScopeKind::Global => adapter.skills_dir.same_location(&AGENTS_SKILLS),
        ScopeKind::Project => adapter.project_skills_dir == Some(AGENTS_PROJECT_DIR),
    }
}

fn is_claude_dir(scope: ScopeKind, adapter: &ToolAdapter) -> bool {
    match scope {
        ScopeKind::Global => adapter.skills_dir.same_location(&CLAUDE_SKILLS),
        ScopeKind::Project => adapter.project_skills_dir == Some(CLAUDE_PROJECT_DIR),
    }
}

fn folder_path(scope: &PlacementScope<'_>, entry: &ToolAdapter) -> Option<PathBuf> {
    match scope {
        PlacementScope::Global { roots, .. } => Some(entry.skills_dir.resolve(roots)),
        PlacementScope::Project(root) => project_skills_dir_in(root, entry),
    }
}

/// Whether a harness with read facts `facts`, whose own folder is `own`'s, reads
/// the folder of `entry` by default at `scope`. Globally the registry's read rule
/// (`ReadFacts::reads_by_default`); in a project only the two shared folders
/// are read facts (a project has no `also_reads`).
fn reads_folder(
    scope: ScopeKind,
    facts: &ReadFacts,
    entry: &ToolAdapter,
    own: &ToolAdapter,
) -> bool {
    match scope {
        ScopeKind::Global => facts.reads_by_default(&entry.skills_dir, &own.skills_dir),
        ScopeKind::Project => {
            if is_agents_dir(scope, entry) {
                facts.project.agents == SharedRead::Yes
            } else if is_claude_dir(scope, entry) {
                facts.project.claude == SharedRead::Yes
            } else {
                false
            }
        }
    }
}

/// The detected harnesses that read the global folder `dir` by default
/// (`ReadFacts::reads_by_default`, each against its **own** folder, which it goes
/// on reading whichever one serves it): who sees a skill left there. `dir` is found among the registry's own folders —
/// a current, former or also-read skills dir, resolved under `roots`; a dir
/// the registry does not name has no known readers. Registry order, adapters
/// before reader-only harnesses. What the redeploy's report names for a
/// duplicate it leaves behind.
pub fn readers_of_global_dir(
    roots: &HostRoots,
    installed: &InstalledSet,
    dir: &Path,
) -> Vec<&'static str> {
    global_dir_readers(roots, installed, dir)
        .into_iter()
        .map(|(key, _)| key)
        .collect()
}

/// The detected harnesses **proven** to show a skill twice when one copy is
/// in the global folder `left` and one in `serving`: they read both by
/// default ([`readers_of_global_dir`]) and the registry says they list every
/// copy (`DuplicateBehaviour::lists_every_copy`). A harness that shadows one
/// copy, or whose behaviour is unknown, only reads `left`.
pub fn duplicate_readers_of_global_dirs(
    roots: &HostRoots,
    installed: &InstalledSet,
    left: &Path,
    serving: &Path,
) -> Vec<&'static str> {
    let serving = readers_of_global_dir(roots, installed, serving);
    global_dir_readers(roots, installed, left)
        .into_iter()
        .filter(|(key, duplicates)| duplicates.lists_every_copy() && serving.contains(key))
        .map(|(key, _)| key)
        .collect()
}

/// [`readers_of_global_dir`], each with what it does with a duplicate.
fn global_dir_readers(
    roots: &HostRoots,
    installed: &InstalledSet,
    dir: &Path,
) -> Vec<(&'static str, DuplicateBehaviour)> {
    let rows = scope_rows(ScopeKind::Global);
    let readers = reader_only_harnesses();
    let candidates = rows
        .iter()
        .flat_map(|a| {
            std::iter::once(a.skills_dir)
                .chain(a.former_skills_dirs.iter().copied())
                .chain(a.reads.also_reads.iter().map(|read| read.dir))
        })
        .chain(
            readers
                .iter()
                .flat_map(|r| r.reads.also_reads.iter().map(|read| read.dir)),
        )
        .chain([AGENTS_SKILLS, CLAUDE_SKILLS]);
    let mut registry_dir = None;
    for candidate in candidates {
        if candidate.resolve(roots) == dir {
            registry_dir = Some(candidate);
            break;
        }
    }
    let Some(dir) = registry_dir else {
        return Vec::new();
    };
    let mut keys: Vec<(&'static str, DuplicateBehaviour)> = Vec::new();
    for adapter in &rows {
        if installed.contains(adapter.key())
            && adapter.reads.reads_by_default(&dir, &adapter.skills_dir)
        {
            keys.push((adapter.key(), adapter.reads.duplicates));
        }
    }
    for reader in &readers {
        if !installed.contains(reader.key) {
            continue;
        }
        if let Some(group) = adapter_by_key(reader.group.entry_id().as_key()) {
            if reader.reads.reads_by_default(&dir, &group.skills_dir) {
                keys.push((reader.key, reader.reads.duplicates));
            }
        }
    }
    keys
}

/// The detected harnesses that read the project folder `dir` of `project_root`
/// by default: the project counterpart of [`readers_of_global_dir`]. A project
/// has no `also_reads`, so a harness is known to read its own project dir and
/// the two shared folders its facts say it does. A folder no row deploys to now
/// (a corrected one) has no **known** readers, which is not to say nobody reads
/// it (Goose still reads `.goose/skills`): a report says so, never "nobody".
pub fn readers_of_project_dir(
    project_root: &Path,
    installed: &InstalledSet,
    dir: &Path,
) -> Vec<&'static str> {
    project_dir_readers(project_root, installed, dir)
        .into_iter()
        .map(|(key, _)| key)
        .collect()
}

/// Those of [`readers_of_project_dir`] for `left` proven to show a skill twice
/// when another copy is in `serving` ([`duplicate_readers_of_global_dirs`]).
pub fn duplicate_readers_of_project_dirs(
    project_root: &Path,
    installed: &InstalledSet,
    left: &Path,
    serving: &Path,
) -> Vec<&'static str> {
    let serving = readers_of_project_dir(project_root, installed, serving);
    project_dir_readers(project_root, installed, left)
        .into_iter()
        .filter(|(key, duplicates)| duplicates.lists_every_copy() && serving.contains(key))
        .map(|(key, _)| key)
        .collect()
}

/// [`readers_of_project_dir`], each with what it does with a duplicate.
fn project_dir_readers(
    project_root: &Path,
    installed: &InstalledSet,
    dir: &Path,
) -> Vec<(&'static str, DuplicateBehaviour)> {
    let rows = scope_rows(ScopeKind::Project);
    let Some(entry) = rows
        .iter()
        .copied()
        .find(|a| project_skills_dir_in(project_root, a).as_deref() == Some(dir))
    else {
        return Vec::new();
    };
    let reads = |facts: &ReadFacts, own: &ToolAdapter| {
        own.project_skills_dir == entry.project_skills_dir
            || reads_folder(ScopeKind::Project, facts, entry, own)
    };
    let adapters = rows
        .iter()
        .filter(|a| installed.contains(a.key()) && reads(&a.reads, a))
        .map(|a| (a.key(), a.reads.duplicates));
    let reader_only = reader_only_harnesses().into_iter().filter(|r| {
        installed.contains(r.key)
            && adapter_by_key(r.group.entry_id().as_key()).is_some_and(|own| reads(&r.reads, own))
    });
    adapters
        .chain(reader_only.map(|r| (r.key, r.reads.duplicates)))
        .collect()
}

// ---------------------------------------------------------------------------
// Folder rows and legacy rows — the one rule mutations read
// ---------------------------------------------------------------------------

/// Whether a stored row keyed `key` is a **folder row** at `scope`: its key is
/// the folder key of the dir it was written to (`own_folder(scope, key) ==
/// key`). Every row this app writes from 1.4.0 on is one, and so is every row
/// of a harness whose skills dir no other entry shares.
///
/// A row with any other key — a pre-1.4.0 per-sharer row (Kimi Code's on
/// Amp's `~/.config/agents/skills`, Trae CN's on `.trae/skills`), one left in the
/// folder a harness had before it joined a shared one ([`former_folder`]), or a key
/// the registry no longer knows — is a **legacy row**, and keeps its old meaning in
/// every mutation until the redeploy converts it (ADR-0007 rule 2): its
/// destination, its own harness's installedness, Enable's lifecycle and the
/// project-tool removal all read as on 1.3.4. A folder row is reachable through
/// its folder ([`Placement::row_reachable`]); both kinds take their capability
/// through placement.
pub fn is_folder_row(scope: ScopeKind, key: &str) -> bool {
    own_folder(scope, key) == Some(key)
}

// ---------------------------------------------------------------------------
// Reading stored rows as folders — presentation and counting only
// ---------------------------------------------------------------------------

/// What [`fold_status`] reads of one stored row: its status, and whether it
/// owns the artifact at its path (`synced_at` set).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowState {
    pub status: SyncStatus,
    pub owns_artifact: bool,
}

/// One Deployment folder's state, folded over **all** its stored rows — facts
/// about the whole folder, never borrowed from one row for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderFacts {
    /// What the folder shows, failure ahead of muted (the order `skillHealth`
    /// ranks: failed › stale › muted): `error` › `missing` › `stale` ›
    /// `disabled` › `pending` › `synced`. A row whose removal failed stays
    /// visible beside a sibling Disable did settle.
    pub status: SyncStatus,
    /// The operator's Disable holds on the folder: some row is `disabled`.
    /// Every Sync-target path withholds a write to such a folder (see
    /// **Disabled** in `CONTEXT.md`), so its failure is repaired by finishing
    /// the Disable or by Enable — never a re-sync the gate would skip.
    pub disabled: bool,
    /// Some row that is not `disabled` owns its artifact — what a Disable or
    /// a Delete of the folder would remove. Presentation only: it counts an
    /// artifact for a confirmation and is never any row's ownership.
    pub deployed: bool,
}

impl FolderFacts {
    /// What the folder contributes to a project total
    /// (`sync_status::aggregate`): its displayed status, except that a
    /// `disabled` folder with a live artifact still on disk counts as
    /// deployed there — a total never reads empty over a link it can see.
    pub fn total_status(&self) -> SyncStatus {
        if self.status == SyncStatus::Disabled && self.deployed {
            SyncStatus::Synced
        } else {
            self.status
        }
    }
}

/// The displayed rank of a row status (higher shows): failure › stale ›
/// muted › in flight › healthy.
fn display_rank(status: SyncStatus) -> u8 {
    match status {
        SyncStatus::Error => 6,
        SyncStatus::Missing => 5,
        SyncStatus::Stale => 4,
        SyncStatus::Disabled => 3,
        SyncStatus::Pending => 2,
        SyncStatus::Synced => 1,
    }
}

/// The one fold of a Deployment folder's rows ([`FolderFacts`]) — what the
/// skill catalog, the project listing and the project total read, so no
/// surface can disagree with another about a folder. Every row is reached by
/// the per-row resync / Retry / Disable of its folder, so whatever this shows,
/// one of those actions settles. `None` for no rows.
pub fn fold_status(rows: impl IntoIterator<Item = RowState>) -> Option<FolderFacts> {
    let mut facts: Option<FolderFacts> = None;
    for row in rows {
        let live_owner = row.status != SyncStatus::Disabled && row.owns_artifact;
        let disabled = row.status == SyncStatus::Disabled;
        facts = Some(match facts {
            None => FolderFacts {
                status: row.status,
                disabled,
                deployed: live_owner,
            },
            Some(current) => FolderFacts {
                status: if display_rank(row.status) > display_rank(current.status) {
                    row.status
                } else {
                    current.status
                },
                disabled: current.disabled || disabled,
                deployed: current.deployed || live_owner,
            },
        });
    }
    facts
}

/// A stored Deployment row, as [`fold_folder_rows`] reads it.
pub trait FolderRow {
    /// What the row belongs to beside its folder: the skill (global rows), or
    /// the project and the skill (project rows).
    fn owner(&self) -> String;
    fn tool(&self) -> &str;
    fn state(&self) -> RowState;
    fn set_tool(&mut self, tool: String);
}

/// One folder of one owner, for display: a row of it standing for the
/// folder's identity — its first row whose status is the folder's displayed
/// status, re-keyed by the folder key, every other field its own (never a
/// sibling's) — and the [`FolderFacts`] of all its rows. Reads as its row
/// (`Deref`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folded<R> {
    pub row: R,
    pub facts: FolderFacts,
}

impl<R> std::ops::Deref for Folded<R> {
    type Target = R;
    fn deref(&self) -> &R {
        &self.row
    }
}

/// One entry per (owner, folder), for display and counting — never for a
/// mutation, which always acts on every stored row by itself. In the order
/// each group first appeared; a folder with a single row passes it through,
/// re-keyed.
pub fn fold_folder_rows<R: FolderRow>(scope: ScopeKind, rows: Vec<R>) -> Vec<Folded<R>> {
    let mut groups: Vec<(String, String, Vec<R>)> = Vec::new();
    for row in rows {
        let owner = row.owner();
        let folder = row_folder(scope, row.tool());
        match groups
            .iter_mut()
            .find(|(o, f, _)| *o == owner && *f == folder)
        {
            Some((_, _, members)) => members.push(row),
            None => groups.push((owner, folder, vec![row])),
        }
    }
    groups
        .into_iter()
        .filter_map(|(_, folder, members)| {
            let facts = fold_status(members.iter().map(FolderRow::state))?;
            let mut row = members
                .into_iter()
                .find(|row| row.state().status == facts.status)?;
            row.set_tool(folder);
            Some(Folded { row, facts })
        })
        .collect()
}

impl FolderRow for SkillTargetRecord {
    fn owner(&self) -> String {
        self.skill_id.clone()
    }
    fn tool(&self) -> &str {
        &self.tool
    }
    fn state(&self) -> RowState {
        RowState {
            status: self.status,
            owns_artifact: self.owns_artifact(),
        }
    }
    fn set_tool(&mut self, tool: String) {
        self.tool = tool;
    }
}

impl FolderRow for ProjectSkillAssignmentRecord {
    fn owner(&self) -> String {
        format!("{}\n{}", self.project_id, self.skill_id)
    }
    fn tool(&self) -> &str {
        &self.tool
    }
    fn state(&self) -> RowState {
        RowState {
            status: self.status,
            owns_artifact: self.owns_artifact(),
        }
    }
    fn set_tool(&mut self, tool: String) {
        self.tool = tool;
    }
}

impl FolderRow for SkillProjectDeploymentRecord {
    fn owner(&self) -> String {
        format!("{}\n{}", self.project_id, self.skill_id)
    }
    fn tool(&self) -> &str {
        &self.tool
    }
    fn state(&self) -> RowState {
        RowState {
            status: self.status,
            owns_artifact: self.synced_at.is_some(),
        }
    }
    fn set_tool(&mut self, tool: String) {
        self.tool = tool;
    }
}

#[cfg(test)]
#[path = "tests/placement.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/unmoved_rows.rs"]
mod unmoved_rows_tests;
