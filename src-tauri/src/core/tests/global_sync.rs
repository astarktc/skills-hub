//! Tests for `core::global_sync` — the deterministic half of global-tool
//! sync: overwrite policy, error classification, and record fan-out.
//! (Removal moved to `artifact_removal.rs` in ticket 03.)
//!
//! `sync_skill_into_root` is driven directly;
//! the environment-probing entry points take an explicit `home`, so no test
//! touches the operator's real home directory or installed tools.

use crate::core::environment::HostRoots;
use crate::core::ownership::Deployed;
use crate::core::removal_fence::central_repo_of;
use crate::core::sync_status::{SyncMode, SyncStatus};
use std::fs;
use std::path::Path;

use crate::core::global_sync::{
    plan_batch_tool_targets, sync_skill_into_root, sync_skills_to_planned_tools,
    sync_skills_to_tools, BatchOverride, BatchPolicy, BatchSkill, BatchTargetStatus,
    GlobalSyncError, OverrideDecision, OverwritePolicy, PlannedToolTarget,
};
use crate::core::skill_store::{SkillRecord, SkillStore};
use crate::core::tool_adapters::{adapter_by_key, mark_installed_in, ToolAdapter};

fn make_store(base: &Path) -> SkillStore {
    let store = SkillStore::new(base.join("test.db"));
    store.ensure_schema().expect("ensure_schema");
    // Each harness's own folder, unless a case says otherwise.
    crate::core::settings::test_placement::prefer_shared_folders(&store, false);
    store
}

/// skill_targets has a foreign key on skills — seed the parent row.
fn seed_skill(store: &SkillStore, id: &str) {
    let skill = SkillRecord {
        id: id.to_string(),
        name: id.to_string(),
        description: None,
        source_type: "local".to_string(),
        source_ref: None,
        source_subpath: None,
        source_revision: None,
        central_path: format!("/tmp/central/{}", id),
        content_hash: None,
        created_at: 1,
        updated_at: 1,
        last_sync_at: None,
        last_seen_at: 1,
        status: "ok".to_string(),
        imported_from_tool: None,
    };
    store.upsert_skill(&skill).expect("seed skill");
}

fn make_skill_dir(base: &Path, name: &str, content: &str) -> std::path::PathBuf {
    let dir = base.join(name);
    fs::create_dir_all(&dir).expect("create skill dir");
    fs::write(dir.join("SKILL.md"), content).expect("write SKILL.md");
    dir
}

fn no_overwrite() -> OverwritePolicy {
    OverwritePolicy {
        overwrite: false,
        overwrite_if_same_content: false,
    }
}

fn claude() -> &'static ToolAdapter {
    adapter_by_key("claude_code").expect("claude_code adapter")
}

/// One folder, one row: the sync records the folder's row and nothing per
/// sibling (the per-sharer record fan-out is retired).
#[test]
fn sync_creates_target_and_records_one_row_for_the_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# Skill");
    let tool_root = dir.path().join("skills-root");

    // Amp and Kimi Code share one folder, keyed `amp`.
    let amp = adapter_by_key("amp").expect("amp adapter");

    let outcome = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        amp,
        &tool_root,
        &source,
        "skill-1",
        "my-skill",
        &no_overwrite(),
        &Deployed::none(),
        "amp",
        1000,
    )
    .expect("sync");

    assert_eq!(outcome.target_path, tool_root.join("my-skill"));
    assert!(outcome.target_path.exists());

    let record = store
        .get_skill_target("skill-1", "amp")
        .expect("query")
        .expect("the folder's row");
    assert_eq!(record.target_path, outcome.target_path.to_string_lossy());
    assert_eq!(record.mode, outcome.mode_used);
    assert_eq!(record.status, SyncStatus::Synced);
    assert_eq!(record.synced_at, Some(1000));
    assert!(
        store
            .get_skill_target("skill-1", "kimi_cli")
            .expect("query")
            .is_none(),
        "no row per sibling"
    );
    assert_eq!(store.list_skill_targets("skill-1").expect("list").len(), 1);
}

#[test]
fn sync_without_overwrite_fails_with_target_exists() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# Skill");
    let tool_root = dir.path().join("skills-root");
    // Pre-existing unrelated dir at the target path.
    fs::create_dir_all(tool_root.join("my-skill")).expect("occupy target");
    fs::write(tool_root.join("my-skill/other.md"), "other").expect("occupy target");

    let adapter = claude();
    let err = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &source,
        "skill-1",
        "my-skill",
        &no_overwrite(),
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect_err("must fail");

    match err {
        GlobalSyncError::TargetExists {
            target_path,
            occupant,
        } => {
            assert_eq!(target_path, tool_root.join("my-skill"));
            // The ask's facts are observed where the collision is raised.
            assert!(occupant.modified_at.is_some());
            assert!(!occupant.same_content);
        }
        other => panic!("expected TargetExists, got {:?}", other),
    }
    // No record must be written on failure.
    assert!(store
        .get_skill_target("skill-1", "claude_code")
        .expect("query")
        .is_none());
}

#[test]
fn sync_with_overwrite_replaces_existing_target() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# New");
    let tool_root = dir.path().join("skills-root");
    fs::create_dir_all(tool_root.join("my-skill")).expect("occupy target");
    fs::write(tool_root.join("my-skill/SKILL.md"), "# Old").expect("occupy target");

    let adapter = claude();
    let outcome = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &source,
        "skill-1",
        "my-skill",
        &OverwritePolicy {
            overwrite: true,
            overwrite_if_same_content: false,
        },
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect("sync");
    assert!(outcome.target_path.exists());
}

#[test]
fn overwrite_if_same_content_only_replaces_identical_targets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    seed_skill(&store, "skill-2");
    let source = make_skill_dir(dir.path(), "central-skill", "# Same");
    for id in ["skill-1", "skill-2"] {
        let mut skill = store.get_skill_by_id(id).unwrap().unwrap();
        let central = if id == "skill-1" {
            source.clone()
        } else {
            make_skill_dir(dir.path(), "central-second", "# Same")
        };
        skill.central_path = central.to_string_lossy().into_owned();
        crate::core::content_identity::record(&store, &mut skill).unwrap();
    }
    let tool_root = dir.path().join("skills-root");
    let policy = OverwritePolicy {
        overwrite: false,
        overwrite_if_same_content: true,
    };
    let adapter = claude();

    // Target with identical content: allowed to replace.
    make_skill_dir(&tool_root, "my-skill", "# Same");
    assert!(crate::core::content_identity::same_content(
        crate::core::content_identity::Source::Managed {
            store: &store,
            skill_id: "skill-1"
        },
        &tool_root.join("my-skill")
    ));
    sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &source,
        "skill-1",
        "my-skill",
        &policy,
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect("same-content sync must succeed");

    // Target with different content: refused.
    make_skill_dir(&tool_root, "other-skill", "# Different");
    let err = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &source,
        "skill-2",
        "other-skill",
        &policy,
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect_err("different content must not be replaced");
    assert!(matches!(err, GlobalSyncError::TargetExists { .. }));
}

/// Review F3: the ask's `same_content` fact reads the skill's stored
/// identity (`Source::Managed`), the same read the overwrite policy decided
/// with — never a re-hash of the central copy. Three cases: the stored
/// identity disagrees with the central bytes, the identity is unknown, and a
/// target identical to the stored identity (replaced in the first pass).
#[test]
fn the_collision_fact_reads_the_stored_identity_like_the_policy() {
    use crate::core::content_identity;
    let same_content_policy = OverwritePolicy {
        overwrite: false,
        overwrite_if_same_content: true,
    };
    let adapter = claude();

    // Stored A, central bytes changed to B without recording, target B.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let central = make_skill_dir(dir.path(), "central", "# A");
    let mut skill = store.get_skill_by_id("skill-1").unwrap().unwrap();
    skill.central_path = central.to_string_lossy().into_owned();
    content_identity::record(&store, &mut skill).unwrap();
    fs::write(central.join("SKILL.md"), "# B").unwrap();
    let tool_root = dir.path().join("skills-root");
    make_skill_dir(&tool_root, "my-skill", "# B");
    let err = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &central,
        "skill-1",
        "my-skill",
        &same_content_policy,
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect_err("the stored identity differs: not replaced");
    match err {
        GlobalSyncError::TargetExists { occupant, .. } => {
            assert!(!occupant.same_content, "the fact agrees with the policy");
        }
        other => panic!("expected TargetExists, got {other:?}"),
    }
    assert_eq!(
        fs::read_to_string(tool_root.join("my-skill/SKILL.md")).unwrap(),
        "# B"
    );

    // Unknown identity (no skill row to read): never "same", even though
    // the target is byte-identical to the source directory.
    make_skill_dir(&tool_root, "ghost", "# B");
    let err = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &central,
        "no-such-skill",
        "ghost",
        &same_content_policy,
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect_err("unknown identity: not replaced");
    match err {
        GlobalSyncError::TargetExists { occupant, .. } => assert!(!occupant.same_content),
        other => panic!("expected TargetExists, got {other:?}"),
    }

    // A target identical to the stored identity is replaced in the first pass.
    fs::write(central.join("SKILL.md"), "# A").unwrap();
    make_skill_dir(&tool_root, "same", "# A");
    let outcome = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &central,
        "skill-1",
        "same",
        &same_content_policy,
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect("same content: replaced silently");
    assert!(outcome.replaced);
}

/// A copy-only capability (no shipped entry carries it any more) is honoured
/// by the global path and recorded as copy mode.
#[test]
fn copy_only_capability_gets_copy_mode() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# Skill");
    let tool_root = dir.path().join("skills-root");

    let mut copy_only = adapter_by_key("cursor").expect("cursor adapter").clone();
    copy_only.supports_symlink = false;
    let cursor = crate::core::tool_adapters::test_overrides::shadow(copy_only);
    let outcome = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        cursor,
        &tool_root,
        &source,
        "skill-1",
        "my-skill",
        &no_overwrite(),
        &Deployed::none(),
        cursor.key(),
        1000,
    )
    .expect("sync");
    assert_eq!(outcome.mode_used.as_str(), "copy");
    let record = store
        .get_skill_target("skill-1", "cursor")
        .expect("query")
        .expect("record");
    assert_eq!(record.mode, SyncMode::Copy);
}

// ---------------------------------------------------------------------------
// Batch engine (`sync_skills_to_planned_tools`) — driven with fabricated
// planned targets so no test touches the real environment.
// ---------------------------------------------------------------------------

fn batch_skill(id: &str, name: &str, source: &Path) -> BatchSkill {
    BatchSkill {
        skill_id: id.to_string(),
        skill_name: name.to_string(),
        source_path: source.to_path_buf(),
    }
}

fn planned(adapter: &'static ToolAdapter, root: &Path, installed: bool) -> PlannedToolTarget {
    PlannedToolTarget {
        adapter,
        folder_key: adapter.key().to_string(),
        root: root.to_path_buf(),
        installed,
        detected: crate::core::placement::InstalledSet::from_keys(
            installed.then_some(adapter.key()),
        ),
        arrivals: Vec::new(),
        by_identity: false,
    }
}

#[test]
fn batch_syncs_each_skill_to_each_installed_tool() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    seed_skill(&store, "skill-2");
    let source_a = make_skill_dir(dir.path(), "central-a", "# A");
    let source_b = make_skill_dir(dir.path(), "central-b", "# B");

    let claude_root = dir.path().join("claude-root");
    let cursor_root = dir.path().join("cursor-root");
    let cursor = adapter_by_key("cursor").expect("cursor adapter");
    let targets = vec![
        planned(claude(), &claude_root, true),
        planned(cursor, &cursor_root, true),
    ];

    let skills = vec![
        batch_skill("skill-1", "skill-a", &source_a),
        batch_skill("skill-2", "skill-b", &source_b),
    ];

    let mut ticks: Vec<(usize, usize, String, String)> = Vec::new();
    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &targets,
        &BatchPolicy::default(),
        1000,
        |p| {
            ticks.push((
                p.index,
                p.total,
                p.skill_name.to_string(),
                p.tool_key.to_string(),
            ));
        },
    );

    assert_eq!(outcomes.len(), 4);
    assert!(outcomes
        .iter()
        .all(|o| matches!(o.status, BatchTargetStatus::Synced { .. })));
    assert!(claude_root.join("skill-a").exists());
    assert!(claude_root.join("skill-b").exists());
    assert!(cursor_root.join("skill-a").exists());
    assert!(cursor_root.join("skill-b").exists());

    // Progress: one 1-based tick per attempted pair, shared total.
    assert_eq!(ticks.len(), 4);
    assert_eq!(ticks[0].0, 1);
    assert_eq!(ticks[3].0, 4);
    assert!(ticks.iter().all(|t| t.1 == 4));
}

#[test]
fn batch_dedupes_targets_naming_one_folder_and_records_one_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# Skill");

    let shared_root = dir.path().join("shared-root");
    let amp = adapter_by_key("amp").expect("amp adapter");
    // Amp and Kimi Code asked for: both name the folder `amp`, so the second
    // is deduped and one row is recorded, keyed by the folder.
    let first = planned(amp, &shared_root, true);
    let second = planned(amp, &shared_root, true);

    let skills = vec![batch_skill("skill-1", "my-skill", &source)];
    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[first, second],
        &BatchPolicy::default(),
        1000,
        |_| {},
    );

    // One attempted pair only — the duplicate folder produced no second outcome.
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].tool_key, "amp");
    assert!(matches!(
        outcomes[0].status,
        BatchTargetStatus::Synced { .. }
    ));
    // …and one row, the folder's.
    let rows = store.list_skill_targets("skill-1").expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tool, "amp");
}

#[test]
fn batch_skips_not_installed_tools_with_typed_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# Skill");

    let installed_root = dir.path().join("installed-root");
    let cursor = adapter_by_key("cursor").expect("cursor adapter");
    let targets = vec![
        planned(claude(), &installed_root, true),
        planned(cursor, &dir.path().join("absent-root"), false),
    ];

    let skills = vec![batch_skill("skill-1", "my-skill", &source)];
    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &targets,
        &BatchPolicy::default(),
        1000,
        |_| {},
    );

    assert_eq!(outcomes.len(), 2);
    let skipped = outcomes
        .iter()
        .find(|o| o.tool_key == "cursor")
        .expect("cursor outcome");
    match &skipped.status {
        BatchTargetStatus::Skipped {
            error: crate::core::errors::CommandError::ToolNotInstalled { tool },
        } => assert_eq!(tool, "cursor"),
        other => panic!("expected Skipped(ToolNotInstalled), got {:?}", other),
    }
    // The not-installed tool got no filesystem write and no record.
    assert!(store
        .get_skill_target("skill-1", "cursor")
        .expect("query")
        .is_none());
}

#[test]
fn batch_isolates_per_target_failures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# New");

    let blocked_root = dir.path().join("blocked-root");
    // Occupy the target path with different content and no overwrite → the
    // first pair fails with TargetExists; the second must still run.
    make_skill_dir(&blocked_root, "my-skill", "# Old");
    let clean_root = dir.path().join("clean-root");
    let cursor = adapter_by_key("cursor").expect("cursor adapter");
    let targets = vec![
        planned(claude(), &blocked_root, true),
        planned(cursor, &clean_root, true),
    ];

    let skills = vec![batch_skill("skill-1", "my-skill", &source)];
    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &targets,
        &BatchPolicy::default(),
        1000,
        |_| {},
    );

    assert_eq!(outcomes.len(), 2);
    assert!(matches!(
        outcomes[0].status,
        BatchTargetStatus::Failed {
            error: crate::core::errors::CommandError::TargetExists { .. }
        }
    ));
    assert!(matches!(
        outcomes[1].status,
        BatchTargetStatus::Synced { .. }
    ));
    assert!(clean_root.join("my-skill").exists());
}

#[test]
fn batch_override_applies_to_the_folder_its_key_names() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# New");

    // Target adapter is claude_code; the override names amp. They do NOT
    // share a dir, so the override must not apply → TargetExists.
    let root_a = dir.path().join("root-a");
    make_skill_dir(&root_a, "my-skill", "# Old");
    let policy_neq = BatchPolicy {
        overwrite: false,
        overwrite_if_same_content: false,
        overrides: vec![BatchOverride {
            skill_id: "skill-1".to_string(),
            tool_key: "amp".to_string(),
            decision: OverrideDecision::Overwrite,
            path: None,
        }],
    };
    let skills = vec![batch_skill("skill-1", "my-skill", &source)];
    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[planned(claude(), &root_a, true)],
        &policy_neq,
        1000,
        |_| {},
    );
    assert!(matches!(
        outcomes[0].status,
        BatchTargetStatus::Failed {
            error: crate::core::errors::CommandError::TargetExists { .. }
        }
    ));

    // Override naming kimi_cli while the target is the folder `amp` — Kimi
    // Code is served by it (they share ~/.config/agents/skills) — must apply
    // and replace the target.
    let kimi = adapter_by_key("kimi_cli");
    let amp = adapter_by_key("amp").expect("amp adapter");
    if let Some(kimi) = kimi {
        assert_eq!(
            kimi.skills_dir, amp.skills_dir,
            "test premise: amp and kimi share a skills dir"
        );
        let root_b = dir.path().join("root-b");
        make_skill_dir(&root_b, "my-skill", "# Old");
        let policy_shared = BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: false,
            overrides: vec![BatchOverride {
                skill_id: "skill-1".to_string(),
                tool_key: kimi.key().to_string(),
                decision: OverrideDecision::Overwrite,
                path: None,
            }],
        };
        let outcomes = sync_skills_to_planned_tools(
            &store,
            &central_repo_of(&store),
            &skills,
            &[planned(amp, &root_b, true)],
            &policy_shared,
            1000,
            |_| {},
        );
        assert!(
            matches!(outcomes[0].status, BatchTargetStatus::Overwritten { .. }),
            "shared-dir override must apply: {:?}",
            outcomes[0].status
        );
    }
}

#[test]
fn batch_direct_override_forces_overwrite_for_that_skill_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    seed_skill(&store, "skill-2");
    let source_a = make_skill_dir(dir.path(), "central-a", "# New A");
    let source_b = make_skill_dir(dir.path(), "central-b", "# New B");

    let root = dir.path().join("root");
    make_skill_dir(&root, "skill-a", "# Old A");
    make_skill_dir(&root, "skill-b", "# Old B");

    let policy = BatchPolicy {
        overwrite: false,
        overwrite_if_same_content: false,
        overrides: vec![BatchOverride {
            skill_id: "skill-1".to_string(),
            tool_key: "claude_code".to_string(),
            decision: OverrideDecision::Overwrite,
            path: None,
        }],
    };
    let skills = vec![
        batch_skill("skill-1", "skill-a", &source_a),
        batch_skill("skill-2", "skill-b", &source_b),
    ];
    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[planned(claude(), &root, true)],
        &policy,
        1000,
        |_| {},
    );

    assert_eq!(outcomes.len(), 2);
    // skill-1 had the override → replaced; skill-2 did not → TargetExists.
    assert!(matches!(
        outcomes[0].status,
        BatchTargetStatus::Overwritten { .. }
    ));
    assert!(matches!(
        outcomes[1].status,
        BatchTargetStatus::Failed {
            error: crate::core::errors::CommandError::TargetExists { .. }
        }
    ));
}

// ---------------------------------------------------------------------------
// classify_sync_error: classification is downcast-based, so it must survive
// arbitrary message rewording/context wrapping (ADR 0001 — no prose sniffing).
// ---------------------------------------------------------------------------

#[test]
fn classification_recovers_target_exists_by_downcast_despite_reworded_message() {
    let adapter = claude();
    let tool_root = Path::new("/tmp/root");
    let target = Path::new("/tmp/root/my-skill");

    // Bury the typed value under context layers with completely different prose.
    let err = anyhow::Error::new(crate::core::sync_engine::TargetExistsError {
        target: target.to_path_buf(),
        occupant: crate::core::sync_engine::Occupant {
            modified_at: Some(7),
            same_content: true,
            owner: crate::core::errors::OccupantOwner::Foreign,
        },
    })
    .context("some totally reworded wrapper text");

    let classified = super::classify_sync_error(err, adapter, tool_root, target);
    match classified {
        GlobalSyncError::TargetExists {
            target_path,
            occupant,
        } => {
            assert_eq!(target_path, target);
            assert_eq!(occupant.modified_at, Some(7));
            assert!(occupant.same_content);
        }
        other => panic!("expected TargetExists, got {:?}", other),
    }
}

#[test]
fn classification_recovers_permission_denied_by_io_error_kind() {
    let adapter = claude();
    let tool_root = Path::new("/tmp/root");
    let target = Path::new("/tmp/root/my-skill");

    let io_err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "nope");
    let err = anyhow::Error::new(io_err).context("copy file somewhere");

    let classified = super::classify_sync_error(err, adapter, tool_root, target);
    match classified {
        GlobalSyncError::ToolNotWritable { skills_dir, .. } => assert_eq!(skills_dir, tool_root),
        other => panic!("expected ToolNotWritable, got {:?}", other),
    }
}

#[test]
fn classification_leaves_unrelated_errors_as_other_even_with_suspicious_prose() {
    let adapter = claude();
    let tool_root = Path::new("/tmp/root");
    let target = Path::new("/tmp/root/my-skill");

    // Prose that the old substring sniffer would have misclassified.
    let err = anyhow::anyhow!(
        "upstream said: target already exists (but this is not our typed condition)"
    );

    let classified = super::classify_sync_error(err, adapter, tool_root, target);
    assert!(matches!(classified, GlobalSyncError::Other(_)));
}

// ---------------------------------------------------------------------------
// Environment probing (`plan_batch_tool_targets` / `sync_skills_to_tools`)
// — driven against a temp home so
// installedness and skills roots are fully controlled.
// ---------------------------------------------------------------------------

fn install_tool(home: &Path, key: &str) {
    let adapter = adapter_by_key(key).expect("adapter");
    mark_installed_in(&HostRoots::under_home(home), adapter);
}

#[test]
fn plan_resolves_each_key_to_its_folder_root_and_installedness_from_home() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let home = tempfile::tempdir().expect("home");
    install_tool(home.path(), "claude_code");
    // amp and kimi_cli share ~/.config/agents/skills but are detected by
    // their own config roots; only Kimi Code is installed here.
    install_tool(home.path(), "kimi_cli");

    let keys = ["claude_code", "cursor", "kimi_cli", "amp", "nope"]
        .iter()
        .map(|k| k.to_string())
        .collect::<Vec<_>>();
    let layout = crate::core::settings::global_placement(
        &make_store(home.path()),
        &HostRoots::under_home(home.path()),
    )
    .expect("layout");
    let plans = plan_batch_tool_targets(&layout, &keys);
    assert_eq!(plans.len(), 5);

    let claude = plans[0].as_ref().expect("claude plan");
    assert!(claude.installed);
    assert_eq!(claude.folder_key, "claude_code");
    assert_eq!(claude.root, home.path().join(".claude/skills"));

    let cursor = plans[1].as_ref().expect("cursor plan");
    assert!(!cursor.installed);
    assert_eq!(cursor.folder_key, "cursor");
    assert_eq!(cursor.root, home.path().join(".cursor/skills"));

    // Kimi Code is served by the folder `amp`; so is Amp, which is reachable
    // because a harness it serves (Kimi Code) is installed.
    for plan in [&plans[2], &plans[3]] {
        let plan = plan.as_ref().expect("shared folder plan");
        assert!(plan.installed);
        assert_eq!(plan.folder_key, "amp");
        assert_eq!(plan.root, home.path().join(".config/agents/skills"));
    }

    let (key, err) = plans[4].as_ref().expect_err("unknown tool fails planning");
    assert_eq!(key, "nope");
    assert!(matches!(err, GlobalSyncError::Other(_)));
}

#[test]
fn sync_skills_to_tools_writes_under_temp_home_and_reports_unknown_tools() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    install_tool(&home, "claude_code");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-a", "# A");

    let keys = ["claude_code", "cursor", "nope"]
        .iter()
        .map(|k| k.to_string())
        .collect::<Vec<_>>();
    let outcomes = sync_skills_to_tools(
        &HostRoots::under_home(&home),
        &store,
        &central_repo_of(&store),
        &[batch_skill("skill-1", "skill-1", &source)],
        &keys,
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: false,
            overrides: vec![],
        },
        42,
        |_| {},
    );

    let status_for = |tool: &str| {
        &outcomes
            .iter()
            .find(|o| o.tool_key == tool)
            .unwrap_or_else(|| panic!("outcome for {tool}"))
            .status
    };
    assert!(matches!(
        status_for("claude_code"),
        BatchTargetStatus::Synced { .. }
    ));
    assert!(home.join(".claude/skills/skill-1/SKILL.md").exists());
    assert!(matches!(
        status_for("cursor"),
        BatchTargetStatus::Skipped {
            error: crate::core::errors::CommandError::ToolNotInstalled { .. }
        }
    ));
    assert!(matches!(
        status_for("nope"),
        BatchTargetStatus::Failed {
            error: crate::core::errors::CommandError::Other { .. }
        }
    ));
    let record = store
        .get_skill_target("skill-1", "claude_code")
        .expect("query")
        .expect("record for claude_code");
    // Compared as paths: the registry joins `.claude/skills` as written, so
    // on Windows the recorded string mixes separators.
    assert_eq!(
        Path::new(&record.target_path),
        home.join(".claude/skills/skill-1")
    );
}

/// BACKLOG #107: the folder an overwrite replaces must not lie inside the
/// central library. Here a Tool's skills dir is a link onto *another*
/// Managed skill's directory, so the target in `alpha`'s way is a real
/// folder inside `beta`'s central copy: the forced overwrite is refused with
/// the typed refusal and `beta`'s bytes survive.
#[cfg(unix)]
#[test]
fn an_overwrite_never_removes_a_folder_inside_the_central_library() {
    use crate::core::errors::{CommandError, DestinationRefusal};

    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    let central = dir.path().join("central");
    let alpha = make_skill_dir(&central, "alpha", "# Alpha");
    let beta = make_skill_dir(&central, "beta", "# Beta");
    let nested = make_skill_dir(&beta, "alpha", "# Beta's bundled alpha");
    for (id, path) in [("alpha", &alpha), ("beta", &beta)] {
        seed_skill(&store, id);
        let mut skill = store.get_skill_by_id(id).unwrap().unwrap();
        skill.central_path = path.to_string_lossy().into_owned();
        store.upsert_skill(&skill).unwrap();
    }
    let tool_root = dir.path().join("tools").join("claude");
    fs::create_dir_all(tool_root.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&beta, &tool_root).unwrap();

    let adapter = claude();
    let err = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &alpha,
        "alpha",
        "alpha",
        &OverwritePolicy {
            overwrite: true,
            overwrite_if_same_content: false,
        },
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect_err("the overwrite must be refused");

    // Refused before anything is written (round 20 t10: a write's admission
    // keeps it out of the Library), so the removal fence never has to act.
    assert!(
        matches!(
            CommandError::from(err),
            CommandError::DestinationRefused {
                reason: DestinationRefusal::InLibrary,
                ..
            }
        ),
        "refused with the typed in-library reason"
    );
    assert_eq!(
        fs::read_to_string(nested.join("SKILL.md")).unwrap(),
        "# Beta's bundled alpha"
    );
    assert!(store
        .get_skill_target("alpha", "claude_code")
        .unwrap()
        .is_none());
}

/// Review finding 3 (BACKLOG #107), the overwrite's side: the configured
/// central repo is protected whole. A Tool dir linked onto the repo makes the
/// folder in `alpha`'s way an *unrecorded* folder of the library (a copy
/// whose record is gone); the forced overwrite is refused and its bytes
/// survive.
#[cfg(unix)]
#[test]
fn an_overwrite_never_removes_an_unrecorded_folder_of_the_configured_repo() {
    use crate::core::errors::{CommandError, DestinationRefusal};

    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    let central_dir = central_repo_of(&store);
    let source = make_skill_dir(&dir.path().join("sources"), "alpha", "# Alpha");
    seed_skill(&store, "alpha");
    let unrecorded = make_skill_dir(&central_dir, "alpha", "# An unrecorded copy");
    let tool_root = dir.path().join("tools").join("claude");
    fs::create_dir_all(tool_root.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&central_dir, &tool_root).unwrap();

    let adapter = claude();
    let err = sync_skill_into_root(
        &store,
        &central_dir,
        adapter,
        &tool_root,
        &source,
        "alpha",
        "alpha",
        &OverwritePolicy {
            overwrite: true,
            overwrite_if_same_content: false,
        },
        &Deployed::none(),
        adapter.key(),
        1000,
    )
    .expect_err("the overwrite must be refused");

    // Refused before anything is written (round 20 t10: a write's admission
    // keeps it out of the Library), so the removal fence never has to act.
    assert!(
        matches!(
            CommandError::from(err),
            CommandError::DestinationRefused {
                reason: DestinationRefusal::InLibrary,
                ..
            }
        ),
        "refused with the typed in-library reason"
    );
    assert_eq!(
        fs::read_to_string(unrecorded.join("SKILL.md")).unwrap(),
        "# An unrecorded copy"
    );
}

/// 1.3.3 release review: an overwrite whose occupant cannot be removed for
/// lack of permission keeps the typed removal condition (its path and next
/// step), instead of being flattened into "the Tool's skills dir is not
/// writable".
#[cfg(unix)]
#[test]
fn an_overwrite_blocked_by_permission_keeps_the_typed_removal_failure() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# New");
    let tool_root = dir.path().join("skills-root");
    let occupant = tool_root.join("my-skill");
    fs::create_dir_all(occupant.join("locked")).expect("occupy target");
    fs::write(occupant.join("locked/SKILL.md"), "# Old").expect("occupy target");
    // The occupant's inner folder is read-only: its file cannot be unlinked.
    fs::set_permissions(occupant.join("locked"), fs::Permissions::from_mode(0o555)).expect("chmod");

    let adapter = claude();
    let result = sync_skill_into_root(
        &store,
        &central_repo_of(&store),
        adapter,
        &tool_root,
        &source,
        "skill-1",
        "my-skill",
        &OverwritePolicy {
            overwrite: true,
            overwrite_if_same_content: false,
        },
        &Deployed::none(),
        adapter.key(),
        1000,
    );
    fs::set_permissions(occupant.join("locked"), fs::Permissions::from_mode(0o755))
        .expect("restore");
    if nix_is_root() {
        return; // root ignores modes; nothing to observe
    }
    let err = result.expect_err("the occupant cannot be removed");
    match crate::core::errors::CommandError::from(err) {
        crate::core::errors::CommandError::RemovalPermissionDenied { .. } => {}
        other => panic!("expected the typed removal failure, got {other:?}"),
    }
}

#[cfg(unix)]
fn nix_is_root() -> bool {
    std::process::Command::new("id")
        .arg("-u")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim() == "0")
        .unwrap_or(false)
}

/// A reader-only harness mints no target row: even a detected one is not a
/// key the batch can deploy to.
#[test]
fn a_reader_only_harness_mints_no_target_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let roots = HostRoots::under_home(&home);
    let reader = crate::core::tool_adapters::test_overrides::sample_reader();
    crate::core::tool_adapters::mark_reader_installed_in(&roots, reader);
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-a", "# A");

    let outcomes = sync_skills_to_tools(
        &roots,
        &store,
        &central_repo_of(&store),
        &[batch_skill("skill-1", "skill-1", &source)],
        &[reader.key.to_string()],
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: false,
            overrides: vec![],
        },
        42,
        |_| {},
    );

    assert!(matches!(
        outcomes.as_slice(),
        [o] if o.tool_key == reader.key && matches!(o.status, BatchTargetStatus::Failed { .. })
    ));
    assert!(store.list_skill_targets("skill-1").unwrap().is_empty());
}

/// A detected reader-only harness is reached only through its group, so the
/// group's first deployment must not wait for `~/.agents` to exist: the
/// reader makes the group installed, and the batch creates the folder. The
/// record is the group's alone — the reader never gets a row.
#[test]
fn a_detected_reader_makes_its_group_deployable_before_the_group_folder_exists() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let roots = HostRoots::under_home(&home);
    let reader = crate::core::tool_adapters::test_overrides::sample_reader();
    crate::core::tool_adapters::mark_reader_installed_in(&roots, reader);
    assert!(!home.join(".agents").exists(), "no group folder yet");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-a", "# A");
    let agents_key = crate::core::tool_adapters::ToolId::AgentsStandard.as_key();

    let outcomes = sync_skills_to_tools(
        &roots,
        &store,
        &central_repo_of(&store),
        &[batch_skill("skill-1", "skill-1", &source)],
        &[agents_key.to_string()],
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: false,
            overrides: vec![],
        },
        42,
        |_| {},
    );

    assert!(
        matches!(
            outcomes.as_slice(),
            [o] if o.tool_key == agents_key && matches!(o.status, BatchTargetStatus::Synced { .. })
        ),
        "{outcomes:?}"
    );
    assert!(home.join(".agents/skills/skill-1").exists());
    let targets = store.list_skill_targets("skill-1").unwrap();
    assert!(
        targets.iter().all(|t| t.tool != reader.key),
        "no reader row"
    );
    assert!(targets.iter().any(|t| t.tool == agents_key));
}

/// Sol's finding 101, global arm, under Astra's 201: every stored row of a
/// folder is written where the registry places the skill now (the folder root
/// plus its current name, as on `main`), never at a stale recorded path, and
/// an answer applies to the row it names. Two pre-1.4.0 rows of Amp's folder
/// record `my-skill` (a foreign folder) and `previous` (another foreign
/// folder): an Overwrite naming `kimi_cli` replaces the destination for
/// Kimi's row only — Amp's row, unanswered, asks — and `previous` is never
/// touched. A Keep naming `amp` then records Amp's row `disabled` alone.
#[test]
fn every_row_writes_the_skills_place_and_an_answer_reaches_the_row_it_names() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    use crate::core::skill_store::SkillTargetRecord;
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-skill", "# New");
    let amp = adapter_by_key("amp").expect("amp adapter");
    let root = dir.path().join("shared-root");
    let destination = make_skill_dir(&root, "my-skill", "# Foreign A");
    let stale = make_skill_dir(&root, "previous", "# Foreign K");
    for (tool, path) in [("amp", &destination), ("kimi_cli", &stale)] {
        store
            .upsert_skill_target(&SkillTargetRecord {
                id: format!("t-{tool}"),
                skill_id: "skill-1".to_string(),
                tool: tool.to_string(),
                target_path: path.to_string_lossy().into_owned(),
                mode: SyncMode::Symlink,
                status: SyncStatus::Error,
                last_error: Some("an earlier first sync failed".to_string()),
                synced_at: None,
                content_hash: None,
            })
            .expect("seed row");
    }
    let skills = vec![batch_skill("skill-1", "my-skill", &source)];
    let answer = |tool: &str, decision| BatchPolicy {
        overwrite: false,
        overwrite_if_same_content: false,
        overrides: vec![BatchOverride {
            skill_id: "skill-1".to_string(),
            tool_key: tool.to_string(),
            decision,
            path: None,
        }],
    };
    let row = |tool: &str| {
        store
            .get_skill_target("skill-1", tool)
            .expect("query")
            .expect("row")
    };
    let both_detected = || {
        let mut target = planned(amp, &root, true);
        target.detected = crate::core::placement::InstalledSet::from_keys(["amp", "kimi_cli"]);
        target
    };

    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[both_detected()],
        &answer("kimi_cli", OverrideDecision::Overwrite),
        1000,
        |_| {},
    );

    assert_eq!(outcomes.len(), 2, "one outcome per row: {outcomes:?}");
    let status_of = |outcomes: &[crate::core::global_sync::BatchTargetOutcome], tool: &str| {
        outcomes
            .iter()
            .find(|o| o.tool_key == tool)
            .map(|o| format!("{:?}", o.status))
            .unwrap_or_default()
    };
    // Rows are visited in store order: Amp's, unanswered, meets the foreign
    // folder at the destination and asks; Kimi's answer replaces it.
    assert!(
        status_of(&outcomes, "amp").contains("TargetExists"),
        "{outcomes:?}"
    );
    assert!(
        status_of(&outcomes, "kimi_cli").starts_with("Overwritten"),
        "{outcomes:?}"
    );
    assert_ne!(
        fs::read_to_string(destination.join("SKILL.md"))
            .ok()
            .as_deref(),
        Some("# Foreign A"),
        "the asked destination is replaced"
    );
    assert_eq!(
        fs::read_to_string(stale.join("SKILL.md")).unwrap(),
        "# Foreign K",
        "nothing is ever written at a stale recorded path"
    );
    assert_eq!(
        std::path::Path::new(&row("kimi_cli").target_path),
        destination.as_path()
    );
    assert!(row("kimi_cli").owns_artifact());
    assert!(!row("amp").owns_artifact(), "Amp's own row was not settled");

    let outcomes = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[both_detected()],
        &answer("amp", OverrideDecision::Keep),
        1100,
        |_| {},
    );
    assert!(
        status_of(&outcomes, "amp").starts_with("Declined"),
        "{outcomes:?}"
    );
    assert_eq!(row("amp").status, SyncStatus::Disabled);
    assert!(!row("amp").owns_artifact());
    assert_eq!(row("kimi_cli").status, SyncStatus::Synced);
    assert_eq!(
        fs::read_to_string(stale.join("SKILL.md")).unwrap(),
        "# Foreign K"
    );
}

/// Astra 201, the differential against `main`: a row whose recorded path is
/// stale — outside every harness folder, under an old name — is written where
/// the registry places the skill now (`~/.claude/skills/<current name>`) and
/// re-recorded there; nothing is created at the stale path.
#[test]
fn a_stale_recorded_path_is_never_a_destination() {
    use crate::core::skill_store::SkillTargetRecord;
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    install_tool(&home, "claude_code");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-a", "# A");
    let stale = dir.path().join("elsewhere").join("old-name");
    store
        .upsert_skill_target(&SkillTargetRecord {
            id: "t-claude".to_string(),
            skill_id: "skill-1".to_string(),
            tool: "claude_code".to_string(),
            target_path: stale.to_string_lossy().into_owned(),
            mode: SyncMode::Symlink,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: None,
        })
        .expect("seed row");

    let outcomes = sync_skills_to_tools(
        &HostRoots::under_home(&home),
        &store,
        &central_repo_of(&store),
        &[batch_skill("skill-1", "current-name", &source)],
        &["claude_code".to_string()],
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: true,
            overrides: vec![],
        },
        42,
        |_| {},
    );

    assert!(
        matches!(
            outcomes.as_slice(),
            [o] if matches!(o.status, BatchTargetStatus::Synced { .. })
        ),
        "{outcomes:?}"
    );
    let destination = home.join(".claude/skills/current-name");
    assert!(
        destination.symlink_metadata().is_ok(),
        "written at the skill's place"
    );
    assert!(
        stale.symlink_metadata().is_err(),
        "nothing at the stale path"
    );
    assert!(!dir.path().join("elsewhere").exists());
    let row = store
        .get_skill_target("skill-1", "claude_code")
        .expect("query")
        .expect("row");
    assert_eq!(
        std::path::Path::new(&row.target_path),
        destination.as_path()
    );
}

/// A legacy row (Kimi Code's, on Amp's folder) is reached through its own
/// harness, as before rows were per folder: with only Amp installed the batch
/// leaves it untouched and records the folder's write under the folder key.
#[test]
fn a_legacy_row_of_an_uninstalled_harness_is_left_as_it_was() {
    use crate::core::skill_store::SkillTargetRecord;
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    install_tool(&home, "amp");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-a", "# A");
    let legacy = SkillTargetRecord {
        id: "t-kimi".to_string(),
        skill_id: "skill-1".to_string(),
        tool: "kimi_cli".to_string(),
        target_path: home
            .join(".config/agents/skills/previous")
            .to_string_lossy()
            .into_owned(),
        mode: SyncMode::Copy,
        status: SyncStatus::Error,
        last_error: Some("an earlier sync failed".to_string()),
        synced_at: None,
        content_hash: None,
    };
    store.upsert_skill_target(&legacy).expect("seed row");

    let outcomes = sync_skills_to_tools(
        &HostRoots::under_home(&home),
        &store,
        &central_repo_of(&store),
        &[batch_skill("skill-1", "skill-1", &source)],
        &["amp".to_string()],
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: true,
            overrides: vec![],
        },
        42,
        |_| {},
    );

    assert!(
        matches!(
            outcomes.as_slice(),
            [o] if o.tool_key == "amp" && matches!(o.status, BatchTargetStatus::Synced { .. })
        ),
        "{outcomes:?}"
    );
    let kimi = store
        .get_skill_target("skill-1", "kimi_cli")
        .expect("query")
        .expect("row");
    assert_eq!(
        (kimi.status, kimi.target_path.as_str(), kimi.synced_at),
        (SyncStatus::Error, legacy.target_path.as_str(), None)
    );
}

/// The folder in the way was moved aside while the ask was open: the answered
/// Overwrite replaces nothing, so it is a plain deploy, never `overwritten`.
#[test]
fn an_overwrite_into_a_place_emptied_since_the_ask_is_a_plain_deploy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = make_store(dir.path());
    seed_skill(&store, "skill-1");
    let source = make_skill_dir(dir.path(), "central-a", "# New A");
    let root = dir.path().join("root");
    let occupant = make_skill_dir(&root, "skill-a", "# Old A");
    let skills = vec![batch_skill("skill-1", "skill-a", &source)];

    let first = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[planned(claude(), &root, true)],
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: true,
            overrides: vec![],
        },
        1000,
        |_| {},
    );
    assert!(matches!(
        first[0].status,
        BatchTargetStatus::Failed {
            error: crate::core::errors::CommandError::TargetExists { .. }
        }
    ));
    fs::rename(&occupant, root.join("moved-aside")).unwrap();

    let retry = sync_skills_to_planned_tools(
        &store,
        &central_repo_of(&store),
        &skills,
        &[planned(claude(), &root, true)],
        &BatchPolicy {
            overwrite: false,
            overwrite_if_same_content: true,
            overrides: vec![BatchOverride {
                skill_id: "skill-1".to_string(),
                tool_key: "claude_code".to_string(),
                decision: OverrideDecision::Overwrite,
                path: Some(root.join("skill-a")),
            }],
        },
        1100,
        |_| {},
    );

    assert!(
        matches!(retry[0].status, BatchTargetStatus::Synced { .. }),
        "{:?}",
        retry[0].status
    );
}
