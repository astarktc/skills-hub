//! Disable / Enable: the operator's durable "not on this Tool".
//!
//! **Disabled** (see `CONTEXT.md`) is a Sync-target state at two grains:
//!
//! * **per (skill, folder)**, global scope only: the Deployment folder the named
//!   harness's row is in, else the one serving it ([`folder_named`]), has its
//!   artifact removed and its row kept with Sync status `disabled` — a folder
//!   with no row yet gets a
//!   `disabled` marker row keyed by the folder, so a Tool the skill was never
//!   on can be switched off before a Deploy reaches it. A marker, like every
//!   row a Disable settled, has no claim on its path
//!   (`SkillTargetRecord::owns_artifact`: only a successful sync of ours,
//!   recorded as `synced_at`, makes one, and a successful Disable gives it
//!   up), so no removal (Delete included) touches that path
//!   and no re-sync overwrites it, even after a failed Enable turned the row
//!   `error`; a marker is admitted only once the Tool's shared artifact
//!   settled;
//! * **per skill**: every global target *and* every project assignment of the
//!   skill is removed and kept `disabled`, and `skills.disabled_at` records
//!   "off everywhere until enabled" — a new assignment made meanwhile is
//!   recorded `disabled` too (`project_sync`).
//!
//! Every automatic pass — Propagation, the global sync
//! batch (hence Onboarding import's first sync), project sync, reconcile and
//! target relocation — skips a disabled target and reports it `Skipped`, never
//! `Failed`. Nothing but [`enable_targets`] re-materialises it.
//!
//! Two rules decide everything here:
//!
//! 1. **Removal goes through `artifact_removal`.** Disable plans the existing
//!    scopes (`SkillTool`; `SkillGlobal` + one `ProjectSkill` per project) and
//!    executes them with [`Settlement::Disable`]: a row flips to `disabled`
//!    only after its artifact is gone — removed, already absent, or never its
//!    own (a folder that took its path is left in place, ADR-0007) — and then
//!    gives its claim on the path up, so nothing that appears there later is
//!    ever its to remove; a failed removal keeps the row `error` and its claim
//!    (ADR-0002) so the operator can retry. A row owning no artifact (never
//!    materialised, e.g. `error` after a failed Enable) flips to `disabled`
//!    with no path touched. This module never removes a path.
//! 2. **Enable is a first sync again.** It clears the marker and re-syncs
//!    through the existing batches — `global_sync` for global targets (the
//!    disabled rows in scope are deleted and carried to the batch as an
//!    in-memory first-sync plan of their own keys, so it records each afresh
//!    under its own key, in the folder that row is in — not the one serving its
//!    harness, which only the redeploy moves it to — and touches no other row of
//!    their folders) and
//!    `project_sync::first_sync_assignments_unlocked` for assignments — with
//!    overwrite off, so `TARGET_EXISTS` can occur and is report data. A
//!    global pair whose folder is in the way stays `disabled` until the
//!    operator answers the one overwrite ask (D12) — the retry is the same
//!    scope with per-pair decisions ([`enable_targets_with`]); any other
//!    failed pair is the batch's `error` row; an assignment keeps its row
//!    `error` and is retried through `project_sync::resolve_collisions`.
//!    Rows a pre-1.4.0 app wrote once per shared-dir sibling are each their
//!    own row here: nothing is lent or settled between them.
//!
//! Both answer with report types that cross the wire as themselves:
//! [`RemovalReport`] for Disable, [`EnableReport`] for Enable. Only a store
//! failure or an unknown skill / Tool fails the whole operation.
//!
//! Locking: [`disable_targets`] and [`enable_targets`] are mutation entry
//! points (they take the guard); everything they call is an unlocked seam.
//! Enable of a whole skill does not lift a *pair* disable recorded before the
//! skill was disabled separately: both are the same `disabled` row, so the
//! skill grain re-enables every disabled row of the skill.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Result;
use uuid::Uuid;

use super::artifact_removal::{self, RemovalPlan, RemovalReport, RemovalScope, RowRef, Settlement};
use super::environment::HostRoots;
use super::errors::{CommandError, SignalError};
use super::global_sync::{
    first_sync_rows_unlocked, BatchOverride, BatchPolicy, BatchSkill, BatchTargetOutcome,
    BatchTargetStatus, FirstSyncGrain, FirstSyncRow, GlobalSyncError,
};
use super::live_places::LivePlaces;
use super::mutation_guard;
use super::placement::{self, row_folder, Placement, ScopeKind};
use super::project_sync::{first_sync_assignments_unlocked, ProjectSyncReport};
use super::settings::{self, PlacementSettings};
use super::skill_store::{SkillRecord, SkillStore, SkillTargetRecord, TargetTransition};
use super::sync_status::SyncStatus;
use super::tool_adapters::{adapter_by_key, skills_dir_in};

/// What the operator asked to disable or enable. Crosses the wire as itself:
/// `{ kind: "skill_tool", skill_id, tool }`, `{ kind: "skill", skill_id }`
/// or `{ kind: "skills", skill_ids }`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DisableScope {
    /// One (skill, folder) pair at global scope: `tool` names a harness (or a
    /// folder key), and the Deployment folder its row is in, else the one serving
    /// it, is what turns off — one folder, one row (`core::placement`).
    SkillTool { skill_id: String, tool: String },
    /// One skill, everywhere: global targets and project assignments.
    Skill { skill_id: String },
    /// Several skills at skill grain, in order. An id with no skill row is
    /// dropped (the listing that produced it may be stale).
    Skills { skill_ids: Vec<String> },
}

/// What Enable re-synced.
#[derive(Debug, Default, serde::Serialize, specta::Type)]
pub struct EnableReport {
    /// Global targets, as the global sync batch reported them (a first sync:
    /// `TARGET_EXISTS` is a `failed` row, a skill-disabled pair a `skipped`
    /// `TARGET_DISABLED`).
    pub global: Vec<BatchTargetOutcome>,
    /// Project assignments re-synced by a skill-grain Enable.
    pub projects: ProjectSyncReport,
}

/// Disable `scope`: remove its artifacts and keep their rows `disabled`.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn disable_targets(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    scope: &DisableScope,
    now: i64,
) -> Result<RemovalReport> {
    mutation_guard::serialized(|| disable_unlocked(store, central_dir, roots, scope, now))
}

/// Enable `scope`: clear the Disabled marker and re-sync as a first sync.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// Without overrides — the first Enable; test fixtures' door (the command
/// always states its overrides through [`enable_targets_with`]).
#[cfg(test)]
pub fn enable_targets(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    scope: &DisableScope,
    now: i64,
) -> Result<EnableReport> {
    enable_targets_with(store, central_dir, roots, scope, &[], now)
}

/// [`enable_targets`] carrying the operator's answers to the overwrite ask
/// (D12) for global pairs whose first sync met a folder in the way: the ask
/// is raised over the first Enable's `TARGET_EXISTS` rows, and its retry is
/// the same scope again with per-pair decisions — `Overwrite` replaces the
/// folder, `Keep` leaves the pair `disabled` and reports it `Declined`.
/// Project assignments are retried through `project_sync`'s collision
/// resolution (their rows are `error`, not `disabled`).
///
/// Mutation entry point: serialised against every other Sync-target mutation.
pub fn enable_targets_with(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    scope: &DisableScope,
    overrides: &[BatchOverride],
    now: i64,
) -> Result<EnableReport> {
    mutation_guard::serialized(|| enable_unlocked(store, central_dir, roots, scope, overrides, now))
}

// ---------------------------------------------------------------------------
// Disable
// ---------------------------------------------------------------------------

fn disable_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    scope: &DisableScope,
    now: i64,
) -> Result<RemovalReport> {
    match scope {
        DisableScope::SkillTool { skill_id, tool } => {
            let skill = require_skill(store, skill_id)?;
            disable_pair(store, central_dir, roots, &skill, tool)
        }
        DisableScope::Skill { skill_id } => {
            let skill = require_skill(store, skill_id)?;
            disable_skill(store, central_dir, roots, &skill, now)
        }
        DisableScope::Skills { skill_ids } => {
            let mut reports = Vec::new();
            for skill_id in skill_ids {
                if let Some(skill) = store.get_skill_by_id(skill_id)? {
                    reports.push(disable_skill(store, central_dir, roots, &skill, now)?);
                }
            }
            Ok(RemovalReport::merge(reports))
        }
    }
}

/// The global folder `tool` names for this skill: the harness's own while the
/// skill has a row there — the redeploy has not moved it, so that row is the
/// harness's Deployment — else the one serving it, where its row is once moved and
/// where a deploy would reach it. An unknown key stands for itself.
fn folder_named(
    store: &SkillStore,
    layout: &Placement,
    skill_id: &str,
    tool: &str,
) -> Result<String> {
    let own = row_folder(ScopeKind::Global, tool);
    if has_folder_row(store, skill_id, &own)? {
        return Ok(own);
    }
    Ok(layout
        .folder_of(tool)
        .map_or(own, |serving| serving.key.to_string()))
}

/// Whether the skill has any row describing the global folder `folder`.
fn has_folder_row(store: &SkillStore, skill_id: &str, folder: &str) -> Result<bool> {
    Ok(store
        .list_skill_targets(skill_id)?
        .iter()
        .any(|row| row_folder(ScopeKind::Global, &row.tool) == folder))
}

/// One pair: plan the `SkillTool` scope over the folder `tool` names
/// ([`folder_named`]), settle removed rows `disabled`, and record a marker row
/// for the folder when it had none.
fn disable_pair(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    skill: &SkillRecord,
    tool: &str,
) -> Result<RemovalReport> {
    let layout = settings::global_placement(store, roots)?;
    let folder = folder_named(store, &layout, &skill.id, tool)?;
    let entry = adapter_by_key(&folder);
    let has_row = has_folder_row(store, &skill.id, &folder)?;
    // A marker needs the registry to say where the target would be; a stored
    // row of an unknown Tool still carries its own path.
    if entry.is_none() && !has_row {
        anyhow::bail!(SignalError::UnknownTool {
            tool: tool.to_string(),
        });
    }

    let plan = artifact_removal::plan_under(
        store,
        &RemovalScope::SkillTool {
            skill_id: skill.id.clone(),
            tool_key: folder.clone(),
            roots: roots.clone(),
        },
        Some(&layout),
    )?;
    let mut report = execute_disable(store, central_dir, plan)?;

    if let (Some(entry), false) = (entry, has_row) {
        // Admitted only when the folder's artifact settled: a failed removal
        // keeps a row `error` with the artifact still where this folder's
        // harnesses read it, so a `disabled` marker would assert what is
        // false. A retry that removes it records the marker then. The row may
        // also have appeared meanwhile; it is never overwritten.
        if report.failed_rows() == 0 && !has_folder_row(store, &skill.id, &folder)? {
            let target_path = skills_dir_in(roots, entry).join(&skill.name);
            let mode = placement::folder_mode(ScopeKind::Global, &folder).first_attempt();
            let id = Uuid::new_v4().to_string();
            store.transition_skill_target(
                &id,
                TargetTransition::DisabledRecorded {
                    skill_id: &skill.id,
                    tool: &folder,
                    mode,
                    target_path: &target_path.to_string_lossy(),
                },
            )?;
            report
                .disabled_markers
                .push(RowRef::global(&id, &skill.id, &folder));
        }
    }
    Ok(report)
}

/// One skill everywhere: its global targets, then one `ProjectSkill` scope per
/// project it is assigned in, each executed with the Disable settlement; then
/// the skill-level marker. The marker records the operator's intent and is
/// set even when a removal failed — the failed rows stay `error` (retryable
/// by disabling again) and no automatic pass re-materialises the rest.
fn disable_skill(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    skill: &SkillRecord,
    now: i64,
) -> Result<RemovalReport> {
    let mut reports = vec![execute_disable(
        store,
        central_dir,
        artifact_removal::plan(
            store,
            &RemovalScope::SkillGlobal {
                skill_id: skill.id.clone(),
                roots: roots.clone(),
            },
        )?,
    )?];
    let projects: BTreeSet<String> = store
        .list_project_skill_assignments_by_skill(&skill.id)?
        .into_iter()
        .map(|assignment| assignment.project_id)
        .collect();
    for project_id in projects {
        let plan = artifact_removal::plan(
            store,
            &RemovalScope::ProjectSkill {
                project_id,
                skill_id: skill.id.clone(),
            },
        )?;
        reports.push(execute_disable(store, central_dir, plan)?);
    }
    if store.skill_disabled_at(&skill.id)?.is_none() {
        store.set_skill_disabled_at(&skill.id, Some(now))?;
    }
    Ok(RemovalReport::merge(reports))
}

/// Execute a plan with the Disable settlement, after dropping rows that are
/// already `disabled`: disabling twice is a no-op, and the report counts only
/// the targets and markers this call settled.
fn execute_disable(
    store: &SkillStore,
    central_dir: &Path,
    mut plan: RemovalPlan,
) -> Result<RemovalReport> {
    let mut markers = Vec::with_capacity(plan.markers.len());
    for marker in plan.markers.drain(..) {
        if !row_is_disabled(store, &marker)? {
            markers.push(marker);
        }
    }
    plan.markers = markers;
    for target in &mut plan.targets {
        target.retain_rows(|row| Ok(!row_is_disabled(store, row)?))?;
    }
    plan.targets.retain(|target| !target.rows.is_empty());
    artifact_removal::execute_settling_unlocked(store, central_dir, plan, Settlement::Disable)
}

fn row_is_disabled(store: &SkillStore, row: &RowRef) -> Result<bool> {
    let status = match row {
        RowRef::GlobalTarget { skill_id, tool, .. } => store
            .get_skill_target(skill_id, tool)?
            .map(|record| record.status),
        RowRef::Assignment {
            project_id,
            skill_id,
            tool,
            ..
        } => store
            .get_project_skill_assignment(project_id, skill_id, tool)?
            .map(|record| record.status),
    };
    Ok(status == Some(SyncStatus::Disabled))
}

// ---------------------------------------------------------------------------
// Enable
// ---------------------------------------------------------------------------

fn enable_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    scope: &DisableScope,
    overrides: &[BatchOverride],
    now: i64,
) -> Result<EnableReport> {
    // Read once; what is detected is read per skill (`settings::global_layout`).
    let placing = &settings::placement_settings(store)?;
    match scope {
        DisableScope::SkillTool { skill_id, tool } => {
            let skill = require_skill(store, skill_id)?;
            let layout = settings::global_layout(placing, roots);
            enable_pair(store, central_dir, &layout, &skill, tool, overrides, now)
        }
        DisableScope::Skill { skill_id } => {
            let skill = require_skill(store, skill_id)?;
            enable_skill(store, central_dir, roots, placing, &skill, overrides, now)
        }
        DisableScope::Skills { skill_ids } => {
            let mut report = EnableReport::default();
            for skill_id in skill_ids {
                if let Some(skill) = store.get_skill_by_id(skill_id)? {
                    let one =
                        enable_skill(store, central_dir, roots, placing, &skill, overrides, now)?;
                    report.global.extend(one.global);
                    report.projects.absorb(one.projects);
                }
            }
            Ok(report)
        }
    }
}

/// One pair. A skill disabled at skill grain stays off: only a skill-grain
/// Enable lifts that, so the pair is reported skipped and nothing changes.
///
/// Otherwise what it reaches depends on what `tool` names:
///
/// - a **folder** (its key): every row of it, and the rows of the harnesses it serves
///   that are still in a folder of their own;
/// - a **harness** another folder serves: its own row, and the serving folder's as that
///   harness's place. Never a row another harness still has elsewhere: that one was
///   turned off by itself. With no row of its own, the serving folder is where the
///   harness is turned on, whether a marker there keeps it off or it has no row yet.
///
/// A key that is both (`claude_code`) names the folder. In each folder reached every
/// `disabled` row is taken out of the store and planned for a first sync under its own
/// key ([`take_disabled`]), as Enable always cleared and re-synced them, and one with
/// none but a failed row (a Disable that did not finish) is synced as it is. With
/// neither anywhere, the folder `tool` names ([`folder_named`]) is synced as an ordinary
/// first sync. Of a row waiting to move and the one where it belongs only one is
/// deployed (`core::live_places`).
fn enable_pair(
    store: &SkillStore,
    central_dir: &Path,
    layout: &Placement,
    skill: &SkillRecord,
    tool: &str,
    overrides: &[BatchOverride],
    now: i64,
) -> Result<EnableReport> {
    let folder = folder_named(store, layout, &skill.id, tool)?;
    if store.skill_disabled_at(&skill.id)?.is_some() {
        return Ok(EnableReport {
            global: vec![BatchTargetOutcome {
                skill_id: skill.id.clone(),
                skill_name: skill.name.clone(),
                tool_key: folder.clone(),
                folder_key: folder.clone(),
                status: BatchTargetStatus::Skipped {
                    error: CommandError::from(GlobalSyncError::TargetDisabled {
                        tool_key: folder.clone(),
                    }),
                },
            }],
            projects: ProjectSyncReport::default(),
        });
    }
    let (taken, also) = if layout.any_harness_moves() {
        take_reached(store, layout, skill, tool, &folder)?
    } else {
        let in_folder = |key: &str| row_folder(ScopeKind::Global, key) == folder;
        (take_disabled(store, &skill.id, in_folder)?, Vec::new())
    };
    let also = match taken.is_empty() && also.is_empty() {
        true => vec![folder],
        false => also,
    };
    Ok(EnableReport {
        global: first_sync_global(
            store,
            central_dir,
            layout,
            skill,
            &taken,
            &also,
            FirstSyncGrain::Pair,
            overrides,
            now,
        ),
        projects: ProjectSyncReport::default(),
    })
}

/// What an Enable of `tool` reaches while another folder serves some harness
/// ([`enable_pair`]): the disabled rows, taken out of the store, and the keys of the
/// failed ones in a folder with none.
fn take_reached(
    store: &SkillStore,
    layout: &Placement,
    skill: &SkillRecord,
    tool: &str,
    folder: &str,
) -> Result<(Vec<SkillTargetRecord>, Vec<String>)> {
    // Read before any row is taken out: a failed read must not lose one.
    let rows = store.list_skill_targets(&skill.id)?;
    let serving = layout.harness(tool).map(|harness| harness.folder_key);
    let own = row_folder(ScopeKind::Global, tool);
    let names_harness = serving.is_some_and(|serving| serving != own);
    // The serving folder, where that harness has its place: not for one nothing
    // installed reaches.
    let served_in = serving.filter(|_| names_harness && layout.row_reachable(tool));
    let elsewhere = LivePlaces::of(layout, &skill.name, &[], &rows, &[]);
    let reached = |key: &str| {
        let row_is_in = row_folder(ScopeKind::Global, key);
        if names_harness {
            row_is_in == own || (served_in == Some(row_is_in.as_str()) && !elsewhere.to_move(key))
        } else {
            row_is_in == folder || layout.moves_to(key) == Some(folder)
        }
    };
    let of_status = |status: SyncStatus| {
        rows.iter()
            .filter(move |row| row.status == status)
            .map(|row| row.tool.as_str())
            .filter(|key| reached(key))
    };
    let turned_off: BTreeSet<String> = of_status(SyncStatus::Disabled)
        .map(|key| row_folder(ScopeKind::Global, key))
        .collect();
    let failed = of_status(SyncStatus::Error)
        .filter(|key| !turned_off.contains(&row_folder(ScopeKind::Global, key)))
        .map(str::to_string)
        .collect();
    Ok((take_disabled(store, &skill.id, reached)?, failed))
}

/// Take every `disabled` global row of the skill whose key `wanted`
/// selects out of the store — a successful Disable removed its artifact, and
/// the batch records it afresh, as Enable always did — answering the rows as
/// they were (what [`first_sync_global`] restores when the batch records
/// nothing for one).
fn take_disabled(
    store: &SkillStore,
    skill_id: &str,
    wanted: impl Fn(&str) -> bool,
) -> Result<Vec<SkillTargetRecord>> {
    let mut taken = Vec::new();
    for row in store.list_skill_targets(skill_id)? {
        if row.status != SyncStatus::Disabled || !wanted(&row.tool) {
            continue;
        }
        store.delete_skill_target(skill_id, &row.tool)?;
        taken.push(row);
    }
    Ok(taken)
}

/// The in-memory first-sync plan that carries each taken row's identity (its
/// own key and its id) to the batch, so the batch re-records exactly those
/// rows, under the ids they had, and never another row of their folders.
fn first_sync_plan(taken: &[SkillTargetRecord]) -> Vec<FirstSyncRow> {
    taken
        .iter()
        .map(|row| FirstSyncRow {
            skill_id: row.skill_id.clone(),
            key: row.tool.clone(),
            id: row.id.clone(),
            path: row.target_path.clone().into(),
        })
        .collect()
}

/// One skill: clear the skill-level marker, then re-sync every disabled row —
/// the global ones through the batch ([`take_disabled`] first), the
/// assignments through `project_sync` — each row by itself. What is detected is
/// read here, right before the global rows: a skill enabled before this one may have
/// changed it.
fn enable_skill(
    store: &SkillStore,
    central_dir: &Path,
    roots: &HostRoots,
    placing: &PlacementSettings,
    skill: &SkillRecord,
    overrides: &[BatchOverride],
    now: i64,
) -> Result<EnableReport> {
    store.set_skill_disabled_at(&skill.id, None)?;

    let taken = take_disabled(store, &skill.id, |_| true)?;
    let assignments: Vec<_> = store
        .list_project_skill_assignments_by_skill(&skill.id)?
        .into_iter()
        .filter(|assignment| assignment.status == SyncStatus::Disabled)
        .collect();

    Ok(EnableReport {
        global: if taken.is_empty() {
            Vec::new()
        } else {
            first_sync_global(
                store,
                central_dir,
                &settings::global_layout(placing, roots),
                skill,
                &taken,
                &[],
                FirstSyncGrain::Skill,
                overrides,
                now,
            )
        },
        projects: first_sync_assignments_unlocked(store, central_dir, &assignments, now)?,
    })
}

/// The global sync batch as a first sync: overwrite off, identical content
/// replaced silently (the same policy as every operator-initiated sync),
/// plus the operator's per-row answers to an earlier ask for this skill —
/// each bound to the path its ask showed (`BatchOverride::path`). `taken`
/// are the rows [`take_disabled`] took out of the store for this sync, each
/// synced under its own key; `also`, the folders with none to sync as they are.
#[allow(clippy::too_many_arguments)]
fn first_sync_global(
    store: &SkillStore,
    central_dir: &Path,
    layout: &Placement,
    skill: &SkillRecord,
    taken: &[SkillTargetRecord],
    also: &[String],
    grain: FirstSyncGrain,
    overrides: &[BatchOverride],
    now: i64,
) -> Vec<BatchTargetOutcome> {
    let skills = [BatchSkill {
        skill_id: skill.id.clone(),
        skill_name: skill.name.clone(),
        source_path: std::path::PathBuf::from(&skill.central_path),
    }];
    let policy = BatchPolicy {
        overwrite: false,
        overwrite_if_same_content: true,
        overrides: overrides
            .iter()
            .filter(|o| o.skill_id == skill.id)
            .cloned()
            .collect(),
    };
    let outcomes = first_sync_rows_unlocked(
        layout,
        store,
        central_dir,
        &skills,
        &first_sync_plan(taken),
        also,
        grain,
        &policy,
        now,
    );
    // A folder in the way is asked about, never recorded as a failure (D9);
    // until the operator answers, the row keeps the state it was enabled from:
    // `disabled`, re-recorded as a marker owning nothing at that path (the
    // taken row was deleted so the batch could record afresh), under the id
    // it had. Any other failed row the batch recorded nothing for — a stale
    // answer (its asked path is no longer the row's destination) or a name
    // that is not one folder name, both refused before anything was touched —
    // is restored exactly as it was taken: still `disabled`, same id, same
    // path. So is one the batch found off after all, and one that waits: deployed, it
    // would double a Deployment the redeploy has yet to move (`core::live_places`). Any
    // other failure is the batch's own `error` row.
    //
    // A row that was there and was not taken (a failed removal's, still `error`) is
    // not this Enable's to turn off: a question leaves it as it was, its claim
    // included (ADR-0002), and only the answer settles it. While every harness is
    // served by its own folder that one is still recorded `disabled`, as it always
    // was: the shared-folder preference is what this Enable's reach came with.
    let not_ours = |key: &str| {
        layout.any_harness_moves()
            && taken.iter().all(|row| row.tool != key)
            && !matches!(store.get_skill_target(&skill.id, key), Ok(None))
    };
    for outcome in &outcomes {
        let error = match &outcome.status {
            BatchTargetStatus::Failed { error }
            | BatchTargetStatus::Skipped {
                error:
                    error @ (CommandError::RedeployPending { .. } | CommandError::TargetDisabled { .. }),
            } => error,
            _ => continue,
        };
        let taken_row = taken
            .iter()
            .find(|row| row.skill_id == skill.id && row.tool == outcome.tool_key);
        let restored = match error {
            CommandError::TargetExists { .. } if not_ours(&outcome.tool_key) => Ok(()),
            CommandError::TargetExists { path, .. } => store.transition_skill_target(
                &taken_row
                    .map(|row| row.id.clone())
                    .unwrap_or_else(|| Uuid::new_v4().to_string()),
                TargetTransition::DisabledRecorded {
                    skill_id: &skill.id,
                    tool: &outcome.tool_key,
                    mode: placement::folder_mode(ScopeKind::Global, &outcome.folder_key)
                        .first_attempt(),
                    target_path: path,
                },
            ),
            _ => match taken_row {
                Some(row) => match store.get_skill_target(&skill.id, &row.tool) {
                    Ok(None) => store.transition_skill_target(
                        &row.id,
                        TargetTransition::DisabledRecorded {
                            skill_id: &row.skill_id,
                            tool: &row.tool,
                            mode: row.mode,
                            target_path: &row.target_path,
                        },
                    ),
                    Ok(Some(_)) => Ok(()),
                    Err(err) => Err(err),
                },
                None => Ok(()),
            },
        };
        if let Err(err) = restored {
            log::warn!(
                "keeping {} disabled on {} after its first sync failed: {err:#}",
                skill.id,
                outcome.tool_key
            );
        }
    }
    outcomes
}

fn require_skill(store: &SkillStore, skill_id: &str) -> Result<SkillRecord> {
    store.get_skill_by_id(skill_id)?.ok_or_else(|| {
        anyhow::anyhow!(SignalError::NotFound {
            kind: "skill".to_string(),
            id: skill_id.to_string(),
        })
    })
}

#[cfg(test)]
#[path = "tests/skill_disable.rs"]
mod tests;
