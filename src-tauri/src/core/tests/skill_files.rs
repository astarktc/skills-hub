use std::fs;

use super::*;

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, content) in files {
        let at = root.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, content).unwrap();
    }
}

/// The occupant's files compared with the skill's by path and bytes, then
/// the skill's files it lacks.
#[test]
fn an_occupants_files_are_compared_with_the_skill() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    write(
        &occupant,
        &[
            ("SKILL.md", "theirs"),
            ("notes.md", "same"),
            ("notes..md", "same"),
            ("extra.txt", "x"),
        ],
    );
    write(
        &skill,
        &[
            ("SKILL.md", "ours"),
            ("notes.md", "same"),
            ("notes..md", "same"),
            ("scripts/run.sh", "echo"),
        ],
    );

    let listing = list_occupant_files(&occupant, Some(&skill)).unwrap();
    assert!(!listing.truncated);
    let entries = listing.entries;
    let compared: Vec<(&str, FileComparison)> = entries
        .iter()
        .map(|e| (e.path.as_str(), e.compared))
        .collect();
    assert_eq!(
        compared,
        vec![
            ("SKILL.md", FileComparison::Changed),
            ("extra.txt", FileComparison::OnlyHere),
            ("notes..md", FileComparison::Same),
            ("notes.md", FileComparison::Same),
            ("scripts/run.sh", FileComparison::OnlyInSkill),
        ]
    );

    let file = read_occupant_file(&occupant, Some(&skill), "SKILL.md").unwrap();
    assert_eq!(file.occupant.as_deref(), Some("theirs"));
    assert_eq!(file.skill.as_deref(), Some("ours"));
    let missing = read_occupant_file(&occupant, Some(&skill), "extra.txt").unwrap();
    assert_eq!(missing.skill, None);
    assert!(read_occupant_file(&occupant, Some(&skill), "../skill/SKILL.md").is_err());
}

/// Without a skill copy to compare with, every file is the occupant's alone.
#[test]
fn without_the_skill_every_file_is_the_occupants() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    write(&occupant, &[("SKILL.md", "theirs")]);
    let entries = list_occupant_files(&occupant, None).unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].compared, FileComparison::OnlyHere);
}

/// Past the listing's bound the occupant still has the skill's files: each is
/// probed directly, never reported missing, and the listing says it is cut.
#[test]
fn a_bounded_listing_never_reports_an_existing_file_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    let names: Vec<String> = (0..=OCCUPANT_FILES_MAX)
        .map(|i| format!("f{i:04}.md"))
        .collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "same")).collect();
    write(&occupant, &files);
    write(&skill, &files);

    let listing = list_occupant_files(&occupant, Some(&skill)).unwrap();
    assert!(listing.truncated);
    assert_eq!(listing.entries.len(), OCCUPANT_FILES_MAX + 1);
    assert!(listing
        .entries
        .iter()
        .all(|e| e.compared == FileComparison::Same));

    // Exactly at the bound nothing is cut.
    fs::remove_file(occupant.join("f0000.md")).unwrap();
    let listing = list_occupant_files(&occupant, Some(&skill)).unwrap();
    assert!(!listing.truncated);
    let missing: Vec<&str> = listing
        .entries
        .iter()
        .filter(|e| e.compared == FileComparison::OnlyInSkill)
        .map(|e| e.path.as_str())
        .collect();
    assert_eq!(missing, vec!["f0000.md"]);
}

/// The probe for a skill file keeps `read_file`'s containment: a link in the
/// occupant leading out of it is not the occupant's file.
#[cfg(unix)]
#[test]
fn the_probe_never_follows_a_link_out_of_the_occupant() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    write(&occupant, &[("SKILL.md", "theirs")]);
    write(&skill, &[("SKILL.md", "ours"), ("notes.md", "n")]);
    std::os::unix::fs::symlink(skill.join("notes.md"), occupant.join("notes.md")).unwrap();

    let entries = list_occupant_files(&occupant, Some(&skill))
        .unwrap()
        .entries;
    let notes = entries.iter().find(|e| e.path == "notes.md").unwrap();
    assert_eq!(notes.compared, FileComparison::OnlyInSkill);
}

/// Byte equality streams: same length with different bytes (past one buffer)
/// is changed, equal bytes are the same, and a different length is decided
/// without opening either file.
#[test]
fn same_bytes_compares_by_length_then_streamed_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let big = vec![7u8; 200 * 1024];
    let mut other = big.clone();
    *other.last_mut().unwrap() = 8;
    fs::write(&a, &big).unwrap();
    fs::write(&b, &other).unwrap();
    assert!(!same_bytes(&a, &b).unwrap());
    fs::write(&b, &big).unwrap();
    assert!(same_bytes(&a, &b).unwrap());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Unreadable: equal lengths must open it (an error); different
        // lengths never do.
        fs::set_permissions(&b, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&b).is_err() {
            assert!(same_bytes(&a, &b).is_err());
            fs::write(&a, b"short").unwrap();
            assert!(!same_bytes(&a, &b).unwrap());
        }
        fs::set_permissions(&b, fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// A skill file the view cannot show (over the display limit, not text) is a
/// failed read, never the absent side a diff would call "only here".
#[test]
fn an_unreadable_skill_file_is_a_failure_never_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    write(&occupant, &[("SKILL.md", "theirs")]);
    fs::create_dir_all(&skill).unwrap();
    for bytes in [vec![b'a'; 2 * 1024 * 1024], vec![0xff, 0xfe, 0x00, 0x80]] {
        fs::write(skill.join("SKILL.md"), bytes).unwrap();
        assert!(read_occupant_file(&occupant, Some(&skill), "SKILL.md").is_err());
    }
}

/// A skill folder that cannot be listed fails the comparison: the occupant's
/// files are never called "only here" for it.
#[cfg(unix)]
#[test]
fn a_skill_that_cannot_be_listed_fails_the_comparison() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    write(&occupant, &[("sub/x.md", "x")]);
    write(&skill, &[("sub/x.md", "x")]);
    let mode = |mode| fs::set_permissions(skill.join("sub"), fs::Permissions::from_mode(mode));
    mode(0o000).unwrap();
    let premise = fs::read_dir(skill.join("sub")).is_err();
    let listing = list_occupant_files(&occupant, Some(&skill));
    mode(0o755).unwrap();
    // Root reads it anyway: nothing to assert there.
    assert!(listing.is_err() || !premise);
}

/// The wire spells a nested path with `/` on every platform (the frontend
/// splits on it), in both listings, and the reads take that spelling back.
#[test]
fn a_nested_file_is_listed_and_read_by_its_slash_separated_path() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    write(&occupant, &[("scripts/lib/run.sh", "theirs")]);
    write(
        &skill,
        &[("scripts/lib/run.sh", "ours"), ("docs/a.md", "a")],
    );

    let listed: Vec<String> = list_files(&skill)
        .unwrap()
        .into_iter()
        .map(|file| file.path)
        .collect();
    assert_eq!(listed, ["docs/a.md", "scripts/lib/run.sh"]);
    let compared: Vec<(String, FileComparison)> = list_occupant_files(&occupant, Some(&skill))
        .unwrap()
        .entries
        .into_iter()
        .map(|file| (file.path, file.compared))
        .collect();
    assert_eq!(
        compared,
        [
            ("scripts/lib/run.sh".to_string(), FileComparison::Changed),
            ("docs/a.md".to_string(), FileComparison::OnlyInSkill),
        ]
    );
    assert_eq!(read_file(&skill, "scripts/lib/run.sh").unwrap(), "ours");
    let both = read_occupant_file(&occupant, Some(&skill), "scripts/lib/run.sh").unwrap();
    assert_eq!(both.occupant.as_deref(), Some("theirs"));
    assert_eq!(both.skill.as_deref(), Some("ours"));
}

/// The listing's mark and the open file agree on whether the skill has a
/// file: one the skill holds as a link inside itself is compared, as the
/// read shows it, never "only here".
#[cfg(unix)]
#[test]
fn a_file_the_skill_holds_as_a_link_is_compared_not_only_here() {
    let tmp = tempfile::tempdir().unwrap();
    let occupant = tmp.path().join("occupant");
    let skill = tmp.path().join("skill");
    write(&occupant, &[("CLAUDE.md", "text")]);
    write(&skill, &[("AGENTS.md", "text")]);
    std::os::unix::fs::symlink("AGENTS.md", skill.join("CLAUDE.md")).unwrap();

    let entries = list_occupant_files(&occupant, Some(&skill))
        .unwrap()
        .entries;
    let read = read_occupant_file(&occupant, Some(&skill), "CLAUDE.md").unwrap();
    assert_eq!(read.skill.as_deref(), Some("text"));
    let claude = entries.iter().find(|e| e.path == "CLAUDE.md").unwrap();
    assert_eq!(claude.compared, FileComparison::Same);
}
