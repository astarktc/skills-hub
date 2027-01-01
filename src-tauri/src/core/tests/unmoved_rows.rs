//! Every mutation on a row placement would move: the shared-folder preference
//! is on, Pi is served by `~/.agents/skills`, and its row is still the one a
//! deploy wrote to `~/.pi/agent/skills` before (round 20 ticket 12). "Which
//! folder is this row in" and "which folder serves this harness" then have
//! different answers, and ADR-0007 rule 2 holds: until the redeploy moves it, a
//! row keeps its meaning where it is.
//!
//! Production cannot load the preference yet (`settings::placement_settings`);
//! these tests store it through `settings::test_placement`.
//!
//! Every case runs against a temp home, a temp database and a central repo
//! beside it. Nothing touches the operator's home.

use std::fs;
use std::path::{Path, PathBuf};

use crate::core::artifact_removal::RemovalReport;
use crate::core::content_identity::{self, Source};
use crate::core::environment::HostRoots;
use crate::core::errors::{CommandError, DestinationRefusal, SignalError};
use crate::core::global_sync::{
    sync_skills_to_tools, BatchOverride, BatchPolicy, BatchSkill, BatchTargetOutcome,
    BatchTargetStatus, OverrideDecision,
};
use crate::core::installer::InstallerPaths;
use crate::core::project_sync::{assign_skill_to_project_tools, ProjectSyncOutcomeStatus};
use crate::core::propagation::{
    propagate_unlocked, PropagationScope, PropagationSkip, PropagationStatus,
};
use crate::core::redeploy::{
    pending_in_project, preview, redeploy, EditedCopyDecision, RedeployAnswer, RedeployPreview,
    RedeployReport, RedeployRequest, RedeployStatus,
};
use crate::core::settings::{placement_settings, test_placement, SharedFolder};
use crate::core::skill_disable::{
    disable_targets, enable_targets, enable_targets_with, DisableScope, EnableReport,
};
use crate::core::skill_store::{
    ProjectRecord, ProjectToolRecord, SkillRecord, SkillStore, SkillTargetRecord,
};
use crate::core::sync_status::{SyncMode, SyncStatus};
use crate::core::tool_adapters::{adapter_by_key, installed_set_in, mark_installed_in};

const NOW: i64 = 6000;
const PI: &str = ".pi/agent/skills/alpha";
const CODEX: &str = ".codex/skills/alpha";
const AGENTS: &str = ".agents/skills/alpha";
const CLAUDE: &str = ".claude/skills/alpha";

struct Fixture {
    _dir: tempfile::TempDir,
    paths: InstallerPaths,
    store: SkillStore,
}

impl Fixture {
    fn at(&self, rel: &str) -> PathBuf {
        let mut path = self.paths.roots.home.clone();
        path.extend(rel.split('/'));
        path
    }
    fn present(&self, rel: &str) -> bool {
        self.at(rel).symlink_metadata().is_ok()
    }
    fn central(&self) -> PathBuf {
        self.paths.central_dir.join("alpha")
    }
    fn prefer_shared_folders(&self) {
        test_placement::prefer_shared_folders(&self.store);
    }
    /// Every row of the skill, as (key, place, status), in key order.
    fn rows(&self) -> Vec<(String, PathBuf, SyncStatus)> {
        let mut rows: Vec<_> = self
            .store
            .list_skill_targets("alpha")
            .unwrap()
            .into_iter()
            .map(|row| (row.tool, PathBuf::from(row.target_path), row.status))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }
    fn row(&self, tool: &str) -> SkillTargetRecord {
        let row = self.store.get_skill_target("alpha", tool).unwrap();
        row.unwrap_or_else(|| panic!("a row keyed {tool}: {:?}", self.rows()))
    }
    fn at_rows(&self, rows: &[(&str, &str, SyncStatus)]) -> Vec<(String, PathBuf, SyncStatus)> {
        rows.iter()
            .map(|(key, rel, status)| (key.to_string(), self.at(rel), *status))
            .collect()
    }
    fn sync(&self, tools: &[&str]) -> Vec<BatchTargetOutcome> {
        self.sync_answering(tools, Vec::new())
    }
    fn sync_answering(
        &self,
        tools: &[&str],
        overrides: Vec<BatchOverride>,
    ) -> Vec<BatchTargetOutcome> {
        sync_skills_to_tools(
            &self.paths.roots,
            &self.store,
            &self.paths.central_dir,
            &[BatchSkill {
                skill_id: "alpha".into(),
                skill_name: "alpha".into(),
                source_path: self.central(),
            }],
            &tools.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
            &BatchPolicy {
                overwrite: false,
                overwrite_if_same_content: true,
                overrides,
            },
            NOW,
            |_| {},
        )
    }
    fn disable(&self, scope: DisableScope) -> RemovalReport {
        let (central, roots) = (&self.paths.central_dir, &self.paths.roots);
        disable_targets(&self.store, central, roots, &scope, NOW).expect("disable")
    }
    fn enable(&self, scope: DisableScope) -> EnableReport {
        let (central, roots) = (&self.paths.central_dir, &self.paths.roots);
        enable_targets(&self.store, central, roots, &scope, NOW).expect("enable")
    }
    fn preview(&self) -> RedeployPreview {
        let settings = placement_settings(&self.store).unwrap();
        preview(&self.store, &self.paths.roots, &settings).expect("preview")
    }
    fn redeploy(&self, request: &RedeployRequest) -> anyhow::Result<RedeployReport> {
        let (central, roots) = (&self.paths.central_dir, &self.paths.roots);
        redeploy(&self.store, roots, central, request, NOW, |_| {})
    }
    /// Run the work offered now.
    fn run(&self) -> RedeployReport {
        self.redeploy(&RedeployRequest::Offered {
            fingerprint: self.preview().fingerprint,
        })
        .expect("redeploy")
    }
    fn answer(&self, answer: RedeployAnswer) -> RedeployReport {
        let answers = vec![answer];
        self.redeploy(&RedeployRequest::Answered { answers })
            .expect("redeploy")
    }
}

/// One managed skill `alpha`, added from no folder, with `installed` harnesses.
fn fixture(installed: &[&str]) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = InstallerPaths {
        roots: HostRoots::under_home(&dir.path().join("home")),
        central_dir: dir.path().join("central"),
        cache_dir: dir.path().join("cache"),
    };
    for key in installed {
        mark_installed_in(&paths.roots, adapter_by_key(key).expect("adapter"));
    }
    let store = SkillStore::new(dir.path().join("test.db"));
    store.ensure_schema().expect("schema");
    let central = paths.central_dir.join("alpha");
    fs::create_dir_all(&central).unwrap();
    fs::write(central.join("SKILL.md"), "---\nname: alpha\n---\n").unwrap();
    store
        .upsert_skill(&SkillRecord {
            id: "alpha".into(),
            name: "alpha".into(),
            description: None,
            source_type: "imported".into(),
            source_ref: None,
            source_subpath: None,
            source_revision: None,
            central_path: central.to_string_lossy().into_owned(),
            content_hash: content_identity::read(Source::Directory(&central)),
            created_at: 1,
            updated_at: 1,
            last_sync_at: None,
            last_seen_at: 1,
            status: "ok".into(),
            imported_from_tool: None,
        })
        .expect("seed skill");
    Fixture {
        _dir: dir,
        paths,
        store,
    }
}

/// `installed` harnesses, the skill deployed to `deployed` while each harness was
/// served by its own folder, and the preference switched on since.
fn unmoved(installed: &[&str], deployed: &[&str]) -> Fixture {
    let f = fixture(installed);
    for outcome in f.sync(deployed) {
        assert!(
            matches!(outcome.status, BatchTargetStatus::Synced { .. }),
            "{outcome:?}"
        );
    }
    f.prefer_shared_folders();
    f
}

fn pair(tool: &str) -> DisableScope {
    DisableScope::SkillTool {
        skill_id: "alpha".into(),
        tool: tool.into(),
    }
}

fn whole_skill() -> DisableScope {
    DisableScope::Skill {
        skill_id: "alpha".into(),
    }
}

/// Each outcome as its row key and what became of it; a pending move with the
/// place it names.
fn told(outcomes: &[BatchTargetOutcome]) -> Vec<(&str, String)> {
    outcomes
        .iter()
        .map(|outcome| {
            let told = match &outcome.status {
                BatchTargetStatus::Synced { .. } => "synced".to_string(),
                BatchTargetStatus::Overwritten { .. } => "overwritten".to_string(),
                BatchTargetStatus::Skipped {
                    error: CommandError::TargetDisabled { .. },
                } => "disabled".to_string(),
                BatchTargetStatus::Skipped {
                    error: CommandError::RedeployPending { path, .. },
                } => format!("pending at {path}"),
                other => format!("{other:?}"),
            };
            (outcome.tool_key.as_str(), told)
        })
        .collect()
}

fn pending_at(path: &Path) -> String {
    format!("pending at {}", path.display())
}

/// Bytes the app never wrote, at `path`.
fn foreign_folder(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("SKILL.md"), "someone else's").unwrap();
}

/// Take a deployed artifact away by hand, whatever a deploy makes here: a link,
/// a junction or a copy.
fn remove_entry(path: &Path) {
    fs::remove_file(path)
        .or_else(|_| fs::remove_dir(path))
        .or_else(|_| fs::remove_dir_all(path))
        .expect("remove the artifact");
}

// ---------------------------------------------------------------------------
// The global batch
// ---------------------------------------------------------------------------

/// A first deploy has no row to find anywhere: one Deployment in each folder
/// that serves a requested harness, however many of them it serves (Q15).
#[test]
fn a_first_deploy_goes_to_the_folders_serving_the_harnesses() {
    let f = unmoved(&["claude_code", "codex", "pi"], &[]);

    let outcomes = f.sync(&["claude_code", "codex", "pi"]);

    let synced = || "synced".to_string();
    assert_eq!(
        told(&outcomes),
        [("claude_code", synced()), ("agents_skills", synced())]
    );
    assert_eq!(
        f.rows(),
        f.at_rows(&[
            ("agents_skills", AGENTS, SyncStatus::Synced),
            ("claude_code", CLAUDE, SyncStatus::Synced),
        ])
    );
    assert!(!f.present(PI) && !f.present(CODEX));
}

/// A Deployment still at its old place waits for the redeploy: no second copy in
/// the serving folder, whichever harness that folder serves was asked for.
#[test]
fn a_deploy_waits_for_a_deployment_the_redeploy_has_to_move() {
    for asked in [&["pi"][..], &["agents_skills"], &["codex", "pi"]] {
        let f = unmoved(&["codex", "pi"], &["pi"]);

        let outcomes = f.sync(asked);

        assert_eq!(
            told(&outcomes),
            [("pi", pending_at(&f.at(PI)))],
            "{asked:?}"
        );
        assert_eq!(outcomes[0].folder_key, "pi", "the folder the row is in");
        assert!(!f.present(AGENTS), "{asked:?}: no second copy");
        assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Synced)]));
    }
}

/// With the folder's own Deployment in place, a deploy refreshes that and still
/// says the other one waits. Without one, a row that deployed nothing there does
/// not make room for a second copy either.
#[test]
fn the_serving_folders_own_row_is_deployed_only_where_it_already_is() {
    let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
    assert_eq!(
        told(&f.sync(&["pi"])),
        [
            ("agents_skills", "synced".to_string()),
            ("pi", pending_at(&f.at(PI))),
        ]
    );

    let f = unmoved(&["agents_skills", "pi"], &["pi"]);
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: "failed".into(),
            skill_id: "alpha".into(),
            tool: "agents_skills".into(),
            target_path: f.at(AGENTS).to_string_lossy().into_owned(),
            mode: SyncMode::Symlink,
            status: SyncStatus::Error,
            last_error: Some("an earlier first sync failed".into()),
            synced_at: None,
            content_hash: None,
        })
        .unwrap();
    assert_eq!(
        told(&f.sync(&["pi"])),
        [
            ("agents_skills", pending_at(&f.at(PI))),
            ("pi", pending_at(&f.at(PI))),
        ]
    );
    assert!(!f.present(AGENTS));
    assert_eq!(f.row("agents_skills").status, SyncStatus::Error);
}

/// A recorded place with nothing there holds nothing back, as for a row a
/// registry correction moved; nor does the row of a harness that is gone, which
/// the redeploy leaves as recorded.
#[test]
fn a_row_the_redeploy_has_nothing_to_move_for_holds_no_deploy_back() {
    let f = unmoved(&["pi"], &["pi"]);
    remove_entry(&f.at(PI));
    let synced = [("agents_skills", "synced".to_string())];
    assert_eq!(told(&f.sync(&["pi"])), synced);

    let f = unmoved(&["codex", "pi"], &["pi"]);
    fs::remove_file(f.at(".pi/installed.marker")).unwrap();
    assert_eq!(told(&f.sync(&["codex"])), synced);
    assert!(f.present(PI), "left as recorded");
}

/// Only "nothing is there" is absence. A recorded place that cannot be read may
/// hold the Deployment, so no second copy is written meanwhile. (A NUL is what every
/// platform refuses to look up with another error than not found.)
#[test]
fn a_deployment_whose_place_cannot_be_read_still_holds_a_deploy_back() {
    let f = unmoved(&["pi"], &["pi"]);
    let mut row = f.row("pi");
    let unreadable = format!("{}\0", row.target_path);
    row.target_path = unreadable.clone();
    f.store.upsert_skill_target(&row).unwrap();

    let outcomes = f.sync(&["pi"]);

    assert_eq!(
        told(&outcomes),
        [("pi", pending_at(Path::new(&unreadable)))]
    );
    assert!(!f.present(AGENTS));
}

/// The same of a row a registry correction moved, with the preference off: its old
/// place cannot be read, so the row is not recorded again at the new one and its
/// Deployment orphaned.
#[test]
fn a_corrected_row_whose_old_place_cannot_be_read_waits() {
    let f = fixture(&["kilo_code"]);
    let old = format!("{}\0", f.at(".kilocode/skills/alpha").display());
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: "kilo".into(),
            skill_id: "alpha".into(),
            tool: "kilo_code".into(),
            target_path: old.clone(),
            mode: SyncMode::Symlink,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: None,
        })
        .unwrap();

    let outcomes = f.sync(&["kilo_code"]);

    assert_eq!(
        told(&outcomes),
        [("kilo_code", pending_at(Path::new(&old)))]
    );
    assert_eq!(f.row("kilo_code").target_path, old);
    assert!(!f.present(".kilo/skills/alpha"));
}

/// A Retry of an unmoved row that never deployed goes to the folder serving the
/// harness. The old row, which owns nothing, is a record for the redeploy to settle:
/// it is counted as one, and only the one copy is ever on disk.
#[test]
fn a_retry_of_a_failed_unmoved_row_leaves_a_record_for_the_redeploy() {
    let f = unmoved(&["pi"], &["pi"]);
    remove_entry(&f.at(PI));
    let mut row = f.row("pi");
    (row.status, row.synced_at) = (SyncStatus::Error, None);
    f.store.upsert_skill_target(&row).unwrap();

    assert_eq!(
        told(&f.sync(&["pi"])),
        [("agents_skills", "synced".to_string())]
    );
    let offer = f.preview();
    assert_eq!((offer.global.moves, offer.global.records), (0, 1));
    f.run();
    let settled = f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Synced)]);
    assert_eq!(f.rows(), settled);
    assert!(f.present(AGENTS) && !f.present(PI));
}

/// Nor does a place that cannot be read prove the folder's own Deployment is in it:
/// with Pi's waiting, that row waits too.
#[cfg(unix)]
#[test]
fn an_unreadable_serving_folder_proves_no_deployment_in_place() {
    use std::os::unix::fs::PermissionsExt;
    let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
    let folder = f.at(".agents/skills");
    let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    if f.present(AGENTS) {
        return allow(0o755); // root reads it all the same
    }

    let outcomes = f.sync(&["pi"]);
    allow(0o755);

    assert_eq!(
        told(&outcomes),
        [
            ("agents_skills", pending_at(&f.at(PI))),
            ("pi", pending_at(&f.at(PI))),
        ]
    );
}

/// Off stays off: every row the folder would take over is disabled, so the
/// folder is (Q24), and no deploy brings the skill back where Pi reads it.
#[test]
fn a_disabled_row_still_at_its_old_place_keeps_the_pair_off() {
    let f = unmoved(&["pi"], &["pi"]);
    f.disable(pair("pi"));

    for asked in ["pi", "agents_skills"] {
        let outcomes = f.sync(&[asked]);
        assert_eq!(told(&outcomes), [("pi", "disabled".to_string())]);
    }
    assert!(!f.present(AGENTS) && !f.present(PI));
    assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Disabled)]));

    // Off with its whole skill, whose Disable left the artifact (ADR-0002): off,
    // not waiting for a move no run would make.
    let f = unmoved(&["pi"], &["pi"]);
    let mut row = f.row("pi");
    row.status = SyncStatus::Error;
    f.store.upsert_skill_target(&row).unwrap();
    f.store.set_skill_disabled_at("alpha", Some(NOW)).unwrap();
    assert_eq!(told(&f.sync(&["pi"])), [("pi", "disabled".to_string())]);
    assert!(!f.present(AGENTS));
}

/// Q24: a folder keeps the skill when any harness it serves had it live, so
/// Pi's Disable neither stops a deploy of the folder's own row nor hides that
/// Codex's Deployment waits.
#[test]
fn a_disabled_row_does_not_hold_a_folder_another_row_keeps_live() {
    let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
    f.disable(pair("pi"));
    let outcomes = f.sync(&["agents_skills"]);
    assert_eq!(told(&outcomes), [("agents_skills", "synced".to_string())]);

    let f = unmoved(&["codex", "pi"], &["codex", "pi"]);
    f.disable(pair("pi"));
    let outcomes = f.sync(&["codex", "pi"]);
    assert_eq!(told(&outcomes), [("codex", pending_at(&f.at(CODEX)))]);
    assert!(!f.present(AGENTS));
}

/// An answer taken before any ask (the Add flow's) names a harness; it reaches
/// the folder that serves it.
#[test]
fn an_answer_naming_a_harness_reaches_the_folder_serving_it() {
    let f = unmoved(&["pi"], &[]);
    foreign_folder(&f.at(AGENTS));

    let outcomes = f.sync_answering(
        &["pi"],
        vec![BatchOverride {
            skill_id: "alpha".into(),
            tool_key: "pi".into(),
            decision: OverrideDecision::Overwrite,
            path: None,
        }],
    );

    assert_eq!(
        told(&outcomes),
        [("agents_skills", "overwritten".to_string())]
    );
}

// ---------------------------------------------------------------------------
// Disable and Enable
// ---------------------------------------------------------------------------

/// A harness key names the row that exists: Pi's own while it has one, then the
/// one of the folder serving it. With neither, the marker goes where a deploy
/// would.
#[test]
fn disabling_a_harness_settles_the_row_that_exists() {
    let f = unmoved(&["pi"], &["pi"]);
    let report = f.disable(pair("pi"));
    assert_eq!((report.removed_rows(), report.failed_rows()), (1, 0));
    assert!(report.disabled_markers.is_empty(), "{report:?}");
    assert!(!f.present(PI));
    assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Disabled)]));

    let f = unmoved(&["pi"], &["pi"]);
    f.run();
    let report = f.disable(pair("pi"));
    assert_eq!((report.removed_rows(), report.failed_rows()), (1, 0));
    assert!(!f.present(AGENTS));
    assert_eq!(f.rows(), off_at(&f));

    let f = unmoved(&["pi"], &[]);
    let report = f.disable(pair("pi"));
    assert_eq!(report.disabled_markers.len(), 1);
    assert_eq!(f.rows(), off_at(&f));
    assert_eq!(
        told(&f.sync(&["pi"])),
        [("agents_skills", "disabled".to_string())]
    );
}

fn off_at(f: &Fixture) -> Vec<(String, PathBuf, SyncStatus)> {
    f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Disabled)])
}

/// Enable brings a row back where it is, at either grain, and keeps the row: the
/// place it moves to is the redeploy's business.
#[test]
fn enabling_deploys_an_unmoved_row_where_it_is() {
    for scope in [whole_skill(), pair("pi")] {
        let f = unmoved(&["pi"], &["pi"]);
        let id = f.row("pi").id;
        f.disable(scope.clone());
        assert!(!f.present(PI));

        let report = f.enable(scope.clone());

        assert_eq!(
            told(&report.global),
            [("pi", "synced".to_string())],
            "{scope:?}"
        );
        assert!(f.present(PI) && !f.present(AGENTS), "{scope:?}");
        let rows = f.at_rows(&[("pi", PI, SyncStatus::Synced)]);
        assert_eq!(f.rows(), rows, "{scope:?}");
        assert_eq!(f.row("pi").id, id, "{scope:?}");
    }
}

/// A folder in the way of the unmoved row leaves it disabled, as anywhere; and
/// Enable of a pair whose row failed retries that row.
#[test]
fn an_unmoved_row_that_could_not_be_enabled_is_kept() {
    for scope in [whole_skill(), pair("pi")] {
        let f = unmoved(&["pi"], &["pi"]);
        f.disable(scope.clone());
        foreign_folder(&f.at(PI));

        let report = f.enable(scope.clone());

        assert!(
            matches!(
                &report.global[..],
                [BatchTargetOutcome { tool_key, status: BatchTargetStatus::Failed {
                    error: CommandError::TargetExists { .. },
                }, .. }] if tool_key == "pi"
            ),
            "{scope:?}: {report:?}"
        );
        let off = f.at_rows(&[("pi", PI, SyncStatus::Disabled)]);
        assert_eq!(f.rows(), off, "{scope:?}");
    }

    let f = unmoved(&["pi"], &["pi"]);
    f.disable(pair("pi"));
    let mut failed = f.row("pi");
    failed.status = SyncStatus::Error;
    f.store.upsert_skill_target(&failed).unwrap();
    let report = f.enable(pair("pi"));
    assert_eq!(told(&report.global), [("pi", "synced".to_string())]);
    assert!(f.present(PI) && !f.present(AGENTS));
}

/// Enable of the serving folder writes no second copy beside a Deployment that
/// waits for the redeploy either, and its row is still there, disabled, when it
/// says so. The move then brings the folder back (Q24).
#[test]
fn enabling_the_serving_folder_waits_for_the_move_and_keeps_its_row() {
    let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
    let id = f.row("agents_skills").id;
    f.disable(pair("agents_skills"));

    let report = f.enable(pair("agents_skills"));

    assert_eq!(
        told(&report.global),
        [
            ("agents_skills", pending_at(&f.at(PI))),
            ("pi", pending_at(&f.at(PI))),
        ]
    );
    assert!(!f.present(AGENTS));
    assert_eq!(f.row("agents_skills").status, SyncStatus::Disabled);
    assert_eq!(f.row("agents_skills").id, id);

    f.run();
    assert!(f.present(AGENTS) && !f.present(PI));
    let moved = f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Synced)]);
    assert_eq!(f.rows(), moved);
}

/// A skill's two rows, both off: the one still in Pi's own folder is deployed where
/// it is, and the serving folder's waits for the move, kept as it was. So at either
/// grain and under either key: a pair names the folder and what belongs in it.
#[test]
fn enabling_both_rows_of_a_harness_deploys_the_unmoved_one() {
    for scope in [whole_skill(), pair("pi"), pair("agents_skills")] {
        let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
        let ids = (f.row("agents_skills").id, f.row("pi").id);
        match scope {
            DisableScope::SkillTool { .. } => {
                f.disable(pair("pi"));
                f.disable(pair("agents_skills"));
            }
            _ => {
                f.disable(whole_skill());
            }
        }
        assert!(!f.present(AGENTS) && !f.present(PI));

        let report = f.enable(scope.clone());

        assert_eq!(
            told(&report.global),
            [
                ("pi", "synced".to_string()),
                ("agents_skills", pending_at(&f.at(PI))),
            ],
            "{scope:?}"
        );
        assert!(f.present(PI) && !f.present(AGENTS), "{scope:?}");
        let rows = f.at_rows(&[
            ("agents_skills", AGENTS, SyncStatus::Disabled),
            ("pi", PI, SyncStatus::Synced),
        ]);
        assert_eq!(f.rows(), rows, "{scope:?}");
        assert_eq!((f.row("agents_skills").id, f.row("pi").id), ids);
    }
}

/// The other direction: the harness already has the skill in the folder serving it,
/// so its own row is not deployed beside it. It is left as it was for the move to
/// settle (Q24).
#[test]
fn enabling_an_unmoved_row_writes_nothing_beside_a_live_serving_folder() {
    for scope in [whole_skill(), pair("pi"), pair("agents_skills")] {
        let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
        let id = f.row("pi").id;
        f.disable(pair("pi"));

        let report = f.enable(scope.clone());

        assert_eq!(
            told(&report.global),
            [("pi", pending_at(&f.at(AGENTS)))],
            "{scope:?}"
        );
        assert!(f.present(AGENTS) && !f.present(PI), "{scope:?}");
        let rows = f.at_rows(&[
            ("agents_skills", AGENTS, SyncStatus::Synced),
            ("pi", PI, SyncStatus::Disabled),
        ]);
        assert_eq!(f.rows(), rows, "{scope:?}");
        assert_eq!(f.row("pi").id, id, "{scope:?}");
    }
}

/// Enabling a folder reaches every disabled row that belongs in it, where each is,
/// so the key it was named by makes no difference; a harness's own key names that
/// harness, never another one the folder serves.
#[test]
fn enabling_a_serving_folder_reaches_the_rows_that_belong_in_it() {
    for key in ["pi", "agents_skills"] {
        let f = unmoved(&["pi"], &["pi"]);
        let id = f.row("pi").id;
        f.disable(pair("pi"));

        let report = f.enable(pair(key));

        assert_eq!(
            told(&report.global),
            [("pi", "synced".to_string())],
            "{key}"
        );
        assert!(f.present(PI) && !f.present(AGENTS), "{key}");
        assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Synced)]));
        assert_eq!(f.row("pi").id, id, "{key}");
    }

    for (key, codex) in [
        ("agents_skills", SyncStatus::Synced),
        ("pi", SyncStatus::Disabled),
    ] {
        let f = unmoved(&["codex", "pi"], &["codex", "pi"]);
        f.disable(pair("codex"));
        f.disable(pair("pi"));
        f.enable(pair(key));
        let rows = f.at_rows(&[("codex", CODEX, codex), ("pi", PI, SyncStatus::Synced)]);
        assert_eq!(f.rows(), rows, "{key}");
        assert!(!f.present(AGENTS), "{key}");
    }

    // A harness with no row of its own: what keeps it off is the folder's marker, or
    // that the folder has no row. Its key turns that on, and never Codex's row.
    for marked in [true, false] {
        let f = unmoved(&["codex", "pi"], &["codex"]);
        f.disable(pair("codex"));
        if marked {
            recorded(&f, "agents_skills", AGENTS, SyncStatus::Disabled, false);
        }
        let report = f.enable(pair("pi"));
        let synced = [("agents_skills", "synced".to_string())];
        assert_eq!(told(&report.global), synced, "marked {marked}");
        assert!(f.present(AGENTS) && !f.present(CODEX), "marked {marked}");
        assert_eq!(f.row("codex").status, SyncStatus::Disabled);
    }
    // The folder's key reaches Codex's too, where it is, and the folder waits.
    let f = unmoved(&["codex", "pi"], &["codex"]);
    f.disable(pair("codex"));
    recorded(&f, "agents_skills", AGENTS, SyncStatus::Disabled, false);
    let report = f.enable(pair("agents_skills"));
    assert_eq!(
        told(&report.global),
        [
            ("codex", "synced".to_string()),
            ("agents_skills", pending_at(&f.at(CODEX))),
        ]
    );

    // A harness that is gone names nothing of the folder that would serve it.
    let f = unmoved(&["agents_skills", "codex", "pi"], &["agents_skills", "pi"]);
    f.disable(pair("pi"));
    f.disable(pair("agents_skills"));
    fs::remove_file(f.at(".pi/installed.marker")).unwrap();
    f.enable(pair("pi"));
    assert_eq!(f.row("agents_skills").status, SyncStatus::Disabled);
    assert!(!f.present(AGENTS) && !f.present(PI));
}

/// The same of Codex's row once its key names the serving folder: still recorded in
/// `~/.codex/skills`, it is Codex's, turned off by itself.
#[test]
fn enabling_a_harness_never_reaches_a_corrected_row_of_another() {
    let f = fixture(&["codex", "pi"]);
    f.sync(&["codex"]);
    f.disable(pair("codex"));
    recorded(&f, "agents_skills", AGENTS, SyncStatus::Disabled, false);
    codex_moves_to_agents();
    f.prefer_shared_folders();

    let report = f.enable(pair("pi"));

    let synced = [("agents_skills", "synced".to_string())];
    assert_eq!(told(&report.global), synced);
    assert!(f.present(AGENTS) && !f.present(CODEX));
    assert_eq!(f.row("codex").status, SyncStatus::Disabled);

    // Nor does it keep the folder off for the others, any more than a row of Pi's would
    // (Q24), while nothing but Enable lifts its own Disable.
    remove_entry(&f.at(AGENTS));
    let update = updated(&f);
    remove_entry(&f.at(AGENTS));
    let deploy = owned(told(&f.sync(&["pi", "codex"])));
    for said in [update, deploy] {
        let of = |key: &str| {
            said.iter()
                .find(|row| row.0 == key)
                .map(|row| row.1.as_str())
        };
        assert_eq!(of("agents_skills"), Some("synced"), "{said:?}");
        let codex = of("codex").unwrap_or_default().to_lowercase();
        assert!(codex.contains("disabled"), "{said:?}");
    }
    assert!(f.present(AGENTS) && !f.present(CODEX));
    assert_eq!(f.row("codex").status, SyncStatus::Disabled);
}

/// A Disable that did not finish leaves the row `error` with its Deployment there:
/// Enable settles it, though the harness's other row is the one that is disabled.
#[test]
fn enabling_settles_an_unfinished_disable_beside_a_disabled_row() {
    for (failed, place, off) in [("pi", PI, "agents_skills"), ("agents_skills", AGENTS, "pi")] {
        for key in ["pi", "agents_skills"] {
            let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
            f.disable(pair(off));
            let mut row = f.row(failed);
            row.status = SyncStatus::Error;
            f.store.upsert_skill_target(&row).unwrap();

            let report = f.enable(pair(key));

            let told: std::collections::BTreeSet<_> = told(&report.global).into_iter().collect();
            let expected = [
                (failed, "synced".to_string()),
                (off, pending_at(&f.at(place))),
            ];
            assert_eq!(told, expected.into(), "{failed} failed, by {key}");
            assert_eq!(f.row(failed).status, SyncStatus::Synced);
            assert_eq!(f.row(off).status, SyncStatus::Disabled);
        }
    }
}

/// A folder in the way of the unmoved row is asked about before the serving folder
/// gets anything: an Overwrite deploys it there, and only a Keep, which gives that
/// place up, lets the serving folder have the skill.
#[test]
fn an_unanswered_question_about_the_unmoved_place_holds_the_serving_folder() {
    for decision in [OverrideDecision::Overwrite, OverrideDecision::Keep] {
        let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
        f.disable(whole_skill());
        foreign_folder(&f.at(PI));

        let asked = f.enable(whole_skill());

        assert!(
            matches!(
                &asked.global[0].status,
                BatchTargetStatus::Failed {
                    error: CommandError::TargetExists { .. }
                }
            ),
            "{asked:?}"
        );
        assert_eq!(
            told(&asked.global)[1],
            ("agents_skills", pending_at(&f.at(PI)))
        );
        assert!(!f.present(AGENTS));
        let off = f.at_rows(&[
            ("agents_skills", AGENTS, SyncStatus::Disabled),
            ("pi", PI, SyncStatus::Disabled),
        ]);
        assert_eq!(f.rows(), off);

        let answer = BatchOverride {
            skill_id: "alpha".into(),
            tool_key: "pi".into(),
            decision,
            path: Some(f.at(PI)),
        };
        let (central, roots) = (&f.paths.central_dir, &f.paths.roots);
        let scope = whole_skill();
        let answered =
            enable_targets_with(&f.store, central, roots, &scope, &[answer], NOW).unwrap();

        let (expected, pi, agents) = match decision {
            OverrideDecision::Overwrite => (
                [
                    ("pi", "overwritten".to_string()),
                    ("agents_skills", pending_at(&f.at(PI))),
                ],
                SyncStatus::Synced,
                SyncStatus::Disabled,
            ),
            OverrideDecision::Keep => (
                [
                    ("pi", "Declined".to_string()),
                    ("agents_skills", "synced".to_string()),
                ],
                SyncStatus::Disabled,
                SyncStatus::Synced,
            ),
        };
        assert_eq!(told(&answered.global), expected);
        assert_eq!(
            (f.row("pi").status, f.row("agents_skills").status),
            (pi, agents)
        );
    }
}

/// A question is not an answer: an Enable that reaches a row it did not turn off, one
/// whose removal failed (ADR-0002), and meets another folder in its place leaves that
/// row as it was. Keep gives its claim up, which frees the harness's other row; an
/// Overwrite deploys it there.
#[test]
fn an_unanswered_question_leaves_a_failed_removals_row_as_it_was() {
    for decision in [
        None,
        Some(OverrideDecision::Keep),
        Some(OverrideDecision::Overwrite),
    ] {
        let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
        f.disable(pair("pi"));
        let mut failed = f.row("agents_skills");
        failed.status = SyncStatus::Error;
        failed.last_error = Some("could not be removed".into());
        failed.content_hash = Some("recorded".into());
        f.store.upsert_skill_target(&failed).unwrap();
        remove_entry(&f.at(AGENTS));
        foreign_folder(&f.at(AGENTS));

        let asked = f.enable(pair("pi"));

        assert!(
            asked
                .global
                .iter()
                .any(|row| row.tool_key == "agents_skills"
                    && matches!(
                        row.status,
                        BatchTargetStatus::Failed {
                            error: CommandError::TargetExists { .. }
                        }
                    )),
            "{asked:?}"
        );
        let after = f.row("agents_skills");
        assert_eq!(
            (
                after.status,
                after.synced_at,
                &after.content_hash,
                &after.last_error
            ),
            (
                SyncStatus::Error,
                failed.synced_at,
                &failed.content_hash,
                &failed.last_error
            ),
            "{decision:?}"
        );
        assert_eq!(f.row("pi").status, SyncStatus::Disabled);

        let Some(decision) = decision else { continue };
        let answer = BatchOverride {
            skill_id: "alpha".into(),
            tool_key: "agents_skills".into(),
            decision,
            path: Some(f.at(AGENTS)),
        };
        let (central, roots) = (&f.paths.central_dir, &f.paths.roots);
        let report =
            enable_targets_with(&f.store, central, roots, &pair("pi"), &[answer], NOW).unwrap();
        let agents = f.row("agents_skills");
        match decision {
            OverrideDecision::Keep => {
                let said = [
                    ("agents_skills", "Declined".into()),
                    ("pi", "synced".into()),
                ];
                assert_eq!(told(&report.global), said);
                assert_eq!(
                    (agents.status, agents.synced_at),
                    (SyncStatus::Disabled, None)
                );
                assert!(f.present(PI));
            }
            OverrideDecision::Overwrite => {
                let said = [
                    ("agents_skills", "overwritten".into()),
                    ("pi", pending_at(&f.at(AGENTS))),
                ];
                assert_eq!(told(&report.global), said);
                assert_eq!(agents.status, SyncStatus::Synced);
                assert!(!f.present(PI));
            }
        }
    }
}

/// Import deploys through the same batch: taking over Codex's copy of a skill Pi
/// still has in its own folder writes nothing to the folder serving them both.
#[test]
fn an_import_never_doubles_a_waiting_deployment() {
    use crate::core::onboarding::OnboardingScanScope;
    use crate::core::onboarding_import::{
        import_onboarding_selection, ImportGroupStatus, ImportPolicy, ImportSelection,
    };
    let f = unmoved(&["codex", "pi"], &["pi"]);
    let copy = f.at(CODEX);
    fs::create_dir_all(&copy).unwrap();
    fs::copy(f.central().join("SKILL.md"), copy.join("SKILL.md")).unwrap();
    let replace = ImportSelection {
        group_name: "alpha".into(),
        chosen_path: copy,
        name: None,
        replace: true,
        remove_divergent: false,
    };
    let policy = ImportPolicy {
        auto_sync: true,
        remove_originals: false,
        tools: None,
        scan_scope: OnboardingScanScope::Installed,
    };

    let report =
        import_onboarding_selection(&f.paths, &f.store, &[replace], &policy, NOW, |_| {}).unwrap();

    let ImportGroupStatus::Replaced { targets, .. } = &report.groups[0].status else {
        panic!("{report:?}");
    };
    assert_eq!(told(targets), [("pi", pending_at(&f.at(PI)))]);
    assert!(f.present(PI) && !f.present(AGENTS));
}

// ---------------------------------------------------------------------------
// Propagation
// ---------------------------------------------------------------------------

/// What an Update said of each row: written, left alone as a link that follows, or
/// waiting for the move with the place it names.
fn updated(f: &Fixture) -> Vec<(String, String)> {
    updated_rows(f)
}

/// [`updated`], each row by its own key.
fn updated_rows(f: &Fixture) -> Vec<(String, String)> {
    let report = propagate_unlocked(&f.store, &f.paths, "alpha", NOW).unwrap();
    report
        .targets
        .into_iter()
        .map(|target| {
            let told = match target.status {
                PropagationStatus::Synced { .. } => "synced".to_string(),
                PropagationStatus::Skipped {
                    reason: PropagationSkip::LinkFollowsSource,
                } => "follows".to_string(),
                PropagationStatus::Skipped {
                    reason: PropagationSkip::RedeployPending { path },
                } => format!("pending at {path}"),
                other => format!("{other:?}"),
            };
            let PropagationScope::Global { tool } = target.scope else {
                panic!("a project row");
            };
            (tool, told)
        })
        .collect()
}

/// An Update doubles no waiting Deployment either: not by deploying a serving
/// folder's row that never was while the unmoved Deployment stands, nor by writing
/// again the unmoved one somebody removed while the serving folder has the skill. The
/// row it withholds keeps its state. With both gone, the unmoved one is the one
/// written, as Enable has it.
#[cfg(unix)]
#[test]
fn propagation_never_doubles_a_waiting_deployment() {
    let told = |rows: [(&str, String); 2]| rows.map(|(key, said)| (key.to_string(), said));
    let both = || unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);

    let f = both();
    remove_entry(&f.at(AGENTS));
    let mut row = f.row("agents_skills");
    (row.status, row.synced_at) = (SyncStatus::Error, None);
    row.last_error = Some("an earlier first sync failed".into());
    f.store.upsert_skill_target(&row).unwrap();
    let pi_first = [
        ("pi", "follows".to_string()),
        ("agents_skills", pending_at(&f.at(PI))),
    ];
    assert_eq!(updated(&f), told(pi_first));
    assert!(!f.present(AGENTS));
    let after = f.row("agents_skills");
    assert_eq!(
        (after.status, after.last_error),
        (row.status, row.last_error)
    );

    let f = both();
    remove_entry(&f.at(PI));
    let agents_has_it = [
        ("pi", pending_at(&f.at(AGENTS))),
        ("agents_skills", "follows".to_string()),
    ];
    assert_eq!(updated(&f), told(agents_has_it));
    assert!(!f.present(PI));
    assert_eq!(f.row("pi").status, SyncStatus::Synced);

    let f = both();
    remove_entry(&f.at(PI));
    remove_entry(&f.at(AGENTS));
    let pi_written = [
        ("pi", "synced".to_string()),
        ("agents_skills", pending_at(&f.at(PI))),
    ];
    assert_eq!(updated(&f), told(pi_written));
    assert!(f.present(PI) && !f.present(AGENTS));

    // Asked about the unmoved place first: nothing is deployed beside an open question.
    let f = both();
    for (key, place) in [("pi", PI), ("agents_skills", AGENTS)] {
        remove_entry(&f.at(place));
        let mut row = f.row(key);
        (row.status, row.synced_at) = (SyncStatus::Error, None);
        f.store.upsert_skill_target(&row).unwrap();
    }
    foreign_folder(&f.at(PI));
    let said = updated(&f);
    assert!(said[0].1.contains("TargetExists"), "{said:?}");
    assert_eq!(
        said[1],
        ("agents_skills".to_string(), pending_at(&f.at(PI)))
    );
    assert!(!f.present(AGENTS));
}

/// What a row can be when an operation finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    NoRow,
    Live,
    /// Live as recorded, its artifact removed by hand.
    Gone,
    Disabled,
    /// A first deploy that failed: it owns nothing.
    NeverDeployed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Operation {
    /// A deploy, asked for by either key: both name the serving folder.
    Deploy(&'static str),
    Update,
    EnableSkill,
    Enable(&'static str),
}

/// What the decisions say an operation does to Pi's two rows: where the skill is
/// afterwards, each row's status, and what is said of each. Written from the rules,
/// with nothing of the code: `live` is the two places, `said` the report.
#[derive(Debug, PartialEq)]
struct Expected {
    live: [bool; 2],
    statuses: [Option<SyncStatus>; 2],
    said: Vec<(&'static str, &'static str)>,
}

const PI_ROW: usize = 0;
const AGENTS_ROW: usize = 1;

fn expected(states: [State; 2], operation: Operation) -> Expected {
    use State::*;
    let key = ["pi", "agents_skills"];
    let mut e = Expected {
        live: states.map(|state| state == Live),
        statuses: states.map(|state| match state {
            NoRow => None,
            Live | Gone => Some(SyncStatus::Synced),
            Disabled => Some(SyncStatus::Disabled),
            NeverDeployed => Some(SyncStatus::Error),
        }),
        said: Vec::new(),
    };
    // Pi's row waits to move: a row is written only while the other place has nothing, and one
    // that waits stays what it was. Where the skill already is, it is refreshed.
    let write = |e: &mut Expected, row: usize| {
        if e.live[1 - row] && !e.live[row] {
            e.said.push((key[row], "pending"));
        } else {
            e.live[row] = true;
            e.statuses[row] = Some(SyncStatus::Synced);
            e.said.push((key[row], "synced"));
        }
    };
    // A deploy goes to the serving folder. Only Enable lifts a Disable, and a folder
    // whose every row is off is off (Q24). A Deployment still at the old place is said
    // to wait, and stands for a folder without a row.
    let deploy = |e: &mut Expected| {
        match (states[PI_ROW], states[AGENTS_ROW]) {
            (_, Disabled) => e.said.push(("agents_skills", "disabled")),
            (Disabled, NoRow) => e.said.push(("pi", "disabled")),
            (Live, NoRow) => {}
            _ => write(e, AGENTS_ROW),
        }
        if states[PI_ROW] == Live {
            e.said.push(("pi", "pending"));
        }
    };
    let off_or_failed = |row: usize| matches!(states[row], Disabled | NeverDeployed);
    match operation {
        Operation::Deploy(_) => deploy(&mut e),
        // Every row by itself, the one still to move first.
        Operation::Update => {
            for row in [PI_ROW, AGENTS_ROW] {
                match states[row] {
                    NoRow => {}
                    Disabled => e.said.push((key[row], "disabled")),
                    Live => e.said.push((key[row], "follows")),
                    Gone | NeverDeployed => write(&mut e, row),
                }
            }
        }
        // The disabled rows, the one still to move first.
        Operation::EnableSkill => {
            for row in [PI_ROW, AGENTS_ROW] {
                if states[row] == Disabled {
                    write(&mut e, row);
                }
            }
            if states[AGENTS_ROW] == Disabled && states[PI_ROW] == Live {
                e.said.push(("pi", "pending"));
            }
        }
        // Either key reaches what is off or failed in both places; with nothing to
        // turn on, it is a deploy of the place the key names.
        Operation::Enable(by) => {
            let names_own = by == "pi" && states[PI_ROW] != NoRow;
            if off_or_failed(PI_ROW) || off_or_failed(AGENTS_ROW) {
                for row in [PI_ROW, AGENTS_ROW] {
                    if off_or_failed(row) {
                        write(&mut e, row);
                    }
                }
                if off_or_failed(AGENTS_ROW) && states[PI_ROW] == Live {
                    e.said.push(("pi", "pending"));
                }
            } else if names_own {
                write(&mut e, PI_ROW);
            } else {
                deploy(&mut e);
            }
        }
    }
    e
}

/// The rule over every state of a harness's two rows and every operation that writes
/// one, each cell against what the decisions say ([`expected`]). Whatever that is,
/// nothing is doubled and no row is lost.
#[test]
fn every_operation_does_what_the_rule_says_of_every_pair_of_rows() {
    use State::*;
    let states = [NoRow, Live, Gone, Disabled, NeverDeployed];
    let arrange = |pair: [State; 2]| {
        let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
        for ((key, place), state) in [("pi", PI), ("agents_skills", AGENTS)]
            .into_iter()
            .zip(pair)
        {
            if state != Live {
                remove_entry(&f.at(place));
            }
            let mut row = f.row(key);
            match state {
                NoRow => f.store.delete_skill_target("alpha", key).unwrap(),
                Live | Gone => {}
                Disabled => (row.status, row.synced_at) = (SyncStatus::Disabled, None),
                NeverDeployed => (row.status, row.synced_at) = (SyncStatus::Error, None),
            }
            if state != NoRow {
                f.store.upsert_skill_target(&row).unwrap();
            }
        }
        f
    };
    let kind = |said: String| match said.split(' ').next() {
        Some("pending") => "pending",
        Some("synced") => "synced",
        Some("follows") => "follows",
        _ if said.to_lowercase().contains("disabled") => "disabled",
        _ => panic!("{said}"),
    };
    let of_batch = |outcomes: Vec<BatchTargetOutcome>| -> Vec<(String, &'static str)> {
        told(&outcomes)
            .into_iter()
            .map(|(key, said)| (key.to_string(), kind(said)))
            .collect()
    };
    let operations = [
        Operation::Deploy("pi"),
        Operation::Deploy("agents_skills"),
        Operation::Update,
        Operation::EnableSkill,
        Operation::Enable("pi"),
        Operation::Enable("agents_skills"),
    ];
    for pi in states {
        for agents in states {
            for operation in operations {
                let case = format!("pi {pi:?}, agents {agents:?}, {operation:?}");
                let f = arrange([pi, agents]);
                let ids = |f: &Fixture| -> Vec<String> {
                    let rows = f.store.list_skill_targets("alpha").unwrap();
                    rows.into_iter().map(|row| row.id).collect()
                };
                let before = ids(&f);

                let said = match operation {
                    Operation::Deploy(key) => of_batch(f.sync(&[key])),
                    Operation::Update => updated(&f)
                        .into_iter()
                        .map(|(key, said)| (key, kind(said)))
                        .collect(),
                    Operation::EnableSkill => of_batch(f.enable(whole_skill()).global),
                    Operation::Enable(key) => of_batch(f.enable(pair(key)).global),
                };

                let rows = f.rows();
                let status = |key: &str| rows.iter().find(|row| row.0 == key).map(|row| row.2);
                let live = [f.present(PI), f.present(AGENTS)];
                let expected = expected([pi, agents], operation);
                assert_eq!(live, expected.live, "{case}: {said:?}");
                assert_eq!(
                    [status("pi"), status("agents_skills")],
                    expected.statuses,
                    "{case}"
                );
                let said: Vec<_> = said
                    .iter()
                    .map(|(key, said)| (key.as_str(), *said))
                    .collect();
                assert_eq!(said, expected.said, "{case}");
                let after = ids(&f);
                assert!(
                    before.iter().all(|id| after.contains(id)),
                    "{case}: a row lost"
                );
                assert!(
                    live != [true, true] || [pi, agents] == [Live, Live],
                    "{case}"
                );
            }
        }
    }
}

/// A live link row of `key` recorded at `rel`, as an earlier version left it.
fn recorded(f: &Fixture, key: &str, rel: &str, status: SyncStatus, claims: bool) {
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: format!("row-{key}"),
            skill_id: "alpha".into(),
            tool: key.into(),
            target_path: f.at(rel).to_string_lossy().into_owned(),
            mode: SyncMode::Symlink,
            status,
            last_error: (status == SyncStatus::Error).then(|| "an earlier failure".to_string()),
            synced_at: claims.then_some(1),
            content_hash: None,
        })
        .unwrap();
}

const SHARED: &str = ".config/agents/skills/alpha";

/// Amp's and Kimi Code's rows both record the folder they shared before 1.3.5, its
/// artifact gone. Amp belongs in Claude Code's folder here, where the skill is live.
fn amp_and_kimi_in_one_place() -> Fixture {
    let f = fixture(&["amp", "claude_code", "kimi_cli"]);
    f.sync(&["claude_code"]);
    for key in ["amp", "kimi_cli"] {
        recorded(&f, key, SHARED, SyncStatus::Synced, true);
    }
    test_placement::prefer_shared_folders_with(&f.store, SharedFolder::Claude);
    f
}

/// The rule is about where a write lands, not whose row it is for: written for Kimi
/// Code, whose own two folders hold nothing, the place they share would be Amp's
/// second.
#[test]
fn an_update_is_judged_by_every_row_that_records_its_place() {
    let f = amp_and_kimi_in_one_place();
    let before = f.rows();
    let said = updated(&f);
    let held = |key: &str| (key.to_string(), pending_at(&f.at(CLAUDE)));
    assert_eq!(said[..2], [held("amp"), held("kimi_cli")]);
    assert!(!f.present(SHARED));
    assert_eq!(f.rows(), before);
}

#[test]
fn an_answer_is_judged_by_every_row_that_records_its_place() {
    use crate::core::propagation::{resolve_target_collisions, TargetDecision};
    let f = amp_and_kimi_in_one_place();
    foreign_folder(&f.at(SHARED));
    let decision = TargetDecision {
        skill_id: "alpha".into(),
        tool: "kimi_cli".into(),
        path: f.at(SHARED).to_string_lossy().into_owned(),
        decision: OverrideDecision::Overwrite,
    };
    let answered = resolve_target_collisions(&f.store, &f.paths, &[decision], NOW).unwrap();
    assert_eq!(told(&answered), [("kimi_cli", pending_at(&f.at(CLAUDE)))]);
}

/// Where the registry still has the two share the folder, an Enable of Kimi Code's row
/// writes there too.
#[test]
fn an_enable_is_judged_by_every_row_that_records_its_place() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    let f = amp_and_kimi_in_one_place();
    recorded(&f, "kimi_cli", SHARED, SyncStatus::Disabled, false);
    let report = f.enable(pair("kimi_cli"));
    let held = [("kimi_cli", pending_at(&f.at(CLAUDE)))];
    assert_eq!(told(&report.global), held);
    assert!(!f.present(SHARED));
    assert_eq!(f.row("kimi_cli").status, SyncStatus::Disabled);
}

/// Pi's skills folder is a link to Claude Code's, so one entry, gone here, is recorded
/// by both under two spellings, while Pi is served by `~/.agents/skills` and has the
/// skill there. What is written for Claude Code would be written where Pi's row waits.
#[cfg(unix)]
fn pi_through_claudes_folder(claude: SyncStatus) -> Fixture {
    let f = fixture(&["agents_skills", "claude_code", "pi"]);
    fs::create_dir_all(f.at(".claude/skills")).unwrap();
    fs::create_dir_all(f.at(".pi/agent")).unwrap();
    std::os::unix::fs::symlink(f.at(".claude/skills"), f.at(".pi/agent/skills")).unwrap();
    f.sync(&["agents_skills"]);
    recorded(&f, "pi", PI, SyncStatus::Synced, true);
    let claims = claude != SyncStatus::Disabled;
    recorded(&f, "claude_code", CLAUDE, claude, claims);
    f.prefer_shared_folders();
    f
}

#[cfg(unix)]
#[test]
fn an_update_is_judged_by_an_alias_of_its_place() {
    let f = pi_through_claudes_folder(SyncStatus::Synced);
    let said = updated(&f);
    for key in ["pi", "claude_code"] {
        let held = (key.to_string(), pending_at(&f.at(AGENTS)));
        assert!(said.contains(&held), "{said:?}");
    }
    assert!(!f.present(CLAUDE));
}

#[cfg(unix)]
#[test]
fn a_deploy_is_judged_by_an_alias_of_its_place() {
    let f = pi_through_claudes_folder(SyncStatus::Synced);
    let held = [("claude_code", pending_at(&f.at(AGENTS)))];
    assert_eq!(told(&f.sync(&["claude_code"])), held);
    assert!(!f.present(CLAUDE));
}

#[cfg(unix)]
#[test]
fn an_enable_is_judged_by_an_alias_of_its_place() {
    let f = pi_through_claudes_folder(SyncStatus::Disabled);
    let report = f.enable(pair("claude_code"));
    let held = [("claude_code", pending_at(&f.at(AGENTS)))];
    assert_eq!(told(&report.global), held);
    assert!(!f.present(CLAUDE));
    assert_eq!(f.row("claude_code").status, SyncStatus::Disabled);
}

/// What an Enable took out of the store still says where a move is pending: with both
/// rows of the one entry turned off, Claude Code's is not written where Pi's waits.
#[cfg(unix)]
#[test]
fn a_whole_enable_still_sees_the_move_of_a_row_it_took_out() {
    let f = pi_through_claudes_folder(SyncStatus::Disabled);
    recorded(&f, "pi", PI, SyncStatus::Disabled, false);

    let report = f.enable(whole_skill());

    let held = |key| (key, pending_at(&f.at(AGENTS)));
    let said: std::collections::BTreeSet<_> = told(&report.global).into_iter().collect();
    assert_eq!(said, [held("pi"), held("claude_code")].into());
    assert!(!f.present(CLAUDE));
    let rows = f.at_rows(&[
        ("agents_skills", AGENTS, SyncStatus::Synced),
        ("claude_code", CLAUDE, SyncStatus::Disabled),
        ("pi", PI, SyncStatus::Disabled),
    ]);
    assert_eq!(f.rows(), rows);
}

/// With no row of Pi's, nothing waits to move, and a write withheld would wait for
/// ever: Claude Code gets the skill, though Pi then reads it through the operator's
/// link as well as in its own serving folder. That is a duplicate to report, not one to
/// prevent.
#[cfg(unix)]
#[test]
fn an_alias_without_a_waiting_row_holds_nothing() {
    let f = pi_through_claudes_folder(SyncStatus::Disabled);
    f.store.delete_skill_target("alpha", "pi").unwrap();
    f.store.delete_skill_target("alpha", "claude_code").unwrap();
    let synced = [("claude_code", "synced".to_string())];
    assert_eq!(told(&f.sync(&["claude_code"])), synced);
    assert!(f.present(CLAUDE) && f.present(AGENTS));
}

/// Nor does a Deployment that waits to move somewhere else: Kimi Code's, live in the
/// folder that is Amp's own, belongs in `~/.agents/skills`. Amp, with no row, is given
/// the skill in the folder serving it, and reads both.
#[test]
fn a_deployment_waiting_for_another_folder_does_not_hold_this_one() {
    let f = fixture(&["amp", "claude_code", "kimi_cli"]);
    fs::create_dir_all(f.at(SHARED)).unwrap();
    recorded(&f, "kimi_cli", SHARED, SyncStatus::Synced, true);
    test_placement::prefer_shared_folders_with(&f.store, SharedFolder::Claude);
    let synced = [("claude_code", "synced".to_string())];
    assert_eq!(told(&f.sync(&["amp"])), synced);
}

/// What is live at a waiting row's place counts under whatever key it is recorded:
/// Kimi Code's row is off, and Amp's is what keeps the folder they shared live.
#[test]
fn a_disabled_rows_old_place_is_live_through_another_row() {
    let f = amp_and_kimi_in_one_place();
    f.store.delete_skill_target("alpha", "claude_code").unwrap();
    remove_entry(&f.at(CLAUDE));
    fs::create_dir_all(f.at(SHARED)).unwrap();
    recorded(&f, "kimi_cli", SHARED, SyncStatus::Disabled, false);
    recorded(&f, "agents_skills", AGENTS, SyncStatus::Error, false);

    let held = [("agents_skills", pending_at(&f.at(SHARED)))];
    assert_eq!(told(&f.sync(&["kimi_cli"])), held);
    assert!(!f.present(AGENTS));
    assert_eq!(f.row("agents_skills").status, SyncStatus::Error);
}

/// A link whose target is gone still names the one folder: what would be written for
/// Claude Code would create it, and Pi's waiting place with it.
#[cfg(unix)]
#[test]
fn a_dangling_alias_still_names_the_waiting_place() {
    for operation in [Operation::Update, Operation::Deploy("claude_code")] {
        let f = pi_through_claudes_folder(SyncStatus::Synced);
        fs::remove_dir(f.at(".claude/skills")).unwrap();

        let said = match operation {
            Operation::Update => updated(&f),
            _ => owned(told(&f.sync(&["claude_code"]))),
        };

        let held = ("claude_code".to_string(), pending_at(&f.at(AGENTS)));
        assert!(said.contains(&held), "{operation:?}: {said:?}");
        assert!(!f.present(".claude/skills"), "{operation:?}");
    }
}

/// Codex's own folder corrected to `~/.agents/skills`, as ticket 12's next pull
/// request has it: the row that is still in `~/.codex/skills` has not moved, though its
/// key names the serving folder.
fn codex_moves_to_agents() {
    use crate::core::tool_adapters::{test_overrides, RegistryPath, ToolAdapter};
    const FORMER: &[RegistryPath] = &[RegistryPath::home(".codex/skills")];
    test_overrides::shadow(ToolAdapter {
        skills_dir: RegistryPath::home(".agents/skills"),
        former_skills_dirs: FORMER,
        ..adapter_by_key("codex").unwrap().clone()
    });
}

/// "Not moved yet" is read from the recorded place, so a correction of the registry
/// does not hide a row: nothing is deployed to `~/.agents/skills` beside Codex's old
/// Deployment, whichever operation would.
#[test]
fn a_corrected_row_at_its_old_place_holds_the_folder_it_belongs_in() {
    let mut wrong = Vec::new();
    let cases = [
        (SyncStatus::Error, Operation::Deploy("pi")),
        (SyncStatus::Error, Operation::Update),
        (SyncStatus::Disabled, Operation::Enable("agents_skills")),
        (SyncStatus::Disabled, Operation::Enable("pi")),
        (SyncStatus::Disabled, Operation::EnableSkill),
    ]
    .map(|(agents, operation)| {
        let f = fixture(&["codex", "pi"]);
        f.sync(&["codex"]);
        recorded(&f, "agents_skills", AGENTS, agents, false);
        f.prefer_shared_folders();
        (f, agents, operation)
    });
    codex_moves_to_agents();
    for (f, agents, operation) in cases {
        let said: Vec<(String, String)> = match operation {
            Operation::Update => updated_rows(&f),
            Operation::Deploy(key) => owned(told(&f.sync(&[key]))),
            Operation::Enable(key) => owned(told(&f.enable(pair(key)).global)),
            Operation::EnableSkill => owned(told(&f.enable(whole_skill()).global)),
        };

        let held = ("agents_skills".to_string(), pending_at(&f.at(CODEX)));
        let kept = f.present(CODEX) && !f.present(AGENTS);
        if !said.contains(&held) || !kept || f.row("agents_skills").status != agents {
            wrong.push((operation, said));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn owned(said: Vec<(&str, String)>) -> Vec<(String, String)> {
    said.into_iter()
        .map(|(key, said)| (key.to_string(), said))
        .collect()
}

/// A row that is in no folder a harness has does not hold that harness back: Codex's,
/// still in `~/.codex/skills`, is none of Pi's.
#[test]
fn a_row_still_outside_the_serving_folder_does_not_hold_the_other_harness_back() {
    let f = fixture(&["codex", "pi"]);
    f.sync(&["codex", "pi"]);
    f.disable(pair("pi"));
    codex_moves_to_agents();
    f.prefer_shared_folders();

    let report = f.enable(pair("pi"));

    assert_eq!(told(&report.global)[0], ("pi", "synced".to_string()));
    assert!(f.present(PI) && f.present(CODEX) && !f.present(AGENTS));
}

/// Nor does an answer: with the skill live in the other folder, an Overwrite of what
/// took a Deployment's place would make two again. So neither pass asks about it, and
/// one that was asked before is told the same.
#[test]
fn an_overwrite_never_doubles_a_waiting_deployment() {
    use crate::core::propagation::{resolve_target_collisions, TargetDecision};
    for (taken, place, other) in [("pi", PI, AGENTS), ("agents_skills", AGENTS, PI)] {
        let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
        remove_entry(&f.at(place));
        foreign_folder(&f.at(place));
        let waits = pending_at(&f.at(other));

        assert!(updated(&f).contains(&(taken.to_string(), waits.clone())));
        let decision = TargetDecision {
            skill_id: "alpha".into(),
            tool: taken.into(),
            path: f.at(place).to_string_lossy().into_owned(),
            decision: OverrideDecision::Overwrite,
        };
        let answered = resolve_target_collisions(&f.store, &f.paths, &[decision], NOW).unwrap();
        assert_eq!(told(&answered), [(taken, waits.clone())]);
        if taken == "agents_skills" {
            let answer = BatchOverride {
                skill_id: "alpha".into(),
                tool_key: taken.into(),
                decision: OverrideDecision::Overwrite,
                path: Some(f.at(place)),
            };
            let answered = f.sync_answering(&[taken], vec![answer]);
            assert_eq!(told(&answered)[0], (taken, waits));
        }
        assert_eq!(
            fs::read_to_string(f.at(place).join("SKILL.md")).unwrap(),
            "someone else's",
            "{taken}"
        );
    }
}

/// An Update reaches the row where it is: the folder serves nobody now, but it
/// is an installed harness's own.
#[test]
fn propagation_updates_an_unmoved_copy_in_place() {
    let f = unmoved(&["pi"], &[]);
    let old = f.at(PI);
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("SKILL.md"), "an earlier version").unwrap();
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: "copy".into(),
            skill_id: "alpha".into(),
            tool: "pi".into(),
            target_path: old.to_string_lossy().into_owned(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: content_identity::read(Source::Directory(&old)),
        })
        .unwrap();

    let report = propagate_unlocked(&f.store, &f.paths, "alpha", NOW).unwrap();

    assert_eq!(report.targets.len(), 1);
    assert!(
        matches!(report.targets[0].status, PropagationStatus::Synced { .. }),
        "{report:?}"
    );
    assert_eq!(
        fs::read(old.join("SKILL.md")).unwrap(),
        fs::read(f.central().join("SKILL.md")).unwrap()
    );
    assert!(!f.present(AGENTS));
    assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Synced)]));

    // With Pi gone nothing owns the folder and nothing is served by it.
    fs::remove_file(f.at(".pi/installed.marker")).unwrap();
    let report = propagate_unlocked(&f.store, &f.paths, "alpha", NOW).unwrap();
    assert!(matches!(
        report.targets[0].status,
        PropagationStatus::Skipped {
            reason: PropagationSkip::ToolNotInstalled { .. }
        }
    ));
}

// ---------------------------------------------------------------------------
// The redeploy
// ---------------------------------------------------------------------------

/// The move the preference asks for, under the redeploy's own rules: deployed in
/// the serving folder, or ours there adopted, the rows collapsed into its one, the
/// old artifact removed. Its offer names it, and one shown before the preference was on is
/// other work.
#[test]
fn the_redeploy_moves_an_unmoved_row_to_the_folder_serving_it() {
    for (deployed, adopts) in [(&["pi"][..], false), (&["agents_skills", "pi"], true)] {
        let f = fixture(&["agents_skills", "pi"]);
        f.sync(deployed);
        let before = f.preview();
        assert_eq!(before, RedeployPreview::default(), "nothing to move");
        f.prefer_shared_folders();

        let offer = f.preview();
        assert_eq!((offer.global.moves, offer.projects.moves), (1, 0));
        assert_ne!(offer.fingerprint, before.fingerprint);
        let stale = f.redeploy(&RedeployRequest::Offered {
            fingerprint: before.fingerprint,
        });
        assert!(matches!(
            stale.unwrap_err().downcast_ref::<SignalError>(),
            Some(SignalError::RedeployPreviewChanged)
        ));
        assert!(f.present(PI), "refused whole");

        let report = f.run();

        assert_eq!(report.moves.len(), 1, "{report:#?}");
        match report.moves[0].status {
            RedeployStatus::Moved => assert!(!adopts),
            RedeployStatus::Adopted => assert!(adopts),
            ref other => panic!("{other:?}"),
        }
        assert!(report.left_behind.is_empty(), "{report:#?}");
        assert!(f.present(AGENTS) && !f.present(PI));
        let moved = f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Synced)]);
        assert_eq!(f.rows(), moved);
        assert_eq!(f.preview(), RedeployPreview::default());
    }
}

/// The local-source rule at the serving folder: a folder a skill was added from
/// is never adopted, and the row stays where it is.
#[test]
fn the_move_to_the_serving_folder_never_takes_a_local_source() {
    let f = unmoved(&["pi"], &["pi"]);
    let source = f.at(AGENTS);
    fs::create_dir_all(&source).unwrap();
    fs::copy(f.central().join("SKILL.md"), source.join("SKILL.md")).unwrap();
    let mut skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    skill.source_type = "local".into();
    skill.source_ref = Some(source.to_string_lossy().into_owned());
    f.store.upsert_skill(&skill).unwrap();

    let report = f.run();

    assert!(
        matches!(
            &report.moves[0].status,
            RedeployStatus::Failed {
                error: CommandError::DestinationRefused {
                    reason: DestinationRefusal::LocalSource,
                    ..
                }
            }
        ),
        "{report:#?}"
    );
    assert!(f.present(PI));
    assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Synced)]));
}

/// The chain rule: the operator made the skill's place in `~/.agents/skills` a link
/// of its own that leads through Pi's old one. It is adopted, and the old link stays:
/// without it the skill would be nowhere.
#[cfg(unix)]
#[test]
fn the_move_keeps_an_old_link_the_new_place_leads_through() {
    use crate::core::redeploy::RedeployLeftReason;
    let f = unmoved(&["pi"], &["pi"]);
    let hop = f._dir.path().join("hop");
    std::os::unix::fs::symlink(f.at(".pi/agent/skills"), &hop).unwrap();
    fs::create_dir_all(f.at(".agents/skills")).unwrap();
    std::os::unix::fs::symlink(hop.join("alpha"), f.at(AGENTS)).unwrap();

    let report = f.run();

    let left: Vec<_> = report
        .left_behind
        .iter()
        .map(|left| (left.reason, PathBuf::from(&left.path)))
        .collect();
    assert_eq!(left, [(RedeployLeftReason::HoldsDeployment, f.at(PI))]);
    assert!(f.present(PI));
    assert!(f.at(AGENTS).join("SKILL.md").is_file(), "still served");
    let moved = f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Synced)]);
    assert_eq!(f.rows(), moved);
}

/// An edited copy left in Pi's own folder names Pi as its reader: a harness goes
/// on reading its own folder whichever folder serves it. Its answer needs the
/// question's token, as any.
#[test]
fn an_edited_copy_left_in_its_own_folder_names_the_harness() {
    let f = unmoved(&["pi"], &[]);
    let old = f.at(PI);
    fs::create_dir_all(&old).unwrap();
    fs::copy(f.central().join("SKILL.md"), old.join("SKILL.md")).unwrap();
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: "copy".into(),
            skill_id: "alpha".into(),
            tool: "pi".into(),
            target_path: old.to_string_lossy().into_owned(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: content_identity::read(Source::Directory(&old)),
        })
        .unwrap();
    fs::write(old.join("local.txt"), "only here").unwrap();

    let asked = f.run();

    assert_eq!(asked.edited_copies.len(), 1, "{asked:#?}");
    let copy = &asked.edited_copies[0];
    assert_eq!(copy.readers, ["pi"]);
    let leave = |identity: Option<String>| RedeployAnswer::EditedCopy {
        project_id: None,
        entry_id: copy.entry_id.clone(),
        path: copy.path.clone(),
        identity,
        decision: EditedCopyDecision::Leave,
    };
    let refused = f.answer(leave(None));
    assert_eq!(refused.refused_answers.len(), 1, "{refused:#?}");
    let left = f.answer(leave(copy.identity.clone()));
    assert_eq!(left.left_behind.len(), 1, "{left:#?}");
    assert_eq!(left.left_behind[0].readers, ["pi"]);
    assert!(old.join("local.txt").is_file());
}

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

/// The preference is global scope's: a project deploys to the harness's own
/// project folder whatever it says (ticket 15 gives projects theirs), and
/// nothing there waits for a move.
#[test]
fn a_project_is_untouched_by_the_global_preference() {
    let f = unmoved(&["pi"], &[]);
    let root = f._dir.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    f.store
        .register_project(&ProjectRecord {
            id: "p1".into(),
            path: root.to_string_lossy().into_owned(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
    f.store
        .add_project_tool(&ProjectToolRecord {
            id: "pt".into(),
            project_id: "p1".into(),
            tool: "pi".into(),
        })
        .unwrap();
    let installed = installed_set_in(&f.paths.roots);

    let central = &f.paths.central_dir;
    let report =
        assign_skill_to_project_tools(&f.store, central, &installed, "p1", "alpha", NOW).unwrap();

    assert_eq!(report.items.len(), 1);
    assert!(matches!(
        report.items[0].status,
        ProjectSyncOutcomeStatus::Synced
    ));
    assert_eq!(report.items[0].tool, "pi");
    assert!(root.join(".pi").join("skills").join("alpha").exists());
    let pending = pending_in_project(&f.store, &installed, "p1").unwrap();
    assert!(pending.places.is_empty(), "{pending:?}");
    assert_eq!(f.preview(), RedeployPreview::default());
}
