use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::core::{
    artifact_removal, content_identity,
    errors::{CommandError, SignalError},
    mutation_guard,
    ownership::{self, Deployed, Occupancy},
    placement::{
        self, row_folder, waits_for_successor, InstalledSet, PlacementSettings, ScopeKind,
    },
    project_ops,
    removal_fence::ProtectedLibrary,
    skill_store::{
        AssignmentTransition, ProjectRecord, ProjectSkillAssignmentRecord, SkillRecord, SkillStore,
    },
    sync_engine::{self, Replace},
    sync_status::{next_status, Observation, SyncMode, SyncStatus},
    tool_adapters::{self, ToolAdapter},
};

/// The single place that joins a project root with a tool's skills dir.
///
/// Takes the adapter (not a bare dir string) so the project-scope mapping
/// (`ToolAdapter::project_skills_dir`) is chosen here and callers cannot reach for
/// the global `skills_dir` by mistake — that mix-up has shipped more
/// than once (see `gitignore.rs` and the Artifact removal callers in `project_ops.rs`).
/// The name is joined through `placement::deployment_path`: a name that is not
/// one folder name is the typed refusal (`INVALID_PATH` `not_a_folder_name`),
/// so a derived project path never leaves the project skills dir. `Ok(None)`
/// when the Tool reads no project skills dir.
pub(crate) fn resolve_project_sync_target(
    project_path: &Path,
    adapter: &ToolAdapter,
    skill_name: &str,
) -> Result<Option<PathBuf>> {
    tool_adapters::project_skills_dir_in(project_path, adapter)
        .map(|dir| placement::deployment_path(&dir, skill_name))
        .transpose()
}

/// The name a Project assignment's artifact was materialised under: what a
/// report shows, what a move keeps (`core::redeploy`), and what located the
/// artifact before rows recorded their place (V13).
///
/// The rule is the **stored** `assignment.skill_name`, never the live
/// `skill.name`. A Managed skill's
/// name can change after the assignment row was written (a store update
/// today; a finalize that renames tomorrow), and the artifact on disk does
/// not follow: only the stored name still points at it. Propagation, re-sync,
/// the reconcile pass and Artifact removal all answer the question here, so
/// they cannot disagree — reading the live name in any of them would strand
/// the old artifact and grow a second one under the new name.
///
/// The live-name fallback fires **only** for an empty stored name: a row
/// that predates the `skill_name` column (schema V6) and whose backfill
/// found no skill row to copy the name from. Only then is `live_name`
/// consulted — the Managed skill's current name, supplied by the caller
/// (from the record it already holds, or a store lookup) — as a best
/// effort: the artifact was materialised under whatever name the skill had
/// at the time, which the live name may no longer be. A non-empty stored
/// name is never overridden. `None` means the artifact cannot be located.
pub(crate) fn assignment_artifact_name(
    assignment: &ProjectSkillAssignmentRecord,
    live_name: impl FnOnce() -> Result<Option<String>>,
) -> Result<Option<String>> {
    if !assignment.skill_name.is_empty() {
        return Ok(Some(assignment.skill_name.clone()));
    }
    live_name()
}

/// The path of a Project assignment's artifact, and the one answer every
/// reader of it takes — the listing and its reconcile, re-sync, Enable,
/// collision answers, Propagation, every removal scope and its in-use rule,
/// provenance, Move Library folder's relink and the redeploy: the place the
/// row **recorded** its Deployment at (`target_path`). The registry's current
/// project dir is never read for a row that has one: a corrected dir would
/// repoint it at a place nothing was deployed to, so a removal would find
/// nothing there and orphan the old artifact (ADR-0007 rule 2). Only the
/// redeploy moves a recorded place, and an updated project path takes it along
/// (`SkillStore::update_project_path`).
///
/// A row with no recorded place is one the V13 backfill could not locate. It
/// is derived as it always was — the harness's project skills dir joined with
/// [`assignment_artifact_name`] (`live_name` is its fallback supplier) — which
/// answers what it did then: `None` for an unknown harness, one with no
/// project skills dir, or a row with no name; and for a stored name that is not
/// one folder name (`../../Documents/alpha`) the typed refusal
/// ([`resolve_project_sync_target`]; `placement::refused_place` reads where it
/// pointed): nothing may be read, written or removed for it.
///
/// Where the answer may be acted on is the fence's question, never this one's:
/// `placement::managed_project_dirs`.
pub(crate) fn resolve_assignment_artifact(
    project_path: &Path,
    assignment: &ProjectSkillAssignmentRecord,
    live_name: impl FnOnce() -> Result<Option<String>>,
) -> Result<Option<PathBuf>> {
    if let Some(recorded) = &assignment.target_path {
        return Ok(Some(PathBuf::from(recorded)));
    }
    let Some(adapter) = tool_adapters::adapter_by_key(&assignment.tool) else {
        return Ok(None);
    };
    match assignment_artifact_name(assignment, live_name)? {
        Some(name) => resolve_project_sync_target(project_path, adapter, &name),
        None => Ok(None),
    }
}

/// What one Project assignment's sync needs and its caller has already
/// resolved: the assignment's Tool (its registry record) and its Managed
/// skill (the source of the bytes and, for an un-backfilled row, the live
/// name), the project root the artifact lives under, and the operation's
/// policy. Resolved once per assignment by the caller and handed down, so
/// no helper looks the adapter or the skill up a second time.
pub(crate) struct AssignmentSyncContext<'a> {
    pub store: &'a SkillStore,
    /// The configured central repo an overwrite's replacement must spare.
    pub central_dir: &'a Path,
    pub project_path: &'a Path,
    pub adapter: &'static ToolAdapter,
    pub skill: &'a SkillRecord,
    /// When a folder met at the target may be replaced (the occupant rule,
    /// decided when it is met).
    pub replace: Replace<'a>,
    pub now: i64,
}

/// Sync one Project assignment through the capability-aware entry point and
/// record `SyncCompleted` on its row — the one place a project assignment
/// reaches [`sync_engine::sync_dir_for_tool_with_overwrite`], for the first
/// sync ([`assign_and_settle`]), a re-sync ([`sync_single_assignment`]) and
/// Propagation alike. The target is located by [`resolve_assignment_artifact`].
///
/// One hash rule lives here: only a copy records a content hash, because a
/// link follows the central copy and cannot drift. `central_hash` *supplies*
/// the hash and is consulted only when the mode used can drift. The callers
/// differ in where the hash comes from, not in the rule — Propagation passes
/// the freshly finalized central hash (computed once for every target, and
/// absent only when hashing the central copy failed), project sync hashes the
/// source on demand.
///
/// A sync failure is returned as is, the row untouched: each caller settles
/// `SyncFailed` under its own policy (error, count, or report data).
pub(crate) fn sync_assignment_target(
    ctx: &AssignmentSyncContext<'_>,
    assignment: &ProjectSkillAssignmentRecord,
    central_hash: impl FnOnce() -> Option<String>,
) -> Result<sync_engine::SyncOutcome> {
    // The last line of defence for the project-root rule: every route above
    // (assign, toggle, Enable, collision retry, re-sync, Propagation) skips a
    // missing project as a whole before it reaches this seam, but nothing
    // may ever materialise a target under a root that is not there. This
    // check answers a root already gone; one that disappears after it is
    // refused by the write itself, which creates directories only beneath
    // the existing root (`sync_dir_for_tool_within_root`) — never the root.
    if !project_ops::project_root_present(ctx.project_path) {
        anyhow::bail!(SignalError::InvalidPath {
            path: ctx.project_path.to_string_lossy().into_owned(),
            reason: "missing".to_string(),
        });
    }
    let source = Path::new(&ctx.skill.central_path);
    let target = resolve_assignment_artifact(ctx.project_path, assignment, || {
        Ok(Some(ctx.skill.name.clone()))
    })?
    .ok_or_else(|| {
        anyhow::anyhow!(SignalError::NotFound {
            kind: "skill".to_string(),
            id: assignment.skill_id.clone(),
        })
    })?;

    let identity = content_identity::Source::Managed {
        store: ctx.store,
        skill_id: &ctx.skill.id,
    };
    // The occupant is replaced only physically inside a project skills folder
    // managed for this row's harness (`Replace::within`), whatever the rule
    // admitted: the recorded place is a stored string, checked where it is used.
    let managed = placement::managed_project_dirs(ctx.project_path, &assignment.tool);
    let outcome = sync_engine::sync_dir_for_tool_within_root(
        ctx.adapter,
        source,
        identity,
        &target,
        ctx.replace.within(&managed),
        ctx.project_path,
        &ProtectedLibrary::new(ctx.store, ctx.central_dir),
    )?;

    let hash = if outcome.mode_used.can_drift() {
        central_hash()
    } else {
        None
    };
    ctx.store.transition_assignment(
        &assignment.id,
        AssignmentTransition::SyncCompleted {
            mode: outcome.mode_used,
            target_path: &target.to_string_lossy(),
            synced_at: ctx.now,
            content_hash: hash.as_deref(),
        },
    )?;
    Ok(outcome)
}

/// The project folder `tool_key` names: the folder serving it when the
/// registry knows it as a harness with a project skills dir
/// (`placement::serving_folder`), else the folder its rows describe (an
/// unknown key stands for itself and is refused where a row would be made).
pub(crate) fn project_folder(tool_key: &str) -> String {
    placement::serving_folder(ScopeKind::Project, tool_key, &PlacementSettings::default())
        .map(str::to_string)
        .unwrap_or_else(|| row_folder(ScopeKind::Project, tool_key))
}

/// Every stored assignment row of `skill_id` in `project_id` describing the
/// folder `tool_key` names (`row_folder`), in store order: the row keyed by the
/// folder itself, and any a sibling sharing it wrote before rows were per
/// folder. A mutation of the folder acts on each of them by itself.
pub(crate) fn folder_assignments(
    store: &SkillStore,
    project_id: &str,
    skill_id: &str,
    tool_key: &str,
) -> Result<Vec<ProjectSkillAssignmentRecord>> {
    let folder = project_folder(tool_key);
    Ok(store
        .list_project_skill_assignments(project_id)?
        .into_iter()
        .filter(|a| a.skill_id == skill_id && row_folder(ScopeKind::Project, &a.tool) == folder)
        .collect())
}

/// Where `skill`'s Deployment of the project folder `folder` still is, when
/// every row describing that folder records an artifact on disk outside it: a
/// project dir was corrected and the redeploy has not moved it yet. `None`
/// when some row is at the folder, or records nothing that is there.
fn unmoved_deployment(
    store: &SkillStore,
    installed: &InstalledSet,
    project: &ProjectRecord,
    skill: &SkillRecord,
    folder: &str,
) -> Result<Option<PathBuf>> {
    let root = Path::new(&project.path);
    let Some(dir) = deploy_adapter(folder)
        .ok()
        .and_then(|adapter| tool_adapters::project_skills_dir_in(root, adapter))
    else {
        return Ok(None);
    };
    let mut unmoved = None;
    for row in folder_assignments(store, &project.id, &skill.id, folder)? {
        let Ok(Some(at)) = resolve_assignment_artifact(root, &row, || Ok(Some(skill.name.clone())))
        else {
            return Ok(None);
        };
        // A row waiting for its harness's successor waits for no operator: until
        // the successor is detected it is simply where it lives.
        if waits_for_successor(&row.tool, installed)
            || !row.owns_artifact()
            || at.parent() == Some(&dir)
            || at.symlink_metadata().is_err()
        {
            return Ok(None);
        }
        unmoved.get_or_insert(at);
    }
    Ok(unmoved)
}

/// The registry entry that deploys into the project folder a row keyed
/// `tool_key` describes: placement's capability entry for that folder
/// (`placement::capability_entry` — the folder's mode, never a pre-1.4.0
/// member key's own), or the typed `UnknownTool` (also for a Tool that reads
/// no project skills dir). It says how the folder is deployed into, never where
/// a row's artifact is ([`resolve_assignment_artifact`]).
pub(crate) fn deploy_adapter(tool_key: &str) -> Result<&'static ToolAdapter> {
    let folder = row_folder(ScopeKind::Project, tool_key);
    placement::capability_entry(ScopeKind::Project, &folder)
        .filter(|adapter| adapter.project_skills_dir.is_some())
        .ok_or_else(|| {
            anyhow::anyhow!(SignalError::UnknownTool {
                tool: tool_key.to_string(),
            })
        })
}

/// Test fixture over [`assign_and_settle`]: create one assignment row and
/// run its first sync, returning the row (a sync failure is recorded on it
/// with `status = error`). Production reaches the first sync through the
/// fan-out ([`assign_skill_to_tools`]), which keeps the settled failure as
/// report data and keys the row by its folder. This fixture keys it by
/// `tool_key` as given, so a test can seed the row a pre-1.4.0 sibling wrote.
#[cfg(test)]
pub(crate) fn assign_and_sync(
    store: &SkillStore,
    central_dir: &Path,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool_key: &str,
    now: i64,
) -> Result<ProjectSkillAssignmentRecord> {
    match assign_and_settle(store, central_dir, project, skill, tool_key, now)? {
        AssignAttempt::Settled { record, .. } => Ok(*record),
        AssignAttempt::Refused(refusal) => Err(refusal),
    }
}

/// What one assignment attempt settled to. Both arms are report data: the
/// row exists and carries its outcome, or no row was ever created because
/// the assignment was refused (unknown tool — the typed refusal, classified
/// by the engine when it builds the item, never propagated). A store
/// failure is *not* an arm — it is the `Err` of [`assign_and_settle`],
/// because a failure to persist the outcome means nothing settled and the
/// report may not claim it did.
enum AssignAttempt {
    Refused(anyhow::Error),
    Settled {
        record: Box<ProjectSkillAssignmentRecord>,
        sync_error: Option<CommandError>,
    },
}

/// Create one assignment row and run its first sync. A sync failure is
/// recorded on the row (`status = error`, `last_error`) and returned beside
/// it, classified here, right after its `{:#}` chain was written to the
/// row's `last_error` — the report-row settlement point (ADR-0001, round
/// 15). A refusal before the row exists (unknown tool) is settlement too
/// ([`AssignAttempt::Refused`]). Only a store failure is an `Err`: it
/// propagates to the command boundary (ADR-0001's whole-command timing)
/// instead of being reported as a settled row that was never written.
///
/// Unlocked internal seam: callers reach it through an entry point that has
/// already taken the mutation guard (`mutation_guard`).
fn assign_and_settle(
    store: &SkillStore,
    central_dir: &Path,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool_key: &str,
    now: i64,
) -> Result<AssignAttempt> {
    // Refuse before a row exists: an unknown tool gets no assignment.
    let adapter = match deploy_adapter(tool_key) {
        Ok(adapter) => adapter,
        Err(refusal) => return Ok(AssignAttempt::Refused(refusal)),
    };
    // So is a skill whose name is not one folder name: its project path would
    // leave the project skills dir.
    let place = match resolve_project_sync_target(Path::new(&project.path), adapter, &skill.name) {
        Ok(place) => place,
        Err(refusal) => return Ok(AssignAttempt::Refused(refusal)),
    };

    let record = ProjectSkillAssignmentRecord {
        id: uuid::Uuid::new_v4().to_string(),
        project_id: project.id.clone(),
        skill_id: skill.id.clone(),
        skill_name: skill.name.clone(),
        tool: tool_key.to_string(),
        mode: SyncMode::Symlink,
        status: SyncStatus::Pending,
        last_error: None,
        synced_at: None,
        content_hash: None,
        target_path: place.map(|place| place.to_string_lossy().into_owned()),
        created_at: now,
    };
    store.add_project_skill_assignment(&record)?;

    let ctx = AssignmentSyncContext {
        store,
        central_dir,
        project_path: Path::new(&project.path),
        adapter,
        skill,
        replace: Replace::never(),
        now,
    };
    match sync_assignment_target(&ctx, &record, || {
        content_identity::read(content_identity::Source::Managed {
            store,
            skill_id: &skill.id,
        })
    }) {
        Ok(_) => {
            let record = store
                .get_project_skill_assignment(&project.id, &skill.id, tool_key)?
                .unwrap_or(record);
            Ok(AssignAttempt::Settled {
                record: Box::new(record),
                sync_error: None,
            })
        }
        Err(e) => {
            let err_msg = format!("{:#}", e);
            store
                .transition_assignment(
                    &record.id,
                    AssignmentTransition::SyncFailed { error: &err_msg },
                )
                .with_context(|| {
                    format!(
                        "settle assignment {} as error after its sync failed: {err_msg}",
                        record.id
                    )
                })?;
            let record = store
                .get_project_skill_assignment(&project.id, &skill.id, tool_key)?
                .unwrap_or(record);
            Ok(AssignAttempt::Settled {
                record: Box::new(record),
                sync_error: Some(CommandError::from_anyhow(e)),
            })
        }
    }
}

// ---------------------------------------------------------------------------
// The project-sync report: what every project-world sync answers with —
// toggle-on (a batch of one), bulk assign, re-sync of one project and of
// every project. Crosses the wire as itself (ADR-0001, round-15 amendment):
// failures are `CommandError`s classified where the row settled, and the
// consumer derives any counts.
// ---------------------------------------------------------------------------

/// One skill × project Tool pair's result.
#[derive(Clone, Debug, serde::Serialize, specta::Type)]
pub struct ProjectSyncOutcome {
    /// The assignment row this outcome describes. Absent (`null` on the
    /// wire) only when no row exists — the assignment itself was refused
    /// (unknown tool) or the store failed before a row could be created.
    pub assignment_id: Option<String>,
    /// The Project the assignment belongs to — a resync of every project
    /// answers one report, so the fold needs it to name the project.
    pub project_id: String,
    pub skill_id: String,
    pub skill_name: String,
    /// Registry key of the project Tool: the raw row the outcome settled (a
    /// pre-1.4.0 shared-dir sibling's row keeps its own key) — the key an
    /// overwrite answer names.
    pub tool: String,
    /// The project Deployment folder that row describes
    /// (`placement::row_folder`): a report reader counts one Deployment per
    /// (project, skill, folder) however many legacy rows describe it.
    pub folder_key: String,
    pub status: ProjectSyncOutcomeStatus,
}

#[derive(Clone, Debug, serde::Serialize, specta::Type)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProjectSyncOutcomeStatus {
    /// The artifact was (re-)materialised and the row is `synced`.
    Synced,
    /// Bulk assign only: the pair was already assigned; nothing changed.
    AlreadyAssigned,
    /// The sync did not happen. When `assignment_id` is present the row
    /// exists with Sync status `error` and this chain in `last_error`.
    Failed { error: CommandError },
    /// Deliberately not synced. Report data, never a failure.
    Skipped { reason: ProjectSyncSkip },
    /// The operator answered the overwrite ask with "Keep existing" for this
    /// assignment ([`resolve_collisions`]): the folder in the way was left
    /// alone and the row is kept `disabled`, owning nothing at its path (D9).
    /// Its own outcome kind (D10), never a failure or a skip.
    Declined,
    /// The operator answered the overwrite ask with Overwrite for this
    /// assignment ([`resolve_collisions`]) and the folder at `path` was
    /// replaced by the skill (round 20 #70): its own outcome kind beside
    /// `Declined`, so the run records what was replaced.
    Overwritten { path: String },
}

/// Why a project sync left an assignment alone.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ProjectSyncSkip {
    /// The row is `Disabled`, or its skill is disabled at skill grain (a new
    /// assignment of a disabled skill is recorded `Disabled`, not synced) —
    /// see **Disabled** in `CONTEXT.md`. Only Enable re-materialises it.
    Disabled,
    /// Assign only: the folder's one Deployment of this skill is still at
    /// `path`, a project folder its harness no longer uses. Moving it is the
    /// redeploy's (`core::redeploy`), as `REDEPLOY_PENDING` says of a global
    /// one: a second copy is never written beside it.
    RedeployPending { path: String },
}

#[derive(Clone, Debug, Default, serde::Serialize, specta::Type)]
pub struct ProjectSyncReport {
    pub items: Vec<ProjectSyncOutcome>,
    /// Projects a sync left alone as a whole, before any assignment of theirs
    /// was created or touched — one entry per project, never one failure per
    /// assignment. Report data, never a failure. Every project sync answers
    /// it (assign, toggle-on, Enable, the collision retry, re-sync): the
    /// project-root rule is [`project_ops::project_folder_exists`].
    pub skipped_projects: Vec<ProjectSkipped>,
}

/// A project a sync did not enter.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
pub struct ProjectSkipped {
    pub project_id: String,
    pub reason: ProjectSkipReason,
}

/// Why a project sync left a whole project alone.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ProjectSkipReason {
    /// The project's folder is not there (moved, deleted, an unmounted
    /// volume): syncing into it would recreate a stray tree of Tool dirs, and
    /// every assignment would fail for the same reason. Its rows are left as
    /// they are; the operator updates the path or removes the project.
    FolderMissing,
}

impl ProjectSyncReport {
    /// A report that entered no project: `project_id`'s folder is missing.
    fn folder_missing(project_id: &str) -> Self {
        let mut report = Self::default();
        report.skip_folder_missing(project_id);
        report
    }

    /// Record `project_id` as skipped for a missing folder — once per
    /// project, however many of its assignments the operation named.
    fn skip_folder_missing(&mut self, project_id: &str) {
        if !self
            .skipped_projects
            .iter()
            .any(|skipped| skipped.project_id == project_id)
        {
            self.skipped_projects.push(ProjectSkipped {
                project_id: project_id.to_string(),
                reason: ProjectSkipReason::FolderMissing,
            });
        }
    }

    /// Fold `other` into this report: items appended, project skips deduped.
    pub(crate) fn absorb(&mut self, other: ProjectSyncReport) {
        self.items.extend(other.items);
        for skipped in other.skipped_projects {
            if !self.skipped_projects.contains(&skipped) {
                self.skipped_projects.push(skipped);
            }
        }
    }

    /// Outcomes whose status is `Synced` — for `Display`, logs and tests.
    pub fn synced(&self) -> usize {
        self.items
            .iter()
            .filter(|o| matches!(o.status, ProjectSyncOutcomeStatus::Synced))
            .count()
    }

    /// Outcomes whose status is `Failed` — for `Display`, logs and tests.
    pub fn failed(&self) -> usize {
        self.items
            .iter()
            .filter(|o| matches!(o.status, ProjectSyncOutcomeStatus::Failed { .. }))
            .count()
    }
}

/// One line per item — diagnostic text for logs, not user copy.
impl std::fmt::Display for ProjectSyncReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "synced={} failed={}", self.synced(), self.failed())?;
        for item in &self.items {
            let status = match &item.status {
                ProjectSyncOutcomeStatus::Synced => "synced".to_string(),
                ProjectSyncOutcomeStatus::AlreadyAssigned => "already assigned".to_string(),
                ProjectSyncOutcomeStatus::Failed { error } => format!("failed: {error}"),
                ProjectSyncOutcomeStatus::Skipped { reason } => format!("skipped: {reason:?}"),
                ProjectSyncOutcomeStatus::Declined => "declined".to_string(),
                ProjectSyncOutcomeStatus::Overwritten { path } => format!("overwritten: {path}"),
            };
            write!(
                f,
                "\n  {} [{}] ({}) -> {}",
                item.skill_name,
                item.tool,
                item.assignment_id.as_deref().unwrap_or("no row"),
                status
            )?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Project-scope fan-out: one skill × N tools with per-target outcomes as
// data (the project counterpart of `global_sync::sync_skills_to_planned_tools`).
// `assign_skill_to_tools` is the deterministic engine; the two `*_project_*`
// entry points add the store lookups (typed `NotFound`) in front of it.
// ---------------------------------------------------------------------------

/// Deterministic engine: for each tool key in caller order, skip tools the
/// skill is already assigned to (`AlreadyAssigned`, `Skipped { Disabled }`
/// for a disabled row or any row of a skill disabled at skill grain, or
/// `Skipped { RedeployPending }` for a Deployment still in the folder's former
/// place, [`unmoved_deployment`] — `installed` answers whether a retired
/// harness's may move at all), otherwise assign and sync — or, for a skill
/// disabled at skill grain, record the assignment `Disabled` without syncing
/// it (the operator's intent survives; Enable materialises it).
///
/// Target failures are isolated per tool — one bad tool never aborts
/// the batch: a *sync* failure leaves its row with status `error` and is
/// reported `Failed` with that row's id; a refused assignment (unknown
/// tool) is `Failed` with no row. A store failure — the row could not be
/// read, created, or settled — is the `Err`: nothing settled, so the report
/// may not claim it did (ADR-0001; review round 16 M1).
///
/// A project whose folder is missing is not entered: the report carries its
/// `folder_missing` skip and no item, and no row is created or touched.
pub(crate) fn assign_skill_to_tools(
    store: &SkillStore,
    central_dir: &Path,
    installed: &InstalledSet,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool_keys: &[String],
    now: i64,
) -> Result<ProjectSyncReport> {
    if !project_ops::project_folder_exists(project) {
        return Ok(ProjectSyncReport::folder_missing(&project.id));
    }
    let skill_disabled = store.skill_disabled_at(&skill.id)?.is_some();
    let mut items = Vec::with_capacity(tool_keys.len());
    // One folder, one row: keys naming the same project folder (a harness and
    // its folder, two harnesses sharing a dir) are one assignment, keyed by
    // the folder.
    let mut folders: Vec<String> = Vec::new();
    for requested in tool_keys {
        let folder = project_folder(requested);
        if folders.contains(&folder) {
            continue;
        }
        folders.push(folder);
    }
    for tool_key in &folders {
        // The folder is assigned when any row describes it; which state it
        // is in is the one presentation fold (`placement::fold_folder_rows`),
        // read here and nothing written.
        let existing = placement::fold_folder_rows(
            ScopeKind::Project,
            folder_assignments(store, &project.id, &skill.id, tool_key)?,
        )
        .into_iter()
        .next();
        let (assignment_id, status) = match existing {
            // A folder the Disabled rule holds (a row of it is `disabled`),
            // or a skill disabled at skill grain — whose failed Disable leaves
            // rows `error`, not "already assigned": off until Enable.
            Some(existing) if existing.facts.disabled || skill_disabled => (
                Some(existing.row.id),
                ProjectSyncOutcomeStatus::Skipped {
                    reason: ProjectSyncSkip::Disabled,
                },
            ),
            Some(existing) => (
                Some(existing.row.id),
                match unmoved_deployment(store, installed, project, skill, tool_key)? {
                    Some(at) => ProjectSyncOutcomeStatus::Skipped {
                        reason: ProjectSyncSkip::RedeployPending {
                            path: at.to_string_lossy().into_owned(),
                        },
                    },
                    None => ProjectSyncOutcomeStatus::AlreadyAssigned,
                },
            ),
            None if skill_disabled => match deploy_adapter(tool_key).and_then(|adapter| {
                resolve_project_sync_target(Path::new(&project.path), adapter, &skill.name)
            }) {
                Ok(place) => {
                    let record = ProjectSkillAssignmentRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        project_id: project.id.clone(),
                        skill_id: skill.id.clone(),
                        skill_name: skill.name.clone(),
                        tool: tool_key.to_string(),
                        mode: SyncMode::Symlink,
                        status: SyncStatus::Disabled,
                        last_error: None,
                        synced_at: None,
                        content_hash: None,
                        target_path: place.map(|place| place.to_string_lossy().into_owned()),
                        created_at: now,
                    };
                    store.add_project_skill_assignment(&record)?;
                    (
                        Some(record.id),
                        ProjectSyncOutcomeStatus::Skipped {
                            reason: ProjectSyncSkip::Disabled,
                        },
                    )
                }
                Err(refusal) => (
                    None,
                    ProjectSyncOutcomeStatus::Failed {
                        error: CommandError::from_anyhow(refusal),
                    },
                ),
            },
            None => match assign_and_settle(store, central_dir, project, skill, tool_key, now)? {
                AssignAttempt::Settled {
                    record,
                    sync_error: None,
                } => (Some(record.id), ProjectSyncOutcomeStatus::Synced),
                AssignAttempt::Settled {
                    record,
                    sync_error: Some(error),
                } => (Some(record.id), ProjectSyncOutcomeStatus::Failed { error }),
                AssignAttempt::Refused(refusal) => (
                    None,
                    ProjectSyncOutcomeStatus::Failed {
                        error: CommandError::from_anyhow(refusal),
                    },
                ),
            },
        };
        items.push(ProjectSyncOutcome {
            assignment_id,
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            skill_name: skill.name.clone(),
            tool: tool_key.clone(),
            folder_key: row_folder(ScopeKind::Project, tool_key),
            status,
        });
    }
    Ok(ProjectSyncReport {
        items,
        ..ProjectSyncReport::default()
    })
}

/// The one "this project and this skill must both exist" lookup, raising the
/// typed `NotFound` for whichever is missing. Public so no command body has
/// to re-derive the idiom.
pub fn lookup_project_and_skill(
    store: &SkillStore,
    project_id: &str,
    skill_id: &str,
) -> Result<(ProjectRecord, SkillRecord)> {
    let project = project_ops::require_project(store, project_id)?;
    let skill = store.get_skill_by_id(skill_id)?.ok_or_else(|| {
        anyhow::anyhow!(SignalError::NotFound {
            kind: "skill".to_string(),
            id: skill_id.to_string(),
        })
    })?;
    Ok((project, skill))
}

/// Assign one skill to every tool persisted for the project (the
/// `bulk_assign_skill` command). Lookups and store failures error; per-tool
/// target outcomes are data.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// No composite operation composes it, so it has no unlocked seam.
pub fn assign_skill_to_project_tools(
    store: &SkillStore,
    central_dir: &Path,
    installed: &InstalledSet,
    project_id: &str,
    skill_id: &str,
    now: i64,
) -> Result<ProjectSyncReport> {
    mutation_guard::serialized(|| {
        let (project, skill) = lookup_project_and_skill(store, project_id, skill_id)?;
        let tool_keys: Vec<String> = store
            .list_project_tools(project_id)?
            .into_iter()
            .map(|t| t.tool)
            .collect();
        assign_skill_to_tools(
            store,
            central_dir,
            installed,
            &project,
            &skill,
            &tool_keys,
            now,
        )
    })
}

/// Assign one skill to one tool: the single-target view of the same engine —
/// a report of one, `Synced` or `Failed` (a sync failure keeps its row with
/// status `error`; an unknown tool leaves none). `AlreadyAssigned` cannot
/// reach the caller: it is the typed `AssignmentExists` invariant, and the
/// toggle entry point has just read the row absent inside the same critical
/// section.
///
/// Unlocked internal seam — [`toggle_skill_assignment`] is the entry point
/// that takes the guard around it.
pub(crate) fn assign_skill_to_project_tool_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    installed: &InstalledSet,
    project_id: &str,
    skill_id: &str,
    tool_key: &str,
    now: i64,
) -> Result<ProjectSyncReport> {
    let (project, skill) = lookup_project_and_skill(store, project_id, skill_id)?;
    let report = assign_skill_to_tools(
        store,
        central_dir,
        installed,
        &project,
        &skill,
        &[tool_key.to_string()],
        now,
    )?;
    if report
        .items
        .iter()
        .any(|o| matches!(o.status, ProjectSyncOutcomeStatus::AlreadyAssigned))
    {
        anyhow::bail!(SignalError::AssignmentExists {
            project: project_id.to_string(),
            skill: skill_id.to_string(),
            tool: tool_key.to_string(),
        });
    }
    Ok(report)
}

/// When an existing assignment's sync may replace the folder at its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplaceRule {
    /// A first sync (Enable): any folder in the way is asked about.
    Never,
    /// A re-sync: only a folder the row's own evidence proves its own
    /// (`core::ownership`), checked when it is met.
    IfOurs,
    /// The operator answered Overwrite for this assignment (D12).
    Confirmed,
}

pub(crate) fn sync_single_assignment(
    store: &SkillStore,
    central_dir: &Path,
    project: &ProjectRecord,
    assignment: &ProjectSkillAssignmentRecord,
    rule: ReplaceRule,
    now: i64,
) -> Result<()> {
    let skill = store
        .get_skill_by_id(&assignment.skill_id)?
        .ok_or_else(|| {
            anyhow::anyhow!(SignalError::NotFound {
                kind: "skill".to_string(),
                id: assignment.skill_id.clone(),
            })
        })?;
    let deployed = Deployed::of_assignment(assignment, Some(&skill));
    let ctx = AssignmentSyncContext {
        store,
        central_dir,
        project_path: Path::new(&project.path),
        adapter: deploy_adapter(&assignment.tool)?,
        skill: &skill,
        replace: match rule {
            ReplaceRule::Never => Replace::never(),
            ReplaceRule::IfOurs => Replace::if_ours(&deployed),
            ReplaceRule::Confirmed => Replace::confirmed(),
        },
        now,
    };
    sync_assignment_target(&ctx, assignment, || {
        content_identity::read(content_identity::Source::Managed {
            store,
            skill_id: &skill.id,
        })
    })?;
    Ok(())
}

/// Re-materialise every Sync target of one project.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn resync_project(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    now: i64,
) -> Result<ProjectSyncReport> {
    mutation_guard::serialized(|| resync_project_unlocked(store, central_dir, project_id, now))
}

/// Per-assignment failures are report data, classified after the row was
/// settled `error` with the chain in `last_error`; store failures — the
/// project lookup, the assignment listing, or settling a row — fail the
/// whole re-sync, because a row the store would not settle is not settled.
pub(crate) fn resync_project_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    now: i64,
) -> Result<ProjectSyncReport> {
    let project = project_ops::require_project(store, project_id)?;
    let assignments = store.list_project_skill_assignments(project_id)?;
    resync_assignments_unlocked(store, central_dir, &project, &assignments, now)
}

/// Re-sync one cell of a project — a matrix cell's **Sync this** (a stale
/// copy, a missing artifact, a failed sync). The cell is the folder `tool`
/// names, and every stored row describing it is re-synced by itself
/// ([`folder_assignments`]: one row, or several a pre-1.4.0 app wrote once per
/// shared-dir sibling), so whatever state the cell's fold shows, this settles.
/// The project re-sync's rule for each row: a disabled row is skipped, a row
/// replaces only what its evidence shows is its own artifact (otherwise a
/// folder in the way is `TARGET_EXISTS` report data, `core::ownership`), and a
/// missing project folder is skipped whole. A cell with no row is the typed `NotFound`.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn resync_assignment(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    skill_id: &str,
    tool: &str,
    now: i64,
) -> Result<ProjectSyncReport> {
    mutation_guard::serialized(|| {
        let project = project_ops::require_project(store, project_id)?;
        let rows = folder_assignments(store, project_id, skill_id, tool)?;
        if rows.is_empty() {
            anyhow::bail!(SignalError::NotFound {
                kind: "assignment".to_string(),
                id: format!("{project_id}/{skill_id}/{tool}"),
            });
        }
        resync_assignments_unlocked(store, central_dir, &project, &rows, now)
    })
}

/// The re-sync of some of one project's assignments — every one (Sync
/// Project, Sync All) or one (Sync this). A project whose folder is missing
/// is skipped whole (`skipped_projects`), its rows untouched: syncing into it
/// would recreate a stray tree of Tool dirs.
///
/// Unlocked internal seam: the caller holds the mutation guard.
fn resync_assignments_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    project: &ProjectRecord,
    assignments: &[ProjectSkillAssignmentRecord],
    now: i64,
) -> Result<ProjectSyncReport> {
    if !project_ops::project_folder_exists(project) {
        return Ok(ProjectSyncReport::folder_missing(&project.id));
    }
    let mut report = ProjectSyncReport::default();
    // The skill-level marker, read once per skill: a failed skill Disable
    // keeps its rows `error` (ADR-0002) while the skill is off everywhere,
    // so the row status alone cannot gate the re-sync.
    let mut skill_disabled: HashMap<String, bool> = HashMap::new();

    for assignment in assignments {
        let disabled_skill = match skill_disabled.get(&assignment.skill_id) {
            Some(disabled) => *disabled,
            None => {
                let disabled = store.skill_disabled_at(&assignment.skill_id)?.is_some();
                skill_disabled.insert(assignment.skill_id.clone(), disabled);
                disabled
            }
        };
        // Skipped before any filesystem work; an `error` row keeps its
        // status and `last_error` (the failed removal stays observable).
        if assignment.status == SyncStatus::Disabled || disabled_skill {
            report.items.push(ProjectSyncOutcome {
                assignment_id: Some(assignment.id.clone()),
                project_id: assignment.project_id.clone(),
                skill_id: assignment.skill_id.clone(),
                skill_name: reported_skill_name(store, assignment),
                tool: assignment.tool.clone(),
                folder_key: row_folder(ScopeKind::Project, &assignment.tool),
                status: ProjectSyncOutcomeStatus::Skipped {
                    reason: ProjectSyncSkip::Disabled,
                },
            });
            continue;
        }
        // Re-sync replaces only an artifact of ours, verified when it is met
        // (`core::ownership`): a link still resolving to the Library copy, or
        // a copy still holding what the row deployed. A folder the operator
        // put there, a copy edited in place, or anything a row that never
        // materialised meets stays, and the collision is `TARGET_EXISTS`
        // report data for the overwrite ask.
        let status = match sync_single_assignment(
            store,
            central_dir,
            project,
            assignment,
            ReplaceRule::IfOurs,
            now,
        ) {
            Ok(()) => ProjectSyncOutcomeStatus::Synced,
            Err(e) => {
                let err_msg = format!("{:#}", e);
                store
                    .transition_assignment(
                        &assignment.id,
                        AssignmentTransition::SyncFailed { error: &err_msg },
                    )
                    .with_context(|| {
                        format!(
                            "settle assignment {} as error after its re-sync failed: {err_msg}",
                            assignment.id
                        )
                    })?;
                ProjectSyncOutcomeStatus::Failed {
                    error: CommandError::from_anyhow(e),
                }
            }
        };
        report.items.push(ProjectSyncOutcome {
            assignment_id: Some(assignment.id.clone()),
            project_id: assignment.project_id.clone(),
            skill_id: assignment.skill_id.clone(),
            skill_name: reported_skill_name(store, assignment),
            tool: assignment.tool.clone(),
            folder_key: row_folder(ScopeKind::Project, &assignment.tool),
            status,
        });
    }

    Ok(report)
}

/// Enable's project half (`core::skill_disable`): a **first** sync of each
/// given assignment row — overwrite off, so a directory in the way is the
/// typed `TARGET_EXISTS`, as for a new assignment. Each row settles
/// `synced`, or `error` with its chain (report data); a store failure fails
/// the whole operation. The caller has already decided these rows may be
/// materialised (their skill is not disabled), so their stored status is not
/// consulted here — except to admit a `disabled` row: a successful Disable
/// gave its claim up already (`EnableAdmitted` clears one an older app left),
/// so a collision leaves a non-owner the overwrite ask can settle (Keep →
/// `disabled`, Overwrite → synced and owning again).
///
/// A row of a project whose folder is missing is left exactly as it is (not
/// admitted, not synced) and its project answers one `folder_missing` skip:
/// once the path is updated, Enable (or toggling the cell) materialises it.
///
/// Unlocked internal seam: the caller holds the mutation guard.
pub(crate) fn first_sync_assignments_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    assignments: &[ProjectSkillAssignmentRecord],
    now: i64,
) -> Result<ProjectSyncReport> {
    let mut report = ProjectSyncReport::default();
    for assignment in assignments {
        let project = project_ops::require_project(store, &assignment.project_id);
        if let Ok(project) = &project {
            if !project_ops::project_folder_exists(project) {
                report.skip_folder_missing(&project.id);
                continue;
            }
        }
        if assignment.status == SyncStatus::Disabled {
            store.transition_assignment(&assignment.id, AssignmentTransition::EnableAdmitted)?;
        }
        let result = project.and_then(|project| {
            sync_single_assignment(
                store,
                central_dir,
                &project,
                assignment,
                ReplaceRule::Never,
                now,
            )
        });
        let status = match result {
            Ok(()) => ProjectSyncOutcomeStatus::Synced,
            Err(e) => {
                let err_msg = format!("{:#}", e);
                store
                    .transition_assignment(
                        &assignment.id,
                        AssignmentTransition::SyncFailed { error: &err_msg },
                    )
                    .with_context(|| {
                        format!(
                            "settle assignment {} as error after its enable failed: {err_msg}",
                            assignment.id
                        )
                    })?;
                ProjectSyncOutcomeStatus::Failed {
                    error: CommandError::from_anyhow(e),
                }
            }
        };
        report.items.push(ProjectSyncOutcome {
            assignment_id: Some(assignment.id.clone()),
            project_id: assignment.project_id.clone(),
            skill_id: assignment.skill_id.clone(),
            skill_name: reported_skill_name(store, assignment),
            tool: assignment.tool.clone(),
            folder_key: row_folder(ScopeKind::Project, &assignment.tool),
            status,
        });
    }
    Ok(report)
}

/// The operator's answer to the overwrite ask for one project assignment
/// whose sync met a folder in the way (a `TARGET_EXISTS` report row of
/// assign / resync / Enable / Propagation). Crosses the wire as itself.
/// `path` is the path the ask showed (the `TARGET_EXISTS` row's): the answer
/// applies to the assignment only while it still resolves there.
#[derive(Clone, Debug, serde::Deserialize, specta::Type)]
pub struct AssignmentDecision {
    pub project_id: String,
    pub skill_id: String,
    pub tool: String,
    pub path: String,
    pub decision: crate::core::global_sync::OverrideDecision,
}

/// Settle the overwrite ask's answers for project assignments (D12): the
/// retry half of every project path that produced `TARGET_EXISTS` rows.
/// `Overwrite` re-syncs the assignment replacing the folder (settling
/// `synced`, or `error` with its chain); `Keep` leaves the folder and keeps
/// the row `disabled` — giving its path up, so no removal touches the folder
/// and no pass re-materialises it until the skill is enabled — reported
/// `Declined`. Each answer is bound to the path the ask showed: the
/// assignment's destination is read now, under the guard (the place its row
/// records, [`resolve_assignment_artifact`]), and an answer for another path
/// — the project's path was updated, or the redeploy moved the row since the
/// ask — is stale: `Failed` `NotFound` (`target`, the asked path), nothing touched
/// at either path, the row unchanged (a name that is not one folder name is
/// its `INVALID_PATH` refusal instead). A row that is gone, disabled, of a
/// disabled skill, or whose
/// path holds its own artifact again (verified now, `core::ownership`) is not
/// a collision any more and answers as the assignment listing would (`Failed
/// NotFound`, `Skipped`, `AlreadyAssigned`). A row that still claims its path
/// but met another folder there (a resync or Propagation collision) is
/// answered like any other.
/// A collision in a project whose folder has since gone is not answered at
/// all — the row stays as it is and the project is one `folder_missing` skip.
/// Store failures fail the whole call.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn resolve_collisions(
    store: &SkillStore,
    central_dir: &Path,
    decisions: &[AssignmentDecision],
    now: i64,
) -> Result<ProjectSyncReport> {
    mutation_guard::serialized(|| resolve_collisions_unlocked(store, central_dir, decisions, now))
}

fn resolve_collisions_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    decisions: &[AssignmentDecision],
    now: i64,
) -> Result<ProjectSyncReport> {
    use crate::core::global_sync::OverrideDecision;
    let mut report = ProjectSyncReport::default();
    for decision in decisions {
        let assignment = store.get_project_skill_assignment(
            &decision.project_id,
            &decision.skill_id,
            &decision.tool,
        )?;
        let item = |assignment_id: Option<String>, skill_name: String, status| ProjectSyncOutcome {
            assignment_id,
            project_id: decision.project_id.clone(),
            skill_id: decision.skill_id.clone(),
            skill_name,
            tool: decision.tool.clone(),
            folder_key: row_folder(ScopeKind::Project, &decision.tool),
            status,
        };
        let Some(assignment) = assignment else {
            report.items.push(item(
                None,
                String::new(),
                ProjectSyncOutcomeStatus::Failed {
                    error: CommandError::from(SignalError::NotFound {
                        kind: "assignment".to_string(),
                        id: format!(
                            "{}/{}/{}",
                            decision.project_id, decision.skill_id, decision.tool
                        ),
                    }),
                },
            ));
            continue;
        };
        let name = reported_skill_name(store, &assignment);
        let id = Some(assignment.id.clone());
        let stale = match assignment_destination(store, &assignment) {
            Ok(Some(current)) if current == Path::new(&decision.path) => None,
            Ok(_) => Some(CommandError::from(SignalError::NotFound {
                kind: "target".to_string(),
                id: decision.path.clone(),
            })),
            Err(err) if placement::refused_place(&err).is_some() => {
                Some(CommandError::from_anyhow(err))
            }
            Err(err) => return Err(err),
        };
        if let Some(error) = stale {
            report
                .items
                .push(item(id, name, ProjectSyncOutcomeStatus::Failed { error }));
            continue;
        }
        let skill_disabled = store.skill_disabled_at(&assignment.skill_id)?.is_some();
        let status = if assignment.status == SyncStatus::Disabled || skill_disabled {
            ProjectSyncOutcomeStatus::Skipped {
                reason: ProjectSyncSkip::Disabled,
            }
        } else if occupied_by_own_artifact(store, &assignment)? {
            ProjectSyncOutcomeStatus::AlreadyAssigned
        } else if store
            .get_project_by_id(&assignment.project_id)?
            .is_some_and(|project| !project_ops::project_folder_exists(&project))
        {
            report.skip_folder_missing(&assignment.project_id);
            continue;
        } else {
            match decision.decision {
                OverrideDecision::Keep => {
                    store.transition_assignment(&assignment.id, AssignmentTransition::Disabled)?;
                    ProjectSyncOutcomeStatus::Declined
                }
                OverrideDecision::Overwrite => {
                    // Something stands at the asked path now: the answer
                    // replaces it (else it is a plain first sync).
                    let occupied = std::fs::symlink_metadata(&decision.path).is_ok();
                    let result = project_ops::require_project(store, &assignment.project_id)
                        .and_then(|project| {
                            sync_single_assignment(
                                store,
                                central_dir,
                                &project,
                                &assignment,
                                ReplaceRule::Confirmed,
                                now,
                            )
                        });
                    match result {
                        Ok(()) if occupied => ProjectSyncOutcomeStatus::Overwritten {
                            path: decision.path.clone(),
                        },
                        Ok(()) => ProjectSyncOutcomeStatus::Synced,
                        Err(e) => {
                            let err_msg = format!("{:#}", e);
                            store
                                .transition_assignment(
                                    &assignment.id,
                                    AssignmentTransition::SyncFailed { error: &err_msg },
                                )
                                .with_context(|| {
                                    format!(
                                        "settle assignment {} as error after its overwrite failed: {err_msg}",
                                        assignment.id
                                    )
                                })?;
                            ProjectSyncOutcomeStatus::Failed {
                                error: CommandError::from_anyhow(e),
                            }
                        }
                    }
                }
            }
        };
        report.items.push(item(id, name, status));
    }
    Ok(report)
}

/// Whether the folder at `assignment`'s path is, right now, the artifact the
/// row deployed (`core::ownership::check`) — then a collision answer has
/// nothing left to settle. A row whose claim stands but whose path another
/// folder took is a collision like any other: the answer applies to it.
fn occupied_by_own_artifact(
    store: &SkillStore,
    assignment: &ProjectSkillAssignmentRecord,
) -> Result<bool> {
    if !assignment.owns_artifact() {
        return Ok(false);
    }
    let (Some(project), Some(skill)) = (
        store.get_project_by_id(&assignment.project_id)?,
        store.get_skill_by_id(&assignment.skill_id)?,
    ) else {
        return Ok(false);
    };
    // A row that locates nothing has nothing of ours.
    let Ok(Some(path)) = resolve_assignment_artifact(Path::new(&project.path), assignment, || {
        Ok(Some(skill.name.clone()))
    }) else {
        return Ok(false);
    };
    let deployed = Deployed::of_assignment(assignment, Some(&skill));
    Ok(matches!(
        ownership::check(&path, &deployed),
        Ok(Occupancy::Ours)
    ))
}

/// The destination a sync of `assignment` writes: its recorded place
/// ([`resolve_assignment_artifact`]). `None` when its project or its folder's
/// harness is gone, or nothing locates it; the typed refusal for a row with no
/// recorded place whose name is not one folder name; a store failure is an
/// `Err` too.
fn assignment_destination(
    store: &SkillStore,
    assignment: &ProjectSkillAssignmentRecord,
) -> Result<Option<PathBuf>> {
    let Some(project) = store.get_project_by_id(&assignment.project_id)? else {
        return Ok(None);
    };
    if deploy_adapter(&assignment.tool).is_err() {
        return Ok(None);
    }
    resolve_assignment_artifact(Path::new(&project.path), assignment, || {
        Ok(store
            .get_skill_by_id(&assignment.skill_id)?
            .map(|skill| skill.name))
    })
}

/// The name a report shows for an assignment: the stored name the artifact
/// was materialised under, else (an un-backfilled legacy row) the live
/// skill name — the same rule as [`assignment_artifact_name`]. Empty only
/// when neither exists.
fn reported_skill_name(store: &SkillStore, assignment: &ProjectSkillAssignmentRecord) -> String {
    assignment_artifact_name(assignment, || {
        Ok(store
            .get_skill_by_id(&assignment.skill_id)?
            .map(|skill| skill.name))
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// Re-materialise every Sync target of every project, as one report
/// spanning them all (the caller re-reads whichever project it shows).
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// The per-project step is the unlocked seam — the guard is not reentrant.
/// Nothing composes the whole batch, so it has no unlocked seam of its own.
/// Per-assignment failures are report data; a store failure listing a
/// project's assignments fails the whole operation.
pub fn resync_all_projects(
    store: &SkillStore,
    central_dir: &Path,
    now: i64,
) -> Result<ProjectSyncReport> {
    mutation_guard::serialized(|| {
        let mut report = ProjectSyncReport::default();
        for project in store.list_projects()? {
            report.absorb(resync_project_unlocked(
                store,
                central_dir,
                &project.id,
                now,
            )?);
        }
        Ok(report)
    })
}

/// One assignment's on-disk facts, resolved by `observe_assignment`. Owns the
/// source hash so the borrowed `Observation` can point into it.
struct Observed {
    source_present: bool,
    target_present: bool,
    source_hash: Option<String>,
}

/// Plan step: read the environment for one assignment. Backfills the skill's
/// cached content hash when a copy-mode row needs it (legacy skill rows have
/// `content_hash = NULL`).
fn observe_assignment(
    store: &SkillStore,
    project: Option<&ProjectRecord>,
    skill: Option<&SkillRecord>,
    assignment: &ProjectSkillAssignmentRecord,
) -> Observed {
    let Some(skill) = skill else {
        return Observed {
            source_present: false,
            target_present: false,
            source_hash: None,
        };
    };
    let source = Path::new(&skill.central_path);
    let source_present = source.exists();

    let target_present = project.is_some_and(|project| {
        resolve_assignment_artifact(Path::new(&project.path), assignment, || {
            Ok(Some(skill.name.clone()))
        })
        .ok()
        .flatten()
        .is_some_and(|target| target.exists() || target.symlink_metadata().is_ok())
    });

    // Only copies can drift, and hashing is only worth it when both sides exist.
    let source_hash = if assignment.mode.can_drift() && source_present && target_present {
        content_identity::read(content_identity::Source::Managed {
            store,
            skill_id: &skill.id,
        })
    } else {
        None
    };

    Observed {
        source_present,
        target_present,
        source_hash,
    }
}

/// Execute step: apply `next_status` to one assignment, writing only when the
/// status changes. Returns the record as it now stands and whether its
/// status was rewritten.
fn reconcile_assignment(
    store: &SkillStore,
    mut assignment: ProjectSkillAssignmentRecord,
    observed: &Observed,
) -> (ProjectSkillAssignmentRecord, bool) {
    let decided = next_status(&Observation {
        source_present: observed.source_present,
        target_present: observed.target_present,
        mode: assignment.mode,
        current: assignment.status,
        source_hash: observed.source_hash.as_deref(),
        recorded_hash: assignment.content_hash.as_deref(),
    });
    if decided == assignment.status {
        return (assignment, false);
    }
    // The deployed identity stays: a stale copy is still the copy the row
    // deployed (the evidence Propagation replaces it on), and a copy back in
    // line already records the source's identity (`next_status`).
    let _ = store.transition_assignment(
        &assignment.id,
        AssignmentTransition::Reconciled { status: decided },
    );
    assignment.status = decided;
    assignment.last_error = None;
    (assignment, true)
}

/// A project's assignment rows plus whether the reconcile pass ran.
///
/// `reconciled == false` means a Sync-target mutation was in flight, so the
/// rows are the stored ones, un-reconciled. It is *not* a health signal: a
/// consumer must not read it as "everything is fine".
#[derive(Debug)]
pub struct AssignmentListing {
    /// One entry per (skill, folder): a row standing for the folder and the
    /// folder's facts over all its rows (`placement::fold_folder_rows`).
    pub assignments: Vec<placement::Folded<ProjectSkillAssignmentRecord>>,
    pub reconciled: bool,
    /// Whether the reconcile pass rewrote at least one row's stored status
    /// (a copy found missing or stale, or back in line). Every skill row's
    /// project deployments are read from these rows, so a listing that
    /// rewrote one leaves a reader of the library stale (BACKLOG #96).
    /// Always `false` when the pass was skipped.
    pub rewrote_statuses: bool,
}

/// List a project's assignments with their status reconciled against the
/// filesystem (source/target presence, copy drift). Rows whose observed
/// status differs from the stored one are updated in place.
///
/// The reconcile pass writes rows, so it runs under the mutation guard — but
/// it *try*-locks: a listing must stay responsive while a mutation runs, so
/// when the guard is busy the stored rows are returned untouched with
/// `reconciled: false`.
pub fn list_assignments_with_staleness(
    store: &SkillStore,
    project_id: &str,
) -> Result<AssignmentListing> {
    let mut assignments = store.list_project_skill_assignments(project_id)?;
    // Rows are reconciled in place, so the skipped path needs no fallback copy.
    let pass = mutation_guard::try_serialized(|| {
        reconcile_listing_unlocked(store, project_id, &mut assignments)
    });
    Ok(AssignmentListing {
        // One row per (skill, folder), keyed by the folder, in the state the
        // one presentation fold gives it (`placement::fold_folder_rows`) — the
        // fold the project total reads too. Rows written once per shared-dir
        // sibling before rows were per folder read as one; each stays its own
        // row for every mutation.
        assignments: placement::fold_folder_rows(ScopeKind::Project, assignments),
        reconciled: pass.is_some(),
        rewrote_statuses: pass.unwrap_or(false),
    })
}

/// The reconcile pass itself: observe every row and write the ones whose
/// status changed; answers whether any was written. Unlocked internal seam —
/// the caller holds the guard.
pub(crate) fn reconcile_listing_unlocked(
    store: &SkillStore,
    project_id: &str,
    assignments: &mut Vec<ProjectSkillAssignmentRecord>,
) -> bool {
    // Pre-fetch skill records with deduplication (one DB query per unique skill_id)
    let mut skill_cache: HashMap<String, Option<SkillRecord>> = HashMap::new();
    for a in assignments.iter() {
        skill_cache
            .entry(a.skill_id.clone())
            .or_insert_with(|| store.get_skill_by_id(&a.skill_id).ok().flatten());
    }

    // Pre-fetch project record once (not per iteration)
    let project_record = store.get_project_by_id(project_id).ok().flatten();

    let mut rewrote = false;
    *assignments = std::mem::take(assignments)
        .into_iter()
        .map(|assignment| {
            let skill = skill_cache
                .get(&assignment.skill_id)
                .and_then(|s| s.as_ref());
            let observed = observe_assignment(store, project_record.as_ref(), skill, &assignment);
            let (assignment, changed) = reconcile_assignment(store, assignment, &observed);
            rewrote |= changed;
            assignment
        })
        .collect();
    rewrote
}

/// Which way a toggle went. The decision is the backend's: it reads its own
/// assignment rows under the guard, so no caller has to mirror assignment
/// existence to choose between assigning and unassigning.
#[derive(Debug)]
pub enum ToggleOutcome {
    /// A batch of one: `Synced`, or `Failed` with the row kept `error`,
    /// or no item and the project's `folder_missing` skip (no row created).
    Assigned { report: ProjectSyncReport },
    Unassigned {
        report: artifact_removal::RemovalReport,
    },
}

/// Assign one skill to one project Tool, or unassign it when the row is
/// already there — whichever the stored state calls for.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// Reading the row and acting on it happen in the same critical section, so
/// the decision cannot be raced by a concurrent mutation.
pub fn toggle_skill_assignment(
    store: &SkillStore,
    central_dir: &Path,
    installed: &InstalledSet,
    project_id: &str,
    skill_id: &str,
    tool_key: &str,
    now: i64,
) -> Result<ToggleOutcome> {
    mutation_guard::serialized(|| {
        // Both branches use the unlocked seams — the guard is not reentrant.
        // The cell is the folder `tool_key` names: any row describing it is
        // the assignment.
        if !folder_assignments(store, project_id, skill_id, tool_key)?.is_empty() {
            let (project, skill) = lookup_project_and_skill(store, project_id, skill_id)?;
            let report =
                unassign_and_remove_artifacts(store, central_dir, &project, &skill, tool_key)?;
            return Ok(ToggleOutcome::Unassigned { report });
        }
        let report = assign_skill_to_project_tool_unlocked(
            store,
            central_dir,
            installed,
            project_id,
            skill_id,
            tool_key,
            now,
        )?;
        Ok(ToggleOutcome::Assigned { report })
    })
}

/// Unassign one skill from every Tool of one project — the inverse of
/// [`assign_skill_to_project_tools`] (bulk unassign). Plans
/// [`artifact_removal::RemovalScope::ProjectSkill`] and executes it once:
/// each row is deleted on success and kept with Sync status `error` on a
/// failed removal (ADR-0002); per-target failures are report data. An
/// unknown project or skill is the typed `NotFound`.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// It calls only unlocked seams — the guard is not reentrant.
pub fn unassign_skill_from_project(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    skill_id: &str,
) -> Result<artifact_removal::RemovalReport> {
    mutation_guard::serialized(|| {
        let (project, skill) = lookup_project_and_skill(store, project_id, skill_id)?;
        let scope = artifact_removal::RemovalScope::ProjectSkill {
            project_id: project.id,
            skill_id: skill.id,
        };
        let plan = artifact_removal::plan(store, &scope)?;
        artifact_removal::execute_unlocked(store, central_dir, plan)
    })
}

/// Artifact removal for one assignment row: plan the
/// [`RemovalScope::ProjectSkillTool`] scope and execute it once.
/// The row is settled by the module (deleted on success, kept with Sync
/// status `error` on failure, ADR-0002); target failures remain report data.
///
/// Unlocked internal seam: callers reach it through an entry point that has
/// already taken the mutation guard.
pub(crate) fn unassign_and_remove_artifacts(
    store: &SkillStore,
    central_dir: &Path,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool_key: &str,
) -> Result<artifact_removal::RemovalReport> {
    if tool_adapters::project_adapter_by_key(tool_key).is_none() {
        anyhow::bail!(SignalError::UnknownTool {
            tool: tool_key.to_string(),
        });
    }

    let scope = artifact_removal::RemovalScope::ProjectSkillTool {
        project_id: project.id.clone(),
        skill_id: skill.id.clone(),
        tool_key: tool_key.to_string(),
    };
    let plan = artifact_removal::plan(store, &scope)?;
    artifact_removal::execute_unlocked(store, central_dir, plan)
}

#[cfg(test)]
#[path = "tests/project_sync.rs"]
mod tests;
