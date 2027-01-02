//! Saving the folder settings, and the catalog Settings shows them from (round 20
//! ticket 12, `CONTEXT.md` § Deployment decisions: saving is not applying). Temp homes
//! and temp databases only.

use std::path::Path;
use std::time::Duration;

use super::*;
use crate::core::content_identity::{self, Source};
use crate::core::credentials::MemoryStore;
use crate::core::redeploy;
use crate::core::settings::test_placement;
use crate::core::settings::{
    apply_setting, effective_global_tool_targets, load_settings, onboarding_scan_selection,
    placement_settings, SettingUpdate,
};
use crate::core::skill_store::settings_read_hook;
use crate::core::tool_adapters::{mark_installed_in, test_overrides};

const SELECTION: &str = "global_selected_serving_folders_v3";

struct Machine {
    dir: tempfile::TempDir,
    store: SkillStore,
    roots: HostRoots,
}

impl Machine {
    /// `installed` harnesses, reader-only ones included, and `selection` as stored.
    fn new(installed: &[&str], selection: Option<&str>) -> Machine {
        let dir = tempfile::tempdir().unwrap();
        let roots = HostRoots::under_home(&dir.path().join("home"));
        for key in installed {
            match adapter_by_key(key) {
                Some(adapter) => mark_installed_in(&roots, adapter),
                None => {
                    let reader = reader_only_harnesses()
                        .into_iter()
                        .find(|reader| reader.key == *key)
                        .unwrap_or_else(|| panic!("harness {key}"));
                    let dir = reader.detect_dirs[0].resolve(&roots);
                    std::fs::create_dir_all(&dir).unwrap();
                    std::fs::write(dir.join("installed.marker"), b"").unwrap();
                }
            }
        }
        let store = SkillStore::new(dir.path().join("test.db"));
        store.ensure_schema().unwrap();
        let machine = Machine { dir, store, roots };
        if let Some(selection) = selection {
            machine.set(SELECTION, selection);
        }
        machine
    }
    fn set(&self, key: &str, value: &str) {
        self.store.set_setting(key, value).unwrap();
    }
    fn stored(&self) -> Option<String> {
        self.store.get_setting(SELECTION).unwrap()
    }
    fn prefers_shared(&self) -> bool {
        placement_settings(&self.store)
            .unwrap()
            .prefers_shared_folders()
    }
    fn catalog(&self) -> GlobalFolderCatalog {
        global_folder_catalog(&self.store, &self.roots).unwrap()
    }
    fn turn_on(&self) {
        save_shared_folder_preference(&self.store, &self.roots, SharedFolderPreferenceSave::On)
            .unwrap();
    }
    fn turn_off(&self, answers: &[(&str, bool)]) -> Result<()> {
        let answers = answers
            .iter()
            .map(|(harness, on)| OwnFolderAnswer {
                harness: harness.to_string(),
                on: *on,
            })
            .collect();
        let save = SharedFolderPreferenceSave::Off { answers };
        save_shared_folder_preference(&self.store, &self.roots, save)
    }
    /// What turning the preference off asks, as (harness, folder).
    fn asked(&self) -> Vec<(&'static str, &'static str)> {
        let choices = self.catalog().own_folder_choices;
        choices.iter().map(|c| (c.harness, c.folder)).collect()
    }
    fn targets(&self) -> Result<Vec<String>> {
        effective_global_tool_targets(&self.store, &self.roots)
    }
}

fn refused(result: Result<()>) -> SignalError {
    let error = result.expect_err("refused");
    error.downcast_ref::<SignalError>().expect("typed").clone()
}

// ---------------------------------------------------------------------------
// The preference off (spec Q30)
// ---------------------------------------------------------------------------

/// The operator's machine: each ticked harness gets its own folder, whatever the
/// registry says that is (Codex's is the shared one). Antigravity, selected and not
/// detected, is not asked about and keeps its place.
#[test]
fn turning_the_preference_off_turns_on_the_own_folders_the_operator_ticked() {
    for (codex, pi, claude, expected) in [
        (
            true,
            true,
            true,
            r#"["agents_skills","pi","claude_code","antigravity"]"#,
        ),
        (
            true,
            false,
            true,
            r#"["agents_skills","claude_code","antigravity"]"#,
        ),
        (false, true, false, r#"["pi","antigravity"]"#),
        (false, false, false, r#"["antigravity"]"#),
    ] {
        let machine = Machine::new(
            &["claude_code", "codex", "pi"],
            Some(r#"["agents_skills","claude_code","antigravity"]"#),
        );
        assert_eq!(
            machine.asked(),
            [
                ("codex", "agents_skills"),
                ("pi", "pi"),
                ("claude_code", "claude_code")
            ]
        );

        machine
            .turn_off(&[("claude_code", claude), ("codex", codex), ("pi", pi)])
            .unwrap();

        assert!(!machine.prefers_shared());
        assert_eq!(machine.stored().as_deref(), Some(expected));
        assert!(machine.asked().is_empty(), "it is off");
    }
}

/// `~/.agents/skills` stays on while anyone ticked has no other folder: Codex unticked
/// beside Goose, or beside Zed, which Skills Hub reaches no other way.
#[test]
fn a_shared_folder_one_ticked_harness_still_needs_stays_on() {
    let machine = Machine::new(&["codex", "pi", "zed"], Some(r#"["agents_skills"]"#));
    assert_eq!(
        machine.asked(),
        [
            ("codex", "agents_skills"),
            ("pi", "pi"),
            ("zed", "agents_skills")
        ]
    );
    let answers = [("codex", false), ("pi", true), ("zed", true)];
    machine.turn_off(&answers).unwrap();
    assert_eq!(
        machine.stored().as_deref(),
        Some(r#"["pi","agents_skills"]"#)
    );
}

/// Only what is detected is asked about. The shared folder Pi was served by does not
/// stay on for the harnesses that are not here, which nobody chose one by one; a folder
/// that served nobody here does, as it was chosen and nobody was asked.
#[test]
fn a_folder_nobody_detected_uses_is_neither_asked_about_nor_turned_off() {
    let machine = Machine::new(&["pi"], Some(r#"["agents_skills","claude_code"]"#));
    assert_eq!(machine.asked(), [("pi", "pi")]);
    machine.turn_off(&[("pi", true)]).unwrap();
    assert_eq!(machine.stored().as_deref(), Some(r#"["pi","claude_code"]"#));

    // A folder that is off is not asked about either.
    let machine = Machine::new(&["pi", "claude_code"], Some(r#"["claude_code"]"#));
    assert_eq!(machine.asked(), [("claude_code", "claude_code")]);
}

/// `~/.agents/skills` is Goose's own folder while the both-folders choice has Goose
/// served by the other one. It served nobody detected, so it was not asked about as it
/// is, but it is what the answer was about: it is on when anyone who needs it is ticked,
/// and off when nobody is.
#[test]
fn a_folder_that_is_on_goes_by_the_answers_that_lead_to_it() {
    let (goose, zed) = ("goose", "zed");
    for (installed, answers, expected) in [
        (&[goose][..], &[(goose, false)][..], "[]"),
        (&[goose], &[(goose, true)], r#"["agents_skills"]"#),
        (&[goose, zed], &[(goose, false), (zed, false)], "[]"),
        (
            &[goose, zed],
            &[(goose, false), (zed, true)],
            r#"["agents_skills"]"#,
        ),
        (
            &[goose, zed],
            &[(goose, true), (zed, false)],
            r#"["agents_skills"]"#,
        ),
    ] {
        let stored = r#"["agents_skills","claude_code"]"#;
        let machine = Machine::new(installed, Some(stored));
        save_both_folders(&machine.store, SharedFolder::Claude).unwrap();
        let asked = machine.asked();
        assert_eq!(asked.len(), installed.len());
        assert!(asked.iter().all(|(_, folder)| *folder == "agents_skills"));

        assert_eq!(
            refused(machine.turn_off(&[("codex", false)])),
            SignalError::FolderChoicesChanged
        );
        assert_eq!(machine.stored().as_deref(), Some(stored));

        machine.turn_off(answers).unwrap();
        assert_eq!(machine.stored().as_deref(), Some(expected), "{answers:?}");
    }
}

/// Answers about other harnesses than are asked about now are another question's: one
/// installed since, one gone since, one answered twice.
#[test]
fn answers_to_another_question_save_nothing() {
    let stored = r#"["agents_skills"]"#;
    let machine = Machine::new(&["codex", "pi"], Some(stored));
    for answers in [
        &[][..],
        &[("pi", true)][..],
        &[("pi", true), ("codex", true), ("claude_code", true)][..],
        &[("pi", true), ("codex", true), ("pi", false)][..],
    ] {
        assert_eq!(
            refused(machine.turn_off(answers)),
            SignalError::FolderChoicesChanged,
            "{answers:?}"
        );
        assert!(machine.prefers_shared());
        assert_eq!(machine.stored().as_deref(), Some(stored));
    }
}

// ---------------------------------------------------------------------------
// The preference on, and the both-folders choice
// ---------------------------------------------------------------------------

/// Turning the preference on carries each folder that is on to the one that serves its
/// harnesses now (spec Q26). One that still serves harnesses is already that, so the
/// both-folders choice never turns the other shared folder on beside it. A key an older
/// version stored for a retired harness is left to the redeploy.
#[test]
fn turning_the_preference_on_carries_each_folder_to_the_one_that_serves_it() {
    use SharedFolder::{Agents, Claude};
    for (choice, before, after) in [
        (
            Agents,
            r#"["pi","antigravity","claude_code"]"#,
            r#"["agents_skills","antigravity","claude_code"]"#,
        ),
        (Agents, r#"["cortex_code"]"#, r#"["claude_code"]"#),
        (Agents, r#"["cursor"]"#, r#"["agents_skills"]"#),
        (Claude, r#"["cursor"]"#, r#"["claude_code"]"#),
        // Goose's own folder, and Goose reads both.
        (Claude, r#"["agents_skills"]"#, r#"["agents_skills"]"#),
        (
            Agents,
            r#"["clawdbot","pi"]"#,
            r#"["clawdbot","agents_skills"]"#,
        ),
        (Agents, "[]", "[]"),
    ] {
        let machine = Machine::new(&["claude_code", "goose", "pi"], Some(before));
        test_placement::prefer_shared_folders(&machine.store, false);
        save_both_folders(&machine.store, choice).unwrap();

        machine.turn_on();

        assert!(machine.prefers_shared());
        assert_eq!(
            machine.stored().as_deref(),
            Some(after),
            "{choice:?} {before}"
        );
    }
}

/// The both-folders choice says where a harness that reads both belongs. It turns no
/// folder on or off in either direction: Cursor goes on reading the one that is on. An
/// older version's row, which names Cursor, keeps the folder it meant.
#[test]
fn the_both_folders_choice_turns_no_folder_on_or_off() {
    use SharedFolder::{Agents, Claude};
    for (from, to) in [(Agents, Claude), (Claude, Agents)] {
        for on in ["agents_skills", "claude_code"] {
            let stored = format!(r#"["{on}"]"#);
            let machine = Machine::new(&["cursor", "pi", "claude_code"], Some(&stored));
            save_both_folders(&machine.store, from).unwrap();
            let before = machine.targets().unwrap();

            save_both_folders(&machine.store, to).unwrap();

            let saved = placement_settings(&machine.store).unwrap();
            assert_eq!(saved.both_folders(), to);
            assert_eq!(machine.targets().unwrap(), before, "{from:?} → {to:?}");
            assert_eq!(before, [on]);
        }
    }

    let machine = Machine::new(&["cursor"], None);
    machine.set("global_selected_tools_v1", r#"["cursor"]"#);
    assert_eq!(machine.targets().unwrap(), ["agents_skills"]);
    save_both_folders(&machine.store, Claude).unwrap();
    assert_eq!(machine.targets().unwrap(), ["agents_skills"]);
}

// ---------------------------------------------------------------------------
// What was never chosen
// ---------------------------------------------------------------------------

/// "Never chosen" and "nowhere" are different, and neither becomes the other: only an
/// answered question makes an unconfigured selection an explicit one.
#[test]
fn an_unconfigured_selection_is_made_only_by_an_answer() {
    let machine = Machine::new(&[], None);
    machine.turn_off(&[]).unwrap();
    machine.turn_on();
    save_both_folders(&machine.store, SharedFolder::Claude).unwrap();
    assert_eq!(machine.stored(), None);

    let machine = Machine::new(&["codex", "pi"], None);
    save_both_folders(&machine.store, SharedFolder::Agents).unwrap();
    assert_eq!(machine.stored(), None);
    let catalog = machine.catalog();
    assert_eq!(catalog.selection, FolderSelectionState::Unconfigured);
    assert_eq!(machine.asked(), [("codex", "agents_skills"), ("pi", "pi")]);
    machine.turn_off(&[("codex", false), ("pi", true)]).unwrap();
    assert_eq!(machine.stored().as_deref(), Some(r#"["pi"]"#));

    let machine = Machine::new(&["codex", "pi"], Some("[]"));
    assert!(machine.asked().is_empty());
    machine.turn_off(&[]).unwrap();
    assert_eq!(machine.stored().as_deref(), Some("[]"));
    save_both_folders(&machine.store, SharedFolder::Claude).unwrap();
    assert_eq!(machine.stored().as_deref(), Some("[]"));
}

/// A selection that cannot be read is replaced by a new one, never guessed: the other
/// saves leave it, and a deploy goes on being refused.
#[test]
fn an_unreadable_selection_stays_a_refusal_until_a_selection_is_saved() {
    let machine = Machine::new(&["codex", "pi"], Some("not json"));
    let catalog = machine.catalog();
    assert_eq!(catalog.selection, FolderSelectionState::Corrupt);
    assert!(catalog.folders.iter().all(|card| !card.on));
    assert!(catalog.own_folder_choices.is_empty());

    machine.turn_off(&[]).unwrap();
    save_both_folders(&machine.store, SharedFolder::Claude).unwrap();
    machine.turn_on();
    assert_eq!(machine.stored().as_deref(), Some("not json"));
    assert!(matches!(
        refused(machine.targets().map(|_| ())),
        SignalError::SettingCorrupt { .. }
    ));

    save_folder_selection(&machine.store, &["agents_skills".to_string()]).unwrap();
    assert_eq!(machine.targets().unwrap(), ["agents_skills"]);
}

// ---------------------------------------------------------------------------
// The cards' switches
// ---------------------------------------------------------------------------

/// The cards that are on, and nothing else: the import's scan setting is not a part of
/// it, and a harness's key is not a folder's while another folder serves it.
#[test]
fn the_folders_that_are_on_are_saved_as_named() {
    let machine = Machine::new(&["pi", "claude_code"], Some(r#"["clawdbot"]"#));
    machine.set("scan_selected_tools_only", "false");
    let save = |folders: &[&str]| {
        let folders: Vec<String> = folders.iter().map(|f| f.to_string()).collect();
        save_folder_selection(&machine.store, &folders)
    };

    save(&["claude_code", "openclaw", "antigravity"]).unwrap();
    let stored = r#"["claude_code","clawdbot","antigravity"]"#;
    assert_eq!(machine.stored().as_deref(), Some(stored));
    assert_eq!(onboarding_scan_selection(&machine.store).unwrap(), None);

    for unknown in ["pi", "ghost", "zed"] {
        assert_eq!(
            refused(save(&["claude_code", unknown])),
            SignalError::NotFound {
                kind: "folder".into(),
                id: unknown.into()
            }
        );
        assert_eq!(machine.stored().as_deref(), Some(stored));
    }

    save(&[]).unwrap();
    assert_eq!(machine.stored().as_deref(), Some("[]"));
    assert!(machine.targets().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Saving is not applying
// ---------------------------------------------------------------------------

/// Every table but `settings`, row by row, and every entry under `root`.
fn everything_else(db: &Path, root: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name <> 'settings' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut all = Vec::new();
    for table in tables {
        let mut statement = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = statement.column_count();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<rusqlite::types::Value> =
                (0..columns).map(|i| row.get(i).unwrap()).collect();
            all.push(format!("{table} {values:?}"));
        }
    }
    for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
        let entry = entry.unwrap();
        let meta = entry.path().symlink_metadata().unwrap();
        all.push(format!("{:?} {:?}", entry.path(), meta.modified().unwrap()));
    }
    all
}

/// No save moves, deploys, removes or re-records anything, finishes a move already
/// journaled, or needs a project's folder.
#[test]
fn a_save_touches_nothing_but_the_settings() {
    let machine = Machine::new(&["codex", "pi", "claude_code"], None);
    let copy = machine.roots.home.join(".pi/agent/skills/alpha");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("SKILL.md"), "alpha").unwrap();
    let hash = content_identity::read(Source::Directory(&copy)).unwrap();
    let entry = redeploy::JournaledEntry::of(&copy).unwrap().unwrap();
    let db = machine.dir.path().join("test.db");
    let gone = machine.dir.path().join("unmounted");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO skills (id, name, source_type, central_path, created_at, updated_at, last_seen_at, status)
           VALUES ('alpha', 'alpha', 'imported', '{library}', 1, 1, 1, 'ok');
         INSERT INTO skill_targets (id, skill_id, tool, target_path, mode, status, synced_at, content_hash)
           VALUES ('row', 'alpha', 'pi', '{copy}', 'copy', 'ok', 1, '{hash}');
         INSERT INTO projects (id, path, created_at, updated_at) VALUES ('p', '{gone}', 1, 1);
         INSERT INTO project_tools (id, project_id, tool) VALUES ('pt', 'p', 'pi');
         INSERT INTO project_skill_assignments (id, project_id, skill_id, tool, mode, status, created_at)
           VALUES ('a', 'p', 'alpha', 'pi', 'symlink', 'synced', 1);
         INSERT INTO redeploy_journal (id, row_id, skill_id, tool, old_path, old_entry, new_path, new_entry, state, created_at)
           VALUES ('j', 'row', 'alpha', 'pi', '{old}', '{entry}', '{copy}', 'new', 'pending', 1);",
        entry = serde_json::to_string(&entry).unwrap(),
        old = machine.roots.home.join("gone/alpha").display(),
        library = machine.dir.path().join("library/alpha").display(),
        copy = copy.display(),
        gone = gone.display(),
    ))
    .unwrap();
    drop(conn);
    let before = everything_else(&db, &machine.roots.home);

    machine
        .turn_off(&[("codex", true), ("pi", false), ("claude_code", true)])
        .unwrap();
    save_both_folders(&machine.store, SharedFolder::Claude).unwrap();
    machine.turn_on();
    save_folder_selection(&machine.store, &[]).unwrap();

    assert_eq!(everything_else(&db, &machine.roots.home), before);

    // The journaled move is one the app would finish: nothing but the saves left it.
    let library = machine.dir.path().join("library");
    let finished = redeploy::finish_journal(&machine.store, &machine.roots, &library, 2);
    assert_eq!(finished.unwrap().unwrap().journal.len(), 1);
    assert!(machine.store.list_redeploy_journal().unwrap().is_empty());
}

/// The preference and the selection that goes with it are saved together or not at all.
#[test]
fn a_failed_save_leaves_the_preference_and_the_selection_as_they_were() {
    let stored = r#"["agents_skills"]"#;
    let machine = Machine::new(&["pi"], Some(stored));
    rusqlite::Connection::open(machine.dir.path().join("test.db"))
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER refuse BEFORE UPDATE ON settings WHEN NEW.key = '{SELECTION}'
             BEGIN SELECT RAISE(ABORT, 'refused'); END;"
        ))
        .unwrap();

    machine.turn_off(&[("pi", true)]).unwrap_err();

    assert!(machine.prefers_shared());
    assert_eq!(machine.stored().as_deref(), Some(stored));
}

/// An operation reads the preference and the selection under the guard it mutates
/// under, so a save waits for it; the harness-keyed save writes the same selection.
#[test]
fn a_save_waits_for_the_mutation_in_flight() {
    let machine = Machine::new(&["pi"], Some("[]"));
    let saves: [&(dyn Fn() + Sync); 2] = [&|| machine.turn_off(&[]).unwrap(), &|| {
        let update = SettingUpdate::GlobalToolConfig {
            selected_tools: vec!["pi".into()],
            scan_selected_only: true,
        };
        apply_setting(
            &machine.store,
            &MemoryStore::new(),
            machine.dir.path(),
            update,
        )
        .unwrap();
    }];
    for save in saves {
        std::thread::scope(|scope| {
            let saving = mutation_guard::serialized(|| {
                let saving = scope.spawn(save);
                std::thread::sleep(Duration::from_millis(100));
                assert!(!saving.is_finished(), "it waits");
                saving
            });
            saving.join().unwrap();
        });
    }
}

/// Whoever reads the folder settings outside the guard gets those of one moment: a save
/// landing between two reads would pair a preference with another one's selection. Here
/// `pi` would read as `~/.agents/skills`, which neither state has on.
#[test]
fn a_reader_beside_a_save_sees_all_of_it_or_none() {
    type Reader = fn(&Machine) -> String;
    let readers: [(&str, Reader); 4] = [
        ("catalog", |m| format!("{:?}", m.catalog())),
        ("settings", |m| {
            let settings = load_settings(&m.store, &MemoryStore::new(), m.dir.path());
            format!("{:?}", settings.unwrap())
        }),
        ("targets", |m| format!("{:?}", m.targets().unwrap())),
        ("scan", |m| {
            format!("{:?}", onboarding_scan_selection(&m.store).unwrap())
        }),
    ];
    let mut mixed = Vec::new();
    for (name, read) in readers {
        let machine = Machine::new(&["codex", "pi"], Some(r#"["claude_code"]"#));
        let before = read(&machine);
        let (store, roots) = (machine.store.clone(), machine.roots.clone());
        settings_read_hook::after_read_of("prefer_shared_folders", move || {
            let off = SharedFolderPreferenceSave::Off { answers: vec![] };
            save_shared_folder_preference(&store, &roots, off).unwrap();
            save_folder_selection(&store, &["pi".to_string()]).unwrap();
        });

        let beside = read(&machine);

        let after = read(&machine);
        assert_ne!(before, after, "{name}: the save landed");
        if beside != before && beside != after {
            mixed.push(name);
        }
    }
    assert!(mixed.is_empty(), "{mixed:?}");
}

// ---------------------------------------------------------------------------
// The catalog
// ---------------------------------------------------------------------------

/// The operator's machine with Cursor, Cortex Code and the reader-only Zed and fx
/// beside it, both shared folders on.
#[test]
fn a_card_names_everyone_who_sees_its_folder() {
    let machine = Machine::new(
        &[
            "claude_code",
            "codex",
            "pi",
            "cursor",
            "cortex_code",
            "zed",
            "fx",
        ],
        Some(r#"["agents_skills","claude_code"]"#),
    );
    // The folder's own presence makes it no harness.
    std::fs::create_dir_all(machine.roots.home.join(".agents/skills")).unwrap();

    let catalog = machine.catalog();

    assert_eq!(catalog.selection, FolderSelectionState::Configured);
    let card = |key: &str| catalog.folders.iter().find(|card| card.key == key).unwrap();
    let agents = card("agents_skills");
    assert_eq!(
        (agents.path.as_str(), agents.on),
        ("~/.agents/skills", true)
    );
    assert_eq!(agents.served, ["cursor", "codex", "pi"]);
    assert!(agents.readers.is_empty());
    assert_eq!(agents.reader_only, ["zed", "fx"]);
    for key in ["goose", "warp"] {
        assert!(agents.undetected.contains(&key), "{key}");
    }
    assert!(!agents.undetected.contains(&"agents_skills"));

    let claude = card("claude_code");
    assert_eq!(claude.served, ["claude_code", "cortex_code"]);
    assert_eq!(claude.readers, ["cursor", "fx"]);
    assert_eq!(claude.undetected, ["neovate"]);

    let antigravity = card("antigravity");
    assert!(!antigravity.on && antigravity.served.is_empty());
    assert_eq!(antigravity.undetected, ["antigravity"]);
    assert!(catalog.folders.iter().all(|card| card.key != "pi"));

    let twice = |catalog: &GlobalFolderCatalog| -> Vec<_> {
        let lines = catalog.seen_twice.iter();
        lines
            .map(|line| (line.harness, line.folders.clone(), line.behaviour))
            .collect()
    };
    let both = vec!["agents_skills", "claude_code"];
    assert_eq!(
        twice(&catalog),
        [
            ("cursor", both.clone(), DuplicateBehaviour::ShowsAll),
            ("fx", both, DuplicateBehaviour::LoadsNone),
        ]
    );

    save_folder_selection(&machine.store, &["agents_skills".to_string()]).unwrap();
    assert!(twice(&machine.catalog()).is_empty());

    // Both folders are on, and nothing is deployed to the one that serves nobody here.
    let machine = Machine::new(&["cursor"], Some(r#"["agents_skills","claude_code"]"#));
    assert!(twice(&machine.catalog()).is_empty());
}

/// With the preference off each harness has its own card, and the duplicates are those
/// of the folders that are on: a harness that reads its own and the shared one.
#[test]
fn with_the_preference_off_a_harness_sees_its_own_folder_and_the_shared_one() {
    let machine = Machine::new(&["pi", "codex"], Some(r#"["pi","agents_skills"]"#));
    test_placement::prefer_shared_folders(&machine.store, false);
    let catalog = machine.catalog();
    let agents = &catalog.folders.iter().find(|c| c.key == "agents_skills");
    let agents = agents.unwrap();
    assert_eq!(
        (&agents.served[..], &agents.readers[..]),
        (&["codex"][..], &["pi"][..])
    );
    assert_eq!(catalog.seen_twice.len(), 1);
    assert_eq!(catalog.seen_twice[0].harness, "pi");
    assert_eq!(catalog.seen_twice[0].folders, ["agents_skills", "pi"]);
}

/// A harness's own copy that wins over the shared one hides what changes there: known
/// of Amp and Command Code, the other way round for Gemini CLI, not known for Droid.
/// With only the two shared folders on, neither copy is its own.
#[test]
fn a_harness_whose_own_copy_wins_is_told_apart() {
    let installed = ["amp", "command_code", "gemini_cli", "droid", "claude_code"];
    let machine = Machine::new(
        &installed,
        Some(r#"["agents_skills","claude_code","amp","command_code","gemini_cli","droid"]"#),
    );
    test_placement::prefer_shared_folders(&machine.store, false);
    std::fs::create_dir_all(machine.roots.home.join(".agents")).unwrap();
    let wins = |machine: &Machine| -> Vec<_> {
        let lines = machine.catalog().seen_twice.into_iter();
        lines
            .map(|line| {
                assert_eq!(line.behaviour, DuplicateBehaviour::Shadows);
                (line.harness, line.own_copy_wins)
            })
            .collect()
    };
    assert_eq!(
        wins(&machine),
        [
            ("amp", true),
            ("command_code", true),
            ("gemini_cli", false),
            ("droid", false)
        ]
    );

    test_placement::prefer_shared_folders(&machine.store, true);
    let shared = ["agents_skills", "claude_code"].map(String::from);
    save_folder_selection(&machine.store, &shared).unwrap();
    assert_eq!(wins(&machine), [("amp", false)]);
}

/// Deep Agents Code reads both shared folders and loads no link out of them, which is
/// what is deployed there: it sees none of it, and nothing twice. Were the folder
/// deployed into as copies, it would.
#[test]
fn a_harness_that_loads_no_links_is_no_reader_of_a_folder_of_links() {
    let machine = Machine::new(
        &["codex", "claude_code", "deep_agents_code"],
        Some(r#"["agents_skills","claude_code","deep_agents_code"]"#),
    );
    for prefer in [true, false] {
        test_placement::prefer_shared_folders(&machine.store, prefer);
        let catalog = machine.catalog();
        for card in &catalog.folders {
            let own = card.key == "deep_agents_code";
            assert_eq!(card.served.contains(&"deep_agents_code"), own);
            assert!(!card.readers.contains(&"deep_agents_code"), "{}", card.key);
        }
        assert!(catalog.seen_twice.is_empty(), "{:?}", catalog.seen_twice);
    }

    let mut claude = adapter_by_key("claude_code").unwrap().clone();
    claude.supports_symlink = false;
    test_overrides::shadow(claude);
    let catalog = machine.catalog();
    let card = catalog.folders.iter().find(|c| c.key == "claude_code");
    assert_eq!(card.unwrap().readers, ["deep_agents_code"]);
    assert_eq!(catalog.seen_twice.len(), 1);
    assert_eq!(
        catalog.seen_twice[0].folders,
        ["claude_code", "deep_agents_code"]
    );
}
