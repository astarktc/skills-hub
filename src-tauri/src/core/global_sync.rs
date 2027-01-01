//! Global-tool sync orchestration: overwrite policy, writability probing, and
//! one Deployment row per (skill, folder) layered on top of `sync_engine`. The
//! global-skills counterpart of `project_sync.rs`. Which folder serves a
//! requested harness, and how it is deployed into, is placement's answer
//! (`core::placement`); nothing here re-derives a folder from a dir.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::Result;
use uuid::Uuid;

use crate::core::{
    artifact_removal::is_present,
    content_identity::{self, Source},
    environment::HostRoots,
    errors::{CommandError, SignalError},
    live_places::{Asked, LivePlaces, PlacedRow, Recorded},
    mutation_guard,
    ownership::Deployed,
    placement::{self, is_folder_row, row_folder, InstalledSet, Placement, ScopeKind},
    removal_fence::ProtectedLibrary,
    settings,
    skill_store::{SkillRecord, SkillStore, SkillTargetRecord, TargetTransition},
    sync_engine::{self, Replace, SyncOutcome},
    sync_status::{SyncMode, SyncStatus},
    tool_adapters::ToolAdapter,
};

/// Typed sync failures, classified into `CommandError` at batch settlement.
/// Single-pair callers retain the internal error and its diagnostic chain.
#[derive(Debug)]
pub enum GlobalSyncError {
    ToolNotInstalled {
        tool_key: String,
    },
    /// The pair is Disabled (pair or skill grain) — a skip, never attempted.
    TargetDisabled {
        tool_key: String,
    },
    /// A Deployment of the skill (`path`, as recorded) is at another place than
    /// the one placement gives it now — this row's own — or one that writing this
    /// row would double for a harness (`core::live_places`): the move is the
    /// redeploy's (`core::redeploy`) — a skip, never attempted.
    RedeployPending {
        tool_key: String,
        path: PathBuf,
    },
    TargetExists {
        target_path: PathBuf,
        /// The folder in the way, as the overwrite ask shows it (D12).
        occupant: Box<sync_engine::Occupant>,
    },
    ToolNotWritable {
        tool_display_name: String,
        skills_dir: PathBuf,
    },
    Other(anyhow::Error),
}

impl fmt::Display for GlobalSyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GlobalSyncError::ToolNotInstalled { tool_key } => {
                write!(f, "tool not installed: {}", tool_key)
            }
            GlobalSyncError::TargetDisabled { tool_key } => {
                write!(f, "target disabled: {}", tool_key)
            }
            GlobalSyncError::RedeployPending { tool_key, path } => {
                write!(f, "redeploy pending: {} at {}", tool_key, path.display())
            }
            GlobalSyncError::TargetExists { target_path, .. } => {
                write!(f, "target already exists: {}", target_path.display())
            }
            GlobalSyncError::ToolNotWritable {
                tool_display_name,
                skills_dir,
            } => write!(
                f,
                "skills dir not writable for {}: {}",
                tool_display_name,
                skills_dir.display()
            ),
            GlobalSyncError::Other(err) => write!(f, "{:#}", err),
        }
    }
}

impl std::error::Error for GlobalSyncError {}

impl From<anyhow::Error> for GlobalSyncError {
    fn from(err: anyhow::Error) -> Self {
        GlobalSyncError::Other(err)
    }
}

/// How an existing sync target may be replaced, beside the occupant rule
/// every row follows (an occupant the row's evidence proves its own is
/// replaced; ADR-0007).
pub struct OverwritePolicy {
    /// Replace the target unconditionally: the operator's Overwrite (D12).
    pub overwrite: bool,
    /// Also replace a target whose content is identical to the skill's
    /// (safe refresh, e.g. re-linking an identical copy), decided when the
    /// target is met.
    pub overwrite_if_same_content: bool,
}

/// Test door to [`sync_into_root`] for a row with no prior identity.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_skill_into_root(
    store: &SkillStore,
    central_dir: &Path,
    adapter: &ToolAdapter,
    tool_root: &Path,
    source: &Path,
    skill_id: &str,
    skill_name: &str,
    policy: &OverwritePolicy,
    deployed: &Deployed,
    key: &str,
    now: i64,
) -> Result<SyncOutcome, GlobalSyncError> {
    sync_into_root(
        store,
        central_dir,
        adapter,
        tool_root,
        source,
        skill_id,
        skill_name,
        policy,
        deployed,
        RowIdentity { key, id: None },
        now,
    )
}

/// Which row a sync records: its key, and — for a row Enable took out of the
/// store to re-record it (`FirstSyncRow`) — the id it had, so the row keeps
/// its identity across the re-record. A stored row keeps its own id whatever
/// `id` says (the record updates it in place); a new row with no `id` gets a
/// fresh one.
#[derive(Clone, Copy)]
struct RowIdentity<'a> {
    key: &'a str,
    id: Option<&'a str>,
}

impl RowIdentity<'_> {
    fn id_for_insert(&self) -> String {
        self.id
            .map(str::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string())
    }
}

/// Deterministic single-row sync: refuse a `skill_name` that is not one
/// folder name, probe writability of `tool_root`, apply the overwrite policy
/// and the occupant rule (`deployed`: what the row keyed `row.key` recorded at
/// this destination, [`Deployed::none`] for a new row) when a folder is met —
/// replacing it only physically inside `tool_root` — sync
/// `tool_root/skill_name`, and record the `Synced` row keyed `row.key` — with
/// the identity a copy deployed — through [`TargetTransition::Recorded`]: the
/// row's own key, or the folder key for a folder's new row (one folder, one
/// new row; never a row per harness sharing it). `adapter` is the registry
/// entry whose capability governs the folder (`placement::capability_entry`).
/// The batch engine ([`sync_skills_to_planned_tools`]) drives this per row;
/// tests drive it through `sync_skill_into_root`. Unlocked internal seam —
/// callers reach it through an entry point that has already taken the
/// mutation guard.
#[allow(clippy::too_many_arguments)]
fn sync_into_root(
    store: &SkillStore,
    central_dir: &Path,
    adapter: &ToolAdapter,
    tool_root: &Path,
    source: &Path,
    skill_id: &str,
    skill_name: &str,
    policy: &OverwritePolicy,
    deployed: &Deployed,
    row: RowIdentity<'_>,
    now: i64,
) -> Result<SyncOutcome, GlobalSyncError> {
    // The skill's place in the folder, refused before anything touches the
    // disk when its name is not one folder name (`placement::deployment_path`).
    let target = placement::deployment_path(tool_root, skill_name)?;

    // Pre-check: ensure the skills directory is writable (fixes #20 — Windows OS error 5).
    if let Err(err) = std::fs::create_dir_all(tool_root) {
        if err.kind() == std::io::ErrorKind::PermissionDenied {
            return Err(GlobalSyncError::ToolNotWritable {
                tool_display_name: adapter.display_name.to_string(),
                skills_dir: tool_root.to_path_buf(),
            });
        }
        return Err(GlobalSyncError::Other(anyhow::anyhow!(
            "failed to create skills dir {:?}: {}",
            tool_root,
            err
        )));
    }

    let replace = if policy.overwrite {
        Replace::confirmed()
    } else {
        Replace::if_ours(deployed).or_same_content(policy.overwrite_if_same_content)
    };
    // Whatever the rule admitted, an occupant is replaced only physically
    // inside the planned registry skills dir the destination was derived in.
    let managed = [tool_root.to_path_buf()];

    let outcome = sync_engine::sync_dir_for_tool_with_overwrite(
        adapter,
        source,
        Source::Managed { store, skill_id },
        &target,
        replace.within(&managed),
        &ProtectedLibrary::new(store, central_dir),
    )
    .map_err(|err| classify_sync_error(err, adapter, tool_root, &target))?;

    // This row alone settles: harnesses sharing its folder read it through
    // their folder key, never through a row of their own. A copy records the
    // identity it deployed (the skill's stored one, ADR-0005): the evidence a
    // later removal or replacement checks the copy against.
    let content_hash = outcome
        .mode_used
        .can_drift()
        .then(|| content_identity::read(Source::Managed { store, skill_id }))
        .flatten();
    let target_path = outcome.target_path.to_string_lossy();
    store.transition_skill_target(
        &row.id_for_insert(),
        TargetTransition::Recorded {
            skill_id,
            tool: row.key,
            mode: outcome.mode_used,
            target_path: &target_path,
            synced_at: now,
            content_hash: content_hash.as_deref(),
        },
    )?;

    Ok(outcome)
}

fn classify_sync_error(
    err: anyhow::Error,
    adapter: &ToolAdapter,
    tool_root: &Path,
    target: &Path,
) -> GlobalSyncError {
    // Typed condition raised by `sync_engine` — recovered by downcast through
    // the anyhow chain, never by matching message text (ADR 0001).
    if let Some(exists) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<sync_engine::TargetExistsError>())
    {
        return GlobalSyncError::TargetExists {
            target_path: target.to_path_buf(),
            occupant: Box::new(exists.occupant.clone()),
        };
    }

    // A removal the fence refused, or one a permission failure stopped,
    // already carries its typed condition (path + next step): keep it rather
    // than flattening it into "the Tool's skills dir is not writable"
    // (1.3.3 release review). `CommandError::from_anyhow` recovers it.
    // (`downcast_ref` on the anyhow error looks through context layers, as
    // `from_anyhow` does; `chain()` would see only the context wrappers.)
    if matches!(
        err.downcast_ref::<crate::core::errors::SignalError>(),
        Some(
            crate::core::errors::SignalError::RemovalPermissionDenied { .. }
                | crate::core::errors::SignalError::RemovalRefused { .. }
        )
    ) {
        return GlobalSyncError::Other(err);
    }

    // External OS failures: inspect the underlying `io::Error` kind instead of
    // sniffing platform-specific message strings. The raw-code check covers
    // Windows ERROR_ACCESS_DENIED (5) in case a wrapper surfaces it with a
    // kind other than `PermissionDenied` (e.g. `Uncategorized`); it is gated
    // to Windows because raw code 5 means EIO on Unix.
    if err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io_err| {
                io_err.kind() == std::io::ErrorKind::PermissionDenied
                    || (cfg!(windows) && io_err.raw_os_error() == Some(5))
            })
    }) {
        return GlobalSyncError::ToolNotWritable {
            tool_display_name: adapter.display_name.to_string(),
            skills_dir: tool_root.to_path_buf(),
        };
    }

    GlobalSyncError::Other(err)
}

// ---------------------------------------------------------------------------
// Batch sync: the single fan-out engine behind the `sync_skills_to_tools`
// command. Skills × folders in one call; folder dedupe, installedness
// filtering, per-target overwrite policy, and per-target outcomes all live
// here so no caller re-implements the choreography.
// ---------------------------------------------------------------------------

/// One skill to sync in a batch.
#[derive(Debug, Clone)]
pub struct BatchSkill {
    pub skill_id: String,
    pub skill_name: String,
    pub source_path: PathBuf,
}

/// The operator's answer to a `TARGET_EXISTS` ask for one pair (D12).
/// Crosses the wire as itself: `"overwrite"` or `"keep"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum OverrideDecision {
    /// Replace the folder in the way with the managed skill.
    Overwrite,
    /// Keep the existing folder: the pair is not synced and is recorded
    /// `disabled` (a marker owning nothing at its path), so no later pass
    /// re-asks or re-materialises it until the operator enables it.
    Keep,
}

/// The operator's decision for one (skill, row) pair: `tool_key` is the key
/// of the row the ask was raised for (the report row's `tool_key`), and the
/// answer applies to that row alone (`answer_for`). `path` is the path the ask
/// showed (the `TARGET_EXISTS` row's): the answer applies only while the row's
/// destination is still that path, else it is stale and nothing is touched.
/// `None` only for a decision taken before any ask (the Add flow's
/// pre-install overrides).
#[derive(Debug, Clone)]
pub struct BatchOverride {
    pub skill_id: String,
    pub tool_key: String,
    pub decision: OverrideDecision,
    pub path: Option<PathBuf>,
}

/// Batch-level default policy plus per-(skill, tool) overrides.
#[derive(Debug, Default)]
pub struct BatchPolicy {
    pub overwrite: bool,
    pub overwrite_if_same_content: bool,
    pub overrides: Vec<BatchOverride>,
}

/// A probed Deployment folder: its folder key, the registry entry whose
/// capability governs it, its resolved skills root, whether the folder is
/// reachable (`Placement::folder_reachable`) and the detected set a
/// legacy row's own harness is looked up in (`placement::is_folder_row`).
/// Produced by [`planned_target`] from the layout;
/// consumed by the deterministic [`sync_skills_to_planned_tools`], which tests
/// drive with fabricated roots.
#[derive(Debug)]
pub struct PlannedToolTarget {
    pub adapter: &'static ToolAdapter,
    pub folder_key: String,
    pub root: PathBuf,
    pub installed: bool,
    pub detected: InstalledSet,
}

/// Per-(skill, tool) result. `Skipped` is the expected-and-ignorable class
/// (tool absent, dir unwritable) — callers decide whether to surface it;
/// `Failed` is everything else. Both carry the typed error, so no
/// information is lost by the classification. `Declined` is the operator's
/// own answer, neither a skip nor a failure (D10).
#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BatchTargetStatus {
    Synced {
        outcome: SyncOutcome,
    },
    Skipped {
        error: CommandError,
    },
    Failed {
        error: CommandError,
    },
    /// The operator answered the `TARGET_EXISTS` ask with "Keep existing"
    /// (`OverrideDecision::Keep`): the folder in the way was left alone and
    /// the pair is recorded `disabled`. Only this batch's override produces
    /// it; a later pass reports the same pair as a Disabled skip.
    Declined,
    /// The operator answered the `TARGET_EXISTS` ask with Overwrite
    /// (`OverrideDecision::Overwrite`) and the folder in the way was replaced
    /// by the skill (round 20 #70): its own outcome kind beside `Declined`,
    /// so the run records what was replaced. Only an answer produces it; an
    /// answer that found nothing left to replace is plain `Synced`.
    Overwritten {
        outcome: SyncOutcome,
    },
}

/// One row's result. `tool_key` is the raw row the outcome settled (a
/// pre-1.4.0 shared-dir sibling's row keeps its own key) — the key an
/// overwrite answer names. `folder_key` is the Deployment folder that row
/// describes (`placement::row_folder`): the backend's answer to "which
/// Deployment is this", so a report reader counts one Deployment per (skill,
/// folder) however many legacy rows describe it, and never derives a folder.
#[derive(Debug, serde::Serialize, specta::Type)]
pub struct BatchTargetOutcome {
    pub skill_id: String,
    pub skill_name: String,
    pub tool_key: String,
    pub folder_key: String,
    pub status: BatchTargetStatus,
}

/// Progress tick emitted before each attempted (skill, tool) pair.
pub struct BatchProgress<'a> {
    /// 1-based index over attempted pairs.
    pub index: usize,
    pub total: usize,
    pub skill_name: &'a str,
    pub tool_key: &'a str,
}

/// Place each requested key by **policy**: the folder serving it in `layout`
/// (read once for the whole batch), as a [`planned_target`]. A key may name a
/// harness or a folder (a folder key is its own entry's key). Unknown keys become
/// planning entries via `Err`, which the batch turns into `Failed` outcomes.
pub fn plan_batch_tool_targets(
    layout: &Placement,
    tool_keys: &[String],
) -> Vec<Result<PlannedToolTarget, (String, GlobalSyncError)>> {
    tool_keys
        .iter()
        .map(|key| {
            layout
                .folder_of(key)
                .and_then(|folder| planned_target(layout, folder.key))
                .ok_or_else(|| unknown_tool(key))
        })
        .collect()
}

/// The folders `folder_keys` as targets by **identity**: each one itself,
/// whether or not it serves anyone. What acts on rows where they are (Enable)
/// plans here; what decides where a harness is deployed to plans through
/// [`plan_batch_tool_targets`].
fn plan_folder_targets(
    layout: &Placement,
    folder_keys: &[String],
) -> Vec<Result<PlannedToolTarget, (String, GlobalSyncError)>> {
    folder_keys
        .iter()
        .map(|key| planned_target(layout, key).ok_or_else(|| unknown_tool(key)))
        .collect()
}

fn unknown_tool(key: &str) -> (String, GlobalSyncError) {
    (
        key.to_string(),
        GlobalSyncError::Other(anyhow::anyhow!("unknown tool: {}", key)),
    )
}

/// The folder keyed `folder_key` as a target of `layout`; `None` for a key that
/// is no folder.
fn planned_target(layout: &Placement, folder_key: &str) -> Option<PlannedToolTarget> {
    Some(PlannedToolTarget {
        adapter: placement::capability_entry(ScopeKind::Global, folder_key)?,
        folder_key: folder_key.to_string(),
        root: layout.folder_path(folder_key)?.to_path_buf(),
        installed: layout.folder_reachable(folder_key),
        detected: layout.installed().clone(),
    })
}

/// One row of Enable's first-sync plan: a `disabled` row Enable deleted, by
/// the identity it is re-recorded under (its skill and its own key). The
/// batch acts on exactly these rows — no other row of their folders, so a
/// record outside the Enable's scope is never rewritten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FirstSyncRow {
    pub skill_id: String,
    pub key: String,
    /// The id the taken row had: the row is re-recorded under it, so it
    /// keeps its identity across Enable's delete and re-record.
    pub id: String,
    /// The place it recorded: out of the store, the row still says where a move
    /// waits (`core::live_places`).
    pub path: PathBuf,
}

/// Which Enable a first-sync plan comes from: what it re-materialises beside
/// the taken rows, as Enable always did at that grain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FirstSyncGrain {
    /// A pair: the operator turned the folder back on. A taken legacy row
    /// whose own harness is gone is dropped silently, and a reachable folder
    /// none of whose taken rows is reached gets its one new row.
    Pair,
    /// A skill: every taken row is re-synced under its own key, and one whose
    /// own harness is gone is reported `ToolNotInstalled`.
    Skill,
}

/// Which rows the batch acts on in each attempted folder.
#[derive(Clone, Copy)]
enum RowSelection<'a> {
    /// Every stored row of the folder ([`batch_rows`]).
    Stored,
    /// Exactly the rows of Enable's first-sync plan, in the folders it has rows
    /// in; any other folder asked for is [`RowSelection::Stored`].
    FirstSync(&'a [FirstSyncRow], FirstSyncGrain),
}

/// One row a batch acts on: an existing row's key, a planned row's key (with
/// the id it is re-recorded under), or the folder key of the folder's
/// row-to-be.
struct BatchRow {
    key: String,
    id: Option<String>,
}

impl BatchRow {
    fn identity(&self) -> RowIdentity<'_> {
        RowIdentity {
            key: &self.key,
            id: self.id.as_deref(),
        }
    }
}

impl RowSelection<'_> {
    /// How the rows of `target`'s folder are selected.
    fn in_folder(self, target: &PlannedToolTarget) -> Self {
        match self {
            RowSelection::FirstSync(plan, _)
                if !plan
                    .iter()
                    .any(|row| row_folder(ScopeKind::Global, &row.key) == target.folder_key) =>
            {
                RowSelection::Stored
            }
            selection => selection,
        }
    }

    /// Where the rows of `skill_id` Enable took out of the store were recorded.
    fn taken_from(self, skill_id: &str) -> Vec<Recorded> {
        let RowSelection::FirstSync(plan, _) = self else {
            return Vec::new();
        };
        plan.iter()
            .filter(|row| row.skill_id == skill_id)
            .map(|row| Recorded {
                key: row.key.clone(),
                path: row.path.clone(),
            })
            .collect()
    }
}

/// A row is acted on only where its own reach holds: a folder row through
/// its folder (the target is attempted, so it is), a legacy row through its
/// own harness, as before rows were per folder (`placement::is_folder_row`).
fn acts_on(target: &PlannedToolTarget, key: &str) -> bool {
    is_folder_row(ScopeKind::Global, key) || target.detected.contains(key)
}

/// The rows of `skill` the batch acts on for `target`'s folder.
///
/// - [`RowSelection::Stored`]: every stored row describing the folder
///   (`placement::row_folder`) that is reachable by its own rule
///   ([`acts_on`]) — a legacy row whose own harness is not installed is left
///   untouched, as it was before; when no stored row is acted on, the one new
///   row keyed by the folder (no row is added per harness sharing it).
/// - [`RowSelection::FirstSync`]: the planned rows of the folder, each under
///   its own key. A planned legacy row whose harness is not installed comes
///   back in the second list at skill grain, to be reported
///   `ToolNotInstalled` as before; at pair grain it is dropped, and when no
///   planned row is reached the folder's one new row is synced instead
///   ([`FirstSyncGrain`]).
fn batch_rows(
    rows: &[SkillTargetRecord],
    target: &PlannedToolTarget,
    skill: &BatchSkill,
    selection: RowSelection<'_>,
) -> (Vec<BatchRow>, Vec<BatchRow>) {
    match selection {
        RowSelection::Stored => {
            let acted: Vec<BatchRow> = rows
                .iter()
                .filter(|row| row_folder(ScopeKind::Global, &row.tool) == target.folder_key)
                .filter(|row| acts_on(target, &row.tool))
                .map(|row| BatchRow {
                    key: row.tool.clone(),
                    id: None,
                })
                .collect();
            if acted.is_empty() {
                (
                    vec![BatchRow {
                        key: target.folder_key.clone(),
                        id: None,
                    }],
                    Vec::new(),
                )
            } else {
                (acted, Vec::new())
            }
        }
        RowSelection::FirstSync(plan, grain) => {
            let (acted, unreached): (Vec<BatchRow>, Vec<BatchRow>) = plan
                .iter()
                .filter(|row| {
                    row.skill_id == skill.skill_id
                        && row_folder(ScopeKind::Global, &row.key) == target.folder_key
                })
                .map(|row| BatchRow {
                    key: row.key.clone(),
                    id: Some(row.id.clone()),
                })
                .partition(|row| acts_on(target, &row.key));
            match grain {
                FirstSyncGrain::Skill => (acted, unreached),
                FirstSyncGrain::Pair if acted.is_empty() => (
                    vec![BatchRow {
                        key: target.folder_key.clone(),
                        id: None,
                    }],
                    Vec::new(),
                ),
                FirstSyncGrain::Pair => (acted, Vec::new()),
            }
        }
    }
}

/// Deterministic batch engine: dedupe targets by folder key (a folder is
/// planned once, whichever of its harnesses was asked for), emit `Skipped`
/// for a folder no installed harness reads, then act on **each row** of each
/// attempted folder by itself ([`batch_rows`]): its own key, the Disabled
/// rule, its own overwrite policy and its own settlement, written where the
/// registry places the skill now — the folder's root plus the skill's current
/// name, whatever path the row recorded before. Nothing is lent or settled
/// from one row to another; a folder with no row acted on gets one new row
/// keyed by the folder, unless a row the redeploy moves here holds its place
/// ([`Incoming`]). A write that would double a Deployment waiting to move is
/// withheld ([`LivePlaces::holding`]). Failures are isolated per row — one bad row never
/// aborts the batch. Unlocked internal seam — callers reach it through an
/// entry point that has already taken the mutation guard. Production reaches
/// it through [`run_plans`]; this door is the tests', for targets they fabricate
/// under the layout where every harness is served by its own folder.
#[cfg(test)]
pub(crate) fn sync_skills_to_planned_tools(
    store: &SkillStore,
    central_dir: &Path,
    skills: &[BatchSkill],
    targets: &[PlannedToolTarget],
    policy: &BatchPolicy,
    now: i64,
    on_progress: impl FnMut(BatchProgress),
) -> Vec<BatchTargetOutcome> {
    let layout = settings::global_layout(
        &settings::test_placement::own_folders(),
        &HostRoots::under_home(Path::new("/nowhere")),
    );
    run_planned(
        &layout,
        store,
        central_dir,
        skills,
        targets,
        RowSelection::Stored,
        policy,
        now,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_planned(
    layout: &Placement,
    store: &SkillStore,
    central_dir: &Path,
    skills: &[BatchSkill],
    targets: &[PlannedToolTarget],
    selection: RowSelection<'_>,
    policy: &BatchPolicy,
    now: i64,
    mut on_progress: impl FnMut(BatchProgress),
) -> Vec<BatchTargetOutcome> {
    let enabling = matches!(selection, RowSelection::FirstSync(..));
    let mut outcomes: Vec<BatchTargetOutcome> = Vec::new();

    // Partition: one target per folder; attempted = reachable, the rest skip.
    let mut seen_folders: Vec<&str> = Vec::new();
    let mut attempted: Vec<&PlannedToolTarget> = Vec::new();
    let mut skipped_not_installed: Vec<&PlannedToolTarget> = Vec::new();
    for target in targets {
        if seen_folders.contains(&target.folder_key.as_str()) {
            continue; // the folder is already planned
        }
        seen_folders.push(target.folder_key.as_str());
        if target.installed {
            attempted.push(target);
        } else {
            skipped_not_installed.push(target);
        }
    }

    let not_installed = |skill: &BatchSkill, tool_key: &str, folder_key: &str| BatchTargetOutcome {
        skill_id: skill.skill_id.clone(),
        skill_name: skill.skill_name.clone(),
        tool_key: tool_key.to_string(),
        folder_key: folder_key.to_string(),
        status: BatchTargetStatus::Skipped {
            error: CommandError::from(GlobalSyncError::ToolNotInstalled {
                tool_key: tool_key.to_string(),
            }),
        },
    };

    for target in &skipped_not_installed {
        let folder_key = target.folder_key.as_str();
        for skill in skills {
            match selection.in_folder(target) {
                RowSelection::Stored => outcomes.push(not_installed(skill, folder_key, folder_key)),
                // Each planned row is reported under its own key.
                // A pair names its folder, as the operator asked for it.
                RowSelection::FirstSync(_, FirstSyncGrain::Pair) => {
                    outcomes.push(not_installed(skill, folder_key, folder_key))
                }
                RowSelection::FirstSync(plan, FirstSyncGrain::Skill) => outcomes.extend(
                    plan.iter()
                        .filter(|row| {
                            row.skill_id == skill.skill_id
                                && row_folder(ScopeKind::Global, &row.key) == folder_key
                        })
                        .map(|row| not_installed(skill, &row.key, folder_key)),
                ),
            }
        }
    }

    let total = skills.len() * attempted.len();
    let mut index = 0usize;
    for skill in skills {
        let mut rows = store.list_skill_targets(&skill.skill_id);
        // The record a row's evidence names (its Library copy); a read
        // failure leaves the evidence without one (nothing is proved ours).
        let record = store.get_skill_by_id(&skill.skill_id).ok().flatten();
        let skill_disabled = store
            .skill_disabled_at(&skill.skill_id)
            .map(|at| at.is_some());
        let mut asked: Vec<Asked> = Vec::new();
        let mut told: Vec<String> = Vec::new();
        // The rule about waiting moves reads the rows as they were when the operation
        // began, and again for each folder: what was written in the one before is a row
        // now. Without it, the rows are read once.
        let moving = layout.any_harness_moves();
        let mut began: Vec<Recorded> = Vec::new();
        if moving {
            began.extend(rows.iter().flatten().map(Recorded::of));
            began.extend(selection.taken_from(&skill.skill_id));
        }
        for (nth, target) in attempted.iter().enumerate() {
            index += 1;
            on_progress(BatchProgress {
                index,
                total,
                skill_name: &skill.skill_name,
                tool_key: &target.folder_key,
            });

            if moving && nth > 0 {
                rows = store.list_skill_targets(&skill.skill_id);
            }
            // The rows of this folder, and the Disabled rule over them: the
            // skill is off at skill grain, or a row of the folder is
            // `disabled` — writing the shared artifact for any one of its rows
            // would re-materialise it where the disabled harness reads. The
            // rule only withholds; it never grants a write. A row still recorded in
            // another folder is not one of them (`LivePlaces::to_move`): it is off by
            // itself, and keeps this folder off only with every other (`Incoming`).
            let stored = rows.as_deref().unwrap_or_default();
            let places = LivePlaces::of(layout, &skill.skill_name, &began, stored, &asked);
            let ((acted, unreached), folder_off) = match (&rows, &skill_disabled) {
                (Ok(rows), Ok(skill_disabled)) => {
                    let folder_off = *skill_disabled
                        || rows.iter().any(|row| {
                            row.status == SyncStatus::Disabled
                                && row_folder(ScopeKind::Global, &row.tool) == target.folder_key
                                && !places.to_move(&row.tool)
                        });
                    (
                        batch_rows(rows, target, skill, selection.in_folder(target)),
                        folder_off,
                    )
                }
                (Err(error), _) | (_, Err(error)) => {
                    outcomes.push(BatchTargetOutcome {
                        skill_id: skill.skill_id.clone(),
                        skill_name: skill.skill_name.clone(),
                        tool_key: target.folder_key.clone(),
                        folder_key: target.folder_key.clone(),
                        status: BatchTargetStatus::Failed {
                            error: CommandError::internal(format!("{error:#}")),
                        },
                    });
                    continue;
                }
            };

            for row in &unreached {
                outcomes.push(not_installed(skill, &row.key, &target.folder_key));
            }
            let incoming = Incoming(places.incoming(&target.folder_key));
            // A folder with no row of its own to act on is not given one while
            // the rows that belong in it hold its place: they answer for it.
            let only_new = acted.iter().all(|row| is_new(stored, row));
            let held = only_new && incoming.holds_place(enabling);
            let acted = if held { Vec::new() } else { acted };
            for row in &acted {
                let row_off = stored
                    .iter()
                    .any(|stored| stored.tool == row.key && stored.status == SyncStatus::Disabled);
                let status = if folder_off || row_off {
                    BatchTargetStatus::Skipped {
                        error: CommandError::from(GlobalSyncError::TargetDisabled {
                            tool_key: row.key.clone(),
                        }),
                    }
                } else if let Some(recorded) = moved_elsewhere(stored, target, skill, row) {
                    pending(&row.key, recorded)
                } else {
                    let deployed = row_evidence(stored, target, skill, row, record.as_ref());
                    match places.holding(&row.key, &destination(target, skill), &deployed) {
                        Some(waiting) => pending(&row.key, waiting.to_path_buf()),
                        None => sync_row(
                            store,
                            central_dir,
                            target,
                            skill,
                            row,
                            policy,
                            answer_for(policy, skill, target, row, &acted, layout),
                            &deployed,
                            now,
                        ),
                    }
                };
                if let BatchTargetStatus::Failed {
                    error: CommandError::TargetExists { path, .. },
                } = &status
                {
                    asked.push(Asked {
                        key: row.key.clone(),
                        path: PathBuf::from(path),
                    });
                }
                told.push(row.key.clone());
                outcomes.push(BatchTargetOutcome {
                    skill_id: skill.skill_id.clone(),
                    skill_name: skill.skill_name.clone(),
                    tool_key: row.key.clone(),
                    folder_key: target.folder_key.clone(),
                    status,
                });
            }
            let skill_off = matches!(skill_disabled, Ok(true));
            outcomes.extend(incoming.outcomes(skill, skill_off, held, &told));
        }
    }

    outcomes
}

/// The row keyed `key` waits for the redeploy: a Deployment is at `path`.
fn pending(key: &str, path: PathBuf) -> BatchTargetStatus {
    BatchTargetStatus::Skipped {
        error: CommandError::from(GlobalSyncError::RedeployPending {
            tool_key: key.to_string(),
            path,
        }),
    }
}

/// The rows that belong in a target's folder while they are in another one
/// ([`LivePlaces::incoming`]): the redeploy moves them here, and until it has, each
/// keeps its meaning where it is (ADR-0007 rule 2). The batch writes none of them
/// here. It answers what it would once they had moved, so that it does not bring back
/// a skill that is off, and says which Deployments wait.
struct Incoming<'a>(Vec<&'a PlacedRow>);

impl Incoming<'_> {
    /// Every one of them is switched off, so the folder they collapse into is off
    /// too (spec Q24): one that is not keeps it live.
    fn all_disabled(&self) -> bool {
        !self.0.is_empty() && self.0.iter().all(|row| row.disabled)
    }

    /// Whether they stand for a folder that has no row of its own. Being off keeps the
    /// folder off only until somebody turns it on (`enabling`): what an Enable did not
    /// reach is another harness's row.
    fn holds_place(&self, enabling: bool) -> bool {
        self.0.iter().any(|row| row.place.is_some()) || (!enabling && self.all_disabled())
    }

    /// What the batch says of them, each under its own key and folder: a
    /// Deployment waits for the redeploy, or is off with its whole skill; rows
    /// that `held` the folder by being switched off say that. Nothing is said of a
    /// row that changes nothing here (a Disable another row outweighs, a row with
    /// nothing deployed), nor again of one this run acted on itself (`told`).
    fn outcomes(
        &self,
        skill: &BatchSkill,
        skill_disabled: bool,
        held: bool,
        told: &[String],
    ) -> Vec<BatchTargetOutcome> {
        let off = held && self.all_disabled();
        self.0
            .iter()
            .filter(|row| !told.contains(&row.key))
            .filter_map(|row| {
                let status = if off || (skill_disabled && row.place.is_some()) {
                    BatchTargetStatus::Skipped {
                        error: CommandError::from(GlobalSyncError::TargetDisabled {
                            tool_key: row.key.clone(),
                        }),
                    }
                } else {
                    pending(&row.key, row.place.clone()?)
                };
                Some(BatchTargetOutcome {
                    skill_id: skill.skill_id.clone(),
                    skill_name: skill.skill_name.clone(),
                    tool_key: row.key.clone(),
                    folder_key: row_folder(ScopeKind::Global, &row.key),
                    status,
                })
            })
            .collect()
    }
}

/// Whether `row` is the folder's row-to-be: neither stored, nor one Enable took
/// out of the store to record again.
fn is_new(stored: &[SkillTargetRecord], row: &BatchRow) -> bool {
    row.id.is_none() && stored.iter().all(|stored| stored.tool != row.key)
}

/// Where the stored row keyed `row.key` owns an artifact that may still be there, when
/// that is not the skill's place in the folder now ([`destination`]): its
/// Deployment moved (a corrected folder, a renamed skill), and writing the
/// new place here would re-record the row and orphan that artifact. That
/// move is the redeploy's (`core::redeploy`, ADR-0007 rule 2); the batch
/// skips the row. A recorded path with nothing there orphans nothing: the
/// row is written at its place now, as before. Only "not found" is nothing
/// ([`is_present`]): a path that cannot be read may hold the artifact.
fn moved_elsewhere(
    stored: &[SkillTargetRecord],
    target: &PlannedToolTarget,
    skill: &BatchSkill,
    row: &BatchRow,
) -> Option<PathBuf> {
    let destination = destination(target, skill);
    stored
        .iter()
        .find(|stored| stored.tool == row.key && stored.owns_artifact())
        .map(|stored| PathBuf::from(&stored.target_path))
        .filter(|recorded| *recorded != destination && is_present(recorded))
}

/// What the stored row keyed `row.key` recorded **at the skill's place in
/// the folder** ([`destination`]) — the only path its evidence speaks for. A
/// row recorded at another path (a skill renamed since), or no row yet, has
/// none there.
fn row_evidence(
    stored: &[SkillTargetRecord],
    target: &PlannedToolTarget,
    skill: &BatchSkill,
    row: &BatchRow,
    record: Option<&SkillRecord>,
) -> Deployed {
    let destination = destination(target, skill);
    stored
        .iter()
        .find(|stored| stored.tool == row.key && Path::new(&stored.target_path) == destination)
        .map(|stored| Deployed::of_target(stored, record))
        .unwrap_or_default()
}

/// One row of an attempted folder: apply the operator's answer for exactly
/// this row (`answer`, [`answer_for`]), else the batch policy and the occupant rule
/// over the row's own evidence (`deployed`), sync at the skill's place in the
/// folder (the registry root plus its current name) and settle the row under
/// its own key.
#[allow(clippy::too_many_arguments)]
fn sync_row(
    store: &SkillStore,
    central_dir: &Path,
    target: &PlannedToolTarget,
    skill: &BatchSkill,
    row: &BatchRow,
    policy: &BatchPolicy,
    answer: Option<&BatchOverride>,
    deployed: &Deployed,
    now: i64,
) -> BatchTargetStatus {
    // A name that is not one folder name has no place in the folder: refused
    // before anything is touched or recorded (`placement::deployment_path`).
    if let Err(refusal) = placement::deployment_path(&target.root, &skill.skill_name) {
        return BatchTargetStatus::Failed {
            error: CommandError::from_anyhow(refusal),
        };
    }
    // An answer applies to the path its ask showed, and only there: a
    // destination that moved since (the skill renamed, the folder relocated)
    // makes it stale — nothing at either path is touched, nothing recorded.
    if let Some(asked) = answer.and_then(|answer| answer.path.as_deref()) {
        if asked != destination(target, skill) {
            return BatchTargetStatus::Failed {
                error: CommandError::from(SignalError::NotFound {
                    kind: "target".to_string(),
                    id: asked.to_string_lossy().into_owned(),
                }),
            };
        }
    }
    let answer = answer.map(|answer| answer.decision);
    if answer == Some(OverrideDecision::Keep) {
        return record_kept(store, target, skill, row);
    }
    let pair_policy = OverwritePolicy {
        overwrite: policy.overwrite || answer == Some(OverrideDecision::Overwrite),
        overwrite_if_same_content: policy.overwrite_if_same_content,
    };
    match sync_into_root(
        store,
        central_dir,
        target.adapter,
        &target.root,
        &skill.source_path,
        &skill.skill_id,
        &skill.skill_name,
        &pair_policy,
        deployed,
        row.identity(),
        now,
    ) {
        Ok(outcome) if answer == Some(OverrideDecision::Overwrite) && outcome.replaced => {
            BatchTargetStatus::Overwritten { outcome }
        }
        Ok(outcome) => BatchTargetStatus::Synced { outcome },
        Err(error) => {
            // Every failure but an unanswered collision settles the row
            // `error` (D9); a collision records nothing until the operator
            // answers the ask (D12).
            if !matches!(error, GlobalSyncError::TargetExists { .. }) {
                record_failed(store, target, skill, row, &error);
            }
            match error {
                GlobalSyncError::ToolNotWritable { .. } => BatchTargetStatus::Skipped {
                    error: CommandError::from(error),
                },
                error => BatchTargetStatus::Failed {
                    error: CommandError::from(error),
                },
            }
        }
    }
}

/// Where the skill belongs in `target`'s folder now: the registry root plus
/// its current name — what every row of the folder is written and recorded at
/// (a name that is not one folder name is refused before a write or record,
/// [`sync_row`]).
fn destination(target: &PlannedToolTarget, skill: &BatchSkill) -> PathBuf {
    target.root.join(&skill.skill_name)
}

/// The operator's answer (D12) that applies to `row`: an override naming the
/// row's own key — the key the ask's report row carried — so an answer reaches
/// exactly the row, and the path, it was asked about. An override naming
/// another key of the same folder applies only where that cannot be ambiguous:
/// the folder has a single row and no override names it exactly. So does one
/// naming a harness the folder serves from elsewhere, when it was taken before any
/// ask (no `path`): an ask's answer is about that harness's own row.
fn answer_for<'p>(
    policy: &'p BatchPolicy,
    skill: &BatchSkill,
    target: &PlannedToolTarget,
    row: &BatchRow,
    rows: &[BatchRow],
    layout: &Placement,
) -> Option<&'p BatchOverride> {
    let for_skill = || {
        policy
            .overrides
            .iter()
            .filter(|o| o.skill_id == skill.skill_id)
    };
    if let Some(exact) = for_skill().find(|o| o.tool_key == row.key) {
        return Some(exact);
    }
    if rows.len() != 1 {
        return None;
    }
    for_skill().find(|o| {
        row_folder(ScopeKind::Global, &o.tool_key) == target.folder_key
            || (o.path.is_none()
                && layout
                    .folder_of(&o.tool_key)
                    .is_some_and(|serving| serving.key == target.folder_key))
    })
}

/// The mode a sync of `target`'s folder tries first — what a row that never
/// materialised records.
fn first_attempt_mode(target: &PlannedToolTarget) -> SyncMode {
    if target.adapter.supports_symlink {
        SyncMode::Symlink
    } else {
        SyncMode::Copy
    }
}

/// A failed sync settles its row here (D9, symmetric with ADR-0002): the row
/// is recorded `error` with the diagnostic chain — a new row at the skill's
/// place in the folder, owning nothing (`synced_at` NULL); an existing one
/// keeps its key, path and ownership. A
/// store failure here is logged: the report row already carries the sync
/// failure, which is what the operator acts on.
fn record_failed(
    store: &SkillStore,
    target: &PlannedToolTarget,
    skill: &BatchSkill,
    row: &BatchRow,
    error: &GlobalSyncError,
) {
    let detail = error.to_string();
    if let Err(err) = store.transition_skill_target(
        &row.identity().id_for_insert(),
        TargetTransition::FailedRecorded {
            skill_id: &skill.skill_id,
            tool: &row.key,
            mode: first_attempt_mode(target),
            target_path: &destination(target, skill).to_string_lossy(),
            error: &detail,
        },
    ) {
        log::warn!(
            "recording the failed sync of {} to {} failed: {err:#}",
            skill.skill_id,
            row.key
        );
    }
}

/// The operator kept the folder in the way (`OverrideDecision::Keep`): the
/// row is recorded `disabled` under its own key — a new row at the skill's
/// place in the folder, a marker owning nothing there; an existing row only
/// flips — and reported `Declined`. A store failure fails
/// the row as report data.
fn record_kept(
    store: &SkillStore,
    target: &PlannedToolTarget,
    skill: &BatchSkill,
    row: &BatchRow,
) -> BatchTargetStatus {
    match store.transition_skill_target(
        &row.identity().id_for_insert(),
        TargetTransition::DisabledRecorded {
            skill_id: &skill.skill_id,
            tool: &row.key,
            mode: first_attempt_mode(target),
            target_path: &destination(target, skill).to_string_lossy(),
        },
    ) {
        Ok(()) => BatchTargetStatus::Declined,
        Err(err) => BatchTargetStatus::Failed {
            error: CommandError::internal(format!("{err:#}")),
        },
    }
}

/// Sync N skills to M tools in one call: the layout under `roots`
/// (`settings::global_placement`) and each key's folder in it
/// ([`plan_batch_tool_targets`]), composed with the deterministic engine
/// ([`sync_skills_to_planned_tools`]). Planning failures, a layout that could not
/// be read included, surface as `Failed` outcomes per skill; the function itself
/// never errors.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
#[allow(clippy::too_many_arguments)]
pub fn sync_skills_to_tools(
    roots: &HostRoots,
    store: &SkillStore,
    central_dir: &Path,
    skills: &[BatchSkill],
    tool_keys: &[String],
    policy: &BatchPolicy,
    now: i64,
    on_progress: impl FnMut(BatchProgress),
) -> Vec<BatchTargetOutcome> {
    mutation_guard::serialized(|| {
        let layout = match settings::global_placement(store, roots) {
            Ok(layout) => layout,
            Err(error) => {
                let error = CommandError::from_anyhow(error);
                return tool_keys
                    .iter()
                    .flat_map(|key| planning_failures(skills, key, &error))
                    .collect();
            }
        };
        sync_skills_to_tools_unlocked(
            &layout,
            store,
            central_dir,
            skills,
            tool_keys,
            policy,
            now,
            on_progress,
        )
    })
}

/// [`sync_skills_to_tools`] over a layout the caller read, for a composite
/// already holding the guard. Unlocked internal seam.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_skills_to_tools_unlocked(
    layout: &Placement,
    store: &SkillStore,
    central_dir: &Path,
    skills: &[BatchSkill],
    tool_keys: &[String],
    policy: &BatchPolicy,
    now: i64,
    on_progress: impl FnMut(BatchProgress),
) -> Vec<BatchTargetOutcome> {
    run_plans(
        layout,
        plan_batch_tool_targets(layout, tool_keys),
        store,
        central_dir,
        skills,
        RowSelection::Stored,
        policy,
        now,
        on_progress,
    )
}

/// Enable's global first sync (`core::skill_disable`): the batch over the
/// folders `plan`'s rows are in (`placement::row_folder`, never the ones serving
/// their harnesses: an unmoved row is brought back where it is), acting on
/// exactly those rows — each recorded under its own key at the skill's place in
/// its folder, a legacy one only where its own harness is installed, as before
/// rows were per folder ([`FirstSyncGrain`] says what the Enable's grain adds).
/// No other stored row of those folders is synced or settled.
///
/// `also` are folders with no row in `plan` to sync as they are. The folders of rows
/// waiting to move come first: of such a row and the one where it belongs, the unmoved
/// one is deployed, and the other waits (`core::live_places`). One the operator has
/// answered about goes before both: a Keep gives its place up, and that decides the
/// other. While every harness is served by its own folder the order is `plan`'s.
/// Unlocked internal seam.
#[allow(clippy::too_many_arguments)]
pub(crate) fn first_sync_rows_unlocked(
    layout: &Placement,
    store: &SkillStore,
    central_dir: &Path,
    skills: &[BatchSkill],
    plan: &[FirstSyncRow],
    also: &[String],
    grain: FirstSyncGrain,
    policy: &BatchPolicy,
    now: i64,
) -> Vec<BatchTargetOutcome> {
    let mut folders: Vec<(bool, String)> = Vec::new();
    for key in plan.iter().map(|row| &row.key).chain(also) {
        let folder = row_folder(ScopeKind::Global, key);
        let to_move = layout.moves_to(key).is_some();
        match folders.iter_mut().find(|(_, known)| *known == folder) {
            Some((moves, _)) => *moves |= to_move,
            None => folders.push((to_move, folder)),
        }
    }
    let answered = |folder: &str| {
        policy.overrides.iter().any(|answer| {
            answer.path.is_some() && row_folder(ScopeKind::Global, &answer.tool_key) == folder
        })
    };
    if layout.any_harness_moves() {
        folders.sort_by_key(|(to_move, folder)| (!answered(folder), !to_move));
    }
    let folders: Vec<String> = folders.into_iter().map(|(_, folder)| folder).collect();
    run_plans(
        layout,
        plan_folder_targets(layout, &folders),
        store,
        central_dir,
        skills,
        RowSelection::FirstSync(plan, grain),
        policy,
        now,
        |_| {},
    )
}

/// Run the batch over `plans`, each planning failure reported per skill.
#[allow(clippy::too_many_arguments)]
fn run_plans(
    layout: &Placement,
    plans: Vec<Result<PlannedToolTarget, (String, GlobalSyncError)>>,
    store: &SkillStore,
    central_dir: &Path,
    skills: &[BatchSkill],
    selection: RowSelection<'_>,
    policy: &BatchPolicy,
    now: i64,
    on_progress: impl FnMut(BatchProgress),
) -> Vec<BatchTargetOutcome> {
    let mut targets: Vec<PlannedToolTarget> = Vec::new();
    let mut outcomes: Vec<BatchTargetOutcome> = Vec::new();
    for plan in plans {
        match plan {
            Ok(target) => targets.push(target),
            Err((tool_key, error)) => {
                let error = CommandError::from(error);
                outcomes.extend(planning_failures(skills, &tool_key, &error));
            }
        }
    }
    outcomes.extend(run_planned(
        layout,
        store,
        central_dir,
        skills,
        &targets,
        selection,
        policy,
        now,
        on_progress,
    ));
    outcomes
}

/// One failed row per skill for a key that could not be planned, mirroring the
/// attempted shape.
fn planning_failures<'a>(
    skills: &'a [BatchSkill],
    tool_key: &'a str,
    error: &'a CommandError,
) -> impl Iterator<Item = BatchTargetOutcome> + 'a {
    skills.iter().map(move |skill| BatchTargetOutcome {
        skill_id: skill.skill_id.clone(),
        skill_name: skill.skill_name.clone(),
        folder_key: row_folder(ScopeKind::Global, tool_key),
        tool_key: tool_key.to_string(),
        status: BatchTargetStatus::Failed {
            error: error.clone(),
        },
    })
}

#[cfg(test)]
#[path = "tests/global_sync.rs"]
mod tests;
