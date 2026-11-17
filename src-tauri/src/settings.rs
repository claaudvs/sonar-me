//! Configuración de la app: workspace, URL de SonarQube, archivo del token
//! y rutas opcionales de Java y del escáner JS.

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::state::AppState;

pub const DEFAULT_SONAR_URL: &str = "http://localhost:9000";
pub const DEFAULT_TOKEN_FILE: &str = "~/.sonar/token";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Carpeta donde están los proyectos (para sugerirlos). Vacía = sin sugerencias.
    pub workspace: String,
    pub sonar_url: String,
    pub token_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub java_home: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scanner_bin: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            workspace: String::new(),
            sonar_url: DEFAULT_SONAR_URL.to_string(),
            token_file: DEFAULT_TOKEN_FILE.to_string(),
            java_home: None,
            scanner_bin: None,
        }
    }
}

impl Settings {
    /// Limpia espacios, aplica valores por defecto y valida la URL.
    fn normalized(self) -> Result<Self, String> {
        let sonar_url = self.sonar_url.trim().trim_end_matches('/').to_string();
        let sonar_url = if sonar_url.is_empty() {
            DEFAULT_SONAR_URL.to_string()
        } else {
            sonar_url
        };
        if !(sonar_url.starts_with("http://") || sonar_url.starts_with("https://")) {
            return Err("La URL de SonarQube debe empezar con http:// o https://".into());
        }

        let token_file = match self.token_file.trim() {
            "" => DEFAULT_TOKEN_FILE.to_string(),
            t => t.to_string(),
        };

        Ok(Self {
            workspace: self.workspace.trim().to_string(),
            sonar_url,
            token_file,
            java_home: non_empty(self.java_home),
            scanner_bin: non_empty(self.scanner_bin),
        })
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    Ok(state.settings.lock().await.clone())
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, String> {
    let settings = settings.normalized()?;
    let mut current = state.settings.lock().await;
    state.save_settings(&settings)?;
    *current = settings.clone();
    Ok(settings)
}
