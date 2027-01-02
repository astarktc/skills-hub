mod commands;
mod core;

use std::sync::Arc;

use core::cancel_token::CancelToken;
use core::skill_store::{default_db_path, migrate_legacy_db_if_needed, SkillStore};
use tauri::Manager;
use tauri_plugin_log::{Target, TargetKind};

/// The single command registry: every `#[tauri::command]` is listed here
/// once, and this builder feeds both Tauri's invoke handler and the
/// TypeScript export (`export_bindings` test), so registration and the
/// generated `src/bindings/index.ts` cannot drift from each other.
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        // Errors keep the throw-based contract `describeCommandError`
        // consumes (`ErrorHandlingMode::Result` would wrap every result in a
        // `{ status, data | error }` envelope instead).
        .error_handling(tauri_specta::ErrorHandlingMode::Throw)
        // i64/u64/usize fields are timestamps and counters far below 2^53;
        // the frontend has always consumed them as plain `number`.
        .dangerously_cast_bigints_to_number()
        .commands(tauri_specta::collect_commands![
            commands::get_settings,
            commands::update_setting,
            commands::get_global_folders,
            commands::save_shared_folder_preference,
            commands::save_both_folders,
            commands::save_folder_selection,
            commands::preview_library_move,
            commands::move_library,
            commands::take_resumed_library_move,
            commands::get_redeploy_launch_check,
            commands::redeploy_deployments,
            commands::get_tool_status,
            commands::get_project_tool_status,
            commands::clear_git_cache_now,
            commands::get_onboarding_plan,
            commands::list_local_skills_cmd,
            commands::list_git_skills_cmd,
            commands::install_selection,
            commands::sync_skills_to_tools,
            commands::resolve_target_collisions,
            commands::refresh_managed_skills,
            commands::update_managed_skill,
            commands::repoint_skill_source,
            commands::preview_repoint_source,
            commands::detach_skill_from_source,
            commands::clear_skill_health,
            commands::import_onboarding_selection,
            commands::get_managed_skills,
            commands::set_skill_invocation_override,
            commands::delete_managed_skill,
            commands::disable_skill_targets,
            commands::enable_skill_targets,
            commands::get_featured_skills,
            commands::search_skills_online,
            commands::list_skill_files,
            commands::read_skill_file,
            commands::list_occupant_files,
            commands::read_occupant_file,
            commands::clone_explore_skill,
            commands::hide_explore_skill,
            commands::unhide_explore_skill,
            commands::get_hidden_explore_skills,
            commands::cancel_current_operation,
            commands::open_log_folder,
            commands::reveal_path,
            commands::projects::register_project,
            commands::projects::remove_project,
            commands::projects::list_projects,
            commands::projects::update_project_path,
            commands::projects::configure_project_tools,
            commands::projects::get_project_view,
            commands::projects::toggle_project_skill_assignment,
            commands::projects::resync_project,
            commands::projects::resync_project_assignment,
            commands::projects::resync_all_projects,
            commands::projects::resolve_project_collisions,
            commands::projects::bulk_assign_skill,
            commands::projects::bulk_unassign_skill,
            commands::projects::update_project_gitignore,
            commands::projects::get_project_gitignore_status,
        ])
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log::LevelFilter::Info)
                    .targets([
                        Target::new(TargetKind::LogDir { file_name: None }),
                        #[cfg(desktop)]
                        Target::new(TargetKind::Stdout),
                    ])
                    .build(),
            )?;

            let db_path = default_db_path(app.handle()).map_err(tauri::Error::from)?;
            // The legacy-identifier probe root: the platform data dir that holds
            // one subdirectory per app identifier. Resolved here, at the wiring
            // tier, so `core` reads no environment.
            let legacy_data_root = app
                .path()
                .data_dir()
                .map_err(|err| tauri::Error::from(anyhow::anyhow!(err)))?;
            migrate_legacy_db_if_needed(&legacy_data_root, &db_path).map_err(tauri::Error::from)?;
            let store = SkillStore::new(db_path);
            store.ensure_schema().map_err(tauri::Error::from)?;

            // Finish a secure deletion (the token row below) whose compaction
            // failed on an earlier launch or Save/Remove: the row is gone, but a
            // non-secret cleanup-pending marker records that historical copies
            // may still sit in freed pages. No marker, no work.
            match store.finish_pending_secure_cleanup() {
                Ok(false) => {}
                Ok(true) => log::info!("finished a pending secure cleanup of the settings table"),
                Err(err) => log::warn!(
                    "pending secure cleanup of the settings table failed; retried next launch: {:#}",
                    err
                ),
            }

            // Every launch until it succeeds: a pre-1.2.18 plaintext GitHub
            // token row moves to the OS credential store. The row is deleted
            // only after the keychain write reads back, and securely (zeroed +
            // VACUUM) so the plaintext leaves the database file; a denied or
            // locked keychain leaves it for the next launch, and a failed
            // compaction leaves the cleanup marker handled above. No row, no
            // keychain call.
            match core::settings::migrate_github_token_to_credential_store(
                &store,
                &commands::credential_store(),
            ) {
                Ok(core::settings::TokenMigration::NothingToMigrate) => {}
                Ok(core::settings::TokenMigration::Migrated) => log::info!(
                    "moved the GitHub token from the settings table to the OS credential store"
                ),
                Ok(core::settings::TokenMigration::DroppedBlank) => {
                    log::info!("removed a blank GitHub token row from the settings table")
                }
                Err(err) => log::warn!(
                    "GitHub token migration to the OS credential store failed; \
                     a remaining settings row or cleanup is retried next launch: {:#}",
                    err
                ),
            }

            // Once: the selection an older version stored becomes the folders that
            // serve the selected harnesses (a folder is on when any harness it
            // serves was selected). Until it has, the settings reader translates the
            // old row on every read; a corrupt old row stays a refusal until the
            // operator saves again. It deploys and moves nothing.
            match core::settings::migrate_selection_to_serving_folders(&store) {
                Ok(false) => {}
                Ok(true) => log::info!("translated the saved harness selection to folders"),
                Err(err) => log::warn!(
                    "translating the saved harness selection to folders failed; \
                     retried next launch: {:#}",
                    err
                ),
            }

            // Finish a Move Library folder that a crash interrupted after its
            // switch (its journal is in the database): re-point every link the
            // journal's old copies still hold and clean them, before any other
            // action can run. Serialised like every Sync-target mutation; no
            // journal, no work. The journal is honoured only while the
            // configured Library is the one it switched to.
            match commands::resolve_central_repo_path_for_app(app.handle(), &store).and_then(
                |central| {
                    core::library_move::resume_library_move(
                        &store,
                        &central,
                        &core::environment::HostRoots::resolve()?,
                        core::clock::now_ms(),
                    )
                },
            ) {
                Ok(None) => {}
                // Its report is recorded for the frontend, which takes it once
                // (`take_resumed_library_move`) and tells the operator.
                Ok(Some(_)) => log::info!("finished an interrupted Library move"),
                Err(err) => log::warn!(
                    "finishing an interrupted Library move failed; retried next launch \
                     or by the next move: {:#}",
                    err
                ),
            }

            // The central repo must exist before any install/sync flow runs.
            // This is app setup, not a getter side effect: `get_settings`
            // only reads.
            match commands::resolve_central_repo_path_for_app(app.handle(), &store) {
                Ok(central) => {
                    if let Err(err) = core::central_repo::ensure_central_repo(&central) {
                        log::warn!("failed to create central repo {:?}: {}", central, err);
                    }
                    // Once per launch: `local` rows whose "source" was really a
                    // Tool's skills dir become `imported` (ADR-0003). Roots are
                    // resolved here, at the wiring tier; the pass is idempotent
                    // and logs each row it changes.
                    match core::environment::HostRoots::resolve().and_then(|roots| {
                        core::legacy_reclassification::reclassify_legacy_imports(
                            &store, &roots, &central,
                        )
                    }) {
                        Ok(0) => {}
                        Ok(count) => {
                            log::info!("reclassified {} legacy local skill(s) as imported", count)
                        }
                        Err(err) => {
                            log::warn!("legacy import reclassification failed: {}", err)
                        }
                    }
                }
                Err(err) => log::warn!("failed to resolve central repo path: {}", err),
            }
            // The launch check (round 20 #108), first step: finish every
            // redeploy journal entry a crash left — remove-or-report, acting
            // only while each entry's row and both identities still match —
            // before any other action can run. Nothing else moves at launch:
            // the frontend reads the preview (`get_redeploy_launch_check`)
            // and offers the moves; the operator runs them.
            match commands::resolve_central_repo_path_for_app(app.handle(), &store).and_then(
                |central| {
                    core::redeploy::finish_journal(
                        &store,
                        &core::environment::HostRoots::resolve()?,
                        &central,
                        core::clock::now_ms(),
                    )
                },
            ) {
                Ok(None) => {}
                // Its report is recorded for the frontend, which takes it once.
                Ok(Some(_)) => log::info!("finished an interrupted redeploy's journal"),
                Err(err) => log::warn!(
                    "finishing the redeploy journal failed; retried next launch \
                     or by the next redeploy: {:#}",
                    err
                ),
            }
            app.manage(store.clone());
            app.manage(Arc::new(CancelToken::new()));

            // Apply persisted zoom level before first paint.
            {
                let zoom_level = core::settings::ui_zoom_level(&store);
                if (zoom_level - 1.0).abs() > f64::EPSILON {
                    if let Some(webview_window) = app.get_webview_window("main") {
                        let _ = webview_window.set_zoom(zoom_level);
                    }
                }
            }

            // Backfill description for skills that were installed before V2 schema.
            core::installer::backfill_skill_descriptions(&store);

            // Best-effort cleanup of our own old git temp directories.
            // Safety:
            // - Only deletes directories that match prefix `skills-hub-git-*`
            // - And contain our marker file `.skills-hub-git-temp`
            // - And are older than the max age.
            let handle = app.handle().clone();
            let store_for_cleanup = store.clone();
            tauri::async_runtime::spawn(async move {
                let removed = core::temp_cleanup::cleanup_old_git_temp_dirs(
                    &handle,
                    std::time::Duration::from_secs(24 * 60 * 60),
                )
                .unwrap_or(0);
                if removed > 0 {
                    log::info!("cleaned up {} old git temp dirs", removed);
                }

                let cleanup_days = core::settings::git_cache_cleanup_days(&store_for_cleanup);
                if cleanup_days > 0 {
                    let max_age =
                        std::time::Duration::from_secs(cleanup_days as u64 * 24 * 60 * 60);
                    // The library the age-out must spare is resolved here,
                    // at the wiring tier; without it nothing is reclaimed.
                    match commands::resolve_central_repo_path_for_app(&handle, &store_for_cleanup)
                        .and_then(|central| {
                            core::cache_cleanup::cleanup_git_cache_dirs(
                                &handle,
                                &store_for_cleanup,
                                &central,
                                max_age,
                            )
                        }) {
                        Ok(cleanup) if cleanup.cleared == 0 && cleanup.in_use == 0 => {}
                        Ok(cleanup) => log::info!(
                            "cleaned up {} git cache dirs ({} in use, skipped)",
                            cleanup.cleared,
                            cleanup.in_use
                        ),
                        Err(err) => log::warn!("git cache cleanup skipped: {:#}", err),
                    }
                }

                // Wipe explore-cache on startup (session-scoped)
                if let Ok(central) =
                    commands::resolve_central_repo_path_for_app(&handle, &store_for_cleanup)
                {
                    let explore_cache = central.join(".explore-cache");
                    if explore_cache.exists() {
                        match std::fs::remove_dir_all(&explore_cache) {
                            Ok(()) => log::info!("cleaned up explore-cache"),
                            Err(e) => log::warn!("failed to clean explore-cache: {}", e),
                        }
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(specta_builder().invoke_handler())
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod bindings_export {
    /// Regenerates `src/bindings/index.ts` on every `cargo test`; CI fails
    /// when the committed file drifts from the Rust types.
    ///
    /// specta writes `field; ` before a documented field's inline doc
    /// comment, so the raw export carries trailing whitespace that
    /// `git diff --check` rejects. The export is normalised here — every
    /// line's trailing whitespace trimmed — so the committed file and every
    /// regeneration agree byte for byte.
    #[test]
    fn export_bindings() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/bindings/index.ts");
        super::specta_builder()
            .export(specta_typescript::Typescript::default(), &out)
            .expect("failed to export TypeScript bindings");
        let raw = std::fs::read_to_string(&out).expect("read exported bindings");
        let normalised = trim_trailing_whitespace(&raw);
        if normalised != raw {
            std::fs::write(&out, normalised).expect("write normalised bindings");
        }
    }

    fn trim_trailing_whitespace(text: &str) -> String {
        let mut out: String = text
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n");
        if text.ends_with('\n') {
            out.push('\n');
        }
        out
    }

    #[test]
    fn bindings_normalisation_trims_line_ends_and_keeps_the_final_newline() {
        assert_eq!(
            trim_trailing_whitespace("a; \n/** doc */\t\nb\n"),
            "a;\n/** doc */\nb\n"
        );
        assert_eq!(trim_trailing_whitespace("x "), "x");
    }
}
