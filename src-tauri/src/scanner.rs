//! Escaneos: cola FIFO (uno a la vez), ejecución de los programas,
//! cancelación del árbol de procesos y log en memoria.
//!
//! Flujo:
//! 1. `scan_project` agrega el proyecto a la cola (si no está ya) y, si no
//!    hay nadie atendiendo la cola, lanza un "trabajador" en segundo plano.
//! 2. El trabajador saca proyectos de la cola de a uno y los escanea.
//! 3. Cada cambio de estado se avisa con `scan://status` y cada línea de
//!    salida con `scan://log` (con el token ya cambiado por `****`).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use command_group::AsyncCommandGroup;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::watch;

use crate::paths;
use crate::projects::{Project, ProjectKind};
use crate::state::AppState;

/// Máximo de líneas guardadas por proyecto (se descartan las más viejas).
const MAX_LOG_LINES: usize = 20_000;

const DOTNET_STEPS: [&str; 3] = ["Preparando", "Compilando", "Publicando"];
const JS_STEPS: [&str; 1] = ["Analizando"];

/// Exclusiones del análisis JS/TS.
const JS_EXCLUSIONS: &str = "**/node_modules/**,**/__test__/**,**/.next/**,**/public/**,**/*.test.*,**/*.spec.*";

// ---------------------------------------------------------------- tipos compartidos con React

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScanState {
    Queued,
    Running,
    Ok,
    Error,
    Cancelled,
}

/// Payload de `scan://status`. `step` empieza en 1.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStatus {
    pub id: String,
    pub state: ScanState,
    pub step: u32,
    pub total_steps: u32,
    pub label: String,
}

/// Payload de `scan://log`. `n` es el número de la línea dentro del log
/// del escaneo (empieza en 0); sirve para no repetir líneas al abrir el panel.
#[derive(Clone, Debug, Serialize)]
pub struct ScanLogLine {
    pub id: String,
    pub n: u64,
    pub line: String,
}

/// Respuesta de `scan_log`: las líneas guardadas y el número que tendrá la próxima.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanLogSnapshot {
    pub lines: Vec<String>,
    pub next: u64,
}

/// Resultado del último escaneo, guardado en el proyecto como respaldo
/// por si SonarQube no responde.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastScan {
    /// Milisegundos desde 1970 (UTC).
    pub at: u64,
    pub state: ScanState,
}

// ---------------------------------------------------------------- estado en memoria

#[derive(Default)]
struct Log {
    lines: VecDeque<String>,
    /// Número de la próxima línea (cuenta también las descartadas).
    next: u64,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<String>,
    /// Proyecto que se está escaneando y el "botón" para cancelarlo.
    current: Option<(String, watch::Sender<bool>)>,
    /// ¿Hay un trabajador atendiendo la cola?
    worker: bool,
    statuses: HashMap<String, ScanStatus>,
    logs: HashMap<String, Log>,
    /// Operación de git en curso (pestaña Git o "Actualizar a main"): mientras tanto no se escanea.
    git_busy: bool,
}

const GIT_BUSY: &str = "Espera a que termine la operación de git para escanear.";

/// Estado de los escaneos. Usa un `Mutex` normal (no de tokio) porque
/// nunca se mantiene tomado mientras se espera algo.
#[derive(Default)]
pub struct Scanner {
    inner: Mutex<Inner>,
    /// ¿La ventana está en segundo plano? Lo actualiza el evento de foco de
    /// la ventana; leerlo no obliga a esperar al hilo principal.
    background: AtomicBool,
    /// La app se está cerrando: no avisar con notificaciones.
    closing: AtomicBool,
}

impl Scanner {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Si un hilo falló con el candado tomado, seguimos con los datos que haya.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Marca el inicio de una operación de git. Falla si hay escaneos en cola
    /// o en curso, o si ya hay otra actualización (todo bajo el mismo candado).
    pub fn begin_git(&self) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.git_busy {
            return Err("Ya hay una operación de git en curso.".into());
        }
        if inner.current.is_some() || !inner.queue.is_empty() {
            return Err("Hay escaneos en curso: espera a que terminen para cambiar de rama.".into());
        }
        inner.git_busy = true;
        Ok(())
    }

    pub fn end_git(&self) {
        self.lock().git_busy = false;
    }

    /// ¿Hay una operación de git en curso?
    pub fn is_git_busy(&self) -> bool {
        self.lock().git_busy
    }

    /// ¿Está en cola o escaneándose?
    pub fn is_active(&self, id: &str) -> bool {
        let inner = self.lock();
        inner.queue.iter().any(|q| q == id) || inner.current.as_ref().is_some_and(|(c, _)| c == id)
    }

    /// Al cerrar la app: vacía la cola y cancela el escaneo en curso.
    /// Devuelve `true` si hay un trabajador que todavía debe terminar de limpiar.
    pub fn shutdown(&self) -> bool {
        self.closing.store(true, Ordering::Relaxed);
        let mut inner = self.lock();
        inner.queue.clear();
        if let Some((_, cancel)) = &inner.current {
            let _ = cancel.send(true);
        }
        inner.worker
    }

    /// Lo llama el evento de foco de la ventana principal.
    pub fn set_focused(&self, focused: bool) {
        self.background.store(!focused, Ordering::Relaxed);
    }

    pub fn worker_running(&self) -> bool {
        self.lock().worker
    }

    /// Olvida el estado y el log de un proyecto quitado de la lista.
    pub fn forget(&self, id: &str) {
        let mut inner = self.lock();
        inner.statuses.remove(id);
        inner.logs.remove(id);
    }
}

fn set_status(app: &AppHandle, status: ScanStatus) {
    let scanner = app.state::<Scanner>();
    let mut inner = scanner.lock();
    put_status(app, &mut inner, status);
}

/// Guarda y avisa un estado con el candado ya tomado, para que los avisos
/// salgan en el mismo orden en que cambia el estado.
fn put_status(app: &AppHandle, inner: &mut Inner, status: ScanStatus) {
    inner.statuses.insert(status.id.clone(), status.clone());
    let _ = app.emit("scan://status", status);
}

/// Agrega una línea al log del proyecto y la avisa a la interfaz.
/// La línea ya debe venir enmascarada.
fn log(app: &AppHandle, id: &str, line: impl Into<String>) {
    let line = line.into();
    let scanner = app.state::<Scanner>();
    // Se emite con el candado tomado para que el número `n` salga en orden.
    let mut inner = scanner.lock();
    let entry = inner.logs.entry(id.to_string()).or_default();
    let n = entry.next;
    entry.next += 1;
    entry.lines.push_back(line.clone());
    if entry.lines.len() > MAX_LOG_LINES {
        entry.lines.pop_front();
    }
    let _ = app.emit("scan://log", ScanLogLine { id: id.to_string(), n, line });
}

fn total_steps(kind: ProjectKind) -> u32 {
    match kind {
        ProjectKind::Dotnet => DOTNET_STEPS.len() as u32,
        ProjectKind::Js => JS_STEPS.len() as u32,
    }
}

/// Nombre del primer paso (el que se muestra mientras se prepara el escaneo).
fn first_label(kind: ProjectKind) -> &'static str {
    match kind {
        ProjectKind::Dotnet => DOTNET_STEPS[0],
        ProjectKind::Js => JS_STEPS[0],
    }
}

// ---------------------------------------------------------------- comandos

/// Agrega un proyecto a la cola si no está ya en cola o escaneándose.
/// Devuelve `true` si hay que lanzar el trabajador.
fn enqueue(app: &AppHandle, inner: &mut Inner, id: &str, kind: ProjectKind) -> bool {
    let busy = inner.queue.iter().any(|q| q == id) || inner.current.as_ref().is_some_and(|(c, _)| c == id);
    if busy {
        // Ya está en cola o escaneándose: no se encola dos veces.
        return false;
    }
    inner.queue.push_back(id.to_string());
    // Log nuevo para este escaneo; `next` sigue contando para que el
    // panel abierto distinga las líneas nuevas de las viejas.
    inner.logs.entry(id.to_string()).or_default().lines.clear();
    // Se avisa antes de soltar el candado: así el trabajador no puede
    // marcarlo "escaneando" antes de que salga este "en cola".
    put_status(
        app,
        inner,
        ScanStatus {
            id: id.to_string(),
            state: ScanState::Queued,
            step: 1,
            total_steps: total_steps(kind),
            label: "En cola".into(),
        },
    );
    !std::mem::replace(&mut inner.worker, true)
}

#[tauri::command]
pub async fn scan_project(
    app: AppHandle,
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
    id: String,
) -> Result<(), String> {
    // El candado de proyectos se mantiene hasta encolar: así no se cruza con
    // `remove_project` (siempre en este orden: proyectos y luego cola).
    let projects = state.projects.lock().await;
    let kind = projects
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.kind)
        .ok_or("Ese proyecto ya no está en la lista.")?;
    let start_worker = {
        let mut inner = scanner.lock();
        if inner.git_busy {
            return Err(GIT_BUSY.into());
        }
        enqueue(&app, &mut inner, &id, kind)
    };
    drop(projects);

    if start_worker {
        tauri::async_runtime::spawn(worker(app));
    }
    Ok(())
}

/// Encola todos los proyectos de la lista, en orden (los que ya están en cola
/// o escaneándose se saltan).
#[tauri::command]
pub async fn scan_all(app: AppHandle, state: State<'_, AppState>, scanner: State<'_, Scanner>) -> Result<(), String> {
    let projects = state.projects.lock().await;
    let mut start_worker = false;
    {
        let mut inner = scanner.lock();
        if inner.git_busy {
            return Err(GIT_BUSY.into());
        }
        for p in projects.iter() {
            start_worker |= enqueue(&app, &mut inner, &p.id, p.kind);
        }
    }
    drop(projects);

    if start_worker {
        tauri::async_runtime::spawn(worker(app));
    }
    Ok(())
}

#[tauri::command]
pub async fn cancel_scan(app: AppHandle, scanner: State<'_, Scanner>, id: String) -> Result<(), String> {
    let removed_from_queue = {
        let mut inner = scanner.lock();
        if let Some(pos) = inner.queue.iter().position(|q| q == &id) {
            inner.queue.remove(pos);
            true
        } else {
            if let Some((current, cancel)) = &inner.current {
                if current == &id {
                    // El trabajador lo ve, mata el árbol de procesos y limpia.
                    let _ = cancel.send(true);
                }
            }
            false
        }
    };

    if removed_from_queue {
        let previous = scanner.lock().statuses.get(&id).cloned();
        log(&app, &id, "■ Quitado de la cola");
        set_status(
            &app,
            ScanStatus {
                id: id.clone(),
                state: ScanState::Cancelled,
                step: 1,
                total_steps: previous.map(|s| s.total_steps).unwrap_or(1),
                label: "Cancelado".into(),
            },
        );
    }
    Ok(())
}

/// Log del último escaneo del proyecto (en memoria, desde que se abrió la app).
#[tauri::command]
pub async fn scan_log(scanner: State<'_, Scanner>, id: String) -> Result<ScanLogSnapshot, String> {
    let inner = scanner.lock();
    Ok(match inner.logs.get(&id) {
        Some(log) => ScanLogSnapshot { lines: log.lines.iter().cloned().collect(), next: log.next },
        None => ScanLogSnapshot { lines: Vec::new(), next: 0 },
    })
}

/// Estado actual de todos los escaneos, para que la interfaz lo pida al montarse.
#[tauri::command]
pub async fn scan_statuses(scanner: State<'_, Scanner>) -> Result<Vec<ScanStatus>, String> {
    Ok(scanner.lock().statuses.values().cloned().collect())
}

// ---------------------------------------------------------------- trabajador

/// Atiende la cola hasta vaciarla, un proyecto a la vez.
async fn worker(app: AppHandle) {
    // Si algo entra en pánico, el guardia deja la cola libre para el próximo escaneo.
    let _guard = WorkerGuard(app.clone());
    loop {
        let next = {
            let scanner = app.state::<Scanner>();
            let mut inner = scanner.lock();
            match inner.queue.pop_front() {
                Some(id) => {
                    let (tx, rx) = watch::channel(false);
                    inner.current = Some((id.clone(), tx));
                    Some((id, rx))
                }
                None => {
                    inner.current = None;
                    inner.worker = false;
                    None
                }
            }
        };
        let Some((id, cancel)) = next else { return };

        let final_status = run_scan(&app, &id, cancel).await;
        record_last_scan(&app, &id, final_status.state).await;
        if final_status.state == ScanState::Ok {
            // SonarQube procesa el análisis unos segundos después: se espera
            // aparte (sin frenar la cola) y luego se refresca la fila.
            let task = app
                .state::<Scanner>()
                .lock()
                .logs
                .get(&id)
                .and_then(|log| log.lines.iter().rev().find_map(|l| crate::sonar::ce_task_id(l)));
            crate::sonar::spawn_refresh(&app, id.clone(), task);
        }
        let final_state = final_status.state;
        {
            // Estado final y "ya no está activo" bajo el mismo candado: así un
            // "Escanear" pulsado justo ahora no queda tapado por el estado final.
            let scanner = app.state::<Scanner>();
            let mut inner = scanner.lock();
            put_status(&app, &mut inner, final_status);
            inner.current = None;
        }
        notify_if_background(&app, &id, final_state).await;
    }
}

/// Notificación del sistema al terminar un escaneo, solo si la ventana no
/// está al frente (si el usuario la está mirando, ya lo ve en la fila).
async fn notify_if_background(app: &AppHandle, id: &str, scan_state: ScanState) {
    use tauri_plugin_notification::NotificationExt;

    let body = match scan_state {
        ScanState::Ok => "Escaneo enviado. SonarQube lo procesa en unos segundos.",
        ScanState::Error => "El escaneo falló. Abre el log para ver el motivo.",
        _ => return,
    };
    let scanner = app.state::<Scanner>();
    if !scanner.background.load(Ordering::Relaxed) || scanner.closing.load(Ordering::Relaxed) {
        return;
    }
    let name = app
        .state::<AppState>()
        .projects
        .lock()
        .await
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "Proyecto".into());
    let _ = app.notification().builder().title(name).body(body).show();
}

struct WorkerGuard(AppHandle);

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let scanner = self.0.state::<Scanner>();
        let mut inner = scanner.lock();
        inner.current = None;
        inner.worker = false;
    }
}

/// Guarda fecha y resultado en el proyecto (solo si terminó bien o con error).
async fn record_last_scan(app: &AppHandle, id: &str, scan_state: ScanState) {
    if !matches!(scan_state, ScanState::Ok | ScanState::Error) {
        return;
    }
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    let state = app.state::<AppState>();
    let mut projects = state.projects.lock().await;
    let Some(project) = projects.iter_mut().find(|p| p.id == id) else { return };
    let previous = project.last_scan.replace(LastScan { at, state: scan_state });
    if let Err(e) = state.save_projects(&projects) {
        if let Some(p) = projects.iter_mut().find(|p| p.id == id) {
            p.last_scan = previous;
        }
        log(app, id, format!("No se pudo guardar la fecha del escaneo: {e}"));
    }
}

/// Un paso del escaneo: qué mostrar y qué ejecutar.
struct Step {
    label: &'static str,
    /// Nombre corto para el log (`dotnet`, `dotnet-sonarscanner`).
    name: &'static str,
    program: PathBuf,
    args: Vec<String>,
}

/// Escanea un proyecto y devuelve el estado final (ok, error o cancelado).
async fn run_scan(app: &AppHandle, id: &str, mut cancel: watch::Receiver<bool>) -> ScanStatus {
    let state = app.state::<AppState>();
    let project = state.projects.lock().await.iter().find(|p| p.id == id).cloned();
    let settings = state.settings.lock().await.clone();

    let status = |scan_state: ScanState, step: u32, total: u32, label: &str| ScanStatus {
        id: id.to_string(),
        state: scan_state,
        step,
        total_steps: total,
        label: label.to_string(),
    };

    let Some(project) = project else {
        log(app, id, "✖ El proyecto ya no está en la lista.");
        return status(ScanState::Error, 1, 1, "Preparando");
    };
    let total = total_steps(project.kind);
    set_status(app, status(ScanState::Running, 1, total, first_label(project.kind)));
    log(app, id, format!("Proyecto {} ({})", project.name, project.path.display()));

    let token = paths::read_token(&settings.token_file);
    let plan = match build_plan(&project, &settings, token.as_deref()) {
        Ok(plan) => plan,
        Err(e) => {
            log(app, id, format!("✖ {e}"));
            return status(ScanState::Error, 1, total, first_label(project.kind));
        }
    };
    // `build_plan` ya verificó que hay token. Se comparte (`Arc`) con las
    // tareas que leen la salida, para enmascararlo en cada línea.
    let token: Arc<str> = Arc::from(token.unwrap_or_default());

    if !clean(app, id, &project.path, plan.cleanup).await {
        log(app, id, format!(
            "✖ No se pudo borrar {} de un escaneo anterior. Cierra Visual Studio u otras compilaciones de este proyecto y vuelve a intentar.",
            plan.cleanup
        ));
        return status(ScanState::Error, 1, total, first_label(project.kind));
    }

    let mut result = status(ScanState::Ok, total, total, "Listo");
    for (i, step) in plan.steps.iter().enumerate() {
        let n = i as u32 + 1;
        if *cancel.borrow() {
            result = status(ScanState::Cancelled, n, total, step.label);
            break;
        }
        set_status(app, status(ScanState::Running, n, total, step.label));
        log(app, id, "");
        log(app, id, format!("▶ {}", step.label));
        log(app, id, mask(&token, &format!("$ {} {}", step.name, display_args(&step.args))));

        match run_step(app, id, &project.path, step, &plan.env, &token, &mut cancel).await {
            StepEnd::Ok => {}
            StepEnd::Cancelled => {
                result = status(ScanState::Cancelled, n, total, step.label);
                break;
            }
            StepEnd::Failed(msg) => {
                log(app, id, format!("✖ {}", mask(&token, &msg)));
                result = status(ScanState::Error, n, total, step.label);
                break;
            }
        }
    }

    // La limpieza se hace siempre, también si algo falló o se canceló.
    let _ = clean(app, id, &project.path, plan.cleanup).await;

    match result.state {
        ScanState::Ok => {
            log(app, id, "");
            log(app, id, "✔ Escaneo enviado. SonarQube lo procesa en unos segundos.");
        }
        ScanState::Cancelled => log(app, id, "■ Escaneo cancelado"),
        _ => {}
    }
    result
}

struct Plan {
    steps: Vec<Step>,
    env: Vec<(&'static str, OsString)>,
    /// Carpeta temporal del escáner, que se borra antes y después.
    cleanup: &'static str,
}

/// Arma los pasos del escaneo. Falla si falta algo (carpeta, token, Java, programas).
fn build_plan(project: &Project, settings: &crate::settings::Settings, token: Option<&str>) -> Result<Plan, String> {
    if !project.path.is_dir() {
        return Err(format!("No existe la carpeta {}", project.path.display()));
    }
    let token = token.ok_or_else(|| {
        format!("No hay token de SonarQube: guárdalo en {} o define la variable SONAR_TOKEN.", settings.token_file)
    })?;
    let java_home = paths::find_java_home(settings.java_home.as_deref());
    const NO_JAVA: &str = "No se encontró Java. Indica javaHome en la configuración.";

    match project.kind {
        ProjectKind::Dotnet => {
            let java_home = java_home.ok_or(NO_JAVA)?;
            let scanner = paths::which("dotnet-sonarscanner").ok_or(
                "No se encontró «dotnet-sonarscanner». Instálalo con: dotnet tool install --global dotnet-sonarscanner",
            )?;
            let dotnet = paths::which("dotnet").ok_or("No se encontró «dotnet». Instala el SDK de .NET.")?;
            let url = &settings.sonar_url;

            let begin = vec![
                "begin".to_string(),
                format!("/k:{}", project.key),
                format!("/n:{}", project.name),
                format!("/d:sonar.host.url={url}"),
                format!("/d:sonar.token={token}"),
                format!("/d:sonar.scanner.javaExePath={}", paths::java_exe(&java_home).display()),
            ];
            let mut build = vec!["build".to_string()];
            if let Some(solution) = &project.solution {
                build.push(solution.clone());
            }
            build.extend(["--no-incremental", "-nodeReuse:false", "-p:WarningLevel=0"].map(String::from));
            let end = vec!["end".to_string(), format!("/d:sonar.token={token}")];

            Ok(Plan {
                steps: vec![
                    Step { label: DOTNET_STEPS[0], name: "dotnet-sonarscanner", program: scanner.clone(), args: begin },
                    Step { label: DOTNET_STEPS[1], name: "dotnet", program: dotnet, args: build },
                    Step { label: DOTNET_STEPS[2], name: "dotnet-sonarscanner", program: scanner, args: end },
                ],
                env: Vec::new(),
                cleanup: ".sonarqube",
            })
        }
        ProjectKind::Js => {
            let scanner = paths::find_sonar_scanner(settings.scanner_bin.as_deref()).ok_or(
                "No se encontró «sonar-scanner». Descomprímelo en ~/tools/sonar-scanner-<versión> o indica scannerBin en la configuración.",
            )?;
            // La carpeta guardada al agregar, si todavía existe; si no, `src` o `.`.
            let sources = project
                .sources
                .clone()
                .filter(|s| project.path.join(s).is_dir())
                .unwrap_or_else(|| if project.path.join("src").is_dir() { "src" } else { "." }.to_string());
            // El escáner de cada sistema trae su propio Java (`jre/` junto a `bin/`):
            // si no hay otro, se usa ese.
            let embedded_jre = scanner
                .parent()
                .and_then(Path::parent)
                .map(|dir| paths::java_exe(&dir.join("jre")).is_file())
                .unwrap_or(false);
            if java_home.is_none() && !embedded_jre {
                return Err(NO_JAVA.into());
            }
            let args = vec![
                format!("-Dsonar.projectKey={}", project.key),
                format!("-Dsonar.projectName={}", project.name),
                format!("-Dsonar.sources={sources}"),
                format!("-Dsonar.host.url={}", settings.sonar_url),
                format!("-Dsonar.exclusions={JS_EXCLUSIONS}"),
                "-Dsonar.javascript.node.maxspace=4096".to_string(),
            ];
            Ok(Plan {
                steps: vec![Step { label: JS_STEPS[0], name: "sonar-scanner", program: scanner, args }],
                // El token va por variable de entorno y no como argumento,
                // para que no se vea en la lista de procesos (`ps`).
                env: {
                    let mut env = vec![("SONAR_TOKEN", OsString::from(token))];
                    if let Some(home) = java_home {
                        env.push(("JAVA_HOME", home.into_os_string()));
                    }
                    // Sin consola, Java en Windows escribe en cp1252: pedir UTF-8
                    // para que los acentos se vean bien en el log.
                    #[cfg(windows)]
                    env.push(("SONAR_SCANNER_OPTS", OsString::from("-Dstdout.encoding=UTF-8 -Dstderr.encoding=UTF-8")));
                    env
                },
                cleanup: ".scannerwork",
            })
        }
    }
}

/// Cambia el token por `****`.
fn mask(token: &str, text: &str) -> String {
    if token.is_empty() { text.to_string() } else { text.replace(token, "****") }
}

/// Argumentos como texto para el log (entre comillas si tienen espacios).
fn display_args(args: &[String]) -> String {
    args.iter()
        .map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Borra la carpeta temporal del escáner. En Windows un archivo puede seguir
/// bloqueado un rato después de matar un proceso (o por el antivirus): se
/// reintenta con esperas crecientes, unos 10 s en total. Devuelve si quedó borrada.
async fn clean(app: &AppHandle, id: &str, project_dir: &Path, folder: &str) -> bool {
    let target = project_dir.join(folder);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let waits_ms = [250, 500, 1000, 2000, 2000, 2000, 2000];
        let mut attempt = 0;
        loop {
            match std::fs::remove_dir_all(&target) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) if attempt >= waits_ms.len() => return Err(e),
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(waits_ms[attempt]));
                    attempt += 1;
                }
            }
        }
    })
    .await;
    match result {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            log(app, id, format!("No se pudo borrar {folder}: {e}"));
            false
        }
        Err(e) => {
            log(app, id, format!("No se pudo borrar {folder}: {e}"));
            false
        }
    }
}

enum StepEnd {
    Ok,
    Cancelled,
    Failed(String),
}

/// Ejecuta un programa (sin shell), manda cada línea al log y espera a que
/// termine o a que se cancele. Al cancelar se mata el grupo completo de
/// procesos (`dotnet build` lanza hijos que también deben morir).
async fn run_step(
    app: &AppHandle,
    id: &str,
    dir: &Path,
    step: &Step,
    env: &[(&'static str, OsString)],
    token: &Arc<str>,
    cancel: &mut watch::Receiver<bool>,
) -> StepEnd {
    let mut cmd = tokio::process::Command::new(&step.program);
    cmd.args(&step.args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }

    // `group()` crea un grupo de procesos (Unix) o un "job object" (Windows)
    // para poder matar al programa y a todos sus hijos juntos.
    let mut group = cmd.group();
    group.kill_on_drop(true);
    // Sin ventana de consola en Windows. Va en el grupo porque command-group
    // reemplaza los flags que se pongan en `cmd`.
    #[cfg(windows)]
    group.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = match group.spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return StepEnd::Failed(format!("No se encontró el programa «{}»", step.name));
        }
        Err(e) => return StepEnd::Failed(format!("No se pudo iniciar «{}»: {e}", step.name)),
    };

    let stdout = child.inner().stdout.take();
    let stderr = child.inner().stderr.take();
    // En Windows el `.bat` pasa por cmd.exe, que a veces devuelve 0 aunque
    // el escáner falló. Por eso también se mira si la salida dice "EXECUTION FAILURE".
    let failure_seen = Arc::new(AtomicBool::new(false));
    let readers = [
        stdout.map(|s| spawn_reader(app, id, s, token.clone(), failure_seen.clone())),
        stderr.map(|s| spawn_reader(app, id, s, token.clone(), failure_seen.clone())),
    ];

    // `biased`: si el programa ya terminó, eso gana sobre un cancelar simultáneo.
    let finished = tokio::select! {
        biased;
        status = child.wait() => Some(status),
        _ = wait_cancel(cancel) => None,
    };

    let end = match finished {
        Some(Ok(status)) if status.success() => StepEnd::Ok,
        Some(Ok(status)) => StepEnd::Failed(match status.code() {
            Some(code) => format!("«{}» terminó con código {code}", step.label),
            None => format!("«{}» terminó de forma inesperada", step.label),
        }),
        Some(Err(e)) => StepEnd::Failed(format!("Error esperando a «{}»: {e}", step.name)),
        None => {
            // Cancelado: matar el árbol completo y esperar a que muera.
            let _ = child.kill().await;
            let _ = child.wait().await;
            StepEnd::Cancelled
        }
    };

    // En Windows el job object mata a los procesos que quedan (p. ej. el
    // servidor del compilador, VBCSCompiler) al soltar `child`. En macOS
    // hay que barrer el grupo a mano para que se comporte igual.
    #[cfg(unix)]
    let _ = child.kill().await;

    // Terminar de leer la salida. Algún proceso suelto (p. ej. el servidor
    // del compilador) puede dejar la salida abierta: no lo esperamos más de 3 s.
    for reader in readers.into_iter().flatten() {
        let abort = reader.abort_handle();
        if tokio::time::timeout(Duration::from_secs(3), reader).await.is_err() {
            abort.abort();
        }
    }
    if matches!(end, StepEnd::Ok) && failure_seen.load(Ordering::Relaxed) {
        return StepEnd::Failed(format!("«{}» informó EXECUTION FAILURE", step.label));
    }
    end
}

/// Lee la salida de un proceso línea por línea, la enmascara y la manda al log.
fn spawn_reader<R>(
    app: &AppHandle,
    id: &str,
    stream: R,
    token: Arc<str>,
    failure_seen: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let app = app.clone();
    let id = id.to_string();
    // `tokio::spawn` (y no el de tauri) para tener `abort_handle()`; corre
    // en el mismo runtime porque se llama desde una tarea de tauri.
    tokio::spawn(async move {
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    // `from_utf8_lossy`: si el programa no escribe UTF-8 (consola
                    // de Windows), se ven caracteres raros en vez de fallar.
                    let text = String::from_utf8_lossy(&buf);
                    let text = text.trim_end_matches(['\n', '\r']);
                    if text.contains("EXECUTION FAILURE") {
                        failure_seen.store(true, Ordering::Relaxed);
                    }
                    log(&app, &id, mask(&token, text));
                }
            }
        }
    })
}

/// Espera hasta que se pida cancelar. Si ya nadie puede pedirlo, espera para siempre.
async fn wait_cancel(cancel: &mut watch::Receiver<bool>) {
    if cancel.wait_for(|c| *c).await.is_err() {
        std::future::pending::<()>().await;
    }
}
