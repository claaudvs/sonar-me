//! API REST de SonarQube: en línea o no, crear proyectos, quality gate,
//! fecha del último análisis y espera a que termine de procesarse un análisis.
//!
//! Autenticación: Basic con el token como usuario y contraseña vacía.
//! El token nunca sale de este módulo ni aparece en los mensajes de error.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::paths;
use crate::state::AppState;

const TOKEN_INVALID: &str =
    "El token de SonarQube no es válido (401). Genera uno nuevo en SonarQube y guárdalo en el archivo del token.";

/// Clientes HTTP compartidos (reutilizan conexiones) y las esperas
/// post-escaneo que siguen vivas.
pub struct Sonar {
    /// Para un SonarQube local: nunca pasa por un proxy (en equipos de empresa
    /// suele haber `HTTP_PROXY` sin `NO_PROXY=localhost`).
    direct: Client,
    /// Para un SonarQube remoto: respeta el proxy del entorno.
    proxied: Client,
    refreshes: std::sync::Mutex<HashMap<String, tauri::async_runtime::JoinHandle<()>>>,
}

impl Default for Sonar {
    fn default() -> Self {
        let builder = || {
            Client::builder()
                .connect_timeout(Duration::from_secs(2))
                .timeout(Duration::from_secs(8))
        };
        Self {
            direct: builder().no_proxy().build().expect("no se pudo crear el cliente HTTP"),
            proxied: builder().build().expect("no se pudo crear el cliente HTTP"),
            refreshes: Default::default(),
        }
    }
}

/// ¿La URL apunta a este mismo equipo?
fn is_local(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|h| h == "localhost" || h == "[::1]" || h == "::1" || h.starts_with("127."))
}

/// URL y token del momento (la configuración puede cambiar).
struct Conn {
    url: String,
    token: Option<String>,
}

async fn conn(app: &AppHandle) -> Conn {
    let settings = app.state::<AppState>().settings.lock().await.clone();
    // Leer el token es leer un archivo: se hace fuera del hilo async.
    let token_file = settings.token_file.clone();
    let token = tauri::async_runtime::spawn_blocking(move || paths::read_token(&token_file))
        .await
        .ok()
        .flatten();
    Conn { url: settings.sonar_url, token }
}

/// Errores de la API, ya listos para mostrar (sin el token).
#[derive(Debug)]
enum ApiError {
    Offline,
    Unauthorized,
    NotFound,
    Other(String),
}

impl ApiError {
    fn text(&self) -> String {
        match self {
            ApiError::Offline => "SonarQube no responde. ¿Está corriendo el contenedor?".into(),
            ApiError::Unauthorized => TOKEN_INVALID.into(),
            ApiError::NotFound => "No existe en SonarQube.".into(),
            ApiError::Other(e) => e.clone(),
        }
    }
}

impl Sonar {
    fn request(&self, conn: &Conn, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let client = if is_local(&conn.url) { &self.direct } else { &self.proxied };
        let req = client.request(method, format!("{}{}", conn.url, path));
        match &conn.token {
            Some(t) => req.basic_auth(t, Some("")),
            None => req,
        }
    }

    async fn send<T: for<'de> Deserialize<'de>>(&self, req: reqwest::RequestBuilder) -> Result<T, ApiError> {
        // `without_url`: el mensaje de reqwest no incluye la dirección completa.
        let res = req.send().await.map_err(|e| {
            if e.is_connect() || e.is_timeout() {
                ApiError::Offline
            } else {
                ApiError::Other(format!("Error al hablar con SonarQube: {}", e.without_url()))
            }
        })?;
        match res.status() {
            s if s.is_success() => res
                .json::<T>()
                .await
                .map_err(|e| ApiError::Other(format!("Respuesta inesperada de SonarQube: {}", e.without_url()))),
            StatusCode::UNAUTHORIZED => Err(ApiError::Unauthorized),
            StatusCode::NOT_FOUND => Err(ApiError::NotFound),
            s => {
                let body = res.text().await.unwrap_or_default();
                Err(ApiError::Other(format!("SonarQube respondió {s}: {}", api_message(&body))))
            }
        }
    }
}

/// Primer mensaje de error de una respuesta `{ "errors": [{ "msg": "..." }] }`.
fn api_message(body: &str) -> String {
    #[derive(Deserialize)]
    struct Errors {
        errors: Vec<Msg>,
    }
    #[derive(Deserialize)]
    struct Msg {
        msg: String,
    }
    serde_json::from_str::<Errors>(body)
        .ok()
        .and_then(|e| e.errors.into_iter().next())
        .map(|m| m.msg)
        .unwrap_or_else(|| "sin detalle".into())
}

// ---------------------------------------------------------------- tipos para React

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SonarStatus {
    pub online: bool,
    /// `None` si no se pudo comprobar (sin conexión o sin token).
    pub token_valid: Option<bool>,
    pub has_token: bool,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Gate {
    Pass,
    Fail,
    None,
}

/// Datos de un proyecto según SonarQube. También es el payload de `sonar://project`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SonarProject {
    pub id: String,
    pub gate: Gate,
    /// Fecha ISO del último análisis; `None` = "Sin análisis".
    pub analysis_date: Option<String>,
}

// ---------------------------------------------------------------- comandos

#[tauri::command]
pub async fn sonar_status(app: AppHandle, sonar: State<'_, Sonar>) -> Result<SonarStatus, String> {
    #[derive(Deserialize)]
    struct System {
        status: String,
    }
    #[derive(Deserialize)]
    struct Validate {
        valid: bool,
    }

    let conn = conn(&app).await;
    let online = matches!(
        sonar.send::<System>(sonar.request(&conn, reqwest::Method::GET, "/api/system/status")).await,
        Ok(s) if s.status == "UP"
    );
    let token_valid = if online && conn.token.is_some() {
        match sonar
            .send::<Validate>(sonar.request(&conn, reqwest::Method::GET, "/api/authentication/validate"))
            .await
        {
            Ok(v) => Some(v.valid),
            Err(ApiError::Unauthorized) => Some(false),
            Err(_) => None,
        }
    } else {
        None
    };
    Ok(SonarStatus { online, token_valid, has_token: conn.token.is_some() })
}

/// Crea el proyecto en SonarQube. Si ya existe con esa clave, cuenta como éxito.
#[tauri::command]
pub async fn sonar_create_project(
    app: AppHandle,
    state: State<'_, AppState>,
    sonar: State<'_, Sonar>,
    id: String,
) -> Result<(), String> {
    let project = state
        .projects
        .lock()
        .await
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or("Ese proyecto ya no está en la lista.")?;
    let conn = conn(&app).await;
    if conn.token.is_none() {
        return Err("No hay token de SonarQube: no se pudo crear el proyecto.".into());
    }

    let req = sonar
        .request(&conn, reqwest::Method::POST, "/api/projects/create")
        .form(&[("project", project.key.as_str()), ("name", project.name.as_str())]);
    match sonar.send::<serde_json::Value>(req).await {
        Ok(_) => Ok(()),
        // SonarQube responde 400 "... already exists". Su comparación no distingue
        // mayúsculas: se confirma que exista exactamente esta clave.
        Err(ApiError::Other(msg)) if msg.contains("already exists") => {
            #[derive(Deserialize)]
            struct ShowRes {
                component: Key,
            }
            #[derive(Deserialize)]
            struct Key {
                key: String,
            }
            let show = sonar
                .request(&conn, reqwest::Method::GET, "/api/components/show")
                .query(&[("component", project.key.as_str())]);
            match sonar.send::<ShowRes>(show).await {
                Ok(r) if r.component.key == project.key => Ok(()),
                _ => Err(format!(
                    "Ya existe en SonarQube un proyecto con una clave parecida a {}. Usa otra clave.",
                    project.key
                )),
            }
        }
        Err(e) => Err(e.text()),
    }
}

/// Quality gate y fecha del último análisis de todos los proyectos.
#[tauri::command]
pub async fn sonar_projects(
    app: AppHandle,
    state: State<'_, AppState>,
    sonar: State<'_, Sonar>,
) -> Result<Vec<SonarProject>, String> {
    let projects: Vec<(String, String)> =
        state.projects.lock().await.iter().map(|p| (p.id.clone(), p.key.clone())).collect();
    let conn = conn(&app).await;
    if conn.token.is_none() {
        return Err("No hay token de SonarQube.".into());
    }

    let mut out = Vec::with_capacity(projects.len());
    for (id, key) in projects {
        match project_info(&sonar, &conn, id.clone(), &key).await {
            Ok(info) => out.push(info),
            // Sin conexión o token malo: se corta todo y la interfaz usa la fecha local.
            Err(e @ (ApiError::Offline | ApiError::Unauthorized)) => return Err(e.text()),
            // Otro error (p. ej. sin permiso en ese proyecto): solo ese queda "Sin análisis".
            Err(_) => out.push(SonarProject { id, gate: Gate::None, analysis_date: None }),
        }
    }
    Ok(out)
}

async fn project_info(sonar: &Sonar, conn: &Conn, id: String, key: &str) -> Result<SonarProject, ApiError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct GateRes {
        project_status: GateStatus,
    }
    #[derive(Deserialize)]
    struct GateStatus {
        status: String,
    }
    #[derive(Deserialize)]
    struct ShowRes {
        component: Component,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Component {
        analysis_date: Option<String>,
    }

    let gate_req = sonar
        .request(conn, reqwest::Method::GET, "/api/qualitygates/project_status")
        .query(&[("projectKey", key)]);
    let gate = match sonar.send::<GateRes>(gate_req).await {
        Ok(r) => match r.project_status.status.as_str() {
            "OK" => Gate::Pass,
            "ERROR" => Gate::Fail,
            _ => Gate::None,
        },
        Err(ApiError::NotFound) => Gate::None,
        Err(e) => return Err(e),
    };

    let show_req = sonar
        .request(conn, reqwest::Method::GET, "/api/components/show")
        .query(&[("component", key)]);
    let analysis_date = match sonar.send::<ShowRes>(show_req).await {
        Ok(r) => r.component.analysis_date,
        Err(ApiError::NotFound) => None,
        Err(e) => return Err(e),
    };

    Ok(SonarProject { id, gate, analysis_date })
}

// ---------------------------------------------------------------- después de un escaneo

/// Id de la tarea de SonarQube en una línea del log
/// ("… /api/ce/task?id=AZ1x… "). Lo imprimen los dos escáneres al terminar.
pub fn ce_task_id(line: &str) -> Option<String> {
    let start = line.find("api/ce/task?id=")? + "api/ce/task?id=".len();
    let id: String = line[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (!id.is_empty()).then_some(id)
}

/// Lanza la espera post-escaneo de un proyecto. Si ya había una para el
/// mismo proyecto, la cancela: solo importa el último análisis.
pub fn spawn_refresh(app: &AppHandle, id: String, task: Option<String>) {
    let sonar = app.state::<Sonar>();
    let mut refreshes = sonar.refreshes.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = refreshes.remove(&id) {
        old.abort();
    }
    let handle = tauri::async_runtime::spawn(refresh_after_scan(app.clone(), id.clone(), task));
    refreshes.insert(id, handle);
}

/// Espera a que SonarQube termine de procesar el análisis y avisa a la
/// interfaz con `sonar://project`. Corre aparte: no frena la cola.
/// Plazo total: 5 minutos.
async fn refresh_after_scan(app: AppHandle, id: String, task: Option<String>) {
    // El registro guarda como mucho una tarea por proyecto (la última),
    // así que no hace falta quitarse de él al terminar.
    let _ = tokio::time::timeout(Duration::from_secs(300), wait_and_emit(&app, &id, task)).await;
}

async fn wait_and_emit(app: &AppHandle, id: &str, task: Option<String>) {
    #[derive(Deserialize)]
    struct TaskRes {
        task: CeTask,
    }
    #[derive(Deserialize)]
    struct CeRes {
        #[serde(default)]
        queue: Vec<CeTask>,
        current: Option<CeTask>,
    }
    #[derive(Deserialize)]
    struct CeTask {
        status: String,
    }
    let pending = |t: &CeTask| matches!(t.status.as_str(), "PENDING" | "IN_PROGRESS");

    let Some(key) = app
        .state::<AppState>()
        .projects
        .lock()
        .await
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.key.clone())
    else {
        return;
    };
    let sonar = app.state::<Sonar>();
    let deadline = Instant::now() + Duration::from_secs(300);

    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let conn = conn(app).await;
        let done = match &task {
            // Sabemos qué tarea esperar: se pregunta por ella directamente.
            Some(task) => {
                let req = sonar
                    .request(&conn, reqwest::Method::GET, "/api/ce/task")
                    .query(&[("id", task.as_str())]);
                match sonar.send::<TaskRes>(req).await {
                    Ok(r) => !pending(&r.task),
                    Err(ApiError::NotFound) => true,
                    Err(ApiError::Unauthorized) => return,
                    Err(_) => false,
                }
            }
            // Sin id: esperar a que el proyecto no tenga nada pendiente.
            None => {
                let req = sonar
                    .request(&conn, reqwest::Method::GET, "/api/ce/component")
                    .query(&[("component", key.as_str())]);
                match sonar.send::<CeRes>(req).await {
                    Ok(r) => r.queue.is_empty() && r.current.as_ref().is_none_or(|c| !pending(c)),
                    Err(ApiError::Unauthorized) | Err(ApiError::NotFound) => return,
                    Err(_) => false,
                }
            }
        };
        if done {
            if let Ok(info) = project_info(&sonar, &conn, id.to_string(), &key).await {
                let _ = app.emit("sonar://project", info);
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_local() {
        assert!(is_local("http://localhost:9000"));
        assert!(is_local("http://127.0.0.1:9000"));
        assert!(is_local("http://[::1]:9000"));
        assert!(!is_local("https://sonar.example.com"));
    }

    #[test]
    fn id_de_tarea() {
        let line = "INFO: More about the report processing at http://localhost:9000/api/ce/task?id=AZ_x-12 ";
        assert_eq!(ce_task_id(line).as_deref(), Some("AZ_x-12"));
        assert_eq!(ce_task_id("nada que ver"), None);
    }

    #[test]
    fn mensaje_de_error() {
        let body = r#"{"errors":[{"msg":"Could not create Project with key: \"x\". A similar key already exists: \"x\""}]}"#;
        assert!(api_message(body).contains("already exists"));
        assert_eq!(api_message("<html>"), "sin detalle");
    }
}
