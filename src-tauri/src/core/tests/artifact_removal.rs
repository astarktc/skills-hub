//! Tests for `core::artifact_removal` — the plan/execute/report shape behind
//! every removal scope: one presence rule (a broken symlink is present), one
//! settlement rule (rows deleted on success, kept as `error` on failure —
//! ADR-0002), shared-skills-dir dedupe, and typed per-target report failures.

use crate::core::environment::HostRoots;
use crate::core::removal_fence::central_repo_of;
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::artifact_removal::{
    execute_unlocked, plan, remove_skill, RemovalReport, RemovalScope, RemovalTargetOutcome,
    RemovalTargetStatus, RowRef,
};
use crate::core::errors::{CommandError, SignalError};
use crate::core::project_sync;
use crate::core::skill_store::{
    ProjectRecord, ProjectSkillAssignmentRecord, SkillRecord, SkillStore, SkillTargetRecord,
};
use crate::core::sync_status::{SyncMode, SyncStatus};
use crate::core::tool_adapters::{adapter_by_key, mark_installed_in, skills_dir_in};

#[test]
fn removal_report_keeps_shared_rows_and_classified_failure_on_the_wire() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let error = CommandError::from_anyhow(
        anyhow::Error::new(SignalError::PathOutsideToolDirs {
            path: "refused".into(),
        })
        .context("remove dir"),
    );
    let report = RemovalReport {
        scope: Some(RemovalScope::SkillGlobal {
            skill_id: "s1".into(),
            roots: HostRoots::under_home(Path::new("/home")),
        }),
        targets: vec![RemovalTargetOutcome {
            path: PathBuf::from("refused"),
            rows: vec![
                RowRef::global("t1", "s1", "amp"),
                RowRef::global("t2", "s1", "kimi_cli"),
            ],
            status: RemovalTargetStatus::Failed { error },
        }],
        central_removed: false,
        record_deleted: false,
        cleared_markers: Vec::new(),
        disabled_markers: Vec::new(),
    };
    assert_eq!(report.failed_rows(), 2);
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::json!({
            "targets": [{
                "path": "refused",
                "rows": [
                    { "scope": "global_target", "id": "t1", "skill_id": "s1", "tool": "amp", "folder_key": "amp" },
                    { "scope": "global_target", "id": "t2", "skill_id": "s1", "tool": "kimi_cli", "folder_key": "amp" }
                ],
                "status": { "status": "failed", "error": { "code": "PATH_OUTSIDE_TOOL_DIRS", "path": "refused" } }
            }],
            "central_removed": false,
            "record_deleted": false,
            "cleared_markers": [],
            "disabled_markers": []
        })
    );
}

#[test]
fn merge_preserves_target_order_rows_statuses_and_deletion_flags() {
    let row = RowRef::assignment("a1", "p1", "s1", "pi");
    let first = RemovalReport {
        scope: Some(RemovalScope::Project {
            project_id: "p1".into(),
        }),
        targets: vec![RemovalTargetOutcome {
            path: "first".into(),
            rows: vec![row.clone()],
            status: RemovalTargetStatus::Removed,
        }],
        central_removed: true,
        record_deleted: false,
        cleared_markers: vec![row.clone()],
        disabled_markers: Vec::new(),
    };
    let second = RemovalReport {
        scope: Some(RemovalScope::Skill {
            skill_id: "s1".into(),
            roots: HostRoots::under_home(Path::new("/home")),
        }),
        targets: vec![RemovalTargetOutcome {
            path: "second".into(),
            rows: vec![row.clone(), row.clone()],
            status: RemovalTargetStatus::Failed {
                error: CommandError::Cancelled,
            },
        }],
        central_removed: false,
        record_deleted: true,
        cleared_markers: Vec::new(),
        disabled_markers: vec![row.clone()],
    };
    let expected_targets = serde_json::json!([
        serde_json::to_value(&first.targets[0]).unwrap(),
        serde_json::to_value(&second.targets[0]).unwrap()
    ]);
    let merged = RemovalReport::merge([first, second]);
    assert_eq!(
        serde_json::to_value(&merged.targets).unwrap(),
        expected_targets
    );
    assert_eq!((merged.removed_rows(), merged.failed_rows()), (1, 2));
    assert!(merged.central_removed && merged.record_deleted);
    assert_eq!(merged.cleared_markers, vec![row.clone()]);
    assert_eq!(merged.disabled_markers, vec![row.clone()]);
    assert_eq!(
        serde_json::to_value(&row).unwrap(),
        serde_json::json!({
            "scope": "assignment", "id": "a1", "project_id": "p1", "skill_id": "s1", "tool": "pi",
            "folder_key": crate::core::placement::row_folder(crate::core::placement::ScopeKind::Project, "pi")
        })
    );
    let empty = RemovalReport::merge([]);
    assert!(empty.targets.is_empty());
    assert!(!empty.central_removed && !empty.record_deleted);
}

// The operator-facing unsync entry points are gone (an operator's removal of
// a global target is a Disable, `core::skill_disable`); these helpers plan
// and execute the same scopes with the delete settlement, so the module's
// presence, settlement and fan-out rules stay covered scope by scope.
fn unsync_skill_targets(store: &SkillStore, skill_id: &str) -> anyhow::Result<RemovalReport> {
    let scope = RemovalScope::SkillGlobal {
        skill_id: skill_id.to_string(),
        roots: roots_of(store),
    };
    execute_unlocked(store, &central_repo_of(store), plan(store, &scope)?)
}

fn unsync_all_skill_targets(store: &SkillStore) -> anyhow::Result<RemovalReport> {
    execute_unlocked(
        store,
        &central_repo_of(store),
        plan(
            store,
            &RemovalScope::EveryGlobalTarget {
                roots: roots_of(store),
            },
        )?,
    )
}

/// The host roots of a test whose store lives in `base` (`make_store`):
/// `base/home`, where `home_with` installs Tools and every global target row
/// of these tests lies in a registry skills dir — the managed folders a
/// removal is claimed in (`placement::managed_global_dirs`).
fn roots_of(store: &SkillStore) -> HostRoots {
    HostRoots::under_home(&store.db_path().with_file_name("home"))
}

/// Claude Code's global skills dir under the test's roots (the unix-only
/// link tests build their links in it).
#[cfg(unix)]
fn claude_dir(store: &SkillStore) -> PathBuf {
    skills_dir_in(
        &roots_of(store),
        adapter_by_key("claude_code").expect("adapter"),
    )
}

/// Delete through the entry point, under the test's roots.
fn delete(store: &SkillStore, skill_id: &str) -> anyhow::Result<RemovalReport> {
    remove_skill(store, &central_repo_of(store), &roots_of(store), skill_id)
}

fn unsync_skill_from_tool(
    store: &SkillStore,
    home: &Path,
    skill_id: &str,
    tool_key: &str,
) -> anyhow::Result<RemovalReport> {
    let scope = RemovalScope::SkillTool {
        skill_id: skill_id.to_string(),
        tool_key: tool_key.to_string(),
        roots: HostRoots::under_home(home),
    };
    execute_unlocked(store, &central_repo_of(store), plan(store, &scope)?)
}

fn make_store(base: &Path) -> SkillStore {
    let store = SkillStore::new(base.join("test.db"));
    store.ensure_schema().expect("ensure_schema");
    store
}

fn make_skill_dir(base: &Path, name: &str) -> PathBuf {
    let dir = base.join(name);
    fs::create_dir_all(&dir).expect("create skill dir");
    fs::write(dir.join("SKILL.md"), "# Test Skill\n").expect("write SKILL.md");
    dir
}

fn seed_skill(store: &SkillStore, name: &str, central_path: &Path) -> SkillRecord {
    let skill = SkillRecord {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_string(),
        description: None,
        source_type: "local".to_string(),
        source_ref: None,
        source_subpath: None,
        source_revision: None,
        central_path: central_path.to_string_lossy().to_string(),
        content_hash: None,
        created_at: 1,
        updated_at: 1,
        last_sync_at: None,
        last_seen_at: 1,
        status: "ok".to_string(),
        imported_from_tool: None,
    };
    store.upsert_skill(&skill).expect("upsert skill");
    skill
}

/// Seed a global target row pointing at a real directory on disk, where the
/// registry places it: `tool`'s skills dir under the test's roots.
fn seed_global_target(store: &SkillStore, skill: &SkillRecord, tool: &str) -> PathBuf {
    let adapter = adapter_by_key(tool).expect("adapter");
    let target = skills_dir_in(&roots_of(store), adapter).join(&skill.name);
    seed_global_target_at(store, skill, tool, &target);
    target
}

/// Seed a global target row at an explicit path (shared skills dirs put two
/// rows on one path).
fn seed_global_target_at(store: &SkillStore, skill: &SkillRecord, tool: &str, target: &Path) {
    if target.symlink_metadata().is_err() {
        fs::create_dir_all(target).expect("create global target");
        fs::write(target.join("SKILL.md"), "# synced\n").unwrap();
    }
    store
        .upsert_skill_target(&SkillTargetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            skill_id: skill.id.clone(),
            tool: tool.to_string(),
            target_path: target.to_string_lossy().to_string(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            // What the row deployed: the copy just written (the evidence the
            // occupant check verifies it against).
            content_hash: deployed_identity(target),
        })
        .expect("upsert target");
}

/// The Content identity of the copy at `target`, as a row records it when it
/// deploys one.
fn deployed_identity(target: &Path) -> Option<String> {
    crate::core::content_identity::read(crate::core::content_identity::Source::Directory(target))
}

fn seed_project(store: &SkillStore, base: &Path, name: &str) -> ProjectRecord {
    let dir = base.join(name);
    fs::create_dir_all(&dir).expect("create project dir");
    let project = ProjectRecord {
        id: uuid::Uuid::new_v4().to_string(),
        path: dir.to_string_lossy().to_string(),
        created_at: 1,
        updated_at: 1,
    };
    store.register_project(&project).expect("register project");
    project
}

/// Seed an assignment row with the given status and materialize its
/// project-scope target on disk (a real dir, so removal is observable). The
/// row records a sync of ours (`synced_at`) and the identity of the copy it
/// deployed, so the occupant check finds that artifact its own.
fn seed_assignment(
    store: &SkillStore,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool: &str,
    status: SyncStatus,
) -> PathBuf {
    let adapter = adapter_by_key(tool).expect("adapter");
    let target =
        project_sync::resolve_project_sync_target(Path::new(&project.path), adapter, &skill.name)
            .unwrap()
            .expect("project dir");
    fs::create_dir_all(&target).expect("create project target");
    fs::write(target.join("SKILL.md"), "# synced\n").unwrap();
    store
        .add_project_skill_assignment(&ProjectSkillAssignmentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            skill_name: skill.name.clone(),
            tool: tool.to_string(),
            mode: SyncMode::Copy,
            status,
            last_error: None,
            synced_at: Some(1),
            content_hash: deployed_identity(&target),
            target_path: None,
            created_at: 1,
        })
        .expect("add assignment");
    target
}

fn exists_any(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// A home where `tool` is installed, so the shared-dir group probe finds it.
fn home_with(base: &Path, tools: &[&str]) -> PathBuf {
    let home = base.join("home");
    for tool in tools {
        let adapter = adapter_by_key(tool).expect("adapter");
        mark_installed_in(&HostRoots::under_home(&home), adapter);
    }
    fs::create_dir_all(&home).expect("home");
    home
}

/// Make `dir` unremovable by making its parent read-only. Returns `false`
/// when permissions are not enforced (running as root), so the test can skip.
#[cfg(unix)]
fn make_unremovable(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores permission bits: if we can still unlink, there is nothing
    // to test here.
    if fs::remove_file(dir.join("SKILL.md")).is_ok() {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        return false;
    }
    true
}

#[cfg(unix)]
fn restore_permissions(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
}

// ---------------------------------------------------------------------------
// Planning — pure store reads, one target per path
// ---------------------------------------------------------------------------

#[test]
fn skill_scope_plans_global_and_project_targets_using_project_scope_mapping() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let global = seed_global_target(&store, &skill, "claude_code");
    let project = seed_project(&store, tmp.path(), "proj");
    // pi's global and project mappings diverge — the plan must use the project one.
    let pi = adapter_by_key("pi").unwrap();
    assert_ne!(Some(pi.skills_dir.rel), pi.project_skills_dir);
    let project_target = seed_assignment(&store, &project, &skill, "pi", SyncStatus::Synced);

    let planned = plan(
        &store,
        &RemovalScope::Skill {
            skill_id: skill.id.clone(),
            roots: roots_of(&store),
        },
    )
    .expect("plan");

    assert_eq!(
        planned.skill.as_ref().map(|s| s.id.as_str()),
        Some(skill.id.as_str())
    );
    let paths: Vec<&Path> = planned.targets.iter().map(|t| t.path.as_path()).collect();
    assert_eq!(paths, vec![global.as_path(), project_target.as_path()]);
    assert!(matches!(
        planned.targets[0].rows[0],
        RowRef::GlobalTarget { .. }
    ));
    match &planned.targets[1].rows[0] {
        RowRef::Assignment { project_id, .. } => assert_eq!(project_id, &project.id),
        other => panic!("expected an assignment row, got {other:?}"),
    }
}

#[test]
fn plan_dedupes_a_shared_skills_dir_into_one_target_with_every_member_row() {
    // amp and kimi_cli share ~/.config/agents/skills: one artifact, two rows.
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp"]);
    let central = make_skill_dir(&tmp.path().join("central"), "shared");
    let skill = seed_skill(&store, "shared", &central);
    let shared = home.join(".config/agents/skills/shared");
    seed_global_target_at(&store, &skill, "amp", &shared);
    seed_global_target_at(&store, &skill, "kimi_cli", &shared);

    let planned = plan(
        &store,
        &RemovalScope::SkillGlobal {
            skill_id: skill.id.clone(),
            roots: roots_of(&store),
        },
    )
    .expect("plan");

    assert_eq!(planned.targets.len(), 1, "one path ⇒ one target");
    let mut tools: Vec<&str> = planned.targets[0].rows.iter().map(RowRef::tool).collect();
    tools.sort();
    assert_eq!(tools, vec!["amp", "kimi_cli"]);
    assert!(planned.skill.is_none(), "global scope keeps the skill row");
}

#[test]
fn skill_tool_scope_expands_the_shared_dir_group_and_leaves_other_tools_alone() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp", "claude_code"]);
    let central = make_skill_dir(&tmp.path().join("central"), "grp");
    let skill = seed_skill(&store, "grp", &central);
    let shared = home.join(".config/agents/skills/grp");
    seed_global_target_at(&store, &skill, "amp", &shared);
    seed_global_target_at(&store, &skill, "kimi_cli", &shared);
    let claude = seed_global_target(&store, &skill, "claude_code");

    let planned = plan(
        &store,
        &RemovalScope::SkillTool {
            skill_id: skill.id.clone(),
            tool_key: "amp".to_string(),
            roots: HostRoots::under_home(&home),
        },
    )
    .expect("plan");

    assert_eq!(planned.targets.len(), 1);
    assert_eq!(planned.targets[0].path, shared);
    assert_eq!(planned.targets[0].rows.len(), 2);
    assert!(exists_any(&claude), "another tool's artifact is untouched");
}

/// An undetected Tool has no group to fan out to, so its row is planned
/// alone, by the path the row itself records — no path is derived from the
/// registry for a Tool that is not there.
///
/// The rows here sit under `~/.agents/skills` (a Tool skills dir of its own),
/// so seeding them does not create `~/.cursor` / `~/.config/opencode` and leave those
/// Tools "detected" — every adapter's detect dir is an ancestor of its own
/// skills dir.
#[test]
fn skill_tool_scope_plans_the_row_by_its_stored_path_when_no_group_tool_is_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &[]);
    let central = make_skill_dir(&tmp.path().join("central"), "nope");
    let skill = seed_skill(&store, "nope", &central);
    let orphan = home.join(".agents/skills/nope");
    seed_global_target_at(&store, &skill, "cursor", &orphan);
    // A row for a different (also undetected) tool stays out of the plan.
    seed_global_target_at(
        &store,
        &skill,
        "opencode",
        &home.join(".agents/skills/other"),
    );

    let planned = plan(
        &store,
        &RemovalScope::SkillTool {
            skill_id: skill.id.clone(),
            tool_key: "cursor".to_string(),
            roots: HostRoots::under_home(&home),
        },
    )
    .expect("plan");

    assert_eq!(planned.targets.len(), 1);
    assert_eq!(planned.targets[0].path, orphan);
    assert_eq!(planned.targets[0].rows.len(), 1);
    assert_eq!(planned.targets[0].rows[0].tool(), "cursor");
}

#[test]
fn project_scopes_plan_the_projects_assignments() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "beta");
    let skill = seed_skill(&store, "beta", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let other = seed_project(&store, tmp.path(), "other");
    let claude = seed_assignment(&store, &project, &skill, "claude_code", SyncStatus::Synced);
    let pi = seed_assignment(&store, &project, &skill, "pi", SyncStatus::Pending);
    let elsewhere = seed_assignment(&store, &other, &skill, "claude_code", SyncStatus::Synced);

    let whole_project = plan(
        &store,
        &RemovalScope::Project {
            project_id: project.id.clone(),
        },
    )
    .expect("plan");
    let mut paths: Vec<PathBuf> = whole_project
        .targets
        .iter()
        .map(|t| t.path.clone())
        .collect();
    paths.sort();
    let mut expected = vec![claude.clone(), pi];
    expected.sort();
    assert_eq!(paths, expected, "every assignment row, whatever its status");
    assert!(exists_any(&elsewhere), "another project is untouched");

    let one_tool = plan(
        &store,
        &RemovalScope::ProjectTool {
            project_id: project.id.clone(),
            tool_key: "claude_code".to_string(),
        },
    )
    .expect("plan");
    assert_eq!(
        one_tool
            .targets
            .iter()
            .map(|t| t.path.clone())
            .collect::<Vec<_>>(),
        vec![claude]
    );
}

/// Bulk unassign's scope: every assignment row of one skill in one project,
/// across every Tool (whatever its status) — never another skill's rows in
/// the same project, never the same skill's rows in another project.
#[test]
fn project_skill_scope_plans_every_tool_row_of_one_skill_in_one_project() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "delta");
    let skill = seed_skill(&store, "delta", &central);
    let sibling_central = make_skill_dir(&tmp.path().join("central"), "sibling");
    let sibling = seed_skill(&store, "sibling", &sibling_central);
    let project = seed_project(&store, tmp.path(), "proj");
    let other = seed_project(&store, tmp.path(), "other");
    let claude = seed_assignment(&store, &project, &skill, "claude_code", SyncStatus::Synced);
    let pi = seed_assignment(&store, &project, &skill, "pi", SyncStatus::Error);
    let sibling_row = seed_assignment(
        &store,
        &project,
        &sibling,
        "claude_code",
        SyncStatus::Synced,
    );
    let elsewhere = seed_assignment(&store, &other, &skill, "claude_code", SyncStatus::Synced);

    let planned = plan(
        &store,
        &RemovalScope::ProjectSkill {
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
        },
    )
    .expect("plan");
    let mut paths: Vec<PathBuf> = planned.targets.iter().map(|t| t.path.clone()).collect();
    paths.sort();
    let mut expected = vec![claude.clone(), pi.clone()];
    expected.sort();
    assert_eq!(
        paths, expected,
        "every Tool row of the skill, whatever its status"
    );
    assert!(planned.skill.is_none(), "the skill itself is not removed");

    let report = execute_unlocked(&store, &central_repo_of(&store), planned).expect("execute");
    assert_eq!(report.removed_rows(), 2);
    assert!(!exists_any(&claude) && !exists_any(&pi));
    assert!(
        exists_any(&sibling_row),
        "another skill in the project is untouched"
    );
    assert!(exists_any(&elsewhere), "another project is untouched");
    let left: Vec<String> = store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .into_iter()
        .map(|row| row.skill_id)
        .collect();
    assert_eq!(left, vec![sibling.id.clone()]);
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());
}

/// ADR-0002 at the Project × skill scope: a stuck artifact keeps its row
/// with status `error`, the healthy Tool's row goes.
#[cfg(unix)]
#[test]
fn project_skill_scope_keeps_the_stuck_row_and_removes_the_healthy_one() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "epsilon");
    let skill = seed_skill(&store, "epsilon", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let good = seed_assignment(&store, &project, &skill, "claude_code", SyncStatus::Synced);
    let bad = seed_assignment(&store, &project, &skill, "pi", SyncStatus::Synced);
    if !make_unremovable(&bad) {
        return;
    }

    let planned = plan(
        &store,
        &RemovalScope::ProjectSkill {
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
        },
    )
    .expect("plan");
    let report = execute_unlocked(&store, &central_repo_of(&store), planned).expect("execute");
    restore_permissions(&bad);

    assert_eq!(report.removed_rows(), 1);
    assert_eq!(report.failed_rows(), 1);
    assert!(!exists_any(&good));
    let rows = store
        .list_project_skill_assignments(&project.id)
        .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tool, "pi");
    assert_eq!(rows[0].status, SyncStatus::Error);
    assert!(rows[0].last_error.is_some());
}

#[test]
fn every_global_target_scope_plans_every_skills_global_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = tmp.path().join("central");
    let a = seed_skill(&store, "a", &make_skill_dir(&central, "a"));
    let b = seed_skill(&store, "b", &make_skill_dir(&central, "b"));
    let a_target = seed_global_target(&store, &a, "claude_code");
    let b_target = seed_global_target(&store, &b, "claude_code");
    let project = seed_project(&store, tmp.path(), "proj");
    let project_target = seed_assignment(&store, &project, &a, "claude_code", SyncStatus::Synced);

    let planned = plan(
        &store,
        &RemovalScope::EveryGlobalTarget {
            roots: roots_of(&store),
        },
    )
    .expect("plan");

    let paths: Vec<&Path> = planned.targets.iter().map(|t| t.path.as_path()).collect();
    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&a_target.as_path()));
    assert!(paths.contains(&b_target.as_path()));
    assert!(
        !paths.contains(&project_target.as_path()),
        "global scope never touches project artifacts"
    );
}

#[test]
fn plan_for_a_missing_skill_row_still_lists_orphaned_global_targets() {
    // Legacy shape: skill row gone but a skill_targets row survives.
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "gamma");
    let skill = seed_skill(&store, "gamma", &central);
    let global = seed_global_target(&store, &skill, "claude_code");
    {
        let conn = rusqlite::Connection::open(store.db_path()).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute(
            "DELETE FROM skills WHERE id = ?1",
            rusqlite::params![skill.id],
        )
        .unwrap();
    }

    let planned = plan(
        &store,
        &RemovalScope::Skill {
            skill_id: skill.id.clone(),
            roots: roots_of(&store),
        },
    )
    .expect("plan");
    assert!(planned.skill.is_none());
    assert_eq!(planned.targets.len(), 1);
    assert_eq!(planned.targets[0].path, global);
}

#[test]
fn plan_for_a_skill_with_no_rows_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &[]);

    for scope in [
        RemovalScope::SkillGlobal {
            skill_id: "ghost".to_string(),
            roots: roots_of(&store),
        },
        RemovalScope::SkillTool {
            skill_id: "ghost".to_string(),
            tool_key: "claude_code".to_string(),
            roots: HostRoots::under_home(&home),
        },
        RemovalScope::Project {
            project_id: "ghost".to_string(),
        },
        RemovalScope::EveryGlobalTarget {
            roots: roots_of(&store),
        },
    ] {
        let planned = plan(&store, &scope).expect("plan");
        assert!(planned.targets.is_empty(), "{scope:?} plans nothing");
    }
}

// ---------------------------------------------------------------------------
// Execution — presence rule, settlement rule, per-target outcomes
// ---------------------------------------------------------------------------

/// The link the app wrote, dangling because the Library copy is gone (an
/// Unlocatable skill), still names that copy exactly: it is present, ours,
/// and removed as itself.
#[cfg(unix)]
#[test]
fn a_broken_link_to_the_library_copy_counts_as_present_and_is_removed() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "link");
    let skill = seed_skill(&store, "link", &central);
    let link = claude_dir(&store).join("broken-link");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink(&central, &link).unwrap();
    seed_global_target_at(&store, &skill, "claude_code", &link);
    fs::remove_dir_all(&central).unwrap();
    assert!(!link.exists(), "the link's destination is gone");

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");

    assert!(!exists_any(&link), "the dangling link itself is removed");
    assert_eq!(report.removed_rows(), 1);
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
}

/// A dangling link to anywhere else is nothing the row deployed: it is left
/// in place, reported so, and the row settles (ADR-0007).
#[cfg(unix)]
#[test]
fn a_broken_link_elsewhere_is_left_in_place() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "link");
    let skill = seed_skill(&store, "link", &central);
    let link = claude_dir(&store).join("broken-link");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink(tmp.path().join("does-not-exist"), &link).unwrap();
    seed_global_target_at(&store, &skill, "claude_code", &link);

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");

    assert!(exists_any(&link), "a link the row did not write stays");
    assert!(matches!(
        report.targets[0].status,
        RemovalTargetStatus::LeftInPlace
    ));
    assert_eq!((report.removed_rows(), report.left_in_place_rows()), (0, 1));
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
}

#[test]
fn an_already_absent_artifact_is_a_successful_removal_and_its_row_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "zeta");
    let skill = seed_skill(&store, "zeta", &central);
    let global = seed_global_target(&store, &skill, "claude_code");
    fs::remove_dir_all(&global).unwrap();

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");

    assert!(matches!(
        report.targets[0].status,
        RemovalTargetStatus::Removed
    ));
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
}

#[test]
fn removal_of_a_skill_with_no_rows_reports_nothing_and_still_deletes_the_skill() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "solo");
    let skill = seed_skill(&store, "solo", &central);

    let report = delete(&store, &skill.id).expect("remove");

    assert!(report.targets.is_empty());
    assert_eq!(report.removed_rows(), 0);
    assert!(report.record_deleted && report.central_removed);
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_none());
}

#[test]
fn a_shared_dir_artifact_is_removed_once_and_every_member_row_is_settled() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp"]);
    let central = make_skill_dir(&tmp.path().join("central"), "shared");
    let skill = seed_skill(&store, "shared", &central);
    let shared = home.join(".config/agents/skills/shared");
    seed_global_target_at(&store, &skill, "amp", &shared);
    seed_global_target_at(&store, &skill, "kimi_cli", &shared);

    let report = unsync_skill_from_tool(&store, &home, &skill.id, "amp").expect("unsync");

    assert!(!exists_any(&shared));
    assert_eq!(report.targets.len(), 1, "one artifact, one removal");
    assert_eq!(report.removed_rows(), 2, "both member rows settled");
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_failed_removal_keeps_every_attached_row_with_status_error() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp"]);
    let central = make_skill_dir(&tmp.path().join("central"), "stuck");
    let skill = seed_skill(&store, "stuck", &central);
    let shared = home.join(".config/agents/skills/stuck");
    seed_global_target_at(&store, &skill, "amp", &shared);
    seed_global_target_at(&store, &skill, "kimi_cli", &shared);
    if !make_unremovable(&shared) {
        return; // running as root
    }

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync reports failures");
    restore_permissions(&shared);

    assert_eq!(report.failed_rows(), 2);
    assert_eq!(report.removed_rows(), 0);
    assert_eq!(report.failures().len(), 1);
    assert!(report.failures()[0].starts_with(&format!("{}: ", shared.display())));

    let rows = store.list_skill_targets(&skill.id).expect("rows");
    assert_eq!(rows.len(), 2, "rows are kept, never deleted blind");
    for row in rows {
        assert_eq!(row.status, SyncStatus::Error);
        assert!(row.last_error.is_some(), "the diagnostic is recorded");
    }
}

/// A permission failure is classified at settlement as the typed
/// `REMOVAL_PERMISSION_DENIED` (BACKLOG #76) naming the path, its I/O chain
/// kept as the diagnostic. The persisted row still carries the original
/// diagnostic chain, not JSON.
#[cfg(unix)]
#[test]
fn a_failed_removal_classifies_the_error_after_persisting_its_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp"]);
    let central = make_skill_dir(&tmp.path().join("central"), "stuck");
    let skill = seed_skill(&store, "stuck", &central);
    let shared = home.join(".config/agents/skills/stuck");
    seed_global_target_at(&store, &skill, "amp", &shared);
    if !make_unremovable(&shared) {
        return; // running as root
    }

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync reports failures");
    restore_permissions(&shared);

    assert_eq!(report.targets.len(), 1);
    match &report.targets[0].status {
        RemovalTargetStatus::Failed {
            error: CommandError::RemovalPermissionDenied { path, detail },
        } => {
            assert_eq!(path, &shared.to_string_lossy());
            assert!(detail.contains("Permission denied"), "{detail}");
            let row = store.get_skill_target(&skill.id, "amp").unwrap().unwrap();
            let chain = row.last_error.expect("the chain is recorded");
            assert!(chain.contains(shared.to_str().unwrap()), "{chain}");
            assert!(chain.contains("Permission denied"), "{chain}");
        }
        other => panic!("the stuck artifact must report the typed permission failure: {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn a_failed_project_artifact_keeps_its_assignment_row_with_status_error() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "pstuck");
    let skill = seed_skill(&store, "pstuck", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let target = seed_assignment(&store, &project, &skill, "claude_code", SyncStatus::Synced);
    if !make_unremovable(&target) {
        return;
    }

    let planned = plan(
        &store,
        &RemovalScope::Project {
            project_id: project.id.clone(),
        },
    )
    .expect("plan");
    let report = execute_unlocked(&store, &central_repo_of(&store), planned).expect("execute");
    restore_permissions(&target);

    assert_eq!(report.failed_rows(), 1);
    let rows = store
        .list_project_skill_assignments(&project.id)
        .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, SyncStatus::Error);
    assert!(rows[0].last_error.is_some());
}

/// The artifact is located by the name it was materialised under (the stored
/// `assignment.skill_name`), never the Managed skill's live name — the same
/// rule Propagation and project sync follow, so a rename after assignment
/// leaves nothing behind.
#[test]
fn a_project_artifact_is_removed_under_its_stored_name_after_the_skill_is_renamed() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "gamma");
    let skill = seed_skill(&store, "gamma", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let target = seed_assignment(&store, &project, &skill, "claude_code", SyncStatus::Synced);

    // Finalize never renames today, so the rename is a direct store update.
    let mut renamed = skill.clone();
    renamed.name = "gamma-renamed".to_string();
    store.upsert_skill(&renamed).expect("rename skill");

    let planned = plan(
        &store,
        &RemovalScope::ProjectSkillTool {
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            tool_key: "claude_code".to_string(),
        },
    )
    .expect("plan");
    assert_eq!(
        planned
            .targets
            .iter()
            .map(|t| t.path.clone())
            .collect::<Vec<_>>(),
        vec![target.clone()],
        "planned from the stored name"
    );
    let report = execute_unlocked(&store, &central_repo_of(&store), planned).expect("execute");

    assert_eq!(report.removed_rows(), 1);
    assert!(!exists_any(&target), "the stored-name artifact is gone");
    assert!(
        store
            .list_project_skill_assignments(&project.id)
            .expect("rows")
            .is_empty(),
        "the row went with it"
    );
}

#[cfg(unix)]
#[test]
fn a_partial_failure_isolates_the_healthy_target() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "eta");
    let skill = seed_skill(&store, "eta", &central);
    let good = seed_global_target(&store, &skill, "claude_code");
    let bad = seed_global_target(&store, &skill, "opencode");
    if !make_unremovable(&bad) {
        return;
    }

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");
    restore_permissions(&bad);

    assert!(!exists_any(&good), "the healthy target is still removed");
    assert_eq!(report.removed_rows(), 1);
    assert_eq!(report.failed_rows(), 1);
    assert!(store
        .get_skill_target(&skill.id, "claude_code")
        .unwrap()
        .is_none());
    let kept = store
        .get_skill_target(&skill.id, "opencode")
        .unwrap()
        .expect("failed row kept");
    assert_eq!(kept.status, SyncStatus::Error);
}

/// A stat error that is not `NotFound` must not read as absence: the target
/// may well still be there, so removal is attempted, fails, and the row is
/// kept with Sync status `error` (ADR-0002).
#[cfg(unix)]
#[test]
fn an_unstattable_target_is_treated_as_present_and_keeps_its_row_with_status_error() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "blind");
    let skill = seed_skill(&store, "blind", &central);
    let target = seed_global_target(&store, &skill, "claude_code");
    let parent = target.parent().expect("parent").to_path_buf();
    // A search-permission-less parent makes `symlink_metadata` fail with
    // EACCES rather than NotFound.
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o000)).unwrap();
    if target.symlink_metadata().is_ok() {
        // Root ignores permission bits: there is nothing to test here.
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(report.failed_rows(), 1, "the target reports Failed");
    assert!(
        matches!(
            &report.targets[0].status,
            RemovalTargetStatus::Failed {
                error: CommandError::RemovalPermissionDenied { .. }
            }
        ),
        "a permission-denied stat is the typed permission failure: {report}"
    );
    assert_eq!(report.removed_rows(), 0);
    assert!(exists_any(&target), "the artifact is in fact still there");
    let kept = store
        .get_skill_target(&skill.id, "claude_code")
        .unwrap()
        .expect("row kept, never deleted on a stat error");
    assert_eq!(kept.status, SyncStatus::Error);
    assert!(kept.last_error.is_some());
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

#[test]
fn remove_skill_removes_global_project_central_and_record() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "delta");
    let skill = seed_skill(&store, "delta", &central);
    let global = seed_global_target(&store, &skill, "claude_code");
    let project = seed_project(&store, tmp.path(), "proj");
    let project_target = seed_assignment(&store, &project, &skill, "pi", SyncStatus::Synced);

    let report = delete(&store, &skill.id).expect("remove");

    assert!(!exists_any(&global));
    assert!(!exists_any(&project_target));
    assert!(!central.exists());
    assert!(report.central_removed && report.record_deleted);
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_none());
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
    assert!(store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .is_empty());
    assert!(report.failures().is_empty());
}

#[test]
fn remove_skill_cleans_project_artifacts_before_the_cascade() {
    // If the DB delete ran first, the FK cascade would drop the assignment
    // rows and the project artifact would be unreachable — it must be gone.
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "kappa");
    let skill = seed_skill(&store, "kappa", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let target = seed_assignment(&store, &project, &skill, "windsurf", SyncStatus::Synced);

    delete(&store, &skill.id).expect("remove");

    assert!(!exists_any(&target));
    assert!(store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .is_empty());
}

#[test]
fn remove_skill_with_no_record_sweeps_targets_without_touching_a_central_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "eps");
    let skill = seed_skill(&store, "eps", &central);
    let global = seed_global_target(&store, &skill, "claude_code");
    {
        let conn = rusqlite::Connection::open(store.db_path()).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute(
            "DELETE FROM skills WHERE id = ?1",
            rusqlite::params![skill.id],
        )
        .unwrap();
    }

    let report = delete(&store, &skill.id).expect("remove");

    assert!(!exists_any(&global));
    assert!(
        central.exists(),
        "no skill row ⇒ central path unknown ⇒ untouched"
    );
    assert!(!report.central_removed && !report.record_deleted);
}

#[cfg(unix)]
#[test]
fn remove_skill_keeps_the_skill_and_reports_partial_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "iota");
    let skill = seed_skill(&store, "iota", &central);
    let bad = seed_global_target(&store, &skill, "claude_code");
    if !make_unremovable(&bad) {
        return;
    }

    let report = delete(&store, &skill.id).expect("per-target failure is report data");
    restore_permissions(&bad);

    assert!(!report.record_deleted && !report.central_removed);
    assert_eq!(report.targets.len(), 1);
    assert_eq!(report.targets[0].path, bad);
    assert!(matches!(&report.targets[0].status,
        RemovalTargetStatus::Failed { error: CommandError::RemovalPermissionDenied { path, .. } }
        if path == &bad.to_string_lossy()
    ));
    // ADR-0002: nothing is deleted blind — the skill, its central copy and
    // its row survive so the operator can retry.
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());
    assert!(central.exists());
    let row = store
        .get_skill_target(&skill.id, "claude_code")
        .unwrap()
        .expect("row kept");
    assert_eq!(row.status, SyncStatus::Error);
}

#[test]
fn unsync_skill_targets_leaves_project_artifacts_and_the_skill_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "theta");
    let skill = seed_skill(&store, "theta", &central);
    let global = seed_global_target(&store, &skill, "claude_code");
    let project = seed_project(&store, tmp.path(), "proj");
    let project_target = seed_assignment(&store, &project, &skill, "pi", SyncStatus::Synced);

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");

    assert!(!exists_any(&global));
    assert!(exists_any(&project_target), "project artifact untouched");
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());
    assert!(central.exists());
    assert_eq!(report.removed_rows(), 1);
    assert!(!report.record_deleted);
}

#[test]
fn unsync_all_skill_targets_sweeps_every_skill() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = tmp.path().join("central");
    let a = seed_skill(&store, "a", &make_skill_dir(&central, "a"));
    let b = seed_skill(&store, "b", &make_skill_dir(&central, "b"));
    let a_target = seed_global_target(&store, &a, "claude_code");
    let b_target = seed_global_target(&store, &b, "opencode");

    let report = unsync_all_skill_targets(&store).expect("unsync all");

    assert!(!exists_any(&a_target) && !exists_any(&b_target));
    assert_eq!(report.removed_rows(), 2);
    assert!(store.list_skill_targets(&a.id).unwrap().is_empty());
    assert!(store.list_skill_targets(&b.id).unwrap().is_empty());
    assert!(store.get_skill_by_id(&a.id).unwrap().is_some());
}

/// A row whose Tool is no longer detected is still ours to clean up: the
/// artifact we created and recorded is removed by the row's own stored path
/// and the row is deleted. (Only *derived* paths are off limits for an
/// uninstalled tool.)
#[test]
fn unsync_skill_from_tool_with_an_uninstalled_group_removes_the_rows_own_artifact() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &[]);
    let central = make_skill_dir(&tmp.path().join("central"), "idle");
    let skill = seed_skill(&store, "idle", &central);
    // In Cursor's own skills dir (its managed folder): a `~/.cursor` holding
    // only `skills/` is a skills-only footprint, so Cursor stays uninstalled.
    let target = home.join(".cursor/skills/idle");
    seed_global_target_at(&store, &skill, "cursor", &target);

    let report = unsync_skill_from_tool(&store, &home, &skill.id, "cursor").expect("unsync");

    assert!(!exists_any(&target), "our own recorded artifact is removed");
    assert_eq!(report.targets.len(), 1);
    assert_eq!(report.removed_rows(), 1);
    assert!(store
        .get_skill_target(&skill.id, "cursor")
        .unwrap()
        .is_none());
}

/// ADR-0002's presence rule is unchanged for the orphan path: an artifact
/// that is already gone is a successful removal, so the row goes too — the
/// operator's stuck-row case (24 `cursor` rows whose artifacts were absent).
#[test]
fn unsync_skill_from_tool_with_an_uninstalled_group_deletes_a_row_whose_artifact_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &[]);
    let central = make_skill_dir(&tmp.path().join("central"), "ghosted");
    let skill = seed_skill(&store, "ghosted", &central);
    let target = home.join(".cursor/skills/ghosted");
    seed_global_target_at(&store, &skill, "cursor", &target);
    // Cursor uninstalled: its directory (artifact included) is gone, exactly
    // the operator's 24 stuck `cursor` rows.
    fs::remove_dir_all(home.join(".cursor")).expect("artifact already gone");

    let report = unsync_skill_from_tool(&store, &home, &skill.id, "cursor").expect("unsync");

    assert_eq!(report.targets.len(), 1, "the row is still planned");
    assert_eq!(report.removed_rows(), 1);
    assert!(store
        .get_skill_target(&skill.id, "cursor")
        .unwrap()
        .is_none());
}

/// Trusting the row's own path does not weaken the registry's deletion
/// fence: a stored path outside every Tool skills dir is still refused, and
/// a refusal keeps the row (nothing is planned, nothing is settled).
#[test]
fn unsync_skill_from_tool_with_an_uninstalled_group_refuses_a_path_outside_tool_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &[]);
    let central = make_skill_dir(&tmp.path().join("central"), "stray");
    let skill = seed_skill(&store, "stray", &central);
    let outside = tmp.path().join("elsewhere/stray");
    seed_global_target_at(&store, &skill, "cursor", &outside);

    let err = unsync_skill_from_tool(&store, &home, &skill.id, "cursor")
        .expect_err("outside every tool dir");

    match err.downcast_ref::<SignalError>() {
        Some(SignalError::PathOutsideToolDirs { path }) => {
            assert_eq!(path, &outside.to_string_lossy().to_string())
        }
        other => panic!("expected PathOutsideToolDirs, got {other:?}"),
    }
    assert!(exists_any(&outside), "a refused path is never removed");
    assert!(store
        .get_skill_target(&skill.id, "cursor")
        .unwrap()
        .is_some());
}

/// Regression guard for the normal path: when the Tool *is* detected the
/// group fan-out is unchanged — the shared artifact is removed once and
/// every member row settles, orphan handling notwithstanding.
#[test]
fn unsync_skill_from_tool_with_an_installed_group_still_fans_out_across_the_group() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp"]);
    let central = make_skill_dir(&tmp.path().join("central"), "grouped");
    let skill = seed_skill(&store, "grouped", &central);
    let shared = home.join(".config/agents/skills/grouped");
    seed_global_target_at(&store, &skill, "amp", &shared);
    seed_global_target_at(&store, &skill, "kimi_cli", &shared);

    let report = unsync_skill_from_tool(&store, &home, &skill.id, "kimi_cli").expect("unsync");

    assert!(!exists_any(&shared));
    assert_eq!(report.targets.len(), 1, "one shared artifact");
    assert_eq!(report.removed_rows(), 2, "both member rows settled");
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Physical admission (BACKLOG #107): a removal acts on the entry its path
// physically names — the parent resolved through any alias, the leaf never —
// and never inside the central library.
// ---------------------------------------------------------------------------

/// A central skill with a nested file, so "intact" covers more than one level.
fn central_skill_with_nested(base: &Path, name: &str) -> PathBuf {
    let dir = make_skill_dir(&base.join("central"), name);
    fs::create_dir_all(dir.join("nested")).unwrap();
    fs::write(dir.join("nested").join("keep"), "central bytes").unwrap();
    dir
}

#[cfg(unix)]
fn assert_central_intact(dir: &Path) {
    assert_eq!(
        fs::read_to_string(dir.join("SKILL.md")).expect("central SKILL.md survives"),
        "# Test Skill\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("nested").join("keep")).expect("nested bytes survive"),
        "central bytes"
    );
}

/// The 1.3.2 review's differential probe: a Tool's skills dir that is a link
/// onto the central repo makes the recorded target's *real* leaf the central
/// skill itself. Delete refuses it with the typed refusal, keeps the skill,
/// its central bytes and the row (`error`), and never touches the alias.
#[cfg(unix)]
#[test]
fn a_real_leaf_under_a_parent_aliased_onto_the_central_repo_is_refused_and_central_survives() {
    use crate::core::errors::RemovalRefusal;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = central_skill_with_nested(tmp.path(), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let tool_dir = tmp.path().join("tools").join("claude_code");
    fs::create_dir_all(tool_dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("central"), &tool_dir).unwrap();
    let target = tool_dir.join("alpha");
    seed_global_target_at(&store, &skill, "claude_code", &target);

    let report = delete(&store, &skill.id).expect("delete settles as report data");

    assert_central_intact(&central);
    assert!(
        tool_dir
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink(),
        "the alias itself stays"
    );
    assert!(
        !report.central_removed && !report.record_deleted,
        "{report}"
    );
    match &report.targets[..] {
        [RemovalTargetOutcome {
            status:
                RemovalTargetStatus::Failed {
                    error:
                        CommandError::RemovalRefused {
                            path,
                            reason: RemovalRefusal::CentralLibrary,
                            ..
                        },
                },
            ..
        }] => assert_eq!(path, &target.to_string_lossy()),
        other => panic!("expected the central-library refusal, got {other:?}"),
    }
    let rows = store.list_skill_targets(&skill.id).unwrap();
    assert_eq!(rows.len(), 1, "the row is kept");
    assert_eq!(rows[0].status, SyncStatus::Error);
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());
}

/// The same alias seen from a Project: a project's Tool dir linked onto the
/// central repo is refused for the assignment's artifact too.
#[cfg(unix)]
#[test]
fn a_project_artifact_under_a_dir_aliased_onto_the_central_repo_is_refused() {
    use crate::core::errors::RemovalRefusal;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = central_skill_with_nested(tmp.path(), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let target = seed_assignment(&store, &project, &skill, "claude_code", SyncStatus::Synced);
    // The row deployed a copy of the central bytes, so through the alias the
    // central copy itself passes the occupant check: the fence still refuses.
    let row = &store.list_project_skill_assignments(&project.id).unwrap()[0];
    store
        .transition_assignment(
            &row.id,
            crate::core::skill_store::AssignmentTransition::SyncCompleted {
                mode: SyncMode::Copy,
                target_path: &target.to_string_lossy(),
                synced_at: 1,
                content_hash: deployed_identity(&central).as_deref(),
            },
        )
        .unwrap();
    // Replace the project's Tool dir with a link onto the central repo.
    let tool_dir = target.parent().unwrap().to_path_buf();
    fs::remove_dir_all(&tool_dir).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("central"), &tool_dir).unwrap();

    let scope = RemovalScope::Project {
        project_id: project.id.clone(),
    };
    let report = execute_unlocked(
        &store,
        &central_repo_of(&store),
        plan(&store, &scope).unwrap(),
    )
    .unwrap();

    assert_central_intact(&central);
    assert!(
        matches!(
            &report.targets[0].status,
            RemovalTargetStatus::Failed {
                error: CommandError::RemovalRefused {
                    reason: RemovalRefusal::CentralLibrary,
                    ..
                }
            }
        ),
        "{report}"
    );
    let rows = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(rows[0].status, SyncStatus::Error);
}

/// A leaf *link* under an aliased parent is removed as itself: the link entry
/// goes from the directory the alias names, its referent (the central skill)
/// and the alias stay. Referent safety is unchanged by physical admission.
#[cfg(unix)]
#[test]
fn a_leaf_link_under_an_aliased_parent_is_removed_and_its_referent_survives() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = central_skill_with_nested(tmp.path(), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let real_dir = tmp.path().join("dotfiles").join("skills");
    fs::create_dir_all(&real_dir).unwrap();
    // The operator keeps Claude Code's skills dir in their dotfiles: the
    // managed folder is claimed through its alias.
    let tool_dir = claude_dir(&store);
    fs::create_dir_all(tool_dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real_dir, &tool_dir).unwrap();
    std::os::unix::fs::symlink(&central, real_dir.join("alpha")).unwrap();
    let target = tool_dir.join("alpha");
    seed_global_target_at(&store, &skill, "claude_code", &target);

    let report = unsync_skill_targets(&store, &skill.id).expect("unsync");

    assert_eq!(
        (report.removed_rows(), report.failed_rows()),
        (1, 0),
        "{report}"
    );
    assert!(
        !exists_any(&real_dir.join("alpha")),
        "the link entry is gone"
    );
    assert!(tool_dir
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert_central_intact(&central);
    assert!(store.list_skill_targets(&skill.id).unwrap().is_empty());
}

/// Review finding 1 (BACKLOG #107): on a case-insensitive volume a recorded
/// target spelled `ALPHA` under a Tool dir linked onto the central repo is
/// the central `alpha`. The removal is refused — never `Removed` with the
/// central bytes gone — and the row is kept `error`. The library here is a
/// historical one (the configured repo is elsewhere), so the recorded copy's
/// own physical identity is what refuses it, not the repo's subtree.
#[cfg(unix)]
#[test]
fn a_case_variant_target_under_an_aliased_tool_dir_never_removes_the_central_copy() {
    use crate::core::errors::RemovalRefusal;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = central_skill_with_nested(tmp.path(), "alpha");
    if !tmp.path().join("central").join("ALPHA").exists() {
        eprintln!("case-sensitive volume: the variant names another entry");
        return;
    }
    let skill = seed_skill(&store, "alpha", &central);
    let tool_dir = tmp.path().join("tools").join("claude_code");
    fs::create_dir_all(tool_dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("central"), &tool_dir).unwrap();
    seed_global_target_at(&store, &skill, "claude_code", &tool_dir.join("ALPHA"));
    let scope = RemovalScope::SkillGlobal {
        skill_id: skill.id.clone(),
        roots: roots_of(&store),
    };
    let configured_elsewhere = tmp.path().join("moved-library");

    let report = execute_unlocked(&store, &configured_elsewhere, plan(&store, &scope).unwrap())
        .expect("report data");

    assert_central_intact(&central);
    assert!(
        matches!(
            &report.targets[0].status,
            RemovalTargetStatus::Failed {
                error: CommandError::RemovalRefused {
                    reason: RemovalRefusal::CentralLibrary,
                    ..
                }
            }
        ),
        "{report}"
    );
    let row = store
        .get_skill_target(&skill.id, "claude_code")
        .unwrap()
        .expect("row kept");
    assert_eq!(row.status, SyncStatus::Error);
}

/// Review finding 3 (BACKLOG #107): the configured central repo is protected
/// whole. A recorded target that physically is an *unrecorded* folder of the
/// repo (an acquisition's staging folder) through a Tool dir linked onto it
/// is refused; the folder's bytes survive.
#[cfg(unix)]
#[test]
fn an_unrecorded_folder_of_the_central_repo_is_never_removed_through_an_alias() {
    use crate::core::errors::RemovalRefusal;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central_dir = central_repo_of(&store);
    let central = central_skill_with_nested(tmp.path(), "alpha");
    assert_eq!(central.parent(), Some(central_dir.as_path()));
    let staging = central_dir.join(".staging-acquisition");
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("keep"), "acquired bytes").unwrap();
    let skill = seed_skill(&store, "staging", &central);
    let tool_dir = tmp.path().join("tools").join("claude_code");
    fs::create_dir_all(tool_dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&central_dir, &tool_dir).unwrap();
    seed_global_target_at(
        &store,
        &skill,
        "claude_code",
        &tool_dir.join(".staging-acquisition"),
    );

    let report = unsync_skill_targets(&store, &skill.id).expect("report data");

    assert_eq!(
        fs::read_to_string(staging.join("keep")).expect("staging bytes survive"),
        "acquired bytes"
    );
    assert!(
        matches!(
            &report.targets[0].status,
            RemovalTargetStatus::Failed {
                error: CommandError::RemovalRefused {
                    reason: RemovalRefusal::CentralLibrary,
                    ..
                }
            }
        ),
        "{report}"
    );
}

/// Review finding 4 (BACKLOG #76): Delete's last step — the central copy —
/// failing for lack of permission is the typed `REMOVAL_PERMISSION_DENIED`
/// naming the copy, like every other removal's, not an untyped `OTHER`. The
/// skill and its record survive for a retry.
#[cfg(unix)]
#[test]
fn a_central_copy_permission_failure_is_typed() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = central_skill_with_nested(tmp.path(), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    // The copy's own folder read-only: its files cannot be unlinked.
    fs::set_permissions(&central, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::remove_file(central.join("SKILL.md")).is_ok() {
        fs::set_permissions(&central, fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipped: permissions are not enforced for this user");
        return;
    }

    let result = delete(&store, &skill.id);
    fs::set_permissions(&central, fs::Permissions::from_mode(0o755)).unwrap();

    let error = CommandError::from_anyhow(result.expect_err("the copy stays"));
    match error {
        CommandError::RemovalPermissionDenied { path, detail } => {
            assert_eq!(path, central.to_string_lossy());
            assert!(detail.contains("Permission denied"), "{detail}");
        }
        other => panic!("expected the typed permission failure, got {other:?}"),
    }
    // What the read-only folder holds directly cannot have gone (deeper
    // levels may, in the OS's own order).
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());
    assert!(central.join("SKILL.md").is_file());
}

/// Removal reports keep every raw row for settlement and name each row's
/// Deployment folder (`RowRef.folder_key`, the backend's answer): rows written
/// once per shared-dir sibling — owned rows on one artifact, and a marker that
/// owns nothing — all name one folder, so a reader counts one Deployment.
#[test]
fn removal_rows_and_markers_name_the_deployment_folder_they_describe() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp", "kimi_cli"]);
    let central = make_skill_dir(&tmp.path().join("central"), "shared");
    let skill = seed_skill(&store, "shared", &central);
    let shared = home.join(".config/agents/skills/shared");
    seed_global_target_at(&store, &skill, "amp", &shared);
    seed_global_target_at(&store, &skill, "kimi_cli", &shared);
    let project = seed_project(&store, tmp.path(), "proj");
    for (tool, owned) in [("trae", true), ("trae_cn", false)] {
        store
            .add_project_skill_assignment(&ProjectSkillAssignmentRecord {
                id: format!("pa-{tool}"),
                project_id: project.id.clone(),
                skill_id: skill.id.clone(),
                skill_name: skill.name.clone(),
                tool: tool.to_string(),
                mode: SyncMode::Symlink,
                status: SyncStatus::Synced,
                last_error: None,
                synced_at: owned.then_some(1),
                content_hash: None,
                target_path: None,
                created_at: 1,
            })
            .unwrap();
    }
    fs::create_dir_all(Path::new(&project.path).join(".trae/skills/shared")).unwrap();

    let report = execute_unlocked(
        &store,
        &central_repo_of(&store),
        plan(
            &store,
            &RemovalScope::Skill {
                skill_id: skill.id.clone(),
                roots: roots_of(&store),
            },
        )
        .unwrap(),
    )
    .unwrap();

    let folders = |rows: &[RowRef]| -> Vec<(String, String)> {
        rows.iter()
            .map(|row| match row {
                RowRef::GlobalTarget {
                    tool, folder_key, ..
                }
                | RowRef::Assignment {
                    tool, folder_key, ..
                } => (tool.clone(), folder_key.clone()),
            })
            .collect()
    };
    let target_rows: Vec<(String, String)> = report
        .targets
        .iter()
        .flat_map(|t| folders(&t.rows))
        .collect();
    assert_eq!(
        target_rows,
        vec![
            ("amp".to_string(), "amp".to_string()),
            ("kimi_cli".to_string(), "amp".to_string()),
            ("trae".to_string(), "trae".to_string()),
        ],
        "raw row keys kept, one folder named"
    );
    assert_eq!(
        folders(&report.cleared_markers),
        vec![("trae_cn".to_string(), "trae".to_string())]
    );
    assert_eq!(
        serde_json::to_value(&report.cleared_markers[0]).unwrap()["folder_key"],
        "trae"
    );
}

// ---------------------------------------------------------------------------
// The in-use rule: never remove an artifact another live row outside the
// operation records (release 1.3.5 review, Astra finding 1)
// ---------------------------------------------------------------------------

/// The target's one status, when it is `KeptInUse`: the other rows' keys.
fn kept_by(report: &RemovalReport) -> Vec<String> {
    assert_eq!(report.targets.len(), 1, "{report}");
    match &report.targets[0].status {
        RemovalTargetStatus::KeptInUse { by } => by.clone(),
        other => panic!("expected kept in use, got {other:?}"),
    }
}

/// A second live assignment row of `tool` describing the artifact the
/// `like` row deployed (a pre-1.3.5 per-harness row on one project folder).
fn seed_sibling_assignment(store: &SkillStore, like: &ProjectSkillAssignmentRecord, tool: &str) {
    store
        .add_project_skill_assignment(&ProjectSkillAssignmentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            tool: tool.to_string(),
            ..like.clone()
        })
        .expect("add sibling assignment");
}

/// The project-scope equivalent: two live assignment rows recording one
/// artifact, one of them dropped by a removal keyed to its own harness
/// (configure tools dropping Kimi Code). The artifact stays for the other row,
/// the dropped row is removed, the other row is untouched; the project's own
/// removal, with both rows in scope, still takes it.
#[test]
fn a_project_removal_keeps_an_artifact_another_live_assignment_records() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let shared = seed_assignment(&store, &project, &skill, "amp", SyncStatus::Synced);
    let amp = store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .remove(0);
    seed_sibling_assignment(&store, &amp, "kimi_cli");

    let kimi_scope = RemovalScope::ProjectTool {
        project_id: project.id.clone(),
        tool_key: "kimi_cli".to_string(),
    };
    let report = execute_unlocked(
        &store,
        &central_repo_of(&store),
        plan(&store, &kimi_scope).unwrap(),
    )
    .unwrap();

    assert_eq!(kept_by(&report), vec!["amp".to_string()]);
    assert_eq!(report.kept_in_use_rows(), 1);
    assert!(shared.join("SKILL.md").is_file(), "Amp's artifact stays");
    let rows = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(rows.len(), 1, "Kimi's row is removed");
    let left = &rows[0];
    assert_eq!(
        (
            &left.id,
            &left.tool,
            left.status,
            left.synced_at,
            &left.content_hash
        ),
        (
            &amp.id,
            &amp.tool,
            amp.status,
            amp.synced_at,
            &amp.content_hash
        ),
        "Amp's row is left exactly as it was"
    );

    let report = execute_unlocked(
        &store,
        &central_repo_of(&store),
        plan(
            &store,
            &RemovalScope::Project {
                project_id: project.id.clone(),
            },
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        (report.removed_rows(), report.kept_in_use_rows()),
        (1, 0),
        "{report}"
    );
    assert!(!exists_any(&shared));
}

/// A disabled or never-materialised row records nothing: it never keeps an
/// artifact another row's removal takes.
#[test]
fn a_row_without_a_live_claim_never_keeps_an_artifact() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = make_skill_dir(&tmp.path().join("central"), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let shared = seed_assignment(&store, &project, &skill, "amp", SyncStatus::Synced);
    let amp = store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .remove(0);
    store
        .add_project_skill_assignment(&ProjectSkillAssignmentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            tool: "kimi_cli".to_string(),
            status: SyncStatus::Disabled,
            synced_at: None,
            ..amp.clone()
        })
        .unwrap();

    let report = execute_unlocked(
        &store,
        &central_repo_of(&store),
        plan(
            &store,
            &RemovalScope::ProjectTool {
                project_id: project.id.clone(),
                tool_key: "amp".to_string(),
            },
        )
        .unwrap(),
    )
    .unwrap();

    assert_eq!(
        (report.removed_rows(), report.kept_in_use_rows()),
        (1, 0),
        "{report}"
    );
    assert!(!exists_any(&shared));
}

/// The match is physical too: another live row recording the same entry
/// through an aliased folder (Claude Code's skills dir linked onto Amp's)
/// keeps it, although no path is spelled the same.
#[cfg(unix)]
#[test]
fn an_artifact_another_live_row_records_through_an_alias_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let home = home_with(tmp.path(), &["amp", "claude_code"]);
    let central = make_skill_dir(&tmp.path().join("central"), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let amp_target = seed_global_target(&store, &skill, "amp");
    let claude = claude_dir(&store);
    std::os::unix::fs::symlink(amp_target.parent().unwrap(), &claude).unwrap();
    seed_global_target_at(&store, &skill, "claude_code", &claude.join("alpha"));

    let report = unsync_skill_from_tool(&store, &home, &skill.id, "amp").unwrap();

    assert_eq!(kept_by(&report), vec!["claude_code".to_string()]);
    assert!(amp_target.join("SKILL.md").is_file());
    assert!(store.get_skill_target(&skill.id, "amp").unwrap().is_none());
    assert_eq!(
        store
            .get_skill_target(&skill.id, "claude_code")
            .unwrap()
            .unwrap()
            .status,
        SyncStatus::Synced
    );
}

#[test]
fn a_kept_in_use_target_crosses_the_wire_with_the_other_rows_keys() {
    let report = RemovalReport {
        scope: None,
        targets: vec![RemovalTargetOutcome {
            path: PathBuf::from("shared"),
            rows: vec![RowRef::global("t2", "s1", "kimi_cli")],
            status: RemovalTargetStatus::KeptInUse {
                by: vec!["amp".into()],
            },
        }],
        central_removed: false,
        record_deleted: false,
        cleared_markers: Vec::new(),
        disabled_markers: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&report.targets[0].status).unwrap(),
        serde_json::json!({ "status": "kept_in_use", "by": ["amp"] })
    );
    assert!(report.failures().is_empty());
    assert!(report.to_string().contains("kept: still used by amp"));
}

/// A row stored under a retired key (round 20 Q6) is OpenClaw's until the
/// redeploy rewrites it: Delete finds its artifact at the recorded place, in
/// both scopes, though OpenClaw itself is not on the machine. As an unknown
/// key its project row was never planned, and its folder orphaned.
#[test]
fn delete_removes_what_a_retired_harness_key_still_records() {
    let tmp = tempfile::tempdir().unwrap();
    let store = make_store(tmp.path());
    let central = central_skill_with_nested(tmp.path(), "alpha");
    let skill = seed_skill(&store, "alpha", &central);
    let project = seed_project(&store, tmp.path(), "proj");
    let home = home_with(tmp.path(), &[]);
    let copy_at = |path: &Path| {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("SKILL.md"), "# deployed\n").unwrap();
    };
    let global = home.join(".clawdbot/skills/alpha");
    copy_at(&global);
    store
        .upsert_skill_target(&SkillTargetRecord {
            id: "t-clawdbot".to_string(),
            skill_id: skill.id.clone(),
            tool: "clawdbot".to_string(),
            target_path: global.to_string_lossy().into_owned(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: deployed_identity(&global),
        })
        .unwrap();
    let in_project = Path::new(&project.path).join(".moltbot/skills/alpha");
    copy_at(&in_project);
    store
        .add_project_skill_assignment(&ProjectSkillAssignmentRecord {
            id: "a-moltbot".to_string(),
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            skill_name: "alpha".to_string(),
            tool: "moltbot".to_string(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: deployed_identity(&in_project),
            created_at: 1,
            target_path: Some(in_project.to_string_lossy().into_owned()),
        })
        .unwrap();

    let report = remove_skill(
        &store,
        &central_repo_of(&store),
        &HostRoots::under_home(&home),
        &skill.id,
    )
    .unwrap();

    assert!(report.record_deleted, "{report}");
    assert!(!exists_any(&global) && !exists_any(&in_project));
}
