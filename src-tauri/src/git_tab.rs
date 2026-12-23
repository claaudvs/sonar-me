//! Pestaña Git: una lista propia de repositorios (aparte de los proyectos de
//! Sonar), `git fetch origin` en todos, ramas remotas y cambiar de rama uno
//! por uno o todos a la vez.
//!
//! - `git` se ejecuta directamente con argumentos (sin shell), con las mismas
//!   protecciones que "Actualizar a main" (`git::exec`).
//! - Fetch y switch usan la marca "git ocupado" del escáner: no corren junto
//!   con escaneos ni con otra operación de git.
//! - Cambiar de rama nunca pisa trabajo: si hay cambios sin confirmar o un
//!   commit suelto, no se cambia y el log explica por qué.
//! - De cada repositorio se guarda en memoria el log de su última operación
//!   (comandos, salida completa y código de salida) para mostrarlo en la interfaz.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::git::{self, mask_credentials, GitBusy, GitOutput, GitResult};
use crate::paths;
use crate::projects::normalize_path;
use crate::scanner::Scanner;
use crate::state::AppState;

/// Cuántos `git fetch` corren a la vez.
const FETCH_PARALLEL: usize = 4;
/// `git status` para saber si hay cambios sin confirmar.
const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
/// Una salida enorme no debe llenar la memoria: se guardan las últimas líneas.
const MAX_LOG_LINES: usize = 2000;
const NO_GIT: &str = "No se encontró «git». Revisa Configuración → Herramientas.";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub id: String,
    pub name: String,
    /// Raíz del repositorio.
    pub path: PathBuf,
    /// Rama actual. Se calcula en `git_list_repos`; nunca se escribe a disco.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// ¿Tiene cambios sin confirmar? Igual que `branch`: solo al listar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dirty: bool,
}

/// Payload del evento `git://status`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub id: String,
    /// `queued | running | ok | error`
    pub state: &'static str,
    /// `fetch | switch`
    pub op: &'static str,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SwitchItem {
    pub id: String,
    pub branch: String,
}

/// Logs de la última operación de cada repositorio.
#[derive(Default)]
pub struct GitTab {
    logs: Mutex<HashMap<String, Vec<String>>>,
}

impl GitTab {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<String>>> {
        self.logs.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ---------------------------------------------------------------- log

/// Lo que se muestra en el modal: cada comando, su salida y su código.
#[derive(Default)]
struct Log(Vec<String>);

impl Log {
    fn line(&mut self, text: impl AsRef<str>) {
        self.0.push(mask_credentials(text.as_ref()));
    }

    fn command(&mut self, args: &[&str]) {
        self.line(format!("$ git {}", args.join(" ")));
    }

    fn output(&mut self, out: &GitOutput) {
        for l in out.stdout.lines().chain(out.stderr.lines()) {
            if !l.trim().is_empty() {
                self.line(l);
            }
        }
        match out.code {
            Some(c) => self.line(format!("(código de salida: {c})")),
            None => self.line("(terminó sin código de salida)"),
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.0.len() > MAX_LOG_LINES {
            let cut = self.0.len() - MAX_LOG_LINES;
            self.0.drain(..cut);
            self.0.insert(0, format!("… ({cut} líneas anteriores omitidas)"));
        }
        self.0
    }
}

/// Ejecuta un comando git y lo anota en el log. `Err` si no terminó bien.
async fn step(git: &Path, dir: &Path, args: &[&str], timeout: Duration, log: &mut Log) -> Result<GitOutput, String> {
    log.command(args);
    match git::exec(git, dir, args, timeout).await {
        Ok(out) => {
            log.output(&out);
            if out.success() {
                Ok(out)
            } else {
                let cmd = args.iter().find(|a| !a.starts_with('-')).copied().unwrap_or_default();
                Err(format!("«git {cmd}» falló: {}", out.reason()))
            }
        }
        Err(e) => {
            log.line(&e);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- operaciones

async fn find_git() -> Result<PathBuf, String> {
    tauri::async_runtime::spawn_blocking(paths::find_git)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| NO_GIT.to_string())
}

/// `--no-optional-locks`: `status` no toma el candado del índice, así no
/// choca con un editor o con otro git que esté trabajando en el repositorio.
const STATUS_ARGS: [&str; 4] = ["--no-optional-locks", "status", "--porcelain", "--untracked-files=no"];

async fn is_dirty(git: &Path, root: &Path) -> bool {
    match git::exec(git, root, &STATUS_ARGS, STATUS_TIMEOUT).await {
        Ok(out) => out.success() && !out.stdout.trim().is_empty(),
        Err(_) => false,
    }
}

async fn fetch(git: &Path, root: &Path, log: &mut Log) -> Result<String, String> {
    step(git, root, &["fetch", "origin", "--prune"], git::FETCH_TIMEOUT, log).await?;
    Ok("Ramas actualizadas desde origin.".into())
}

/// Cambia a `branch`. Si la rama local no existe, la crea siguiendo a `origin/<branch>`.
async fn switch(git: &Path, root: &Path, branch: &str, log: &mut Log) -> Result<String, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("Elige una rama.".into());
    }
    // Una rama que empieza con "-" se leería como una opción de git; el resto
    // (`@{-1}`, `x..y`, `a:b`…) lo valida git.
    let invalid = || format!("«{branch}» no es un nombre de rama válido.");
    if branch.starts_with('-') || branch.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid());
    }
    step(git, root, &["check-ref-format", "--branch", branch], git::TIMEOUT, log)
        .await
        .map_err(|_| invalid())?;

    // Solo archivos ya versionados: los archivos nuevos sin agregar no molestan.
    let status = step(git, root, &STATUS_ARGS, STATUS_TIMEOUT, log).await?;
    if !status.stdout.trim().is_empty() {
        return Err("Tiene cambios sin confirmar; no se cambió de rama.".into());
    }
    // Sin rama (commit suelto): al cambiar, esos commits quedarían perdidos.
    let current = step(git, root, &["symbolic-ref", "-q", "--short", "HEAD"], git::TIMEOUT, log)
        .await
        .map_err(|_| "Está en un commit suelto (sin rama); no se cambió de rama.".to_string())?;
    // Se busca el nombre exacto en la lista de ramas: en Windows y macOS el disco
    // no distingue mayúsculas y `Feat/X` "existiría" aunque la rama sea `feat/x`.
    let refs = step(
        git,
        root,
        &["for-each-ref", "--format=%(refname)", "refs/heads/", "refs/remotes/origin/"],
        git::TIMEOUT,
        log,
    )
    .await?;
    let (locals, remotes) = split_refs(&refs.stdout);
    let Some((branch, is_local)) = resolve_branch(branch, &locals, &remotes) else {
        return Err(format!("No existe la rama {branch} (ni local ni en origin). Prueba con git fetch."));
    };
    if current.stdout.trim() == branch {
        return Ok(format!("Ya estaba en {branch}."));
    }

    if is_local {
        step(git, root, &["switch", &branch], git::WRITE_TIMEOUT, log).await?;
    } else {
        let tracked = format!("origin/{branch}");
        step(git, root, &["switch", "--track", &tracked], git::WRITE_TIMEOUT, log).await?;
    }
    Ok(format!("Quedó en {branch}."))
}

/// Separa la salida de `for-each-ref` en ramas locales y de origin.
fn split_refs(stdout: &str) -> (Vec<String>, Vec<String>) {
    let mut locals = Vec::new();
    let mut remotes = Vec::new();
    for line in stdout.lines().map(str::trim) {
        if let Some(b) = line.strip_prefix("refs/heads/") {
            locals.push(b.to_string());
        } else if let Some(b) = line.strip_prefix("refs/remotes/origin/") {
            if b != "HEAD" {
                remotes.push(b.to_string());
            }
        }
    }
    (locals, remotes)
}

/// Nombre real de la rama y si ya existe local. Primero el nombre exacto; en
/// Windows y macOS, si no, uno que solo cambie en mayúsculas (si hay uno solo).
fn resolve_branch(wanted: &str, locals: &[String], remotes: &[String]) -> Option<(String, bool)> {
    if locals.iter().any(|b| b == wanted) {
        return Some((wanted.to_string(), true));
    }
    if remotes.iter().any(|b| b == wanted) {
        return Some((wanted.to_string(), false));
    }
    if !cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    let lower = wanted.to_lowercase();
    let mut found: Vec<&String> = locals.iter().chain(remotes).filter(|b| b.to_lowercase() == lower).collect();
    found.dedup();
    match found.as_slice() {
        [one] => Some(((*one).clone(), locals.contains(one))),
        _ => None,
    }
}

fn emit(app: &AppHandle, id: &str, state: &'static str, op: &'static str) {
    let _ = app.emit("git://status", GitStatus { id: id.to_string(), state, op });
}

fn new_id(existing: &[Repo]) -> String {
    let mut n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    loop {
        let id = format!("g{n:x}");
        if !existing.iter().any(|r| r.id == id) {
            return id;
        }
        n += 1;
    }
}

async fn find_repo(state: &AppState, id: &str) -> Result<(String, PathBuf), String> {
    state
        .repos
        .lock()
        .await
        .iter()
        .find(|r| r.id == id)
        .map(|r| (r.name.clone(), r.path.clone()))
        .ok_or_else(|| "Ese repositorio ya no está en la lista.".to_string())
}

/// Cambia un repositorio de rama, guarda su log y avisa a la interfaz.
async fn switch_one(
    app: &AppHandle,
    tab: &GitTab,
    git: &Path,
    id: String,
    name: String,
    root: &Path,
    branch: &str,
) -> GitResult {
    emit(app, &id, "running", "switch");
    let mut log = Log::default();
    let outcome = switch(git, root, branch, &mut log).await;
    if let Err(e) = &outcome {
        log.line(format!("→ {e}"));
    }
    tab.lock().insert(id.clone(), log.finish());
    emit(app, &id, if outcome.is_ok() { "ok" } else { "error" }, "switch");
    let (ok, message) = match outcome {
        Ok(m) => (true, m),
        Err(m) => (false, m),
    };
    GitResult { id, name, ok, message }
}

// ---------------------------------------------------------------- comandos

/// Repositorios con su rama actual y si tienen cambios sin confirmar.
#[tauri::command]
pub async fn git_list_repos(state: State<'_, AppState>) -> Result<Vec<Repo>, String> {
    let repos = state.repos.lock().await.clone();
    // Leer la rama es leer archivos: fuera del hilo async.
    let mut repos = tauri::async_runtime::spawn_blocking(move || {
        let mut repos = repos;
        for r in &mut repos {
            r.branch = paths::git_branch(&r.path);
        }
        repos
    })
    .await
    .map_err(|e| format!("No se pudo leer la lista de repositorios: {e}"))?;

    // Sin git se muestra la lista igual (la rama se lee del disco).
    if let Ok(git) = find_git().await {
        // Con límite: crear procesos es caro, sobre todo en Windows.
        let limit = Arc::new(Semaphore::new(FETCH_PARALLEL));
        let mut set = JoinSet::new();
        for (i, r) in repos.iter().enumerate() {
            let (git, path, limit) = (git.clone(), r.path.clone(), limit.clone());
            set.spawn(async move {
                let _permit = limit.acquire_owned().await;
                (i, is_dirty(&git, &path).await)
            });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok((i, dirty)) = joined {
                repos[i].dirty = dirty;
            }
        }
    }
    Ok(repos)
}

/// Agrega el repositorio que contiene la carpeta elegida (se guarda su raíz).
#[tauri::command]
pub async fn git_add_repo(state: State<'_, AppState>, path: String) -> Result<Repo, String> {
    let path = normalize_path(&path)?;
    let root = tauri::async_runtime::spawn_blocking(move || {
        if !path.is_dir() {
            return Err("Esa carpeta no existe.".to_string());
        }
        let (root, _) = paths::git_repo(&path).ok_or("Esa carpeta no está en un repositorio git.")?;
        Ok(paths::canonical(&root))
    })
    .await
    .map_err(|e| format!("No se pudo leer la carpeta: {e}"))??;
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());

    let mut repos = state.repos.lock().await;
    if let Some(existing) = repos.iter().find(|r| paths::same_path(&r.path, &root)) {
        return Err(format!("Ese repositorio ya está en la lista como {}.", existing.name));
    }
    let new = Repo { id: new_id(&repos), name, path: root, branch: None, dirty: false };
    repos.push(new.clone());
    if let Err(e) = state.save_repos(&repos) {
        repos.pop();
        return Err(e);
    }
    Ok(new)
}

#[tauri::command]
pub async fn git_remove_repo(
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
    tab: State<'_, GitTab>,
    id: String,
) -> Result<(), String> {
    if scanner.is_git_busy() {
        return Err("Espera a que termine la operación de git para quitar repositorios.".into());
    }
    let mut repos = state.repos.lock().await;
    let Some(index) = repos.iter().position(|r| r.id == id) else {
        return Ok(());
    };
    let removed = repos.remove(index);
    if let Err(e) = state.save_repos(&repos) {
        repos.insert(index, removed);
        return Err(e);
    }
    tab.lock().remove(&id);
    Ok(())
}

/// Ramas de `origin` que conoce el repositorio (las más recientes primero).
/// No va a la red: usa lo que trajo el último fetch.
#[tauri::command]
pub async fn git_branches(state: State<'_, AppState>, id: String) -> Result<Vec<String>, String> {
    let (_, root) = find_repo(&state, &id).await?;
    let git = find_git().await?;
    let args = [
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)",
        "refs/remotes/origin/",
    ];
    let out = git::exec(&git, &root, &args, git::TIMEOUT).await?;
    if !out.success() {
        return Err(format!("No se pudieron leer las ramas: {}", out.reason()));
    }
    Ok(out
        .stdout
        .lines()
        .filter_map(|l| l.trim().strip_prefix("refs/remotes/origin/"))
        .filter(|b| !b.is_empty() && *b != "HEAD")
        .map(str::to_string)
        .collect())
}

/// `git fetch origin --prune` en todos los repositorios, varios a la vez.
#[tauri::command]
pub async fn git_fetch_all(
    app: AppHandle,
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
    tab: State<'_, GitTab>,
) -> Result<Vec<GitResult>, String> {
    let git = find_git().await?;
    scanner.begin_git()?;
    let _busy = GitBusy(&scanner);

    let repos: Vec<(String, String, PathBuf)> = state
        .repos
        .lock()
        .await
        .iter()
        .map(|r| (r.id.clone(), r.name.clone(), r.path.clone()))
        .collect();

    // El primero va solo: si git pide credenciales (Git Credential Manager,
    // llavero de macOS), aparece una sola ventana y los demás ya las encuentran
    // guardadas. Al terminar, libera los cupos para correr de a varios.
    let limit = Arc::new(Semaphore::new(1));
    let mut first = Some(
        limit
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "No se pudo iniciar el fetch.".to_string())?,
    );
    let mut set = JoinSet::new();
    // Para saber qué repositorio era si una tarea termina con un error interno.
    let mut tasks: HashMap<tokio::task::Id, (usize, String, String)> = HashMap::new();
    for (i, (id, name, root)) in repos.into_iter().enumerate() {
        emit(&app, &id, "queued", "fetch");
        let (git, limit, app) = (git.clone(), limit.clone(), app.clone());
        let first_permit = first.take();
        let (task_id, task_name) = (id.clone(), name.clone());
        let handle = set.spawn(async move {
            let is_first = first_permit.is_some();
            let _permit = match first_permit {
                Some(p) => Some(p),
                None => limit.clone().acquire_owned().await.ok(),
            };
            emit(&app, &id, "running", "fetch");
            let mut log = Log::default();
            let outcome = fetch(&git, &root, &mut log).await;
            if is_first {
                limit.add_permits(FETCH_PARALLEL - 1);
            }
            (i, id, name, outcome, log)
        });
        tasks.insert(handle.id(), (i, task_id, task_name));
    }

    let mut results = Vec::new();
    while let Some(joined) = set.join_next().await {
        let (i, id, name, outcome, mut log) = match joined {
            Ok(r) => r,
            Err(e) => {
                let Some((i, id, name)) = tasks.remove(&e.id()) else { continue };
                // Si era el primero, que los demás no se queden esperando.
                limit.add_permits(FETCH_PARALLEL);
                (i, id, name, Err("Error interno al hacer fetch.".to_string()), Log::default())
            }
        };
        if let Err(e) = &outcome {
            log.line(format!("→ {e}"));
        }
        tab.lock().insert(id.clone(), log.finish());
        emit(&app, &id, if outcome.is_ok() { "ok" } else { "error" }, "fetch");
        let (ok, message) = match outcome {
            Ok(m) => (true, m),
            Err(m) => (false, m),
        };
        results.push((i, GitResult { id, name, ok, message }));
    }
    // Mismo orden que la lista.
    results.sort_by_key(|(i, _)| *i);
    Ok(results.into_iter().map(|(_, r)| r).collect())
}

/// Cambia un repositorio a `branch`.
#[tauri::command]
pub async fn git_switch(
    app: AppHandle,
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
    tab: State<'_, GitTab>,
    id: String,
    branch: String,
) -> Result<GitResult, String> {
    let git = find_git().await?;
    let (name, root) = find_repo(&state, &id).await?;
    scanner.begin_git()?;
    let _busy = GitBusy(&scanner);
    Ok(switch_one(&app, &tab, &git, id, name, &root, &branch).await)
}

/// Cambia varios repositorios de rama, uno a la vez (en el orden de la lista).
#[tauri::command]
pub async fn git_switch_many(
    app: AppHandle,
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
    tab: State<'_, GitTab>,
    items: Vec<SwitchItem>,
) -> Result<Vec<GitResult>, String> {
    let git = find_git().await?;
    scanner.begin_git()?;
    let _busy = GitBusy(&scanner);

    let repos: Vec<(String, String, PathBuf)> = state
        .repos
        .lock()
        .await
        .iter()
        .map(|r| (r.id.clone(), r.name.clone(), r.path.clone()))
        .collect();
    let wanted: HashMap<String, String> = items.into_iter().map(|i| (i.id, i.branch)).collect();

    let mut results = Vec::new();
    for (id, name, root) in repos {
        if let Some(branch) = wanted.get(&id) {
            results.push(switch_one(&app, &tab, &git, id, name, &root, branch).await);
        }
    }
    Ok(results)
}

/// Log de la última operación de git de un repositorio (vacío si no hubo).
#[tauri::command]
pub fn git_log(tab: State<'_, GitTab>, id: String) -> Vec<String> {
    tab.lock().get(&id).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn oculta_credenciales_en_urls() {
        assert_eq!(
            mask_credentials("fatal: unable to access 'https://yo:secreto@host.com/r.git/': 403"),
            "fatal: unable to access 'https://****@host.com/r.git/': 403"
        );
        assert_eq!(mask_credentials("From https://host.com/r"), "From https://host.com/r");
        assert_eq!(mask_credentials("ssh://git@host:22/r a://x@y"), "ssh://****@host:22/r a://****@y");
    }

    #[test]
    fn elige_la_rama_por_nombre() {
        let locals = vec!["main".to_string()];
        let remotes = vec!["main".to_string(), "feat/X".to_string()];
        assert_eq!(resolve_branch("main", &locals, &remotes), Some(("main".into(), true)));
        assert_eq!(resolve_branch("feat/X", &locals, &remotes), Some(("feat/X".into(), false)));
        assert_eq!(resolve_branch("nada", &locals, &remotes), None);
        let case = resolve_branch("FEAT/x", &locals, &remotes);
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(case, Some(("feat/X".into(), false)));
        } else {
            assert_eq!(case, None);
        }
    }

    #[test]
    fn recorta_logs_largos() {
        let mut log = Log::default();
        for i in 0..MAX_LOG_LINES + 5 {
            log.line(i.to_string());
        }
        let lines = log.finish();
        assert_eq!(lines.len(), MAX_LOG_LINES + 1);
        assert!(lines[0].contains("5 líneas"));
    }

    #[tokio::test]
    async fn cambia_de_rama_y_respeta_cambios_sin_confirmar() {
        let Some(git_bin) = paths::which("git") else { return };
        let base = std::env::temp_dir().join(format!("abyss-gittab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Remoto con main y feat/x; un clon que solo tiene main local.
        git(&base, &["init", "--bare", "-b", "main", "origin.git"]);
        git(&base, &["clone", "origin.git", "otro"]);
        let otro = base.join("otro");
        std::fs::write(otro.join("a.txt"), "1").unwrap();
        git(&otro, &["add", "."]);
        git(&otro, &["commit", "-m", "uno"]);
        git(&otro, &["push", "origin", "main"]);
        git(&otro, &["switch", "-c", "feat/x"]);
        git(&otro, &["push", "origin", "feat/x"]);
        git(&base, &["clone", "origin.git", "yo"]);
        let yo = base.join("yo");

        // Rama que solo existe en origin: se crea siguiéndola.
        let mut log = Log::default();
        assert_eq!(switch(&git_bin, &yo, "feat/x", &mut log).await, Ok("Quedó en feat/x.".into()));
        assert_eq!(paths::git_branch(&yo).as_deref(), Some("feat/x"));
        assert!(log.0.iter().any(|l| l == "$ git switch --track origin/feat/x"));
        // Escrita con otras mayúsculas: en Windows y macOS se usa el nombre real.
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(switch(&git_bin, &yo, "FEAT/X", &mut Log::default()).await, Ok("Ya estaba en feat/x.".into()));
        }

        // Rama local que ya existe, y la misma rama otra vez.
        assert_eq!(switch(&git_bin, &yo, "main", &mut Log::default()).await, Ok("Quedó en main.".into()));
        assert_eq!(switch(&git_bin, &yo, "main", &mut Log::default()).await, Ok("Ya estaba en main.".into()));

        // Rama que no existe, y nombres que parecen opciones.
        assert!(switch(&git_bin, &yo, "nada", &mut Log::default()).await.unwrap_err().contains("No existe"));
        assert!(switch(&git_bin, &yo, "--orphan", &mut Log::default()).await.unwrap_err().contains("no es un nombre"));
        assert!(switch(&git_bin, &yo, "a..b", &mut Log::default()).await.unwrap_err().contains("no es un nombre"));

        // Con cambios sin confirmar no se toca nada, y el log muestra el archivo.
        std::fs::write(yo.join("a.txt"), "cambio").unwrap();
        assert!(is_dirty(&git_bin, &yo).await);
        let mut log = Log::default();
        assert!(switch(&git_bin, &yo, "feat/x", &mut log).await.unwrap_err().contains("cambios sin confirmar"));
        assert!(log.0.iter().any(|l| l.contains("a.txt")));
        assert_eq!(paths::git_branch(&yo).as_deref(), Some("main"));

        std::fs::remove_dir_all(&base).unwrap();
    }
}
