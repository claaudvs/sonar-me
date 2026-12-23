//! `check_tools`: qué hace falta para escanear y cómo conseguirlo.

use serde::Serialize;
use tauri::State;

use crate::paths;
use crate::state::AppState;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCheck {
    pub name: String,
    pub ok: bool,
    /// Dónde se encontró, o "No encontrado". Nunca incluye el token.
    pub detail: String,
    /// Qué hacer si falta.
    pub help: String,
    /// `false` = no impide escanear (solo el workspace).
    pub required: bool,
}

fn check(name: &str, found: Option<String>, help: String, required: bool) -> ToolCheck {
    ToolCheck {
        name: name.into(),
        ok: found.is_some(),
        detail: found.unwrap_or_else(|| "No encontrado".into()),
        help,
        required,
    }
}

#[tauri::command]
pub async fn check_tools(state: State<'_, AppState>) -> Result<Vec<ToolCheck>, String> {
    let settings = state.settings.lock().await.clone();

    // Revisa archivos y carpetas: se hace fuera del hilo async.
    tauri::async_runtime::spawn_blocking(move || {
        let show = |p: std::path::PathBuf| p.display().to_string();
        let token_file = paths::expand_home(&settings.token_file);
        let workspace = Some(settings.workspace.trim())
            .filter(|w| !w.is_empty())
            .map(paths::expand_home)
            .filter(|w| w.is_dir());

        vec![
            check(
                "Token",
                paths::read_token(&settings.token_file).map(|_| "Encontrado".to_string()),
                format!(
                    "Crea un token en SonarQube (Mi cuenta → Seguridad) y guárdalo en {}, o define la variable SONAR_TOKEN.",
                    token_file.display()
                ),
                true,
            ),
            check(
                "Java",
                paths::find_java_home(settings.java_home.as_deref()).map(show),
                "Necesario para proyectos .NET (los JS/TS pueden usar el Java que trae sonar-scanner). Se busca en ~/.sonar/cache (el escáner lo descarga la primera vez) y en JAVA_HOME. También puedes indicar javaHome en la configuración.".into(),
                true,
            ),
            check(
                "dotnet",
                paths::which("dotnet").map(show),
                "Instala el SDK de .NET desde https://dot.net (necesario para proyectos .NET).".into(),
                true,
            ),
            check(
                "dotnet-sonarscanner",
                paths::which("dotnet-sonarscanner").map(show),
                "Instálalo con: dotnet tool install --global dotnet-sonarscanner".into(),
                true,
            ),
            check(
                "sonar-scanner",
                paths::find_sonar_scanner(settings.scanner_bin.as_deref()).map(show),
                "Descárgalo y descomprímelo en ~/tools/sonar-scanner-<versión>, o indica scannerBin en la configuración (necesario para proyectos JS/TS).".into(),
                true,
            ),
            check(
                "git",
                paths::find_git().map(show),
                if cfg!(target_os = "macos") {
                    "Opcional: necesario para «Actualizar a main». Instálalo con: xcode-select --install".into()
                } else {
                    "Opcional: necesario para «Actualizar a main». Instálalo desde https://git-scm.com.".into()
                },
                false,
            ),
            check(
                "Workspace",
                workspace.map(show),
                "Opcional: indica la carpeta de tus proyectos para recibir sugerencias al agregar.".into(),
                false,
            ),
        ]
    })
    .await
    .map_err(|e| format!("No se pudieron revisar las herramientas: {e}"))
}
