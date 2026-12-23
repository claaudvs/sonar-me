//! Registro de proyectos: detectar el tipo de una carpeta, agregar, quitar
//! y sugerir proyectos del workspace.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::paths;
use crate::scanner::{LastScan, Scanner};
use crate::state::AppState;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    Dotnet,
    Js,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    Frontend,
    Bff,
    #[default]
    Business,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    /// Clave del proyecto en SonarQube.
    pub key: String,
    pub path: PathBuf,
    pub kind: ProjectKind,
    /// Solo .NET: archivo `.sln`/`.slnx` a compilar. `None` = compilar el `.csproj`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solution: Option<String>,
    /// Solo JS/TS: carpeta de código (`src` o `.`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<String>,
    // Campos agregados en hitos futuros deben llevar `#[serde(default)]`
    // para que los proyectos ya guardados se sigan leyendo.
    #[serde(default)]
    pub layer: Layer,
    /// Fecha y resultado del último escaneo hecho desde la app (respaldo
    /// si SonarQube no responde).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scan: Option<LastScan>,
    /// Rama git actual de la carpeta. Se calcula en `list_projects`; en el
    /// estado guardado siempre es `None`, así que nunca se escribe a disco.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// Lo que se detecta al inspeccionar una carpeta (valores sugeridos).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    pub path: PathBuf,
    /// Nombre de la carpeta.
    pub folder: String,
    pub kind: ProjectKind,
    /// Soluciones encontradas, en orden alfabético.
    pub solutions: Vec<String>,
    pub solution: Option<String>,
    pub sources: Option<String>,
    pub name: String,
    pub key: String,
    pub layer: Layer,
}

/// Datos que envía la interfaz para agregar un proyecto.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProject {
    pub path: String,
    pub name: String,
    pub key: String,
    pub solution: Option<String>,
    pub layer: Layer,
}

// ---------------------------------------------------------------- detección

/// Convierte lo que escribió o pegó el usuario en una ruta absoluta.
/// Acepta comillas alrededor (Windows "Copiar como ruta") y `~`.
pub(crate) fn normalize_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return Err("Escribe o elige la carpeta del proyecto.".into());
    }
    let path = paths::expand_home(trimmed);
    if !path.is_absolute() {
        return Err("La ruta debe ser completa (absoluta).".into());
    }
    // `components()` quita separadores repetidos o al final.
    Ok(path.components().collect())
}

/// Tipo de proyecto y soluciones encontradas (orden alfabético, sin importar mayúsculas).
fn detect(dir: &Path) -> Option<(ProjectKind, Vec<String>)> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut solutions = Vec::new();
    let mut has_csproj = false;
    let mut has_package_json = false;

    for entry in entries.flatten() {
        // `metadata` sigue symlinks (un package.json enlazado cuenta).
        if !std::fs::metadata(entry.path()).map(|m| m.is_file()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        if lower.ends_with(".sln") || lower.ends_with(".slnx") {
            solutions.push(name);
        } else if lower.ends_with(".csproj") {
            has_csproj = true;
        } else if lower == "package.json" {
            has_package_json = true;
        }
    }
    solutions.sort_by_key(|s| s.to_lowercase());

    if !solutions.is_empty() || has_csproj {
        Some((ProjectKind::Dotnet, solutions))
    } else if has_package_json {
        Some((ProjectKind::Js, Vec::new()))
    } else {
        None
    }
}

/// "customer-offer_api" → "CustomerOfferApi".
fn pretty_name(folder: &str) -> String {
    let name: String = folder
        .split(|c: char| c == '-' || c == '_' || c == '.' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect();
    if name.is_empty() { folder.to_string() } else { name }
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')
}

/// Clave por defecto: el nombre de la carpeta con los caracteres no válidos cambiados por `-`.
fn default_key(folder: &str) -> String {
    folder
        .chars()
        .map(|c| if is_key_char(c) { c } else { '-' })
        .collect()
}

/// Reglas de SonarQube para la clave de proyecto.
fn validate_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("La clave no puede estar vacía.".into());
    }
    if key.len() > 400 {
        return Err("La clave puede tener como máximo 400 caracteres.".into());
    }
    if !key.chars().all(is_key_char) {
        return Err("La clave solo puede tener letras, números y los signos - _ . :".into());
    }
    if key.chars().all(|c| c.is_ascii_digit()) {
        return Err("La clave debe tener al menos una letra.".into());
    }
    Ok(())
}

fn guess_layer(folder: &str, kind: ProjectKind) -> Layer {
    let f = folder.to_lowercase();
    if f.contains("bff") {
        Layer::Bff
    } else if kind == ProjectKind::Js || f.contains("front") || f.contains("web") {
        Layer::Frontend
    } else {
        Layer::Business
    }
}

/// Lee el disco: llamar fuera del hilo async (ver `inspect_async`).
fn inspect(path: PathBuf) -> Result<FolderInfo, String> {
    if !path.is_dir() {
        return Err(format!("No existe la carpeta {}", path.display()));
    }
    let path = paths::canonical(&path);
    let folder = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or("Elige una carpeta de proyecto, no la raíz del disco.")?;
    let (kind, solutions) = detect(&path)
        .ok_or("No se encontró .sln, .slnx, .csproj ni package.json en esa carpeta.")?;

    let sources = match kind {
        ProjectKind::Js => Some(if path.join("src").is_dir() { "src" } else { "." }.to_string()),
        ProjectKind::Dotnet => None,
    };

    Ok(FolderInfo {
        solution: solutions.first().cloned(),
        name: pretty_name(&folder),
        key: default_key(&folder),
        layer: guess_layer(&folder, kind),
        path,
        folder,
        kind,
        solutions,
        sources,
    })
}

/// `inspect` en un hilo aparte: una ruta de red lenta no bloquea la app.
async fn inspect_async(path: PathBuf) -> Result<FolderInfo, String> {
    tauri::async_runtime::spawn_blocking(move || inspect(path))
        .await
        .map_err(|e| format!("No se pudo leer la carpeta: {e}"))?
}

fn new_id(existing: &[Project]) -> String {
    let mut n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    loop {
        let id = format!("p{n:x}");
        if !existing.iter().any(|p| p.id == id) {
            return id;
        }
        n += 1;
    }
}

// ---------------------------------------------------------------- comandos

#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> Result<Vec<Project>, String> {
    let mut projects = state.projects.lock().await.clone();
    // Leer la rama es leer archivos: se hace fuera del hilo async.
    tauri::async_runtime::spawn_blocking(move || {
        for p in &mut projects {
            p.branch = paths::git_branch(&p.path);
        }
        projects
    })
    .await
    .map_err(|e| format!("No se pudo leer la lista de proyectos: {e}"))
}

#[tauri::command]
pub async fn inspect_folder(state: State<'_, AppState>, path: String) -> Result<FolderInfo, String> {
    let info = inspect_async(normalize_path(&path)?).await?;
    if state.projects.lock().await.iter().any(|p| paths::same_path(&p.path, &info.path)) {
        return Err("Ese proyecto ya está en la lista.".into());
    }
    Ok(info)
}

#[tauri::command]
pub async fn add_project(
    state: State<'_, AppState>,
    project: NewProject,
) -> Result<Project, String> {
    // Se vuelve a inspeccionar en Rust: no confiamos en el tipo que diga la interfaz.
    let info = inspect_async(normalize_path(&project.path)?).await?;

    let name = project.name.trim().to_string();
    if name.is_empty() {
        return Err("El nombre no puede estar vacío.".into());
    }
    // Saltos de línea o comillas rompen los argumentos del escáner en Windows.
    if name.chars().any(|c| c.is_control() || c == '"') {
        return Err("El nombre no puede tener comillas dobles ni saltos de línea.".into());
    }
    let key = project.key.trim().to_string();
    validate_key(&key)?;

    let solution = match info.kind {
        ProjectKind::Js => None,
        ProjectKind::Dotnet => match project.solution {
            Some(s) if info.solutions.contains(&s) => Some(s),
            Some(s) => return Err(format!("No se encontró la solución {s} en la carpeta.")),
            None => info.solution.clone(),
        },
    };

    let mut projects = state.projects.lock().await;
    if projects.iter().any(|p| paths::same_path(&p.path, &info.path)) {
        return Err("Ese proyecto ya está en la lista.".into());
    }
    if projects.iter().any(|p| p.key == key) {
        return Err(format!("Ya hay un proyecto con la clave {key}."));
    }

    let new = Project {
        id: new_id(&projects),
        name,
        key,
        path: info.path,
        kind: info.kind,
        solution,
        sources: info.sources,
        layer: project.layer,
        last_scan: None,
        branch: None,
    };
    projects.push(new.clone());
    if let Err(e) = state.save_projects(&projects) {
        projects.pop();
        return Err(e);
    }
    Ok(new)
}

#[tauri::command]
pub async fn remove_project(
    state: State<'_, AppState>,
    scanner: State<'_, Scanner>,
    id: String,
) -> Result<(), String> {
    // Primero el candado de proyectos y luego la cola (mismo orden que `scan_project`).
    let mut projects = state.projects.lock().await;
    if scanner.is_active(&id) {
        return Err("Cancela el escaneo antes de quitar el proyecto.".into());
    }
    let Some(index) = projects.iter().position(|p| p.id == id) else {
        return Ok(());
    };
    let removed = projects.remove(index);
    if let Err(e) = state.save_projects(&projects) {
        projects.insert(index, removed);
        return Err(e);
    }
    scanner.forget(&id);
    Ok(())
}

/// Subcarpetas del workspace con un proyecto que todavía no está agregado.
#[tauri::command]
pub async fn suggest_projects(state: State<'_, AppState>) -> Result<Vec<FolderInfo>, String> {
    let workspace = state.settings.lock().await.workspace.clone();
    if workspace.is_empty() {
        return Ok(Vec::new());
    }
    let known: Vec<PathBuf> = state.projects.lock().await.iter().map(|p| p.path.clone()).collect();
    let Ok(workspace) = normalize_path(&workspace) else {
        return Ok(Vec::new());
    };

    // Leer muchas carpetas es trabajo de disco: se hace fuera del hilo async.
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(entries) = std::fs::read_dir(&workspace) else {
            return Vec::new();
        };
        let mut found: Vec<FolderInfo> = entries
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            // `metadata` sigue symlinks y junctions.
            .filter(|e| std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false))
            .filter_map(|e| inspect(e.path()).ok())
            .filter(|info| !known.iter().any(|k| paths::same_path(k, &info.path)))
            .collect();
        found.sort_by_key(|f| f.folder.to_lowercase());
        found
    })
    .await
    .map_err(|e| format!("No se pudo leer el workspace: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombre_legible() {
        assert_eq!(pretty_name("customer-offer_api"), "CustomerOfferApi");
        assert_eq!(pretty_name("web.client v2"), "WebClientV2");
        assert_eq!(pretty_name("---"), "---");
    }

    #[test]
    fn clave_por_defecto_y_validacion() {
        assert_eq!(default_key("mi proyecto (copia)"), "mi-proyecto--copia-");
        assert!(validate_key("app-1.core:api_x").is_ok());
        assert!(validate_key("").is_err());
        assert!(validate_key("12345").is_err());
        assert!(validate_key("con espacio").is_err());
    }

    #[test]
    fn capa_sugerida() {
        assert_eq!(guess_layer("orders-bff", ProjectKind::Dotnet), Layer::Bff);
        assert_eq!(guess_layer("orders-web", ProjectKind::Dotnet), Layer::Frontend);
        assert_eq!(guess_layer("portal", ProjectKind::Js), Layer::Frontend);
        assert_eq!(guess_layer("orders-api", ProjectKind::Dotnet), Layer::Business);
    }

    #[test]
    fn ruta_con_comillas_y_separador_final() {
        let base = std::env::temp_dir();
        let raw = format!("  \"{}{}\"  ", base.display(), std::path::MAIN_SEPARATOR);
        let normalized = normalize_path(&raw).unwrap();
        assert_eq!(normalized, base.components().collect::<PathBuf>());
        assert!(normalize_path("relativa/carpeta").is_err());
        assert!(normalize_path("   ").is_err());
    }

    #[test]
    fn misma_carpeta() {
        let a = Path::new("/Users/Ana/Repos/Api");
        let b = Path::new("/users/ana/repos/api");
        assert_eq!(paths::same_path(a, b), cfg!(any(windows, target_os = "macos")));
        assert!(paths::same_path(a, a));
    }

    #[test]
    fn detecta_tipo_y_soluciones() {
        let dir = std::env::temp_dir().join(format!("sonar-local-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();

        std::fs::write(dir.join("package.json"), "{}").unwrap();
        let info = inspect(dir.clone()).unwrap();
        assert_eq!(info.kind, ProjectKind::Js);
        assert_eq!(info.sources.as_deref(), Some("src"));

        // .NET gana sobre package.json; soluciones en orden alfabético.
        std::fs::write(dir.join("Zeta.sln"), "").unwrap();
        std::fs::write(dir.join("alpha.slnx"), "").unwrap();
        let info = inspect(dir.clone()).unwrap();
        assert_eq!(info.kind, ProjectKind::Dotnet);
        assert_eq!(info.solutions, vec!["alpha.slnx", "Zeta.sln"]);
        assert_eq!(info.solution.as_deref(), Some("alpha.slnx"));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
