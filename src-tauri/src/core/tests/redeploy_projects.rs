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

#[cfg(unix)]
use super::tests::link;
use super::tests::{copy_of, fixture, occupied_answer, only_move, present, Fixture, NOW};
use crate::core::content_identity::{self, Source};
use crate::core::errors::{CommandError, DestinationRefusal};
use crate::core::global_sync::OverrideDecision;
use crate::core::placement::PlacementSettings;
use crate::core::project_sync::{ProjectSkipReason, ProjectSkipped};
use crate::core::redeploy::{
    finish_journal, pending_in_project, redeploy, redeploy_unlocked, take_finished_journal,
    test_seams, EditedCopyDecision, JournalStatus, RedeployAnswer, RedeployCause, RedeployCounts,
    RedeployKept, RedeployLeftReason, RedeployPreview, RedeployReport, RedeployRequest,
    RedeploySkip, RedeployStatus, RekeyWait, RekeyedHarness,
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

fn pending_places(
    store: &crate::core::skill_store::SkillStore,
    roots: &crate::core::environment::HostRoots,
    id: &str,
) -> anyhow::Result<std::collections::HashMap<(String, String), String>> {
    let installed = crate::core::tool_adapters::installed_set_in(roots);
    pending_in_project(store, &installed, id).map(|pending| pending.places)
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
        moves: 1,
        ..Default::default()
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
        &f.store,
        &central,
        &Default::default(),
        "p1",
        "alpha",
        NOW,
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
    assert_eq!((preview.global.moves, preview.projects.moves), (0, 2));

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
    assert_eq!(tools(&f, "p1"), vec!["agents_skills", "mux"]);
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
    assert_eq!(preview.projects, RedeployCounts::default());
    assert_eq!(preview.harness_entries, 1);
    assert_eq!(preview.record_harnesses, vec!["goose"]);
    let report = f.run(&[]);
    assert!(report.moves.is_empty());
    assert_eq!(report.rekeyed.len(), 1);
    assert_eq!(tools(&f, "p1"), vec!["agents_skills"]);
    assert_eq!(f.preview(), RedeployPreview::default());
}

/// A project configured for a harness that is no entry of the catalog any more
/// says so, and that harness can be dropped under its own key before anything
/// moved: its Deployment is removed where it is, and nothing of another's.
#[test]
fn a_harness_awaiting_its_rekey_can_be_dropped_under_its_own_key() {
    for (key, dir) in [
        ("goose", ".goose/skills/alpha"),
        ("moltbot", ".moltbot/skills/alpha"),
    ] {
        let f = fixture(&[]);
        project(&f, "p1");
        add_tools(&f, "p1", &[key, "claude_code"]);
        let old = deployed(&f, "p1", key, dir);
        let kept = deployed(&f, "p1", "claude_code", ".claude/skills/alpha");
        let installed = crate::core::tool_adapters::installed_set_in(&f.roots);
        let listed = pending_in_project(&f.store, &installed, "p1").unwrap();
        assert_eq!(listed.harnesses.keys().collect::<Vec<_>>(), vec![key]);

        crate::core::project_ops::configure_project_tools(
            &f.store,
            &f.central_dir(),
            "p1",
            &["claude_code".to_string()],
            None,
        )
        .unwrap();

        assert!(!present(&old), "{key}");
        assert!(present(&kept));
        assert_eq!(tools(&f, "p1"), vec!["claude_code"]);
        assert_eq!(f.preview(), RedeployPreview::default(), "{key}");
    }
}

/// What an entry's new key waits for is said as it is: a move a run makes, only
/// its record, the harness it became (no run touches it until that is here), or a
/// Disable that did not finish.
#[test]
fn an_awaiting_harness_says_what_its_new_key_waits_for() {
    let f = fixture(&[]);
    project(&f, "p1");
    add_tools(
        &f,
        "p1",
        &["goose", "openhands", "clawdbot", "moltbot", "pi"],
    );
    deployed(&f, "p1", "goose", ".goose/skills/alpha");
    deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    let waits = || {
        let installed = crate::core::tool_adapters::installed_set_in(&f.roots);
        let pending = pending_in_project(&f.store, &installed, "p1").unwrap();
        let mut waits: Vec<_> = pending
            .harnesses
            .into_iter()
            .map(|(key, rekey)| (key, rekey.to, rekey.waits))
            .collect();
        waits.sort_by(|a, b| a.0.cmp(&b.0));
        waits
    };
    let expected = |clawdbot, goose, moltbot, openhands| {
        vec![
            ("clawdbot".to_string(), "openclaw".to_string(), clawdbot),
            ("goose".to_string(), "agents_skills".to_string(), goose),
            ("moltbot".to_string(), "openclaw".to_string(), moltbot),
            (
                "openhands".to_string(),
                "agents_skills".to_string(),
                openhands,
            ),
        ]
    };
    use RekeyWait::{Disable, Move, Record, Successor};
    assert_eq!(waits(), expected(Successor, Move, Successor, Record));

    f.install("openclaw");
    assert_eq!(waits(), expected(Move, Move, Record, Record));

    f.store.set_skill_disabled_at("alpha", Some(1)).unwrap();
    assert_eq!(waits(), expected(Disable, Disable, Record, Record));
}

/// Two harnesses whose folder is one now, both still stored under their old
/// keys, and a skill assigned since, written in that folder. Dropping one of
/// them leaves the other served there: the new Deployment and its row stay, and
/// only the dropped one's own goes. Dropping the other too takes it.
#[test]
fn dropping_one_awaiting_harness_keeps_the_folder_another_uses() {
    for (dropped, kept, dir, entry) in [
        ("goose", "openhands", ".agents/skills", "agents_skills"),
        ("clawdbot", "moltbot", "skills", "openclaw"),
    ] {
        let f = fixture(&["openclaw"]);
        let root = project(&f, "p1");
        add_tools(&f, "p1", &[dropped, kept]);
        let own = deployed(&f, "p1", dropped, &format!(".{dropped}/skills/alpha"));
        let mut beta = f.store.get_skill_by_id("alpha").unwrap().unwrap();
        beta.id = "beta".into();
        beta.name = "beta".into();
        beta.central_path = f.central_dir().join("beta").to_string_lossy().into_owned();
        copy_of(&f.central, Path::new(&beta.central_path));
        f.store.upsert_skill(&beta).unwrap();
        crate::core::project_sync::assign_skill_to_project_tools(
            &f.store,
            &f.central_dir(),
            &Default::default(),
            "p1",
            "beta",
            NOW,
        )
        .unwrap();
        let new = under(&root, &format!("{dir}/beta"));
        assert!(new.join("SKILL.md").is_file(), "{dropped}: assigned");
        let configure = |tools: &[&str]| {
            let tools: Vec<String> = tools.iter().map(|tool| tool.to_string()).collect();
            crate::core::project_ops::configure_project_tools(
                &f.store,
                &f.central_dir(),
                "p1",
                &tools,
                None,
            )
            .unwrap()
        };
        let folder_rows = || {
            rows(&f, "p1")
                .into_iter()
                .filter(|(_, tool, _, _)| tool == entry)
                .count()
        };

        configure(&[kept]);

        assert!(new.join("SKILL.md").is_file(), "{dropped}: {kept} uses it");
        assert_eq!(folder_rows(), 1, "{dropped}");
        assert!(!present(&own), "{dropped}'s own goes");

        configure(&[]);
        assert!(!present(&new), "{kept}: nobody uses it any more");
        assert_eq!(folder_rows(), 0, "{kept}");
    }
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

/// With only the old install on the machine, everything stored for it waits, in
/// both scopes: OpenClaw is not detected, only the old install can be reading
/// those folders, and it knows nothing of OpenClaw's. Nothing is offered, moved
/// or re-keyed, and nothing of it reads as pending.
#[test]
fn a_retired_harness_waits_until_its_successor_is_detected() {
    for (key, dir) in [("clawdbot", ".clawdbot"), ("moltbot", ".moltbot")] {
        let f = fixture(&[]);
        project(&f, "p1");
        add_tools(&f, "p1", &[key]);
        // Configured, with nothing deployed under the key.
        project(&f, "p2");
        add_tools(&f, "p2", &[key]);
        let selection = format!(r#"["{key}","claude_code"]"#);
        crate::core::settings::overwrite_folder_selection(&f.store, &selection);
        fs::create_dir_all(f.at(dir).join("state")).unwrap();
        let global = f.copy_row(key, &format!("{dir}/skills/alpha"));
        let in_project = deployed(&f, "p1", key, &format!("{dir}/skills/alpha"));
        let before = rows(&f, "p1");

        assert_eq!(f.preview(), RedeployPreview::default(), "{key}");
        assert!(pending_places(&f.store, &f.roots, "p1").unwrap().is_empty());
        let report = f.run(&[]);

        assert!(
            report.moves.is_empty() && report.rekeyed.is_empty(),
            "{key}"
        );
        assert!(present(&global) && present(&in_project), "{key}");
        assert_eq!(f.rows()[0].tool, key);
        assert_eq!(rows(&f, "p1"), before);
        assert_eq!(
            (tools(&f, "p1"), tools(&f, "p2")),
            (vec![key.into()], vec![key.into()])
        );

        // Its successor arrives: all of it is offered and moves.
        f.install("openclaw");
        let preview = f.preview();
        assert_eq!((preview.global.moves, preview.projects.moves), (1, 1));
        assert_eq!(preview.harness_entries, 2, "the selection's and p2's");
        let report = f.run(&[]);
        assert_eq!(report.moves.len(), 2, "{key}: {report:#?}");
        assert!(!present(&global) && !present(&in_project), "{key}");
        assert_eq!(tools(&f, "p1"), vec!["openclaw"]);
        assert_eq!(tools(&f, "p2"), vec!["openclaw"]);
        assert_eq!(f.preview(), RedeployPreview::default());
    }
}

/// The same rule answers an assignment: while OpenClaw is not here, Clawdbot's
/// Deployment is where it lives and the skill is assigned; once it is, the
/// Deployment is out of place, and a bulk assign says what the matrix does, that
/// it has to move first.
#[test]
fn assigning_over_a_retired_harness_s_deployment_follows_its_successor() {
    use crate::core::project_sync::{
        assign_skill_to_project_tools, ProjectSyncOutcomeStatus as Status, ProjectSyncSkip,
    };
    let f = fixture(&[]);
    project(&f, "p1");
    add_tools(&f, "p1", &["clawdbot"]);
    let old = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    let assign = || {
        let installed = crate::core::tool_adapters::installed_set_in(&f.roots);
        let report = assign_skill_to_project_tools(
            &f.store,
            &f.central_dir(),
            &installed,
            "p1",
            "alpha",
            NOW,
        )
        .unwrap();
        assert_eq!(report.items.len(), 1, "{report}");
        report.items.into_iter().next().unwrap().status
    };
    let pending = || pending_places(&f.store, &f.roots, "p1").unwrap().len();

    assert!(matches!(assign(), Status::AlreadyAssigned));
    assert_eq!(pending(), 0);

    f.install("openclaw");

    let status = assign();
    assert!(
        matches!(&status, Status::Skipped {
            reason: ProjectSyncSkip::RedeployPending { path }
        } if Path::new(path) == old),
        "{status:?}"
    );
    assert_eq!(pending(), 1);
    assert!(present(&old));

    // Its copy deleted by hand, it waits all the same: the move deploys it anew.
    // Both answers come from the one plan.
    fs::remove_dir_all(&old).unwrap();
    assert_eq!(pending(), 1);
    assert!(matches!(
        assign(),
        Status::Skipped {
            reason: ProjectSyncSkip::RedeployPending { .. }
        }
    ));

    // With another row of the folder in place, the skill is where the folder
    // reads: assigned, and nothing in the matrix waits, though the old
    // Deployment is still offered a move.
    deployed(&f, "p1", "openclaw", "skills/alpha");
    assert_eq!(pending(), 0);
    assert!(matches!(assign(), Status::AlreadyAssigned));
    assert_eq!(f.preview().projects.moves, 1);
}

/// The preview tells moves from records, and the project view what waits: a live
/// Deployment out of place moves; a switched-off one, or rows collapsing where
/// they are, only change a record.
#[test]
fn the_preview_tells_a_move_from_a_record() {
    let f = fixture(&[]);
    let root = project(&f, "p1");
    let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
    seed(
        &f,
        "p1",
        "mux",
        ".mux/skills/alpha",
        SyncStatus::Disabled,
        false,
    );
    deployed(&f, "p1", "trae_cn", ".trae/skills/alpha");

    assert_eq!(
        f.preview().projects,
        RedeployCounts {
            moves: 1,
            records: 2,
            blocked: 0,
        }
    );
    let pending = pending_places(&f.store, &f.roots, "p1").unwrap();
    assert_eq!(
        pending.into_iter().collect::<Vec<_>>(),
        vec![(
            ("alpha".to_string(), "kilo_code".to_string()),
            old.to_string_lossy().into_owned()
        )]
    );

    f.run(&[]);
    assert!(pending_places(&f.store, &f.roots, "p1").unwrap().is_empty());
    assert!(under(&root, ".kilo/skills/alpha").is_dir());
}

/// A project Deployment whose skill-wide Disable left its artifact is not
/// re-recorded: its row keeps the place the artifact is at, and it stays pending.
#[test]
fn a_project_row_whose_disable_did_not_finish_is_not_re_recorded() {
    let f = fixture(&[]);
    project(&f, "p1");
    let old = seed(
        &f,
        "p1",
        "kilo_code",
        ".kilocode/skills/alpha",
        SyncStatus::Error,
        true,
    );
    copy_of(&f.central, &old);
    f.store.set_skill_disabled_at("alpha", Some(1)).unwrap();
    let before = rows(&f, "p1");
    // Known, and no work a run could do: never offered as a move.
    let waiting = RedeployPreview {
        projects: RedeployCounts {
            blocked: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(f.preview(), waiting);
    assert!(pending_places(&f.store, &f.roots, "p1").unwrap().is_empty());

    let report = f.run(&[]);

    assert!(matches!(
        only_move(&report).status,
        RedeployStatus::Skipped {
            reason: RedeploySkip::DisableUnfinished
        }
    ));
    assert!(present(&old));
    assert_eq!(rows(&f, "p1"), before);
    assert_eq!(f.preview(), waiting);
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
    assert_eq!((preview.projects.moves, preview.journal), (1, 0));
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
    type Change<'a> = &'a dyn Fn(&mut Option<String>, &mut Vec<String>, &mut String);
    let named = |change: Change<'_>| {
        let mut answer = occupied_answer(&asked, Overwrite);
        let RedeployAnswer::Occupied {
            project_id,
            row_ids,
            path,
            ..
        } = &mut answer
        else {
            unreachable!()
        };
        change(project_id, row_ids, path);
        answer
    };
    let elsewhere = under(&root, ".kilo/skills/beta");
    let elsewhere = elsewhere.to_string_lossy();
    for (case, stale) in [
        ("another scope", named(&|project, _, _| *project = None)),
        (
            "another project",
            named(&|project, _, _| *project = Some("p2".into())),
        ),
        (
            "a row recreated since",
            named(&|_, rows, _| *rows = vec!["p1-was".into()]),
        ),
        (
            "another place",
            named(&|_, _, path| *path = elsewhere.clone().into_owned()),
        ),
    ] {
        let report = f.run(&[stale]);
        let refused = report.refused_answers.len()
            + report
                .moves
                .iter()
                .filter(|moved| {
                    matches!(
                        &moved.status,
                        RedeployStatus::Failed {
                            error: CommandError::NotFound { .. }
                        }
                    )
                })
                .count();
        assert_eq!(refused, 1, "{case}: {report:#?}");
        assert!(is_foreign(&new) && present(&old), "{case}");
        assert_eq!(rows(&f, "p1"), before, "{case}");
    }

    let kept = f.run(&[occupied_answer(&asked, Keep)]);
    assert!(matches!(
        only_move(&kept).status,
        RedeployStatus::Kept {
            reason: RedeployKept::Declined
        }
    ));
    assert!(is_foreign(&new) && present(&old));
    assert_eq!(rows(&f, "p1"), before, "not disabled");
    assert_eq!(f.preview().projects.moves, 1, "still pending");

    let moved = f.run(&[occupied_answer(&asked, Overwrite)]);
    assert!(matches!(only_move(&moved).status, RedeployStatus::Moved));
    assert!(only_move(&moved).overwritten);
    assert!(new.join("a.txt").is_file() && !present(&old));
    let left: Vec<_> = fs::read_dir(new.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, vec!["alpha"], "no staged leftover in the project");
}

/// A4: an Overwrite is about the folder its ask showed. In both scopes, one
/// put there while the ask was open, or the same one with other contents, is
/// untouched: the answer is refused and what is there now is asked about, with
/// a token of its own that then works.
#[cfg(unix)]
#[test]
fn an_overwrite_never_reaches_what_its_ask_did_not_show() {
    for in_project in [true, false] {
        for swapped in [true, false] {
            let case = format!("project {in_project}, swapped {swapped}");
            let f = fixture(&["kilo_code"]);
            let (old, new) = if in_project {
                let root = project(&f, "p1");
                (
                    deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha"),
                    under(&root, ".kilo/skills/alpha"),
                )
            } else {
                (
                    f.copy_row("kilo_code", ".kilocode/skills/alpha"),
                    f.at(".kilo/skills/alpha"),
                )
            };
            foreign_at(&new);
            let asked = f.run(&[]);
            if swapped {
                fs::rename(&new, f.home().with_file_name("aside")).unwrap();
                fs::create_dir_all(&new).unwrap();
            }
            fs::write(new.join("notes.txt"), "never shown").unwrap();

            let report = f.run(&[occupied_answer(&asked, OverrideDecision::Overwrite)]);

            assert_eq!(
                fs::read_to_string(new.join("notes.txt")).ok().as_deref(),
                Some("never shown"),
                "{case}: {report:#?}"
            );
            assert!(present(&old), "{case}");
            assert_eq!(report.refused_answers.len(), 1, "{case}");
            assert_eq!(
                report.refused_answers[0].project_id.is_some(),
                in_project,
                "{case}"
            );
            assert!(f.store.list_redeploy_journal().unwrap().is_empty());

            let answered = f.run(&[occupied_answer(&report, OverrideDecision::Overwrite)]);
            assert!(only_move(&answered).overwritten, "{case}: {answered:#?}");
            assert!(new.join("a.txt").is_file() && !new.join("notes.txt").exists());
        }
    }
}

/// A4: only the token issued for this very question admits an Overwrite. Any
/// other is refused with nothing touched, and the question is asked again.
#[cfg(unix)]
#[test]
fn an_overwrite_needs_the_token_of_its_own_question() {
    let f = fixture(&["kilo_code"]);
    let (one, two) = (project(&f, "p1"), project(&f, "p2"));
    for (id, root) in [("p1", &one), ("p2", &two)] {
        deployed(&f, id, "kilo_code", ".kilocode/skills/alpha");
        foreign_at(&under(root, ".kilo/skills/alpha"));
    }
    let asked = f.run(&[]);
    let token = |id: &str| {
        asked
            .moves
            .iter()
            .find(|moved| moved.project_id.as_deref() == Some(id))
            .unwrap()
            .identity
            .clone()
    };
    assert!(token("p1").is_some() && token("p1") != token("p2"));
    let new = under(&one, ".kilo/skills/alpha");
    for (case, identity) in [
        ("no token", None),
        ("one never issued", Some("never-issued".to_string())),
        ("another question's", token("p2")),
    ] {
        let report = f.run(&[RedeployAnswer::Occupied {
            project_id: Some("p1".into()),
            skill_id: "alpha".into(),
            folder_key: "kilo_code".into(),
            row_ids: vec!["p1-kilo_code".into()],
            path: new.to_string_lossy().into_owned(),
            identity,
            decision: OverrideDecision::Overwrite,
        }]);

        assert_eq!(report.refused_answers.len(), 1, "{case}: {report:#?}");
        assert!(is_foreign(&new), "{case}");
        assert!(
            report.moves.iter().all(|moved| moved.identity.is_some()),
            "{case}: both asked again"
        );
    }
}

/// A4, recovery: an answered replacement cut right after its swap left the
/// folder it replaced at the staged name. The launch check removes it only
/// while it is what was shown: written to since, it stays and is reported.
#[cfg(unix)]
#[test]
fn a_set_aside_folder_changed_since_it_was_shown_is_not_removed() {
    for changed in [false, true] {
        let f = fixture(&["kilo_code"]);
        let root = project(&f, "p1");
        deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
        let new = under(&root, ".kilo/skills/alpha");
        foreign_at(&new);
        let answer = occupied_answer(&f.run(&[]), OverrideDecision::Overwrite);
        interrupt_with(&f, test_seams::crash_after_swap, &[answer]);
        assert!(new.join("a.txt").is_file(), "swapped");
        let aside = fs::read_dir(new.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| *path != new)
            .expect("set aside");
        if changed {
            fs::write(aside.join("notes.txt"), "written since").unwrap();
        }

        let report = finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
            .unwrap()
            .expect("settled");

        assert_eq!(present(&aside), changed, "{report:#?}");
        let left: Vec<_> = report.left_behind.iter().map(|left| left.reason).collect();
        assert_eq!(
            left,
            if changed {
                vec![RedeployLeftReason::Replaced]
            } else {
                vec![]
            }
        );
    }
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
            project_id: copy.project_id.clone(),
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

/// An edited-copy answer names its question's project, so one refused because
/// its question is gone still says which project it was about; one naming a live
/// question in another scope is not that question's.
#[test]
fn a_refused_edited_copy_answer_names_its_project() {
    let f = fixture(&["kilo_code"]);
    let old: Vec<PathBuf> = ["p1", "p2"]
        .into_iter()
        .map(|id| {
            project(&f, id);
            let old = deployed(&f, id, "kilo_code", ".kilocode/skills/alpha");
            fs::write(old.join("local.txt"), "mine").unwrap();
            old
        })
        .collect();
    let answers = |asked: &RedeployReport, scope: fn(&str) -> Option<String>| -> Vec<_> {
        asked
            .edited_copies
            .iter()
            .map(|copy| RedeployAnswer::EditedCopy {
                project_id: scope(copy.project_id.as_deref().unwrap()),
                entry_id: copy.entry_id.clone(),
                path: copy.path.clone(),
                identity: copy.identity.clone(),
                decision: EditedCopyDecision::Delete,
            })
            .collect()
    };
    let refused = |report: &RedeployReport| -> Vec<(Option<String>, String)> {
        let refused = report.refused_answers.iter();
        refused
            .map(|refused| (refused.project_id.clone(), refused.path.clone()))
            .collect()
    };
    let named = |project: Option<&str>, old: &Path| {
        (
            project.map(str::to_string),
            old.to_string_lossy().into_owned(),
        )
    };
    let asked = f.run(&[]);
    assert_eq!(asked.edited_copies.len(), 2);

    let misnamed = f.run(&answers(&asked, |_| None));
    assert_eq!(
        refused(&misnamed),
        vec![named(None, &old[0]), named(None, &old[1])]
    );
    assert!(present(&old[0]) && present(&old[1]));

    // p1's question goes: the skill is taken out of the project.
    crate::core::project_sync::unassign_skill_from_project(
        &f.store,
        &f.central_dir(),
        "p1",
        "alpha",
    )
    .unwrap();
    f.run(&[]);
    let report = f.run(&answers(&misnamed, |id| Some(id.to_string())));
    assert_eq!(refused(&report), vec![named(Some("p1"), &old[0])]);
    assert!(present(&old[0]), "never under that answer");
    assert!(!present(&old[1]), "p2's answer applied");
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
    interrupt_with(f, arm, &[]);
}

fn interrupt_with(f: &Fixture, arm: fn(), answers: &[RedeployAnswer]) {
    arm();
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        redeploy_unlocked(
            &f.store,
            &f.roots,
            &f.central_dir(),
            &PlacementSettings::default(),
            &f.request(answers),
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

/// A move out of a retired harness's folder, cut short after its row switched,
/// and then the harness it became is gone again: the old install reads the old
/// folder, so what the journal owes there waits, in both scopes, whoever finishes
/// the journal. Offered by nobody meanwhile, its entry intact, it is finished
/// once the successor is back.
#[test]
fn a_retired_harness_s_journal_waits_while_its_successor_is_gone() {
    for (in_project, at_launch) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("in a project {in_project}, at launch {at_launch}");
        let f = fixture(&["openclaw"]);
        project(&f, "p1");
        let old = if in_project {
            deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha")
        } else {
            f.copy_row("clawdbot", ".clawdbot/skills/alpha")
        };
        interrupt(&f, test_seams::crash_after_switch);
        let owed = || format!("{:?}", f.store.list_redeploy_journal().unwrap());
        let before = owed();
        fs::remove_file(f.at(".openclaw/installed.marker")).unwrap();
        // (An empty folder left by an uninstall would still be detected.)
        let _ = fs::remove_dir(f.at(".openclaw"));

        if at_launch {
            let finished = finish_journal(&f.store, &f.roots, &f.central_dir(), NOW).unwrap();
            assert!(finished.is_none(), "{case}: {finished:#?}");
        } else {
            assert!(f.run(&[]).is_empty(), "{case}");
        }

        assert!(old.join("SKILL.md").is_file(), "{case}: still read there");
        assert_eq!(owed(), before, "{case}: the entry as it was");
        assert_eq!(f.preview(), RedeployPreview::default(), "{case}");

        f.install("openclaw");
        assert_eq!(f.preview().journal, 1, "{case}");
        let report = if at_launch {
            finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
                .unwrap()
                .expect("settled")
        } else {
            f.run(&[])
        };
        assert_eq!(report.journal[0].status, JournalStatus::Finished, "{case}");
        assert!(!present(&old), "{case}");
        assert!(f.store.list_redeploy_journal().unwrap().is_empty());
    }
}

/// An entry removes only the old entry it journaled, and only while the new
/// place serves the skill. Another folder at the old path is left, though it
/// holds the very same skill; a new place taken by something else keeps the old
/// copy, which may be all that serves. The new place is judged by what it holds,
/// not by its identity: an identical copy put there since still serves.
#[test]
fn a_project_entry_removes_only_what_it_journaled_while_the_new_place_serves() {
    let old_rel = ".kilocode/skills/alpha";
    let new_rel = ".kilo/skills/alpha";
    for (changed, with_the_skill, expected, owed) in [
        (old_rel, true, JournalStatus::LeftBehind, 0),
        (old_rel, false, JournalStatus::LeftBehind, 0),
        (new_rel, false, JournalStatus::Unfinished, 1),
        (new_rel, true, JournalStatus::Finished, 0),
    ] {
        let case = format!("{changed}, the skill's content {with_the_skill}");
        let f = fixture(&["kilo_code"]);
        let root = project(&f, "p1");
        let old = deployed(&f, "p1", "kilo_code", old_rel);
        interrupt(&f, test_seams::crash_after_switch);
        let changed = under(&root, changed);
        fs::rename(&changed, changed.with_file_name("aside")).unwrap();
        if with_the_skill {
            copy_of(&f.central, &changed);
        } else {
            foreign_at(&changed);
        }

        let report = finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
            .unwrap()
            .expect("settled");

        assert_eq!(report.journal[0].status, expected, "{case}");
        assert_eq!(present(&old), expected != JournalStatus::Finished, "{case}");
        assert!(present(&changed) || changed == old, "{case}");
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

// ---------------------------------------------------------------------------
// Review round 1: what a move may never take away
// ---------------------------------------------------------------------------

/// A live link of ours at `rel`, recorded by the row of `tool`.
#[cfg(unix)]
fn linked(f: &Fixture, id: &str, tool: &str, rel: &str) -> PathBuf {
    let place = seed(f, id, tool, rel, SyncStatus::Synced, true);
    link(&f.central, &place);
    rusqlite::Connection::open(f.store.db_path())
        .unwrap()
        .execute(
            "UPDATE project_skill_assignments SET mode = 'symlink', content_hash = NULL
             WHERE id = ?1",
            [format!("{id}-{tool}")],
        )
        .unwrap();
    place
}

/// A1: the operator made the new place a link to the old Deployment. It
/// resolves to the Library, so it is adopted, but only through the old link:
/// removing that would leave the skill nowhere. In both scopes, settled in the
/// run or by the launch check after a crash, the old link stays and is
/// reported, and the skill is readable where the harness looks.
#[cfg(unix)]
#[test]
fn a_new_place_reached_through_the_old_link_keeps_it() {
    for in_project in [true, false] {
        for crash in [false, true] {
            let f = fixture(&["kilo_code"]);
            let (old, new) = if in_project {
                let root = project(&f, "p1");
                (
                    linked(&f, "p1", "kilo_code", ".kilocode/skills/alpha"),
                    under(&root, ".kilo/skills/alpha"),
                )
            } else {
                (
                    f.link_row("kilo_code", ".kilocode/skills/alpha"),
                    f.at(".kilo/skills/alpha"),
                )
            };
            // Through a folder link too: every hop counts, not only the leaf.
            let hop = f.home().with_file_name("hop");
            link(old.parent().unwrap(), &hop);
            link(&hop.join("alpha"), &new);

            let report = if crash {
                interrupt(&f, test_seams::crash_after_switch);
                finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
                    .unwrap()
                    .expect("settled")
            } else {
                f.run(&[])
            };

            let case = format!("project {in_project}, crash {crash}");
            assert!(new.join("SKILL.md").is_file(), "{case}: still served");
            assert!(present(&old), "{case}: the hop stays");
            let left: Vec<_> = report
                .left_behind
                .iter()
                .map(|left| (left.reason, PathBuf::from(&left.path)))
                .collect();
            assert_eq!(
                left,
                vec![(RedeployLeftReason::HoldsDeployment, old)],
                "{case}"
            );
        }
    }
}

/// A1, another row's Deployment: Xum's link in this project resolves through
/// the old Kilo link. Kilo moves; the link stays for the one that needs it.
#[cfg(unix)]
#[test]
fn an_old_link_another_deployment_resolves_through_is_kept() {
    let f = fixture(&[]);
    let root = project(&f, "p1");
    let old = linked(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
    let xum = seed(
        &f,
        "p1",
        "mux",
        ".xum/skills/alpha",
        SyncStatus::Synced,
        true,
    );
    link(&old, &xum);

    let report = f.run(&[]);

    assert!(under(&root, ".kilo/skills/alpha/SKILL.md").is_file());
    assert!(xum.join("SKILL.md").is_file(), "{report:#?}");
    assert_eq!(
        report.left_behind[0].reason,
        RedeployLeftReason::HoldsDeployment
    );
}

fn set_local_source(f: &Fixture, source: &Path) {
    let mut skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    skill.source_type = "local".into();
    skill.source_ref = Some(source.to_string_lossy().into_owned());
    f.store.upsert_skill(&skill).unwrap();
}

/// A recorded Deployment that could not be read refuses the move too, and the
/// refusal says that it was not checked, never that it is the one in the way:
/// neither the nesting check nor the replacement check knows.
#[cfg(unix)]
#[test]
fn a_move_refused_for_an_unread_deployment_says_it_was_not_checked() {
    for looping in [false, true] {
        let f = fixture(&[]);
        let root = project(&f, "p1");
        let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
        foreign_at(&under(&root, ".kilo/skills/alpha"));
        project(&f, "p2");
        // A link to itself is there, and leads nowhere that can be followed; a
        // path through a file cannot be read at all.
        let unread = if looping {
            let at = seed(&f, "p2", "pi", ".pi/skills/alpha", SyncStatus::Synced, true);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&at, &at).unwrap();
            at
        } else {
            let at = seed(&f, "p2", "pi", "file/alpha", SyncStatus::Synced, true);
            fs::write(at.parent().unwrap(), "").unwrap();
            at
        };

        let report = f.run(&[]);

        let refused = report.moves.iter().find_map(|moved| match &moved.status {
            RedeployStatus::Failed {
                error:
                    CommandError::DestinationRefused {
                        reason, resolved, ..
                    },
            } if moved.folder_key == "kilo_code" => Some((*reason, PathBuf::from(resolved))),
            _ => None,
        });
        assert_eq!(
            refused,
            Some((DestinationRefusal::UseUnknown, unread)),
            "a loop {looping}: {report:#?}"
        );
        assert!(present(&old));
    }
}

/// What stands at the new place in [`a_local_source_at_the_new_place_is_never_adopted`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum AtNewPlace {
    /// A folder byte-identical to the Library copy.
    Copy,
    /// A hand-made link to the skill's Library copy.
    #[cfg(unix)]
    OurLink,
    /// A hand-made link to a folder of the operator's outside the source.
    #[cfg(unix)]
    LinkOut,
    /// A link whose target is gone.
    #[cfg(unix)]
    Dangling,
}

fn listing(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

/// What a "not checked" refusal names: the place, the source as recorded, and the
/// skill to re-point when that is no absolute path.
fn unchecked(error: &CommandError) -> Option<(&str, &str, Option<&str>)> {
    match error {
        CommandError::DestinationRefused {
            path,
            resolved,
            reason: DestinationRefusal::UseUnknown,
            relative_source_of,
        } => Some((path, resolved, relative_source_of.as_deref())),
        _ => None,
    }
}

fn refusal_of(moved: &crate::core::redeploy::RedeployMove) -> Option<DestinationRefusal> {
    match &moved.status {
        RedeployStatus::Failed {
            error: CommandError::DestinationRefused { reason, .. },
        } => Some(*reason),
        _ => None,
    }
}

/// A2: the project is a skills repository the operator added the skill from.
/// What is at the new place is theirs when it is that source, holds it or lies
/// in it, and so is an entry in it that leads elsewhere: a link they put there,
/// to the Library or out of the source. None is adopted (it would be ours to
/// delete), asked about or replaced, and nothing is staged beside it. The move
/// is refused with the old Deployment in place, and a later Delete takes only
/// that.
#[test]
fn a_local_source_at_the_new_place_is_never_adopted() {
    use AtNewPlace::*;
    for (source, at_new) in [
        ("skills/alpha", Copy),
        ("skills/alpha/nested", Copy),
        ("skills", Copy),
        // The entry is in the source, wherever it leads.
        #[cfg(unix)]
        ("skills", OurLink),
        #[cfg(unix)]
        ("", OurLink),
        #[cfg(unix)]
        ("skills", LinkOut),
        // It leads to a folder that holds the source.
        #[cfg(unix)]
        ("../elsewhere/nested", LinkOut),
        // The source is recorded through this very link.
        #[cfg(unix)]
        ("skills/alpha", LinkOut),
        #[cfg(unix)]
        ("skills/alpha", OurLink),
        #[cfg(unix)]
        ("skills/alpha", Dangling),
        // A trailing space is part of a name, never trimmed off. (Windows drops
        // one from every name.)
        #[cfg(unix)]
        ("skills/alpha ", Copy),
    ] {
        let case = format!("{source:?}, {at_new:?}");
        let f = fixture(&["openclaw"]);
        let root = project(&f, "p1");
        let name = source
            .rsplit('/')
            .find(|name| name.starts_with("alpha"))
            .unwrap_or("alpha");
        let old = deployed(&f, "p1", "clawdbot", &format!(".clawdbot/skills/{name}"));
        let new = under(&root, "skills").join(name);
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        let elsewhere = root.with_file_name("elsewhere");
        foreign_at(&elsewhere);
        match at_new {
            Copy => copy_of(&f.central, &new),
            #[cfg(unix)]
            OurLink => link(&f.central, &new),
            #[cfg(unix)]
            LinkOut => link(&elsewhere, &new),
            #[cfg(unix)]
            Dangling => link(&root.join("gone"), &new),
        }
        let recorded = under(&root, source);
        if at_new == Copy || source.starts_with("..") {
            fs::create_dir_all(&recorded).unwrap();
        }
        set_local_source(&f, &recorded);
        let before = rows(&f, "p1");
        let entry = crate::core::removal_fence::EntryId::of(&new).unwrap();
        let (at_root, beside) = (listing(&root), listing(new.parent().unwrap()));

        let report = f.run(&[]);

        assert_eq!(
            refusal_of(only_move(&report)),
            Some(DestinationRefusal::LocalSource),
            "{case}: {report:#?}"
        );
        let untouched = |when: &str| {
            assert_eq!(
                crate::core::removal_fence::EntryId::of(&new).unwrap(),
                entry,
                "{case}, {when}: the operator's own entry"
            );
            assert_eq!(listing(new.parent().unwrap()), beside, "{case}, {when}");
            assert!(is_foreign(&elsewhere), "{case}, {when}");
        };
        untouched("after the run");
        assert_eq!(listing(&root), at_root, "{case}");
        assert!(present(&old), "{case}");
        assert_eq!(rows(&f, "p1"), before, "{case}: nothing recorded");
        assert_eq!(f.preview().projects.moves, 1, "{case}: pending");

        crate::core::artifact_removal::remove_skill(&f.store, &f.central_dir(), &f.roots, "alpha")
            .unwrap();
        untouched("after Delete");
        assert!(!present(&old), "{case}: ours");
    }
}

/// An Overwrite answered before the folder became a source (added while the ask
/// was open) is not carried out either: nothing is staged in it, and the link the
/// ask showed stays.
#[cfg(unix)]
#[test]
fn an_answered_overwrite_stages_nothing_in_a_local_source() {
    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    let elsewhere = root.with_file_name("elsewhere");
    foreign_at(&elsewhere);
    let new = under(&root, "skills/alpha");
    link(&elsewhere, &new);
    let answer = occupied_answer(&f.run(&[]), OverrideDecision::Overwrite);
    set_local_source(&f, &under(&root, "skills"));
    // A stage would be caught here, before its swap and its clean-up.
    test_seams::crash_before_swap();

    let report = f.run(&[answer]);

    assert_eq!(
        refusal_of(only_move(&report)),
        Some(DestinationRefusal::LocalSource)
    );
    assert_eq!(listing(new.parent().unwrap()), vec!["alpha"]);
    assert_eq!(fs::read_link(&new).unwrap(), elsewhere);
}

/// The exception is the Deployment recorded there, not what replacing it would
/// stage beside it: a link of ours where Deep Agents takes only copies stays as it
/// is while its folder lies in a source.
#[cfg(unix)]
#[test]
fn ours_in_the_wrong_mode_is_not_replaced_in_a_local_source() {
    let f = fixture(&["deep_agents_code"]);
    let place = f.link_row("deep_agents_code", ".deepagents/agent/skills/alpha");
    set_local_source(&f, &f.at(".deepagents/agent"));
    test_seams::crash_before_swap();

    let report = f.run(&[]);

    assert_eq!(
        refusal_of(only_move(&report)),
        Some(DestinationRefusal::LocalSource)
    );
    assert_eq!(fs::read_link(&place).unwrap(), f.central);
    assert_eq!(listing(place.parent().unwrap()), vec!["alpha"]);
}

/// The same with nothing at the new place yet: a first write into the
/// operator's source is a write into it all the same. Refused before any folder
/// is made, whichever way the source is reached or its path was recorded, and in
/// both scopes. So for a row with nothing deployed: pointed at a place in the
/// source, its next Enable would write there.
#[test]
fn nothing_is_written_into_a_local_source() {
    // (the source, its path as recorded, the alias the new folder is, the row)
    for (source, from_home, aliased, status) in [
        ("skills", false, false, SyncStatus::Synced),
        ("", false, false, SyncStatus::Synced),
        ("skills", true, false, SyncStatus::Synced),
        ("skills", false, false, SyncStatus::Disabled),
        ("skills", false, false, SyncStatus::Error),
        #[cfg(unix)]
        ("repo", false, true, SyncStatus::Synced),
        #[cfg(unix)]
        ("repo", false, true, SyncStatus::Disabled),
    ] {
        let case = format!("{source:?}, from home {from_home}, aliased {aliased}, {status:?}");
        let f = fixture(&["openclaw"]);
        let root = project(&f, "p1");
        let source = under(&root, source);
        copy_of(&f.central, &source);
        #[cfg(unix)]
        if aliased {
            link(&source, &root.join("skills"));
        }
        set_local_source(&f, &source);
        if from_home {
            // As the operator typed it: `~` and what follows.
            let mut skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
            skill.source_ref = Some("~/../p1/skills".into());
            f.store.upsert_skill(&skill).unwrap();
        }
        let live = status == SyncStatus::Synced;
        let old = if live {
            deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha")
        } else {
            seed(
                &f,
                "p1",
                "clawdbot",
                ".clawdbot/skills/alpha",
                status,
                false,
            )
        };
        let before = rows(&f, "p1");
        let (at_root, at_source) = (listing(&root), listing(&source));

        let report = f.run(&[]);

        assert_eq!(
            refusal_of(only_move(&report)),
            Some(DestinationRefusal::LocalSource),
            "{case}: {report:#?}"
        );
        assert_eq!(listing(&root), at_root, "{case}: no folder made");
        assert_eq!(listing(&source), at_source, "{case}: nothing written");
        assert_eq!(present(&old), live, "{case}");
        assert_eq!(rows(&f, "p1"), before, "{case}: nothing recorded");
        let pending = f.preview().projects;
        assert_eq!(
            (pending.moves, pending.records),
            (live.into(), (!live).into())
        );
    }
}

/// A global destination in a local source is the same: Kilo's folder is inside
/// a repository in the operator's home that another skill was added from.
#[test]
fn a_global_move_takes_nothing_in_another_skill_s_source() {
    for occupied in [false, true] {
        let f = fixture(&["kilo_code"]);
        let old = f.copy_row("kilo_code", ".kilocode/skills/alpha");
        let source = f.at(".kilo");
        copy_of(&f.central, &source);
        let new = f.at(".kilo/skills/alpha");
        if occupied {
            #[cfg(unix)]
            link(&f.central, &new);
            #[cfg(not(unix))]
            copy_of(&f.central, &new);
        }
        let mut other = f.store.get_skill_by_id("alpha").unwrap().unwrap();
        other.id = "beta".into();
        other.name = "beta".into();
        other.central_path = f.central_dir().join("beta").to_string_lossy().into_owned();
        other.source_type = "local".into();
        other.source_ref = Some(source.to_string_lossy().into_owned());
        f.store.upsert_skill(&other).unwrap();

        let report = f.run(&[]);

        assert_eq!(
            refusal_of(only_move(&report)),
            Some(DestinationRefusal::LocalSource),
            "occupied {occupied}: {report:#?}"
        );
        assert_eq!(present(&new), occupied);
        assert_eq!(
            f.row("kilo_code").unwrap().target_path,
            old.to_string_lossy()
        );
        assert!(present(&old));
    }
}

/// The exception: what a row recorded before the run stays its Deployment
/// though a source holds it. Its record converts where it is, and it is removed
/// from there once it moved.
#[test]
fn a_deployment_already_recorded_in_a_larger_source_is_still_ours() {
    let f = fixture(&[]);
    let root = project(&f, "p1");
    copy_of(&f.central, &root);
    set_local_source(&f, &root);
    let in_place = deployed(&f, "p1", "trae_cn", ".trae/skills/alpha");

    let report = f.run(&[]);

    assert!(matches!(
        only_move(&report).status,
        RedeployStatus::Unchanged
    ));
    assert_eq!(rows(&f, "p1")[0].1, "trae");
    assert!(present(&in_place));

    // A switched-off row naming the place owns nothing there: what stands at it
    // in the source is the operator's, identical or not.
    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    let marker = "skills/alpha";
    seed(&f, "p1", "openclaw", marker, SyncStatus::Disabled, false);
    deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    copy_of(&f.central, &under(&root, marker));
    set_local_source(&f, &root.join("skills"));
    let report = f.run(&[]);
    assert_eq!(
        refusal_of(only_move(&report)),
        Some(DestinationRefusal::LocalSource),
        "{report:#?}"
    );

    // Only the old folder is in the source: the move goes through.
    let f = fixture(&[]);
    let root = project(&f, "p1");
    let old = deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
    fs::write(root.join(".kilocode/SKILL.md"), "---\nname: kilo\n---\n").unwrap();
    set_local_source(&f, &root.join(".kilocode"));
    let report = f.run(&[]);
    assert!(matches!(only_move(&report).status, RedeployStatus::Moved));
    assert!(!present(&old), "a recorded Deployment is ours to remove");
}

/// A recorded source that cannot be placed refuses the move, saying that it
/// was not checked: one whose path the app cannot follow, and one recorded with
/// bytes lost (a name that is not Unicode), which names no path any more.
#[test]
fn a_source_that_cannot_be_placed_is_never_taken_for_absent() {
    // A link to itself: only where links can be made unprivileged.
    let cases: &[bool] = if cfg!(unix) { &[true, false] } else { &[true] };
    for &lossy in cases {
        let f = fixture(&["kilo_code"]);
        let old = f.copy_row("kilo_code", ".kilocode/skills/alpha");
        let source = if lossy {
            f.at("repo-\u{FFFD}/alpha")
        } else {
            f.at("loop")
        };
        #[cfg(unix)]
        if !lossy {
            std::os::unix::fs::symlink(&source, &source).unwrap();
        }
        set_local_source(&f, &source);

        let report = f.run(&[]);

        assert_eq!(
            refusal_of(only_move(&report)),
            Some(DestinationRefusal::UseUnknown),
            "lossy {lossy}: {report:#?}"
        );
        assert!(present(&old));
        assert!(!present(&f.at(".kilo/skills/alpha")));
    }
}

/// A read that fails is not "nothing is there" (T5): the source is there, and so
/// is the operator's link in it, when placing the source, or the folder the link
/// is in, fails. Adopted for it, the link would be ours to delete. Nothing is
/// touched, and the refusal says that it was not checked.
#[cfg(unix)]
#[test]
fn a_failed_read_of_a_source_or_its_folder_is_never_absence() {
    for unread in ["repo", "skills"] {
        let f = fixture(&["openclaw"]);
        let root = project(&f, "p1");
        let old = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
        let theirs = under(&root, "skills/alpha");
        link(&f.central, &theirs);
        // Recorded by another way in, so each read fails on its own.
        link(&root.join("skills"), &root.join("repo"));
        set_local_source(&f, &root.join("repo"));
        let before = rows(&f, "p1");
        let failing = crate::core::removal_fence::test_seams::fail_resolution(&root.join(unread));

        let report = f.run(&[]);

        assert_eq!(
            refusal_of(only_move(&report)),
            Some(DestinationRefusal::UseUnknown),
            "{unread}: {report:#?}"
        );
        drop(failing);
        assert_eq!(fs::read_link(&theirs).unwrap(), f.central, "{unread}");
        assert!(present(&old), "{unread}");
        assert_eq!(rows(&f, "p1"), before, "{unread}: nothing recorded");

        // Read, the source is known to forbid it.
        assert_eq!(
            refusal_of(only_move(&f.run(&[]))),
            Some(DestinationRefusal::LocalSource)
        );
    }
}

/// An absent source still refuses what stands around it: the folder at the new
/// place is where it was, and would be again.
#[test]
fn a_folder_around_a_source_that_is_gone_is_still_the_operator_s() {
    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    let theirs = under(&root, "skills/alpha");
    copy_of(&f.central, &theirs);
    set_local_source(&f, &theirs.join("nested/gone"));

    assert_eq!(
        refusal_of(only_move(&f.run(&[]))),
        Some(DestinationRefusal::LocalSource)
    );
}

/// `path` as typed from the folder the test process runs in: up to the root,
/// then down. Temp folders are on another drive on Windows CI, where no relative
/// path leads to them.
#[cfg(unix)]
fn relative_to_here(path: &Path) -> PathBuf {
    let here = std::env::current_dir().unwrap().canonicalize().unwrap();
    let up = here.components().count() - 1;
    let down = path.canonicalize().unwrap();
    let mut relative: PathBuf = std::iter::repeat_n("..", up).collect();
    relative.push(down.strip_prefix("/").unwrap());
    relative
}

/// T1: Re-point stores a folder as typed, and Update opens it from where the app
/// runs. Recorded so, the source is as much the operator's as by its full path:
/// its folder is not adopted, and taking the skill out of the project leaves it.
/// A relative path that leads nowhere from here names a folder nobody can place,
/// so the move is refused as not checked, whatever stands at the new place.
#[cfg(unix)]
#[test]
fn a_source_recorded_by_a_relative_path_is_read_as_update_reads_it() {
    use crate::core::{installer::InstallerPaths, repoint};
    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    let old = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    let theirs = under(&root, "skills/alpha");
    copy_of(&f.central, &theirs);
    let typed = relative_to_here(&theirs);
    repoint::repoint_skill_source(
        &InstallerPaths {
            roots: f.roots.clone(),
            central_dir: f.central_dir(),
            cache_dir: f.at("cache"),
        },
        &f.store,
        &crate::core::credentials::MemoryStore::new(),
        "alpha",
        repoint::RepointTarget::Local {
            path: typed.to_string_lossy().into_owned(),
        },
        None,
        |_| {},
    )
    .unwrap();
    let skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    assert_eq!(skill.source_ref.as_deref(), typed.to_str(), "as typed");

    let report = f.run(&[]);

    assert_eq!(
        refusal_of(only_move(&report)),
        Some(DestinationRefusal::LocalSource),
        "{report:#?}"
    );
    crate::core::project_sync::unassign_skill_from_project(
        &f.store,
        &f.central_dir(),
        "p1",
        "alpha",
    )
    .unwrap();
    assert!(!present(&old), "ours");
    assert!(theirs.join("SKILL.md").is_file(), "the operator's");

    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    let old = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    let theirs = under(&root, "skills/alpha");
    copy_of(&f.central, &theirs);
    set_local_source(&f, Path::new("skills/alpha"));

    let report = f.run(&[]);

    assert_eq!(
        refusal_of(only_move(&report)),
        Some(DestinationRefusal::UseUnknown),
        "{report:#?}"
    );
    assert!(present(&old) && theirs.join("SKILL.md").is_file());
}

/// What a path that is not absolute led from was never recorded, so a folder it
/// leads to now is no evidence of where the source is: the one at the new place may
/// be it. Adopted, it would be ours to remove with the assignment. The move is
/// refused as not checked and names the skill to re-point; recorded by its full
/// path, a source elsewhere refuses nothing.
#[test]
fn a_source_whose_recorded_path_is_not_absolute_proves_no_place_safe() {
    // Each leads to a folder that is there and is not the operator's: one in this
    // crate, the folder the process runs in, and the home folder.
    for recorded in ["src", ".", "~"] {
        let f = fixture(&["openclaw"]);
        let root = project(&f, "p1");
        let old = deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
        let theirs = under(&root, "skills/alpha");
        copy_of(&f.central, &theirs);
        set_local_source(&f, Path::new(recorded));
        let before = rows(&f, "p1");

        let report = f.run(&[]);

        let (after, old_stays) = (rows(&f, "p1"), present(&old));
        crate::core::project_sync::unassign_skill_from_project(
            &f.store,
            &f.central_dir(),
            "p1",
            "alpha",
        )
        .unwrap();
        assert!(
            theirs.join("SKILL.md").is_file(),
            "{recorded:?}: the operator's folder was removed"
        );
        let RedeployStatus::Failed { error } = &only_move(&report).status else {
            panic!("{recorded:?}: {report:#?}")
        };
        assert_eq!(
            unchecked(error),
            Some((theirs.to_str().unwrap(), recorded, Some("alpha"))),
            "{recorded:?}"
        );
        assert_eq!((after, old_stays), (before, true), "{recorded:?}");
    }
}

/// The removal half: what an earlier run left to remove waits as well, a copy or a
/// link provably ours included (the source may be recorded through that link). It
/// stays journaled, says which skill to re-point, at a launch too, and is finished
/// once that is done.
#[test]
fn an_old_copy_waits_while_a_source_cannot_be_located() {
    // A link: only where one can be made unprivileged.
    let cases: &[bool] = if cfg!(unix) { &[false, true] } else { &[false] };
    for &by_link in cases {
        let f = fixture(&[]);
        let root = project(&f, "p1");
        let old = if by_link {
            #[cfg(unix)]
            linked(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
            under(&root, ".kilocode/skills/alpha")
        } else {
            deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha")
        };
        interrupt(&f, test_seams::crash_after_switch);
        let mut other = f.store.get_skill_by_id("alpha").unwrap().unwrap();
        other.id = "beta".into();
        other.name = "beta".into();
        other.central_path = f.central_dir().join("beta").to_string_lossy().into_owned();
        other.source_type = "local".into();
        other.source_ref = Some("src".into());
        f.store.upsert_skill(&other).unwrap();

        let launch = finish_journal(&f.store, &f.roots, &f.central_dir(), NOW)
            .unwrap()
            .expect("something to say");
        for report in [launch, f.run(&[])] {
            assert!(present(&old), "by link {by_link}: {report:#?}");
            assert_eq!(report.journal[0].status, JournalStatus::Unfinished);
            assert_eq!(
                report.journal[0].error.as_ref().and_then(unchecked),
                Some((old.to_str().unwrap(), "src", Some("beta")))
            );
            assert!(report.left_behind.is_empty(), "{report:#?}");
        }
        assert_eq!(f.preview().journal, 1, "still offered");

        other.source_ref = Some(f.at("elsewhere").to_string_lossy().into_owned());
        f.store.upsert_skill(&other).unwrap();
        let report = f.run(&[]);
        assert!(!present(&old), "by link {by_link}: {report:#?}");
        assert_eq!(f.preview().journal, 0);
    }
}

/// The declared limit (BACKLOG #133): a source that is not there any more
/// cannot be told from any other path, so nothing is refused for it. What
/// exists around its path is still judged as it is.
#[test]
fn a_source_that_is_gone_refuses_nothing_and_loses_nothing() {
    let f = fixture(&["openclaw"]);
    let root = project(&f, "p1");
    deployed(&f, "p1", "clawdbot", ".clawdbot/skills/alpha");
    foreign_at(&under(&root, "skills/other"));
    set_local_source(&f, &under(&root, "skills/alpha"));

    let report = f.run(&[]);

    assert!(matches!(only_move(&report).status, RedeployStatus::Moved));
    assert!(is_foreign(&under(&root, "skills/other")));
}

/// The removal half: an old place recorded as ours that is the folder the
/// skill was added from, or the link its source was recorded through, is left,
/// whatever the evidence says.
#[test]
fn an_old_place_that_is_a_local_source_is_never_removed() {
    // Links: only where they can be made unprivileged.
    let cases: &[bool] = if cfg!(unix) { &[false, true] } else { &[false] };
    for &linked_source in cases {
        let f = fixture(&[]);
        let root = project(&f, "p1");
        let old = if linked_source {
            #[cfg(unix)]
            linked(&f, "p1", "kilo_code", ".kilocode/skills/alpha");
            under(&root, ".kilocode/skills/alpha")
        } else {
            deployed(&f, "p1", "kilo_code", ".kilocode/skills/alpha")
        };
        set_local_source(&f, &old);

        let report = f.run(&[]);

        assert!(present(&old), "{report:#?}");
        assert!(under(&root, ".kilo/skills/alpha/SKILL.md").is_file());
        assert_eq!(
            report.left_behind[0].reason,
            RedeployLeftReason::LocalSource
        );
    }
}

/// A3: project `a`'s `.agents` is a link to project `b`'s, where `b`'s own
/// Deployment, edited since, stands. Replacing it would take `b`'s: refused
/// before anything is asked or touched, by whichever path or link it is
/// reached.
#[cfg(unix)]
#[test]
fn a_live_deployment_another_row_records_is_never_replaced() {
    let f = fixture(&[]);
    let (a, b) = (project(&f, "a"), project(&f, "b"));
    deployed(&f, "a", "goose", ".goose/skills/alpha");
    let theirs = deployed(&f, "b", "agents_skills", ".agents/skills/alpha");
    fs::write(theirs.join("local.txt"), "b's edit").unwrap();
    link(&under(&b, ".agents"), &under(&a, ".agents"));
    let before = (rows(&f, "a"), rows(&f, "b"));

    let new = under(&a, ".agents/skills/alpha");
    let report = f.run(&[RedeployAnswer::Occupied {
        project_id: Some("a".into()),
        skill_id: "alpha".into(),
        folder_key: "agents_skills".into(),
        row_ids: vec!["a-goose".into()],
        path: new.to_string_lossy().into_owned(),
        identity: None,
        decision: OverrideDecision::Overwrite,
    }]);

    assert_eq!(
        fs::read_to_string(theirs.join("local.txt")).ok().as_deref(),
        Some("b's edit"),
        "{report:#?}"
    );
    assert_eq!((rows(&f, "a"), rows(&f, "b")), before);
    assert!(
        matches!(
            &only_move(&report).status,
            RedeployStatus::Failed {
                error: CommandError::DestinationRefused {
                    reason: DestinationRefusal::UsedByDeployment,
                    ..
                }
            }
        ),
        "{report:#?}"
    );
    assert_eq!(f.preview().projects.moves, 1, "still pending");
}

// ---------------------------------------------------------------------------
// Review T3: a run does what its offer showed, or nothing
// ---------------------------------------------------------------------------

/// What an offer does not show, by what brings it about while the offer is open.
#[derive(Clone, Copy, Debug)]
enum Appears {
    /// The volume holding another project's folder is mounted.
    ProjectFolder,
    /// The same, and what is left there is a step of an interrupted move.
    JournaledStep,
    /// OpenClaw is installed, which Clawdbot's Deployment waits for.
    Successor,
}

const APPEARS: [Appears; 3] = [
    Appears::ProjectFolder,
    Appears::JournaledStep,
    Appears::Successor,
];

type BringAbout = Box<dyn Fn(&Fixture)>;

/// A project `later` with a Deployment that waits for `appears`, and how to bring
/// that about. Answers the Deployment's old place.
fn waiting_for(f: &Fixture, appears: Appears) -> (PathBuf, BringAbout) {
    let root = project(f, "later");
    match appears {
        Appears::ProjectFolder | Appears::JournaledStep => {
            let old = deployed(f, "later", "kilo_code", ".kilocode/skills/alpha");
            if matches!(appears, Appears::JournaledStep) {
                interrupt(f, test_seams::crash_after_switch);
            }
            let away = root.with_file_name("unmounted");
            fs::rename(&root, &away).unwrap();
            (old, Box::new(move |_| fs::rename(&away, &root).unwrap()))
        }
        Appears::Successor => (
            deployed(f, "later", "clawdbot", ".clawdbot/skills/alpha"),
            Box::new(|f| f.install("openclaw")),
        ),
    }
}

/// The offer shows one record to update. While it is open more work appears: a run
/// of that offer is refused and touches nothing, no file and no row; the offer read
/// again shows it all, and its run does it.
#[test]
fn a_run_does_what_its_offer_showed_or_nothing() {
    for appears in APPEARS {
        let f = fixture(&[]);
        project(&f, "p1");
        add_tools(&f, "p1", &["goose"]);
        let (old, bring_about) = waiting_for(&f, appears);
        let shown = f.preview();
        assert_eq!((shown.projects.moves, shown.harness_entries), (0, 1));
        bring_about(&f);
        let before = (rows(&f, "later"), tools(&f, "p1"));

        let stale = RedeployRequest::Offered {
            fingerprint: shown.fingerprint.clone(),
        };
        let refused = redeploy(&f.store, &f.roots, &f.central_dir(), &stale, NOW, |_| {
            panic!("{appears:?}: nothing is begun")
        })
        .map_err(CommandError::from_anyhow);

        assert!(
            matches!(refused, Err(CommandError::RedeployPreviewChanged)),
            "{appears:?}: {refused:#?}"
        );
        assert!(present(&old), "{appears:?}");
        assert_eq!((rows(&f, "later"), tools(&f, "p1")), before);

        let now = f.preview();
        assert_ne!(now.fingerprint, shown.fingerprint);
        assert_eq!(now.projects.moves + now.journal, 1);
        assert_eq!(now.harness_entries, 1);
        let report = f.run(&[]);
        assert!(!present(&old), "{appears:?}: {report:#?}");
        assert_eq!(tools(&f, "p1"), vec!["agents_skills"]);
    }
}

/// The retry of an answered ask does what its answers name: a move that became
/// possible while the ask was open is left for the next offer. Keep and Overwrite
/// are both answers; an Overwrite is refused where two folders cannot be exchanged
/// in one step (Windows), which changes nothing about the rest.
#[test]
fn a_retry_does_only_what_its_answers_name() {
    use OverrideDecision::{Keep, Overwrite};
    for (appears, decision) in APPEARS
        .into_iter()
        .flat_map(|appears| [(appears, Keep), (appears, Overwrite)])
    {
        let case = format!("{appears:?}, {decision:?}");
        let f = fixture(&[]);
        let root = project(&f, "p1");
        add_tools(&f, "p1", &["goose"]);
        let asked_about = deployed(&f, "p1", "goose", ".goose/skills/alpha");
        foreign_at(&under(&root, ".agents/skills/alpha"));
        let (old, bring_about) = waiting_for(&f, appears);
        let asked = f.run(&[]);
        bring_about(&f);
        let before = rows(&f, "later");

        let report = f.run(&[occupied_answer(&asked, decision)]);

        assert!(present(&old), "{case}: not asked about");
        assert_eq!(rows(&f, "later"), before, "{case}");
        assert_eq!(report.moves.len(), 1, "{case}: {report:#?}");
        let replaced = decision == Overwrite && cfg!(not(windows));
        assert_eq!(present(&asked_about), !replaced, "{case}: {report:#?}");
        if replaced {
            // What follows from the move it was asked about is done with it.
            assert_eq!(tools(&f, "p1"), vec!["agents_skills"], "{case}");
        } else {
            assert_eq!(tools(&f, "p1"), vec!["goose"], "{case}");
        }
        if decision == Overwrite && !replaced {
            assert_eq!(
                refusal_of(only_move(&report)),
                Some(DestinationRefusal::CannotReplaceSafely),
                "{case}"
            );
        }
        let next = f.preview();
        let asked_again = usize::from(!replaced);
        assert_eq!(
            next.projects.moves as usize + next.journal as usize,
            1 + asked_again,
            "{case}: the next offer's"
        );
    }
}

/// The fingerprint is the work's, not its counts': another destination or another
/// row is other work, and a row whose copy was only found changed is the same.
#[test]
fn an_offer_s_fingerprint_is_its_work_s() {
    let f = fixture(&["kilo_code"]);
    assert_eq!(f.preview().fingerprint, "", "nothing to do");
    f.copy_row("kilo_code", ".kilocode/skills/alpha");
    let shown = f.preview();

    let mut row = f.row("kilo_code").unwrap();
    row.status = SyncStatus::Stale;
    f.store.upsert_skill_target(&row).unwrap();
    assert_eq!(f.preview(), shown);

    let same_counts = |f: &Fixture| {
        let now = f.preview();
        assert_eq!((&now.global, now.journal), (&shown.global, shown.journal));
        now.fingerprint
    };
    let mut skill = f.store.get_skill_by_id("alpha").unwrap().unwrap();
    skill.name = "renamed".into();
    f.store.upsert_skill(&skill).unwrap();
    assert_ne!(same_counts(&f), shown.fingerprint, "another destination");
    skill.name = "alpha".into();
    f.store.upsert_skill(&skill).unwrap();
    assert_eq!(same_counts(&f), shown.fingerprint);
    row.target_path = f
        .at(".kilocode/skills/other")
        .to_string_lossy()
        .into_owned();
    f.store.upsert_skill_target(&row).unwrap();
    assert_ne!(same_counts(&f), shown.fingerprint, "another old place");
}
