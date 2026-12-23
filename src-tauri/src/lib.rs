mod git;
mod git_tab;
mod paths;
mod projects;
mod scanner;
mod settings;
mod sonar;
mod state;
mod tools;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Una app abierta desde Finder no hereda el PATH de la terminal.
    // Debe ser lo primero: modifica variables de entorno, así que nada
    // que cree hilos (logger, runtime de tokio) puede ir antes.
    paths::fix_path();

    tauri::Builder::default()
        // Si se abre una segunda instancia, enfocamos la ventana existente.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // Carga configuración y proyectos guardados.
            let state = state::AppState::load(app.handle())?;
            app.manage(state);
            app.manage(scanner::Scanner::default());
            app.manage(sonar::Sonar::default());
            app.manage(git_tab::GitTab::default());
            Ok(())
        })
        // El foco de la ventana se guarda para decidir si notificar al terminar
        // un escaneo (consultarlo desde otro hilo obligaría a esperar al principal).
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(focused) = event {
                if window.label() == "main" {
                    window.state::<scanner::Scanner>().set_focused(*focused);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            settings::get_settings,
            settings::save_settings,
            projects::list_projects,
            projects::inspect_folder,
            projects::add_project,
            projects::remove_project,
            projects::suggest_projects,
            tools::check_tools,
            git::git_update_all,
            git_tab::git_list_repos,
            git_tab::git_add_repo,
            git_tab::git_remove_repo,
            git_tab::git_branches,
            git_tab::git_fetch_all,
            git_tab::git_switch,
            git_tab::git_switch_many,
            git_tab::git_log,
            scanner::scan_project,
            scanner::scan_all,
            scanner::cancel_scan,
            scanner::scan_log,
            scanner::scan_statuses,
            sonar::sonar_status,
            sonar::sonar_create_project,
            sonar::sonar_projects,
        ])
        .build(tauri::generate_context!())
        .expect("error al iniciar la aplicación")
        .run(|app, event| {
            // Al cerrar: cancelar el escaneo en curso (mata el árbol de procesos)
            // y esperar hasta 15 s a que borre su carpeta temporal.
            if let tauri::RunEvent::Exit = event {
                let scanner = app.state::<scanner::Scanner>();
                if scanner.shutdown() {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
                    while scanner.worker_running() && std::time::Instant::now() < deadline {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
            }
        });
}
