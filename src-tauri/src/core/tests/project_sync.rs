use crate::core::removal_fence::central_repo_of;
use crate::core::sync_status::{SyncMode, SyncStatus};
use std::fs;
use std::path::Path;

use crate::core::project_sync;
use crate::core::skill_store::{ProjectRecord, SkillRecord, SkillStore, SkillTargetRecord};

fn make_store() -> (tempfile::TempDir, SkillStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = SkillStore::new(dir.path().join("test.db"));
    store.ensure_schema().expect("ensure_schema");
    (dir, store)
}

fn make_skill_dir(base: &Path, name: &str) -> std::path::PathBuf {
    let dir = base.join(name);
    fs::create_dir_all(&dir).expect("create skill dir");
    fs::write(dir.join("SKILL.md"), "# Test Skill\nTest content.").expect("write SKILL.md");
    dir
}

/// A copy-only tool key with a project folder of its own: Deep Agents Code,
/// the shipped copy-only harness (`.deepagents/skills`). A project folder's
/// deploy capability is placement's (`placement::capability_entry`), so a
/// copy-only shadow of a group constituent would be served by the group's
/// link-mode `.agents/skills` folder and never exercise copy bookkeeping.
fn copy_only_tool() -> &'static str {
    let key = "deep_agents_code";
    assert!(
        !crate::core::tool_adapters::adapter_by_key(key)
            .expect("deep agents adapter")
            .supports_symlink,
        "test premise: Deep Agents Code is copy-only"
    );
    key
}

/// A listing whose reconcile pass actually ran.
///
/// The mutation guard is process-global and `cargo test` runs tests in
/// parallel, so on the global guard an unlucky call can legitimately return
/// `reconciled: false` (another test's mutation was in flight). A private
/// guard makes "no mutation in flight" true for this listing alone, so the
/// reconcile pass runs deterministically; the skip path has its own test.
fn list_reconciled(
    store: &SkillStore,
    project_id: &str,
) -> Vec<crate::core::skill_store::ProjectSkillAssignmentRecord> {
    let listing = crate::core::mutation_guard::with_private_guard(|| {
        project_sync::list_assignments_with_staleness(store, project_id)
    })
    .expect("list should succeed");
    assert!(listing.reconciled, "the reconcile pass ran");
    listing.assignments.into_iter().map(|f| f.row).collect()
}

fn register_project_and_skill(
    store: &SkillStore,
    project_path: &str,
    skill_name: &str,
    skill_central_path: &str,
) -> (ProjectRecord, SkillRecord) {
    let now = 1000i64;
    let project = ProjectRecord {
        id: uuid::Uuid::new_v4().to_string(),
        path: project_path.to_string(),
        created_at: now,
        updated_at: now,
    };
    store.register_project(&project).unwrap();

    let skill = SkillRecord {
        id: uuid::Uuid::new_v4().to_string(),
        name: skill_name.to_string(),
        description: None,
        source_type: "local".to_string(),
        source_ref: None,
        source_subpath: None,
        source_revision: None,
        central_path: skill_central_path.to_string(),
        content_hash: None,
        created_at: now,
        updated_at: now,
        last_sync_at: None,
        last_seen_at: now,
        status: "ok".to_string(),
        imported_from_tool: None,
    };
    store.upsert_skill(&skill).unwrap();

    (project, skill)
}

#[test]
fn assign_creates_symlink() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "test-skill");
    let project_dir = tmpdir.path().join("my-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "test-skill",
        &skill_dir.to_string_lossy(),
    );

    let result = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    );
    let record = result.expect("assign_and_sync should succeed");

    assert_eq!(record.status, SyncStatus::Synced);
    assert_eq!(record.mode, SyncMode::Symlink);
    assert!(
        record.content_hash.is_none(),
        "symlink mode should not store content_hash"
    );
    assert!(record.synced_at.is_some());

    // Verify filesystem: target should exist and be a symlink
    let target = project_dir.join(".claude/skills/test-skill");
    assert!(target.exists(), "target should exist");
    assert!(
        target.symlink_metadata().unwrap().file_type().is_symlink(),
        "target should be a symlink"
    );
}

#[test]
fn assign_stores_hash_for_copy() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "copy-skill");
    let project_dir = tmpdir.path().join("copy-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "copy-skill",
        &skill_dir.to_string_lossy(),
    );

    let tool = copy_only_tool();
    let result = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        tool,
        2000,
    );
    let record = result.expect("assign_and_sync should succeed");

    assert_eq!(record.status, SyncStatus::Synced);
    assert_eq!(record.mode, SyncMode::Copy);
    assert!(
        record.content_hash.is_some(),
        "copy mode should store content_hash"
    );
    let hash = record.content_hash.unwrap();
    assert!(!hash.is_empty(), "content_hash should be non-empty");

    // Verify filesystem: target should exist and NOT be a symlink
    let target = project_dir.join(".deepagents/skills/copy-skill");
    assert!(target.exists(), "target should exist");
    assert!(
        !target.symlink_metadata().unwrap().file_type().is_symlink(),
        "target should NOT be a symlink for a copy-only tool"
    );
}

#[test]
fn assign_records_error_on_sync_failure() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let project_dir = tmpdir.path().join("err-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    // Use a non-existent source path for the skill: sync fails in every mode.
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "missing-skill",
        "/nonexistent/path/to/skill",
    );

    let result = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "cursor",
        2000,
    );
    let record = result.expect("assign_and_sync should return Ok even on sync failure");

    assert_eq!(record.status, SyncStatus::Error);
    assert!(record.last_error.is_some(), "should have an error message");
}

#[test]
fn unassign_removes_symlink() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "unsync-skill");
    let project_dir = tmpdir.path().join("unsync-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "unsync-skill",
        &skill_dir.to_string_lossy(),
    );

    // First assign
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    let target = project_dir.join(".claude/skills/unsync-skill");
    assert!(target.exists(), "target should exist after assign");

    // Now unassign
    project_sync::unassign_and_remove_artifacts(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
    )
    .expect("unassign should succeed");

    assert!(!target.exists(), "target should not exist after unassign");

    // DB record should be gone
    let assignment = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap();
    assert!(assignment.is_none(), "DB record should be deleted");
}

#[test]
fn unassign_target_not_found_cleans_db() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "ghost-skill");
    let project_dir = tmpdir.path().join("ghost-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "ghost-skill",
        &skill_dir.to_string_lossy(),
    );

    // Assign to create DB record and symlink
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    // Manually delete the target path (simulates external removal)
    let target = project_dir.join(".claude/skills/ghost-skill");
    if target.symlink_metadata().is_ok() {
        fs::remove_file(&target).ok();
        fs::remove_dir_all(&target).ok();
    }
    assert!(
        !target.exists() && target.symlink_metadata().is_err(),
        "target should be deleted"
    );

    // Unassign should gracefully clean up the DB record
    project_sync::unassign_and_remove_artifacts(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
    )
    .expect("unassign should succeed even when target is gone");

    let assignment = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap();
    assert!(assignment.is_none(), "DB record should be deleted");
}

/// Make the *parent* of `target` read-only so a symlink at `target` cannot
/// be unlinked. Returns `false` when permissions are not enforced (root), so
/// the caller can skip.
#[cfg(unix)]
fn lock_parent(target: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let parent = target.parent().expect("target has a parent");
    fs::set_permissions(parent, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::remove_file(target).is_ok() {
        // Root ignores the mode bits; nothing to test.
        fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();
        return false;
    }
    true
}

#[cfg(unix)]
fn unlock_parent(target: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let parent = target.parent().expect("target has a parent");
    fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();
}

/// ADR-0002 at project scope: the row that locates a stuck artifact is kept
/// with Sync status `error`, and the caller's final policy turns the report's
/// failure into the already-classified target error naming the path.
#[cfg(unix)]
#[test]
fn unassign_failure_keeps_the_row_as_error_and_reports_the_path() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "stuck-skill");
    let project_dir = tmpdir.path().join("stuck-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "stuck-skill",
        &skill_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    let target = project_dir.join(".claude/skills/stuck-skill");
    if !lock_parent(&target) {
        return; // running as root
    }

    let outcome = project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        2001,
    )
    .expect("a stuck artifact is report data");
    unlock_parent(&target);
    let project_sync::ToggleOutcome::Unassigned { report } = outcome else {
        panic!("expected unassign report");
    };
    assert_eq!(report.failed_rows(), 1);
    let crate::core::artifact_removal::RemovalTargetStatus::Failed { error } =
        &report.targets[0].status
    else {
        panic!("expected failed target");
    };
    match error {
        crate::core::errors::CommandError::RemovalPermissionDenied { path, .. } => {
            assert_eq!(path, &target.to_string_lossy());
        }
        other => panic!("expected the typed removal-permission failure, got {other:?}"),
    }
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());

    let assignment = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .expect("row is kept, never deleted blind");
    assert_eq!(assignment.status, SyncStatus::Error);
    assert!(
        assignment.last_error.is_some(),
        "the diagnostic is recorded on the row"
    );
    assert!(
        target.symlink_metadata().is_ok(),
        "the artifact is still there"
    );
}

#[test]
fn resync_updates_all() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill1_dir = make_skill_dir(tmpdir.path(), "skill-a");
    let skill2_dir = make_skill_dir(tmpdir.path(), "skill-b");
    let project_dir = tmpdir.path().join("resync-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill1) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "skill-a",
        &skill1_dir.to_string_lossy(),
    );

    let skill2 = SkillRecord {
        id: uuid::Uuid::new_v4().to_string(),
        name: "skill-b".to_string(),
        description: None,
        source_type: "local".to_string(),
        source_ref: None,
        source_subpath: None,
        source_revision: None,
        central_path: skill2_dir.to_string_lossy().to_string(),
        content_hash: None,
        created_at: 1000,
        updated_at: 1000,
        last_sync_at: None,
        last_seen_at: 1000,
        status: "ok".to_string(),
        imported_from_tool: None,
    };
    store.upsert_skill(&skill2).unwrap();

    // Assign both skills
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill1,
        "claude_code",
        2000,
    )
    .expect("assign skill1");
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill2,
        "claude_code",
        2000,
    )
    .expect("assign skill2");

    // Modify source of skill1 (add a new file)
    fs::write(skill1_dir.join("extra.txt"), "new content").expect("write extra file");

    // Re-sync the project
    let report = project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000)
        .expect("resync_project should succeed");

    assert_eq!(report.synced(), 2, "both assignments should be re-synced");
    assert_eq!(report.failed(), 0, "no failures expected");
    let mut names: Vec<&str> = report.items.iter().map(|o| o.skill_name.as_str()).collect();
    names.sort();
    assert_eq!(names, vec!["skill-a", "skill-b"]);
    assert!(report.items.iter().all(|o| o.assignment_id.is_some()));

    // Verify both targets still exist
    let target1 = project_dir.join(".claude/skills/skill-a");
    let target2 = project_dir.join(".claude/skills/skill-b");
    assert!(target1.exists(), "skill-a target should exist after resync");
    assert!(target2.exists(), "skill-b target should exist after resync");
}

/// One failed row neither aborts the re-sync nor costs the project anything:
/// with its Library copy gone, a Deployment keeps its artifact, its row its
/// claim, and the failure is the typed missing source — linked or copied.
#[test]
fn resync_continues_on_error() {
    resync_past_a_missing_library_copy("cursor", ".agents/skills/bad-skill", false);
    resync_past_a_missing_library_copy(copy_only_tool(), ".deepagents/skills/bad-skill", true);
}

fn resync_past_a_missing_library_copy(tool: &str, artifact: &str, copied: bool) {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill1_dir = make_skill_dir(tmpdir.path(), "ok-skill");
    let project_dir = tmpdir.path().join("partial-resync-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill1) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "ok-skill",
        &skill1_dir.to_string_lossy(),
    );

    // Second skill with a path that will be deleted after assignment
    let bad_skill_dir = make_skill_dir(tmpdir.path(), "bad-skill");
    let bad_skill = SkillRecord {
        id: uuid::Uuid::new_v4().to_string(),
        name: "bad-skill".to_string(),
        description: None,
        source_type: "local".to_string(),
        source_ref: None,
        source_subpath: None,
        source_revision: None,
        central_path: bad_skill_dir.to_string_lossy().to_string(),
        content_hash: None,
        created_at: 1000,
        updated_at: 1000,
        last_sync_at: None,
        last_seen_at: 1000,
        status: "ok".to_string(),
        imported_from_tool: None,
    };
    store.upsert_skill(&bad_skill).unwrap();

    // Assign both; a missing source fails in every sync mode
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill1,
        tool,
        2000,
    )
    .expect("assign ok-skill");
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &bad_skill,
        tool,
        2000,
    )
    .expect("assign bad-skill");

    let deployed = store
        .get_project_skill_assignment(&project.id, &bad_skill.id, tool)
        .unwrap()
        .expect("bad assignment should exist");
    assert_eq!(deployed.mode.can_drift(), copied, "{tool}: test premise");
    let artifact = project_dir.join(artifact);

    // Delete the source of bad-skill to cause resync failure
    fs::remove_dir_all(&bad_skill_dir).expect("remove bad-skill source");

    // Re-sync should continue despite the error on bad-skill
    let report = project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000)
        .expect("resync_project should succeed overall");

    // Nothing could be written, so nothing deployed may be gone: a copy may be
    // the last one of the skill's files (BACKLOG #129).
    assert!(
        fs::symlink_metadata(&artifact).is_ok(),
        "{tool}: the deployed artifact is still there"
    );
    if copied {
        assert_eq!(
            fs::read_to_string(artifact.join("SKILL.md")).expect("the copy's file"),
            "# Test Skill\nTest content."
        );
    }

    assert_eq!(report.synced(), 1, "one assignment should succeed");
    assert_eq!(report.failed(), 1, "one assignment should fail");

    // Verify the failed assignment has error status in DB
    let bad_assignment = store
        .get_project_skill_assignment(&project.id, &bad_skill.id, tool)
        .unwrap()
        .expect("bad assignment should exist");
    assert_eq!(bad_assignment.status, SyncStatus::Error);
    // The artifact is still the row's own: its claim and evidence stand.
    assert_eq!(
        (bad_assignment.synced_at, &bad_assignment.content_hash),
        (Some(2000), &deployed.content_hash),
        "{tool}"
    );

    // The failure is report data naming the kept row, classified after the
    // row's `last_error` was written (the typed error carries the same chain).
    let failed = report
        .items
        .iter()
        .find(|o| o.skill_id == bad_skill.id)
        .expect("bad-skill outcome");
    assert_eq!(
        failed.assignment_id.as_deref(),
        Some(bad_assignment.id.as_str())
    );
    assert_eq!(failed.skill_name, "bad-skill");
    assert_eq!(failed.tool, tool);
    let project_sync::ProjectSyncOutcomeStatus::Failed { error } = &failed.status else {
        panic!("expected Failed, got {:?}", failed.status);
    };
    let last_error = bad_assignment.last_error.expect("row keeps its diagnostic");
    let bad_source = bad_skill_dir.to_string_lossy().to_string();
    assert!(last_error.contains(&bad_source), "{last_error}");
    match error {
        crate::core::errors::CommandError::InvalidPath { path, reason } => {
            assert_eq!((path, reason.as_str()), (&bad_source, "missing"))
        }
        other => panic!("expected the typed missing-source error, got {other:?}"),
    }

    // Verify the successful assignment has synced status
    let ok_assignment = store
        .get_project_skill_assignment(&project.id, &skill1.id, tool)
        .unwrap()
        .expect("ok assignment should exist");
    assert_eq!(ok_assignment.status, SyncStatus::Synced);
}

#[test]
fn resync_all_multiple_projects() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    // Project 1
    let skill1_dir = make_skill_dir(tmpdir.path(), "all-skill-1");
    let project1_dir = tmpdir.path().join("all-project-1");
    fs::create_dir_all(&project1_dir).expect("create project1 dir");
    let (project1, skill1) = register_project_and_skill(
        &store,
        &project1_dir.to_string_lossy(),
        "all-skill-1",
        &skill1_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project1,
        &skill1,
        "claude_code",
        2000,
    )
    .expect("assign to project1");

    // Project 2
    let skill2_dir = make_skill_dir(tmpdir.path(), "all-skill-2");
    let project2_dir = tmpdir.path().join("all-project-2");
    fs::create_dir_all(&project2_dir).expect("create project2 dir");
    let (project2, skill2) = register_project_and_skill(
        &store,
        &project2_dir.to_string_lossy(),
        "all-skill-2",
        &skill2_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project2,
        &skill2,
        "claude_code",
        2000,
    )
    .expect("assign to project2");

    // Re-sync all
    let report = project_sync::resync_all_projects(&store, &central_repo_of(&store), 3000)
        .expect("resync_all_projects should succeed");

    // One report spanning every project.
    assert_eq!(
        report.items.len(),
        2,
        "one item per assignment, both projects"
    );
    assert_eq!(report.synced(), 2);
    assert_eq!(report.failed(), 0, "no failures expected");
    let mut skills: Vec<&str> = report.items.iter().map(|o| o.skill_id.as_str()).collect();
    skills.sort();
    let mut expected = vec![skill1.id.as_str(), skill2.id.as_str()];
    expected.sort();
    assert_eq!(skills, expected);
}

/// Sync All over a project whose folder is gone: one `folder_missing` skip
/// for the project, no item per assignment, its rows untouched, and no
/// folder recreated under the missing path; the other project re-syncs.
#[test]
fn resync_all_skips_a_project_whose_folder_is_missing() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let live_skill_dir = make_skill_dir(tmpdir.path(), "live-skill");
    let live_dir = tmpdir.path().join("live-project");
    fs::create_dir_all(&live_dir).unwrap();
    let (live, live_skill) = register_project_and_skill(
        &store,
        &live_dir.to_string_lossy(),
        "live-skill",
        &live_skill_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &live,
        &live_skill,
        "claude_code",
        2000,
    )
    .unwrap();

    let gone_skill_dir = make_skill_dir(tmpdir.path(), "gone-skill");
    let gone_dir = tmpdir.path().join("gone-project");
    fs::create_dir_all(&gone_dir).unwrap();
    let (gone, gone_skill) = register_project_and_skill(
        &store,
        &gone_dir.to_string_lossy(),
        "gone-skill",
        &gone_skill_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &gone,
        &gone_skill,
        "claude_code",
        2000,
    )
    .unwrap();
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &gone,
        &gone_skill,
        "pi",
        2000,
    )
    .unwrap();
    let before = store.list_project_skill_assignments(&gone.id).unwrap();
    fs::remove_dir_all(&gone_dir).unwrap();

    let report = project_sync::resync_all_projects(&store, &central_repo_of(&store), 3000)
        .expect("resync all");

    assert_eq!(
        report.skipped_projects,
        vec![project_sync::ProjectSkipped {
            project_id: gone.id.clone(),
            reason: project_sync::ProjectSkipReason::FolderMissing,
        }]
    );
    assert!(
        report.items.iter().all(|item| item.project_id == live.id),
        "no item for the skipped project: {report}"
    );
    assert_eq!(report.synced(), 1);
    assert!(!gone_dir.exists(), "the missing folder is not recreated");
    let after = store.list_project_skill_assignments(&gone.id).unwrap();
    let statuses = |rows: &[crate::core::skill_store::ProjectSkillAssignmentRecord]| {
        rows.iter()
            .map(|row| (row.tool.clone(), row.status, row.last_error.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(statuses(&after), statuses(&before), "rows untouched");
}

/// Sync this: one assignment re-synced (its stale copy replaced), its
/// siblings untouched; an absent assignment is the typed `NotFound`; a
/// missing folder is the project skip.
#[test]
fn resync_assignment_resyncs_one_row() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");
    let skill_dir = make_skill_dir(tmpdir.path(), "one-skill");
    let project_dir = tmpdir.path().join("one-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "one-skill",
        &skill_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .unwrap();
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "pi",
        2000,
    )
    .unwrap();

    let report = project_sync::resync_assignment(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
        "pi",
        3000,
    )
    .expect("resync one");
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].tool, "pi");
    assert_eq!(report.synced(), 1);
    assert!(report.skipped_projects.is_empty());
    let claude = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(
        claude.synced_at,
        Some(2000),
        "the sibling row is not re-synced"
    );

    let err = project_sync::resync_assignment(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
        "cursor",
        3000,
    )
    .expect_err("no such assignment");
    assert!(matches!(
        crate::core::errors::CommandError::from_anyhow(err),
        crate::core::errors::CommandError::NotFound { .. }
    ));

    fs::remove_dir_all(&project_dir).unwrap();
    let skipped = project_sync::resync_assignment(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
        "pi",
        4000,
    )
    .expect("skip, not an error");
    assert!(skipped.items.is_empty());
    assert_eq!(skipped.skipped_projects.len(), 1);
    assert!(!project_dir.exists());
}

#[test]
fn staleness_detected_for_copy() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "stale-skill");
    let project_dir = tmpdir.path().join("stale-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "stale-skill",
        &skill_dir.to_string_lossy(),
    );

    // copy mode stores content_hash
    let tool = copy_only_tool();
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        tool,
        2000,
    )
    .expect("assign should succeed");

    // Verify initial status is synced
    let before = store
        .get_project_skill_assignment(&project.id, &skill.id, tool)
        .unwrap()
        .expect("assignment exists");
    assert_eq!(before.status, SyncStatus::Synced);
    assert!(before.content_hash.is_some());

    // Settle changed central bytes as finalize/Edit do.
    fs::write(skill_dir.join("new-file.txt"), "changed content").expect("write new file");
    crate::core::content_identity::record(&store, &mut skill.clone()).unwrap();

    // list_assignments_with_staleness should detect the change
    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(assignments.len(), 1);
    assert_eq!(assignments[0].status, SyncStatus::Stale);

    // DB should also be updated to stale
    let after = store
        .get_project_skill_assignment(&project.id, &skill.id, tool)
        .unwrap()
        .expect("assignment exists");
    assert_eq!(after.status, SyncStatus::Stale);
}

#[test]
fn staleness_skipped_for_symlink() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "sym-skill");
    let project_dir = tmpdir.path().join("sym-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "sym-skill",
        &skill_dir.to_string_lossy(),
    );

    // claude_code uses symlink mode
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    // Modify source
    fs::write(skill_dir.join("new-file.txt"), "changed content").expect("write new file");

    // Staleness check should skip symlink-mode -- status stays synced
    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(assignments.len(), 1);
    assert_eq!(
        assignments[0].status,
        SyncStatus::Synced,
        "symlink-mode should not become stale"
    );
}

#[test]
fn missing_status_when_source_absent() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "vanish-skill");
    let project_dir = tmpdir.path().join("vanish-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "vanish-skill",
        &skill_dir.to_string_lossy(),
    );

    let tool = copy_only_tool();
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        tool,
        2000,
    )
    .expect("assign should succeed");

    // Delete source directory entirely
    fs::remove_dir_all(&skill_dir).expect("remove source");

    // Should detect missing source and mark status as "missing"
    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(assignments.len(), 1);
    assert_eq!(
        assignments[0].status,
        SyncStatus::Missing,
        "source absent should produce missing status"
    );

    // Verify DB persisted the missing status
    let db_record = store
        .get_project_skill_assignment(&project.id, &skill.id, tool)
        .unwrap()
        .expect("assignment should exist in DB");
    assert_eq!(
        db_record.status,
        SyncStatus::Missing,
        "missing status should be persisted to DB"
    );
}

#[test]
fn global_and_project_sync_independent() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "shared-skill");
    let project_dir = tmpdir.path().join("indep-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "shared-skill",
        &skill_dir.to_string_lossy(),
    );

    // Global sync: add to skill_targets table (home dir path)
    let global_target = SkillTargetRecord {
        id: uuid::Uuid::new_v4().to_string(),
        skill_id: skill.id.clone(),
        tool: "claude_code".to_string(),
        target_path: "/home/user/.claude/skills/shared-skill".to_string(),
        mode: SyncMode::Symlink,
        status: SyncStatus::Synced,
        last_error: None,
        synced_at: Some(2000),
        content_hash: None,
    };
    store.upsert_skill_target(&global_target).unwrap();

    // Project sync: assign to project (project dir path)
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    // Verify both exist independently
    let global_targets = store.list_skill_targets(&skill.id).unwrap();
    assert_eq!(global_targets.len(), 1, "one global target");
    assert_eq!(
        global_targets[0].target_path,
        "/home/user/.claude/skills/shared-skill"
    );

    let project_assignments = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(project_assignments.len(), 1, "one project assignment");
    assert_eq!(project_assignments[0].project_id, project.id);

    // Remove project assignment -- global should remain
    project_sync::unassign_and_remove_artifacts(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
    )
    .expect("unassign should succeed");

    let global_after = store.list_skill_targets(&skill.id).unwrap();
    assert_eq!(global_after.len(), 1, "global target still exists");

    let project_after = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(project_after.len(), 0, "project assignment removed");
}

#[test]
fn missing_status_when_target_absent() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "target-gone-skill");
    let project_dir = tmpdir.path().join("target-gone-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "target-gone-skill",
        &skill_dir.to_string_lossy(),
    );

    // claude_code uses symlink mode
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    // Verify target exists
    let target = project_dir.join(".claude/skills/target-gone-skill");
    assert!(target.exists(), "target should exist after assign");

    // Manually remove the symlink
    fs::remove_file(&target).ok();
    fs::remove_dir_all(&target).ok();
    assert!(
        !target.exists() && target.symlink_metadata().is_err(),
        "target should be deleted"
    );

    // Should detect missing target and mark status as "missing"
    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(assignments.len(), 1);
    assert_eq!(
        assignments[0].status,
        SyncStatus::Missing,
        "target absent should produce missing status"
    );

    // Verify DB persisted
    let db_record = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .expect("assignment should exist");
    assert_eq!(
        db_record.status,
        SyncStatus::Missing,
        "missing status should be persisted to DB"
    );
}

#[test]
fn missing_status_recovers_when_source_restored() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "recover-skill");
    let project_dir = tmpdir.path().join("recover-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "recover-skill",
        &skill_dir.to_string_lossy(),
    );

    let tool = copy_only_tool();
    let record = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        tool,
        2000,
    )
    .expect("assign should succeed");
    assert_eq!(record.status, SyncStatus::Synced);

    // Delete source directory -> should become missing
    fs::remove_dir_all(&skill_dir).expect("remove source");

    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(
        assignments[0].status,
        SyncStatus::Missing,
        "should be missing after source deleted"
    );

    // Recreate source with same content
    fs::create_dir_all(&skill_dir).expect("recreate skill dir");
    fs::write(skill_dir.join("SKILL.md"), "# Test Skill\nTest content.").expect("write SKILL.md");

    // Also ensure target copy exists (re-sync to restore it)
    let target = project_dir.join(".deepagents/skills/recover-skill");
    if !target.exists() {
        // Manually recreate the target copy to simulate recovery
        fs::create_dir_all(&target).expect("recreate target");
        fs::write(target.join("SKILL.md"), "# Test Skill\nTest content.")
            .expect("write target SKILL.md");
    }

    // D-07 litmus test: assignment had DB status "missing", source+target reappeared,
    // function should recalculate to "synced" or "stale" -- NOT "missing"
    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(assignments.len(), 1);
    assert_ne!(
        assignments[0].status,
        SyncStatus::Missing,
        "D-07: recovered assignment must not stay missing"
    );
    // Should be either "synced" or "stale" depending on hash match
    assert!(
        assignments[0].status == SyncStatus::Synced || assignments[0].status == SyncStatus::Stale,
        "recovered assignment should be synced or stale, got: {:?}",
        assignments[0].status
    );
}

#[test]
fn missing_status_source_and_target_both_absent() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");

    let skill_dir = make_skill_dir(tmpdir.path(), "both-gone-skill");
    let project_dir = tmpdir.path().join("both-gone-project");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "both-gone-skill",
        &skill_dir.to_string_lossy(),
    );

    let tool = copy_only_tool();
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        tool,
        2000,
    )
    .expect("assign should succeed");

    // Delete both source and target
    fs::remove_dir_all(&skill_dir).expect("remove source");
    let target = project_dir.join(".deepagents/skills/both-gone-skill");
    fs::remove_dir_all(&target).ok();
    assert!(!skill_dir.exists(), "source should be gone");
    assert!(!target.exists(), "target should be gone");

    // Should detect missing
    let assignments = list_reconciled(&store, &project.id);
    assert_eq!(assignments.len(), 1);
    assert_eq!(
        assignments[0].status,
        SyncStatus::Missing,
        "both absent should produce missing status"
    );
}

// ---------------------------------------------------------------------------
// assign_skill_to_tools / assign_skill_to_project_tools — the project-scope
// fan-out engine behind `bulk_assign_skill` and the toggle command.
// ---------------------------------------------------------------------------

use crate::core::errors::CommandError;
use crate::core::errors::SignalError;
use crate::core::project_sync::{
    assign_skill_to_project_tool_unlocked, assign_skill_to_project_tools, assign_skill_to_tools,
    ProjectSyncOutcomeStatus,
};
use crate::core::skill_store::ProjectToolRecord;

fn add_tools(store: &SkillStore, project: &ProjectRecord, tools: &[&str]) {
    for tool in tools {
        store
            .add_project_tool(&ProjectToolRecord {
                id: uuid::Uuid::new_v4().to_string(),
                project_id: project.id.clone(),
                tool: tool.to_string(),
            })
            .unwrap();
    }
}

fn keys(strs: &[&str]) -> Vec<String> {
    strs.iter().map(|s| s.to_string()).collect()
}

#[test]
fn fanout_assigns_every_tool_in_caller_order() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "fan-skill");
    let project_dir = tmpdir.path().join("fan-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "fan-skill",
        &skill_dir.to_string_lossy(),
    );

    let report = assign_skill_to_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project,
        &skill,
        &keys(&["claude_code", "cursor"]),
        3000,
    )
    .unwrap();

    // One row per folder, keyed by it: Cursor's project folder is the AGENTS
    // group's `.agents/skills`.
    let tool_keys: Vec<&str> = report.items.iter().map(|o| o.tool.as_str()).collect();
    assert_eq!(tool_keys, vec!["claude_code", "agents_skills"]);
    for o in &report.items {
        assert!(
            matches!(o.status, ProjectSyncOutcomeStatus::Synced),
            "tool {}: {:?}",
            o.tool,
            o.status
        );
        let row = store
            .get_project_skill_assignment(&project.id, &skill.id, &o.tool)
            .unwrap()
            .expect("row exists");
        assert_eq!(o.assignment_id.as_deref(), Some(row.id.as_str()));
        assert_eq!(row.status, SyncStatus::Synced, "tool {}", o.tool);
        assert_eq!(o.skill_id, skill.id);
        assert_eq!(o.skill_name, "fan-skill");
    }
    assert!(project_dir.join(".claude/skills/fan-skill").exists());
    assert!(project_dir.join(".agents/skills/fan-skill").exists());
}

#[test]
fn fanout_reports_already_assigned_as_data_and_does_not_duplicate() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "dedupe-skill");
    let project_dir = tmpdir.path().join("dedupe-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "dedupe-skill",
        &skill_dir.to_string_lossy(),
    );
    let existing = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .unwrap();

    let report = assign_skill_to_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project,
        &skill,
        &keys(&["claude_code", "cursor"]),
        3000,
    )
    .unwrap();

    assert!(matches!(
        report.items[0].status,
        ProjectSyncOutcomeStatus::AlreadyAssigned
    ));
    assert_eq!(
        report.items[0].assignment_id.as_deref(),
        Some(existing.id.as_str()),
        "already-assigned names the existing row"
    );
    assert!(matches!(
        report.items[1].status,
        ProjectSyncOutcomeStatus::Synced
    ));
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn fanout_isolates_an_unknown_tool_and_continues() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "iso-skill");
    let project_dir = tmpdir.path().join("iso-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "iso-skill",
        &skill_dir.to_string_lossy(),
    );

    let report = assign_skill_to_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project,
        &skill,
        &keys(&["claude_code", "no-such-tool", "cursor"]),
        3000,
    )
    .unwrap();

    assert!(matches!(
        report.items[0].status,
        ProjectSyncOutcomeStatus::Synced
    ));
    match &report.items[1].status {
        ProjectSyncOutcomeStatus::Failed { error } => assert!(
            matches!(error, CommandError::UnknownTool { tool } if tool == "no-such-tool"),
            "{error:?}"
        ),
        other => panic!("expected Failed, got {:?}", other),
    }
    assert_eq!(
        report.items[1].assignment_id, None,
        "a refused assignment has no row"
    );
    assert!(matches!(
        report.items[2].status,
        ProjectSyncOutcomeStatus::Synced
    ));
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .len(),
        2,
        "the unknown tool leaves no record behind"
    );
}

#[test]
fn fanout_reports_a_sync_failure_with_the_kept_error_row() {
    // A sync failure keeps its assignment row with status "error" (what the UI
    // shows per cell) *and* reports Failed naming that row, so the operator
    // hears about the red cell.
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "gone-skill");
    let project_dir = tmpdir.path().join("gone-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "gone-skill",
        &skill_dir.to_string_lossy(),
    );
    fs::remove_dir_all(&skill_dir).unwrap();

    let report = assign_skill_to_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project,
        &skill,
        &keys(&["cursor"]),
        3000,
    )
    .unwrap();

    let row = store
        .get_project_skill_assignment(&project.id, &skill.id, "agents_skills")
        .unwrap()
        .expect("the row exists");
    assert_eq!(row.status, SyncStatus::Error);
    let item = &report.items[0];
    assert_eq!(item.assignment_id.as_deref(), Some(row.id.as_str()));
    let source = skill_dir.to_string_lossy().to_string();
    assert!(row.last_error.as_deref().unwrap_or("").contains(&source));
    match &item.status {
        ProjectSyncOutcomeStatus::Failed {
            error: CommandError::InvalidPath { path, .. },
        } => assert_eq!(path, &source),
        other => panic!("expected Failed with the typed error, got {:?}", other),
    }
}

/// A SQLite trigger that refuses to settle any assignment row as `error` —
/// the "store cannot persist the outcome" fault (disk full, read-only DB).
fn refuse_error_settlement(store: &SkillStore) {
    let conn = rusqlite::Connection::open(store.db_path()).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER refuse_error_settlement
         BEFORE UPDATE OF status ON project_skill_assignments
         WHEN NEW.status = 'error'
         BEGIN SELECT RAISE(ABORT, 'settlement refused by test'); END;",
    )
    .unwrap();
}

/// Review round 16 M1: a sync failure whose settlement the store refuses is
/// a store failure, not report data — the engine must not answer with an
/// item claiming a settled `error` row that was never written. The row it
/// inserted stays `pending` with no `last_error`, and the store failure
/// carries the sync chain as context.
#[test]
fn fanout_propagates_a_refused_settlement_instead_of_reporting_it_settled() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "unsettled-skill");
    let project_dir = tmpdir.path().join("unsettled-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "unsettled-skill",
        &skill_dir.to_string_lossy(),
    );
    fs::remove_dir_all(&skill_dir).unwrap();
    refuse_error_settlement(&store);

    let err = assign_skill_to_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project,
        &skill,
        &keys(&["cursor"]),
        3000,
    )
    .expect_err("a refused settlement is a store failure");

    let chain = format!("{err:#}");
    assert!(chain.contains("settle assignment"), "{chain}");
    assert!(chain.contains("settlement refused by test"), "{chain}");
    assert!(
        chain.contains(&skill_dir.to_string_lossy().to_string()),
        "the sync failure stays in the chain as context: {chain}"
    );
    let row = store
        .get_project_skill_assignment(&project.id, &skill.id, "agents_skills")
        .unwrap()
        .expect("the inserted row remains");
    assert_eq!(row.status, SyncStatus::Pending, "nothing settled");
    assert_eq!(row.last_error, None);
}

/// The same fault on the re-sync path: the row keeps its previous state and
/// the command fails rather than answering with a `Failed` item.
#[test]
fn resync_propagates_a_refused_settlement_instead_of_reporting_it_settled() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "resync-unsettled");
    let project_dir = tmpdir.path().join("resync-unsettled-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "resync-unsettled",
        &skill_dir.to_string_lossy(),
    );
    let synced = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        1000,
    )
    .unwrap();
    assert_eq!(synced.status, SyncStatus::Synced);
    fs::remove_dir_all(&skill_dir).unwrap();
    refuse_error_settlement(&store);

    let err = project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 2000)
        .expect_err("a refused settlement is a store failure");

    let chain = format!("{err:#}");
    assert!(chain.contains("settle assignment"), "{chain}");
    assert!(chain.contains("settlement refused by test"), "{chain}");
    let row = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(
        row.status,
        SyncStatus::Synced,
        "the previous state is untouched"
    );
}

/// Wire-shape pins: `status` is the tag, snake_case; `Failed` nests the
/// tagged `CommandError`; `assignment_id` is always present (`null` when no
/// row exists).
#[test]
fn project_sync_report_wire_shape() {
    use crate::core::project_sync::{ProjectSyncOutcome, ProjectSyncReport};
    use serde_json::json;

    let report = ProjectSyncReport {
        items: vec![
            ProjectSyncOutcome {
                assignment_id: Some("a1".into()),
                project_id: "p".into(),
                skill_id: "s".into(),
                skill_name: "skill".into(),
                tool: "claude_code".into(),
                folder_key: "claude_code".into(),
                status: ProjectSyncOutcomeStatus::Synced,
            },
            ProjectSyncOutcome {
                assignment_id: Some("a2".into()),
                project_id: "p".into(),
                skill_id: "s".into(),
                skill_name: "skill".into(),
                tool: "cursor".into(),
                folder_key: "agents_skills".into(),
                status: ProjectSyncOutcomeStatus::AlreadyAssigned,
            },
            ProjectSyncOutcome {
                assignment_id: None,
                project_id: "p".into(),
                skill_id: "s".into(),
                skill_name: "skill".into(),
                tool: "nope".into(),
                folder_key: "nope".into(),
                status: ProjectSyncOutcomeStatus::Failed {
                    error: CommandError::UnknownTool {
                        tool: "nope".into(),
                    },
                },
            },
        ],
        skipped_projects: vec![crate::core::project_sync::ProjectSkipped {
            project_id: "gone".into(),
            reason: crate::core::project_sync::ProjectSkipReason::FolderMissing,
        }],
    };
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        json!({ "skipped_projects": [{ "project_id": "gone", "reason": { "reason": "folder_missing" } }],
          "items": [
            { "assignment_id": "a1", "project_id": "p", "skill_id": "s", "skill_name": "skill",
              "tool": "claude_code", "folder_key": "claude_code", "status": { "status": "synced" } },
            { "assignment_id": "a2", "project_id": "p", "skill_id": "s", "skill_name": "skill",
              "tool": "cursor", "folder_key": "agents_skills", "status": { "status": "already_assigned" } },
            { "assignment_id": null, "project_id": "p", "skill_id": "s", "skill_name": "skill",
              "tool": "nope", "folder_key": "nope", "status": { "status": "failed",
                "error": { "code": "UNKNOWN_TOOL", "tool": "nope" } } },
        ] })
    );
}

#[test]
fn project_fanout_uses_persisted_project_tools() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "pt-skill");
    let project_dir = tmpdir.path().join("pt-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "pt-skill",
        &skill_dir.to_string_lossy(),
    );
    add_tools(&store, &project, &["claude_code", "pi"]);

    let report = assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        3000,
    )
    .expect("fan-out");

    let mut tool_keys: Vec<&str> = report.items.iter().map(|o| o.tool.as_str()).collect();
    tool_keys.sort();
    assert_eq!(tool_keys, vec!["claude_code", "pi"]);
    assert!(report
        .items
        .iter()
        .all(|o| matches!(o.status, ProjectSyncOutcomeStatus::Synced)));
    // pi's project-scope dir, not its global one
    let pi = crate::core::tool_adapters::adapter_by_key("pi").unwrap();
    assert!(
        project_sync::resolve_project_sync_target(&project_dir, pi, "pt-skill")
            .unwrap()
            .expect("project dir")
            .symlink_metadata()
            .is_ok()
    );
}

#[test]
fn project_fanout_raises_typed_not_found_for_project_and_skill() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "nf-skill");
    let project_dir = tmpdir.path().join("nf-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "nf-skill",
        &skill_dir.to_string_lossy(),
    );

    let err = assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        "missing-project",
        &skill.id,
        1,
    )
    .expect_err("project must be missing");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::NotFound {
            kind: "project".to_string(),
            id: "missing-project".to_string(),
        })
    );

    let err = assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        "missing-skill",
        1,
    )
    .expect_err("skill must be missing");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::NotFound {
            kind: "skill".to_string(),
            id: "missing-skill".to_string(),
        })
    );
}

#[test]
fn single_tool_assign_reports_one_item_and_raises_assignment_exists_on_repeat() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "single-skill");
    let project_dir = tmpdir.path().join("single-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "single-skill",
        &skill_dir.to_string_lossy(),
    );

    let report = assign_skill_to_project_tool_unlocked(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        3000,
    )
    .expect("first assign");
    assert_eq!(report.items.len(), 1);
    assert!(matches!(
        report.items[0].status,
        ProjectSyncOutcomeStatus::Synced
    ));
    assert_eq!(report.items[0].tool, "claude_code");

    let err = assign_skill_to_project_tool_unlocked(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        3001,
    )
    .expect_err("second assign must fail");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::AssignmentExists {
            project: project.id.clone(),
            skill: skill.id.clone(),
            tool: "claude_code".to_string(),
        })
    );

    // A batch of one: an unknown tool is report data with no row, not an
    // error of the whole operation.
    let report = assign_skill_to_project_tool_unlocked(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "no-such-tool",
        3002,
    )
    .expect("an unknown tool is report data");
    assert_eq!(report.items[0].assignment_id, None);
    assert!(matches!(
        &report.items[0].status,
        ProjectSyncOutcomeStatus::Failed { error: CommandError::UnknownTool { tool } } if tool == "no-such-tool"
    ));
}

#[test]
fn assign_and_sync_raises_typed_unknown_tool() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");
    let skill_dir = make_skill_dir(tmpdir.path(), "test-skill");
    let project_dir = tmpdir.path().join("my-project");
    fs::create_dir_all(&project_dir).expect("create project dir");
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "test-skill",
        &skill_dir.to_string_lossy(),
    );

    let err = project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "not-a-tool",
        2000,
    )
    .expect_err("unknown tool must fail");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::UnknownTool {
            tool: "not-a-tool".to_string(),
        })
    );
}

#[test]
fn resync_project_raises_typed_not_found_for_unknown_project() {
    let (_db_dir, store) = make_store();
    let err = match project_sync::resync_project(&store, &central_repo_of(&store), "missing", 4000)
    {
        Ok(_) => panic!("unknown project must fail"),
        Err(err) => err,
    };
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::NotFound {
            kind: "project".to_string(),
            id: "missing".to_string(),
        })
    );
}

// ---------------------------------------------------------------------------
// toggle_skill_assignment — the backend decides add-vs-remove from its rows
// ---------------------------------------------------------------------------

#[test]
fn toggle_assigns_then_unassigns_from_the_stored_state() {
    use crate::core::project_sync::{
        resolve_project_sync_target, toggle_skill_assignment, ToggleOutcome,
    };

    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "toggle-skill");
    let project_dir = tmpdir.path().join("toggle-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "toggle-skill",
        &skill_dir.to_string_lossy(),
    );
    let adapter = crate::core::tool_adapters::adapter_by_key("claude_code").expect("adapter");
    let target = resolve_project_sync_target(&project_dir, adapter, "toggle-skill")
        .unwrap()
        .expect("project dir");

    let first = toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        4000,
    )
    .expect("first toggle");
    let ToggleOutcome::Assigned { report } = first else {
        panic!("expected assign report");
    };
    assert_eq!(report.items.len(), 1, "a batch of one");
    assert!(matches!(
        report.items[0].status,
        crate::core::project_sync::ProjectSyncOutcomeStatus::Synced
    ));
    assert!(target.symlink_metadata().is_ok(), "artifact materialised");
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .len(),
        1
    );

    let second = toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        4001,
    )
    .expect("second toggle");
    let ToggleOutcome::Unassigned { report } = second else {
        panic!("expected unassign report");
    };
    assert_eq!(report.removed_rows(), 1);
    assert_eq!(report.failed_rows(), 0);
    assert!(
        target.symlink_metadata().is_err(),
        "artifact removed: {:?}",
        target
    );
    assert!(store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .is_empty());
}

#[test]
fn toggle_raises_typed_not_found_for_unknown_project() {
    use crate::core::project_sync::toggle_skill_assignment;

    let (_db_dir, store) = make_store();
    let err = toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        "missing",
        "skill",
        "claude_code",
        1,
    )
    .expect_err("must fail");
    assert_eq!(
        err.downcast_ref::<crate::core::errors::SignalError>(),
        Some(&crate::core::errors::SignalError::NotFound {
            kind: "project".to_string(),
            id: "missing".to_string(),
        })
    );
}

// ---------------------------------------------------------------------------
// One naming rule: the artifact is located by the stored assignment name
// ---------------------------------------------------------------------------

/// Assign a copy, then rename the Managed skill through the store (finalize
/// never renames today, so there is no entry point). Returns the artifact
/// path the assignment was materialised under.
fn assign_copy_then_rename_skill(
    store: &SkillStore,
    tmp: &Path,
) -> (ProjectRecord, SkillRecord, std::path::PathBuf) {
    let skill_dir = make_skill_dir(tmp, "named-skill");
    let project_dir = tmp.join("rename-project");
    fs::create_dir_all(&project_dir).expect("create project dir");
    let (project, skill) = register_project_and_skill(
        store,
        &project_dir.to_string_lossy(),
        "named-skill",
        &skill_dir.to_string_lossy(),
    );
    let tool = copy_only_tool();
    let record =
        project_sync::assign_and_sync(store, &central_repo_of(store), &project, &skill, tool, 2000)
            .expect("assign should succeed");
    assert_eq!(record.status, SyncStatus::Synced);
    let adapter = crate::core::tool_adapters::adapter_by_key(tool).expect("adapter");
    let target = project_sync::resolve_project_sync_target(&project_dir, adapter, "named-skill")
        .unwrap()
        .expect("project dir");
    assert!(target.join("SKILL.md").exists(), "assignment materialised");

    let mut renamed = skill.clone();
    renamed.name = "named-skill-v2".to_string();
    store.upsert_skill(&renamed).expect("rename skill");
    (project, renamed, target)
}

#[test]
fn resync_rematerialises_the_artifact_under_its_stored_name_after_a_rename() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");
    let (project, skill, target) = assign_copy_then_rename_skill(&store, tmpdir.path());
    fs::write(
        Path::new(&skill.central_path).join("extra.txt"),
        "new content",
    )
    .expect("change the central copy");

    let report = project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000)
        .expect("resync");

    assert_eq!(report.synced(), 1, "{report}");
    assert_eq!(
        report.items[0].skill_name, "named-skill",
        "the report names the stored artifact name"
    );
    assert!(
        target.join("extra.txt").exists(),
        "the stored-name artifact receives the new bytes"
    );
    let live_name_path = target.with_file_name("named-skill-v2");
    assert!(
        live_name_path.symlink_metadata().is_err(),
        "no second artifact under the live name: {}",
        live_name_path.display()
    );
}

#[test]
fn reconcile_observes_the_artifact_under_its_stored_name_after_a_rename() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");
    let (project, _skill, _target) = assign_copy_then_rename_skill(&store, tmpdir.path());

    let assignments = list_reconciled(&store, &project.id);

    assert_eq!(assignments.len(), 1);
    assert_eq!(
        assignments[0].status,
        SyncStatus::Synced,
        "the artifact is still there under the name it was materialised with"
    );
    assert_eq!(assignments[0].skill_name, "named-skill");
}

// ---------------------------------------------------------------------------
// Toggle-on reports a sync failure; bulk unassign is bulk assign's inverse
// ---------------------------------------------------------------------------

/// Toggle-on is a batch of one: a sync failure keeps the row with status
/// `error` (the red cell) *and* is reported `Failed` naming that row, so the
/// operator is told — no silent red cell.
#[test]
fn toggle_on_reports_a_sync_failure_with_the_kept_row() {
    use crate::core::project_sync::{toggle_skill_assignment, ToggleOutcome};

    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "vanished-skill");
    let project_dir = tmpdir.path().join("vanished-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "vanished-skill",
        &skill_dir.to_string_lossy(),
    );
    fs::remove_dir_all(&skill_dir).unwrap();

    let outcome = toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        5000,
    )
    .expect("a sync failure is report data");
    let ToggleOutcome::Assigned { report } = outcome else {
        panic!("expected the assign direction");
    };
    let row = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .expect("the row is kept");
    assert_eq!(row.status, SyncStatus::Error);
    assert_eq!(report.items.len(), 1);
    assert_eq!(
        report.items[0].assignment_id.as_deref(),
        Some(row.id.as_str())
    );
    assert!(matches!(
        report.items[0].status,
        ProjectSyncOutcomeStatus::Failed { .. }
    ));
}

/// Bulk unassign removes every Tool's artifact of one skill in one project
/// and deletes those rows; the project's other skills are untouched.
#[test]
fn unassign_skill_from_project_clears_every_tool_of_that_skill_only() {
    use crate::core::project_sync::unassign_skill_from_project;

    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "bulk-off");
    let other_dir = make_skill_dir(tmpdir.path(), "stays");
    let project_dir = tmpdir.path().join("bulk-off-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "bulk-off",
        &skill_dir.to_string_lossy(),
    );
    let mut other = skill.clone();
    other.id = uuid::Uuid::new_v4().to_string();
    other.name = "stays".to_string();
    other.central_path = other_dir.to_string_lossy().to_string();
    store.upsert_skill(&other).unwrap();
    add_tools(&store, &project, &["claude_code", "cursor"]);
    let assigned = assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        3000,
    )
    .unwrap();
    assert_eq!(assigned.synced(), 2);
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &other,
        "claude_code",
        3000,
    )
    .unwrap();

    let report =
        unassign_skill_from_project(&store, &central_repo_of(&store), &project.id, &skill.id)
            .expect("unassign");

    assert_eq!(report.removed_rows(), 2);
    assert_eq!(report.failed_rows(), 0);
    assert!(!report.record_deleted, "the skill itself stays managed");
    for tool in ["claude_code", "cursor"] {
        let adapter = crate::core::tool_adapters::adapter_by_key(tool).unwrap();
        let target = project_sync::resolve_project_sync_target(&project_dir, adapter, "bulk-off")
            .unwrap()
            .expect("project dir");
        assert!(
            target.symlink_metadata().is_err(),
            "{tool} artifact removed"
        );
    }
    let left = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].skill_id, other.id);
    assert!(store.get_skill_by_id(&skill.id).unwrap().is_some());

    // Nothing left to unassign: an empty report, not an error.
    let again =
        unassign_skill_from_project(&store, &central_repo_of(&store), &project.id, &skill.id)
            .expect("again");
    assert!(again.targets.is_empty());
}

#[test]
fn unassign_skill_from_project_raises_typed_not_found() {
    use crate::core::project_sync::unassign_skill_from_project;

    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "nf-off");
    let project_dir = tmpdir.path().join("nf-off-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "nf-off",
        &skill_dir.to_string_lossy(),
    );

    let err = unassign_skill_from_project(
        &store,
        &central_repo_of(&store),
        "missing-project",
        &skill.id,
    )
    .expect_err("project must be missing");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::NotFound {
            kind: "project".to_string(),
            id: "missing-project".to_string(),
        })
    );
    let err = unassign_skill_from_project(
        &store,
        &central_repo_of(&store),
        &project.id,
        "missing-skill",
    )
    .expect_err("skill must be missing");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::NotFound {
            kind: "skill".to_string(),
            id: "missing-skill".to_string(),
        })
    );
}

// ---------------------------------------------------------------------------
// A missing project folder (round-19 ticket 17 audit A1): no project sync
// recreates it. Every route answers one `folder_missing` project skip, writes
// no target and leaves the assignment rows exactly as they were; removal of
// that project's rows stays allowed.
// ---------------------------------------------------------------------------

/// A registered project with `claude_code` configured and the skill `gone`,
/// whose folder exists until the caller removes it.
fn missing_folder_fixture(
    tmpdir: &Path,
    store: &SkillStore,
    label: &str,
) -> (ProjectRecord, SkillRecord, std::path::PathBuf) {
    let skill_dir = make_skill_dir(tmpdir, &format!("{label}-skill"));
    let project_dir = tmpdir.join(format!("{label}-project"));
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        store,
        &project_dir.to_string_lossy(),
        &format!("{label}-skill"),
        &skill_dir.to_string_lossy(),
    );
    add_tools(store, &project, &["claude_code"]);
    (project, skill, project_dir)
}

fn folder_missing_only(report: &project_sync::ProjectSyncReport, project_id: &str) {
    assert!(
        report.items.is_empty(),
        "no item for the skipped project: {report}"
    );
    assert_eq!(
        report.skipped_projects,
        vec![project_sync::ProjectSkipped {
            project_id: project_id.to_string(),
            reason: project_sync::ProjectSkipReason::FolderMissing,
        }]
    );
}

fn row_snapshot(
    store: &SkillStore,
    project_id: &str,
) -> Vec<(String, SyncStatus, Option<String>, Option<i64>)> {
    store
        .list_project_skill_assignments(project_id)
        .unwrap()
        .into_iter()
        .map(|row| (row.tool, row.status, row.last_error, row.synced_at))
        .collect()
}

#[test]
fn bulk_assign_into_a_missing_project_folder_skips_the_project() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "bulk");
    fs::remove_dir_all(&project_dir).unwrap();

    let report = project_sync::assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        2000,
    )
    .expect("a skip, not an error");

    folder_missing_only(&report, &project.id);
    assert!(!project_dir.exists(), "the missing folder is not recreated");
    assert!(
        row_snapshot(&store, &project.id).is_empty(),
        "no row admitted"
    );
}

#[test]
fn toggle_on_into_a_missing_project_folder_skips_the_project() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "toggle");
    fs::remove_dir_all(&project_dir).unwrap();

    let outcome = project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        2000,
    )
    .expect("a skip, not an error");

    match outcome {
        project_sync::ToggleOutcome::Assigned { report } => {
            folder_missing_only(&report, &project.id)
        }
        other => panic!("expected the assign arm, got {other:?}"),
    }
    assert!(!project_dir.exists(), "the missing folder is not recreated");
    assert!(
        row_snapshot(&store, &project.id).is_empty(),
        "no row admitted"
    );
}

/// The non-owning `error` row a first sync leaves when someone else's folder
/// is in the way — the row the overwrite ask (and Enable's retry) settles.
fn colliding_row(store: &SkillStore, project: &ProjectRecord, skill: &SkillRecord, dir: &Path) {
    let occupant = dir.join(".claude/skills").join(&skill.name);
    fs::create_dir_all(&occupant).unwrap();
    fs::write(occupant.join("SKILL.md"), "someone else's").unwrap();
    project_sync::toggle_skill_assignment(
        store,
        &central_repo_of(store),
        &Default::default(),
        &project.id,
        &skill.id,
        "claude_code",
        2000,
    )
    .unwrap();
    let row = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .expect("the error row");
    assert_eq!(row.status, SyncStatus::Error);
    assert!(!row.owns_artifact());
}

#[test]
fn collision_answers_into_a_missing_project_folder_skip_the_project() {
    use crate::core::global_sync::OverrideDecision;

    for decision in [OverrideDecision::Overwrite, OverrideDecision::Keep] {
        let (_db_dir, store) = make_store();
        let tmpdir = tempfile::tempdir().unwrap();
        let (project, skill, project_dir) =
            missing_folder_fixture(tmpdir.path(), &store, "collision");
        colliding_row(&store, &project, &skill, &project_dir);
        let before = row_snapshot(&store, &project.id);
        fs::remove_dir_all(&project_dir).unwrap();

        let report = project_sync::resolve_collisions(
            &store,
            &central_repo_of(&store),
            &[project_sync::AssignmentDecision {
                project_id: project.id.clone(),
                skill_id: skill.id.clone(),
                tool: "claude_code".into(),
                path: asked_path(&store, &project.id, &skill.id, "claude_code"),
                decision,
            }],
            3000,
        )
        .expect("a skip, not an error");

        folder_missing_only(&report, &project.id);
        assert!(!project_dir.exists(), "the missing folder is not recreated");
        assert_eq!(row_snapshot(&store, &project.id), before, "row untouched");
    }
}

/// The path an ask about the assignment `(project_id, skill_id, tool)` shows:
/// its destination as the store places it now (empty when there is no row).
fn asked_path(store: &SkillStore, project_id: &str, skill_id: &str, tool: &str) -> String {
    let Some(row) = store
        .get_project_skill_assignment(project_id, skill_id, tool)
        .unwrap()
    else {
        return String::new();
    };
    let project = store.get_project_by_id(project_id).unwrap().unwrap();
    project_sync::resolve_assignment_artifact(Path::new(&project.path), &row, || Ok(None))
        .unwrap()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// One answer for one (project, skill, claude_code) pair, at the path the
/// ask showed.
fn answer(
    store: &SkillStore,
    project: &ProjectRecord,
    skill_id: &str,
    decision: crate::core::global_sync::OverrideDecision,
) -> project_sync::ProjectSyncReport {
    project_sync::resolve_collisions(
        store,
        &central_repo_of(store),
        &[project_sync::AssignmentDecision {
            project_id: project.id.clone(),
            skill_id: skill_id.to_string(),
            tool: "claude_code".into(),
            path: asked_path(store, &project.id, skill_id, "claude_code"),
            decision,
        }],
        3000,
    )
    .expect("answers are report data")
}

/// #99: a row that already owns its artifact is not a collision any more —
/// neither answer touches it. Overwrite must not re-sync over it; Keep must
/// not disable (and so disown) what the app materialised.
#[test]
fn a_collision_answer_for_an_owned_row_is_already_assigned_and_changes_nothing() {
    use crate::core::global_sync::OverrideDecision;

    for decision in [OverrideDecision::Overwrite, OverrideDecision::Keep] {
        let (_db_dir, store) = make_store();
        let tmpdir = tempfile::tempdir().unwrap();
        let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "owned");
        project_sync::assign_and_sync(
            &store,
            &central_repo_of(&store),
            &project,
            &skill,
            "claude_code",
            2000,
        )
        .unwrap();
        let artifact = project_dir.join(".claude/skills").join(&skill.name);
        let before = row_snapshot(&store, &project.id);
        assert_eq!(before[0].1, SyncStatus::Synced);
        assert_eq!(
            before[0].3,
            Some(2000),
            "precondition: the row owns its artifact"
        );

        let report = answer(&store, &project, &skill.id, decision);

        let [item] = report.items.as_slice() else {
            panic!("{decision:?}: {report}")
        };
        assert!(
            matches!(item.status, ProjectSyncOutcomeStatus::AlreadyAssigned),
            "{decision:?}: {item:?}"
        );
        assert!(item.assignment_id.is_some(), "{decision:?}");
        assert_eq!(item.skill_name, skill.name, "{decision:?}");
        assert_eq!(
            row_snapshot(&store, &project.id),
            before,
            "{decision:?}: row untouched"
        );
        assert!(
            fs::symlink_metadata(&artifact).is_ok(),
            "{decision:?}: the owned artifact stays"
        );
    }
}

/// #99: an answer whose row is gone (unassigned since the ask, or never
/// there) fails that item as `NotFound`, carrying no row id, and writes
/// nothing — the rest of the call still answers.
#[test]
fn a_collision_answer_for_a_gone_row_fails_not_found_and_writes_nothing() {
    use crate::core::global_sync::OverrideDecision;

    for decision in [OverrideDecision::Overwrite, OverrideDecision::Keep] {
        let (_db_dir, store) = make_store();
        let tmpdir = tempfile::tempdir().unwrap();
        let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "gone");
        let occupant = project_dir.join(".claude/skills").join(&skill.name);
        fs::create_dir_all(&occupant).unwrap();
        fs::write(occupant.join("SKILL.md"), "someone else's").unwrap();

        let report = answer(&store, &project, &skill.id, decision);

        let [item] = report.items.as_slice() else {
            panic!("{decision:?}: {report}")
        };
        assert_eq!(item.assignment_id, None, "{decision:?}");
        match &item.status {
            ProjectSyncOutcomeStatus::Failed {
                error: CommandError::NotFound { kind, id },
            } => {
                assert_eq!(kind, "assignment");
                assert_eq!(id, &format!("{}/{}/claude_code", project.id, skill.id));
            }
            other => panic!("{decision:?}: {other:?}"),
        }
        assert!(report.skipped_projects.is_empty(), "{decision:?}");
        assert!(
            row_snapshot(&store, &project.id).is_empty(),
            "{decision:?}: no row admitted"
        );
        assert_eq!(
            fs::read_to_string(occupant.join("SKILL.md")).unwrap(),
            "someone else's",
            "{decision:?}: the folder in the way is untouched"
        );
    }
}

/// #99: a collided row that is `disabled` since the ask, or whose skill is
/// disabled at skill grain, is a Disabled skip for either answer: Overwrite
/// must not materialise a disabled pair, and the row and the folder in the
/// way stay as they are.
#[test]
fn a_collision_answer_for_a_disabled_row_or_skill_is_a_disabled_skip() {
    use crate::core::global_sync::OverrideDecision;
    use crate::core::skill_store::AssignmentTransition;

    for grain in ["row", "skill"] {
        for decision in [OverrideDecision::Overwrite, OverrideDecision::Keep] {
            let (_db_dir, store) = make_store();
            let tmpdir = tempfile::tempdir().unwrap();
            let (project, skill, project_dir) =
                missing_folder_fixture(tmpdir.path(), &store, "disabled");
            colliding_row(&store, &project, &skill, &project_dir);
            let row = store
                .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
                .unwrap()
                .unwrap();
            match grain {
                "row" => store
                    .transition_assignment(&row.id, AssignmentTransition::Disabled)
                    .unwrap(),
                _ => store.set_skill_disabled_at(&skill.id, Some(2500)).unwrap(),
            }
            let before = row_snapshot(&store, &project.id);

            let report = answer(&store, &project, &skill.id, decision);

            let [item] = report.items.as_slice() else {
                panic!("{grain}/{decision:?}: {report}")
            };
            assert!(
                matches!(
                    item.status,
                    ProjectSyncOutcomeStatus::Skipped {
                        reason: project_sync::ProjectSyncSkip::Disabled
                    }
                ),
                "{grain}/{decision:?}: {item:?}"
            );
            assert_eq!(item.assignment_id.as_deref(), Some(row.id.as_str()));
            assert_eq!(
                row_snapshot(&store, &project.id),
                before,
                "{grain}/{decision:?}: row untouched"
            );
            assert_eq!(
                fs::read_to_string(
                    project_dir
                        .join(".claude/skills")
                        .join(&skill.name)
                        .join("SKILL.md")
                )
                .unwrap(),
                "someone else's",
                "{grain}/{decision:?}: the folder in the way is untouched"
            );
        }
    }
}

/// Enable's project half, called through its seam with rows of two projects:
/// the live one is synced, the gone one is skipped once — its rows neither
/// admitted (ownership cleared) nor settled `error`.
#[test]
fn enable_first_sync_into_a_missing_project_folder_skips_the_project() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (gone, skill, gone_dir) = missing_folder_fixture(tmpdir.path(), &store, "enable");
    colliding_row(&store, &gone, &skill, &gone_dir);
    project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &gone.id,
        &skill.id,
        "pi",
        2000,
    )
    .unwrap();
    let rows = store.list_project_skill_assignments(&gone.id).unwrap();
    assert_eq!(rows.len(), 2);
    let before = row_snapshot(&store, &gone.id);
    fs::remove_dir_all(&gone_dir).unwrap();

    let report = crate::core::mutation_guard::serialized(|| {
        project_sync::first_sync_assignments_unlocked(&store, &central_repo_of(&store), &rows, 3000)
    })
    .expect("a skip, not an error");

    folder_missing_only(&report, &gone.id);
    assert!(!gone_dir.exists(), "the missing folder is not recreated");
    assert_eq!(row_snapshot(&store, &gone.id), before, "rows untouched");
}

/// The shared seam refuses on its own — the defence behind every route.
#[test]
fn the_target_write_seam_refuses_a_missing_project_root() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "seam");
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .unwrap();
    let row = store
        .get_project_skill_assignment(&project.id, &skill.id, "claude_code")
        .unwrap()
        .unwrap();
    fs::remove_dir_all(&project_dir).unwrap();

    let err = project_sync::sync_single_assignment(
        &store,
        &central_repo_of(&store),
        &project,
        &row,
        project_sync::ReplaceRule::Confirmed,
        3000,
    )
    .expect_err("refused");
    assert_eq!(
        err.downcast_ref::<SignalError>(),
        Some(&SignalError::InvalidPath {
            path: project_dir.to_string_lossy().into_owned(),
            reason: "missing".to_string(),
        })
    );
    assert!(!project_dir.exists(), "the missing folder is not recreated");
}

/// A project path that exists but is a file is missing too (`is_dir`).
#[test]
fn a_project_path_that_is_a_file_is_a_missing_folder() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "file");
    fs::remove_dir_all(&project_dir).unwrap();
    fs::write(&project_dir, "not a folder").unwrap();

    let report = project_sync::assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        2000,
    )
    .expect("a skip");

    folder_missing_only(&report, &project.id);
    assert_eq!(fs::read_to_string(&project_dir).unwrap(), "not a folder");
}

/// Cleanup is never blocked by the rule: unassign (bulk and toggle-off) and
/// remove-project succeed for a project whose folder is gone.
#[test]
fn removal_still_works_for_a_missing_project_folder() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (project, skill, project_dir) = missing_folder_fixture(tmpdir.path(), &store, "cleanup");
    let other_dir = make_skill_dir(tmpdir.path(), "cleanup-other");
    let other = SkillRecord {
        id: uuid::Uuid::new_v4().to_string(),
        name: "cleanup-other".to_string(),
        central_path: other_dir.to_string_lossy().into_owned(),
        ..skill.clone()
    };
    store.upsert_skill(&other).unwrap();
    project_sync::assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        2000,
    )
    .unwrap();
    project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "pi",
        2000,
    )
    .unwrap();
    project_sync::assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &other.id,
        2000,
    )
    .unwrap();
    assert_eq!(row_snapshot(&store, &project.id).len(), 3);
    fs::remove_dir_all(&project_dir).unwrap();

    // Toggle-off of an existing row is the unassign arm, not a sync.
    match project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "pi",
        3000,
    )
    .expect("toggle off")
    {
        project_sync::ToggleOutcome::Unassigned { report } => {
            assert!(report.failures().is_empty(), "{report}")
        }
        other => panic!("expected the unassign arm, got {other:?}"),
    }
    let report = project_sync::unassign_skill_from_project(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
    )
    .expect("unassign");
    assert!(report.failures().is_empty(), "{report}");
    assert_eq!(
        row_snapshot(&store, &project.id).len(),
        1,
        "only the other skill's row"
    );

    let removed = crate::core::project_ops::remove_project_and_artifacts(
        &store,
        &central_repo_of(&store),
        &project.id,
    )
    .expect("remove project");
    assert!(removed.failures().is_empty(), "{removed}");
    assert!(store.get_project_by_id(&project.id).unwrap().is_none());
    assert!(!project_dir.exists(), "nothing recreated by the cleanup");
}

/// Ticket 17 re-check residual (A1): the project root is present at the
/// seam's last check and disappears (a Finder move) just before the first
/// directory creation under it. The write is refused with the typed
/// `InvalidPath missing` naming the root, the old location is not
/// recreated, nothing lands in the moved folder, and the row is the kept
/// `error` row — never Synced. Symlink and copy-only Tools alike.
#[test]
fn a_project_root_that_vanishes_at_parent_creation_is_not_recreated() {
    // Deep Agents Code is the shipped copy-only harness, with a project
    // folder of its own (a copy-only shadow of a group constituent would be
    // served by the group's link-mode folder).
    for tool in ["claude_code", "deep_agents_code"] {
        let (_db_dir, store) = make_store();
        let tmpdir = tempfile::tempdir().unwrap();
        let skill_dir = make_skill_dir(tmpdir.path(), "race-skill");
        let project_dir = tmpdir.path().join("race-project");
        let moved_dir = tmpdir.path().join("race-project-moved");
        fs::create_dir_all(&project_dir).unwrap();
        let (project, skill) = register_project_and_skill(
            &store,
            &project_dir.to_string_lossy(),
            "race-skill",
            &skill_dir.to_string_lossy(),
        );

        let _hook = crate::core::sync_engine::test_hooks::before_bounded_mkdir_scoped({
            let (root, moved) = (project_dir.clone(), moved_dir.clone());
            let mut fired = false;
            move |_level| {
                if !fired {
                    fired = true;
                    fs::rename(&root, &moved).unwrap();
                }
            }
        });
        let report = assign_skill_to_tools(
            &store,
            &central_repo_of(&store),
            &Default::default(),
            &project,
            &skill,
            &keys(&[tool]),
            3000,
        )
        .unwrap();

        assert!(moved_dir.is_dir(), "{tool}: the hook really moved the root");
        assert!(
            !project_dir.exists(),
            "{tool}: the old root is not recreated"
        );
        let adapter = crate::core::tool_adapters::adapter_by_key(tool).unwrap();
        assert!(
            !moved_dir
                .join(adapter.project_skills_dir.unwrap())
                .join("race-skill")
                .exists(),
            "{tool}: nothing written into the moved folder"
        );
        assert_eq!(report.synced(), 0, "{tool}: {report:?}");
        match &report.items[0].status {
            ProjectSyncOutcomeStatus::Failed {
                error: CommandError::InvalidPath { path, .. },
            } => assert_eq!(path, &*project_dir.to_string_lossy()),
            other => panic!("{tool}: expected the typed missing root, got {other:?}"),
        }
        let row = store
            .get_project_skill_assignment(&project.id, &skill.id, tool)
            .unwrap()
            .expect("the kept row");
        assert_eq!(row.status, SyncStatus::Error, "{tool}");
        assert!(row.synced_at.is_none(), "{tool}: the row owns nothing");
    }
}

/// A listing whose reconcile pass ran, with its rewrite flag (BACKLOG #96):
/// the frontend converges the library only when the pass rewrote a status.
/// On a private guard, so a parallel test holding the process-wide one never
/// starves the pass (1.3.3 release review; same seam as #100).
fn reconciled_listing(store: &SkillStore, project_id: &str) -> project_sync::AssignmentListing {
    let listing = crate::core::mutation_guard::with_private_guard(|| {
        project_sync::list_assignments_with_staleness(store, project_id)
            .expect("list should succeed")
    });
    assert!(listing.reconciled, "the uncontended reconcile pass runs");
    listing
}

#[test]
fn a_listing_says_whether_its_reconcile_pass_rewrote_a_status() {
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().expect("tmpdir");
    let skill_dir = make_skill_dir(tmpdir.path(), "rewrite-skill");
    let project_dir = tmpdir.path().join("rewrite-project");
    fs::create_dir_all(&project_dir).expect("create project dir");
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "rewrite-skill",
        &skill_dir.to_string_lossy(),
    );
    project_sync::assign_and_sync(
        &store,
        &central_repo_of(&store),
        &project,
        &skill,
        "claude_code",
        2000,
    )
    .expect("assign should succeed");

    let settled = reconciled_listing(&store, &project.id);
    assert_eq!(settled.assignments[0].status, SyncStatus::Synced);
    assert!(
        !settled.rewrote_statuses,
        "nothing on disk moved: no rewrite"
    );

    fs::remove_dir_all(&skill_dir).expect("remove source");
    let rewritten = reconciled_listing(&store, &project.id);
    assert_eq!(rewritten.assignments[0].status, SyncStatus::Missing);
    assert!(rewritten.rewrote_statuses, "the pass wrote `missing`");

    let again = reconciled_listing(&store, &project.id);
    assert_eq!(again.assignments[0].status, SyncStatus::Missing);
    assert!(!again.rewrote_statuses, "the stored status already matches");
}

// ---------------------------------------------------------------------------
// One assignment row per (project, skill, folder) — round 20 ticket 09.
// Trae and Trae CN share `<project>/.trae/skills` (folder key `trae`).
// ---------------------------------------------------------------------------

fn trae_project() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    SkillStore,
    ProjectRecord,
    SkillRecord,
) {
    let (db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmpdir.path(), "trae-skill");
    let project_dir = tmpdir.path().join("trae-project");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "trae-skill",
        &skill_dir.to_string_lossy(),
    );
    (db_dir, tmpdir, store, project, skill)
}

#[test]
fn harnesses_sharing_a_project_folder_get_one_row_keyed_by_the_folder() {
    let (_db, _tmp, store, project, skill) = trae_project();
    add_tools(&store, &project, &["trae", "trae_cn"]);

    let report = assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        3000,
    )
    .unwrap();

    assert_eq!(report.items.len(), 1, "one folder, one item: {report:?}");
    assert_eq!(report.items[0].tool, "trae");
    assert!(matches!(
        report.items[0].status,
        ProjectSyncOutcomeStatus::Synced
    ));
    let rows = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tool, "trae");
    assert!(Path::new(&project.path)
        .join(".trae/skills/trae-skill")
        .exists());

    // Asking for the sibling again is the same assignment.
    let again = assign_skill_to_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project,
        &skill,
        &keys(&["trae_cn"]),
        3100,
    )
    .unwrap();
    assert!(matches!(
        again.items[0].status,
        ProjectSyncOutcomeStatus::AlreadyAssigned
    ));

    // Toggling the sibling's cell takes the folder's row off.
    let toggled = project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "trae_cn",
        3200,
    )
    .unwrap();
    assert!(matches!(
        toggled,
        project_sync::ToggleOutcome::Unassigned { .. }
    ));
    assert!(store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .is_empty());
    assert!(!Path::new(&project.path)
        .join(".trae/skills/trae-skill")
        .exists());
}

#[test]
fn dropping_one_of_two_harnesses_sharing_a_folder_keeps_its_deployments() {
    let (_db, _tmp, store, project, skill) = trae_project();
    add_tools(&store, &project, &["trae", "trae_cn"]);
    assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        3000,
    )
    .unwrap();

    let removals = crate::core::project_ops::configure_project_tools(
        &store,
        &central_repo_of(&store),
        &project.id,
        &["trae".to_string()],
        None,
    )
    .unwrap();

    assert_eq!(removals.len(), 1);
    assert!(
        removals[0].targets.is_empty(),
        "nothing removed: {}",
        removals[0]
    );
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .len(),
        1
    );
    assert!(Path::new(&project.path)
        .join(".trae/skills/trae-skill")
        .exists());
    let tools: Vec<String> = store
        .list_project_tools(&project.id)
        .unwrap()
        .into_iter()
        .map(|t| t.tool)
        .collect();
    assert_eq!(tools, vec!["trae"]);
}

/// Astra 206, the reproduction: dropping a configured harness takes its
/// legacy assignments with it, as on `main` — through the removal module —
/// while the folder's own row stays because another configured harness still
/// serves the folder. Trae CN's pre-1.4.0 row records `previous-name` (an
/// artifact of ours under the old name); Trae's folder row records the
/// current one.
#[test]
fn dropping_a_harness_removes_its_legacy_assignment_and_keeps_the_folders_row() {
    let (_db, _tmp, store, project, skill) = trae_project();
    add_tools(&store, &project, &["trae", "trae_cn"]);
    assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        3000,
    )
    .unwrap();
    let folder_row = store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .pop()
        .expect("the folder's row");
    assert_eq!(folder_row.tool, "trae");
    let old = Path::new(&project.path).join(".trae/skills/previous-name");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("SKILL.md"), "# previous").unwrap();
    store
        .add_project_skill_assignment(&crate::core::skill_store::ProjectSkillAssignmentRecord {
            id: "legacy-trae-cn".to_string(),
            tool: "trae_cn".to_string(),
            skill_name: "previous-name".to_string(),
            // The copy it deployed under the old name, and its identity.
            mode: SyncMode::Copy,
            content_hash: crate::core::content_identity::read(
                crate::core::content_identity::Source::Directory(&old),
            ),
            target_path: Some(old.to_string_lossy().into_owned()),
            ..folder_row.clone()
        })
        .unwrap();

    let removals = crate::core::project_ops::configure_project_tools(
        &store,
        &central_repo_of(&store),
        &project.id,
        &["trae".to_string()],
        None,
    )
    .unwrap();

    assert_eq!(removals.len(), 1);
    assert!(removals[0].failures().is_empty(), "{}", removals[0]);
    assert_eq!(removals[0].removed_rows(), 1, "{}", removals[0]);
    assert!(!old.exists(), "the legacy assignment's artifact is removed");
    let rows = store.list_project_skill_assignments(&project.id).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.tool.as_str()).collect::<Vec<_>>(),
        vec!["trae"],
        "the folder's row stays"
    );
    assert!(Path::new(&project.path)
        .join(".trae/skills/trae-skill")
        .exists());
    let tools: Vec<String> = store
        .list_project_tools(&project.id)
        .unwrap()
        .into_iter()
        .map(|t| t.tool)
        .collect();
    assert_eq!(tools, vec!["trae"]);
}

/// The folder's rows go with the last harness serving the folder: dropping
/// Trae CN when Trae is not configured removes the `trae`-keyed row too.
#[test]
fn dropping_the_last_harness_serving_a_folder_removes_the_folders_rows() {
    let (_db, _tmp, store, project, skill) = trae_project();
    add_tools(&store, &project, &["trae_cn"]);
    assign_skill_to_project_tools(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        3000,
    )
    .unwrap();
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .iter()
            .map(|r| r.tool.clone())
            .collect::<Vec<_>>(),
        vec!["trae".to_string()]
    );

    let removals = crate::core::project_ops::configure_project_tools(
        &store,
        &central_repo_of(&store),
        &project.id,
        &[],
        None,
    )
    .unwrap();

    assert_eq!(removals.len(), 1);
    assert!(removals[0].failures().is_empty(), "{}", removals[0]);
    assert!(store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .is_empty());
    assert!(!Path::new(&project.path)
        .join(".trae/skills/trae-skill")
        .exists());
    assert!(store.list_project_tools(&project.id).unwrap().is_empty());
}

/// Rows a pre-1.4.0 project wrote once per sibling are each their own row to
/// every mutation, and one folder to every reader: the re-sync syncs and
/// settles each row by itself, the listing and the counts read one Deployment.
#[test]
fn legacy_sibling_assignment_rows_resync_each_row_and_list_as_one_folder() {
    let (_db, _tmp, store, project, skill) = trae_project();
    for tool in ["trae", "trae_cn"] {
        project_sync::assign_and_sync(
            &store,
            &central_repo_of(&store),
            &project,
            &skill,
            tool,
            2000,
        )
        .unwrap();
    }
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .len(),
        2
    );

    let report =
        project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000).unwrap();

    let tools: Vec<&str> = report.items.iter().map(|item| item.tool.as_str()).collect();
    assert_eq!(
        tools,
        vec!["trae", "trae_cn"],
        "one item per row: {report:?}"
    );
    for row in store.list_project_skill_assignments(&project.id).unwrap() {
        assert_eq!(row.status, SyncStatus::Synced, "{}", row.tool);
        assert_eq!(row.synced_at, Some(3000), "{}", row.tool);
    }

    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    assert_eq!(listing.assignments.len(), 1);
    assert_eq!(listing.assignments[0].tool, "trae");
    assert_eq!(
        store
            .project_aggregate(&project.id)
            .unwrap()
            .assignment_count,
        1
    );
}

// ---------------------------------------------------------------------------
// Folder grouping is presentation and counting only (round 20 t09 reviews,
// rounds 1–3). Every mutation acts on each stored row by itself — its own
// recorded path, its own ownership, its own settlement — exactly as before
// rows were per folder. Nothing is lent, shared or settled between two rows of
// one folder, whatever their paths; the redeploy (ticket 10) collapses them.
// ---------------------------------------------------------------------------

/// A pre-1.4.0 assignment row of the trae project, seeded as written.
fn seed_trae_row(
    store: &SkillStore,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool: &str,
    artifact_name: &str,
    owned: bool,
) -> crate::core::skill_store::ProjectSkillAssignmentRecord {
    let record = crate::core::skill_store::ProjectSkillAssignmentRecord {
        id: format!("pa-{tool}"),
        project_id: project.id.clone(),
        skill_id: skill.id.clone(),
        skill_name: artifact_name.to_string(),
        tool: tool.to_string(),
        mode: SyncMode::Symlink,
        status: if owned {
            SyncStatus::Synced
        } else {
            SyncStatus::Error
        },
        last_error: (!owned).then(|| "an earlier first sync failed".to_string()),
        synced_at: owned.then_some(1500),
        content_hash: None,
        target_path: None,
        created_at: 1500,
    };
    store.add_project_skill_assignment(&record).unwrap();
    record
}

fn trae_dir(project: &ProjectRecord) -> std::path::PathBuf {
    Path::new(&project.path).join(".trae/skills")
}

/// A folder that is not ours, where the current skill name would go.
fn foreign_folder_at(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("SKILL.md"), "foreign").unwrap();
}

/// An artifact of ours: a link to the skill's central copy.
fn our_link(skill: &SkillRecord, path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&skill.central_path, path).unwrap();
    // No unprivileged symlink on Windows CI: a junction is the link the
    // engine falls back to there, and resolves to the copy just the same.
    #[cfg(windows)]
    junction::create(&skill.central_path, path).unwrap();
}

fn row_of(
    store: &SkillStore,
    project: &ProjectRecord,
    skill: &SkillRecord,
    tool: &str,
) -> Option<crate::core::skill_store::ProjectSkillAssignmentRecord> {
    store
        .get_project_skill_assignment(&project.id, &skill.id, tool)
        .unwrap()
}

fn item_of<'r>(
    report: &'r project_sync::ProjectSyncReport,
    assignment_id: &str,
) -> &'r project_sync::ProjectSyncOutcome {
    report
        .items
        .iter()
        .find(|item| item.assignment_id.as_deref() == Some(assignment_id))
        .unwrap_or_else(|| panic!("no item for {assignment_id}: {report:?}"))
}

fn is_collision(status: &ProjectSyncOutcomeStatus) -> bool {
    matches!(
        status,
        ProjectSyncOutcomeStatus::Failed {
            error: CommandError::TargetExists { .. }
        }
    )
}

/// Review repro 1: an owned `trae_cn` row under the skill's previous name and
/// a never-synced `trae` row whose current-name path holds a foreign folder.
/// Each row re-syncs by itself: the owner replaces its own artifact, the
/// never-synced row's first sync meets the foreign folder and asks — no
/// ownership is borrowed, so the foreign folder is neither replaced nor
/// settled as ours.
#[test]
fn resync_never_borrows_ownership_from_a_sibling_naming_another_artifact() {
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous-name", true);
    our_link(&skill, &trae_dir(&project).join("previous-name"));
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", false);
    let foreign = trae_dir(&project).join("trae-skill");
    foreign_folder_at(&foreign);

    let report =
        project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000).unwrap();

    assert_eq!(report.items.len(), 2, "one item per row: {report:?}");
    let owner = item_of(&report, "pa-trae_cn");
    assert_eq!(owner.tool, "trae_cn");
    assert!(
        matches!(owner.status, ProjectSyncOutcomeStatus::Synced),
        "{report:?}"
    );
    let first = item_of(&report, "pa-trae");
    assert_eq!(first.tool, "trae");
    assert!(is_collision(&first.status), "{report:?}");
    assert_eq!(
        fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign",
        "the foreign folder is untouched"
    );
    let trae = row_of(&store, &project, &skill, "trae").unwrap();
    assert!(!trae.owns_artifact(), "no ownership was handed over");
    assert_eq!(trae.status, SyncStatus::Error);
    assert!(trae_dir(&project)
        .join("previous-name")
        .symlink_metadata()
        .is_ok());
}

/// Review repro 2, keys reversed: the canonical `trae` row owns its artifact
/// under the previous name; the never-synced `trae_cn` row names a foreign
/// current-name folder. The canonical row's successful re-sync settles only
/// itself, so a later unassign leaves the foreign folder.
#[test]
fn a_settlement_never_makes_a_sibling_naming_another_artifact_its_owner() {
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "previous-name", true);
    our_link(&skill, &trae_dir(&project).join("previous-name"));
    seed_trae_row(&store, &project, &skill, "trae_cn", "trae-skill", false);
    let foreign = trae_dir(&project).join("trae-skill");
    foreign_folder_at(&foreign);

    let report =
        project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000).unwrap();
    assert!(
        matches!(
            item_of(&report, "pa-trae").status,
            ProjectSyncOutcomeStatus::Synced
        ),
        "the canonical row re-syncs its own artifact: {report:?}"
    );
    assert!(is_collision(&item_of(&report, "pa-trae_cn").status));
    let trae_cn = row_of(&store, &project, &skill, "trae_cn").unwrap();
    assert!(
        !trae_cn.owns_artifact(),
        "a settlement of another row makes no row an owner"
    );

    let toggled = project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "trae",
        3100,
    )
    .unwrap();
    assert!(matches!(
        toggled,
        project_sync::ToggleOutcome::Unassigned { .. }
    ));
    assert_eq!(
        fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign",
        "the unassign never deletes a folder no row materialised"
    );
    assert!(
        trae_dir(&project)
            .join("previous-name")
            .symlink_metadata()
            .is_err(),
        "the canonical row's own artifact is removed"
    );
    assert!(store
        .list_project_skill_assignments(&project.id)
        .unwrap()
        .is_empty());
}

/// Review finding 5: two names that are hard links to one symlink inode are
/// still two rows with two recorded paths. The owned `current` re-syncs by
/// itself; the never-written `previous` (a Keep marker) is neither marked
/// owned nor deleted by the unassign — an equal inode grants nothing.
#[cfg(unix)]
#[test]
fn hard_linked_names_never_share_ownership() {
    use crate::core::skill_store::AssignmentTransition;
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "current", true);
    let current = trae_dir(&project).join("current");
    our_link(&skill, &current);
    let previous = trae_dir(&project).join("previous");
    // A hard link to the symlink itself (not its referent): one inode, two
    // names (`linkat` without AT_SYMLINK_FOLLOW, std's choice on Unix).
    fs::hard_link(&current, &previous).expect("hard-link the symlink");
    {
        use std::os::unix::fs::MetadataExt;
        let (a, b) = (
            current.symlink_metadata().unwrap(),
            previous.symlink_metadata().unwrap(),
        );
        assert!(
            b.file_type().is_symlink() && (a.dev(), a.ino()) == (b.dev(), b.ino()),
            "test premise: one symlink inode under two names"
        );
    }
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous", false);
    store
        .transition_assignment("pa-trae_cn", AssignmentTransition::Disabled)
        .unwrap();

    let report =
        project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000).unwrap();
    assert!(
        matches!(
            item_of(&report, "pa-trae").status,
            ProjectSyncOutcomeStatus::Synced
        ),
        "{report:?}"
    );
    let never_written = row_of(&store, &project, &skill, "trae_cn").unwrap();
    assert!(
        !never_written.owns_artifact(),
        "an equal inode is not a write of this row's path"
    );
    assert_eq!(never_written.status, SyncStatus::Disabled);

    project_sync::toggle_skill_assignment(
        &store,
        &central_repo_of(&store),
        &Default::default(),
        &project.id,
        &skill.id,
        "trae",
        3100,
    )
    .unwrap();
    assert!(
        current.symlink_metadata().is_err(),
        "the owned name is removed"
    );
    assert!(
        previous.symlink_metadata().is_ok(),
        "the never-written name is not deleted"
    );
}

/// Pre-1.4.0 siblings recording one path (Amp/Kimi style) are still two rows:
/// the owner's write settles the owner alone. The never-synced sibling's own
/// first sync, run before the owner's in store order, met the stale copy and
/// asked; once the owner has written its link there, the sibling's next
/// re-sync settles it by its own sync — the per-row resync clears what the
/// folder showed.
#[test]
fn siblings_recording_the_same_path_settle_each_by_its_own_sync() {
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", false);
    seed_trae_row(&store, &project, &skill, "trae_cn", "trae-skill", true);
    let artifact = trae_dir(&project).join("trae-skill");
    fs::create_dir_all(&artifact).unwrap();
    fs::write(artifact.join("SKILL.md"), "stale copy of ours").unwrap();
    // The owner deployed that copy and recorded its identity.
    store
        .transition_assignment(
            "pa-trae_cn",
            crate::core::skill_store::AssignmentTransition::SyncCompleted {
                mode: SyncMode::Copy,
                target_path: &artifact.to_string_lossy(),
                synced_at: 1500,
                content_hash: crate::core::content_identity::read(
                    crate::core::content_identity::Source::Directory(&artifact),
                )
                .as_deref(),
            },
        )
        .unwrap();

    let report =
        project_sync::resync_project(&store, &central_repo_of(&store), &project.id, 3000).unwrap();

    assert_eq!(report.items.len(), 2, "{report:?}");
    assert!(
        is_collision(&item_of(&report, "pa-trae").status),
        "a non-owner never replaces the folder: {report:?}"
    );
    assert!(
        matches!(
            item_of(&report, "pa-trae_cn").status,
            ProjectSyncOutcomeStatus::Synced
        ),
        "the owner replaces its own artifact: {report:?}"
    );
    let trae = row_of(&store, &project, &skill, "trae").unwrap();
    assert!(!trae.owns_artifact(), "nothing settled it from the owner");
    assert_eq!(trae.status, SyncStatus::Error);
    assert_eq!(
        fs::read_to_string(artifact.join("SKILL.md")).unwrap(),
        "# Test Skill\nTest content.",
        "the artifact now carries the skill's bytes"
    );
    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    assert_eq!(listing.assignments[0].status, SyncStatus::Error);

    let again = project_sync::resync_assignment(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
        "trae",
        3100,
    )
    .unwrap();
    assert_eq!(again.items.len(), 2, "{again:?}");
    for tool in ["trae", "trae_cn"] {
        let row = row_of(&store, &project, &skill, tool).unwrap();
        assert_eq!(row.status, SyncStatus::Synced, "{tool}");
        assert_eq!(row.synced_at, Some(3100), "{tool}");
    }
    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    assert_eq!(listing.assignments[0].status, SyncStatus::Synced);
}

/// A collision answer applies to the row it names: Keep disables that row
/// alone, never another row of the folder.
#[test]
fn a_collision_answer_leaves_a_sibling_naming_another_artifact_alone() {
    use crate::core::global_sync::OverrideDecision;
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", false);
    foreign_folder_at(&trae_dir(&project).join("trae-skill"));
    // A disabled Keep marker under another name, never synced.
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous-name", false);
    store
        .transition_assignment(
            "pa-trae_cn",
            crate::core::skill_store::AssignmentTransition::Disabled,
        )
        .unwrap();
    let before = row_of(&store, &project, &skill, "trae_cn").unwrap();

    let report = project_sync::resolve_collisions(
        &store,
        &central_repo_of(&store),
        &[project_sync::AssignmentDecision {
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            tool: "trae".to_string(),
            path: asked_path(&store, &project.id, &skill.id, "trae"),
            decision: OverrideDecision::Keep,
        }],
        3000,
    )
    .unwrap();

    assert!(
        matches!(report.items[0].status, ProjectSyncOutcomeStatus::Declined),
        "another row's state does not decide this row's answer: {report:?}"
    );
    assert_eq!(
        row_of(&store, &project, &skill, "trae").unwrap().status,
        SyncStatus::Disabled
    );
    let after = row_of(&store, &project, &skill, "trae_cn").unwrap();
    assert_eq!(
        (after.status, after.synced_at, after.last_error),
        (before.status, before.synced_at, before.last_error),
        "left as it is"
    );
}

/// Sol's finding 101: an Overwrite answer reaches only the row, and the path,
/// it was asked about. Enable admits the owning-but-disabled `trae_cn` row
/// (its ownership cleared) and its first sync meets a foreign folder at
/// `previous`: the ask names that row. The never-synced `trae` error row,
/// whose current-name path holds another foreign folder, was not enabled and
/// never asked about — the answer must not reach it.
#[test]
fn an_overwrite_answer_reaches_only_the_asked_row_and_path() {
    use crate::core::global_sync::OverrideDecision;
    use crate::core::skill_disable::{enable_targets, DisableScope};
    use crate::core::skill_store::AssignmentTransition;
    let (_db, tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous", true);
    store
        .transition_assignment("pa-trae_cn", AssignmentTransition::Disabled)
        .unwrap();
    store.set_skill_disabled_at(&skill.id, Some(2500)).unwrap();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", false);
    let previous = trae_dir(&project).join("previous");
    foreign_folder_at(&previous);
    let alpha = trae_dir(&project).join("trae-skill");
    foreign_folder_at(&alpha);
    let roots = crate::core::environment::HostRoots::under_home(&tmp.path().join("home"));

    let enabled = enable_targets(
        &store,
        &central_repo_of(&store),
        &roots,
        &DisableScope::Skill {
            skill_id: skill.id.clone(),
        },
        3000,
    )
    .unwrap();
    assert_eq!(enabled.projects.items.len(), 1, "{:?}", enabled.projects);
    let asked = &enabled.projects.items[0];
    assert_eq!(asked.assignment_id.as_deref(), Some("pa-trae_cn"));
    assert_eq!(asked.tool, "trae_cn", "the ask carries the row's own key");
    let ProjectSyncOutcomeStatus::Failed {
        error: CommandError::TargetExists { path, .. },
    } = &asked.status
    else {
        panic!("expected a collision: {asked:?}");
    };
    assert!(
        path.ends_with("previous"),
        "the ask shows `previous`: {path}"
    );

    let answered = project_sync::resolve_collisions(
        &store,
        &central_repo_of(&store),
        &[project_sync::AssignmentDecision {
            project_id: asked.project_id.clone(),
            skill_id: asked.skill_id.clone(),
            tool: asked.tool.clone(),
            path: path.clone(),
            decision: OverrideDecision::Overwrite,
        }],
        3100,
    )
    .unwrap();

    assert_eq!(answered.items.len(), 1, "{answered:?}");
    assert_eq!(
        answered.items[0].assignment_id.as_deref(),
        Some("pa-trae_cn")
    );
    assert_eq!(answered.items[0].folder_key, "trae");
    let ProjectSyncOutcomeStatus::Overwritten { path: replaced } = &answered.items[0].status else {
        panic!("not overwritten: {answered:?}");
    };
    assert_eq!(replaced, path, "the line names the folder it replaced");
    assert!(
        previous
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
            || fs::read_to_string(previous.join("SKILL.md")).unwrap() != "foreign",
        "the asked path now holds the skill"
    );
    assert_eq!(
        fs::read_to_string(alpha.join("SKILL.md")).unwrap(),
        "foreign",
        "a path the ask never showed is untouched"
    );
    let trae = row_of(&store, &project, &skill, "trae").unwrap();
    assert!(!trae.owns_artifact());
    assert_eq!(trae.status, SyncStatus::Error);
}

/// A skill-grain Enable re-materialises each disabled row by itself, at its
/// own recorded path, as it did before rows were per folder; the listing reads
/// the folder as one, enabled.
#[test]
fn enable_rematerialises_each_disabled_row_at_its_own_path() {
    use crate::core::skill_disable::{disable_targets, enable_targets, DisableScope};
    let (_db, tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", true);
    our_link(&skill, &trae_dir(&project).join("trae-skill"));
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous-name", true);
    our_link(&skill, &trae_dir(&project).join("previous-name"));
    let roots = crate::core::environment::HostRoots::under_home(&tmp.path().join("home"));
    let scope = DisableScope::Skill {
        skill_id: skill.id.clone(),
    };

    disable_targets(&store, &central_repo_of(&store), &roots, &scope, 3000).unwrap();
    for name in ["trae-skill", "previous-name"] {
        assert!(trae_dir(&project).join(name).symlink_metadata().is_err());
    }

    let report = enable_targets(&store, &central_repo_of(&store), &roots, &scope, 3100).unwrap();

    assert_eq!(report.projects.items.len(), 2, "{:?}", report.projects);
    for (tool, name) in [("trae", "trae-skill"), ("trae_cn", "previous-name")] {
        assert!(
            trae_dir(&project).join(name).symlink_metadata().is_ok(),
            "{name}"
        );
        let row = row_of(&store, &project, &skill, tool).unwrap();
        assert!(row.owns_artifact(), "{tool}");
        assert_eq!(row.status, SyncStatus::Synced, "{tool}");
        assert_eq!(row.skill_name, name, "{tool} keeps its own path");
    }
    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    assert_eq!(listing.assignments.len(), 1);
    assert_eq!(listing.assignments[0].status, SyncStatus::Synced);
}

/// Review finding 7: Enable never deletes a disabled record. A never-owned
/// Keep marker over a foreign folder under another name keeps its record and
/// its path; its own first sync meets the foreign folder and asks (the row
/// stays a non-owner, `error`, for the overwrite ask), the folder stays, and
/// the other row of the folder is enabled by its own sync.
#[test]
fn enable_keeps_a_keep_marker_over_a_foreign_folder_as_its_own_row() {
    use crate::core::skill_disable::{disable_targets, enable_targets, DisableScope};
    use crate::core::skill_store::AssignmentTransition;
    let (_db, tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", true);
    our_link(&skill, &trae_dir(&project).join("trae-skill"));
    // The operator once answered Keep over a foreign folder at the old name.
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous-name", false);
    store
        .transition_assignment("pa-trae_cn", AssignmentTransition::Disabled)
        .unwrap();
    let foreign = trae_dir(&project).join("previous-name");
    foreign_folder_at(&foreign);
    let roots = crate::core::environment::HostRoots::under_home(&tmp.path().join("home"));
    let scope = DisableScope::Skill {
        skill_id: skill.id.clone(),
    };
    let disabled = disable_targets(&store, &central_repo_of(&store), &roots, &scope, 3000).unwrap();
    assert_eq!(
        fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign",
        "{disabled:?}"
    );

    let report = enable_targets(&store, &central_repo_of(&store), &roots, &scope, 3100).unwrap();

    assert_eq!(report.projects.items.len(), 2, "{:?}", report.projects);
    assert!(matches!(
        item_of(&report.projects, "pa-trae").status,
        ProjectSyncOutcomeStatus::Synced
    ));
    assert!(is_collision(
        &item_of(&report.projects, "pa-trae_cn").status
    ));
    assert!(report.projects.skipped_projects.is_empty());
    let marker = row_of(&store, &project, &skill, "trae_cn").expect("the record is kept");
    assert_eq!(marker.skill_name, "previous-name", "its own path is kept");
    assert!(!marker.owns_artifact());
    assert_eq!(
        fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign",
        "the foreign folder stays"
    );
    assert_eq!(
        store
            .list_project_skill_assignments(&project.id)
            .unwrap()
            .len(),
        2
    );
}

/// Sol's finding 104: the project total is the listing's own fold. A folder
/// whose rows disagree shows one state in the matrix and the same state in
/// the total, and the per-row resync that settles the rows clears both.
#[test]
fn the_project_total_reads_the_same_fold_as_the_listing() {
    use crate::core::sync_status::{aggregate, ProjectSyncStatus};
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", true);
    our_link(&skill, &trae_dir(&project).join("trae-skill"));
    // A sibling row whose first sync failed, on another name, with nothing
    // in its way: its own re-sync can settle it.
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous-name", false);

    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    assert_eq!(listing.assignments.len(), 1);
    let shown = aggregate(listing.assignments.iter().map(|a| a.status));
    assert_eq!(
        shown,
        ProjectSyncStatus::Error,
        "the matrix shows the error"
    );
    assert_eq!(
        store.project_aggregate(&project.id).unwrap().sync_status,
        shown,
        "the total agrees with the matrix"
    );

    project_sync::resync_assignment(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
        "trae",
        3000,
    )
    .unwrap();

    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    let shown = aggregate(listing.assignments.iter().map(|a| a.status));
    assert_eq!(shown, ProjectSyncStatus::Synced, "{listing:?}");
    assert_eq!(
        store.project_aggregate(&project.id).unwrap().sync_status,
        shown
    );
}

/// Astra 204: a disabled sibling never hides the folder's other rows from the
/// listing or the total. A failed removal (`error`, still owning its link)
/// beside a settled Disable shows the error in both, with the disabled intent
/// carried; a `disabled` row beside a live link reads disabled in the matrix,
/// yet the total counts the link still on disk instead of reading empty.
#[test]
fn a_disabled_sibling_hides_no_failure_and_no_live_link_from_listing_or_total() {
    use crate::core::skill_store::AssignmentTransition;
    use crate::core::sync_status::ProjectSyncStatus;
    let (_db, _tmp, store, project, skill) = trae_project();
    seed_trae_row(&store, &project, &skill, "trae", "trae-skill", true);
    our_link(&skill, &trae_dir(&project).join("trae-skill"));
    seed_trae_row(&store, &project, &skill, "trae_cn", "previous-name", true);
    store
        .transition_assignment("pa-trae_cn", AssignmentTransition::Disabled)
        .unwrap();

    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    assert_eq!(listing.assignments.len(), 1);
    let folder = &listing.assignments[0];
    assert_eq!(folder.status, SyncStatus::Disabled);
    assert!(folder.facts.disabled && folder.facts.deployed, "{folder:?}");
    assert_eq!(
        store.project_aggregate(&project.id).unwrap().sync_status,
        ProjectSyncStatus::Synced,
        "the live link still counts"
    );

    // The folder row's removal failed: the error shows ahead of the muted row.
    store
        .transition_assignment(
            "pa-trae",
            AssignmentTransition::SyncFailed {
                error: "removal failed",
            },
        )
        .unwrap();
    let listing = project_sync::list_assignments_with_staleness(&store, &project.id).unwrap();
    let folder = &listing.assignments[0];
    assert_eq!(folder.status, SyncStatus::Error);
    assert!(folder.facts.disabled && folder.facts.deployed, "{folder:?}");
    assert_eq!(
        store.project_aggregate(&project.id).unwrap().sync_status,
        ProjectSyncStatus::Error
    );
}

/// The folder in the way was moved aside while the ask was open: the answered
/// Overwrite replaces nothing, so it is a plain deploy, never `overwritten`.
#[test]
fn an_overwrite_into_a_place_emptied_since_the_ask_is_a_plain_deploy() {
    use crate::core::global_sync::OverrideDecision;
    let (_db_dir, store) = make_store();
    let tmpdir = tempfile::tempdir().unwrap();
    let (project, skill, dir) = missing_folder_fixture(tmpdir.path(), &store, "emptied");
    colliding_row(&store, &project, &skill, &dir);
    let occupant = dir.join(".claude/skills").join(&skill.name);
    let asked = asked_path(&store, &project.id, &skill.id, "claude_code");
    fs::rename(&occupant, dir.join(".claude/skills/moved-aside")).unwrap();

    let report = project_sync::resolve_collisions(
        &store,
        &central_repo_of(&store),
        &[project_sync::AssignmentDecision {
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            tool: "claude_code".into(),
            path: asked,
            decision: OverrideDecision::Overwrite,
        }],
        3000,
    )
    .unwrap();

    assert!(
        matches!(report.items[0].status, ProjectSyncOutcomeStatus::Synced),
        "{:?}",
        report.items[0].status
    );
}

// ---------------------------------------------------------------------------
// A row records where its Deployment was written (round 20 ticket 11)
// ---------------------------------------------------------------------------

/// A Kilo assignment as 1.3.6 left it: its link at the project's
/// `.kilocode/skills/alpha`, recorded there by the V13 backfill, while Kilo's
/// project dir is `.kilo/skills` now. Answers the old place and the new one.
fn unmoved_kilo_row(
    store: &SkillStore,
    project: &ProjectRecord,
    skill: &SkillRecord,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let old = Path::new(&project.path)
        .join(".kilocode/skills")
        .join(&skill.name);
    our_link(skill, &old);
    store
        .add_project_skill_assignment(&crate::core::skill_store::ProjectSkillAssignmentRecord {
            id: "pa-kilo".to_string(),
            project_id: project.id.clone(),
            skill_id: skill.id.clone(),
            skill_name: skill.name.clone(),
            tool: "kilo_code".to_string(),
            mode: SyncMode::Symlink,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1500),
            content_hash: None,
            created_at: 1500,
            target_path: Some(old.to_string_lossy().into_owned()),
        })
        .unwrap();
    let new = Path::new(&project.path)
        .join(".kilo/skills")
        .join(&skill.name);
    (old, new)
}

fn present(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Until the redeploy moves it, a row whose harness's project dir was
/// corrected keeps its old meaning in every mutation (ADR-0007 rule 2): the
/// listing finds it, a re-sync, Disable, Enable and an unassign act at the
/// recorded place, and nothing is written to or read from the new dir. A
/// reader that re-derived the path would read the row as missing, write a
/// second copy, or report the old link removed and orphan it.
#[test]
fn an_unmoved_row_is_read_written_and_removed_where_it_was_deployed() {
    use crate::core::environment::HostRoots;
    use crate::core::skill_disable::{disable_targets, enable_targets, DisableScope};
    let (_db_dir, store) = make_store();
    let tmp = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmp.path(), "alpha");
    let project_dir = tmp.path().join("proj");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "alpha",
        &skill_dir.to_string_lossy(),
    );
    let central = central_repo_of(&store);
    let roots = HostRoots::under_home(&tmp.path().join("home"));
    let (old, new) = unmoved_kilo_row(&store, &project, &skill);
    let status = || row_of(&store, &project, &skill, "kilo_code").map(|row| row.status);

    assert_eq!(
        list_reconciled(&store, &project.id)[0].status,
        SyncStatus::Synced
    );

    fs::remove_file(&old)
        .or_else(|_| fs::remove_dir(&old))
        .unwrap();
    let report = project_sync::resync_project(&store, &central, &project.id, 2000).unwrap();
    assert_eq!(report.synced(), 1, "{report}");
    assert!(present(&old), "re-synced where it was deployed");

    let scope = DisableScope::Skill {
        skill_id: skill.id.clone(),
    };
    disable_targets(&store, &central, &roots, &scope, 3000).unwrap();
    assert!(!present(&old), "Disable takes the artifact off disk");
    assert_eq!(status(), Some(SyncStatus::Disabled));
    enable_targets(&store, &central, &roots, &scope, 4000).unwrap();
    assert!(present(&old), "Enable deploys it at its recorded place");
    assert_eq!(status(), Some(SyncStatus::Synced));
    assert!(!present(&new), "no mutation wrote the corrected dir");

    let report = crate::core::artifact_removal::remove_skill(&store, &central, &roots, &skill.id)
        .expect("delete");
    assert!(report.record_deleted, "{report}");
    assert_eq!(report.targets[0].path, old, "{report}");
    assert!(!present(&old), "Delete never orphans the old link");
}

/// The recorded place is a stored string, so a removal is claimed inside the
/// project folders managed for the row's harness, as they are now and as they
/// were: a record naming another folder of the project is refused, whatever
/// link stands there.
#[test]
fn a_recorded_place_outside_the_harness_project_folders_is_never_removed() {
    let (_db_dir, store) = make_store();
    let tmp = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmp.path(), "alpha");
    let project_dir = tmp.path().join("proj");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "alpha",
        &skill_dir.to_string_lossy(),
    );
    unmoved_kilo_row(&store, &project, &skill);
    let stray = project_dir.join("Documents/alpha");
    our_link(&skill, &stray);
    rusqlite::Connection::open(store.db_path())
        .unwrap()
        .execute(
            "UPDATE project_skill_assignments SET target_path = ?1",
            [stray.to_string_lossy()],
        )
        .unwrap();

    let report = project_sync::unassign_skill_from_project(
        &store,
        &central_repo_of(&store),
        &project.id,
        &skill.id,
    )
    .unwrap();

    assert!(
        matches!(
            &report.targets[0].status,
            crate::core::artifact_removal::RemovalTargetStatus::Failed {
                error: crate::core::errors::CommandError::RemovalRefused {
                    reason: crate::core::errors::RemovalRefusal::ResolvesElsewhere,
                    ..
                }
            }
        ),
        "{report}"
    );
    assert!(present(&stray));
    assert_eq!(
        row_of(&store, &project, &skill, "kilo_code")
            .unwrap()
            .status,
        SyncStatus::Error,
        "the row is kept (ADR-0002)"
    );
}

/// Goose's project folder is the AGENTS group's now, and its unmoved row
/// still serves it from `.goose/skills`: a bulk assign to the project's
/// `.agents/skills` is told to move it first. "Already assigned" would claim
/// the skill is where the group reads, and a second row would be a duplicate
/// the redeploy has to collapse. An unticked group entry takes its own rows
/// with it, whatever absorbed harness the project still has stored.
#[test]
fn a_folder_whose_only_row_has_not_moved_is_pending_not_assigned() {
    let (_db_dir, store) = make_store();
    let tmp = tempfile::tempdir().unwrap();
    let skill_dir = make_skill_dir(tmp.path(), "alpha");
    let project_dir = tmp.path().join("proj");
    fs::create_dir_all(&project_dir).unwrap();
    let (project, skill) = register_project_and_skill(
        &store,
        &project_dir.to_string_lossy(),
        "alpha",
        &skill_dir.to_string_lossy(),
    );
    let central = central_repo_of(&store);
    let (kilo_place, _) = unmoved_kilo_row(&store, &project, &skill);
    let old = project_dir.join(".goose/skills/alpha");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::rename(&kilo_place, &old).unwrap();
    rusqlite::Connection::open(store.db_path())
        .unwrap()
        .execute(
            "UPDATE project_skill_assignments SET tool = 'goose', target_path = ?1",
            [old.to_string_lossy()],
        )
        .unwrap();
    add_tools(&store, &project, &["goose", "agents_skills"]);

    let report = project_sync::assign_skill_to_project_tools(
        &store,
        &central,
        &Default::default(),
        &project.id,
        &skill.id,
        2000,
    )
    .unwrap();

    assert_eq!(report.items.len(), 1, "one folder: {report}");
    assert!(
        matches!(
            &report.items[0].status,
            ProjectSyncOutcomeStatus::Skipped {
                reason: project_sync::ProjectSyncSkip::RedeployPending { path }
            } if Path::new(path) == old
        ),
        "{report}"
    );
    assert!(!present(&project_dir.join(".agents/skills/alpha")));

    // The group's own row, beside Goose's.
    let ours = project_dir.join(".agents/skills/alpha");
    our_link(&skill, &ours);
    let goose = row_of(&store, &project, &skill, "goose").unwrap();
    store
        .add_project_skill_assignment(&crate::core::skill_store::ProjectSkillAssignmentRecord {
            id: "pa-group".to_string(),
            tool: "agents_skills".to_string(),
            target_path: Some(ours.to_string_lossy().into_owned()),
            ..goose
        })
        .unwrap();
    let report = project_sync::assign_skill_to_project_tools(
        &store,
        &central,
        &Default::default(),
        &project.id,
        &skill.id,
        2000,
    )
    .unwrap();
    assert!(
        matches!(
            report.items[0].status,
            ProjectSyncOutcomeStatus::AlreadyAssigned
        ),
        "{report}"
    );

    crate::core::project_ops::configure_project_tools(
        &store,
        &central,
        &project.id,
        &keys(&["goose"]),
        None,
    )
    .unwrap();
    assert!(!present(&ours), "the unticked entry's Deployment goes");
    assert!(present(&old), "Goose's own stays until it moves");
}
