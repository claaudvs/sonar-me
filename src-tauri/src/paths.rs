//! Detección de rutas: PATH del sistema, token, Java y escáneres.

/// En macOS, copia el PATH de la shell del usuario y agrega las carpetas
/// donde suelen estar `dotnet`, `dotnet-sonarscanner` y `sonar-scanner`.
/// En Windows y Linux no hace nada.
#[cfg(target_os = "macos")]
pub fn fix_path() {
    use std::path::PathBuf;

    // Además del PATH, trae de la shell las variables que usan los escáneres:
    // el token de respaldo, Java y DOTNET_ROOT (dotnet de Homebrew).
    let _ = fix_path_env::fix_vars(&["PATH", "SONAR_TOKEN", "JAVA_HOME", "DOTNET_ROOT"]);

    let mut entries: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();

    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        extra.push(PathBuf::from(home).join(".dotnet").join("tools"));
    }
    extra.push(PathBuf::from("/usr/local/share/dotnet"));
    extra.push(PathBuf::from("/opt/homebrew/bin"));
    extra.push(PathBuf::from("/usr/local/bin"));

    for dir in extra {
        if !entries.contains(&dir) {
            entries.push(dir);
        }
    }

    if let Ok(joined) = std::env::join_paths(entries) {
        // SAFETY: se llama al inicio de `run()`, antes de crear hilos.
        unsafe { std::env::set_var("PATH", joined) };
    }
}

#[cfg(not(target_os = "macos"))]
pub fn fix_path() {}

/// Carpeta personal del usuario (`~`).
/// Requiere Rust ≥ 1.85: antes, en Windows podía leer `HOME` de Git Bash.
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::home_dir()
}

/// Expande `~` al inicio de una ruta (`~/x`; en Windows también `~\x`).
pub fn expand_home(raw: &str) -> std::path::PathBuf {
    if raw == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    }
    #[cfg(windows)]
    let rest = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"));
    #[cfg(not(windows))]
    let rest = raw.strip_prefix("~/");
    if let Some(rest) = rest {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    std::path::PathBuf::from(raw)
}

/// Ruta real de una carpeta que existe: resuelve `..`, symlinks y, en
/// Windows, devuelve `C:\x` en vez de `\\?\C:\x` (gracias a `dunce`).
pub fn canonical(path: &std::path::Path) -> std::path::PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.components().collect())
}

/// ¿Son la misma carpeta? En Windows y macOS los discos normales no
/// distinguen mayúsculas, así que se comparan sin distinguirlas.
pub fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

// ---------------------------------------------------------------- programas

/// Nombres con los que puede aparecer un programa en disco.
/// En Windows: `x.exe`, `x.bat`, `x.cmd`; en macOS/Linux: `x`.
fn exe_names(name: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.bat"), format!("{name}.cmd")]
    } else {
        vec![name.to_string()]
    }
}

/// Busca un programa en una carpeta concreta.
fn program_in(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    exe_names(name)
        .into_iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
}

/// Ruta completa de un programa: busca en el PATH y, por si acaso, en
/// `~/.dotnet/tools` (donde se instalan las herramientas globales de .NET).
pub fn which(name: &str) -> Option<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = home_dir() {
        dirs.push(home.join(".dotnet").join("tools"));
    }
    dirs.iter()
        .filter(|d| !d.as_os_str().is_empty())
        .find_map(|d| program_in(d, name))
}

/// Ruta de `git`, si se puede usar.
/// En macOS sin las Command Line Tools, `/usr/bin/git` existe pero al
/// ejecutarlo abre el diálogo de instalación: en ese caso cuenta como ausente
/// (`xcode-select -p` lo comprueba sin abrir nada).
pub fn find_git() -> Option<std::path::PathBuf> {
    let git = which("git")?;
    #[cfg(target_os = "macos")]
    if git == std::path::Path::new("/usr/bin/git") {
        let clt_ok = std::process::Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !clt_ok {
            return None;
        }
    }
    Some(git)
}

// ---------------------------------------------------------------- token

/// Lee el token de SonarQube: primero el archivo configurado, luego `SONAR_TOKEN`.
/// Nunca se manda al frontend.
pub fn read_token(token_file: &str) -> Option<String> {
    let from_file = std::fs::read_to_string(expand_home(token_file))
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    from_file.or_else(|| {
        std::env::var("SONAR_TOKEN")
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    })
}

// ---------------------------------------------------------------- Java

/// `bin/java` (o `bin\java.exe` en Windows) dentro de un JAVA_HOME.
pub fn java_exe(java_home: &std::path::Path) -> std::path::PathBuf {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    java_home.join("bin").join(exe)
}

fn valid_java_home(path: &std::path::Path) -> bool {
    java_exe(path).is_file()
}

/// Números dentro de un nombre: "jdk-21.0.12.1+1-jre" → [21, 0, 12, 1, 1].
/// Sirve para ordenar versiones (17.0.9 < 17.0.10, cosa que el orden de texto no hace).
fn version_key(name: &str) -> Vec<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}

/// Subcarpetas de una carpeta (sin fallar si no existe).
fn subdirs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

/// Java que descargó el escáner en `~/.sonar/cache/*/*_extracted/*`
/// (en macOS dentro de `Contents/Home`). Devuelve el de versión más nueva.
fn java_in_sonar_cache() -> Option<std::path::PathBuf> {
    let cache = home_dir()?.join(".sonar").join("cache");
    let mut found: Vec<(Vec<u64>, std::path::PathBuf)> = Vec::new();
    for hash_dir in subdirs(&cache) {
        for extracted in subdirs(&hash_dir) {
            let is_extracted = extracted
                .file_name()
                .map(|n| n.to_string_lossy().ends_with("_extracted"))
                .unwrap_or(false);
            if !is_extracted {
                continue;
            }
            for jdk in subdirs(&extracted) {
                let key = version_key(&jdk.file_name().unwrap_or_default().to_string_lossy());
                #[cfg(target_os = "macos")]
                let home = jdk.join("Contents").join("Home");
                #[cfg(not(target_os = "macos"))]
                let home = jdk;
                if valid_java_home(&home) {
                    found.push((key, home));
                }
            }
        }
    }
    found.sort();
    found.pop().map(|(_, home)| home)
}

/// Java para los escáneres: `javaHome` de la configuración, luego la caché
/// de `~/.sonar`, luego la variable `JAVA_HOME`.
pub fn find_java_home(configured: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(raw) = configured {
        let home = expand_home(raw);
        if valid_java_home(&home) {
            return Some(home);
        }
    }
    if let Some(home) = java_in_sonar_cache() {
        return Some(home);
    }
    std::env::var_os("JAVA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|h| valid_java_home(h))
}

// ---------------------------------------------------------------- sonar-scanner (JS)

/// Ruta completa de `sonar-scanner` (`sonar-scanner.bat` en Windows):
/// `scannerBin` de la configuración, luego `~/tools/sonar-scanner-*/bin`
/// (el más nuevo), luego el PATH.
pub fn find_sonar_scanner(configured: Option<&str>) -> Option<std::path::PathBuf> {
    let name = "sonar-scanner";
    if let Some(raw) = configured {
        let path = expand_home(raw);
        // Se acepta la carpeta `bin` o el archivo del programa.
        if path.is_file() {
            return Some(path);
        }
        if let Some(found) = program_in(&path, name) {
            return Some(found);
        }
    }
    if let Some(home) = home_dir() {
        let mut found: Vec<(Vec<u64>, std::path::PathBuf)> = subdirs(&home.join("tools"))
            .into_iter()
            .filter(|d| {
                d.file_name()
                    .map(|n| n.to_string_lossy().starts_with("sonar-scanner-"))
                    .unwrap_or(false)
            })
            .filter_map(|d| {
                let key = version_key(&d.file_name()?.to_string_lossy());
                program_in(&d.join("bin"), name).map(|p| (key, p))
            })
            .collect();
        found.sort();
        if let Some((_, p)) = found.pop() {
            return Some(p);
        }
    }
    which(name)
}

// ---------------------------------------------------------------- git

/// Rama git actual de una carpeta, leyendo `.git/HEAD` (sin ejecutar `git`).
/// Busca el repositorio en la carpeta y en sus carpetas padre, porque el
/// proyecto puede estar dentro de un repositorio más grande.
/// Con HEAD "suelto" (detached) devuelve los primeros 7 caracteres del commit.
pub fn git_branch(dir: &std::path::Path) -> Option<String> {
    let (_, git_dir) = git_repo(dir)?;
    parse_head(&std::fs::read_to_string(git_dir.join("HEAD")).ok()?)
}

/// Repositorio git que contiene una carpeta: `(raíz del repositorio, carpeta git)`.
pub fn git_repo(dir: &std::path::Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    dir.ancestors().find_map(|d| {
        let dot_git = d.join(".git");
        if dot_git.is_dir() {
            return Some((d.to_path_buf(), dot_git));
        }
        // Worktrees y submódulos: `.git` es un archivo "gitdir: <ruta>".
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim();
        Some((d.to_path_buf(), d.join(target)))
    })
}

fn parse_head(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref:") {
        let reference = reference.trim();
        return Some(reference.strip_prefix("refs/heads/").unwrap_or(reference).to_string());
    }
    let sha: String = head.chars().take(7).collect();
    (sha.len() == 7 && sha.chars().all(|c| c.is_ascii_hexdigit())).then_some(sha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rama_desde_head() {
        assert_eq!(parse_head("ref: refs/heads/candidate/RC.1.2.0\n").as_deref(), Some("candidate/RC.1.2.0"));
        assert_eq!(parse_head("3f2a9c1d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39").as_deref(), Some("3f2a9c1"));
        assert_eq!(parse_head("basura"), None);
    }

    #[test]
    fn rama_en_carpeta_hija_y_worktree() {
        let base = std::env::temp_dir().join(format!("sonar-local-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("repo/.git")).unwrap();
        std::fs::create_dir_all(base.join("repo/apps/web")).unwrap();
        std::fs::write(base.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(git_branch(&base.join("repo/apps/web")).as_deref(), Some("main"));

        std::fs::create_dir_all(base.join("repo/.git/worktrees/wt")).unwrap();
        std::fs::write(base.join("repo/.git/worktrees/wt/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        std::fs::create_dir_all(base.join("wt")).unwrap();
        std::fs::write(base.join("wt/.git"), "gitdir: ../repo/.git/worktrees/wt\n").unwrap();
        assert_eq!(git_branch(&base.join("wt")).as_deref(), Some("feature/x"));

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn orden_de_versiones() {
        assert!(version_key("jdk-17.0.10+7-jre") > version_key("jdk-17.0.9+9-jre"));
        assert!(version_key("jdk-21.0.1+1-jre") > version_key("jdk-17.0.10+7-jre"));
        assert!(version_key("sonar-scanner-8.3.0.16463-macosx-x64") > version_key("sonar-scanner-6.2.1.4610-macosx-x64"));
    }
}
