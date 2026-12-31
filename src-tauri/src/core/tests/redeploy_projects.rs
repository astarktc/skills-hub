//! Tests for `core::redeploy`'s project leg (round 20 ticket 11): the same move,
//! journal, removal and answer rules over project assignments, and the stored
//! harness keys a run rewrites. What the rules are is `redeploy`'s own tests';
//! these pin what a project adds: where a row's old place comes from, whose
//! table and folder a move is in, and a project folder that is missing.
//!
//! The corrections are the shipped ones (Kilo, Xum, Goose, OpenHands; the
//! retired Clawdbot and MoltBot). Every case runs in the global fixture's temp
//! home, with its projects beside the home and outside the central repo.

#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::fs;
use std::path::{Path, PathBuf};

use super::tests::{copy_of, fixture, only_move, present, Fixture, NOW};
use crate::core::content_identity::{self, Source};
use crate::core::errors::CommandError;
use crate::core::global_sync::OverrideDecision;
use crate::core::placement::PlacementSettings;
use crate::core::project_sync::{ProjectSkipReason, ProjectSkipped};
use crate::core::redeploy::{
    finish_journal, redeploy_unlocked, take_finished_journal, test_seams, EditedCopyDecision,
    JournalStatus, RedeployAnswer, RedeployCause, RedeployCounts, RedeployKept, RedeployLeftReason,
    RedeployPreview, RedeployReport, RedeploySkip, RedeployStatus, RekeyedHarness,
};
use crate::core::skill_store::{
    ProjectRecord, ProjectSkillAssignmentRecord, ProjectToolRecord, SkillTargetRecord,
};
use crate::core::sync_status::{SyncMode, SyncStatus};

/// The project `id`, its folder there.
fn project(f: &Fixture, id: &str) -> PathBuf {
    let root = f.home().with_file_name(id);
    fs::create_dir_all(&root).unwrap();
    f.store
        .register_project(&ProjectRecord {
            id: id.to_string(),
            path: root.to_string_lossy().into_owned(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
    root
}

fn under(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(rel.split('/'));
    path
}

/// Seed `alpha`'s assignment `<project>-<tool>` recorded at `rel`, on disk
/// nothing. `claim`: it deployed the Library's current content there.
fn seed(f: &Fixture, id: &str, tool: &str, rel: &str, status: SyncStatus, claim: bool) -> PathBuf {
    let root = PathBuf::from(f.store.get_project_by_id(id).unwrap().unwrap().path);
    let place = under(&root, rel);
    f.store
        .add_project_skill_assignment(&ProjectSkillAssignmentRecord {
            id: format!("{id}-{tool}"),
            project_id: id.to_string(),
            skill_id: "alpha".to_string(),
            skill_name: place.file_name().unwrap().to_string_lossy().into_owned(),
            tool: tool.to_string(),
            mode: SyncMode::Copy,
            status,
            last_error: None,
            synced_at: claim.then_some(1),
            content_hash: claim
                .then(|| content_identity::read(Source::Directory(&f.central)))
                .flatten(),
            created_at: 1,
            target_path: Some(place.to_string_lossy().into_owned()),
        })
        .unwrap();
    place
}

/// A live copy of ours at `rel`, recorded by the row of `tool`.
fn deployed(f: &Fixture, id: &str, tool: &str, rel: &str) -> PathBuf {
    let place = seed(f, id, tool, rel, SyncStatus::Synced, true);
    copy_of(&f.central, &place);
    place
}

fn add_tools(f: &Fixture, id: &str, tools: &[&str]) {
    for tool in tools {
        f.store
            .add_project_tool(&ProjectToolRecord {
                id: format!("{id}-{tool}"),
                project_id: id.to_string(),
                tool: tool.to_string(),
            })
            .unwrap();
    }
}

fn tools(f: &Fixture, id: &str) -> Vec<String> {
    let tools = f.store.list_project_tools(id).unwrap();
    tools.into_iter().map(|tool| tool.tool).collect()
}

/// Every assignment of `id` as `(row id, tool, place, status)`.
fn rows(f: &Fixture, id: &str) -> Vec<(String, String, PathBuf, SyncStatus)> {
    let mut rows: Vec<_> = f
        .store
        .list_project_skill_assignments(id)
        .unwrap()
        .into_iter()
        .map(|row| {
            let place = PathBuf::from(row.target_path.unwrap());
            (row.id, row.tool, place, row.status)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

fn skipped_missing(report: &RedeployReport) -> Vec<&str> {
    report
        .skipped_projects
        .iter()
        .map(|ProjectSkipped { project_id, reason }| {
            assert_eq!(*reason, ProjectSkipReason::FolderMissing);
            project_id.as_str()
        })
        .collect()
}

fn foreign_at(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("SKILL.md"), "someone else's").unwrap();
}

fn is_foreign(path: &Path) -> bool {
    fs::read_to_string(path.join("SKILL.md")).is_ok_and(|text| text == "someone else's")
}

// ---------------------------------------------------------------------------
// The move
// ---------------------------------------------------------------------------

/// Kilo's project Deployment moves from the place its row recorded to Kilo's
/// project folder now, in the run that moves its global one: one report, each
/// move naming its scope. The row keeps its identity and its name, though the
/// skill was renamed since. The old copy goes, its folder stays, and a second
/// run finds nothing.
#[test]
fn a_project_deployment_moves_with_the_global_ones() {
    let f = fixture(&["kilo_code"]);
    let root = project(&f, "p1");
    let global = f.copy_row("kilo_code", ".kilocode/skills/alpha");
    let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/before-the-rename");
    let once = RedeployCounts {
        correction: 1,
        migration: 0,
    };
    let preview = f.preview();
    assert_eq!((&preview.global, &preview.projects), (&once, &once));
    assert_eq!(preview.harnesses, vec!["kilo_code"]);

    let report = f.run(&[]);

    let scopes: Vec<_> = report
        .moves
        .iter()
        .map(|moved| (moved.project_id.as_deref(), &moved.status))
        .collect();
    assert!(
        matches!(
            scopes[..],
            [
                (None, RedeployStatus::Moved),
                (Some("p1"), RedeployStatus::Moved)
            ]
        ),
        "{report:#?}"
    );
    let new = under(&root, ".kilo/skills/before-the-rename");
    assert!(new.join("a.txt").is_file());
    assert!(!present(&old) && !present(&global), "ours, and removed");
    assert!(root.join(".kilocode/skills").is_dir(), "the folder stays");
    let row = f
        .store
        .get_project_skill_assignment("p1", "alpha", "kilo_code")
        .unwrap()
        .unwrap();
    assert_eq!(row.id, "p1-kilo_code");
    assert_eq!(row.target_path.map(PathBuf::from), Some(new));
    assert_eq!((row.status, row.synced_at), (SyncStatus::Synced, Some(NOW)));
    assert!(f.store.list_redeploy_journal().unwrap().is_empty());
    assert_eq!(f.preview(), RedeployPreview::default());
    assert!(f.run(&[]).moves.is_empty(), "a second run is a no-op");
}

/// The premise of the rule below: a project's harnesses are the operator's
/// configuration, so an assignment deploys, and re-syncs, whether or not its
/// harness is on this machine.
#[test]
fn a_project_deploys_for_a_harness_that_is_not_detected() {
    let f = fixture(&[]);
    let root = project(&f, "p1");
    add_tools(&f, "p1", &["kilo_code"]);
    let central = f.central_dir();
    let place = under(&root, ".kilo/skills/alpha");

    let assigned = crate::core::project_sync::assign_skill_to_project_tools(
        &f.store, &central, "p1", "alpha", NOW,
    )
    .unwrap();
    assert_eq!(assigned.synced(), 1, "{assigned}");
    assert!(place.join("SKILL.md").is_file());

    let resynced =
        crate::core::project_sync::resync_project(&f.store, &central, "p1", NOW).unwrap();
    assert_eq!(resynced.synced(), 1, "{resynced}");
}

/// So its Deployments move whether or not it is detected: left behind, they
/// would stay in the old folder while new ones go to the current one, and
/// nothing would ever offer the move. A corrected dir and a group join, a
/// disabled row and the harness entry alike, under the same evidence: the copy
/// that is ours goes, an edited one is asked about. The same harness's global
/// row is not planned: globally Skills Hub deploys only to a detected one.
#[test]
fn a_project_deployment_moves_whether_or_not_its_harness_is_detected() {
    let f = fixture(&[]);
    let root = project(&f, "p1");
    add_tools(&f, "p1", &["mux", "goose", "openhands"]);
    let global = f.copy_row("mux", ".mux/skills/alpha");
    let old = deployed(&f, "p1", "mux", ".mux/skills/alpha");
    let edited = deployed(&f, "p1", "goose", ".goose/skills/alpha");
    fs::write(edited.join("local.txt"), "mine").unwrap();
    seed(
        &f,
        "p1",
        "openhands",
        ".openhands/skills/alpha",
        SyncStatus::Disabled,
        false,
    );
    let preview = f.preview();
    assert_eq!(
        (preview.global.correction, preview.projects.correction),
        (0, 2)
    );

    let report = f.run(&[]);

    let mut scopes: Vec<_> = report
        .moves
        .iter()
        .map(|moved| (moved.project_id.as_deref(), moved.folder_key.as_str()))
        .collect();
    scopes.sort();
    assert_eq!(
        scopes,
        vec![(Some("p1"), "agents_skills"), (Some("p1"), "mux")]
    );
    assert!(!present(&old), "ours, and removed");
    assert!(
        edited.join("local.txt").is_file(),
        "edited, and asked about"
    );
    assert_eq!(report.edited_copies.len(), 1);
    assert_eq!(
        rows(&f, "p1"),
        vec![
            (
                "p1-goose".into(),
                "agents_skills".into(),
                under(&root, ".agents/skills/alpha"),
                SyncStatus::Synced
            ),
            (
                "p1-mux".into(),
                "mux".into(),
                under(&root, ".xum/skills/alpha"),
                SyncStatus::Synced
            ),
        ]
    );
    assert_eq!(tools(&f, "p1"), vec!["mux", "agents_skills"]);
    assert!(global.join("SKILL.md").is_file());
    assert_eq!(
        PathBuf::from(&f.row("mux").unwrap().target_path),
        global,
        "the global row stays as recorded"
    );
}

/// A disabled row is pointed at the new folder with nothing written, so that
/// Enable deploys it there.
#[test]
fn a_disabled_project_row_is_re_recorded_with_nothing_written() {
    let f = fixture(&["mux"]);
    let root = project(&f, "p1");
    seed(
        &f,
        "p1",
        "mux",
        ".mux/skills/alpha",
        SyncStatus::Disabled,
        false,
    );

    let report = f.run(&[]);

    assert!(matches!(
        only_move(&report).status,
        RedeployStatus::Skipped {
            reason: RedeploySkip::Disabled
        }
    ));
    let new = under(&root, ".xum/skills/alpha");
    assert!(!present(&new));
    assert_eq!(
        rows(&f, "p1"),
        vec![("p1-mux".into(), "mux".into(), new, SyncStatus::Disabled)]
    );
}

// ---------------------------------------------------------------------------
// Keys: a harness absorbed into the group, a retired one (Q6, Q12, Q24)
// ---------------------------------------------------------------------------

/// Goose and OpenHands joined the AGENTS group: their rows collapse into the
/// group folder's one row, live because Goose had the skill live, and
/// OpenHands' disable, which no longer holds, is reported. The project's
/// harness entries follow their rows and merge into the group's.
#[test]
fn harnesses_absorbed_into_the_group_collapse_into_its_row_and_entry() {
    let f = fixture(&["goose", "openhands"]);
    let root = project(&f, "p1");
    add_tools(&f, "p1", &["goose", "agents_skills", "openhands", "trae"]);
    let old = deployed(&f, "p1", "goose", ".goose/skills/alpha");
    seed(
        &f,
        "p1",
        "openhands",
        ".openhands/skills/alpha",
        SyncStatus::Disabled,
        false,
    );

    let report = f.run(&[]);

    let moved = only_move(&report);
    assert!(matches!(moved.status, RedeployStatus::Moved), "{moved:#?}");
    assert_eq!(moved.folder_key, "agents_skills");
    let new = under(&root, ".agents/skills/alpha");
    assert!(new.join("SKILL.md").is_file() && !present(&old));
    assert_eq!(
        rows(&f, "p1"),
        vec![(
            "p1-goose".into(),
            "agents_skills".into(),
            new,
            SyncStatus::Synced
        )]
    );
    let lost: Vec<_> = report
        .lost_disables
        .iter()
        .map(|lost| (lost.project_id.as_deref(), lost.tool.as_str()))
        .collect();
    assert_eq!(lost, vec![(Some("p1"), "openhands")]);
    assert_eq!(tools(&f, "p1"), vec!["agents_skills", "trae"]);
    let rekeyed = |from: &str| RekeyedHarness {
        project_id: Some("p1".into()),
        from: from.into(),
        to: "agents_skills".into(),
    };
    assert_eq!(report.rekeyed, vec![rekeyed("goose"), rekeyed("openhands")]);
}

/// A harness entry is re-keyed only once no row carries its key: a kept move
/// leaves Goose's row where it is, and dropping Goose must still reach it. An
/// entry with no row left is work of its own, or nothing would ever offer it.
#[test]
fn a_harness_entry_follows_its_last_row() {
    let f = fixture(&["goose"]);
    let root = project(&f, "p1");
    add_tools(&f, "p1", &["goose"]);
    deployed(&f, "p1", "goose", ".goose/skills/alpha");
    foreign_at(&under(&root, ".agents/skills/alpha"));

    let report = f.run(&[]);
    assert!(report.rekeyed.is_empty(), "{report:#?}");
    assert_eq!(tools(&f, "p1"), vec!["goose"]);

    f.store
        .remove_project_skill_assignment("p1", "alpha", "goose")
        .unwrap();
    let preview = f.preview();
    assert_eq!(
        preview.projects,
        RedeployCounts {
            correction: 0,
            migration: 1
        }
    );
    assert_eq!(preview.harnesses, vec!["goose"]);
    let report = f.run(&[]);
    assert!(report.moves.is_empty());
    assert_eq!(report.rekeyed.len(), 1);
    assert_eq!(tools(&f, "p1"), vec!["agents_skills"]);
    assert_eq!(f.preview(), RedeployPreview::default());
}

/// Everything stored for Clawdbot and MoltBot becomes OpenClaw's (Q6), in both
/// scopes: rows move into OpenClaw's folder and merge into its row there, the
/// saved selection and the project's harnesses are re-keyed.
#[test]
fn retired_keys_become_openclaw_in_both_scopes() {
    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    add_tools(&f, "p1", &["clawdbot", "openclaw"]);
    crate::core::settings::overwrite_folder_selection(&f.store, r#"["moltbot","claude_code"]"#);
    let clawdbot = f.copy_row("clawdbot", ".clawdbot/skills/alpha");
    f.seed(
        "moltbot",
        &f.at(".moltbot/skills/alpha"),
        SyncMode::Copy,
        SyncStatus::Disabled,
        false,
    );
    let ours = f.copy_row("openclaw", ".openclaw/skills/alpha");
    let in_project = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");

    let report = f.run(&[]);

    assert_eq!(report.moves.len(), 2, "{report:#?}");
    assert!(!present(&clawdbot) && !present(&in_project));
    assert!(ours.join("SKILL.md").is_file());
    let global: Vec<_> = f.rows().into_iter().map(|row| (row.id, row.tool)).collect();
    assert_eq!(global, vec![("row-openclaw".into(), "openclaw".into())]);
    assert_eq!(report.lost_disables.len(), 1, "MoltBot's disable");
    assert_eq!(report.lost_disables[0].tool, "moltbot");
    let new = under(&root, "skills/alpha");
    assert!(new.join("SKILL.md").is_file());
    assert_eq!(
        rows(&f, "p1"),
        vec![(
            "p1-clawdbot".into(),
            "openclaw".into(),
            new,
            SyncStatus::Synced
        )]
    );
    assert_eq!(tools(&f, "p1"), vec!["openclaw"]);
    assert_eq!(
        report.rekeyed,
        vec![
            RekeyedHarness {
                project_id: None,
                from: "moltbot".into(),
                to: "openclaw".into()
            },
            RekeyedHarness {
                project_id: Some("p1".into()),
                from: "clawdbot".into(),
                to: "openclaw".into()
            },
        ]
    );
    assert_eq!(
        crate::core::settings::effective_global_tool_targets(&f.store, &f.roots).unwrap(),
        vec!["openclaw", "claude_code"]
    );
    assert!(f.run(&[]).rekeyed.is_empty());
}

/// With only the old install on the machine (`~/.clawdbot`), its **global**
/// Deployments still serve it: OpenClaw is not detected, and they stay. A
/// project's do not ask what is installed: they become OpenClaw's and move to
/// its project folder.
#[test]
fn a_retired_harness_installed_alone_keeps_only_its_global_deployments() {
    let f = fixture(&[]);
    let root = project(&f, "p1");
    add_tools(&f, "p1", &["clawdbot"]);
    fs::create_dir_all(f.at(".clawdbot/state")).unwrap();
    let global = f.copy_row("clawdbot", ".clawdbot/skills/alpha");
    let in_project = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");

    let report = f.run(&[]);

    assert_eq!(only_move(&report).project_id.as_deref(), Some("p1"));
    assert!(present(&global));
    assert_eq!(f.rows()[0].tool, "clawdbot");
    assert!(!present(&in_project));
    let new = under(&root, "skills/alpha");
    assert!(new.join("SKILL.md").is_file());
    assert_eq!(
        rows(&f, "p1"),
        vec![(
            "p1-clawdbot".into(),
            "openclaw".into(),
            new,
            SyncStatus::Synced
        )]
    );
    assert_eq!(tools(&f, "p1"), vec!["openclaw"]);
    assert_eq!(f.preview(), RedeployPreview::default());
}

/// Trae and Trae CN's rows record one link in the folder they share. The run
/// makes them that folder's one row, so dropping Trae CN afterwards takes
/// nothing from Trae (carried over from the ticket 09 review, N1: the shared
/// artifact used to go, and Trae's row read missing until a re-sync).
#[test]
fn rows_sharing_a_project_folder_become_one_before_either_harness_is_dropped() {
    let f = fixture(&["trae", "trae_cn"]);
    project(&f, "p1");
    add_tools(&f, "p1", &["trae", "trae_cn"]);
    let place = deployed(&f, "p1", "trae", ".trae/skills/alpha");
    seed(
        &f,
        "p1",
        "trae_cn",
        ".trae/skills/alpha",
        SyncStatus::Synced,
        true,
    );

    let report = f.run(&[]);
    assert_eq!(only_move(&report).cause, RedeployCause::Migration);
    assert!(matches!(
        only_move(&report).status,
        RedeployStatus::Unchanged
    ));
    assert_eq!(
        tools(&f, "p1"),
        vec!["trae", "trae_cn"],
        "both still listed"
    );

    crate::core::project_ops::configure_project_tools(
        &f.store,
        &f.central_dir(),
        "p1",
        &["trae".to_string()],
        None,
    )
    .unwrap();
    assert!(place.join("SKILL.md").is_file());
    assert_eq!(
        rows(&f, "p1"),
        vec![("p1-trae".into(), "trae".into(), place, SyncStatus::Synced)]
    );
}

// ---------------------------------------------------------------------------
// A project whose folder is missing
// ---------------------------------------------------------------------------

/// A missing project is one report entry, whatever it holds: its rows and its
/// owed removal stay exactly as recorded, its folder is never recreated, the
/// other project moves, and nothing of it is offered while a run could not do
/// it. Once the folder is back it moves.
#[test]
fn a_missing_project_folder_is_skipped_once_and_moves_when_it_is_back() {
    let f = fixture(&["kilo_code", "mux", "goose"]);
    let gone = project(&f, "gone");
    let here = project(&f, "here");
    let owed = deployed(&f, "gone", "goose", ".goose/skills/alpha");
    interrupt(&f, test_seams::crash_after_switch);
    assert_eq!(f.store.list_redeploy_journal().unwrap().len(), 1);
    deployed(&f, "gone", "kilo_code", ".kilocode/skills/alpha");
    deployed(&f, "gone", "mux", ".mux/skills/alpha");
    deployed(&f, "here", "kilo_code", ".kilocode/skills/alpha");
    let away = gone.with_file_name("moved-away");
    fs::rename(&gone, &away).unwrap();
    let before = (rows(&f, "gone"), f.store.list_redeploy_journal().unwrap());

    let preview = f.preview();
    assert_eq!((preview.projects.correction, preview.journal), (1, 0));
    assert!(
        finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
            .unwrap()
            .is_none(),
        "nothing a launch could settle"
    );
    let report = f.run(&[]);

    assert_eq!(skipped_missing(&report), vec!["gone"]);
    assert_eq!(only_move(&report).project_id.as_deref(), Some("here"));
    assert!(report.journal.is_empty() && report.left_behind.is_empty());
    assert!(under(&here, ".kilo/skills/alpha").is_dir());
    assert!(!present(&gone), "never recreated");
    assert_eq!(
        (rows(&f, "gone"), f.store.list_redeploy_journal().unwrap()),
        before
    );

    fs::rename(&away, &gone).unwrap();
    let report = f.run(&[]);
    assert!(report.skipped_projects.is_empty());
    assert_eq!(report.moves.len(), 2, "{report:#?}");
    assert_eq!(report.journal[0].status, JournalStatus::Finished);
    assert!(!present(&owed));
    assert_eq!(f.preview(), RedeployPreview::default());
}

/// A project folder that vanishes while its move writes is not recreated: the
/// move fails, the row still records the old place, and nothing is journaled.
#[test]
fn a_project_folder_that_vanishes_mid_move_is_never_recreated() {
    let f = fixture(&["kilo_code"]);
    let root = project(&f, "p1");
    deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
    let away = root.with_file_name("moved-away");
    let _hook = crate::core::sync_engine::test_hooks::before_bounded_mkdir_scoped({
        let (root, away) = (root.clone(), away.clone());
        let mut fired = false;
        move |_level| {
            if !fired {
                fired = true;
                fs::rename(&root, &away).unwrap();
            }
        }
    });

    let report = f.run(&[]);

    assert!(
        matches!(
            &only_move(&report).status,
            RedeployStatus::Failed {
                error: CommandError::InvalidPath { path, .. }
            } if Path::new(path) == root
        ),
        "{report:#?}"
    );
    assert!(!present(&root));
    assert!(away.join(".kilocode/skills/alpha/SKILL.md").is_file());
    let row = &rows(&f, "p1")[0];
    assert_eq!(row.2, under(&root, ".kilocode/skills/alpha"));
    assert!(f.store.list_redeploy_journal().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// The ask
// ---------------------------------------------------------------------------

fn occupied(
    project_id: Option<&str>,
    row_ids: &[&str],
    path: &Path,
    decision: OverrideDecision,
) -> RedeployAnswer {
    RedeployAnswer::Occupied {
        project_id: project_id.map(str::to_string),
        skill_id: "alpha".into(),
        folder_key: "kilo_code".into(),
        row_ids: row_ids.iter().map(|id| id.to_string()).collect(),
        path: path.to_string_lossy().into_owned(),
        decision,
    }
}

/// A folder in a project move's way is asked about. An answer is about exactly
/// one move: one naming another scope, a row recreated since, or another place
/// is refused with nothing touched. Keep means what it means in the redeploy,
/// not in a project sync: the row is not disabled, the old Deployment keeps
/// serving and the move stays pending. Overwrite moves it.
#[cfg(unix)]
#[test]
fn a_project_moves_answer_names_its_scope_rows_and_place() {
    let f = fixture(&["kilo_code"]);
    let root = project(&f, "p1");
    let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
    let new = under(&root, ".kilo/skills/alpha");
    foreign_at(&new);
    let before = rows(&f, "p1");
    let ids = ["p1-kilo_code"];

    let asked = f.run(&[]);
    assert!(
        matches!(
            &only_move(&asked).status,
            RedeployStatus::Failed { error: CommandError::TargetExists { path, .. } }
                if Path::new(path) == new
        ),
        "{asked:#?}"
    );

    use OverrideDecision::{Keep, Overwrite};
    let elsewhere = under(&root, ".kilo/skills/beta");
    for (case, stale) in [
        ("another scope", occupied(None, &ids, &new, Overwrite)),
        (
            "another project",
            occupied(Some("p2"), &ids, &new, Overwrite),
        ),
        (
            "a row recreated since",
            occupied(Some("p1"), &["p1-was"], &new, Overwrite),
        ),
        (
            "another place",
            occupied(Some("p1"), &ids, &elsewhere, Overwrite),
        ),
    ] {
        let report = f.run(&[stale]);
        let refused = report.refused_answers.len()
            + usize::from(matches!(
                &only_move(&report).status,
                RedeployStatus::Failed {
                    error: CommandError::NotFound { .. }
                }
            ));
        assert_eq!(refused, 1, "{case}: {report:#?}");
        assert!(is_foreign(&new) && present(&old), "{case}");
        assert_eq!(rows(&f, "p1"), before, "{case}");
    }

    let kept = f.run(&[occupied(Some("p1"), &ids, &new, Keep)]);
    assert!(matches!(
        only_move(&kept).status,
        RedeployStatus::Kept {
            reason: RedeployKept::Declined
        }
    ));
    assert!(is_foreign(&new) && present(&old));
    assert_eq!(rows(&f, "p1"), before, "not disabled");
    assert_eq!(f.preview().projects.correction, 1, "still pending");

    let moved = f.run(&[occupied(Some("p1"), &ids, &new, Overwrite)]);
    assert!(matches!(only_move(&moved).status, RedeployStatus::Moved));
    assert!(only_move(&moved).overwritten);
    assert!(new.join("a.txt").is_file() && !present(&old));
    let left: Vec<_> = fs::read_dir(new.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, vec!["alpha"], "no staged leftover in the project");
}

/// An edited project copy never holds the move and is asked about, answered
/// with the token issued for it: a missing token does nothing, Delete removes
/// it, Leave disowns it. Which harnesses read Kilo's old project folder is not
/// known, so none is named.
#[test]
fn an_edited_project_copy_is_asked_about_and_answered_by_its_token() {
    for decision in [EditedCopyDecision::Delete, EditedCopyDecision::Leave] {
        let f = fixture(&["kilo_code"]);
        let root = project(&f, "p1");
        let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
        fs::write(old.join("local.txt"), "mine").unwrap();

        let asked = f.run(&[]);
        assert!(matches!(
            only_move(&asked).status,
            RedeployStatus::LeftOld { edited: true }
        ));
        assert!(under(&root, ".kilo/skills/alpha").is_dir());
        let copy = &asked.edited_copies[0];
        assert_eq!(copy.project_id.as_deref(), Some("p1"));
        assert!(copy.readers.is_empty(), "{copy:?}");
        let answer = |identity: Option<String>| RedeployAnswer::EditedCopy {
            entry_id: copy.entry_id.clone(),
            path: copy.path.clone(),
            identity,
            decision,
        };

        let refused = f.run(&[answer(None)]);
        assert_eq!(refused.refused_answers.len(), 1);
        assert!(old.join("local.txt").is_file());

        let token = refused.edited_copies[0].identity.clone();
        let settled = f.run(&[answer(token)]);
        assert!(settled.refused_answers.is_empty(), "{settled:#?}");
        match decision {
            EditedCopyDecision::Delete => assert!(!present(&old)),
            EditedCopyDecision::Leave => {
                assert!(old.join("local.txt").is_file());
                let left = &settled.left_behind[0];
                assert_eq!(left.reason, RedeployLeftReason::Edited);
                assert_eq!(left.project_id.as_deref(), Some("p1"));
            }
        }
        assert_eq!(f.preview(), RedeployPreview::default());
    }
}

// ---------------------------------------------------------------------------
// What keeps an old copy, and the journal
// ---------------------------------------------------------------------------

/// An old project copy another live row records stays as that row's
/// Deployment and is named by it, whichever table that row is in: here a
/// project registered at the home folder, and a global row of another skill
/// that records the same folder and is not moving out of it.
#[test]
fn an_old_project_copy_another_live_row_records_is_kept() {
    let f = fixture(&["kilo_code"]);
    f.store
        .register_project(&ProjectRecord {
            id: "home".to_string(),
            path: f.home().to_string_lossy().into_owned(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
    let shared = deployed(&f, "home", "kilo_code", ".kilocode/skills/alpha");
    // Another skill's row records it: not among this move's rows.
    let mut beta = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    beta.id = "beta".into();
    beta.name = "beta".into();
    beta.central_path = f
        .central
        .with_file_name("beta")
        .to_string_lossy()
        .into_owned();
    f.store.upsert_skill(&beta).unwrap();
    f.store
        .upsert_skill_target(&SkillTargetRecord {
            id: "row-beta".to_string(),
            skill_id: "beta".to_string(),
            tool: "claude_code".to_string(),
            target_path: shared.to_string_lossy().into_owned(),
            mode: SyncMode::Copy,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: None,
        })
        .unwrap();

    let report = f.run(&[]);

    assert!(shared.join("SKILL.md").is_file());
    let kept: Vec<_> = report
        .left_behind
        .iter()
        .map(|left| (left.reason, left.in_use_by.clone()))
        .collect();
    assert_eq!(
        kept,
        vec![(
            RedeployLeftReason::InUse,
            Some(vec!["claude_code".to_string()])
        )]
    );
    assert!(f.home().join(".kilo/skills/alpha").is_dir(), "it moved");
}

/// Two moving rows that record one folder keep it for neither: the project at
/// the home folder and the global row both leave `~/.kilocode/skills/alpha`,
/// and the run that moves both removes it.
#[test]
fn an_old_copy_both_scopes_leave_is_removed_by_the_last_of_them() {
    let f = fixture(&["kilo_code"]);
    let shared = f.copy_row("kilo_code", ".kilocode/skills/alpha");
    f.store
        .register_project(&ProjectRecord {
            id: "home".to_string(),
            path: f.home().to_string_lossy().into_owned(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
    seed(
        &f,
        "home",
        "kilo_code",
        ".kilocode/skills/alpha",
        SyncStatus::Synced,
        true,
    );

    let report = f.run(&[]);

    assert_eq!(report.moves.len(), 2, "{report:#?}");
    assert!(!present(&shared));
    assert!(report.left_behind.is_empty(), "{report:#?}");
    assert!(f.home().join(".kilo/skills/alpha").is_dir());
}

fn interrupt(f: &Fixture, arm: fn()) {
    arm();
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        redeploy_unlocked(
            &f.store,
            &f.roots,
            &f.central_dir(),
            &PlacementSettings::default(),
            &[],
            NOW,
            |_| {},
        )
    }))
    .is_err();
    assert!(crashed, "interrupted");
}

/// A crash between a project row's switch and the removal is finished at
/// startup from the entry, which names its project, even when the project's
/// folder was moved and its path updated in between.
#[test]
fn an_interrupted_project_move_is_finished_at_startup() {
    for relocated in [false, true] {
        let f = fixture(&["kilo_code"]);
        let mut root = project(&f, "p1");
        deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
        interrupt(&f, test_seams::crash_after_switch);
        let journal = f.store.list_redeploy_journal().unwrap();
        assert_eq!(journal[0].project_id.as_deref(), Some("p1"));
        if relocated {
            let moved = root.with_file_name("p1-moved");
            fs::rename(&root, &moved).unwrap();
            f.store
                .update_project_path("p1", &moved.to_string_lossy(), 2)
                .unwrap();
            root = moved;
        }
        assert!(present(&under(&root, ".kilocode/skills/alpha")));

        let report = finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
            .unwrap()
            .expect("settled");

        assert_eq!(report.journal[0].status, JournalStatus::Finished);
        assert_eq!(report.journal[0].project_id.as_deref(), Some("p1"));
        assert!(!present(&under(&root, ".kilocode/skills/alpha")));
        assert!(under(&root, ".kilo/skills/alpha/SKILL.md").is_file());
        assert!(f.store.list_redeploy_journal().unwrap().is_empty());
        assert!(take_finished_journal(&f.store).unwrap().is_some());
    }
}

/// An entry acts only while its row and both identities still match: another
/// folder at the old place is left alone, and a new place that no longer serves
/// the skill keeps the old copy, which may be all that does.
#[test]
fn a_project_entry_that_no_longer_matches_touches_nothing() {
    for lost in ["old", "new"] {
        let f = fixture(&["kilo_code"]);
        let root = project(&f, "p1");
        let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
        interrupt(&f, test_seams::crash_after_switch);
        let changed = match lost {
            "old" => old.clone(),
            _ => under(&root, ".kilo/skills/alpha"),
        };
        fs::rename(&changed, changed.with_file_name("aside")).unwrap();
        foreign_at(&changed);

        let report = finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
            .unwrap()
            .expect("settled");

        assert!(present(&old) && is_foreign(&changed), "{lost}");
        let (status, owed) = match lost {
            "old" => (JournalStatus::LeftBehind, 0),
            _ => (JournalStatus::Unfinished, 1),
        };
        assert_eq!(report.journal[0].status, status, "{lost}");
        assert_eq!(f.store.list_redeploy_journal().unwrap().len(), owed);
    }
}

/// Taking the skill out of the project ends what its journal entry owed: the
/// edited copy waiting there is reported and left, never asked about for ever.
#[test]
fn an_entry_whose_project_deployment_was_removed_owes_nothing() {
    for removed in ["the assignment", "the project"] {
        let f = fixture(&["kilo_code"]);
        project(&f, "p1");
        let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
        fs::write(old.join("local.txt"), "mine").unwrap();
        f.run(&[]);
        assert_eq!(f.preview().journal, 1);
        let central = f.central_dir();
        if removed == "the project" {
            crate::core::project_ops::remove_project_and_artifacts(&f.store, &central, "p1")
                .unwrap();
        } else {
            crate::core::project_sync::unassign_skill_from_project(
                &f.store, &central, "p1", "alpha",
            )
            .unwrap();
        }

        let report = f.run(&[]);

        assert_eq!(report.left_behind.len(), 1, "{removed}: {report:#?}");
        assert_eq!(report.left_behind[0].reason, RedeployLeftReason::Stale);
        assert!(old.join("local.txt").is_file());
        assert_eq!(f.preview(), RedeployPreview::default());
    }
}

/// A report 1.3.6 recorded for the frontend, read by this version: it knew no
/// projects and re-keyed nothing, and is not dropped for it.
#[test]
fn a_report_recorded_by_an_earlier_version_is_still_handed_out() {
    let f = fixture(&[]);
    crate::core::settings::record_redeploy_report(
        &f.store,
        r#"{"moves":[],"journal":[{"entry_id":"e","skill_id":"alpha","skill_name":"alpha",
            "tool":"mux","path":"/h/.mux/skills/alpha","status":"finished"}],
            "left_behind":[],"edited_copies":[],"lost_disables":[],"refused_answers":[]}"#,
    )
    .unwrap();

    let report = take_finished_journal(&f.store).unwrap().expect("read");

    assert_eq!(report.journal[0].project_id, None);
    assert!(report.skipped_projects.is_empty() && report.rekeyed.is_empty());
}
