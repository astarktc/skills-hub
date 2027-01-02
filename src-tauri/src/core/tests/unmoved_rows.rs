//! Every mutation on a row placement would move: the shared-folder preference
//! is on, Pi is served by `~/.agents/skills`, and its row is still the one a
//! deploy wrote to `~/.pi/agent/skills` before (round 20 ticket 12). "Which
//! folder is this row in" and "which folder serves this harness" then have
//! different answers, and ADR-0007 rule 2 holds: until the redeploy moves it, a
//! row keeps its meaning where it is.
//!
//! This is an existing install as 1.4.0 finds it: nobody stored a preference, so it is
//! on, and nothing has moved. The rows are made with it off, as 1.3.6 deployed.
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
use crate::core::propagation::{propagate_unlocked, PropagationSkip, PropagationStatus};
use crate::core::redeploy::{
    pending_in_project, preview, redeploy, EditedCopyDecision, RedeployAnswer, RedeployPreview,
    RedeployReport, RedeployRequest, RedeployStatus,
};
use crate::core::settings::{
    effective_global_tool_targets, migrate_selection_to_serving_folders, placement_settings,
    test_placement,
};
use crate::core::skill_disable::{
    disable_targets, enable_targets, enable_targets_with, DisableScope, EnableReport,
};
use crate::core::skill_store::{
    ProjectRecord, ProjectToolRecord, SkillRecord, SkillStore, SkillTargetRecord,
};
use crate::core::sync_engine::sync_dir_hybrid;
use crate::core::sync_status::{SyncMode, SyncStatus};
use crate::core::tool_adapters::{adapter_by_key, installed_set_in, mark_installed_in};

const NOW: i64 = 6000;
const PI: &str = ".pi/agent/skills/alpha";
const CODEX: &str = ".codex/skills/alpha";
const AGENTS: &str = ".agents/skills/alpha";
const CLAUDE: &str = ".claude/skills/alpha";
const KILO: &str = ".kilo/skills/alpha";
/// Where Kilo Code's Deployments were until the registry corrected its folder.
const KILO_BEFORE: &str = ".kilocode/skills/alpha";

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
        test_placement::prefer_shared_folders(&self.store, true);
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
    // What 1.3.6 deployed by.
    crate::core::settings::test_placement::prefer_shared_folders(&store, false);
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

/// `installed` harnesses, the skill deployed to `deployed` by 1.3.6, when each
/// harness had a folder of its own, and the preference switched on since.
fn unmoved(installed: &[&str], deployed: &[&str]) -> Fixture {
    let f = deployed_by_1_3_6(installed, deployed);
    f.prefer_shared_folders();
    f
}

/// The same, with the preference still off. Codex's folder was `~/.codex/skills`.
fn deployed_by_1_3_6(installed: &[&str], deployed: &[&str]) -> Fixture {
    let f = fixture(installed);
    for key in deployed {
        if *key == "codex" {
            deploy_at(&f, key, CODEX);
            continue;
        }
        for outcome in f.sync(&[key]) {
            assert!(
                matches!(outcome.status, BatchTargetStatus::Synced { .. }),
                "{outcome:?}"
            );
        }
    }
    f
}

/// A Deployment in a folder the registry has corrected since: what a deploy makes
/// here, and the row that owns it.
fn deploy_at(f: &Fixture, key: &str, rel: &str) {
    let place = f.at(rel);
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    let made =
        sync_dir_hybrid(&f.central(), Source::Directory(&f.central()), &place).expect("deploy");
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: format!("row-{key}"),
            skill_id: "alpha".into(),
            tool: key.into(),
            target_path: place.to_string_lossy().into_owned(),
            mode: made.mode_used,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: made
                .mode_used
                .can_drift()
                .then(|| content_identity::read(Source::Directory(&f.central())))
                .flatten(),
        })
        .unwrap();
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

/// A link row keyed `tool`, recorded at `rel` by an earlier version.
fn record(f: &Fixture, tool: &str, rel: &str, status: SyncStatus, claims: bool) {
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: format!("row-{tool}"),
            skill_id: "alpha".into(),
            tool: tool.into(),
            target_path: f.at(rel).to_string_lossy().into_owned(),
            mode: SyncMode::Symlink,
            status,
            last_error: None,
            synced_at: claims.then_some(1),
            content_hash: None,
        })
        .unwrap();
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

/// A pending move is not a lock: a deploy to the serving folder goes ahead, whichever
/// harness it was asked for, and the Deployment still at its old place stays recorded
/// and working beside it. The redeploy then adopts the new place and removes the old
/// one; there is nothing left for a second run.
#[test]
fn a_deploy_goes_ahead_while_a_move_waits_and_the_redeploy_cleans_up() {
    for asked in [&["pi"][..], &["agents_skills"], &["codex", "pi"]] {
        let f = unmoved(&["codex", "pi"], &["pi"]);
        let old = f.row("pi");

        let outcomes = f.sync(asked);

        assert_eq!(
            told(&outcomes),
            [("agents_skills", "synced".to_string())],
            "{asked:?}"
        );
        let both = f.at_rows(&[
            ("agents_skills", AGENTS, SyncStatus::Synced),
            ("pi", PI, SyncStatus::Synced),
        ]);
        assert_eq!(f.rows(), both, "{asked:?}");
        assert_eq!(
            (f.row("pi").id, f.row("pi").synced_at),
            (old.id, old.synced_at)
        );
        for place in [AGENTS, PI] {
            assert!(f.at(place).join("SKILL.md").is_file(), "{asked:?}: {place}");
        }

        // An Update keeps both in line meanwhile.
        remove_entry(&f.at(AGENTS));
        propagate_unlocked(&f.store, &f.paths, "alpha", NOW).unwrap();
        assert!(f.present(AGENTS) && f.present(PI));
        assert_eq!(f.rows(), both, "{asked:?}");

        assert_eq!(f.preview().global.moves, 1, "{asked:?}");
        let report = f.run();
        assert!(
            matches!(&report.moves[..], [only] if matches!(only.status, RedeployStatus::Adopted)),
            "{report:#?}"
        );
        assert!(report.left_behind.is_empty(), "{report:#?}");
        let settled = f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Synced)]);
        assert_eq!(f.rows(), settled);
        assert!(f.at(AGENTS).join("SKILL.md").is_file() && !f.present(PI));

        assert_eq!(f.preview(), RedeployPreview::default());
        assert_eq!(f.run().moves.len(), 0);
        assert_eq!(f.rows(), settled);
    }
}

/// Codex's folder was corrected to `~/.agents/skills`, which others share: what 1.3.6
/// deployed for it is still in `~/.codex/skills`, with the preference on or off. That
/// row is no row of the shared folder: a deploy there adds the folder's own beside it,
/// an Update keeps both in line, and Disable and Enable of one leave the other. Codex
/// still reads the old folder, so its row works there until the redeploy moves it.
#[test]
fn a_row_left_by_a_correction_into_a_shared_folder_waits_beside_it() {
    use SyncStatus::{Disabled, Synced};
    for shared in [false, true] {
        let f = deployed_by_1_3_6(&["codex"], &["codex"]);
        if shared {
            f.prefer_shared_folders();
        }
        let old = f.row("codex");
        let rows = |agents, codex| {
            f.at_rows(&[("agents_skills", AGENTS, agents), ("codex", CODEX, codex)])
        };

        assert_eq!(
            told(&f.sync(&["codex"])),
            [("agents_skills", "synced".to_string())],
            "{shared}"
        );
        assert_eq!(f.rows(), rows(Synced, Synced), "{shared}");
        assert_eq!(
            (f.row("codex").id, f.row("codex").synced_at),
            (old.id.clone(), old.synced_at)
        );
        for place in [AGENTS, CODEX] {
            remove_entry(&f.at(place));
        }
        propagate_unlocked(&f.store, &f.paths, "alpha", NOW).unwrap();
        assert!(f.present(AGENTS) && f.present(CODEX), "{shared}");

        f.disable(pair("agents_skills"));
        assert_eq!(f.rows(), rows(Disabled, Synced), "{shared}");
        assert!(!f.present(AGENTS) && f.present(CODEX), "{shared}");
        f.enable(pair("agents_skills"));
        f.disable(pair("codex"));
        assert_eq!(f.rows(), rows(Synced, Disabled), "{shared}");
        assert!(f.present(AGENTS) && !f.present(CODEX), "{shared}");
        let report = f.enable(pair("codex"));
        assert_eq!(told(&report.global), [("codex", "synced".to_string())]);
        assert_eq!(f.rows(), rows(Synced, Synced), "{shared}");
        assert_eq!(f.row("codex").id, old.id);

        let report = f.run();
        assert!(
            matches!(&report.moves[..], [only] if matches!(only.status, RedeployStatus::Adopted)),
            "{report:#?}"
        );
        assert!(report.left_behind.is_empty(), "{report:#?}");
        let settled = f.at_rows(&[("agents_skills", AGENTS, Synced)]);
        assert_eq!(f.rows(), settled, "{shared}");
        assert!(f.present(AGENTS) && !f.present(CODEX));
        assert_eq!(f.preview(), RedeployPreview::default());
    }
}

/// The local-source rule at a shared folder, whether or not anything waits to move
/// there: an upgrade redirects deploys to it (a corrected folder, the preference, a
/// selection translated to it), and the folder a skill was added from is never taken,
/// identical as it is. Not by a first deploy, an answered one or an Enable, with the
/// harness that was selected gone or here, and nothing is recorded for it. With Codex's
/// old Deployment still waiting, that one is left alone too.
#[test]
fn a_shared_folder_never_loses_a_local_source_to_a_redirected_deploy() {
    // (selected by 1.3.6, installed, the preference, already deployed, the source's place)
    let cases: [(&str, &[&str], bool, bool, &str); 6] = [
        ("codex", &["codex"], true, false, AGENTS),
        ("codex", &["codex"], false, false, AGENTS),
        ("codex", &["pi"], true, false, AGENTS),
        ("neovate", &["claude_code"], true, false, CLAUDE),
        ("codex", &["codex"], true, true, AGENTS),
        ("codex", &["codex"], false, true, AGENTS),
    ];
    for (selected, installed, shared, waits, place) in cases {
        for aliased in [false, true].into_iter().filter(|a| !a || cfg!(unix)) {
            let deployed: &[&str] = if waits { &[selected] } else { &[] };
            let f = deployed_by_1_3_6(installed, deployed);
            test_placement::prefer_shared_folders(&f.store, shared);
            let stored = format!("[\"{selected}\"]");
            f.store
                .write_settings(&[], &[("global_selected_folders_v2", stored.as_str())])
                .unwrap();
            migrate_selection_to_serving_folders(&f.store).unwrap();
            let targets = effective_global_tool_targets(&f.store, &f.paths.roots).unwrap();
            let folder = if place == CLAUDE {
                "claude_code"
            } else {
                "agents_skills"
            };
            assert_eq!(targets, [folder]);
            let source = local_source_at(&f, place, aliased);
            let before = f.rows();
            let answer = BatchOverride {
                skill_id: "alpha".into(),
                tool_key: folder.into(),
                decision: OverrideDecision::Overwrite,
                path: Some(f.at(place)),
            };

            for (operation, outcomes) in [
                ("deploy", f.sync(&[folder])),
                ("answer", f.sync_answering(&[folder], vec![answer])),
                ("enable", f.enable(pair(folder)).global),
            ] {
                let case =
                    format!("{operation} {selected} {installed:?} {shared} {waits} {aliased}");
                assert!(
                    matches!(
                        &outcomes[..],
                        [BatchTargetOutcome {
                            status: BatchTargetStatus::Failed {
                                error: CommandError::DestinationRefused {
                                    reason: DestinationRefusal::LocalSource,
                                    ..
                                },
                            },
                            ..
                        }]
                    ),
                    "{case}: {outcomes:?}"
                );
                let head = fs::read_to_string(source.join(".git").join("HEAD"));
                assert_eq!(head.unwrap(), "history", "{case}");
                assert!(source.symlink_metadata().unwrap().is_dir(), "{case}");
                assert_eq!(f.rows(), before, "{case}");
            }
            assert_eq!(f.present(CODEX), waits);
        }
    }
}

/// The first launch of 1.4.0 over what 1.3.6 left: three Deployments in the folders
/// their harnesses had, and a selection naming those. The upgrade translates the
/// selection and moves nothing. The offer is the same work every time it is read, so a
/// decline can be remembered; and declined, a deploy to the selection goes to the
/// folders serving it now with the old ones still working. Only the run moves them.
/// With the preference stored off, Codex's correction alone is offered.
#[test]
fn an_install_of_1_3_6_upgrades_and_moves_nothing_until_asked() {
    use SyncStatus::Synced;
    for off in [false, true] {
        let f = deployed_by_1_3_6(
            &["claude_code", "codex", "pi"],
            &["claude_code", "codex", "pi"],
        );
        if !off {
            // 1.3.6 stored no preference.
            let forgotten = ["prefer_shared_folders"];
            f.store.write_settings(&forgotten, &[]).unwrap();
        }
        let stored = (
            "global_selected_folders_v2",
            r#"["claude_code","codex","pi"]"#,
        );
        f.store.write_settings(&[], &[stored]).unwrap();
        let rows = f.rows();

        assert!(migrate_selection_to_serving_folders(&f.store).unwrap());

        let selected = effective_global_tool_targets(&f.store, &f.paths.roots).unwrap();
        let (serving, moving): (&[&str], &[&str]) = if off {
            (&["claude_code", "agents_skills", "pi"], &["codex"])
        } else {
            (&["claude_code", "agents_skills"], &["codex", "pi"])
        };
        assert_eq!(selected, serving);
        let offer = f.preview();
        assert_eq!(
            (offer.global.moves, offer.harnesses.clone()),
            (1, moving.iter().map(|k| k.to_string()).collect())
        );
        assert_eq!(f.preview().fingerprint, offer.fingerprint);
        assert_eq!(f.rows(), rows, "nothing moved");
        assert!(!f.present(AGENTS));

        // Declined.
        for outcome in f.sync(serving) {
            assert!(
                matches!(outcome.status, BatchTargetStatus::Synced { .. }),
                "{outcome:?}"
            );
        }
        for place in [CLAUDE, AGENTS, CODEX, PI] {
            assert!(f.at(place).join("SKILL.md").is_file(), "{off}: {place}");
        }
        for (key, ..) in &rows {
            assert_eq!(f.row(key).status, Synced);
        }

        let report = f.run();

        assert!(report.left_behind.is_empty(), "{report:#?}");
        let mut settled = vec![
            ("agents_skills", AGENTS, Synced),
            ("claude_code", CLAUDE, Synced),
        ];
        if off {
            settled.push(("pi", PI, Synced));
        }
        assert_eq!(f.rows(), f.at_rows(&settled));
        assert!(!f.present(CODEX));
        assert_eq!(f.present(PI), off);
        assert_eq!(f.preview(), RedeployPreview::default());
        assert_eq!(
            effective_global_tool_targets(&f.store, &f.paths.roots).unwrap(),
            serving
        );
    }
}

/// A Retry of Pi's failed row, which deployed nothing, is a deploy like any other: it
/// goes to the folder serving Pi and says so. The failed row stays recorded as it was
/// until the redeploy settles it, as a record with nothing to move.
#[test]
fn a_retry_deploys_to_the_serving_folder_and_leaves_the_failed_row_to_the_redeploy() {
    let f = unmoved(&["pi"], &[]);
    record(&f, "pi", PI, SyncStatus::Error, false);

    let outcomes = f.sync(&["pi"]);

    assert_eq!(told(&outcomes), [("agents_skills", "synced".to_string())]);
    let both = f.at_rows(&[
        ("agents_skills", AGENTS, SyncStatus::Synced),
        ("pi", PI, SyncStatus::Error),
    ]);
    assert_eq!(f.rows(), both);
    let offer = f.preview();
    assert_eq!((offer.global.moves, offer.global.records), (0, 1));
    f.run();
    let settled = f.at_rows(&[("agents_skills", AGENTS, SyncStatus::Synced)]);
    assert_eq!(f.rows(), settled);
    assert!(f.present(AGENTS) && !f.present(PI));
}

/// What does wait is a write that would record a row again at another place while its
/// artifact may still be at the old one: that would forget it. Only "nothing is
/// there" is absence, and an old place that cannot be read is not that. A registry
/// correction makes such a row with the preference off. (A NUL is what every platform
/// refuses to look up with another error than not found.)
#[test]
fn a_corrected_row_whose_old_place_cannot_be_read_waits() {
    let f = fixture(&["kilo_code"]);
    record(&f, "kilo_code", KILO_BEFORE, SyncStatus::Synced, true);
    let mut row = f.row("kilo_code");
    row.target_path.push('\0');
    f.store.upsert_skill_target(&row).unwrap();

    let outcomes = f.sync(&["kilo_code"]);

    assert_eq!(
        told(&outcomes),
        [("kilo_code", pending_at(Path::new(&row.target_path)))]
    );
    assert_eq!(f.row("kilo_code").target_path, row.target_path);
    assert!(!f.present(KILO));
}

/// Off stays off: every row the folder would take over is disabled, so the
/// folder is (Q24), and no deploy brings the skill back where Pi reads it.
#[test]
fn a_disabled_row_still_at_its_old_place_keeps_the_pair_off() {
    let f = unmoved(&["pi"], &["pi"]);
    f.disable(pair("pi"));

    for asked in ["pi", "agents_skills"] {
        let outcomes = f.sync(&[asked]);
        assert_eq!(told(&outcomes), [("agents_skills", "disabled".to_string())]);
    }
    assert!(!f.present(AGENTS) && !f.present(PI));
    assert_eq!(f.rows(), f.at_rows(&[("pi", PI, SyncStatus::Disabled)]));

    // Off with its whole skill, whose Disable left the artifact (ADR-0002).
    let f = unmoved(&["pi"], &["pi"]);
    let mut row = f.row("pi");
    row.status = SyncStatus::Error;
    f.store.upsert_skill_target(&row).unwrap();
    f.store.set_skill_disabled_at("alpha", Some(NOW)).unwrap();
    assert_eq!(
        told(&f.sync(&["pi"])),
        [("agents_skills", "disabled".to_string())]
    );
    assert!(!f.present(AGENTS));
}

/// Q24: a folder is off only when every harness that would be served from it has the
/// skill off. Codex's live Deployment keeps it on, and so does Pi's Disable once Pi is
/// gone: the redeploy leaves that row as recorded. So does the folder's own row, whose
/// Deployment is refreshed. Pi's row stays disabled.
#[test]
fn a_disabled_row_does_not_hold_a_folder_another_row_keeps_live() {
    let synced = [("agents_skills", "synced".to_string())];
    for (deployed, pi_gone) in [
        (&["codex", "pi"][..], false),
        (&["pi"], true),
        (&["agents_skills", "pi"], false),
    ] {
        let f = unmoved(&["agents_skills", "codex", "pi"], deployed);
        f.disable(pair("pi"));
        if pi_gone {
            fs::remove_file(f.at(".pi/installed.marker")).unwrap();
        }
        assert_eq!(told(&f.sync(&["codex"])), synced, "{deployed:?}");
        assert!(f.present(AGENTS) && !f.present(PI));
        assert_eq!(f.row("pi").status, SyncStatus::Disabled);
    }
}

/// A folder that is off says so under the key it was asked about, which is how the
/// operator's answer is matched to what became of it. Here it goes off while the ask is
/// open: Pi, whose Deployment kept it on, is no longer detected, and Cursor's row, all
/// that is left, is disabled.
#[test]
fn a_folder_turned_off_while_it_is_asked_about_answers_under_the_asked_key() {
    let f = unmoved(&["cursor", "pi"], &["cursor", "pi"]);
    f.disable(pair("cursor"));
    foreign_folder(&f.at(AGENTS));
    let asked = f.sync(&["agents_skills"]);
    assert_eq!(asked_at(&asked, "agents_skills"), Some(f.at(AGENTS)));
    let before = f.rows();
    fs::remove_file(f.at(".pi/installed.marker")).unwrap();

    let answered = f.sync_answering(
        &["agents_skills"],
        vec![BatchOverride {
            skill_id: "alpha".into(),
            tool_key: "agents_skills".into(),
            decision: OverrideDecision::Overwrite,
            path: Some(f.at(AGENTS)),
        }],
    );

    assert_eq!(told(&answered), [("agents_skills", "disabled".to_string())]);
    assert_eq!(f.rows(), before);
    assert_eq!(
        fs::read_to_string(f.at(AGENTS).join("SKILL.md")).unwrap(),
        "someone else's"
    );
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

/// Enable turns on the folder its key names, whatever else is off or waits to move: a
/// folder's key the folder, though the only rows are ones that belong in it and are
/// still elsewhere; a harness's key its own row, or with none the folder serving it.
/// No other row is enabled with it. The whole skill is every row, each where it is.
#[test]
fn enable_reaches_what_it_names_and_no_other_row() {
    use SyncStatus::{Disabled, Synced};
    let (agents, codex, pi) = ("agents_skills", "codex", "pi");
    // (deployed, then disabled, the scope enabled, the rows reported, every row after)
    type Case<'a> = (
        &'a [&'a str],
        &'a [&'a str],
        DisableScope,
        &'a [&'a str],
        &'a [(&'a str, &'a str, SyncStatus)],
    );
    let cases: [Case; 6] = [
        (
            &[pi],
            &[pi],
            pair(agents),
            &[agents],
            &[(agents, AGENTS, Synced), (pi, PI, Disabled)],
        ),
        (
            &[codex],
            &[codex],
            pair(pi),
            &[agents],
            &[(agents, AGENTS, Synced), (codex, CODEX, Disabled)],
        ),
        (
            &[agents, pi],
            &[agents],
            pair(agents),
            &[agents],
            &[(agents, AGENTS, Synced), (pi, PI, Synced)],
        ),
        (
            &[agents, pi],
            &[agents, pi],
            pair(agents),
            &[agents],
            &[(agents, AGENTS, Synced), (pi, PI, Disabled)],
        ),
        (
            &[agents, pi],
            &[agents, pi],
            pair(pi),
            &[pi],
            &[(agents, AGENTS, Disabled), (pi, PI, Synced)],
        ),
        (
            &[agents, pi],
            &[agents, pi],
            whole_skill(),
            &[agents, pi],
            &[(agents, AGENTS, Synced), (pi, PI, Synced)],
        ),
    ];
    for (deployed, disabled, scope, reported, after) in cases {
        let case = format!("{deployed:?} deployed, {disabled:?} off, {scope:?}");
        let f = unmoved(&["agents_skills", "codex", "pi"], deployed);
        for key in disabled {
            f.disable(pair(key));
        }
        let before = f.store.list_skill_targets("alpha").unwrap();

        let report = f.enable(scope);

        let synced: Vec<_> = reported
            .iter()
            .map(|k| (*k, "synced".to_string()))
            .collect();
        assert_eq!(told(&report.global), synced, "{case}");
        assert_eq!(f.rows(), f.at_rows(after), "{case}");
        for (_, place, status) in after {
            assert_eq!(f.present(place), *status == Synced, "{case}: {place}");
        }
        for row in before {
            assert_eq!(f.row(&row.tool).id, row.id, "{case}");
        }
    }
}

/// Nor is a folder that was not off turned off by a question: with Codex's Deployment
/// live elsewhere and a folder in the way of the one serving Pi, an Enable of Pi nobody
/// answered records nothing, and its answer is still carried out.
#[test]
fn an_unanswered_enable_of_a_folder_with_no_row_records_nothing() {
    let f = unmoved(&["codex", "pi"], &["codex"]);
    foreign_folder(&f.at(AGENTS));
    let before = f.rows();

    let report = f.enable(pair("pi"));

    let asked = asked_at(&report.global, "agents_skills");
    assert_eq!(asked, Some(f.at(AGENTS)));
    assert_eq!(f.rows(), before);

    let answer = BatchOverride {
        skill_id: "alpha".into(),
        tool_key: "agents_skills".into(),
        decision: OverrideDecision::Overwrite,
        path: asked,
    };
    let (central, roots) = (&f.paths.central_dir, &f.paths.roots);
    let scope = pair("pi");
    let settled = enable_targets_with(&f.store, central, roots, &scope, &[answer], NOW).unwrap();
    assert_eq!(
        told(&settled.global),
        [("agents_skills", "overwritten".to_string())]
    );
    assert_eq!(f.row("codex").status, SyncStatus::Synced);
}

/// An answer settles the row it names at the place its ask showed, and speaks for no
/// other. Kilo Code's folder was corrected since its row was written and another
/// folder is at the new place; `~/.agents/skills`, which serves it, is free and gets
/// the skill, or has a folder of its own in the way. Neither keeps Kilo's answer from
/// being carried out.
#[test]
fn an_enables_answer_is_carried_out_at_the_place_it_names() {
    for decision in [OverrideDecision::Overwrite, OverrideDecision::Keep] {
        for agents_taken in [false, true] {
            let case = format!("{decision:?}, agents taken {agents_taken}");
            let f = unmoved(&["agents_skills", "kilo_code"], &["agents_skills"]);
            f.disable(pair("agents_skills"));
            record(&f, "kilo_code", KILO_BEFORE, SyncStatus::Disabled, false);
            foreign_folder(&f.at(KILO));
            if agents_taken {
                foreign_folder(&f.at(AGENTS));
            }

            let asked = f.enable(whole_skill());
            assert_eq!(asked_at(&asked.global, "kilo_code"), Some(f.at(KILO)));
            let agents = asked_at(&asked.global, "agents_skills");
            assert_eq!(agents, agents_taken.then(|| f.at(AGENTS)), "{case}");

            let answer = BatchOverride {
                skill_id: "alpha".into(),
                tool_key: "kilo_code".into(),
                decision,
                path: Some(f.at(KILO)),
            };
            let (central, roots) = (&f.paths.central_dir, &f.paths.roots);
            let scope = whole_skill();
            let settled =
                enable_targets_with(&f.store, central, roots, &scope, &[answer], NOW).unwrap();

            let (said, status) = match decision {
                OverrideDecision::Overwrite => ("overwritten", SyncStatus::Synced),
                OverrideDecision::Keep => ("Declined", SyncStatus::Disabled),
            };
            let kilo = told(&settled.global)
                .into_iter()
                .find(|t| t.0 == "kilo_code");
            assert_eq!(kilo, Some(("kilo_code", said.to_string())), "{case}");
            let row = f.row("kilo_code");
            assert_eq!(
                (row.status, row.target_path),
                (status, f.at(KILO).to_string_lossy().into_owned())
            );
            // Still asked about, or deployed by the first Enable.
            let agents = asked_at(&settled.global, "agents_skills");
            assert_eq!(agents, agents_taken.then(|| f.at(AGENTS)), "{case}");
            let status = if agents_taken {
                SyncStatus::Disabled
            } else {
                SyncStatus::Synced
            };
            assert_eq!(f.row("agents_skills").status, status, "{case}");
        }
    }
}

/// Where the outcome of `tool`'s row asks about a folder in the way.
fn asked_at(outcomes: &[BatchTargetOutcome], tool: &str) -> Option<PathBuf> {
    let row = outcomes.iter().find(|outcome| outcome.tool_key == tool)?;
    match &row.status {
        BatchTargetStatus::Failed {
            error: CommandError::TargetExists { path, .. },
        } => Some(PathBuf::from(path)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Propagation
// ---------------------------------------------------------------------------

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

/// The local-source rule at the serving folder: a folder a skill was added from is
/// never taken for a Deployment, though it holds the very bytes the skill does. Not by
/// a deploy while the move there waits, an answered one or an Enable, which are
/// refused as the move itself is; and each leaves every row as it was.
#[test]
fn the_serving_folder_never_loses_a_local_source_to_a_deploy_or_the_move() {
    let places = [false, true]
        .into_iter()
        .filter(|aliased| !aliased || cfg!(unix));
    for aliased in places {
        for operation in ["deploy", "answer", "enable folder", "enable skill"] {
            let case = format!("{operation}, aliased {aliased}");
            let deployed: &[&str] = match operation {
                "enable skill" => &["agents_skills", "pi"],
                _ => &["pi"],
            };
            let f = unmoved(&["agents_skills", "pi"], deployed);
            let enables = operation.starts_with("enable");
            if enables {
                for key in deployed {
                    f.disable(pair(key));
                }
            }
            let source = local_source_at(&f, AGENTS, aliased);
            let before = f.rows();
            let refused = |error: &CommandError| {
                matches!(
                    error,
                    CommandError::DestinationRefused {
                        reason: DestinationRefusal::LocalSource,
                        ..
                    }
                )
            };

            let outcomes = match operation {
                "deploy" => f.sync(&["pi"]),
                "answer" => f.sync_answering(
                    &["agents_skills"],
                    vec![BatchOverride {
                        skill_id: "alpha".into(),
                        tool_key: "agents_skills".into(),
                        decision: OverrideDecision::Overwrite,
                        path: Some(f.at(AGENTS)),
                    }],
                ),
                "enable folder" => f.enable(pair("agents_skills")).global,
                _ => f.enable(whole_skill()).global,
            };

            let agents = outcomes.iter().find(|o| o.tool_key == "agents_skills");
            assert!(
                matches!(
                    agents.map(|o| &o.status),
                    Some(BatchTargetStatus::Failed { error }) if refused(error)
                ),
                "{case}: {outcomes:?}"
            );
            let kept = || {
                let git = fs::read_to_string(source.join(".git").join("HEAD"));
                git.is_ok_and(|head| head == "history")
                    && source.symlink_metadata().unwrap().is_dir()
            };
            assert!(kept(), "{case}");
            let mut after = before;
            if operation == "enable skill" {
                // Pi's own row is no move into the source: it is enabled where it is.
                after[1].2 = SyncStatus::Synced;
            }
            assert_eq!(f.rows(), after, "{case}");
            if enables {
                continue;
            }

            let report = f.run();

            assert!(
                matches!(&report.moves[0].status, RedeployStatus::Failed { error } if refused(error)),
                "{case}: {report:#?}"
            );
            assert!(kept() && f.present(PI), "{case}");
            assert_eq!(f.rows(), after, "{case}");
        }
    }
}

/// Inside a larger source, the folder's own Deployment is refreshed as it always was
/// while it is there. The same bytes in a folder of the operator's that took its place
/// are the source's.
#[test]
fn a_deployment_inside_a_source_is_refreshed_only_while_it_is_ours() {
    let f = unmoved(&["agents_skills", "pi"], &["agents_skills", "pi"]);
    let mut skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    skill.source_type = "local".into();
    skill.source_ref = Some(f.at(".agents").to_string_lossy().into_owned());
    f.store.upsert_skill(&skill).unwrap();
    let synced = [("agents_skills", "synced".to_string())];
    assert_eq!(told(&f.sync(&["pi"])), synced);

    remove_entry(&f.at(AGENTS));
    fs::create_dir_all(f.at(AGENTS).join(".git")).unwrap();
    fs::copy(f.central().join("SKILL.md"), f.at(AGENTS).join("SKILL.md")).unwrap();
    let before = f.rows();

    let outcomes = f.sync(&["pi"]);

    assert!(
        matches!(
            &outcomes[0].status,
            BatchTargetStatus::Failed {
                error: CommandError::DestinationRefused {
                    reason: DestinationRefusal::LocalSource,
                    ..
                }
            }
        ),
        "{outcomes:?}"
    );
    assert!(f.at(AGENTS).join(".git").is_dir());
    assert_eq!(f.rows(), before);
}

/// Where a source is cannot always be told (one recorded by a relative path, by an
/// older version). A deploy to a shared folder is refused then, as the redeploy's move
/// there is: the source may be that place. A harness's own folder is not asked about.
#[test]
fn a_source_that_cannot_be_placed_refuses_only_a_deploy_to_a_shared_folder() {
    for deployed in [&["pi"][..], &[]] {
        let f = unmoved(&["antigravity", "claude_code", "pi"], deployed);
        let mut other = f.store.get_skill_by_id("alpha").unwrap().unwrap();
        other.id = "beta".into();
        other.name = "beta".into();
        other.source_type = "local".into();
        other.source_ref = Some("no/such/folder/beta".into());
        other.central_path = f.paths.central_dir.join("beta").to_string_lossy().into();
        f.store.upsert_skill(&other).unwrap();
        let before = f.rows();

        let outcomes = f.sync(&["antigravity", "claude_code", "pi"]);

        for outcome in &outcomes {
            let refused = matches!(
                &outcome.status,
                BatchTargetStatus::Failed {
                    error: CommandError::DestinationRefused {
                        reason: DestinationRefusal::UseUnknown,
                        relative_source_of: Some(skill),
                        ..
                    },
                } if skill == "beta"
            );
            assert_eq!(refused, outcome.tool_key != "antigravity", "{outcome:?}");
        }
        assert_eq!(outcomes.len(), 3);
        assert!(!f.present(AGENTS) && !f.present(CLAUDE));
        assert!(before.iter().all(|row| f.rows().contains(row)));
        assert_eq!(
            f.rows().len(),
            before.len() + 1,
            "only Antigravity's is new"
        );
    }
}

/// The skill's own source, a folder of the operator's with a history of its own, at the
/// skill's `place` in a shared folder; `aliased`, through a link of the operator's that
/// stands for that folder. Where it is recorded.
fn local_source_at(f: &Fixture, place: &str, aliased: bool) -> PathBuf {
    let source = if aliased {
        let mine = f._dir.path().join("mine");
        fs::create_dir_all(&mine).unwrap();
        let skills = f.at(place).parent().unwrap().to_path_buf();
        if skills.is_dir() {
            fs::remove_dir(&skills).unwrap();
        }
        fs::create_dir_all(skills.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&mine, &skills).unwrap();
        mine.join("alpha")
    } else {
        f.at(place)
    };
    fs::create_dir_all(source.join(".git")).unwrap();
    fs::write(source.join(".git").join("HEAD"), "history").unwrap();
    fs::copy(f.central().join("SKILL.md"), source.join("SKILL.md")).unwrap();
    let mut skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    skill.source_type = "local".into();
    skill.source_ref = Some(source.to_string_lossy().into_owned());
    f.store.upsert_skill(&skill).unwrap();
    source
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
