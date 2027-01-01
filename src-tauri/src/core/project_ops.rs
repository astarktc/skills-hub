use anyhow::{bail, Context, Result};
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
use std::path::Path;
use uuid::Uuid;

use super::artifact_removal::{self, RemovalReport, RemovalScope};
use super::environment::expand_home_path_in;
use super::errors::SignalError;
use super::gitignore::{self, IgnoreUpdateOptions};
use super::mutation_guard;
use super::placement::{self, ScopeKind};
use super::project_sync::{self, AssignmentListing};
use super::redeploy::HarnessRekey;
use super::skill_store::{ProjectAggregate, ProjectRecord, ProjectToolRecord, SkillStore};
use super::sync_status::{ProjectSyncStatus, SyncMode, SyncStatus};
use super::tool_adapters;

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectDto {
    pub id: String,
    pub path: String,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub tool_count: usize,
    pub skill_count: usize,
    pub assignment_count: usize,
    pub sync_status: ProjectSyncStatus,
    pub path_exists: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectToolDto {
    pub id: String,
    pub project_id: String,
    pub tool: String,
    /// The project Deployment folder serving `tool` (`core::placement`): the
    /// key its assignment rows carry, so a matrix column reads its cells by it
    /// (Trae and Trae CN share `trae`) and never derives a folder from a path.
    pub folder_key: String,
    /// `tool` is no entry of the project catalog any more (a harness absorbed
    /// into a group since, or a retired one): what it becomes, and what that
    /// waits for (`redeploy::pending_in_project`). Until then it is configured,
    /// and can be dropped, under this very key.
    pub rekey: Option<HarnessRekey>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectSkillAssignmentDto {
    pub id: String,
    pub project_id: String,
    pub skill_id: String,
    pub skill_name: String,
    pub tool: String,
    pub mode: SyncMode,
    /// The folder's displayed status (`placement::FolderFacts::status`:
    /// failure ahead of muted).
    pub status: SyncStatus,
    pub last_error: Option<String>,
    pub synced_at: Option<i64>,
    pub content_hash: Option<String>,
    pub created_at: i64,
    /// The Disabled rule holds on the folder: some row of it is `disabled`
    /// (`placement::FolderFacts::disabled`).
    pub disabled: bool,
    /// Some row of the folder that is not `disabled` owns its artifact — what
    /// a Disable or unassign would remove (`placement::FolderFacts::deployed`;
    /// presentation only).
    pub deployed: bool,
    /// Where the Deployment is recorded, while a redeploy has to move it to the
    /// folder this row is listed under (`redeploy::pending_in_project`): `status`
    /// speaks of that old place. A re-sync does not move it.
    pub pending_move_from: Option<String>,
}

pub fn project_name_from_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

/// The one "this project must exist" lookup. Every project operation and
/// every project command reaches for the record through here, so the typed
/// `NotFound` condition is raised in exactly one place.
pub fn require_project(store: &SkillStore, project_id: &str) -> Result<ProjectRecord> {
    store.get_project_by_id(project_id)?.ok_or_else(|| {
        anyhow::anyhow!(SignalError::NotFound {
            kind: "project".to_string(),
            id: project_id.to_string(),
        })
    })
}

pub fn to_project_dto(record: &ProjectRecord, store: &SkillStore) -> Result<ProjectDto> {
    Ok(project_dto_from_parts(
        record,
        store.project_aggregate(&record.id)?,
    ))
}

/// Compose the wire row from a record and its already-read aggregate, so the
/// listing can build N rows from one grouped read.
fn project_dto_from_parts(record: &ProjectRecord, aggregate: ProjectAggregate) -> ProjectDto {
    ProjectDto {
        id: record.id.clone(),
        path: record.path.clone(),
        name: project_name_from_path(&record.path),
        created_at: record.created_at,
        updated_at: record.updated_at,
        tool_count: aggregate.tool_count,
        skill_count: aggregate.skill_count,
        assignment_count: aggregate.assignment_count,
        sync_status: aggregate.sync_status,
        path_exists: project_folder_exists(record),
    }
}

/// Whether a project's folder is there — the one rule behind the row's
/// `path_exists`, every project sync's "folder not found" skip (assign,
/// toggle-on, Enable, the collision retry, re-sync) and Propagation's
/// `ProjectUnavailable`, so the list and the reports never disagree. Nothing
/// is ever materialised under a project whose folder is missing: syncing
/// would recreate it (`sync_engine` creates parents). Removal is not gated
/// by it: a gone folder's rows can always be unassigned or removed.
pub(crate) fn project_folder_exists(record: &ProjectRecord) -> bool {
    project_root_present(std::path::Path::new(&record.path))
}

/// [`project_folder_exists`] for a resolved project root: an existing
/// directory, never merely an existing path.
pub(crate) fn project_root_present(project_path: &std::path::Path) -> bool {
    project_path.is_dir()
}

/// A project's configured Tools as wire rows; `rekeys` is what a redeploy still
/// has to rename among them (`redeploy::pending_in_project`).
pub fn project_tool_dtos(
    store: &SkillStore,
    rekeys: &HashMap<String, HarnessRekey>,
    project_id: &str,
) -> Result<Vec<ProjectToolDto>> {
    Ok(store
        .list_project_tools(project_id)?
        .into_iter()
        .map(|r| ProjectToolDto {
            id: r.id,
            project_id: r.project_id,
            folder_key: project_sync::project_folder(&r.tool),
            rekey: rekeys.get(&r.tool).cloned(),
            tool: r.tool,
        })
        .collect())
}

/// Everything the project world shows for one project: its row (counts and
/// aggregate status included), its configured Tools, and its reconciled
/// assignments.
///
/// Read-only, and deliberately **not** a mutation entry point: it must run
/// *after* a mutation released the guard, because the reconcile pass inside
/// [`project_sync::list_assignments_with_staleness`] try-locks. Building it
/// inside a critical section would always report `reconciled: false`.
#[derive(Debug)]
pub struct ProjectView {
    pub project: ProjectDto,
    pub tools: Vec<ProjectToolDto>,
    pub assignments: AssignmentListing,
}

pub fn project_view(
    store: &SkillStore,
    rekeys: &HashMap<String, HarnessRekey>,
    project_id: &str,
) -> Result<ProjectView> {
    let record = require_project(store, project_id)?;
    Ok(ProjectView {
        project: to_project_dto(&record, store)?,
        tools: project_tool_dtos(store, rekeys, project_id)?,
        assignments: project_sync::list_assignments_with_staleness(store, project_id)?,
    })
}

/// Register `path` (may start with `~`, expanded against `home`) as a project.
pub fn register_project_path(
    store: &SkillStore,
    home: &Path,
    path: &str,
    now_ms: i64,
) -> Result<ProjectDto> {
    let expanded = expand_home_path_in(home, path)?;
    let canonical = std::fs::canonicalize(&expanded)
        .with_context(|| format!("failed to resolve path: {:?}", expanded))?;

    if !canonical.is_dir() {
        bail!(SignalError::InvalidPath {
            path: canonical.to_string_lossy().to_string(),
            reason: "not_a_directory".to_string(),
        });
    }

    let path_str = canonical.to_string_lossy().to_string();

    if store.get_project_by_path(&path_str)?.is_some() {
        bail!(SignalError::DuplicateProject { path: path_str });
    }

    let record = ProjectRecord {
        id: Uuid::new_v4().to_string(),
        path: path_str,
        created_at: now_ms,
        updated_at: now_ms,
    };
    store.register_project(&record)?;
    to_project_dto(&record, store)
}

/// Remove one configured Tool from a project: a
/// [`RemovalScope::ProjectTool`] plan per row key — the harness's own rows
/// here; [`configure_project_tools_unlocked`] also names the folder's rows
/// when no harness left serves the folder, or none — executed once and
/// merged into one report scoped to `tool`, then this caller's final policy —
/// the project-tool row is removed **only** when every artifact went. A tool
/// whose artifact stayed keeps its row (and its `error` assignment rows) so
/// the operator can retry the same removal; the failures are returned in the
/// report for the caller to raise. No row key: only the tool row goes.
///
/// Rows the plan could not locate an artifact for (unknown tool key, missing
/// skill name) are left alone by the module; an unknown tool key cannot reach
/// here because [`configure_project_tools_unlocked`] rejects it first.
///
/// Unlocked internal seam: callers reach it through an entry point that has
/// already taken the mutation guard (`mutation_guard`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn remove_project_tool_and_artifacts(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    tool: &str,
) -> Result<RemovalReport> {
    remove_project_tool_rows(store, central_dir, project_id, tool, &[tool.to_string()])
}

/// [`remove_project_tool_and_artifacts`] over explicit row keys.
fn remove_project_tool_rows(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    tool: &str,
    row_keys: &[String],
) -> Result<RemovalReport> {
    require_project(store, project_id)?;

    let scope = |tool_key: &str| RemovalScope::ProjectTool {
        project_id: project_id.to_string(),
        tool_key: tool_key.to_string(),
    };
    let mut reports = vec![RemovalReport {
        scope: Some(scope(tool)),
        ..RemovalReport::merge([])
    }];
    for key in row_keys {
        let plan = artifact_removal::plan(store, &scope(key))?;
        reports.push(artifact_removal::execute_unlocked(
            store,
            central_dir,
            plan,
        )?);
    }
    let report = RemovalReport::merge(reports);

    if report.failures().is_empty() {
        store.remove_project_tool(project_id, tool)?;
    } else {
        log::warn!(
            "remove_project_tool_and_artifacts: keeping project tool row {}/{} for retry: {}",
            project_id,
            tool,
            report
        );
    }
    Ok(report)
}

/// Make `tools` the project's configured tool set, then (optionally) update
/// its ignore files. Owns the ordering the ignore writer depends on: patterns
/// are derived from the *persisted* tools, so tools are written first and the
/// managed block is rewritten afterwards — callers cannot get the sequence
/// wrong. Tools already configured keep their records; removed tools go
/// through [`remove_project_tool_and_artifacts`]. Unknown tool keys fail before any
/// write. Returns one [`RemovalReport`] per tool dropped from the set (in
/// persisted order): a tool whose artifact stayed keeps its row for a retry
/// and its report names the path — per-target failures are report data,
/// never an error. The resulting tool list is read through the project view.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// Both composed steps use their unlocked seams — the guard is not reentrant.
pub fn configure_project_tools(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    tools: &[String],
    ignore: Option<IgnoreUpdateOptions>,
) -> Result<Vec<RemovalReport>> {
    mutation_guard::serialized(|| {
        configure_project_tools_unlocked(store, central_dir, project_id, tools, ignore)
    })
}

pub(crate) fn configure_project_tools_unlocked(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
    tools: &[String],
    ignore: Option<IgnoreUpdateOptions>,
) -> Result<Vec<RemovalReport>> {
    require_project(store, project_id)?;
    for tool in tools {
        if tool_adapters::project_adapter_by_key(tool).is_none() {
            bail!(SignalError::UnknownTool { tool: tool.clone() });
        }
    }

    let persisted = store.list_project_tools(project_id)?;
    for tool in tools {
        if !persisted.iter().any(|record| &record.tool == tool) {
            store.add_project_tool(&ProjectToolRecord {
                id: Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                tool: tool.clone(),
            })?;
        }
    }
    // Continue semantics: one tool whose artifacts could not be removed must
    // not stop the others (or the ignore update). Its report is collected;
    // the failures reach the caller as report data once the configuration is
    // otherwise applied.
    let mut removals: Vec<RemovalReport> = Vec::new();
    for record in &persisted {
        if tools.contains(&record.tool) {
            continue;
        }
        // Which rows go with the dropped harness (`placement::is_folder_row`):
        // its own legacy rows always, as before rows were per folder; the
        // folder's rows only when no kept harness still serves the folder
        // (Trae and Trae CN share `.trae/skills`, keyed `trae`).
        // A kept key the project catalog lists no more (a harness absorbed
        // into the group since, a retired one) has its own legacy rows, and
        // is served in the folder by what was assigned since: it holds the
        // folder too, unless the folder's own entry is being dropped, which is
        // the operator taking that folder's Deployments out.
        let folder = project_sync::project_folder(&record.tool);
        let listed = |key: &str| tool_adapters::project_entry_key(key) == key;
        let in_folder = |key: &str| project_sync::project_folder(key) == folder;
        let entry_dropped = persisted
            .iter()
            .any(|row| listed(&row.tool) && in_folder(&row.tool) && !tools.contains(&row.tool));
        let served = tools
            .iter()
            .any(|kept| in_folder(kept) && (listed(kept) || !entry_dropped));
        let mut row_keys: Vec<String> = Vec::new();
        if !(served && placement::is_folder_row(ScopeKind::Project, &record.tool)) {
            row_keys.push(record.tool.clone());
        }
        if !served && folder != record.tool {
            row_keys.push(folder);
        }
        removals.push(remove_project_tool_rows(
            store,
            central_dir,
            project_id,
            &record.tool,
            &row_keys,
        )?);
    }

    if let Some(options) = ignore {
        gitignore::update_for_project_unlocked(store, project_id, options)?;
    }

    Ok(removals)
}

/// Artifact removal for a whole project, then the project record: the
/// [`RemovalScope::Project`] plan, executed once, then this caller's final
/// policy — mirroring the whole-skill rule of ADR-0002: the project row goes
/// only when every artifact went. If any removal failed, the project and its
/// `error` assignment rows are kept and the returned report names what is
/// still on disk (per-target failures are report data, not an error), so a
/// retry can re-plan exactly those paths. `report.record_deleted` is not
/// set for this scope; callers read `report.failures().is_empty()` (or the
/// project's absence) for "the project is gone".
///
/// Assignment rows the plan skipped (no locatable artifact: unknown tool key,
/// no skill name) are deleted with the project — `delete_project` cascades
/// `project_skill_assignments` — because there is nothing left to retry for
/// them.
///
/// Mutation entry point: serialised against every other Sync-target mutation.
/// No composite operation removes a project, so it has no unlocked seam.
pub fn remove_project_and_artifacts(
    store: &SkillStore,
    central_dir: &Path,
    project_id: &str,
) -> Result<RemovalReport> {
    mutation_guard::serialized(|| {
        require_project(store, project_id)?;

        let scope = RemovalScope::Project {
            project_id: project_id.to_string(),
        };
        let plan = artifact_removal::plan(store, &scope)?;
        let report = artifact_removal::execute_unlocked(store, central_dir, plan)?;

        if report.failures().is_empty() {
            store.delete_project(project_id)?;
        } else {
            log::warn!(
                "remove_project_and_artifacts: keeping project {} for retry: {}",
                project_id,
                report
            );
        }
        Ok(report)
    })
}

/// Every project as a wire row. Two grouped queries plus the project read,
/// whatever N is — the counts and status folds arrive from
/// [`SkillStore::project_aggregates`], never per project.
pub fn list_project_dtos(store: &SkillStore) -> Result<Vec<ProjectDto>> {
    let records = store.list_projects()?;
    let mut aggregates = store.project_aggregates()?;
    Ok(records
        .iter()
        .map(|record| {
            let aggregate = aggregates.remove(&record.id).unwrap_or_default();
            project_dto_from_parts(record, aggregate)
        })
        .collect())
}

/// Re-point a project at `new_path` (may start with `~`, expanded against `home`).
pub fn update_project_path(
    store: &SkillStore,
    home: &Path,
    project_id: &str,
    new_path: &str,
    now_ms: i64,
) -> Result<ProjectDto> {
    let expanded = expand_home_path_in(home, new_path)?;
    let canonical = std::fs::canonicalize(&expanded)
        .with_context(|| format!("failed to resolve path: {:?}", expanded))?;

    if !canonical.is_dir() {
        bail!(SignalError::InvalidPath {
            path: canonical.to_string_lossy().to_string(),
            reason: "not_a_directory".to_string(),
        });
    }

    let path_str = canonical.to_string_lossy().to_string();

    // Check for duplicates (different project using this path)
    if let Some(existing) = store.get_project_by_path(&path_str)? {
        if existing.id != project_id {
            bail!(SignalError::DuplicateProject { path: path_str });
        }
    }

    store.update_project_path(project_id, &path_str, now_ms)?;
    let record = require_project(store, project_id)?;
    to_project_dto(&record, store)
}

#[cfg(test)]
#[path = "tests/project_ops.rs"]
mod tests;
