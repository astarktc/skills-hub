pub mod projects;

use anyhow::Context;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Channel;
use tauri::{Manager, State};
use tauri_plugin_opener::OpenerExt;

use std::path::PathBuf;
use std::sync::Arc;

use crate::core::artifact_removal::RemovalReport;
use crate::core::cache_cleanup::{cleanup_git_cache_dirs, GitCacheCleanup};
use crate::core::cancel_token::CancelToken;
use crate::core::clock::now_ms;
use crate::core::credentials::KeyringStore;
use crate::core::environment::{expand_home_path, home_dir, HostRoots};
use crate::core::errors::{RevealPathFailure, SignalError};
use crate::core::featured_skills::{fetch_featured_skills, FeaturedSkill};
use crate::core::global_sync::{
    BatchOverride, BatchPolicy, BatchSkill, BatchTargetOutcome, OverrideDecision,
};
use crate::core::install_batch::{InstallBatchReport, InstallRequest, InstallSource};
use crate::core::installer::{
    clone_for_explore_preview, list_git_skills, list_local_skills, GitSkillListing, InstallerPaths,
    LocalSkillCandidate,
};
use crate::core::library_move::{LibraryMovePreview, LibraryMoveProgress, LibraryMoveReport};
use crate::core::log_reveal::{log_reveal_target, resolve_reveal_item};
use crate::core::onboarding::{build_onboarding_plan, OnboardingPlan, OnboardingScanScope};
use crate::core::onboarding_import::{
    import_onboarding_selection as import_onboarding_selection_core, ImportPhase, ImportPolicy,
    ImportReport, ImportSelection,
};
use crate::core::redeploy::{RedeployPreview, RedeployProgress, RedeployReport, RedeployRequest};
use crate::core::refresh::{
    refresh_managed_skills as refresh_managed_skills_core, RefreshPhase, RefreshReport,
    RefreshSelection,
};
use crate::core::repoint::RepointTarget;
use crate::core::settings::{
    apply_setting, load_settings, onboarding_scan_selection, placement_settings,
    record_installed_tools, AppSettings, GlobalFolderCatalog, SettingUpdate, SharedFolder,
    SharedFolderPreferenceSave,
};
use crate::core::skill_catalog::{managed_skill_catalog, ManagedSkillEntry};
use crate::core::skill_disable::{DisableScope, EnableReport};
use crate::core::skill_discovery::InvocationMode;
use crate::core::skill_edits::InvocationEditReport;
use crate::core::skill_store::SkillStore;
use crate::core::skills_search::{
    search_skills_online as search_skills_online_core, OnlineSkillResult,
};
use crate::core::sync_status::{SyncMode, SyncStatus};
use crate::core::tool_adapters::catalog::{DuplicateReads, GlobalPlacement};
use crate::core::tool_adapters::reads::DuplicateBehaviour;
use crate::core::tool_adapters::{
    global_tool_entries, installed_keys, project_tool_entries, ToolCatalogEntry,
};
use crate::core::unlocatable::{detach_from_source, UnlocatableState};

// Preserve the command seam's public error vocabulary after moving its owner.
pub use crate::core::errors::CommandError;
#[cfg(test)]
pub(crate) use crate::core::errors::GitCloneFailureKind;

/// Production environment adapter for the central repo: `.skillshub` lives
/// under the operator's home, or under the app data dir when no home can be
/// resolved. The only place the wiring tier reads Tauri paths for core.
pub(crate) fn resolve_central_repo_path_for_app(
    app: &tauri::AppHandle,
    store: &SkillStore,
) -> Result<PathBuf, anyhow::Error> {
    crate::core::settings::resolve_central_repo_path(store, &settings_fallback_root(app)?)
}

/// Root under which the default central repo lives (see
/// `settings::resolve_central_repo_path`): home, else the app data dir.
/// The onboarding scan's scope, resolved from the saved settings exactly as
/// the frontend scopes the new-tools popup: "only scan selected tools" on
/// with a saved selection scopes to it; otherwise every detected Tool (a
/// corrupt selection reads as unsaved here — the sync path refuses it
/// separately). Both the plan and the import that acts on it use this.
fn onboarding_scan_scope(store: &SkillStore) -> Result<OnboardingScanScope, anyhow::Error> {
    Ok(match onboarding_scan_selection(store)? {
        Some(selected) => OnboardingScanScope::Selected(selected),
        None => OnboardingScanScope::Installed,
    })
}

/// The OS credential store the GitHub token lives in (Keychain / Credential
/// Manager / Secret Service), constructed at the seam like
/// `installer_paths` so core never reaches for it itself. Stateless; every
/// read/write goes to the OS store.
pub(crate) fn credential_store() -> KeyringStore {
    KeyringStore::new()
}

fn settings_fallback_root(app: &tauri::AppHandle) -> Result<PathBuf, anyhow::Error> {
    match home_dir() {
        Ok(home) => Ok(home),
        Err(_) => app
            .path()
            .app_data_dir()
            .context("failed to resolve app data dir"),
    }
}

/// Resolve every root the installer needs once, at the command seam.
fn installer_paths(
    app: &tauri::AppHandle,
    store: &SkillStore,
) -> Result<InstallerPaths, anyhow::Error> {
    Ok(InstallerPaths {
        roots: HostRoots::resolve()?,
        central_dir: resolve_central_repo_path_for_app(app, store)?,
        cache_dir: app
            .path()
            .app_cache_dir()
            .context("failed to resolve app cache dir")?,
    })
}

/// A local folder the operator typed, as it is stored from now on: a relative
/// path leads from where the app runs at this moment, so it is made absolute here
/// and names the same folder later. Any other spelling is core's to read.
fn stored_folder(typed: &str) -> String {
    let path = std::path::Path::new(typed);
    if typed.is_empty() || path.is_absolute() || path.starts_with("~") {
        return typed.to_string();
    }
    std::path::absolute(path).map_or_else(
        |_| typed.to_string(),
        |absolute| absolute.to_string_lossy().into_owned(),
    )
}

#[derive(Debug, Serialize, Type)]
pub struct ToolInfoDto {
    pub key: String,
    pub label: String,
    pub installed: bool,
    /// The folder key of the Deployment folder serving this harness at the
    /// list's scope (`core::placement`). Deployment rows, the project matrix
    /// and the saved selection are keyed by folder: the frontend matches a
    /// harness to its rows through this key, never through a path.
    pub folder_key: String,
    /// Keys of every listed tool sharing this tool's skills dir (global dir
    /// for the global list, project dir for the project list), in adapter
    /// order, including this tool itself (len >= 1). The backend owns the
    /// shared-dir invariant; the frontend only presents it, never re-deriving
    /// it from `placement.skills_dir` (see `ToolCatalogEntry`).
    pub shared_with: Vec<String>,
    /// Display labels of the constituent tools absorbed into this entry when
    /// it is a virtual group (project-scope AgentsStandard) — its reader-only
    /// harnesses included; empty for real tools. The backend owns group
    /// membership; the frontend only presents it (its count is the group
    /// label's "(N harnesses)").
    pub constituents: Vec<String>,
    /// The reader-only harnesses reading this entry's folder, with their
    /// detected state — the global `.agents/skills` entry only; empty
    /// elsewhere. Never selectable: they have no folder of their own.
    pub readers: Vec<ReaderHarnessDto>,
    /// Where the tool lives and how it is deployed to — the global list only;
    /// `null` in the project list (see `ToolCatalogEntry::placement`).
    pub placement: Option<ToolPlacementDto>,
    /// The cross-read warning's pairs: set when this installed harness also
    /// reads, by default, the deploy dirs of the installed harnesses `keys`,
    /// so a skill deployed to it and to one of them shows up twice here (or
    /// worse — `behaviour`). Resolved by the backend from the registry; the
    /// frontend intersects `keys` with the selection and never re-derives a
    /// read from a dir. `null` without a pair, and always in the project list.
    pub duplicate_readers: Option<DuplicateReadsDto>,
}

/// One harness's cross-read pairs (`ToolInfoDto::duplicate_readers`).
#[derive(Debug, Serialize, Type)]
pub struct DuplicateReadsDto {
    /// The other installed harnesses whose deploy dir this one reads, in
    /// registry order (len >= 1). Never a shared skills dir sibling.
    pub keys: Vec<String>,
    /// What this harness does with the second copy.
    pub behaviour: DuplicateBehaviour,
}

/// A reader-only harness listed under the entry whose folder it reads.
#[derive(Debug, Serialize, Type)]
pub struct ReaderHarnessDto {
    pub key: String,
    pub label: String,
    pub installed: bool,
    /// Its cross-read pairs, resolved with the entry it is listed under as
    /// its deploy dir: set when that entry and one of `keys` both deployed
    /// would show it a skill twice (or worse — `behaviour`). `null` without a
    /// pair or while undetected.
    pub duplicate_readers: Option<DuplicateReadsDto>,
}

impl From<DuplicateReads> for DuplicateReadsDto {
    fn from(reads: DuplicateReads) -> Self {
        DuplicateReadsDto {
            keys: reads.keys.iter().map(|k| k.to_string()).collect(),
            behaviour: reads.behaviour,
        }
    }
}

/// A global tool's registry placement (the Settings → Harnesses row).
#[derive(Debug, Serialize, Type)]
pub struct ToolPlacementDto {
    /// The global skills dir as shown: `~/.claude/skills` under home, the
    /// absolute path under another host root (`RegistryPath::display`).
    pub skills_dir: String,
    /// The detect dirs (any one present marks the tool installed), spelled
    /// like `skills_dir`.
    pub detect_dirs: Vec<String>,
    /// `true`: deployed as a link (symlink → junction → copy fallback); `false`: copied.
    pub supports_symlink: bool,
}

impl From<GlobalPlacement> for ToolPlacementDto {
    fn from(placement: GlobalPlacement) -> Self {
        ToolPlacementDto {
            skills_dir: placement.skills_dir,
            detect_dirs: placement.detect_dirs,
            supports_symlink: placement.supports_symlink,
        }
    }
}

#[derive(Debug, Serialize, Type)]
pub struct ToolStatusDto {
    pub tools: Vec<ToolInfoDto>,
    pub installed: Vec<String>,
    pub newly_installed: Vec<String>,
}

impl From<ToolCatalogEntry> for ToolInfoDto {
    fn from(entry: ToolCatalogEntry) -> Self {
        ToolInfoDto {
            key: entry.key.to_string(),
            label: entry.label.to_string(),
            installed: entry.installed,
            folder_key: entry.folder_key.to_string(),
            shared_with: entry.shared_with.iter().map(|k| k.to_string()).collect(),
            constituents: entry.constituents.iter().map(|k| k.to_string()).collect(),
            readers: entry
                .readers
                .into_iter()
                .map(|reader| ReaderHarnessDto {
                    key: reader.key.to_string(),
                    label: reader.label.to_string(),
                    installed: reader.installed,
                    duplicate_readers: reader.duplicate_readers.map(DuplicateReadsDto::from),
                })
                .collect(),
            placement: entry.placement.map(ToolPlacementDto::from),
            duplicate_readers: entry.duplicate_readers.map(DuplicateReadsDto::from),
        }
    }
}

/// The global harness catalog. Each harness is named in `newly_installed` once: by the
/// first read with `record_detected`, which the app makes at startup to announce them. Any
/// later read leaves it off, names none and records nothing, so a harness installed while
/// the app runs is still new to the next launch.
#[tauri::command]
#[specta::specta]
pub async fn get_tool_status(
    store: State<'_, SkillStore>,
    record_detected: bool,
) -> Result<ToolStatusDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        tool_status(&store, &HostRoots::resolve()?, record_detected)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

fn tool_status(
    store: &SkillStore,
    roots: &HostRoots,
    record_detected: bool,
) -> anyhow::Result<ToolStatusDto> {
    let entries = global_tool_entries(roots, &placement_settings(store)?);
    let installed = installed_keys(&entries);
    let newly_installed = if record_detected {
        record_installed_tools(store, &installed)?
    } else {
        Vec::new()
    };
    Ok(ToolStatusDto {
        tools: entries.into_iter().map(ToolInfoDto::from).collect(),
        installed,
        newly_installed,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn get_project_tool_status() -> Result<ToolStatusDto, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let roots = HostRoots::resolve()?;
        let entries = project_tool_entries(&roots);
        let installed = installed_keys(&entries);
        Ok::<_, anyhow::Error>(ToolStatusDto {
            tools: entries.into_iter().map(ToolInfoDto::from).collect(),
            installed,
            newly_installed: vec![],
        })
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
pub async fn get_onboarding_plan(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
) -> Result<OnboardingPlan, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let roots = HostRoots::resolve()?;
        let central = resolve_central_repo_path_for_app(&app, &store)?;
        let scope = onboarding_scan_scope(&store)?;
        build_onboarding_plan(&roots, &central, &store, &scope)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Clean Now: clear every git cache entry nobody is using. An entry an
/// acquisition holds is skipped and counted (`in_use`), never waited on —
/// the in-use rule lives in `core::cache_cleanup`. Takes no Mutation guard
/// (acquisitions run outside it); the frontend runs it under `runAction`.
#[tauri::command]
#[specta::specta]
pub async fn clear_git_cache_now(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
) -> Result<GitCacheCleanup, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let central_dir = resolve_central_repo_path_for_app(&app, &store)?;
        cleanup_git_cache_dirs(
            &app,
            &store,
            &central_dir,
            std::time::Duration::from_secs(0),
        )
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Reveal the app log file — where `tauri-plugin-log` writes (`LogDir`,
/// see `lib.rs`) — selected in its folder in the operator's file manager
/// (the folder itself when no file exists yet). The backend log is partial
/// forensics for earlier runs — backend-logged events only, not a record of
/// what a Notification reported. Both the paths and the opener are resolved
/// here at the command seam: `core` never sees the app handle; it owns only
/// the reveal rule (`core::log_reveal::log_reveal_target`). Every failure
/// on the way reaches the operator as `RevealLogFailed` with the chain as
/// diagnostics.
#[tauri::command]
#[specta::specta]
pub async fn open_log_folder(app: tauri::AppHandle) -> Result<(), CommandError> {
    let log_dir = app
        .path()
        .app_log_dir()
        .context("failed to resolve app log dir")
        .map_err(reveal_log_failed)?;
    // Same derivation as tauri-plugin-log's `LogDir { file_name: None }`
    // target: `app_log_dir/<package name>.log` (the product name, e.g.
    // "Skills Hub.log"), so the file revealed is the one the plugin writes.
    let log_file = log_dir.join(&app.package_info().name).with_extension("log");
    tauri::async_runtime::spawn_blocking(move || {
        // The log plugin creates the dir at startup; revealing a missing one
        // would surface an opaque opener error, so make it exist first.
        std::fs::create_dir_all(&log_dir)
            .with_context(|| format!("failed to create log dir {:?}", log_dir))?;
        let existing_log_file = log_file.is_file().then_some(log_file.as_path());
        let target = log_reveal_target(&log_dir, existing_log_file);
        match &target.selected {
            Some(item) => app
                .opener()
                .reveal_item_in_dir(item)
                .with_context(|| format!("failed to reveal log path {:?}", item)),
            None => app
                .opener()
                .open_path(target.folder.to_string_lossy(), None::<&str>)
                .with_context(|| format!("failed to open log dir {:?}", target.folder)),
        }
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(reveal_log_failed)
}

/// Reveal a path a report named — a Sync target a Delete could not remove
/// (D16's "Reveal in Finder") — in the operator's file manager. Core admits
/// only a path the app manages (a recorded Sync target or a path inside the
/// central repo) and picks the item to **select**: the path while it is
/// there, else its nearest existing ancestor (`core::log_reveal`). Nothing is
/// ever opened with its default handler. A refusal, a vanished path and an
/// opener failure all reach the operator as `RevealPathFailed { reason }`.
#[tauri::command]
#[specta::specta]
pub async fn reveal_path(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    path: String,
) -> Result<(), CommandError> {
    let store = store.inner().clone();
    let roots = HostRoots::resolve().map_err(CommandError::from_anyhow)?;
    let central_repo =
        resolve_central_repo_path_for_app(&app, &store).map_err(CommandError::from_anyhow)?;
    let reported = path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let item = resolve_reveal_item(
            &store,
            &roots,
            &central_repo,
            &crate::core::occupants::reported(),
            &path,
            |p| p.symlink_metadata().is_ok(),
            |p| std::fs::canonicalize(p).ok(),
        )?;
        app.opener().reveal_item_in_dir(&item).map_err(|err| {
            anyhow::Error::from(SignalError::RevealPathFailed {
                path: reported,
                reason: RevealPathFailure::Opener,
                detail: format!("failed to reveal {item:?}: {err:#}"),
            })
        })
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Every failure of "Open log folder" is one typed condition carrying the
/// chain as diagnostics, so the operator reads it as its own message.
fn reveal_log_failed(err: anyhow::Error) -> CommandError {
    CommandError::from(SignalError::RevealLogFailed {
        detail: format!("{err:#}"),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn get_settings(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
) -> Result<AppSettings, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        load_settings(&store, &credential_store(), &settings_fallback_root(&app)?)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Persist one setting and return the effective snapshot. The Library
/// folder is not one of them: `move_library` is its only writer.
#[tauri::command]
#[specta::specta]
pub async fn update_setting(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    update: SettingUpdate,
) -> Result<AppSettings, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        apply_setting(
            &store,
            &credential_store(),
            &settings_fallback_root(&app)?,
            update,
        )
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// The global Deployment folders as Settings shows them: a card per folder, who
/// sees a skill twice, and what turning the shared-folder preference off asks.
/// Read-only. Detection is sampled on every call.
#[tauri::command]
#[specta::specta]
pub async fn get_global_folders(
    store: State<'_, SkillStore>,
) -> Result<GlobalFolderCatalog, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::core::settings::global_folder_catalog(&store, &HostRoots::resolve()?)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Save the shared-folder preference for future Deployments, with the folders
/// that are on under it. Nothing deployed is touched. What serves a harness
/// (`folder_key`) can change, as with the both-folders choice: read the folder
/// catalog and the tool status again after either.
#[tauri::command]
#[specta::specta]
pub async fn save_shared_folder_preference(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    save: SharedFolderPreferenceSave,
) -> Result<AppSettings, CommandError> {
    save_folder_settings(app, store, move |store| {
        crate::core::settings::save_shared_folder_preference(store, &HostRoots::resolve()?, save)
    })
    .await
}

/// Save which shared folder serves a harness that reads both, for future
/// Deployments. No folder is turned on or off; nothing deployed is touched.
#[tauri::command]
#[specta::specta]
pub async fn save_both_folders(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    choice: SharedFolder,
) -> Result<AppSettings, CommandError> {
    save_folder_settings(app, store, move |store| {
        crate::core::settings::save_both_folders(store, choice)
    })
    .await
}

/// Save the global Deployment folders that are on, all of them, by folder key.
/// Nothing is deployed to one turned on or removed from one turned off.
#[tauri::command]
#[specta::specta]
pub async fn save_folder_selection(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    folders: Vec<String>,
) -> Result<AppSettings, CommandError> {
    save_folder_settings(app, store, move |store| {
        crate::core::settings::save_folder_selection(store, &folders)
    })
    .await
}

/// Run one folder settings save and answer the settings in force after it.
async fn save_folder_settings(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    save: impl FnOnce(&SkillStore) -> Result<(), anyhow::Error> + Send + 'static,
) -> Result<AppSettings, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        save(&store)?;
        load_settings(&store, &credential_store(), &settings_fallback_root(&app)?)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// What the Move Library folder confirmation states for `destination`
/// (`~` expanded here): the skill counts and the cloud-sync warning. Refuses
/// a destination exactly as `move_library` would (bar the write probe).
/// Read-only.
#[tauri::command]
#[specta::specta]
pub async fn preview_library_move(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    destination: String,
) -> Result<LibraryMovePreview, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        let dest = expand_home_path(&destination)?;
        crate::core::library_move::preview_library_move(&store, &paths, &dest)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Move Library folder: copy every locatable skill to `destination` (`~`
/// expanded here), switch every record and the setting together, re-point
/// every owned linked Deployment and remove the old copies through the
/// removal fence. Answers the report with the catalog read after
/// settlement; streams progress. Not cancellable.
#[tauri::command]
#[specta::specta]
pub async fn move_library(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    destination: String,
    on_progress: Channel<LibraryMoveProgress>,
) -> Result<LibraryMoveResultDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        let dest = expand_home_path(&destination)?;
        let report =
            crate::core::library_move::move_library(&store, &paths, &dest, now_ms(), |progress| {
                let _ = on_progress.send(progress);
            })?;
        Ok::<_, anyhow::Error>(LibraryMoveResultDto {
            report,
            skills: managed_skill_dtos(&store)?,
        })
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// The report of an interrupted Library move a resume finished (at startup,
/// or first thing by a later move), handed out once: taking it removes it.
/// `null` when none is waiting.
#[tauri::command]
#[specta::specta]
pub async fn take_resumed_library_move(
    store: State<'_, SkillStore>,
) -> Result<Option<LibraryMoveReport>, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::core::library_move::take_resumed_library_move(&store)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// The launch check's facts (round 20 #108): the report of the journal finish
/// startup ran (taken once: `null` when it settled nothing or was already
/// taken) and the redeploy preview — what the launch offer and the Harnesses
/// pane's "Move N Deployments" line state. Read-only but for the take.
#[tauri::command]
#[specta::specta]
pub async fn get_redeploy_launch_check(
    store: State<'_, SkillStore>,
) -> Result<RedeployLaunchCheck, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let finished = crate::core::redeploy::take_finished_journal(&store)?;
        let preview = crate::core::redeploy::preview(
            &store,
            &HostRoots::resolve()?,
            &placement_settings(&store)?,
        )?;
        Ok::<_, anyhow::Error>(RedeployLaunchCheck { finished, preview })
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// `get_redeploy_launch_check`'s answer.
#[derive(Debug, Serialize, Type)]
pub struct RedeployLaunchCheck {
    pub finished: Option<RedeployReport>,
    pub preview: RedeployPreview,
}

/// Redeploy: move every Deployment, global or in a project, placement says
/// belongs somewhere else — deploy first, switch the rows with a journal, remove only what is
/// provably ours. `request` is the work an offer showed, done or refused whole
/// (`REDEPLOY_PREVIEW_CHANGED`), or the answers to the one ask that run raised.
/// Answers one report over both scopes, the catalog
/// read after it and the preview of what is still pending; the project world
/// re-reads its own views. Streams progress. Not cancellable.
#[tauri::command]
#[specta::specta]
pub async fn redeploy_deployments(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    request: RedeployRequest,
    on_progress: Channel<RedeployProgress>,
) -> Result<RedeployResultDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        let report = crate::core::redeploy::redeploy(
            &store,
            &paths.roots,
            &paths.central_dir,
            &request,
            now_ms(),
            |progress| {
                let _ = on_progress.send(progress);
            },
        )?;
        let preview =
            crate::core::redeploy::preview(&store, &paths.roots, &placement_settings(&store)?)?;
        Ok::<_, anyhow::Error>(RedeployResultDto {
            report,
            skills: managed_skill_dtos(&store)?,
            preview,
        })
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// `redeploy_deployments`' answer: its report, the catalog read after it and
/// what is still pending.
#[derive(Debug, Serialize, Type)]
pub struct RedeployResultDto {
    pub report: RedeployReport,
    pub skills: Vec<ManagedSkillDto>,
    pub preview: RedeployPreview,
}

/// `move_library`'s answer: its report and the catalog read after it.
#[derive(Debug, Serialize, Type)]
pub struct LibraryMoveResultDto {
    pub report: LibraryMoveReport,
    pub skills: Vec<ManagedSkillDto>,
}

#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn list_local_skills_cmd(
    basePath: String,
) -> Result<Vec<LocalSkillCandidate>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let roots = HostRoots::resolve()?;
        let path = std::path::PathBuf::from(basePath);
        list_local_skills(&roots, &path)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn list_git_skills_cmd(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    repoUrl: String,
    targetName: Option<String>,
) -> Result<GitSkillListing, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        list_git_skills(
            &paths,
            &store,
            &credential_store(),
            &repoUrl,
            targetName.as_deref(),
        )
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Progress tick streamed before each candidate of an install batch.
#[derive(Debug, Clone, Serialize, Type)]
pub struct InstallProgressDto {
    pub index: u32,
    pub total: u32,
    pub name: String,
}

/// Add: install a selection of candidates from one source and deploy each
/// to the request's Tools — one batch, one report (`core::install_batch`).
/// Per-candidate failures, cancellations and target collisions are report
/// data; the command itself fails only when its roots cannot be resolved.
/// Honours the cancel token between candidates.
#[tauri::command]
#[specta::specta]
pub async fn install_selection(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    cancel: State<'_, Arc<CancelToken>>,
    mut request: InstallRequest,
    on_progress: Channel<InstallProgressDto>,
) -> Result<InstallBatchReport, CommandError> {
    let store = store.inner().clone();
    let cancel = cancel.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        cancel.reset();
        let paths = installer_paths(&app, &store)?;
        if let InstallSource::Local { root } = &mut request.source {
            *root = stored_folder(root);
        }
        Ok::<_, anyhow::Error>(crate::core::install_batch::install_selection(
            &paths,
            &store,
            &credential_store(),
            &request,
            Some(&cancel),
            now_ms(),
            |p| {
                let _ = on_progress.send(InstallProgressDto {
                    index: p.index as u32,
                    total: p.total as u32,
                    name: p.name.to_string(),
                });
            },
        ))
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// One skill in a batch sync request.
#[derive(Debug, Clone, Deserialize, Type)]
pub struct BatchSyncSkillDto {
    pub skill_id: String,
    pub name: String,
    pub source_path: String,
}

/// The operator's answer to one pair's `TARGET_EXISTS` ask — overwrite the
/// folder, or keep it (the pair is recorded `disabled`) — for the row keyed
/// `tool`, at the `path` the ask showed: the answer applies only while that
/// row's destination is still that path (`global_sync::BatchOverride`).
#[derive(Debug, Clone, Deserialize, Type)]
pub struct BatchSyncOverrideDto {
    pub skill_id: String,
    pub tool: String,
    pub path: String,
    pub decision: OverrideDecision,
}

impl From<BatchSyncOverrideDto> for BatchOverride {
    fn from(o: BatchSyncOverrideDto) -> Self {
        BatchOverride {
            skill_id: o.skill_id,
            tool_key: o.tool,
            decision: o.decision,
            path: Some(std::path::PathBuf::from(o.path)),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct BatchSyncPolicyDto {
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub overwrite_if_same_content: bool,
    #[serde(default)]
    pub overrides: Vec<BatchSyncOverrideDto>,
}

/// Progress tick streamed over the command's channel before each attempted
/// (skill, tool) pair.
#[derive(Debug, Clone, Serialize, Type)]
pub struct SyncProgressDto {
    pub index: u32,
    pub total: u32,
    pub skill_name: String,
    pub tool: String,
}

/// Sync N skills to M tools in one call. The backend owns the whole
/// choreography — installedness filtering, shared-dir dedupe, overwrite
/// policy, DB record fan-out — and returns a per-target report; per-target
/// failures are data, not command errors.
#[tauri::command]
#[specta::specta]
pub async fn sync_skills_to_tools(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    skills: Vec<BatchSyncSkillDto>,
    tools: Vec<String>,
    policy: BatchSyncPolicyDto,
    on_progress: Channel<SyncProgressDto>,
) -> Result<Vec<BatchTargetOutcome>, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let central_dir = resolve_central_repo_path_for_app(&app, &store)?;
        let batch_skills: Vec<BatchSkill> = skills
            .into_iter()
            .map(|s| BatchSkill {
                skill_id: s.skill_id,
                skill_name: s.name,
                source_path: std::path::PathBuf::from(s.source_path),
            })
            .collect();
        let batch_policy = BatchPolicy {
            overwrite: policy.overwrite,
            overwrite_if_same_content: policy.overwrite_if_same_content,
            overrides: policy
                .overrides
                .into_iter()
                .map(BatchOverride::from)
                .collect(),
        };

        let roots = HostRoots::resolve()?;
        let outcomes = crate::core::global_sync::sync_skills_to_tools(
            &roots,
            &store,
            &central_dir,
            &batch_skills,
            &tools,
            &batch_policy,
            now_ms(),
            |p| {
                let _ = on_progress.send(SyncProgressDto {
                    index: p.index as u32,
                    total: p.total as u32,
                    skill_name: p.skill_name.to_string(),
                    tool: p.tool_key.to_string(),
                });
            },
        );

        Ok::<_, anyhow::Error>(outcomes)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// The overwrite ask's retry for Propagation's global rows (D12): each
/// answer names the row and the path the ask showed, and is settled at that
/// path only (`propagation::resolve_target_collisions`) — never through the
/// sync batch, whose destination may be another folder. Per-row outcomes are
/// report data.
#[tauri::command]
#[specta::specta]
pub async fn resolve_target_collisions(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    decisions: Vec<crate::core::propagation::TargetDecision>,
) -> Result<Vec<BatchTargetOutcome>, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        crate::core::propagation::resolve_target_collisions(&store, &paths, &decisions, now_ms())
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Disable a scope — one (skill, Tool) pair, one skill, or several skills
/// (see **Disabled** in `CONTEXT.md`): its artifacts are removed and their
/// rows kept `disabled`, so no Refresh, Propagation or sync fan-out brings
/// them back. Per-target failures are report data (rows kept `error`, ADR-0002).
#[tauri::command]
#[specta::specta]
pub async fn disable_skill_targets(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    scope: DisableScope,
) -> Result<RemovalReport, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let central_dir = resolve_central_repo_path_for_app(&app, &store)?;
        let roots = HostRoots::resolve()?;
        crate::core::skill_disable::disable_targets(&store, &central_dir, &roots, &scope, now_ms())
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Enable a scope: clear its Disabled marker and re-sync it as a first sync.
/// Per-target outcomes (including `TARGET_EXISTS`) are report data.
/// `overrides` carries the operator's answers to the overwrite ask raised
/// over a previous Enable's collided global pairs (empty on the first call).
#[tauri::command]
#[specta::specta]
pub async fn enable_skill_targets(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    scope: DisableScope,
    overrides: Vec<BatchSyncOverrideDto>,
) -> Result<EnableReport, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let central_dir = resolve_central_repo_path_for_app(&app, &store)?;
        let roots = HostRoots::resolve()?;
        let overrides: Vec<BatchOverride> =
            overrides.into_iter().map(BatchOverride::from).collect();
        crate::core::skill_disable::enable_targets_with(
            &store,
            &central_dir,
            &roots,
            &scope,
            &overrides,
            now_ms(),
        )
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[derive(Debug, Clone, Copy, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RefreshPhaseDto {
    Acquiring,
    Applying,
}

/// Progress tick streamed before each per-skill step of each Refresh phase.
#[derive(Debug, Clone, Serialize, Type)]
pub struct RefreshProgressDto {
    pub index: u32,
    pub total: u32,
    pub skill_name: String,
    pub phase: RefreshPhaseDto,
}

/// Re-acquire Managed skills from their sources, finalize them, and
/// propagate to every Sync target — one batch, one report. `skillIds` of
/// `None` means every Managed skill (Refresh all); a single-skill Update is
/// a batch of one. Per-skill and per-target failures are report data, not
/// command errors.
#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn refresh_managed_skills(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    cancel: State<'_, Arc<CancelToken>>,
    skillIds: Option<Vec<String>>,
    on_progress: Channel<RefreshProgressDto>,
) -> Result<RefreshReport, CommandError> {
    let store = store.inner().clone();
    let cancel = cancel.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        cancel.reset();
        let paths = installer_paths(&app, &store)?;
        let selection = match skillIds {
            Some(ids) => RefreshSelection::Ids(ids),
            None => RefreshSelection::All,
        };
        let report = refresh_managed_skills_core(
            &paths,
            &store,
            &credential_store(),
            selection,
            Some(&cancel),
            |p| {
                let _ = on_progress.send(RefreshProgressDto {
                    index: p.index as u32,
                    total: p.total as u32,
                    skill_name: p.skill_name.to_string(),
                    phase: match p.phase {
                        RefreshPhase::Acquiring => RefreshPhaseDto::Acquiring,
                        RefreshPhase::Applying => RefreshPhaseDto::Applying,
                    },
                });
            },
        )?;
        Ok::<_, anyhow::Error>(report)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Update / Restore use the existing batch-of-one operation, then read the
/// complete catalog after settlement. This is
/// a fresh read, not a transaction across acquisition, the database and disk.
#[tauri::command]
#[specta::specta]
pub async fn update_managed_skill(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    cancel: State<'_, Arc<CancelToken>>,
    skill_id: String,
    on_progress: Channel<RefreshProgressDto>,
) -> Result<SkillMutationResultDto, CommandError> {
    let report = refresh_managed_skills(
        app,
        store.clone(),
        cancel,
        Some(vec![skill_id]),
        on_progress,
    )
    .await?;
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        SkillMutationResultDto::from_report(&store, report)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[derive(Debug, Serialize, Type)]
pub struct SkillMutationResultDto {
    pub report: RefreshReport,
    pub skills: Vec<ManagedSkillDto>,
}

impl SkillMutationResultDto {
    fn from_report(store: &SkillStore, report: RefreshReport) -> anyhow::Result<Self> {
        Ok(Self {
            report,
            skills: managed_skill_dtos(store)?,
        })
    }
}

/// Re-point any Managed skill (`git`, `local` or `imported`) at a GitHub URL
/// or a local folder and update from it (see **Re-point** in `CONTEXT.md`).
/// Like every Update it only brings existing deployments into line; the
/// Update's outcome is report data, answered with the catalog read after
/// settlement.
#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn repoint_skill_source(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    cancel: State<'_, Arc<CancelToken>>,
    skillId: String,
    target: RepointTarget,
) -> Result<SkillMutationResultDto, CommandError> {
    let store = store.inner().clone();
    let cancel = cancel.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        cancel.reset();
        let paths = installer_paths(&app, &store)?;
        let target = match target {
            RepointTarget::Local { path } => RepointTarget::Local {
                path: stored_folder(path.trim()),
            },
            git => git,
        };
        let report = crate::core::repoint::repoint_skill_source(
            &paths,
            &store,
            &credential_store(),
            &skillId,
            target,
            Some(&cancel),
            |_| {},
        )?;
        SkillMutationResultDto::from_report(&store, report)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Resolve a Re-point target for one skill without writing anything: what
/// would land (name, ref, subpath), whether its name matches, and a
/// multi-skill repository's candidates. Refusals throw as for the Re-point;
/// honours the shared cancel token.
#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn preview_repoint_source(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    cancel: State<'_, Arc<CancelToken>>,
    skillId: String,
    target: RepointTarget,
) -> Result<crate::core::repoint::RepointPreview, CommandError> {
    let store = store.inner().clone();
    let cancel = cancel.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        cancel.reset();
        let paths = installer_paths(&app, &store)?;
        crate::core::repoint::preview_repoint_source(
            &paths,
            &store,
            &credential_store(),
            &skillId,
            target,
            Some(&cancel),
        )
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// Detach a `local` skill from its vanished source folder: it becomes
/// `imported` — the central copy is its truth from now on (ADR-0003).
/// Store-only; no Sync target changes.
#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn detach_skill_from_source(
    store: State<'_, SkillStore>,
    skillId: String,
) -> Result<(), CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        detach_from_source(&store, &skillId)?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// The operator's Dismiss of a skill's stored health (`import_failed` only;
/// see `skill_health::dismiss_outcome`). Clears nothing when a newer outcome
/// replaced it. Store-only; no Sync target changes.
#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn clear_skill_health(
    store: State<'_, SkillStore>,
    skillId: String,
    kind: crate::core::skill_health::SkillOutcomeKind,
) -> Result<(), CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::core::skill_health::dismiss_outcome(&store, &skillId, kind)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// One name-group the operator chose to import. The backend re-reads the
/// onboarding plan to learn which paths the group owns, so this carries only
/// the choice itself.
#[derive(Debug, Clone, Deserialize, Type)]
pub struct OnboardingSelectionDto {
    pub group_name: String,
    pub chosen_path: String,
    pub name: Option<String>,
    /// Managed-name group only: replace the Tools' copies with the Managed
    /// skill. Absent/false = no decision — the group is skipped.
    #[serde(default)]
    pub replace: bool,
    /// The keep/remove choice for the group's other copies: remove every
    /// copy whose content differs from the chosen one. Absent/false keeps
    /// them in place.
    #[serde(default)]
    pub remove_divergent: bool,
}

/// What happens to the originals: sync the imported skill to `tools`
/// (`None` = every installed Tool), or remove the originals.
#[derive(Debug, Clone, Deserialize, Type)]
pub struct ImportPolicyDto {
    #[serde(default)]
    pub auto_sync: bool,
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Auto-sync off: remove the byte-identical originals, or leave them.
    /// Required — the frontend states the operator's per-run choice.
    pub remove_originals: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ImportPhaseDto {
    Admitting,
    Applying,
}

/// Progress tick streamed before each phase of each imported group.
#[derive(Debug, Clone, Serialize, Type)]
pub struct ImportProgressDto {
    pub index: u32,
    pub total: u32,
    pub group_name: String,
    pub phase: ImportPhaseDto,
}

/// Import pre-existing Tool skills the operator selected, in one call: admit
/// each chosen variant, finalize it as a Managed skill, then sync it
/// (auto-sync on) or remove the byte-identical originals (auto-sync off).
/// Per-group, per-target and per-original failures are report data.
#[tauri::command]
#[specta::specta]
pub async fn import_onboarding_selection(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    selections: Vec<OnboardingSelectionDto>,
    policy: ImportPolicyDto,
    on_progress: Channel<ImportProgressDto>,
) -> Result<ImportReport, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        let scan_scope = onboarding_scan_scope(&store)?;
        let selections: Vec<ImportSelection> = selections
            .into_iter()
            .map(|s| ImportSelection {
                group_name: s.group_name,
                chosen_path: PathBuf::from(s.chosen_path),
                name: s.name,
                replace: s.replace,
                remove_divergent: s.remove_divergent,
            })
            .collect();
        let report = import_onboarding_selection_core(
            &paths,
            &store,
            &selections,
            &ImportPolicy {
                auto_sync: policy.auto_sync,
                remove_originals: policy.remove_originals,
                tools: policy.tools,
                scan_scope,
            },
            now_ms(),
            |p| {
                let _ = on_progress.send(ImportProgressDto {
                    index: p.index as u32,
                    total: p.total as u32,
                    group_name: p.group_name.to_string(),
                    phase: match p.phase {
                        ImportPhase::Admitting => ImportPhaseDto::Admitting,
                        ImportPhase::Applying => ImportPhaseDto::Applying,
                    },
                });
            },
        )?;
        Ok::<_, anyhow::Error>(report)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[derive(Debug, Serialize, Type)]
pub struct ManagedSkillDto {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Provenance: `git`, `local` or `imported` (see `CONTEXT.md`).
    pub source_type: String,
    /// The external source (repo URL or folder); `None` for an imported skill.
    pub source_ref: Option<String>,
    /// For an imported skill, the Tool it was found in — display-only history.
    pub imported_from_tool: Option<String>,
    pub central_path: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_sync_at: Option<i64>,
    pub status: String,
    /// Who may invoke the skill, read from the central copy's `SKILL.md`
    /// frontmatter at list time (not persisted).
    pub invocation_mode: InvocationMode,
    pub invocation_override: Option<crate::core::skill_edits::InvocationOverride>,
    pub targets: Vec<SkillTargetDto>,
    /// When the skill was disabled at skill grain (off everywhere until
    /// enabled), null when it is not. Per-Tool Disable shows on the
    /// target's `status` instead.
    pub disabled_at: Option<i64>,
    /// Whether Update / Refresh can re-acquire this skill (backend-owned
    /// Provenance rule); the UI offers Update only when `true`.
    pub refreshable: bool,
    /// Which recorded path the app can no longer find, if any (see
    /// **Unlocatable skill** in `CONTEXT.md`): `source_missing` offers
    /// Re-point / Detach (when `detachable`) / Remove, `central_missing`
    /// offers Restore (when `refreshable`) / Remove, `not_a_folder_name` (a
    /// name that cannot be a Library folder) offers Remove. Computed at list
    /// time, never stored.
    pub unlocatable: Option<UnlocatableState>,
    /// Whether Detach would be accepted (backend-owned rule: a `local` skill
    /// whose central copy is present); the UI offers Detach only when `true`.
    pub detachable: bool,
    /// Skill health: the stored last outcome of a skill-level operation
    /// (see **Skill health** in `CONTEXT.md`), null when healthy.
    pub health: Option<crate::core::skill_health::SkillHealth>,
    /// Every project the skill is assigned to, with its deployment rows there
    /// (`disabled` included). Counts are the frontend fold's, never carried.
    pub projects: Vec<SkillProjectDto>,
}

/// One project a Managed skill is assigned to (`core::skill_catalog::SkillProject`).
#[derive(Debug, Serialize, Type)]
pub struct SkillProjectDto {
    pub project_id: String,
    pub project_name: String,
    pub deployments: Vec<SkillProjectDeploymentDto>,
}

/// One project Deployment folder of the skill: its folder key, the folder's
/// displayed status and facts (`core::placement::FolderFacts`).
#[derive(Debug, Serialize, Type)]
pub struct SkillProjectDeploymentDto {
    pub tool: String,
    /// The folder's displayed status: failure ahead of muted.
    pub status: SyncStatus,
    /// Set once a sync of ours succeeded there; a never-synced `error` row
    /// owns nothing and is not a live deployment.
    pub synced_at: Option<i64>,
    /// The Disabled rule holds on the folder: some row of it is `disabled`.
    pub disabled: bool,
    /// Some row of the folder that is not `disabled` owns its artifact — what
    /// a Disable would remove (presentation only).
    pub deployed: bool,
}

/// One global Deployment folder of the skill: the row standing for it (keyed
/// by the folder key; its mode, path and `synced_at` are that row's own) and
/// the folder's facts over all its rows (`core::placement::FolderFacts`).
#[derive(Debug, Serialize, Type)]
pub struct SkillTargetDto {
    pub tool: String,
    pub mode: SyncMode,
    /// The folder's displayed status: failure ahead of muted (`error` ›
    /// `missing` › `stale` › `disabled` › `pending` › `synced`).
    pub status: SyncStatus,
    pub target_path: String,
    pub synced_at: Option<i64>,
    /// The Disabled rule holds on the folder: some row of it is `disabled`,
    /// so a re-sync is skipped; its repair is finishing the Disable, or Enable.
    pub disabled: bool,
    /// Some row of the folder that is not `disabled` owns its artifact — what
    /// a Disable or Delete would remove (presentation only, never a row's
    /// ownership).
    pub deployed: bool,
}

#[tauri::command]
#[specta::specta]
pub fn get_managed_skills(
    store: State<'_, SkillStore>,
) -> Result<Vec<ManagedSkillDto>, CommandError> {
    managed_skill_dtos(store.inner()).map_err(CommandError::from_anyhow)
}

fn managed_skill_dtos(store: &SkillStore) -> anyhow::Result<Vec<ManagedSkillDto>> {
    Ok(managed_skill_catalog(store)?
        .into_iter()
        .map(ManagedSkillDto::from)
        .collect())
}

#[derive(Debug, Serialize, Type)]
pub struct InvocationEditResultDto {
    pub report: InvocationEditReport,
    pub skills: Vec<ManagedSkillDto>,
}

impl InvocationEditResultDto {
    fn from_outcome(
        store: &SkillStore,
        outcome: crate::core::skill_edits::InvocationEditOutcome,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            report: InvocationEditReport {
                skill_id: outcome.entry.skill.id,
                skill_name: outcome.entry.skill.name,
                propagation: outcome.propagation,
            },
            // Called after the Edit entry point released the Mutation guard.
            skills: managed_skill_dtos(store)?,
        })
    }
}

#[tauri::command]
#[specta::specta]
pub async fn set_skill_invocation_override(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    skill_id: String,
    mode: Option<InvocationMode>,
) -> Result<InvocationEditResultDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        let outcome =
            crate::core::skill_edits::set_invocation_override(&paths, &store, &skill_id, mode)?;
        InvocationEditResultDto::from_outcome(&store, outcome)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn delete_managed_skill(
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    skillId: String,
) -> Result<RemovalReport, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths = installer_paths(&app, &store)?;
        let report = crate::core::artifact_removal::remove_skill(
            &store,
            &paths.central_dir,
            &paths.roots,
            &skillId,
        )?;
        log::debug!("[delete_managed_skill] {}", report);
        Ok::<_, anyhow::Error>(report)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

impl From<ManagedSkillEntry> for ManagedSkillDto {
    fn from(entry: ManagedSkillEntry) -> Self {
        let ManagedSkillEntry {
            skill,
            invocation_mode,
            invocation_override,
            targets,
            disabled_at,
            refreshable,
            unlocatable,
            detachable,
            health,
            projects,
        } = entry;
        ManagedSkillDto {
            id: skill.id,
            name: skill.name,
            description: skill.description,
            source_type: skill.source_type,
            source_ref: skill.source_ref,
            imported_from_tool: skill.imported_from_tool,
            central_path: skill.central_path,
            created_at: skill.created_at,
            updated_at: skill.updated_at,
            last_sync_at: skill.last_sync_at,
            status: skill.status,
            invocation_mode,
            invocation_override,
            targets: targets
                .into_iter()
                .map(|target| SkillTargetDto {
                    tool: target.row.tool,
                    mode: target.row.mode,
                    status: target.facts.status,
                    target_path: target.row.target_path,
                    synced_at: target.row.synced_at,
                    disabled: target.facts.disabled,
                    deployed: target.facts.deployed,
                })
                .collect(),
            disabled_at,
            refreshable,
            unlocatable,
            detachable,
            health,
            projects: projects
                .into_iter()
                .map(|project| SkillProjectDto {
                    project_id: project.project_id,
                    project_name: project.project_name,
                    deployments: project
                        .deployments
                        .into_iter()
                        .map(|deployment| SkillProjectDeploymentDto {
                            tool: deployment.tool,
                            status: deployment.status,
                            synced_at: deployment.synced_at,
                            disabled: deployment.disabled,
                            deployed: deployment.deployed,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, Type)]
pub struct FeaturedSkillDto {
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub downloads: u64,
    pub stars: u64,
    pub source_url: String,
}

impl From<FeaturedSkill> for FeaturedSkillDto {
    fn from(s: FeaturedSkill) -> Self {
        Self {
            slug: s.slug,
            name: s.name,
            summary: s.summary,
            downloads: s.downloads,
            stars: s.stars,
            source_url: s.source_url,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_featured_skills(
    store: State<'_, SkillStore>,
) -> Result<Vec<FeaturedSkillDto>, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let skills = fetch_featured_skills(&store)?;
        Ok::<_, anyhow::Error>(skills.into_iter().map(FeaturedSkillDto::from).collect())
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[derive(Debug, Serialize, Type)]
pub struct OnlineSkillDto {
    pub name: String,
    pub installs: u64,
    pub source: String,
    pub source_url: String,
}

impl From<OnlineSkillResult> for OnlineSkillDto {
    fn from(r: OnlineSkillResult) -> Self {
        Self {
            name: r.name,
            installs: r.installs,
            source: r.source,
            source_url: r.source_url,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn search_skills_online(
    query: String,
    limit: Option<u32>,
) -> Result<Vec<OnlineSkillDto>, CommandError> {
    let limit = limit.unwrap_or(20) as usize;
    tauri::async_runtime::spawn_blocking(move || {
        let results = search_skills_online_core(&query, limit)?;
        Ok::<_, anyhow::Error>(results.into_iter().map(OnlineSkillDto::from).collect())
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SkillFileEntry {
    pub path: String,
    pub size: u64,
}

#[tauri::command]
#[specta::specta]
pub async fn list_skill_files(central_path: String) -> Result<Vec<SkillFileEntry>, CommandError> {
    let path = std::path::PathBuf::from(&central_path);
    tauri::async_runtime::spawn_blocking(move || {
        let entries = crate::core::skill_files::list_files(&path)?;
        Ok::<_, anyhow::Error>(
            entries
                .into_iter()
                .map(|e| SkillFileEntry {
                    path: e.path,
                    size: e.size,
                })
                .collect(),
        )
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
pub async fn read_skill_file(
    central_path: String,
    file_path: String,
) -> Result<String, CommandError> {
    let base = std::path::PathBuf::from(&central_path);
    tauri::async_runtime::spawn_blocking(move || {
        crate::core::skill_files::read_file(&base, &file_path)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// The folder an overwrite ask reported in a target's way (round 20 #70),
/// admitted exactly as reported (`core::occupants`) and nothing else, with
/// the Library copy of `skill_id` it is compared against (`None` once the
/// skill record is gone). Any other path is the typed `NOT_FOUND`
/// `occupant`: refused before the filesystem is touched.
fn admit_occupant(
    store: &SkillStore,
    path: &str,
    skill_id: &str,
) -> anyhow::Result<(std::path::PathBuf, Option<std::path::PathBuf>)> {
    let occupant = std::path::PathBuf::from(path);
    if path.contains('\0') || !crate::core::occupants::is_reported(&occupant) {
        return Err(SignalError::NotFound {
            kind: "occupant".to_string(),
            id: path.to_string(),
        }
        .into());
    }
    let skill = store
        .get_skill_by_id(skill_id)?
        .map(|skill| std::path::PathBuf::from(skill.central_path));
    Ok((occupant, skill))
}

/// The files of a reported occupant, each compared with the skill's.
#[tauri::command]
#[specta::specta]
pub async fn list_occupant_files(
    store: State<'_, SkillStore>,
    path: String,
    skill_id: String,
) -> Result<crate::core::skill_files::OccupantFileListing, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (occupant, skill) = admit_occupant(&store, &path, &skill_id)?;
        crate::core::skill_files::list_occupant_files(&occupant, skill.as_deref())
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

/// One file of a reported occupant beside the skill's file at its path.
#[tauri::command]
#[specta::specta]
pub async fn read_occupant_file(
    store: State<'_, SkillStore>,
    path: String,
    skill_id: String,
    file_path: String,
) -> Result<crate::core::skill_files::OccupantFile, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (occupant, skill) = admit_occupant(&store, &path, &skill_id)?;
        crate::core::skill_files::read_occupant_file(&occupant, skill.as_deref(), &file_path)
    })
    .await
    .map_err(CommandError::internal)?
    .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn clone_explore_skill(
    sourceUrl: String,
    skillName: Option<String>,
    app: tauri::AppHandle,
    store: State<'_, SkillStore>,
    cancel: State<'_, Arc<CancelToken>>,
) -> Result<String, CommandError> {
    let store = store.inner().clone();
    let cancel = cancel.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        cancel.reset();
        let paths = installer_paths(&app, &store).map_err(CommandError::from_anyhow)?;
        let path = clone_for_explore_preview(
            &paths,
            &store,
            &credential_store(),
            &sourceUrl,
            skillName.as_deref(),
            Some(&cancel),
        )
        .map_err(CommandError::from_anyhow)?;
        Ok(path.to_string_lossy().to_string())
    })
    .await
    .map_err(CommandError::internal)?
}

#[tauri::command]
#[specta::specta]
pub fn cancel_current_operation(cancel: State<'_, Arc<CancelToken>>) -> Result<(), CommandError> {
    cancel.cancel();
    Ok(())
}

#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn hide_explore_skill(
    store: State<'_, SkillStore>,
    sourceUrl: String,
) -> Result<(), CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || store.hide_explore_skill(&sourceUrl))
        .await
        .map_err(CommandError::internal)?
        .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
#[allow(non_snake_case)]
pub async fn unhide_explore_skill(
    store: State<'_, SkillStore>,
    sourceUrl: String,
) -> Result<(), CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || store.unhide_explore_skill(&sourceUrl))
        .await
        .map_err(CommandError::internal)?
        .map_err(CommandError::from_anyhow)
}

#[tauri::command]
#[specta::specta]
pub async fn get_hidden_explore_skills(
    store: State<'_, SkillStore>,
) -> Result<Vec<String>, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || store.list_hidden_explore_skills())
        .await
        .map_err(CommandError::internal)?
        .map_err(CommandError::from_anyhow)
}

#[cfg(test)]
#[path = "tests/commands.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/mutation_results.rs"]
mod mutation_results;
