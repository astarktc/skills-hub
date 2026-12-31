use crate::core::environment::HostRoots;
use std::fs;
use std::path::Path;

use std::collections::HashMap;

use super::{build_onboarding_plan_in_home, OnboardingPlan, OnboardingScanScope, Ours};
use crate::core::skill_discovery::InvalidManifestReason;
use crate::core::skill_store::{SkillStore, SkillTargetRecord};
use crate::core::sync_status::{SyncMode, SyncStatus};
use crate::core::tool_adapters::{adapter_by_key, mark_installed_in};

/// The plan of a home the app has deployed nothing in.
fn plan_in(home: &Path, scope: &OnboardingScanScope) -> anyhow::Result<OnboardingPlan> {
    build_onboarding_plan_in_home(
        &HostRoots::under_home(home),
        scope,
        &Ours::default(),
        &HashMap::new(),
    )
}

/// An installed Tool holding one unmanaged skill whose file body is `body`.
fn installed_with_skill(home: &Path, key: &str, name: &str, body: &[u8]) {
    let adapter = adapter_by_key(key).unwrap_or_else(|| panic!("adapter {key}"));
    mark_installed_in(&HostRoots::under_home(home), adapter);
    let dir = home.join(adapter.skills_dir.rel).join(name);
    fs::create_dir_all(&dir).unwrap();
    let mut manifest = format!("---\nname: {name}\n---\n").into_bytes();
    manifest.extend_from_slice(body);
    fs::write(dir.join("SKILL.md"), manifest).unwrap();
}

#[test]
fn groups_by_name_and_detects_conflicts_by_fingerprint() {
    let home = tempfile::tempdir().unwrap();

    installed_with_skill(home.path(), "cursor", "foo", b"cursor");
    installed_with_skill(home.path(), "codex", "foo", b"codex");

    // Codex .system should be ignored
    fs::create_dir_all(home.path().join(".codex/skills/.system")).unwrap();
    fs::write(home.path().join(".codex/skills/.system/SKILL.md"), b"x").unwrap();

    let plan = plan_in(home.path(), &OnboardingScanScope::Installed).unwrap();
    assert_eq!(plan.total_tools_scanned, 2);
    assert_eq!(plan.copy_count, 2);
    assert_eq!(plan.groups.len(), 1);
    assert_eq!(plan.groups[0].name, "foo");
    assert!(
        plan.groups[0].has_conflict,
        "same name but different content should conflict"
    );
    assert_eq!(plan.groups[0].variants.len(), 2);
}

#[test]
fn installed_scope_skips_a_skills_only_footprint() {
    let home = tempfile::tempdir().unwrap();

    installed_with_skill(home.path(), "cursor", "foo", b"cursor");
    // A deployer's footprint: the skills path alone, no tool behind it.
    fs::create_dir_all(home.path().join(".kiro/skills/foo")).unwrap();
    fs::write(
        home.path().join(".kiro/skills/foo/SKILL.md"),
        "---\nname: foo\n---\nkiro\n",
    )
    .unwrap();

    let plan = plan_in(home.path(), &OnboardingScanScope::Installed).unwrap();
    assert_eq!(plan.total_tools_scanned, 1);
    assert_eq!(plan.copy_count, 1);
    assert_eq!(plan.groups[0].variants[0].tool, "cursor");
}

#[test]
fn selected_scope_scans_exactly_the_selection() {
    let home = tempfile::tempdir().unwrap();

    installed_with_skill(home.path(), "cursor", "foo", b"cursor");
    installed_with_skill(home.path(), "codex", "foo", b"codex");
    // Selected but absent: scans to nothing, still counted as visited.
    let scope = OnboardingScanScope::Selected(vec!["codex".into(), "claude_code".into()]);

    let plan = plan_in(home.path(), &scope).unwrap();
    assert_eq!(plan.total_tools_scanned, 2);
    assert_eq!(plan.copy_count, 1);
    assert_eq!(plan.groups.len(), 1);
    assert_eq!(plan.groups[0].variants.len(), 1);
    assert_eq!(plan.groups[0].variants[0].tool, "codex");
    assert!(!plan.groups[0].has_conflict);
}

#[test]
fn selected_scope_does_not_require_detection() {
    let home = tempfile::tempdir().unwrap();

    // The footprint the Installed scope rejects is scanned when the operator
    // selected that Tool: the selection is their word, not detection's.
    fs::create_dir_all(home.path().join(".kiro/skills/foo")).unwrap();
    fs::write(
        home.path().join(".kiro/skills/foo/SKILL.md"),
        "---\nname: foo\n---\nkiro\n",
    )
    .unwrap();
    let scope = OnboardingScanScope::Selected(vec!["kiro_cli".into()]);

    let plan = plan_in(home.path(), &scope).unwrap();
    assert_eq!(plan.total_tools_scanned, 1);
    assert_eq!(plan.copy_count, 1);
}

// ---------------------------------------------------------------------------
// Whose folders the scan reads, and what in them is ours (round 20 Q10)
// ---------------------------------------------------------------------------

/// A Library (`central`, one managed skill `mine`) and its store, beside a
/// home. Answers the temp dir, the home, the Library folder and the store.
fn library() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    SkillStore,
) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let central = dir.path().join("central");
    fs::create_dir_all(&home).unwrap();
    skill_at(&central.join("mine"), "mine", "ours");
    let store = SkillStore::new(dir.path().join("t.db"));
    store.ensure_schema().unwrap();
    store
        .upsert_skill(&crate::core::skill_store::SkillRecord {
            id: "s1".into(),
            name: "mine".into(),
            description: None,
            source_type: "local".into(),
            source_ref: None,
            source_subpath: None,
            source_revision: None,
            central_path: central.join("mine").to_string_lossy().into_owned(),
            content_hash: None,
            created_at: 1,
            updated_at: 1,
            last_sync_at: None,
            last_seen_at: 1,
            status: "ok".into(),
            imported_from_tool: None,
        })
        .unwrap();
    (dir, home, central, store)
}

fn skill_at(dir: &Path, name: &str, body: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\n---\n{body}\n"),
    )
    .unwrap();
}

/// Every copy the plan lists, as (harness, path, in a former dir).
fn copies(plan: &OnboardingPlan) -> Vec<(String, std::path::PathBuf, bool)> {
    let variants = plan.groups.iter().flat_map(|group| &group.variants);
    variants
        .map(|v| (v.tool.clone(), v.path.clone(), v.former_dir))
        .collect()
}

/// A skill the operator put in a harness's former folder is that harness's to
/// import. Codex on the folder ticket 12 gives it (`~/.agents/skills`), its old
/// `~/.codex/skills` a former dir: the foreign skill there is found, and our
/// link beside it is not, though it reaches the Library by another spelling:
/// what a link points at decides, never its text.
#[test]
#[cfg(unix)]
fn a_former_dir_is_scanned_as_its_harness_and_our_links_in_it_are_not() {
    use crate::core::tool_adapters::{test_overrides, RegistryPath, ToolAdapter};
    const FORMER: &[RegistryPath] = &[RegistryPath::home(".codex/skills")];
    let (dir, home, central, store) = library();
    let codex = adapter_by_key("codex").unwrap().clone();
    test_overrides::shadow(ToolAdapter {
        skills_dir: RegistryPath::home(".agents/skills"),
        former_skills_dirs: FORMER,
        ..codex
    });
    let roots = HostRoots::under_home(&home);
    mark_installed_in(&roots, adapter_by_key("codex").unwrap());
    let former = home.join(".codex/skills");
    skill_at(&former.join("theirs"), "theirs", "hand-made");
    let alias = dir.path().join("library-alias");
    std::os::unix::fs::symlink(&central, &alias).unwrap();
    std::os::unix::fs::symlink(alias.join("mine"), former.join("mine")).unwrap();

    let plan =
        super::build_onboarding_plan(&roots, &central, &store, &OnboardingScanScope::Installed)
            .unwrap();

    assert_eq!(
        copies(&plan),
        vec![("codex".into(), former.join("theirs"), true)]
    );
    assert_eq!(plan.total_tools_scanned, 1, "one harness, both its folders");
}

/// A folder a harness left that another scanned harness deploys to now is the
/// other's: `~/.config/agents/skills` was Kimi Code's and is Amp's. Listed under
/// both, importing a skill of Amp's would deploy it to Kimi as well. With Kimi
/// alone in the scan it is Kimi's former folder.
#[test]
fn a_former_dir_another_harness_uses_now_is_listed_once_as_the_others() {
    let (_dir, home, central, store) = library();
    let roots = HostRoots::under_home(&home);
    for key in ["amp", "kimi_cli"] {
        mark_installed_in(&roots, adapter_by_key(key).unwrap());
    }
    let shared = home.join(".config/agents/skills/theirs");
    skill_at(&shared, "theirs", "hand-made");
    let plan = |scope| super::build_onboarding_plan(&roots, &central, &store, &scope).unwrap();

    assert_eq!(
        copies(&plan(OnboardingScanScope::Installed)),
        vec![("amp".into(), shared.clone(), false)]
    );
    assert_eq!(
        copies(&plan(OnboardingScanScope::Selected(
            vec!["kimi_cli".into()]
        ))),
        vec![("kimi_cli".into(), shared, true)]
    );
}

/// Reading an entry can fail, and a failed reading is never "not ours": the
/// recorded path is out as spelled whatever its reading answered, an entry that
/// may be an unread one by another spelling is out, and so is one that could
/// not itself be read or placed.
#[test]
fn what_could_not_be_read_is_never_a_candidate() {
    use crate::core::removal_fence::EntryId;
    let id = |index| EntryId { volume: 1, index };
    let failed = || Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
    let at = |path: &str| std::path::PathBuf::from(path);
    let recorded = super::Recorded::from_readings([
        (Ok(Some(id(1))), at("/h/.claude/skills/read")),
        (failed(), at("/h/.claude/skills/unread")),
        (Ok(None), at("/h/.claude/skills/gone")),
    ]);
    for (case, path, reading, in_library, admitted) in [
        (
            "another folder",
            "/h/.pi/skills/new",
            Ok(Some(id(2))),
            Some(false),
            true,
        ),
        (
            "by identity",
            "/h/alias/read",
            Ok(Some(id(1))),
            Some(false),
            false,
        ),
        (
            "by its path, unread when recorded",
            "/h/.claude/skills/unread",
            Ok(Some(id(3))),
            Some(false),
            false,
        ),
        (
            "by its path, there since",
            "/h/.claude/skills/gone",
            Ok(Some(id(4))),
            Some(false),
            false,
        ),
        (
            "maybe the unread one, aliased",
            "/h/alias/unread",
            Ok(Some(id(5))),
            Some(false),
            false,
        ),
        (
            "itself unread",
            "/h/.pi/skills/new",
            failed(),
            Some(false),
            false,
        ),
        (
            "in the Library",
            "/h/.pi/skills/new",
            Ok(Some(id(6))),
            Some(true),
            false,
        ),
        (
            "not placed",
            "/h/.pi/skills/new",
            Ok(Some(id(7))),
            None,
            false,
        ),
    ] {
        assert_eq!(
            recorded.admits(Path::new(path), &reading, in_library),
            admitted,
            "{case}"
        );
    }
}

/// A Deployment the redeploy has not moved is recorded, so it is never an
/// original to import, whichever key its row carries: Clawdbot's row in the
/// folder that is OpenClaw's former one now. One the app does not record is.
#[test]
fn an_unmoved_deployment_in_a_former_dir_is_not_an_original() {
    let (_dir, home, central, store) = library();
    let roots = HostRoots::under_home(&home);
    mark_installed_in(&roots, adapter_by_key("openclaw").unwrap());
    let former = home.join(".clawdbot/skills");
    skill_at(&former.join("mine"), "mine", "ours, a copy edited since");
    skill_at(&former.join("theirs"), "theirs", "hand-made");
    fs::create_dir_all(former.join("broken")).unwrap();
    store
        .upsert_skill_target(&SkillTargetRecord {
            id: "t1".into(),
            skill_id: "s1".into(),
            tool: "clawdbot".into(),
            target_path: former.join("mine").to_string_lossy().into_owned(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: None,
        })
        .unwrap();

    let plan =
        super::build_onboarding_plan(&roots, &central, &store, &OnboardingScanScope::Installed)
            .unwrap();

    assert_eq!(
        copies(&plan),
        vec![("openclaw".into(), former.join("theirs"), true)]
    );
    assert_eq!(plan.invalid.len(), 1, "its refused folders are listed too");
    assert_eq!(plan.invalid[0].tool, "openclaw");
}

/// #46: a directory whose `SKILL.md` does not parse is never a group member;
/// it is listed in `invalid` with its Tool, path and typed reason.
#[test]
fn invalid_manifests_are_listed_apart_from_the_groups() {
    let home = tempfile::tempdir().unwrap();
    installed_with_skill(home.path(), "cursor", "foo", b"cursor");
    let broken = home.path().join(".cursor/skills/broken-skill");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("SKILL.md"), "---\ndescription: x\n---\n").unwrap();
    let bare = home.path().join(".cursor/skills/scratch");
    fs::create_dir_all(&bare).unwrap();

    let plan = plan_in(home.path(), &OnboardingScanScope::Installed).unwrap();

    assert_eq!(plan.group_count, 1);
    assert_eq!(plan.copy_count, 1);
    assert_eq!(plan.groups[0].name, "foo");
    let mut invalid: Vec<(&str, &str, InvalidManifestReason)> = plan
        .invalid
        .iter()
        .map(|i| (i.name.as_str(), i.tool.as_str(), i.reason))
        .collect();
    invalid.sort_by_key(|(name, _, _)| *name);
    assert_eq!(
        invalid,
        vec![
            ("broken-skill", "cursor", InvalidManifestReason::MissingName),
            ("scratch", "cursor", InvalidManifestReason::MissingSkillMd),
        ]
    );
    assert!(plan.invalid.iter().any(|i| i.path == broken));
}

/// The plan counts name-groups and copies separately.
#[test]
fn plan_counts_groups_and_copies_separately() {
    let home = tempfile::tempdir().unwrap();
    installed_with_skill(home.path(), "cursor", "foo", b"same");
    installed_with_skill(home.path(), "codex", "foo", b"same");
    installed_with_skill(home.path(), "claude_code", "foo", b"other");
    installed_with_skill(home.path(), "claude_code", "bar", b"bar");

    let plan = plan_in(home.path(), &OnboardingScanScope::Installed).unwrap();

    assert_eq!(plan.group_count, 2);
    assert_eq!(plan.copy_count, 4);
    let names: Vec<&str> = plan.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, vec!["bar", "foo"], "groups are sorted by name");
}

/// A group whose name a Managed skill holds carries the flag and the id.
#[test]
fn a_group_whose_name_is_managed_carries_the_flag_and_the_skill_id() {
    let home = tempfile::tempdir().unwrap();
    installed_with_skill(home.path(), "cursor", "tdd", b"fork");
    installed_with_skill(home.path(), "cursor", "fresh", b"new");
    let managed = HashMap::from([("tdd".to_string(), "skill-1".to_string())]);

    let plan = build_onboarding_plan_in_home(
        &HostRoots::under_home(home.path()),
        &OnboardingScanScope::Installed,
        &Ours::default(),
        &managed,
    )
    .unwrap();

    let tdd = plan.groups.iter().find(|g| g.name == "tdd").unwrap();
    assert!(tdd.name_is_managed);
    assert_eq!(tdd.managed_skill_id.as_deref(), Some("skill-1"));
    let fresh = plan.groups.iter().find(|g| g.name == "fresh").unwrap();
    assert!(!fresh.name_is_managed);
    assert_eq!(fresh.managed_skill_id, None);
}

/// The store-backed plan reads the Managed names from the library: the
/// record's name and its central directory's name.
#[test]
fn the_store_backed_plan_marks_managed_names_from_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let central = dir.path().join("central");
    fs::create_dir_all(&home).unwrap();
    let store = crate::core::skill_store::SkillStore::new(dir.path().join("t.db"));
    store.ensure_schema().unwrap();
    installed_with_skill(&home, "cursor", "tdd", b"fork");
    let source = dir.path().join("src/tdd");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("SKILL.md"), "---\nname: tdd\n---\nmine\n").unwrap();
    let installed = crate::core::installer::install_imported_skill(
        &crate::core::installer::InstallerPaths {
            roots: HostRoots::under_home(&home),
            central_dir: central.clone(),
            cache_dir: dir.path().join("cache"),
        },
        &store,
        &source,
        None,
        None,
    )
    .unwrap();

    let plan = super::build_onboarding_plan(
        &HostRoots::under_home(&home),
        &central,
        &store,
        &OnboardingScanScope::Installed,
    )
    .unwrap();

    let tdd = plan.groups.iter().find(|g| g.name == "tdd").unwrap();
    assert!(tdd.name_is_managed);
    assert_eq!(
        tdd.managed_skill_id.as_deref(),
        Some(installed.skill_id.as_str())
    );
}

/// The review's facts per copy (ticket 21): the `SKILL.md` description, the
/// newest modification time, and — for a managed name — whether the copy is
/// the Managed skill's bytes.
#[test]
fn each_copy_carries_its_description_modified_time_and_managed_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let central = dir.path().join("central");
    fs::create_dir_all(&home).unwrap();
    let store = crate::core::skill_store::SkillStore::new(dir.path().join("t.db"));
    store.ensure_schema().unwrap();
    let source = dir.path().join("src/tdd");
    fs::create_dir_all(&source).unwrap();
    let body = "---\nname: tdd\ndescription: Red, green, refactor\n---\nmine\n";
    fs::write(source.join("SKILL.md"), body).unwrap();
    crate::core::installer::install_imported_skill(
        &crate::core::installer::InstallerPaths {
            roots: HostRoots::under_home(&home),
            central_dir: central.clone(),
            cache_dir: dir.path().join("cache"),
        },
        &store,
        &source,
        None,
        None,
    )
    .unwrap();
    // Cursor holds the same bytes; Pi holds a fork; Codex an unmanaged name.
    for (key, text) in [
        ("cursor", body.to_string()),
        (
            "pi",
            "---\nname: tdd\ndescription: A fork\n---\nfork\n".to_string(),
        ),
    ] {
        let adapter = adapter_by_key(key).unwrap();
        mark_installed_in(&HostRoots::under_home(&home), adapter);
        let skill = home.join(adapter.skills_dir.rel).join("tdd");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), text).unwrap();
    }
    installed_with_skill(&home, "codex", "solo", b"solo");

    let plan = super::build_onboarding_plan(
        &HostRoots::under_home(&home),
        &central,
        &store,
        &OnboardingScanScope::Installed,
    )
    .unwrap();

    let tdd = plan.groups.iter().find(|g| g.name == "tdd").unwrap();
    let cursor = tdd.variants.iter().find(|v| v.tool == "cursor").unwrap();
    let pi = tdd.variants.iter().find(|v| v.tool == "pi").unwrap();
    assert_eq!(cursor.same_as_managed, Some(true));
    assert_eq!(pi.same_as_managed, Some(false));
    assert_eq!(cursor.description.as_deref(), Some("Red, green, refactor"));
    assert_eq!(pi.description.as_deref(), Some("A fork"));
    assert!(cursor.modified_at.is_some_and(|ms| ms > 0));
    let solo = plan.groups.iter().find(|g| g.name == "solo").unwrap();
    assert_eq!(solo.variants[0].same_as_managed, None, "not a managed name");
    assert_eq!(solo.variants[0].description, None);
}
