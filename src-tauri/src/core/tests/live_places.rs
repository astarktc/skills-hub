//! Cases of the rule about waiting moves no operation test pins (`tests/unmoved_rows.rs` has
//! those): the predicate over recorded places, with no operation around it.

use std::fs;
use std::path::{Path, PathBuf};

use super::LivePlaces;
use crate::core::environment::HostRoots;
use crate::core::ownership::Deployed;
use crate::core::placement::{place, InstalledSet, PlacementScope};
use crate::core::settings::{test_placement::shared_folders, SharedFolder};
use crate::core::skill_store::SkillTargetRecord;
use crate::core::sync_status::{SyncMode, SyncStatus};

/// Each row: what is installed, the rows as (key, place, whether something is there),
/// the write as (key, place), and the place that holds it back.
#[test]
fn a_write_is_held_by_what_the_rows_recorded() {
    use SharedFolder::{Agents, Claude};
    const AGENTS: &str = ".agents/skills/alpha";
    const KILO_OLD: &str = ".kilocode/skills/alpha";
    const PI: &str = ".pi/agent/skills/alpha";
    type Case<'a> = (
        &'a str,
        SharedFolder,
        &'a [&'a str],
        &'a [(&'a str, &'a str, bool)],
        (&'a str, &'a str),
        Option<&'a str>,
    );
    let cases: [Case; 9] = [
        (
            "a Deployment in Amp's own folder that belongs elsewhere is not Amp's to wait for",
            Claude,
            &["amp", "claude_code", "kimi_cli"],
            &[
                ("amp", ".config/agents/skills/renamed", false),
                ("kimi_cli", ".config/agents/skills/alpha", true),
            ],
            ("claude_code", ".claude/skills/alpha"),
            None,
        ),
        (
            "a row written where it would wait, while the skill is live where it belongs",
            Agents,
            &["agents_skills", "kilo_code"],
            &[
                ("kilo_code", KILO_OLD, false),
                ("agents_skills", AGENTS, true),
            ],
            ("kilo_code", ".kilo/skills/alpha"),
            Some(AGENTS),
        ),
        (
            "a corrected row is where it was recorded, not in its harness's folder now",
            Agents,
            &["kilo_code"],
            &[("kilo_code", KILO_OLD, true)],
            ("agents_skills", AGENTS),
            Some(KILO_OLD),
        ),
        (
            "nothing at a corrected row's old place holds nothing",
            Agents,
            &["kilo_code"],
            &[("kilo_code", KILO_OLD, false)],
            ("agents_skills", AGENTS),
            None,
        ),
        (
            "nothing at the recorded place holds nothing",
            Agents,
            &["pi"],
            &[("pi", PI, false)],
            ("agents_skills", AGENTS),
            None,
        ),
        (
            "the redeploy moves no row of a harness that is not detected",
            Agents,
            &["codex"],
            &[("pi", PI, true)],
            ("agents_skills", AGENTS),
            None,
        ),
        (
            "a row written at its old place waits only for what is live where it belongs",
            Agents,
            &["codex", "pi"],
            &[("pi", PI, true), ("codex", ".codex/skills/alpha", false)],
            ("codex", ".codex/skills/alpha"),
            None,
        ),
        (
            "another name in its folder is neither its old place nor where it belongs",
            Agents,
            &["pi"],
            &[("pi", ".pi/agent/skills/renamed", true)],
            ("pi", PI),
            None,
        ),
        (
            "a place under a folder that is gone is still told from another",
            Agents,
            &["claude_code", "pi"],
            &[("pi", PI, false), ("agents_skills", AGENTS, true)],
            ("claude_code", ".claude/skills/alpha"),
            None,
        ),
    ];
    for (case, both_folders, installed, rows, (key, destination), holder) in cases {
        let home = tempfile::tempdir().unwrap();
        let at = |rel: &str| -> PathBuf {
            let mut path = home.path().to_path_buf();
            path.extend(rel.split('/'));
            path
        };
        let rows: Vec<SkillTargetRecord> = rows
            .iter()
            .map(|(key, rel, there)| {
                if *there {
                    fs::create_dir_all(at(rel)).unwrap();
                }
                SkillTargetRecord {
                    id: key.to_string(),
                    skill_id: "alpha".into(),
                    tool: key.to_string(),
                    target_path: at(rel).to_string_lossy().into_owned(),
                    mode: SyncMode::Symlink,
                    status: SyncStatus::Synced,
                    last_error: None,
                    synced_at: Some(1),
                    content_hash: None,
                }
            })
            .collect();
        let roots = &HostRoots::under_home(home.path());
        let settings = &shared_folders(both_folders);
        let layout = place(
            PlacementScope::Global { roots, settings },
            &InstalledSet::from_keys(installed.iter().copied()),
        );
        let places = LivePlaces::of(&layout, "alpha", &[], &rows, &[]);
        let held = places.holding(key, &at(destination), &Deployed::none());
        assert_eq!(held.map(Path::to_path_buf), holder.map(at), "{case}");
    }
}

/// A folder is the one its links lead to, before any of it exists: a chain of links, a
/// relative one and a `..` are followed. One that leads nowhere that can be told may be
/// any folder, so it withholds. (Links: Unix only, where a test may make them.)
#[cfg(unix)]
#[test]
fn a_waiting_place_is_known_through_links_that_lead_to_nothing_yet() {
    use std::os::unix::fs::symlink;
    let claude = ".claude/skills";
    for (leads, held) in [
        ("../../.claude/skills", true),
        ("../../gone/../.claude/./skills", true),
        ("../../hop", true),
        ("../../.claude/other", false),
        // To itself: it cannot be told where.
        ("skills", true),
    ] {
        let home = tempfile::tempdir().unwrap();
        // As the walk spells it: a temp folder can be behind a link of its own.
        let root = home.path().canonicalize().unwrap();
        fs::create_dir_all(root.join(".pi/agent")).unwrap();
        fs::create_dir_all(root.join(".agents/skills/alpha")).unwrap();
        symlink(root.join(claude), root.join("hop")).unwrap();
        symlink(leads, root.join(".pi/agent/skills")).unwrap();
        let row = |key: &str, rel: &str| SkillTargetRecord {
            id: key.into(),
            skill_id: "alpha".into(),
            tool: key.into(),
            target_path: root.join(rel).to_string_lossy().into_owned(),
            mode: SyncMode::Symlink,
            status: SyncStatus::Synced,
            last_error: None,
            synced_at: Some(1),
            content_hash: None,
        };
        let rows = [
            row("agents_skills", ".agents/skills/alpha"),
            row("pi", ".pi/agent/skills/alpha"),
        ];
        let roots = &HostRoots::under_home(&root);
        let settings = &shared_folders(SharedFolder::Agents);
        let layout = place(
            PlacementScope::Global { roots, settings },
            &InstalledSet::from_keys(["claude_code", "pi"]),
        );
        let places = LivePlaces::of(&layout, "alpha", &[], &rows, &[]);
        let destination = root.join(claude).join("alpha");
        let holder = places.holding("claude_code", &destination, &Deployed::none());
        assert_eq!(holder.is_some(), held, "{leads}");
        // What is live where the write lands is not another place, whatever Pi's is.
        let mut rows = rows;
        rows[1].synced_at = None;
        let places = LivePlaces::of(&layout, "alpha", &[], &rows, &[]);
        let there = root.join(".agents/skills/alpha");
        let holder = places.holding("agents_skills", &there, &Deployed::none());
        assert_eq!(holder, None, "{leads}");
    }
}
