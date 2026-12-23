//! "Actualizar a main" en todos los proyectos.
//!
//! Equivale a `git fetch origin` + `git switch main` + `git pull origin main`,
//! pero solo avanza `main` si no hace falta un merge (`merge --ff-only`):
//! así nunca queda un merge o un rebase a medias con conflictos.
//!
//! - `git` se ejecuta directamente con argumentos (sin shell).
//! - Varios proyectos dentro del mismo repositorio se actualizan una sola vez.
//! - Se salta sin tocar nada: cambios sin confirmar, commit suelto (sin rama),
//!   `main` local con commits que no están en origin, y submódulos.
//! - Mientras corre no se puede escanear (y no empieza si hay escaneos).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use command_group::AsyncCommandGroup;
use serde::Serialize;
use tauri::State;
use tokio::io::AsyncReadExt;

use crate::paths;
use crate::scanner::Scanner;
use crate::state::AppState;

const BRANCH: &str = "main";
/// Tiempo máximo por comando. `fetch` tiene más: puede abrir una ventana de login.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const FETCH_TIMEOUT: Duration = Duration::from_secs(300);
/// Comandos que reescriben archivos (`switch`, `merge`): matarlos a la mitad
/// deja `.git/index.lock` y archivos a medio cambiar, así que el límite es amplio
/// (hooks `post-checkout`, LFS o un antivirus lento pueden tardar).
pub(crate) const WRITE_TIMEOUT: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitResult {
    pub id: String,
    pub name: String,
    pub ok: bool,
    /// Qué pasó, en pocas palabras (o el error de git).
    pub message: String,
}

/// Suelta la marca de "git ocupado" al terminar, aunque algo falle.
pub(crate) struct GitBusy<'a>(pub &'a Scanner);

impl Drop for GitBusy<'_> {
    fn drop(&mut self) {
        self.0.end_git();
    }
}

#[tauri::command]
pub async fn git_update_all(
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
) -> Result<Vec<GitResult>, String> {
    let git = tauri::async_runtime::spawn_blocking(paths::find_git)
        .await
        .ok()
        .flatten()
        .ok_or("No se encontró «git». Revisa Configuración → Herramientas.")?;
    scanner.begin_git()?;
    let _busy = GitBusy(&scanner);

    let projects: Vec<(String, String, PathBuf)> = state
        .projects
        .lock()
        .await
        .iter()
        .map(|p| (p.id.clone(), p.name.clone(), p.path.clone()))
        .collect();

    // Agrupar por repositorio (leer `.git` es trabajo de disco: fuera del hilo async).
    let grouped = tauri::async_runtime::spawn_blocking(move || {
        let mut repos: Vec<(PathBuf, Vec<(String, String)>)> = Vec::new();
        let mut skipped = Vec::new();
        for (id, name, path) in projects {
            match paths::git_repo(&path) {
                Some((_, git_dir)) if is_submodule(&git_dir) => skipped.push((
                    id,
                    name,
                    "Es un submódulo: actualízalo desde el repositorio principal.",
                )),
                Some((root, _)) => match repos.iter_mut().find(|(r, _)| paths::same_path(r, &root)) {
                    Some((_, members)) => members.push((id, name)),
                    None => repos.push((root, vec![(id, name)])),
                },
                None => skipped.push((id, name, "No está en un repositorio git.")),
            }
        }
        (repos, skipped)
    })
    .await
    .map_err(|e| format!("No se pudo leer los proyectos: {e}"))?;
    let (repos, skipped) = grouped;

    let mut results: Vec<GitResult> = skipped
        .into_iter()
        .map(|(id, name, msg)| GitResult { id, name, ok: false, message: msg.into() })
        .collect();

    // Uno a la vez: si git pide credenciales, no aparecen varias ventanas juntas.
    for (root, members) in repos {
        let outcome = update_repo(&git, &root).await;
        for (id, name) in members {
            let (ok, message) = match &outcome {
                Ok(m) => (true, m.clone()),
                Err(m) => (false, m.clone()),
            };
            results.push(GitResult { id, name, ok, message });
        }
    }

    // Mismo orden que la lista de la app.
    let order: HashMap<String, usize> = state
        .projects
        .lock()
        .await
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();
    results.sort_by_key(|r| order.get(&r.id).copied().unwrap_or(usize::MAX));
    Ok(results)
}

/// La carpeta git de un submódulo vive en `.git/modules/...` del repositorio padre.
fn is_submodule(git_dir: &Path) -> bool {
    let mut previous: Option<&std::ffi::OsStr> = None;
    for part in git_dir.components().map(|c| c.as_os_str()) {
        if part == "modules" && previous == Some(std::ffi::OsStr::new(".git")) {
            return true;
        }
        previous = Some(part);
    }
    false
}

/// Actualiza un repositorio. `Ok` trae un resumen; `Err`, el motivo.
async fn update_repo(git: &Path, root: &Path) -> Result<String, String> {
    // Solo archivos ya versionados: los archivos nuevos sin agregar no molestan.
    let status = run(git, root, &["status", "--porcelain", "--untracked-files=no"]).await?;
    if !status.trim().is_empty() {
        return Err("Tiene cambios sin confirmar; no se cambió de rama.".into());
    }
    // Sin rama (commit suelto): al cambiar de rama esos commits quedarían perdidos.
    if run(git, root, &["symbolic-ref", "-q", "HEAD"]).await.is_err() {
        return Err("Está en un commit suelto (sin rama); no se cambió de rama.".into());
    }

    run_timeout(git, root, &["fetch", "origin"], FETCH_TIMEOUT).await?;
    let remote = format!("refs/remotes/origin/{BRANCH}");
    if run(git, root, &["rev-parse", "--verify", "--quiet", &remote]).await.is_err() {
        return Err(format!("origin no tiene la rama {BRANCH}."));
    }
    // Si `main` local existe, debe poder avanzar sin merge.
    let local = format!("refs/heads/{BRANCH}");
    if run(git, root, &["rev-parse", "--verify", "--quiet", &local]).await.is_ok()
        && run(git, root, &["merge-base", "--is-ancestor", &local, &remote]).await.is_err()
    {
        return Err(format!("{BRANCH} local tiene commits que no están en origin; no se cambió de rama."));
    }

    run_timeout(git, root, &["switch", BRANCH], WRITE_TIMEOUT).await?;
    let before = run(git, root, &["rev-parse", "HEAD"]).await.unwrap_or_default();
    run_timeout(git, root, &["merge", "--ff-only", &format!("origin/{BRANCH}")], WRITE_TIMEOUT)
        .await
        .map_err(|e| format!("Quedó en {BRANCH}, pero no se pudo actualizar: {e}"))?;
    let after = run(git, root, &["rev-parse", "HEAD"]).await.unwrap_or_default();
    Ok(if before == after { "Ya estaba al día.".into() } else { "Actualizado.".into() })
}

async fn run(git: &Path, dir: &Path, args: &[&str]) -> Result<String, String> {
    run_timeout(git, dir, args, TIMEOUT).await
}

/// Ejecuta `git <args>` en la carpeta y devuelve su salida, o el error de git.
async fn run_timeout(git: &Path, dir: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    let label = format!("git {}", args.first().copied().unwrap_or_default());
    let out = exec(git, dir, args, timeout).await?;
    if out.success() {
        return Ok(out.stdout);
    }
    Err(format!("«{label}» falló: {}", out.reason()))
}

/// Salida completa de un comando git que llegó a terminar.
pub(crate) struct GitOutput {
    /// `None` si el proceso terminó por una señal (macOS).
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// La línea que explica el error, sin usuario ni clave si trae una URL.
    /// Las útiles de git empiezan con "error:" o "fatal:" (LC_ALL=C).
    pub fn reason(&self) -> String {
        let line = self
            .stderr
            .lines()
            .chain(self.stdout.lines())
            .map(str::trim)
            .find(|l| l.starts_with("error:") || l.starts_with("fatal:"))
            .or_else(|| self.stderr.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.starts_with("hint:")))
            .unwrap_or("sin detalle");
        mask_credentials(line)
    }
}

/// Una URL como `https://usuario:clave@host/repo` puede aparecer en los
/// mensajes de git: se oculta la parte de usuario y clave.
pub(crate) fn mask_credentials(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(tail.len());
        let authority = &tail[..end];
        match authority.rfind('@') {
            Some(at) => {
                out.push_str("****");
                out.push_str(&authority[at..]);
            }
            None => out.push_str(authority),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Ejecuta `git <args>` sin shell y devuelve su salida aunque falle.
/// `Err` solo si no se pudo ejecutar o si se acabó el tiempo; en ese caso
/// mata a git y a todos sus hijos (ssh, ventana de credenciales, hooks).
pub(crate) async fn exec(git: &Path, dir: &Path, args: &[&str], timeout: Duration) -> Result<GitOutput, String> {
    let mut cmd = tokio::process::Command::new(git);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Mensajes en inglés, siempre iguales (no dependen del idioma del sistema).
        .env("LC_ALL", "C")
        // Si faltan credenciales, que falle en vez de esperar una respuesta.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        // Los hooks del repositorio no tienen por qué ver el token de SonarQube.
        .env_remove("SONAR_TOKEN");
    // ssh nunca pregunta (passphrase, host desconocido); sigue usando ssh-agent
    // y el llavero. Si el usuario ya configuró su propio comando, se respeta
    // (`GIT_SSH`, p. ej. plink de PuTTY en Windows, perdería contra `GIT_SSH_COMMAND`).
    if std::env::var_os("GIT_SSH_COMMAND").is_none()
        && std::env::var_os("GIT_SSH").is_none()
        && !has_ssh_command(git, dir).await
    {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }

    let mut group = cmd.group();
    group.kill_on_drop(true);
    #[cfg(windows)]
    group.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let label = format!("git {}", args.first().copied().unwrap_or_default());
    let mut child = group.spawn().map_err(|e| format!("No se pudo ejecutar «{label}»: {e}"))?;
    let mut stdout_pipe = child.inner().stdout.take();
    let mut stderr_pipe = child.inner().stderr.take();
    let read_out = async {
        let mut buf = Vec::new();
        if let Some(p) = stdout_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf).await;
        }
        buf
    };
    let read_err = async {
        let mut buf = Vec::new();
        if let Some(p) = stderr_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf).await;
        }
        buf
    };

    let finished = tokio::time::timeout(timeout, async {
        let (out, err) = tokio::join!(read_out, read_err);
        (child.wait().await, out, err)
    })
    .await;
    let (status, stdout, stderr) = match finished {
        Ok(r) => r,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(format!("«{label}» tardó demasiado ({} s).", timeout.as_secs()));
        }
    };
    let status = status.map_err(|e| format!("Error esperando a «{label}»: {e}"))?;
    Ok(GitOutput {
        code: status.code(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

/// ¿El repositorio (o la configuración global) define `core.sshCommand`?
async fn has_ssh_command(git: &Path, dir: &Path) -> bool {
    let mut cmd = tokio::process::Command::new(git);
    cmd.args(["config", "--get", "core.sshCommand"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    matches!(
        tokio::time::timeout(Duration::from_secs(10), cmd.status()).await,
        Ok(Ok(s)) if s.success()
    )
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
    fn detecta_submodulo() {
        assert!(is_submodule(Path::new("/repo/.git/modules/libs/x")));
        assert!(!is_submodule(Path::new("/repo/.git")));
        assert!(!is_submodule(Path::new("/repo/.git/worktrees/wt")));
    }

    #[tokio::test]
    async fn actualiza_a_main_y_respeta_cambios_sin_confirmar() {
        let Some(git_bin) = paths::which("git") else { return };
        let base = std::env::temp_dir().join(format!("sonar-local-gitupd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Remoto con un commit en main, y dos clones.
        git(&base, &["init", "--bare", "-b", "main", "origin.git"]);
        git(&base, &["clone", "origin.git", "otro"]);
        let otro = base.join("otro");
        std::fs::write(otro.join("a.txt"), "1").unwrap();
        git(&otro, &["add", "."]);
        git(&otro, &["commit", "-m", "uno"]);
        git(&otro, &["push", "origin", "main"]);
        git(&base, &["clone", "origin.git", "yo"]);
        let yo = base.join("yo");
        git(&yo, &["switch", "-c", "feature/x"]);

        // Llega un commit nuevo a main en el remoto.
        std::fs::write(otro.join("a.txt"), "2").unwrap();
        git(&otro, &["commit", "-am", "dos"]);
        git(&otro, &["push", "origin", "main"]);

        assert_eq!(update_repo(&git_bin, &yo).await, Ok("Actualizado.".to_string()));
        assert_eq!(paths::git_branch(&yo).as_deref(), Some("main"));
        assert_eq!(std::fs::read_to_string(yo.join("a.txt")).unwrap(), "2");
        assert_eq!(update_repo(&git_bin, &yo).await, Ok("Ya estaba al día.".to_string()));

        // main local con un commit que no está en origin: no se cambia de rama.
        git(&yo, &["switch", "main"]);
        std::fs::write(yo.join("b.txt"), "solo local").unwrap();
        git(&yo, &["add", "."]);
        git(&yo, &["commit", "-m", "local"]);
        git(&yo, &["switch", "-c", "feature/z", "HEAD~1"]);
        assert!(update_repo(&git_bin, &yo).await.unwrap_err().contains("commits que no están en origin"));
        assert_eq!(paths::git_branch(&yo).as_deref(), Some("feature/z"));

        // Commit suelto (sin rama): no se toca.
        git(&yo, &["switch", "--detach", "HEAD"]);
        assert!(update_repo(&git_bin, &yo).await.unwrap_err().contains("commit suelto"));

        // Con cambios sin confirmar no se toca nada.
        git(&yo, &["switch", "-c", "feature/y"]);
        std::fs::write(yo.join("a.txt"), "cambio").unwrap();
        assert!(update_repo(&git_bin, &yo).await.unwrap_err().contains("cambios sin confirmar"));
        assert_eq!(paths::git_branch(&yo).as_deref(), Some("feature/y"));

        std::fs::remove_dir_all(&base).unwrap();
    }
}
