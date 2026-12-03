pub mod catalog;
pub mod commands;
pub mod contracts;
pub mod downloads;
pub mod events;
pub mod install;
pub mod lifecycle;
pub mod storage;
pub mod upstream;

use commands::AppState;
use lifecycle::{prepare_exit, CloseGate, ExitReady, RunMode};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::path::Path;
use std::sync::Arc;
use storage::{prepare_storage, AppPaths, Database};
use tauri::{AppHandle, LogicalSize, Manager, WebviewWindowBuilder, WindowEvent};

fn show_error_dialog(title: &str, message: &str) {
    MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title(title)
        .set_description(message)
        .set_buttons(MessageButtons::Ok)
        .show();
}

fn try_open_storage(mode: &RunMode, paths: AppPaths) -> Result<(AppPaths, Database), String> {
    prepare_storage(&paths).map_err(|error| error.to_string())?;
    let db_path = paths.data_dir.join("massdesk.sqlite3");
    let db = Database::open(&db_path).map_err(|error| error.to_string())?;
    if let Ok(Some(dl_override)) = db.get_setting("downloads_override") {
        let dl_path = Path::new(&dl_override);
        if let Ok(updated_paths) = mode.paths_with_overrides(paths.root_dir.parent(), Some(dl_path))
        {
            return Ok((updated_paths, db));
        }
    }
    Ok((paths, db))
}

fn create_main_window(app: &AppHandle, paths: &AppPaths) -> tauri::Result<()> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .or_else(|| app.config().app.windows.first())
        .cloned()
        .expect("missing main window configuration");

    let webview_data_dir = paths.data_dir.join("WebView2");
    WebviewWindowBuilder::from_config(app, &config)?
        .data_directory(webview_data_dir)
        .prevent_overflow_with_margin(LogicalSize::new(16.0, 16.0))
        .build()?;
    Ok(())
}

fn start_with_ready_storage(
    app: &AppHandle,
    mode: RunMode,
    paths: AppPaths,
    db: Database,
    manifest: upstream::manifest::ArtifactManifest,
) {
    let state = AppState::new(app, mode.clone(), paths.clone(), db, manifest);
    let db = Arc::clone(&state.db);
    let events = Arc::clone(&state.events);
    let install = Arc::clone(&state.install);
    let upstream = Arc::clone(&state.upstream);
    app.manage(state);
    app.manage(Arc::new(CloseGate::default()));

    if let Err(error) = create_main_window(app, &paths) {
        show_error_dialog(
            "MassDesk — Erro ao iniciar interface",
            &format!("Não foi possível abrir a janela principal: {error}"),
        );
        app.exit(1);
        return;
    }

    let bg_app = app.clone();
    std::thread::spawn(move || {
        if !mode.is_smoke() {
            let _ = install.reconcile_operations();
        }
        let _ = commands::run_catalog_refresh(&bg_app, &db, &events);
        if !mode.is_smoke() {
            let mut last_products = None;
            if let Ok(inv) = install.scan_inventory() {
                last_products = Some(inv.products.clone());
                let diag = upstream.latest_diagnostic().ok().flatten();
                events.emit_main(
                    &bg_app,
                    events::EVENT_INVENTORY_CHANGED,
                    commands::correlate_inventory(inv, diag.as_ref()),
                );
            }
            if let Ok(diag) = upstream.diagnose() {
                if let Ok(inv) = install.scan_inventory() {
                    last_products = Some(inv.products.clone());
                    events.emit_main(
                        &bg_app,
                        events::EVENT_INVENTORY_CHANGED,
                        commands::correlate_inventory(inv, Some(&diag)),
                    );
                }
            }
            let _ = install.reconcile_live_operations();

            loop {
                let interval = if install.has_pending_reconciliation() {
                    std::time::Duration::from_secs(3)
                } else {
                    std::time::Duration::from_secs(12)
                };
                std::thread::sleep(interval);

                let Ok(inv) = install.scan_inventory() else {
                    continue;
                };
                let changed = last_products.as_ref() != Some(&inv.products);
                if changed || install.needs_reconciliation_for_inventory(&inv) {
                    let _ = install.reconcile_live_operations();
                    last_products = Some(inv.products);
                    if changed {
                        if let Ok(diag) = upstream.diagnose() {
                            if let Ok(fresh_inv) = install.scan_inventory() {
                                last_products = Some(fresh_inv.products.clone());
                                events.emit_main(
                                    &bg_app,
                                    events::EVENT_INVENTORY_CHANGED,
                                    commands::correlate_inventory(fresh_inv, Some(&diag)),
                                );
                            }
                        }
                    }
                }
            }
        }
    });
}

fn recover_storage_loop(
    app: AppHandle,
    mode: RunMode,
    manifest: upstream::manifest::ArtifactManifest,
    mut last_error: String,
) {
    loop {
        let retry = MessageDialog::new()
            .set_level(MessageLevel::Error)
            .set_title("MassDesk — Pasta de dados inacessível")
            .set_description(&format!(
                "Não foi possível preparar os dados em %LOCALAPPDATA%\\MassDesk\\.\n\nDetalhe: {last_error}\n\nPretende escolher outra pasta de dados?"
            ))
            .set_buttons(MessageButtons::YesNo)
            .show();

        if retry != MessageDialogResult::Yes {
            app.exit(1);
            return;
        }

        let Some(chosen) = FileDialog::new()
            .set_title("Selecionar pasta alternativa para dados do MassDesk")
            .pick_folder()
        else {
            app.exit(1);
            return;
        };

        match mode
            .paths_with_overrides(Some(Path::new(&chosen)), None)
            .map_err(|error| error.to_string())
            .and_then(|paths| try_open_storage(&mode, paths))
        {
            Ok((paths, db)) => {
                let main_app = app.clone();
                let manifest_clone = manifest.clone();
                let _ = app.run_on_main_thread(move || {
                    start_with_ready_storage(&main_app, mode, paths, db, manifest_clone);
                });
                return;
            }
            Err(error) => {
                last_error = error;
            }
        }
    }
}

pub fn run() {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = upstream::runner::run_elevated_mas_from_args(&raw_args) {
        std::process::exit(code);
    }

    install::runner::WindowsToastNotifier::register_aumid();

    let manifest = upstream::manifest::ArtifactManifest::bundled()
        .expect("invalid embedded upstream manifest");

    let mode = match RunMode::from_args() {
        Ok(mode) => mode,
        Err(error) => {
            show_error_dialog("MassDesk — Erro de arranque", &error.to_string());
            return;
        }
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .setup(move |app| {
            if tauri::webview_version().is_err() {
                show_error_dialog(
                    "MassDesk — WebView2 em falta",
                    "O MassDesk requer o Microsoft Edge WebView2 Runtime partilhado.\n\nInstale o WebView2 Runtime oficial da Microsoft e tente novamente.",
                );
                app.handle().exit(1);
                return Ok(());
            }

            let initial = mode
                .paths()
                .map_err(|error| error.to_string())
                .and_then(|paths| try_open_storage(&mode, paths));

            match initial {
                Ok((paths, db)) => {
                    start_with_ready_storage(app.handle(), mode.clone(), paths, db, manifest.clone());
                }
                Err(error) => {
                    if mode.is_smoke() {
                        show_error_dialog("MassDesk — Smoke failure", &error);
                        app.handle().exit(1);
                    } else {
                        let handle = app.handle().clone();
                        let recovery_mode = mode.clone();
                        let recovery_manifest = manifest.clone();
                        std::thread::spawn(move || {
                            recover_storage_loop(handle, recovery_mode, recovery_manifest, error);
                        });
                    }
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let gate = window.state::<Arc<CloseGate>>();
                if gate.can_exit() {
                    return;
                }
                api.prevent_close();
                if !gate.begin() {
                    return;
                }

                let app = window.app_handle().clone();
                let state = window.state::<AppState>();
                let db = Arc::clone(&state.db);
                let downloads = Arc::clone(&state.downloads);
                let install = Arc::clone(&state.install);
                let downloads_dir = state.paths.downloads_dir.clone();
                let gate = Arc::clone(&*gate);

                std::thread::spawn(move || {
                    let mounted_jobs = install.mounted_job_ids().unwrap_or_default();
                    let result = prepare_exit(
                        &db,
                        &downloads,
                        &downloads_dir,
                        &mounted_jobs,
                        |count| {
                            let choice = MessageDialog::new()
                                .set_level(MessageLevel::Info)
                                .set_title("MassDesk")
                                .set_description(&format!(
                                    "Existem {count} ficheiro(s) guardado(s) na pasta Downloads do MassDesk.\n\nPretende eliminá-los antes de sair?"
                                ))
                                .set_buttons(MessageButtons::YesNoCancel)
                                .show();

                            match choice {
                                MessageDialogResult::Yes => Some(true),
                                MessageDialogResult::No => Some(false),
                                _ => None,
                            }
                        },
                    );

                    match result {
                        Ok(ExitReady::Cancelled) => {
                            gate.cancel();
                        }
                        Ok(ExitReady::Ready(_)) => {
                            gate.finish();
                            let close_app = app.clone();
                            let _ = app.run_on_main_thread(move || {
                                if let Some(main_window) = close_app.get_webview_window("main") {
                                    let _ = main_window.close();
                                } else {
                                    close_app.exit(0);
                                }
                            });
                        }
                        Err(error) => {
                            show_error_dialog(
                                "MassDesk — Erro ao encerrar",
                                &format!("Não foi possível concluir a gravação ou limpeza antes de sair:\n\n{error}"),
                            );
                            gate.cancel();
                        }
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_catalog,
            commands::refresh_catalog,
            commands::list_downloads,
            commands::start_download,
            commands::save_download_selection,
            commands::pause_download,
            commands::resume_download,
            commands::restart_download,
            commands::cancel_download,
            commands::get_inventory,
            commands::check_install_conflict,
            commands::check_selection_conflict,
            commands::install,
            commands::list_operations,
            commands::reconcile_operations,
            commands::get_artifact_provenance,
            commands::get_latest_diagnostic,
            commands::diagnose,
            commands::activate_office,
            commands::activate_windows,
            commands::export_redacted_report,
            commands::get_preferences,
            commands::set_preferences,
            commands::choose_downloads_folder,
            commands::reset_downloads_folder,
            commands::cleanup_download_files,
            commands::open_windows_apps_settings,
            commands::open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start MassDesk");
}
