//! Cases of the one-live-place rule no operation test pins (`tests/unmoved_rows.rs` has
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
    let cases: [Case; 8] = [
        (
            "what another row recorded in a harness's own folder is a place it has",
            Claude,
            &["amp", "claude_code", "kimi_cli"],
            &[
                ("amp", ".config/agents/skills/renamed", false),
                ("kimi_cli", ".config/agents/skills/alpha", true),
            ],
            ("claude_code", ".claude/skills/alpha"),
            Some(".config/agents/skills/alpha"),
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
            "its own folder now is no second place to it while nothing is there",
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
            "a harness that is not detected is given nothing",
            Agents,
            &["codex"],
            &[("pi", PI, true)],
            ("agents_skills", AGENTS),
            None,
        ),
        (
            "nor is a place of another harness one of its own",
            Agents,
            &["codex", "pi"],
            &[("pi", PI, true), ("codex", ".codex/skills/alpha", false)],
            ("codex", ".codex/skills/alpha"),
            None,
        ),
        (
            "another name in the same folder is another place",
            Agents,
            &["pi"],
            &[("pi", ".pi/agent/skills/renamed", true)],
            ("pi", PI),
            Some(".pi/agent/skills/renamed"),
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
        let places = LivePlaces::of(&layout, &rows, &[]);
        let held = places.holding(key, &at(destination), &Deployed::none());
        assert_eq!(held.map(Path::to_path_buf), holder.map(at), "{case}");
    }
}
