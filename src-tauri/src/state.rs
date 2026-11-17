//! Estado de la app en memoria y su persistencia en el plugin `store`.
//!
//! Rust es la fuente de verdad: al iniciar se carga todo del archivo
//! `sonar-local.json` y cada cambio se guarda de inmediato.

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Wry};
use tauri_plugin_store::{Store, StoreBuilder};
use tokio::sync::Mutex;

use crate::projects::Project;
use crate::settings::Settings;

const STORE_FILE: &str = "sonar-local.json";
const KEY_SETTINGS: &str = "settings";
const KEY_PROJECTS: &str = "projects";
/// Proyectos guardados que no se pudieron leer. Se apartan aquí en vez de perderlos.
const KEY_DISCARDED: &str = "projectsDescartados";

pub struct AppState {
    store: Arc<Store<Wry>>,
    pub settings: Mutex<Settings>,
    pub projects: Mutex<Vec<Project>>,
}

impl AppState {
    pub fn load(app: &AppHandle) -> Result<Self, String> {
        // Sin autoguardado: solo se escribe a disco cuando un comando lo pide,
        // así un guardado fallido no termina en disco más tarde.
        let store = StoreBuilder::new(app, STORE_FILE)
            .disable_auto_save()
            .build()
            .map_err(|e| format!("No se pudo abrir el archivo de datos: {e}"))?;

        let settings = store
            .get(KEY_SETTINGS)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let projects = load_projects(&store);

        Ok(Self {
            store,
            settings: Mutex::new(settings),
            projects: Mutex::new(projects),
        })
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), String> {
        self.persist(KEY_SETTINGS, settings)
    }

    pub fn save_projects(&self, projects: &[Project]) -> Result<(), String> {
        self.persist(KEY_PROJECTS, projects)
    }

    /// Guarda una clave. Si escribir a disco falla, deja el store como estaba.
    fn persist<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<(), String> {
        let json = serde_json::to_value(value).map_err(|e| format!("No se pudo preparar los datos: {e}"))?;
        let previous = self.store.get(key);
        self.store.set(key, json);
        if let Err(e) = self.store.save() {
            match previous {
                Some(old) => self.store.set(key, old),
                None => {
                    self.store.delete(key);
                }
            }
            return Err(format!("No se pudo guardar en disco: {e}"));
        }
        Ok(())
    }
}

/// Lee los proyectos uno por uno: si alguno está dañado, se aparta y se
/// conservan los demás (en vez de perder toda la lista).
fn load_projects(store: &Store<Wry>) -> Vec<Project> {
    let Some(Value::Array(items)) = store.get(KEY_PROJECTS) else {
        return Vec::new();
    };

    let mut projects = Vec::new();
    let mut discarded = Vec::new();
    for item in items {
        match serde_json::from_value::<Project>(item.clone()) {
            Ok(p) => projects.push(p),
            Err(_) => discarded.push(item),
        }
    }

    if !discarded.is_empty() {
        let mut all = match store.get(KEY_DISCARDED) {
            Some(Value::Array(prev)) => prev,
            _ => Vec::new(),
        };
        all.extend(discarded);
        store.set(KEY_DISCARDED, Value::Array(all));
        if let Ok(json) = serde_json::to_value(&projects) {
            store.set(KEY_PROJECTS, json);
        }
        let _ = store.save();
    }
    projects
}
