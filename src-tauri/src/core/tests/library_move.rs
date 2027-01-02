//! Tests for `core::library_move` — Move Library folder: admission, copy,
//! switch, re-point and clean, through its two entry points.
//!
//! Every case runs against a temp home / central dir / cache dir / DB, with
//! Tool and Project dirs outside the central dir (`central_repo_of`).
//! Installedness is faked through `mark_installed_in`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::core::environment::HostRoots;
use crate::core::errors::{LibraryDestinationRefusal, SignalError};
use crate::core::global_sync::{sync_skills_to_tools, BatchPolicy, BatchSkill};
use crate::core::installer::{install_local_skill, InstallerPaths};
use crate::core::library_move::{
    move_library, preview_library_move, CloudSyncProvider, LeftBehindReason, LibraryMoveReport,
    RelinkSkip, RelinkStatus, SkillMoveSkip, SkillMoveStatus,
};
use crate::core::project_sync::assign_skill_to_project_tools;
use crate::core::removal_fence::central_repo_of;
use crate::core::settings::resolve_central_repo_path;
use crate::core::skill_store::{ProjectRecord, ProjectToolRecord, SkillStore};
use crate::core::sync_status::SyncStatus;
use crate::core::tool_adapters::{adapter_by_key, mark_installed_in};

const NOW: i64 = 9_000;

struct Fixture {
    dir: tempfile::TempDir,
    paths: InstallerPaths,
    store: SkillStore,
    _sources: Vec<tempfile::TempDir>,
}

impl Fixture {
    fn home(&self) -> &Path {
        &self.paths.roots.home
    }
    fn dest(&self) -> PathBuf {
        self.dir.path().join("new-library")
    }
    fn install(&mut self, name: &str) -> String {
        let source = tempfile::tempdir().expect("source");
        fs::write(
            source.path().join("SKILL.md"),
            format!("---\nname: {name}\n---\nbody of {name}\n"),
        )
        .unwrap();
        fs::create_dir_all(source.path().join("refs")).unwrap();
        fs::write(source.path().join("refs/notes.md"), "notes").unwrap();
        let installed =
            install_local_skill(&self.paths, &self.store, source.path(), Some(name.into()))
                .expect("install");
        self._sources.push(source);
        installed.skill_id
    }
    fn central(&self, id: &str) -> PathBuf {
        PathBuf::from(
            self.store
                .get_skill_by_id(id)
                .unwrap()
                .unwrap()
                .central_path,
        )
    }
    fn sync(&self, id: &str, tools: &[&str]) {
        let skill = self.store.get_skill_by_id(id).unwrap().unwrap();
        let outcomes = sync_skills_to_tools(
            &self.paths.roots,
            &self.store,
            &self.paths.central_dir,
            &[BatchSkill {
                skill_id: skill.id,
                skill_name: skill.name,
                source_path: PathBuf::from(skill.central_path),
            }],
            &tools.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
            &BatchPolicy {
                overwrite: false,
                overwrite_if_same_content: true,
                overrides: Vec::new(),
            },
            NOW,
            |_| {},
        );
        assert!(!outcomes.is_empty());
    }
    fn project(&self, id: &str, tool: &str) -> PathBuf {
        let path = self.dir.path().join(format!("proj-{id}"));
        fs::create_dir_all(&path).unwrap();
        self.store
            .register_project(&ProjectRecord {
                id: id.into(),
                path: path.to_string_lossy().into_owned(),
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        self.store
            .add_project_tool(&ProjectToolRecord {
                id: format!("pt-{id}-{tool}"),
                project_id: id.into(),
                tool: tool.into(),
            })
            .unwrap();
        path
    }
    fn assign(&self, project_id: &str, skill_id: &str) {
        assign_skill_to_project_tools(
            &self.store,
            &self.paths.central_dir,
            &Default::default(),
            project_id,
            skill_id,
            NOW,
        )
        .expect("assign");
    }
    fn run(&self) -> LibraryMoveReport {
        move_library(&self.store, &self.paths, &self.dest(), NOW + 1, |_| {}).expect("move")
    }
    fn refusal(&self, dest: &Path) -> (LibraryDestinationRefusal, Option<String>) {
        let err =
            move_library(&self.store, &self.paths, dest, NOW + 1, |_| {}).expect_err("refused");
        match err.downcast_ref::<SignalError>() {
            Some(SignalError::LibraryDestinationRefused {
                reason, conflict, ..
            }) => (*reason, conflict.clone()),
            _ => panic!("expected a destination refusal, got {err:#}"),
        }
    }
}

fn fixture(tools: &[&str]) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = SkillStore::new(dir.path().join("test.db"));
    store.ensure_schema().expect("schema");
    // Each harness's own folder, unless a case says otherwise.
    crate::core::settings::test_placement::prefer_shared_folders(&store, false);
    let paths = InstallerPaths {
        roots: HostRoots::under_home(&dir.path().join("home")),
        central_dir: central_repo_of(&store),
        cache_dir: dir.path().join("cache"),
    };
    fs::create_dir_all(&paths.roots.home).unwrap();
    for tool in tools {
        mark_installed_in(&paths.roots, adapter_by_key(tool).expect("adapter"));
    }
    Fixture {
        dir,
        paths,
        store,
        _sources: Vec::new(),
    }
}

fn resolves_to(link: &Path, dir: &Path) -> bool {
    match (link.canonicalize(), dir.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Remove a directory link as itself (Windows needs `remove_dir` for one).
fn remove_link(path: &Path) {
    #[cfg(windows)]
    fs::remove_dir(path).unwrap();
    #[cfg(not(windows))]
    fs::remove_file(path).unwrap();
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

fn left_behind(report: &LibraryMoveReport, reason: LeftBehindReason) -> Vec<PathBuf> {
    report
        .left_behind
        .iter()
        .filter(|item| item.reason == reason)
        .map(|item| PathBuf::from(&item.path))
        .collect()
}

// ---------------------------------------------------------------------------
// Admission: each refusal is typed, and nothing is written.
// ---------------------------------------------------------------------------

/// A refused destination leaves every record, the setting and the disk as
/// they were.
fn assert_untouched(f: &Fixture, id: &str, before: &Path) {
    assert_eq!(f.central(id), before, "record unchanged");
    assert!(before.join("SKILL.md").is_file(), "old copy still there");
    assert!(
        f.store
            .get_skill_by_id(id)
            .unwrap()
            .is_some_and(|s| s.updated_at != NOW + 1),
        "record not rewritten"
    );
}

#[test]
fn refuses_a_relative_destination() {
    let mut f = fixture(&[]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let (reason, _) = f.refusal(Path::new("relative/library"));
    assert_eq!(reason, LibraryDestinationRefusal::NotAbsolute);
    let (reason, _) = f.refusal(&f.dir.path().join("x/../new-library"));
    assert_eq!(reason, LibraryDestinationRefusal::NotAbsolute);
    assert_untouched(&f, &id, &before);
}

#[test]
fn refuses_a_destination_inside_or_containing_the_library() {
    let mut f = fixture(&[]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let central = f.paths.central_dir.clone();

    for dest in [
        central.clone(),
        central.join("nested"),
        before.join("inside-a-copy"),
        f.dir.path().to_path_buf(),
    ] {
        let (reason, conflict) = f.refusal(&dest);
        assert_eq!(
            reason,
            LibraryDestinationRefusal::OverlapsLibrary,
            "{dest:?}"
        );
        assert!(conflict.is_some(), "{dest:?} names what it overlaps");
    }
    assert!(!central.join("nested").exists(), "nothing was created");
    assert_untouched(&f, &id, &before);
}

#[test]
fn refuses_a_destination_inside_a_harness_skills_dir() {
    let mut f = fixture(&["claude_code"]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let harness_dir = f.home().join(".claude/skills");
    let (reason, conflict) = f.refusal(&harness_dir.join("library"));
    assert_eq!(reason, LibraryDestinationRefusal::InsideHarnessDir);
    assert_eq!(
        conflict
            .map(PathBuf::from)
            .and_then(|p| p.canonicalize().ok()),
        harness_dir.canonicalize().ok()
    );
    // Not installed changes nothing: a harness's dir is never a Library.
    let (reason, _) = f.refusal(&f.home().join(".codex/skills/library"));
    assert_eq!(reason, LibraryDestinationRefusal::InsideHarnessDir);
    assert_untouched(&f, &id, &before);
}

/// Final release review (P2): a reader-only harness's own skills folder (fx's
/// `~/.fx/skills`) is a harness skills dir too, never a Library — preview and
/// move both refuse it, even empty and with the harness absent.
#[test]
fn refuses_a_reader_only_harness_skills_dir() {
    let mut f = fixture(&["claude_code"]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let fx_dir = f.home().join(".fx/skills");
    std::fs::create_dir_all(&fx_dir).unwrap();
    let (reason, _) = f.refusal(&fx_dir);
    assert_eq!(reason, LibraryDestinationRefusal::InsideHarnessDir);
    let preview = preview_library_move(&f.store, &f.paths, &fx_dir);
    assert!(preview.is_err(), "the preview refuses it too");
    assert_untouched(&f, &id, &before);
}

#[test]
fn refuses_a_destination_inside_a_project_skills_dir() {
    let mut f = fixture(&["claude_code"]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let project = f.project("p1", "claude_code");
    // The dir deployed to now, and those an unmoved Deployment may still be in:
    // Kilo's before its correction, a retired harness's.
    for dir in [".claude/skills", ".kilocode/skills", ".moltbot/skills"] {
        let (reason, _) = f.refusal(&project.join(dir).join("library"));
        assert_eq!(reason, LibraryDestinationRefusal::InsideProjectDir, "{dir}");
        assert_untouched(&f, &id, &before);
    }
}

#[test]
fn refuses_a_destination_inside_the_git_cache() {
    let mut f = fixture(&[]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let cache_root = f.paths.cache_dir.join("skills-hub-git-cache");
    fs::create_dir_all(&cache_root).unwrap();
    let (reason, _) = f.refusal(&cache_root.join("library"));
    assert_eq!(reason, LibraryDestinationRefusal::InsideGitCache);
    assert_untouched(&f, &id, &before);
}

#[test]
fn refuses_a_destination_that_is_not_empty() {
    let mut f = fixture(&[]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let dest = f.dest();
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("taxes.pdf"), "mine").unwrap();
    let (reason, _) = f.refusal(&dest);
    assert_eq!(reason, LibraryDestinationRefusal::NotEmpty);
    assert_eq!(fs::read_to_string(dest.join("taxes.pdf")).unwrap(), "mine");
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1, "nothing was added");
    // A file is not an empty folder either.
    let file = f.dir.path().join("a-file");
    fs::write(&file, "x").unwrap();
    assert_eq!(f.refusal(&file).0, LibraryDestinationRefusal::NotEmpty);
    assert_untouched(&f, &id, &before);
}

#[cfg(unix)]
#[test]
fn refuses_a_destination_that_is_not_writable() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = fixture(&[]);
    let id = f.install("alpha");
    let before = f.central(&id);
    let parent = f.dir.path().join("locked");
    fs::create_dir_all(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::create_dir(parent.join("probe")).is_ok() {
        return; // running as root: permissions are not enforced
    }
    let (reason, _) = f.refusal(&parent.join("library"));
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(reason, LibraryDestinationRefusal::NotWritable);
    assert_untouched(&f, &id, &before);
}

// ---------------------------------------------------------------------------
// Preview: the confirmation's facts, read-only.
// ---------------------------------------------------------------------------

#[test]
fn preview_counts_the_skills_and_writes_nothing() {
    let mut f = fixture(&[]);
    f.install("alpha");
    let gone = f.install("beta");
    fs::remove_dir_all(f.central(&gone)).unwrap();

    let preview = preview_library_move(&f.store, &f.paths, &f.dest()).expect("preview");

    assert_eq!(preview.skills, 1);
    assert_eq!(preview.missing, 1);
    assert!(preview.cloud_sync.is_none());
    assert!(!f.dest().exists(), "a preview creates nothing");
}

#[test]
fn preview_refuses_like_the_move() {
    let mut f = fixture(&[]);
    f.install("alpha");
    let err = preview_library_move(&f.store, &f.paths, &f.paths.central_dir.join("x"))
        .expect_err("refused");
    assert!(matches!(
        err.downcast_ref::<SignalError>(),
        Some(SignalError::LibraryDestinationRefused {
            reason: LibraryDestinationRefusal::OverlapsLibrary,
            ..
        })
    ));
}

#[test]
fn preview_classifies_cloud_synced_destinations() {
    let f = fixture(&[]);
    let home = f.home().to_path_buf();
    let cases = [
        (
            home.join("Library/Mobile Documents/com~apple~CloudDocs/Skills"),
            CloudSyncProvider::IcloudDrive,
        ),
        (
            home.join("Library/CloudStorage/GoogleDrive-me@x.com/My Drive/Skills"),
            CloudSyncProvider::CloudStorage,
        ),
        (
            home.join("OneDrive - Contoso/Skills"),
            CloudSyncProvider::OneDrive,
        ),
    ];
    for (dest, provider) in cases {
        let preview = preview_library_move(&f.store, &f.paths, &dest).expect("preview");
        let cloud = preview
            .cloud_sync
            .unwrap_or_else(|| panic!("{dest:?} is cloud-synced"));
        assert_eq!(cloud.provider, provider, "{dest:?}");
    }
    let plain = preview_library_move(&f.store, &f.paths, &home.join("Skills")).unwrap();
    assert!(plain.cloud_sync.is_none());
}

// ---------------------------------------------------------------------------
// The move
// ---------------------------------------------------------------------------

#[test]
fn moves_copies_switches_relinks_and_cleans() {
    let mut f = fixture(&["claude_code", "cursor"]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    f.sync(&alpha, &["claude_code", "cursor"]);
    f.sync(&beta, &["claude_code"]);
    let project = f.project("p1", "claude_code");
    f.assign("p1", &alpha);
    let old_alpha = f.central(&alpha);
    let old_root = f.paths.central_dir.clone();

    let report = f.run();

    let dest = f.dest();
    for id in [&alpha, &beta] {
        let new = f.central(id);
        assert!(new.starts_with(&dest), "{new:?} is in the new Library");
        assert!(new.join("SKILL.md").is_file());
        assert!(new.join("refs/notes.md").is_file());
    }
    assert_eq!(
        resolve_central_repo_path(&f.store, f.home()).unwrap(),
        dest,
        "the setting switched"
    );
    // Every owned link resolves into the new Library.
    for (link, id) in [
        (f.home().join(".claude/skills/alpha"), &alpha),
        (f.home().join(".cursor/skills/alpha"), &alpha),
        (f.home().join(".claude/skills/beta"), &beta),
        (project.join(".claude/skills/alpha"), &alpha),
    ] {
        assert!(is_link(&link), "{link:?} is still a link");
        assert!(resolves_to(&link, &f.central(id)), "{link:?} re-pointed");
    }
    assert!(report
        .deployments
        .iter()
        .all(|d| matches!(d.status, RelinkStatus::Relinked { .. })));
    assert_eq!(report.deployments.len(), 4);
    assert!(report
        .skills
        .iter()
        .all(|s| matches!(s.status, SkillMoveStatus::Moved { .. })));
    // Rows stay synced and owned.
    let row = f
        .store
        .get_skill_target(&alpha, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SyncStatus::Synced);
    assert!(row.owns_artifact());
    // The old copies are gone; the old root stays and is named.
    assert!(!old_alpha.exists());
    assert!(old_root.is_dir());
    assert_eq!(
        left_behind(&report, LeftBehindReason::OldLibrary),
        vec![old_root]
    );
    assert_eq!(report.to, dest.to_string_lossy());
}

#[test]
fn a_copy_mode_deployment_is_unchanged() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    f.sync(&alpha, &["claude_code"]);
    let target = f.home().join(".claude/skills/alpha");
    remove_link(&target);
    crate::core::sync_engine::copy_dir_recursive(&f.central(&alpha), &target).unwrap();
    fs::write(target.join("SKILL.md"), "the harness's copy").unwrap();

    let report = f.run();

    assert!(matches!(
        report.deployments[0].status,
        RelinkStatus::Unchanged { .. }
    ));
    assert!(!is_link(&target));
    assert_eq!(
        fs::read_to_string(target.join("SKILL.md")).unwrap(),
        "the harness's copy"
    );
}

#[test]
fn an_owned_link_pointing_elsewhere_is_not_ours_and_untouched() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    f.sync(&alpha, &["claude_code"]);
    let elsewhere = f.dir.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let target = f.home().join(".claude/skills/alpha");
    remove_link(&target);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, &target).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&elsewhere, &target).unwrap();

    let report = f.run();

    assert!(matches!(
        report.deployments[0].status,
        RelinkStatus::Skipped {
            reason: RelinkSkip::NotOurs
        }
    ));
    assert!(resolves_to(&target, &elsewhere), "untouched");
    assert!(elsewhere.is_dir());
}

#[test]
fn a_missing_project_folder_is_reported_and_left_as_is() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let project = f.project("p1", "claude_code");
    f.assign("p1", &alpha);
    fs::remove_dir_all(&project).unwrap();

    let report = f.run();

    let item = &report.deployments[0];
    assert!(matches!(
        item.status,
        RelinkStatus::Skipped {
            reason: RelinkSkip::FolderMissing
        }
    ));
    assert!(!project.exists(), "the project root is never recreated");
    let row = f
        .store
        .get_project_skill_assignment("p1", &alpha, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SyncStatus::Synced, "row left as is");
}

#[test]
fn an_unlocatable_skill_is_skipped_and_keeps_its_record() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let gone = f.install("gone");
    let gone_path = f.central(&gone);
    fs::remove_dir_all(&gone_path).unwrap();

    let report = f.run();

    let skipped = report.skills.iter().find(|s| s.skill_id == gone).unwrap();
    assert!(matches!(
        skipped.status,
        SkillMoveStatus::Skipped {
            reason: SkillMoveSkip::Missing
        }
    ));
    assert_eq!(f.central(&gone), gone_path, "record keeps its old path");
    assert!(f.central(&alpha).starts_with(f.dest()));
}

#[test]
fn unrecorded_content_and_scratch_stay_and_are_not_copied() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let root = f.paths.central_dir.clone();
    fs::create_dir_all(root.join("my-notes")).unwrap();
    fs::write(root.join("my-notes/todo.md"), "keep me").unwrap();
    fs::write(root.join("README.txt"), "mine").unwrap();
    fs::create_dir_all(root.join(".explore-cache/preview")).unwrap();
    fs::create_dir_all(root.join(".skills-hub-staging-abc")).unwrap();

    let report = f.run();

    let dest = f.dest();
    assert!(!dest.join(".explore-cache").exists());
    assert!(!dest.join(".skills-hub-staging-abc").exists());
    assert!(
        !dest.join("my-notes").exists(),
        "unrecorded content is not copied"
    );
    // Nothing but the old copy was removed.
    assert_eq!(
        fs::read_to_string(root.join("my-notes/todo.md")).unwrap(),
        "keep me"
    );
    assert_eq!(fs::read_to_string(root.join("README.txt")).unwrap(), "mine");
    assert!(root.join(".explore-cache/preview").is_dir());
    assert!(root.join(".skills-hub-staging-abc").is_dir());
    assert!(!root.join("alpha").exists());
    let mut unrecorded = left_behind(&report, LeftBehindReason::Unrecorded);
    unrecorded.sort();
    assert_eq!(
        unrecorded,
        vec![root.join("README.txt"), root.join("my-notes")]
    );
    assert!(f.central(&alpha).starts_with(&dest));
}

/// An old copy that is itself a link (a hand-made Library) is removed as the
/// link: the folder it points at is the operator's, and survives.
#[test]
fn the_clean_removes_a_linked_old_copy_as_itself_only() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    let elsewhere = f.dir.path().join("operator-folder");
    fs::rename(&old, &elsewhere).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, &old).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&elsewhere, &old).unwrap();

    let report = f.run();

    assert!(old.symlink_metadata().is_err(), "the link is gone");
    assert!(elsewhere.join("SKILL.md").is_file(), "its target survives");
    assert!(f.central(&alpha).join("SKILL.md").is_file());
    assert!(left_behind(&report, LeftBehindReason::RemovalFailed).is_empty());
}

/// A record that names the Library folder itself as a copy (a corrupt
/// layout) moves its bytes, but the old root is never removed: it is no
/// folder directly inside the old Library folder.
#[test]
fn the_old_root_is_never_removed_even_when_a_record_names_it() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let root = f.paths.central_dir.clone();
    fs::write(root.join("unrecorded.txt"), "keep").unwrap();
    let mut record = f.store.get_skill_by_id(&alpha).unwrap().unwrap();
    record.central_path = root.to_string_lossy().into_owned();
    f.store.upsert_skill(&record).unwrap();

    let report = f.run();

    assert_eq!(
        fs::read_to_string(root.join("unrecorded.txt")).unwrap(),
        "keep"
    );
    assert!(root.join("alpha/SKILL.md").is_file());
    assert_eq!(
        left_behind(&report, LeftBehindReason::OutsideLibraryFolder),
        vec![root.clone()]
    );
}

#[test]
fn a_disabled_skill_is_moved_and_its_rows_skipped() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    f.sync(&alpha, &["claude_code"]);
    crate::core::skill_disable::disable_targets(
        &f.store,
        &f.paths.central_dir,
        &f.paths.roots,
        &crate::core::skill_disable::DisableScope::Skill {
            skill_id: alpha.clone(),
        },
        NOW,
    )
    .expect("disable");

    let report = f.run();

    // A successful Disable gave the row's path up (ADR-0007): it describes
    // no Deployment of ours, so there is nothing to relink or redeploy.
    assert!(report.deployments.is_empty(), "{:?}", report.deployments);
    assert!(
        !f.home().join(".claude/skills/alpha").exists(),
        "not redeployed"
    );
    assert!(f.central(&alpha).starts_with(f.dest()));
}

/// A failed copy leaves the Library exactly as it was: staged copies
/// removed, records and the setting unchanged.
#[cfg(unix)]
#[test]
fn a_copy_failure_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    f.sync(&alpha, &["claude_code"]);
    let unreadable = f.central(&beta).join("refs/notes.md");
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&unreadable).is_ok() {
        return; // running as root
    }
    let before = [
        (alpha.clone(), f.central(&alpha)),
        (beta.clone(), f.central(&beta)),
    ];

    let err = move_library(&f.store, &f.paths, &f.dest(), NOW + 1, |_| {}).expect_err("fails");
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o644)).unwrap();

    assert!(matches!(
        err.downcast_ref::<SignalError>(),
        Some(SignalError::LibraryCopyFailed { name, .. }) if name == "beta"
    ));
    for (id, path) in &before {
        assert_eq!(&f.central(id), path);
        assert!(path.join("SKILL.md").is_file());
    }
    assert_eq!(
        resolve_central_repo_path(&f.store, f.home()).unwrap(),
        f.home().join(".skillshub"),
        "the setting is unchanged"
    );
    assert_eq!(
        fs::read_dir(f.dest()).map(|d| d.count()).unwrap_or(0),
        0,
        "the destination is clean"
    );
    assert!(resolves_to(
        &f.home().join(".claude/skills/alpha"),
        &before[0].1
    ));
}

/// A link that could not be re-pointed is a failure of its own, and the old
/// copy it still reaches is kept — a harness never loses its skill.
#[cfg(unix)]
#[test]
fn a_failed_relink_keeps_the_old_copy_it_reaches() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    f.sync(&alpha, &["claude_code"]);
    let old = f.central(&alpha);
    let harness_dir = f.home().join(".claude/skills");
    fs::set_permissions(&harness_dir, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::create_dir(harness_dir.join("probe")).is_ok() {
        fs::remove_dir(harness_dir.join("probe")).unwrap();
        fs::set_permissions(&harness_dir, fs::Permissions::from_mode(0o755)).unwrap();
        return; // running as root
    }

    let report = f.run();
    fs::set_permissions(&harness_dir, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(matches!(
        report.deployments[0].status,
        RelinkStatus::Failed { .. }
    ));
    assert!(old.join("SKILL.md").is_file(), "the old copy stays");
    assert_eq!(
        left_behind(&report, LeftBehindReason::StillLinked),
        vec![old.clone()]
    );
    assert!(resolves_to(&harness_dir.join("alpha"), &old));
    let row = f
        .store
        .get_skill_target(&alpha, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SyncStatus::Error);
}

/// Round 20 t18 review, Astra 2: a global link row recorded outside every
/// skills folder its harness is managed in (a malformed stored path) is never
/// replaced by the relink, even though the link there reaches the old copy:
/// the relink is refused (`ResolvesElsewhere`), the link and the old copy it
/// reaches are kept, and the row is kept `error`. Since round 20 t10 the
/// write is refused at admission (`DestinationRefused`), before the fence.
#[test]
fn a_relink_never_replaces_a_link_recorded_outside_the_managed_folders() {
    use crate::core::errors::{CommandError, DestinationRefusal};
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    f.sync(&alpha, &["claude_code"]);
    let old = f.central(&alpha);
    let deployed = f.home().join(".claude/skills/alpha");
    let stray = f.home().join("Documents/alpha");
    fs::create_dir_all(stray.parent().unwrap()).unwrap();
    fs::rename(&deployed, &stray).unwrap();
    let mut row = f
        .store
        .get_skill_target(&alpha, "claude_code")
        .unwrap()
        .unwrap();
    row.target_path = stray.to_string_lossy().into_owned();
    f.store.upsert_skill_target(&row).unwrap();

    let report = f.run();

    assert!(
        matches!(
            &report.deployments[0].status,
            RelinkStatus::Failed {
                error: CommandError::DestinationRefused {
                    reason: DestinationRefusal::OutsideSkillsFolder,
                    ..
                }
            }
        ),
        "{:?}",
        report.deployments
    );
    assert!(is_link(&stray), "the link stays");
    assert!(resolves_to(&stray, &old), "still reaching the old copy");
    assert!(
        old.join("SKILL.md").is_file(),
        "the old copy it reaches stays"
    );
    let row = f
        .store
        .get_skill_target(&alpha, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SyncStatus::Error);
}

/// Round 20 t18 review round 2, Astra 11: a project row with no recorded
/// place (what V13 leaves such a row) is derived from its stored name, and the
/// relink never follows a name out of the project skills dir. An assignment named `../../Documents/alpha` whose link
/// there still reaches the old copy is refused before anything at that path is
/// read or written (`INVALID_PATH` `not_a_folder_name`): the link and the old
/// copy it reaches are kept, and the row is kept `error`.
#[test]
fn a_relink_never_follows_a_project_name_out_of_the_project_skills_dir() {
    use crate::core::errors::CommandError;
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let project = f.project("p1", "claude_code");
    f.assign("p1", &alpha);
    let old = f.central(&alpha);
    let deployed = project.join(".claude/skills/alpha");
    let stray = project.join("Documents/alpha");
    fs::create_dir_all(stray.parent().unwrap()).unwrap();
    fs::rename(&deployed, &stray).unwrap();
    let conn = rusqlite::Connection::open(f.store.db_path()).unwrap();
    conn.execute(
        "UPDATE project_skill_assignments
         SET skill_name = '../../Documents/alpha', target_path = NULL",
        [],
    )
    .unwrap();

    let report = f.run();

    assert!(
        matches!(
            &report.deployments[..],
            [deployment] if matches!(
                &deployment.status,
                RelinkStatus::Failed { error: CommandError::InvalidPath { reason, .. } }
                    if reason == "not_a_folder_name"
            )
        ),
        "{:?}",
        report.deployments
    );
    assert!(is_link(&stray), "the link stays");
    assert!(resolves_to(&stray, &old), "still reaching the old copy");
    assert!(
        old.join("SKILL.md").is_file(),
        "the old copy it reaches stays"
    );
    let row = f
        .store
        .get_project_skill_assignment("p1", &alpha, "claude_code")
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SyncStatus::Error);
}

/// The move is one Sync-target mutation: it waits for one in flight.
#[test]
fn the_move_is_serialized_with_other_mutations() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    let mut f = fixture(&[]);
    f.install("alpha");
    let (held, wait) = mpsc::channel();
    let released_at = std::thread::spawn(move || {
        crate::core::mutation_guard::serialized(|| {
            held.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            Instant::now()
        })
    });
    wait.recv().unwrap();
    f.run();
    let finished = Instant::now();
    assert!(finished >= released_at.join().unwrap());
}

// ---------------------------------------------------------------------------
// Round-2 regressions (review `.scratch/reviews/round20-t03-move-library-review.md`)
// ---------------------------------------------------------------------------

/// Whether the temp volume folds case (APFS / NTFS default): `a` and `A`
/// name one entry.
fn case_insensitive_volume(dir: &Path) -> bool {
    let probe = dir.join("case-probe");
    fs::write(&probe, "x").unwrap();
    let folded = dir.join("CASE-PROBE").exists();
    fs::remove_file(&probe).unwrap();
    folded
}

/// Review #1: two recorded copies whose folder names differ only by case
/// (a split Library) each land in a folder of their own — on a
/// case-insensitive volume the second never merges into the first.
#[test]
fn case_colliding_copy_names_preserve_both_skills() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    // Split Library: beta's copy lives elsewhere, in a folder named ALPHA.
    let split = f.dir.path().join("split");
    fs::create_dir_all(&split).unwrap();
    let beta_old = split.join("ALPHA");
    fs::rename(f.central(&beta), &beta_old).unwrap();
    let mut record = f.store.get_skill_by_id(&beta).unwrap().unwrap();
    record.central_path = beta_old.to_string_lossy().into_owned();
    f.store.upsert_skill(&record).unwrap();

    f.run();

    let (alpha_new, beta_new) = (f.central(&alpha), f.central(&beta));
    assert!(alpha_new.starts_with(f.dest()) && beta_new.starts_with(f.dest()));
    assert_eq!(
        fs::read_to_string(alpha_new.join("SKILL.md")).unwrap(),
        "---\nname: alpha\n---\nbody of alpha\n"
    );
    assert_eq!(
        fs::read_to_string(beta_new.join("SKILL.md")).unwrap(),
        "---\nname: beta\n---\nbody of beta\n",
        "beta keeps its own bytes"
    );
    assert_ne!(
        alpha_new.canonicalize().unwrap(),
        beta_new.canonicalize().unwrap(),
        "two folders, not one"
    );
}

/// Review #2: the move is a relocation, not a deploy — `.git` and dotfiles
/// travel with the skill, byte for byte, before the original is removed.
#[test]
fn the_move_keeps_git_history_and_dotfiles() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    fs::create_dir_all(old.join(".git/objects/ab")).unwrap();
    fs::write(old.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(old.join(".git/objects/ab/cdef"), [0u8, 1, 2, 255]).unwrap();
    fs::write(old.join(".env.example"), "KEY=").unwrap();

    f.run();

    let new = f.central(&alpha);
    assert!(!old.exists(), "the original was removed");
    assert_eq!(
        fs::read_to_string(new.join(".git/HEAD")).unwrap(),
        "ref: refs/heads/main\n",
        "the move must not delete the only git history"
    );
    assert_eq!(
        fs::read(new.join(".git/objects/ab/cdef")).unwrap(),
        vec![0u8, 1, 2, 255]
    );
    assert_eq!(
        fs::read_to_string(new.join(".env.example")).unwrap(),
        "KEY="
    );
}

/// Review #2: a link inside the skill is recreated as a link with its text
/// verbatim — never followed, never dropped.
#[cfg(unix)]
#[test]
fn the_move_keeps_internal_links_as_links() {
    use std::os::unix::fs::symlink;
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    symlink("refs/notes.md", old.join("notes-link.md")).unwrap();
    symlink("refs", old.join("refs-alias")).unwrap();
    symlink("/nonexistent/outside", old.join("dangling")).unwrap();

    f.run();

    let new = f.central(&alpha);
    for (name, text) in [
        ("notes-link.md", "refs/notes.md"),
        ("refs-alias", "refs"),
        ("dangling", "/nonexistent/outside"),
    ] {
        let link = new.join(name);
        assert!(is_link(&link), "{name} is still a link");
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from(text));
    }
    assert_eq!(
        fs::read_to_string(new.join("notes-link.md")).unwrap(),
        "notes"
    );
    assert!(!old.exists());
}

/// What a skill the move kept in place says about it.
fn kept_reason(report: &LibraryMoveReport, id: &str) -> crate::core::library_move::SkillKept {
    match &report
        .skills
        .iter()
        .find(|s| s.skill_id == id)
        .unwrap()
        .status
    {
        SkillMoveStatus::Kept { reason } => reason.clone(),
        other => panic!("expected {id} kept, got {other:?}"),
    }
}

/// Review #2: a skill holding something the move cannot relocate faithfully
/// stays where it is — record, bytes and Deployments untouched — and the
/// report says what and why.
#[cfg(unix)]
#[test]
fn a_skill_that_cannot_be_relocated_faithfully_stays_where_it_is() {
    use crate::core::library_move::{SkillKept, UnrelocatableCause};
    use std::os::unix::fs::symlink;
    let mut f = fixture(&["claude_code"]);
    let into_own = f.install("into-own");
    let escapes = f.install("escapes");
    let special = f.install("special");
    let fine = f.install("fine");
    f.sync(&into_own, &["claude_code"]);
    let into_own_old = f.central(&into_own);
    symlink(into_own_old.join("refs"), into_own_old.join("abs-refs")).unwrap();
    let escapes_old = f.central(&escapes);
    symlink("../fine/refs", escapes_old.join("sibling")).unwrap();
    let special_old = f.central(&special);
    let made = std::process::Command::new("mkfifo")
        .arg(special_old.join("pipe"))
        .status()
        .expect("mkfifo");
    assert!(made.success());

    let report = f.run();

    let cases = [
        (
            &into_own,
            &into_own_old,
            UnrelocatableCause::LinkIntoOldLibrary,
            "abs-refs",
        ),
        (
            &escapes,
            &escapes_old,
            UnrelocatableCause::LinkEscapes,
            "sibling",
        ),
        (
            &special,
            &special_old,
            UnrelocatableCause::SpecialFile,
            "pipe",
        ),
    ];
    for (id, old, expected, entry_name) in cases {
        match kept_reason(&report, id) {
            SkillKept::Unrelocatable { entry, cause } => {
                assert_eq!(cause, expected, "{entry_name}");
                assert_eq!(PathBuf::from(entry), old.join(entry_name));
            }
            other => panic!("expected unrelocatable, got {other:?}"),
        }
        assert_eq!(&f.central(id), old, "record keeps its path");
        assert!(old.join("SKILL.md").is_file(), "original kept");
    }
    let link = f.home().join(".claude/skills/into-own");
    assert!(
        resolves_to(&link, &into_own_old),
        "its Deployment untouched"
    );
    assert!(report.deployments.iter().all(|d| d.skill_id != into_own));
    assert!(f.central(&fine).starts_with(f.dest()), "the rest moved");
}

/// Make `link` a directory link to `target`.
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

/// Review #3 (the reviewer's probe): alpha records `central/alpha`, beta
/// records the same folder through an alias of the Library. Beta's harness
/// link cannot be re-pointed. Retention used to be decided per skill id
/// while deletion acted on the physical folder, so alpha's clean deleted the
/// copy beta's link still reached. Two records of one physical copy are now
/// both kept, and nothing is removed under a link.
#[cfg(unix)]
#[test]
fn other_skill_alias_retains_still_linked_old_copy() {
    use crate::core::library_move::SkillKept;
    use std::os::unix::fs::PermissionsExt;
    let mut f = fixture(&["claude_code", "cursor"]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    let shared = f.central(&alpha);
    fs::remove_dir_all(f.central(&beta)).unwrap();
    let alias = f.dir.path().join("alias-to-central");
    link_dir(&f.paths.central_dir, &alias);
    let mut record = f.store.get_skill_by_id(&beta).unwrap().unwrap();
    record.central_path = alias.join("alpha").to_string_lossy().into_owned();
    f.store.upsert_skill(&record).unwrap();
    f.sync(&alpha, &["claude_code"]);
    f.sync(&beta, &["cursor"]);
    let beta_link = f.home().join(".cursor/skills/beta");
    assert!(resolves_to(&beta_link, &shared));
    let cursor_dir = f.home().join(".cursor/skills");
    fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::create_dir(cursor_dir.join("probe")).is_ok() {
        fs::remove_dir(cursor_dir.join("probe")).unwrap();
        fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o755)).unwrap();
        return; // running as root
    }

    let report = f.run();
    fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(shared.join("SKILL.md").is_file(), "the shared copy stays");
    assert!(
        resolves_to(&beta_link, &shared),
        "beta's link never dangles"
    );
    assert!(resolves_to(&f.home().join(".claude/skills/alpha"), &shared));
    assert!(matches!(
        kept_reason(&report, &alpha),
        SkillKept::SharedCopy { with_skill_id } if with_skill_id == beta
    ));
    assert!(matches!(
        kept_reason(&report, &beta),
        SkillKept::SharedCopy { with_skill_id } if with_skill_id == alpha
    ));
    assert_eq!(f.central(&alpha), shared, "records keep their paths");
    assert_eq!(f.central(&beta), alias.join("alpha"));
}

/// Review #3: a physical old copy is removed only when no Deployment of
/// *any* skill reaches it — here another skill's owned link that the
/// operator pointed at alpha's copy.
#[test]
fn an_old_copy_another_skills_deployment_reaches_is_kept() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let gamma = f.install("gamma");
    f.sync(&gamma, &["claude_code"]);
    let alpha_old = f.central(&alpha);
    let gamma_link = f.home().join(".claude/skills/gamma");
    remove_link(&gamma_link);
    link_dir(&alpha_old, &gamma_link);

    let report = f.run();

    assert!(f.central(&alpha).starts_with(f.dest()), "alpha moved");
    assert!(alpha_old.join("SKILL.md").is_file(), "its old copy stays");
    assert!(
        resolves_to(&gamma_link, &alpha_old),
        "gamma's link never dangles"
    );
    let kept: Vec<_> = report
        .left_behind
        .iter()
        .filter(|item| item.reason == LeftBehindReason::StillLinked)
        .map(|item| (PathBuf::from(&item.path), item.skill_id.clone()))
        .collect();
    assert_eq!(kept, vec![(alpha_old, Some(alpha))]);
}

/// A move interrupted — as a crash would — at the first progress step of
/// `phase` numbered `at`. Answers whether it was interrupted.
fn crash_move(
    f: &Fixture,
    dest: &Path,
    phase: crate::core::library_move::LibraryMovePhase,
    at: u32,
) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        move_library(&f.store, &f.paths, dest, NOW + 1, |step| {
            if step.phase == phase && step.done == at {
                panic!("simulated crash at {phase:?} {at}");
            }
        })
    }))
    .is_err()
}

/// The paths the command seam resolves after a switch: the configured
/// Library is the setting's value now.
fn paths_now(f: &Fixture) -> InstallerPaths {
    InstallerPaths {
        roots: f.paths.roots.clone(),
        central_dir: resolve_central_repo_path(&f.store, f.home()).unwrap(),
        cache_dir: f.paths.cache_dir.clone(),
    }
}

/// A library of two skills, each deployed by link to Claude Code and one to
/// a project: the shape every crash test interrupts.
fn crash_fixture() -> (Fixture, Vec<(String, PathBuf, PathBuf)>, PathBuf) {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    f.sync(&alpha, &["claude_code"]);
    f.sync(&beta, &["claude_code"]);
    let project = f.project("p1", "claude_code");
    f.assign("p1", &alpha);
    let skills = [alpha, beta]
        .into_iter()
        .map(|id| {
            let old = f.central(&id);
            let name = f.store.get_skill_by_id(&id).unwrap().unwrap().name;
            let link = f.home().join(".claude/skills").join(name);
            (id, old, link)
        })
        .collect();
    (f, skills, project)
}

/// Review #4 (the reviewer's probe): a crash after the switch used to lose
/// which old copies the links still reach, so a move to a third folder read
/// them as `not_ours` and harnesses kept reading stale bytes. The next move
/// first finishes the interrupted one.
#[test]
fn crash_after_switch_is_recovered_by_the_next_move() {
    use crate::core::library_move::LibraryMovePhase;
    let (f, skills, project) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Relinking, 0));
    let third = f.dir.path().join("third-library");

    let report = move_library(&f.store, &paths_now(&f), &third, NOW + 2, |_| {}).expect("move");

    assert!(report
        .deployments
        .iter()
        .all(|d| matches!(d.status, RelinkStatus::Relinked { .. })));
    for (id, old, link) in &skills {
        let now = f.central(id);
        assert!(now.starts_with(&third), "{id} is in the third Library");
        assert!(resolves_to(link, &now), "{link:?} follows the Library");
        assert!(!old.exists(), "the first old copy was cleaned");
    }
    assert!(resolves_to(
        &project.join(".claude/skills/alpha"),
        &f.central(&skills[0].0)
    ));
}

/// Review #4: a crash at any boundary after the switch is finished by the
/// startup resume — every link follows the Library, every old copy is
/// cleaned, nothing reads as `not_ours` — and the journal is dropped.
#[test]
fn a_crash_after_the_switch_is_finished_by_the_resume_at_every_boundary() {
    use crate::core::library_move::{resume_library_move, test_seams, LibraryMovePhase};
    let boundaries: [(&str, Option<(LibraryMovePhase, u32)>); 5] = [
        (
            "before any re-point",
            Some((LibraryMovePhase::Relinking, 0)),
        ),
        ("mid re-point", Some((LibraryMovePhase::Relinking, 1))),
        ("before any clean", Some((LibraryMovePhase::Cleaning, 0))),
        ("mid clean", Some((LibraryMovePhase::Cleaning, 1))),
        ("before the journal is dropped", None),
    ];
    for (boundary, at) in boundaries {
        let (f, skills, project) = crash_fixture();
        let crashed = match at {
            Some((phase, done)) => crash_move(&f, &f.dest(), phase, done),
            None => {
                test_seams::crash_before_journal_clear();
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.run())).is_err()
            }
        };
        assert!(crashed, "{boundary}: interrupted");
        for (id, _, _) in &skills {
            assert!(f.central(id).starts_with(f.dest()), "{boundary}: switched");
        }

        let report = resume_library_move(
            &f.store,
            &paths_now(&f).central_dir,
            &f.paths.roots,
            NOW + 2,
        )
        .expect("resume")
        .unwrap_or_else(|| panic!("{boundary}: a move is pending"));

        for d in &report.deployments {
            assert!(
                matches!(d.status, RelinkStatus::Relinked { .. }),
                "{boundary}: {:?} {:?}",
                d.path,
                d.status
            );
        }
        for (id, old, link) in &skills {
            assert!(
                resolves_to(link, &f.central(id)),
                "{boundary}: {link:?} re-pointed"
            );
            assert!(!old.exists(), "{boundary}: {old:?} cleaned");
        }
        assert!(resolves_to(
            &project.join(".claude/skills/alpha"),
            &f.central(&skills[0].0)
        ));
        assert!(
            resume_library_move(
                &f.store,
                &paths_now(&f).central_dir,
                &f.paths.roots,
                NOW + 3
            )
            .unwrap()
            .is_none(),
            "{boundary}: the journal was dropped"
        );
    }
}

/// A crash before the switch leaves the Library as it was and nothing to
/// resume: at most orphan copies in the destination.
#[test]
fn a_crash_before_the_switch_leaves_the_library_as_it_was() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _) = crash_fixture();
    let setting = resolve_central_repo_path(&f.store, f.home()).unwrap();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Copying, 1));

    assert!(resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2
    )
    .unwrap()
    .is_none());
    for (id, old, link) in &skills {
        assert_eq!(&f.central(id), old);
        assert!(resolves_to(link, old));
    }
    assert_eq!(
        resolve_central_repo_path(&f.store, f.home()).unwrap(),
        setting
    );
}

/// Review #5 (the reviewer's probe): with no `~/.claude/skills` on disk yet,
/// `~/.CLAUDE/SKILLS` names that harness dir on a case-insensitive volume.
/// Admission used to compare the missing tail by spelling and admitted it;
/// it now admits after creating the destination, by identity, and removes
/// only the empty folders it created.
#[test]
fn missing_case_alias_harness_destination_is_refused() {
    let mut f = fixture(&[]);
    let id = f.install("alpha");
    let before = f.central(&id);
    if !case_insensitive_volume(f.home()) {
        return; // a case-sensitive volume: .CLAUDE is not .claude
    }
    assert!(!f.home().join(".claude").exists());

    for dest in [
        f.home().join(".CLAUDE/SKILLS"),
        f.home().join(".CLAUDE/Skills/library"),
    ] {
        let (reason, _) = f.refusal(&dest);
        assert_eq!(
            reason,
            LibraryDestinationRefusal::InsideHarnessDir,
            "{dest:?}"
        );
        assert!(
            !f.home().join(".claude").exists(),
            "{dest:?}: the folders it created are gone"
        );
    }
    assert_untouched(&f, &id, &before);
}

/// Review #5: undoing a refused admission removes only the empty folders
/// the admission created — never one that was there before.
#[test]
fn a_refused_admission_keeps_folders_that_were_there() {
    let mut f = fixture(&[]);
    f.install("alpha");
    if !case_insensitive_volume(f.home()) {
        return;
    }
    fs::create_dir_all(f.home().join(".claude")).unwrap();
    let (reason, _) = f.refusal(&f.home().join(".CLAUDE/SKILLS"));
    assert_eq!(reason, LibraryDestinationRefusal::InsideHarnessDir);
    assert!(
        f.home().join(".claude").is_dir(),
        "the operator's folder stays"
    );
    assert!(!f.home().join(".claude/skills").exists());
}

// ---------------------------------------------------------------------------
// Round-3 regressions: the round-2 review's probes
// (`.scratch/reviews/round20-t03-move-library-review.md` § Round 2). One
// principle: Clean deletes only what is provably duplicated, at the moment
// of deletion, and only inside the old Library folder.
// ---------------------------------------------------------------------------

/// The pending journal as JSON, to edit as a corrupted database would.
fn journal_json(f: &Fixture) -> serde_json::Value {
    let raw = crate::core::settings::pending_library_move(&f.store)
        .unwrap()
        .expect("a move is pending");
    serde_json::from_str(&raw).unwrap()
}

fn write_journal(f: &Fixture, journal: &serde_json::Value) {
    crate::core::settings::overwrite_library_move_journal(&f.store, &journal.to_string()).unwrap();
}

/// Round-2 #1 (`review_probe_resume_missing_destination_preserves_last_copy`):
/// a crash after the switch, then the new copy is deleted. The resume must
/// not remove the old copy — it is the last one.
#[test]
fn resume_missing_destination_preserves_last_copy() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));
    let (alpha, alpha_old, _) = &skills[0];
    fs::remove_dir_all(f.central(alpha)).unwrap();

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    assert!(
        alpha_old.join("SKILL.md").is_file(),
        "the only remaining copy survives"
    );
    assert_eq!(
        left_behind(&report, LeftBehindReason::DestinationMissing),
        vec![alpha_old.clone()]
    );
    assert!(!skills[1].1.exists(), "beta, still duplicated, was cleaned");
}

/// Round-2 #1 (`review_probe_edit_after_verify_survives_clean`): an edit to
/// the old copy after the copy was verified is never deleted.
#[test]
fn edit_after_verify_survives_clean() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    let edited = old.join("SKILL.md");

    let report = move_library(&f.store, &f.paths, &f.dest(), NOW + 1, |step| {
        if step.phase == crate::core::library_move::LibraryMovePhase::Cleaning {
            fs::write(&edited, "edited after the copy").unwrap();
        }
    })
    .expect("move");

    assert_eq!(
        fs::read_to_string(&edited).unwrap(),
        "edited after the copy",
        "the edit survives"
    );
    assert_eq!(
        left_behind(&report, LeftBehindReason::ChangedSinceCopy),
        vec![old.clone()],
        "kept at its own path, renamed back"
    );
    assert_no_set_aside_left(&f.paths.central_dir);
}

/// Round-4 re-check #1: content the comparison cannot verify (an extended
/// ACL on macOS, a non-`user.*` xattr on Linux, a named stream on Windows)
/// added to an old copy after it was copied — while the app was stopped, or
/// during the move — is never deleted: the clean re-checks the set-aside copy
/// for it, not only the compared facets, and keeps it as changed since the
/// copy. Interrupted after the switch, then resumed, as the reviewer's probe.
#[test]
fn metadata_added_after_the_copy_is_never_deleted() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _project) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Relinking, 0));
    let (_, old, _) = &skills[0];
    let marked = old.join("SKILL.md");
    if !give_unverifiable_metadata(&marked) {
        return; // this volume holds none
    }

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a journal to finish");

    assert!(marked.is_file(), "the old copy carrying it survives");
    assert!(
        left_behind(&report, LeftBehindReason::ChangedSinceCopy).contains(old),
        "kept as changed since the copy"
    );
    assert!(!skills[1].1.exists(), "the other old copy is still cleaned");
    assert_no_set_aside_left(&f.paths.central_dir);
}

/// No `.skills-hub-clean-*` folder is left in the old Library folder.
fn assert_no_set_aside_left(root: &Path) {
    let left: Vec<_> = fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".skills-hub-clean-")
        })
        .map(|e| e.path())
        .collect();
    assert!(left.is_empty(), "set-aside folders left: {left:?}");
}

/// Round-2 #2 (`review_probe_stale_journal_does_not_remove_replacement_directory`):
/// after a crash the old copy was moved away and a different folder took
/// its path. The journal's path string never authorises removing it.
#[test]
fn stale_journal_does_not_remove_replacement_directory() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));
    let (_, alpha_old, _) = &skills[0];
    fs::rename(alpha_old, f.dir.path().join("moved-away")).unwrap();
    fs::create_dir_all(alpha_old).unwrap();
    fs::write(alpha_old.join("mine.txt"), "the operator's").unwrap();

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    assert_eq!(
        fs::read_to_string(alpha_old.join("mine.txt")).unwrap(),
        "the operator's",
        "the replacement survives"
    );
    assert_eq!(
        left_behind(&report, LeftBehindReason::Replaced),
        vec![alpha_old.clone()]
    );
    assert!(
        report.deployments.iter().all(|d| d.skill_id != skills[0].0),
        "a replaced entry is not settled as if it were the copy"
    );
}

/// Round-2 #2 (`review_probe_journal_cannot_authorize_unrelated_removal`): a
/// journal whose `old` names a folder outside the Library removes nothing.
#[test]
fn journal_cannot_authorize_unrelated_removal() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, _, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));
    let precious = f.dir.path().join("operator/precious");
    fs::create_dir_all(&precious).unwrap();
    fs::write(precious.join("taxes.pdf"), "mine").unwrap();
    let mut journal = journal_json(&f);
    journal["moves"][0]["old"] = precious.to_string_lossy().into_owned().into();
    write_journal(&f, &journal);

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    assert_eq!(
        fs::read_to_string(precious.join("taxes.pdf")).unwrap(),
        "mine"
    );
    assert_eq!(
        left_behind(&report, LeftBehindReason::Replaced),
        vec![precious]
    );
}

/// Round-2 #2: a journal whose `to` is not the configured Library is stale
/// as a whole — nothing is removed.
#[test]
fn a_journal_for_another_library_removes_nothing() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));
    let mut journal = journal_json(&f);
    journal["to"] = f
        .dir
        .path()
        .join("some-other-library")
        .to_string_lossy()
        .into_owned()
        .into();
    write_journal(&f, &journal);

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move was pending");

    for (_, old, _) in &skills {
        assert!(old.join("SKILL.md").is_file(), "{old:?} survives");
    }
    let mut stale = left_behind(&report, LeftBehindReason::StaleJournal);
    stale.sort();
    assert_eq!(stale, vec![skills[0].1.clone(), skills[1].1.clone()]);
    assert!(report.deployments.is_empty(), "nothing re-pointed");
    assert!(
        crate::core::settings::pending_library_move(&f.store)
            .unwrap()
            .is_none(),
        "the stale journal is dropped"
    );
}

/// A record changed since the switch makes that skill's journal entry
/// stale: it is neither re-pointed nor cleaned.
#[test]
fn a_record_changed_since_the_switch_is_not_cleaned() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));
    let (alpha, alpha_old, _) = &skills[0];
    let mut record = f.store.get_skill_by_id(alpha).unwrap().unwrap();
    record.central_path = alpha_old.to_string_lossy().into_owned();
    f.store.upsert_skill(&record).unwrap();

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    assert!(
        alpha_old.join("SKILL.md").is_file(),
        "alpha's recorded copy stays"
    );
    assert_eq!(
        left_behind(&report, LeftBehindReason::StaleJournal),
        vec![alpha_old.clone()]
    );
    assert!(report.deployments.iter().all(|d| &d.skill_id != alpha));
    assert!(!skills[1].1.exists(), "beta was cleaned");
}

/// A crash between the clean's rename aside and its removal: the resume
/// puts the old copy back, proves it a duplicate again and removes it.
#[test]
fn a_crash_after_an_old_copy_was_set_aside_is_settled_by_the_resume() {
    use crate::core::library_move::{resume_library_move, test_seams};
    let (f, skills, _) = crash_fixture();
    test_seams::crash_after_set_aside();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.run())).is_err());
    let set_aside: Vec<_> = fs::read_dir(&f.paths.central_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".skills-hub-clean-")
        })
        .collect();
    assert_eq!(set_aside.len(), 1, "the crash left one copy set aside");

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    for (id, old, link) in &skills {
        assert!(!old.exists(), "{old:?} cleaned");
        assert!(resolves_to(link, &f.central(id)));
        assert!(f.central(id).join("SKILL.md").is_file());
    }
    assert_no_set_aside_left(&f.paths.central_dir);
    assert!(
        left_behind(&report, LeftBehindReason::RemovalFailed).is_empty(),
        "{:?}",
        report.left_behind
    );
}

/// The new copy removed while the move runs: the old copy is the last one
/// and is kept.
#[test]
fn a_new_copy_removed_during_the_move_keeps_the_old_one() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    let dest = f.dest();

    let report = move_library(&f.store, &f.paths, &dest, NOW + 1, |step| {
        if step.phase == crate::core::library_move::LibraryMovePhase::Cleaning {
            fs::remove_dir_all(dest.join("alpha")).unwrap();
        }
    })
    .expect("move");

    assert!(old.join("SKILL.md").is_file());
    assert_eq!(
        left_behind(&report, LeftBehindReason::DestinationMissing),
        vec![old]
    );
}

/// Rule 1: Clean removes only folders directly inside the old Library
/// folder. A split Library's copy elsewhere is copied and switched, then
/// left where it is and reported.
#[test]
fn a_split_library_copy_is_moved_but_left_in_place() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    let split = f.dir.path().join("elsewhere");
    fs::create_dir_all(&split).unwrap();
    let beta_old = split.join("beta");
    fs::rename(f.central(&beta), &beta_old).unwrap();
    let mut record = f.store.get_skill_by_id(&beta).unwrap().unwrap();
    record.central_path = beta_old.to_string_lossy().into_owned();
    f.store.upsert_skill(&record).unwrap();
    f.sync(&beta, &["claude_code"]);
    let alpha_old = f.central(&alpha);

    let report = f.run();

    assert!(f.central(&beta).starts_with(f.dest()), "beta switched");
    assert!(resolves_to(
        &f.home().join(".claude/skills/beta"),
        &f.central(&beta)
    ));
    assert!(beta_old.join("SKILL.md").is_file(), "its old copy stays");
    assert_eq!(
        left_behind(&report, LeftBehindReason::OutsideLibraryFolder),
        vec![beta_old]
    );
    assert!(
        !alpha_old.exists(),
        "alpha, inside the Library folder, is cleaned"
    );
}

/// A journal that cannot be read is dropped and logged; nothing is removed
/// and startup is not failed by it.
#[test]
fn a_malformed_journal_is_cleared_and_removes_nothing() {
    use crate::core::library_move::{resume_library_move, LibraryMovePhase};
    let (f, skills, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));
    crate::core::settings::overwrite_library_move_journal(&f.store, "{not json").unwrap();

    let resumed = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    );

    assert!(
        resumed.is_ok(),
        "a malformed journal is no error: {resumed:?}"
    );
    assert!(crate::core::settings::pending_library_move(&f.store)
        .unwrap()
        .is_none());
    for (_, old, _) in &skills {
        assert!(old.join("SKILL.md").is_file(), "{old:?} survives");
    }
}

/// Round-2 #3 (`review_probe_kept_skill_link_dependency_survives`): a skill
/// kept in place holds an absolute link into another skill's old copy. That
/// copy stays, so the kept skill's link never dangles.
#[cfg(unix)]
#[test]
fn kept_skill_link_dependency_survives() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let beta = f.install("beta");
    let beta_old = f.central(&beta);
    let link = f.central(&alpha).join("beta-refs");
    std::os::unix::fs::symlink(beta_old.join("refs"), &link).unwrap();

    let report = f.run();

    assert!(f.central(&beta).starts_with(f.dest()), "beta moved");
    assert!(
        link.join("notes.md").is_file(),
        "alpha's link never dangles"
    );
    assert!(report
        .left_behind
        .iter()
        .any(|item| item.reason == LeftBehindReason::StillLinked
            && item.skill_id.as_deref() == Some(beta.as_str())));
}

/// Round-2 #4 (`review_probe_copy_deployment_containing_old_copy_is_untouched`):
/// a skill recorded inside another skill's copy-mode Deployment (a split
/// Library) — the Deployment is never modified by the clean.
#[test]
fn copy_deployment_containing_old_copy_is_untouched() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let gamma = f.install("gamma");
    f.sync(&gamma, &["claude_code"]);
    let deployment = f.home().join(".claude/skills/gamma");
    remove_link(&deployment);
    crate::core::sync_engine::copy_dir_recursive(&f.central(&gamma), &deployment).unwrap();
    let inside = deployment.join("alpha");
    fs::rename(f.central(&alpha), &inside).unwrap();
    let mut record = f.store.get_skill_by_id(&alpha).unwrap().unwrap();
    record.central_path = inside.to_string_lossy().into_owned();
    f.store.upsert_skill(&record).unwrap();

    f.run();

    assert!(f.central(&alpha).starts_with(f.dest()), "alpha moved");
    assert!(
        inside.join("SKILL.md").is_file(),
        "the Deployment keeps its content"
    );
    assert!(deployment.join("SKILL.md").is_file());
}

/// Round-2 #4, the other direction: a copy-mode Deployment recorded at the
/// old Library folder itself holds every old copy — none is removed.
#[test]
fn an_old_copy_inside_a_copy_deployment_is_kept() {
    let mut f = fixture(&["claude_code"]);
    let alpha = f.install("alpha");
    let gamma = f.install("gamma");
    f.sync(&gamma, &["claude_code"]);
    let mut row = f
        .store
        .get_skill_target(&gamma, "claude_code")
        .unwrap()
        .unwrap();
    row.target_path = f.paths.central_dir.to_string_lossy().into_owned();
    f.store.upsert_skill_target(&row).unwrap();
    let alpha_old = f.central(&alpha);

    let report = f.run();

    assert!(f.central(&alpha).starts_with(f.dest()), "alpha moved");
    assert!(
        alpha_old.join("SKILL.md").is_file(),
        "the Deployment keeps alpha"
    );
    assert!(left_behind(&report, LeftBehindReason::StillLinked).contains(&alpha_old));
}

/// Set the extended attribute `name` on `path`; `false` when the volume
/// does not support it (a test then has nothing to prove).
#[cfg(unix)]
fn set_xattr(path: &Path, name: &str, value: &[u8]) -> bool {
    xattr::set(path, name, value).is_ok()
}

/// Round-2 #5: the copy keeps directory modes and extended attributes on
/// folders and files (macOS `com.apple.*` names included).
#[cfg(unix)]
#[test]
fn the_move_keeps_directory_modes_and_extended_attributes() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    fs::create_dir_all(old.join("private")).unwrap();
    fs::write(old.join("private/key.txt"), "k").unwrap();
    fs::set_permissions(old.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&old, fs::Permissions::from_mode(0o750)).unwrap();
    let mut attrs = vec![
        ("user.skillshub.test", old.join("refs")),
        ("user.skillshub.test", old.join("SKILL.md")),
    ];
    if cfg!(target_os = "macos") {
        attrs.push(("com.apple.metadata:kMDItemWhereFroms", old.join("refs")));
        attrs.push(("com.apple.FinderInfo", old.join("private")));
    }
    let value = |name: &str| -> Vec<u8> {
        if name == "com.apple.FinderInfo" {
            let mut info = vec![0u8; 32];
            info[0..4].copy_from_slice(b"TEXT");
            info
        } else {
            b"kept".to_vec()
        }
    };
    let supported = attrs
        .iter()
        .all(|(name, path)| set_xattr(path, name, &value(name)));

    f.run();

    let new = f.central(&alpha);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(
        mode(&new.join("private")),
        0o700,
        "a private folder stays private"
    );
    assert_eq!(mode(&new), 0o750);
    if supported {
        for (name, path) in &attrs {
            let moved = new.join(path.strip_prefix(&old).unwrap());
            assert_eq!(
                xattr::get(&moved, name).unwrap(),
                Some(value(name)),
                "{name} on {moved:?}"
            );
        }
    }
    assert!(!old.exists());
}

/// Round-2 #6: two names of one file inside a skill stay one file.
#[test]
fn the_move_keeps_hardlinks_inside_a_skill() {
    use crate::core::removal_fence::EntryId;
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    fs::hard_link(old.join("refs/notes.md"), old.join("notes-again.md")).unwrap();

    f.run();

    let new = f.central(&alpha);
    let (a, a_links) = EntryId::with_links(&new.join("refs/notes.md")).unwrap();
    let (b, _) = EntryId::with_links(&new.join("notes-again.md")).unwrap();
    assert_eq!(a, b, "one file, two names");
    assert_eq!(a_links, 2);
    assert!(
        !old.exists(),
        "the old copy, a proven duplicate, is cleaned"
    );
}

/// Round-2 #6: a file whose other name lies outside the skill cannot be
/// relocated as one file — the skill stays where it is.
#[test]
fn a_hardlink_reaching_outside_the_skill_keeps_it_in_place() {
    let mut f = fixture(&[]);
    let alpha = f.install("alpha");
    let old = f.central(&alpha);
    let outside = f.dir.path().join("outside-notes.md");
    fs::hard_link(old.join("refs/notes.md"), &outside).unwrap();

    let report = f.run();

    assert_eq!(f.central(&alpha), old, "alpha stays where it is");
    assert!(old.join("refs/notes.md").is_file());
    match kept_reason(&report, &alpha) {
        crate::core::library_move::SkillKept::Unrelocatable { entry, cause } => {
            assert_eq!(
                cause,
                crate::core::library_move::UnrelocatableCause::HardlinkOutside
            );
            assert_eq!(PathBuf::from(entry), old.join("refs/notes.md"));
        }
        other => panic!("expected unrelocatable, got {other:?}"),
    }
}

/// Round-2 #7: the preview's "Move N skills" counts only the skills that
/// move — a skill kept in place (a special file, a shared copy) is not one.
#[cfg(unix)]
#[test]
fn preview_does_not_count_kept_skills_as_moving() {
    let mut f = fixture(&[]);
    f.install("alpha");
    let special = f.install("special");
    let made = std::process::Command::new("mkfifo")
        .arg(f.central(&special).join("pipe"))
        .status()
        .expect("mkfifo");
    assert!(made.success());

    let preview = preview_library_move(&f.store, &f.paths, &f.dest()).expect("preview");

    assert_eq!(preview.skills, 1, "only alpha moves");
    assert_eq!(preview.kept, 1);
}

/// The extended attributes the copy carries and compares: on Linux the
/// owner's `user.*` namespace; on macOS every name, `com.apple.*` included,
/// but the two the system alone owns (the kernel assigns
/// `com.apple.provenance` to each new file and ignores writes to it; SIP
/// forbids writing `com.apple.rootless`) — comparing those would fail every
/// real Library's verification.
#[cfg(unix)]
#[test]
fn the_compared_extended_attributes_are_the_ones_a_process_owns() {
    use super::compared_xattr;
    use std::ffi::OsStr;
    assert!(compared_xattr(OsStr::new("user.note")));
    if cfg!(target_os = "linux") {
        for system in ["security.selinux", "system.posix_acl_access", "trusted.x"] {
            assert!(!compared_xattr(OsStr::new(system)), "{system}");
        }
    } else {
        for owned in [
            "com.apple.FinderInfo",
            "com.apple.ResourceFork",
            "com.apple.quarantine",
            "com.apple.metadata:kMDItemWhereFroms",
            "com.apple.macl",
        ] {
            assert!(compared_xattr(OsStr::new(owned)), "{owned}");
        }
        for system in ["com.apple.provenance", "com.apple.rootless"] {
            assert!(!compared_xattr(OsStr::new(system)), "{system}");
        }
    }
}

// ---------------------------------------------------------------------------
// Round-4 regressions: the round-3 reviews' probes
// (`.scratch/reviews/round20-t03-move-library-review.md` § Round 3 reviews).
// ---------------------------------------------------------------------------

/// A move interrupted — as a crash would — right after its clean renamed
/// the first old copy aside. Answers that skill (id, old path, link).
fn crash_after_set_aside(f: &Fixture, skills: &[(String, PathBuf, PathBuf)]) -> (String, PathBuf) {
    use crate::core::library_move::test_seams;
    test_seams::crash_after_set_aside();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.run())).is_err());
    let (id, old, _) = skills
        .iter()
        .find(|(_, old, _)| !old.exists())
        .expect("one old copy is set aside");
    (id.clone(), old.clone())
}

/// The `.skills-hub-clean-*` folders in the old Library folder.
fn set_aside_dirs(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".skills-hub-clean-")
        })
        .map(|e| e.path())
        .collect()
}

/// A1 / S4 (`review_aside_missing_destination_restores_last_copy`): a crash
/// right after an old copy was renamed aside, then its new copy is deleted.
/// The set-aside copy is the last one: the resume puts it back at its own
/// path and names it with its skill — never an anonymous `unrecorded`.
#[test]
fn review_aside_missing_destination_restores_last_copy() {
    use crate::core::library_move::resume_library_move;
    let (f, skills, _) = crash_fixture();
    let (id, old) = crash_after_set_aside(&f, &skills);
    fs::remove_dir_all(f.central(&id)).unwrap();

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    assert!(
        old.join("SKILL.md").is_file(),
        "the last copy is back at its own path"
    );
    assert_no_set_aside_left(&f.paths.central_dir);
    let item = report
        .left_behind
        .iter()
        .find(|item| Path::new(&item.path) == old)
        .unwrap_or_else(|| panic!("{old:?} reported: {:?}", report.left_behind));
    assert_eq!(item.reason, LeftBehindReason::DestinationMissing);
    assert_eq!(item.skill_id.as_deref(), Some(id.as_str()));
    assert!(
        left_behind(&report, LeftBehindReason::Unrecorded).is_empty(),
        "{:?}",
        report.left_behind
    );
}

/// A1 / S4 (`review_aside_replaced_old_is_reported_with_skill_identity`): a
/// crash right after an old copy was renamed aside, then another folder
/// takes its old path. The replacement is never touched; the set-aside copy
/// stays where it is and is reported there, with its skill.
#[test]
fn review_aside_replaced_old_is_reported_with_skill_identity() {
    use crate::core::library_move::resume_library_move;
    let (f, skills, _) = crash_fixture();
    let (id, old) = crash_after_set_aside(&f, &skills);
    let aside = set_aside_dirs(&f.paths.central_dir)
        .pop()
        .expect("a set-aside folder")
        .join(old.file_name().unwrap());
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("mine.txt"), "the operator's").unwrap();

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    assert_eq!(
        fs::read_to_string(old.join("mine.txt")).unwrap(),
        "the operator's",
        "the replacement survives"
    );
    assert!(aside.join("SKILL.md").is_file(), "the set-aside copy stays");
    let item = report
        .left_behind
        .iter()
        .find(|item| item.reason == LeftBehindReason::SetAside)
        .unwrap_or_else(|| panic!("the set-aside copy reported: {:?}", report.left_behind));
    assert_eq!(PathBuf::from(&item.path), aside);
    assert_eq!(item.skill_id.as_deref(), Some(id.as_str()));
    assert!(
        left_behind(&report, LeftBehindReason::Unrecorded).is_empty(),
        "nothing of it reads as unrecorded: {:?}",
        report.left_behind
    );
}

/// A1 / S4: a journal that no longer describes the Library touches nothing
/// — but a copy its own clean had renamed aside is put back where it was,
/// not left hidden.
#[test]
fn a_stale_journal_puts_a_set_aside_copy_back() {
    use crate::core::library_move::resume_library_move;
    let (f, skills, _) = crash_fixture();
    let (id, old) = crash_after_set_aside(&f, &skills);
    let mut journal = journal_json(&f);
    journal["to"] = f
        .dir
        .path()
        .join("some-other-library")
        .to_string_lossy()
        .into_owned()
        .into();
    write_journal(&f, &journal);

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move was pending");

    assert!(old.join("SKILL.md").is_file(), "put back at its own path");
    assert_no_set_aside_left(&f.paths.central_dir);
    assert!(report
        .left_behind
        .iter()
        .any(|item| Path::new(&item.path) == old
            && item.reason == LeftBehindReason::StaleJournal
            && item.skill_id.as_deref() == Some(id.as_str())));
}

/// S3: what a resume did reaches the operator. The resume persists its
/// report (in the step that drops the journal); the frontend takes it once.
/// A move's own report is its command's answer and is never persisted.
#[test]
fn a_resumed_moves_report_is_persisted_and_handed_out_once() {
    use crate::core::library_move::{
        resume_library_move, take_resumed_library_move, LibraryMovePhase,
    };
    let (f, _, _) = crash_fixture();
    assert!(
        take_resumed_library_move(&f.store).unwrap().is_none(),
        "nothing resumed yet"
    );
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Cleaning, 0));

    let report = resume_library_move(
        &f.store,
        &paths_now(&f).central_dir,
        &f.paths.roots,
        NOW + 2,
    )
    .expect("resume")
    .expect("a move is pending");

    let taken = take_resumed_library_move(&f.store)
        .expect("take")
        .expect("the resume's report is handed out");
    assert_eq!(
        serde_json::to_value(&taken).unwrap(),
        serde_json::to_value(&report).unwrap()
    );
    assert!(
        take_resumed_library_move(&f.store).unwrap().is_none(),
        "handed out once"
    );

    // The next move resumes nothing and persists nothing.
    move_library(
        &f.store,
        &paths_now(&f),
        &f.dir.path().join("third-library"),
        NOW + 3,
        |_| {},
    )
    .expect("move");
    assert!(take_resumed_library_move(&f.store).unwrap().is_none());
}

/// S3: a move that first finishes an interrupted one persists that resume's
/// report too — its own report is the command's answer.
#[test]
fn a_move_that_resumes_another_hands_out_the_resumed_report() {
    use crate::core::library_move::{take_resumed_library_move, LibraryMovePhase};
    let (f, _, _) = crash_fixture();
    assert!(crash_move(&f, &f.dest(), LibraryMovePhase::Relinking, 0));
    let third = f.dir.path().join("third-library");

    move_library(&f.store, &paths_now(&f), &third, NOW + 2, |_| {}).expect("move");

    let resumed = take_resumed_library_move(&f.store)
        .unwrap()
        .expect("the resumed move's report");
    assert_eq!(PathBuf::from(&resumed.to), f.dest());
    assert!(!resumed.deployments.is_empty());
}

/// Give the entry at `path` content the move's comparison cannot verify:
/// an extended ACL (macOS), a POSIX ACL (Linux — the `system.*` xattr the
/// kernel keeps it in), a named data stream (Windows). `false` when this
/// volume cannot hold one (a test then has nothing to prove).
fn give_unverifiable_metadata(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("chmod")
            .args(["+a", "everyone allow read"])
            .arg(path)
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(target_os = "linux")]
    {
        // A POSIX ACL in its xattr form: version 2, then (tag, perm, id)
        // entries sorted by tag — owner rwx, user 65534 r-x, group r-x,
        // mask r-x, other r-x (a folder stays searchable).
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in [
            (0x01u16, 7u16, u32::MAX),
            (0x02, 5, 65534),
            (0x04, 5, u32::MAX),
            (0x10, 5, u32::MAX),
            (0x20, 5, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        xattr::set(path, "system.posix_acl_access", &acl).is_ok()
    }
    #[cfg(windows)]
    {
        // Every Windows volume these tests run on (NTFS) holds them: a write
        // that fails is a broken probe, never a skipped case.
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":skillshub-note");
        fs::write(PathBuf::from(stream), "unique bytes").expect("write a named data stream");
        true
    }
}

/// A2 (round-3 reviews): content the comparison cannot verify — an ACL,
/// file capabilities, a Windows alternate data stream — would be lost by a
/// copy that still verifies "the same", then removed with the old copy.
/// A skill carrying any keeps its place, and the report names the entry.
#[test]
fn a_skill_carrying_metadata_the_move_cannot_verify_stays_where_it_is() {
    for (case, entry) in [
        ("a file", "refs/notes.md"),
        ("a folder", "refs"),
        ("the skill's own folder", ""),
    ] {
        let mut f = fixture(&[]);
        let alpha = f.install("alpha");
        let beta = f.install("beta");
        let old = f.central(&alpha);
        let marked = if entry.is_empty() {
            old.clone()
        } else {
            old.join(entry)
        };
        if !give_unverifiable_metadata(&marked) {
            return; // this volume holds none
        }

        let preview = preview_library_move(&f.store, &f.paths, &f.dest()).expect("preview");
        let report = f.run();

        assert_eq!(
            (preview.skills, preview.kept),
            (1, 1),
            "{case}: only beta moves"
        );
        assert_eq!(f.central(&alpha), old, "{case}: alpha stays where it is");
        assert!(old.join("refs/notes.md").is_file(), "{case}");
        assert!(f.central(&beta).starts_with(f.dest()), "{case}: beta moved");
        match kept_reason(&report, &alpha) {
            crate::core::library_move::SkillKept::Unrelocatable { entry, cause } => {
                assert_eq!(
                    cause,
                    crate::core::library_move::UnrelocatableCause::UnverifiableMetadata,
                    "{case}"
                );
                assert_eq!(PathBuf::from(entry), marked, "{case}");
            }
            other => panic!("{case}: expected unrelocatable, got {other:?}"),
        }
    }
}

/// A2: which extended attributes hold content the comparison cannot verify.
/// On Linux every name outside `user.*` — a POSIX ACL (`system.*`), file
/// capabilities and integrity data (`security.*`), `trusted.*` — but the
/// policy-assigned security label (`security.selinux`, SMACK): a copy gets
/// its own from policy, so a label is never a reason to keep a skill. On
/// macOS every name is compared or the system's own; nothing is
/// unverifiable through xattrs (an ACL is read through its own API).
#[cfg(unix)]
#[test]
fn the_unverifiable_extended_attributes() {
    use super::unverifiable_xattr;
    use std::ffi::OsStr;
    assert!(!unverifiable_xattr(OsStr::new("user.note")));
    if cfg!(target_os = "linux") {
        for name in [
            "system.posix_acl_access",
            "system.posix_acl_default",
            "security.capability",
            "security.ima",
            "trusted.overlay.opaque",
        ] {
            assert!(unverifiable_xattr(OsStr::new(name)), "{name}");
        }
        for label in [
            "security.selinux",
            "security.SMACK64",
            "security.SMACK64EXEC",
        ] {
            assert!(!unverifiable_xattr(OsStr::new(label)), "{label}");
        }
    } else {
        for name in [
            "com.apple.provenance",
            "com.apple.FinderInfo",
            "com.apple.quarantine",
        ] {
            assert!(!unverifiable_xattr(OsStr::new(name)), "{name}");
        }
    }
}

/// A 1.3.4 report stored by an interrupted move's resume, as 1.3.4 wrote it:
/// its row references carry no `folder_key`.
const STORED_1_3_4_REPORT: &str = include_str!("fixtures/library-move-report-1.3.4.json");

/// Round 20 t09 review finding 8: `RowRef::folder_key` stays required on the
/// wire, and a stored 1.3.4 report still decodes — each reference gets the
/// key the backend's folder rule gives its scope and Tool, so Amp's and Kimi's
/// pre-1.4.0 rows name their one folder at both scopes.
#[test]
fn a_stored_1_3_4_report_decodes_with_each_rows_folder() {
    crate::core::tool_adapters::test_overrides::kimi_on_amps_folder();
    use crate::core::artifact_removal::RowRef;
    use crate::core::library_move::{decode_stored_report, RelinkStatus};

    assert!(
        serde_json::from_str::<crate::core::library_move::LibraryMoveReport>(STORED_1_3_4_REPORT)
            .is_err(),
        "test premise: the wire type still requires folder_key"
    );

    let report = decode_stored_report(STORED_1_3_4_REPORT).expect("a 1.3.4 report decodes");

    let folders: Vec<Vec<(&str, &str, &str)>> = report
        .deployments
        .iter()
        .map(|deployment| {
            deployment
                .rows
                .iter()
                .map(|row| match row {
                    RowRef::GlobalTarget {
                        tool, folder_key, ..
                    } => ("global", tool.as_str(), folder_key.as_str()),
                    RowRef::Assignment {
                        tool, folder_key, ..
                    } => ("project", tool.as_str(), folder_key.as_str()),
                })
                .collect()
        })
        .collect();
    assert_eq!(
        folders,
        vec![
            vec![("global", "amp", "amp"), ("global", "kimi_cli", "amp")],
            vec![("global", "claude_code", "claude_code")],
            vec![
                ("project", "kimi_cli", "agents_skills"),
                ("project", "amp", "agents_skills"),
            ],
            vec![("project", "trae_cn", "trae")],
        ]
    );
    // Nothing else is rewritten: the rest of the report reads as stored.
    assert_eq!(report.from, "/Users/op/.skillshub");
    assert_eq!(report.skills.len(), 2);
    assert!(matches!(
        report.deployments[0].status,
        RelinkStatus::Relinked { .. }
    ));
    assert_eq!(report.left_behind.len(), 2);
}

/// The compatibility step fills only a missing key: a current report (keys
/// present) round-trips as itself, and a malformed one still fails.
#[test]
fn the_stored_report_decoder_leaves_a_current_report_alone() {
    use crate::core::library_move::decode_stored_report;

    let mut current: serde_json::Value = serde_json::from_str(STORED_1_3_4_REPORT).unwrap();
    current["deployments"][0]["rows"][1]["folder_key"] = "custom-folder".into();
    let decoded = decode_stored_report(&current.to_string()).unwrap();
    assert_eq!(
        serde_json::to_value(&decoded.deployments[0].rows[1]).unwrap()["folder_key"],
        "custom-folder"
    );

    let mut broken = current;
    broken["deployments"][0]["rows"][0]["scope"] = "nowhere".into();
    assert!(decode_stored_report(&broken.to_string()).is_err());
}

/// End to end: a 1.3.4 report sitting in the settings table is handed out by
/// the take, decoded, instead of being dropped.
#[test]
fn a_stored_1_3_4_report_is_handed_out_not_dropped() {
    use crate::core::library_move::take_resumed_library_move;
    let (_db, store) = {
        let dir = tempfile::tempdir().unwrap();
        let store = SkillStore::new(dir.path().join("test.db"));
        store.ensure_schema().unwrap();
        (dir, store)
    };
    store
        // `settings::keys::LIBRARY_MOVE_RESUMED`, as 1.3.4 stored it.
        .set_setting("library_move_resumed_report", STORED_1_3_4_REPORT)
        .unwrap();

    let report = take_resumed_library_move(&store)
        .unwrap()
        .expect("the stored report is handed out");
    assert_eq!(report.deployments.len(), 4);
    assert!(take_resumed_library_move(&store).unwrap().is_none());
}
