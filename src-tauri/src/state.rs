//! Estado de la app en memoria y su persistencia en el plugin `store`.
//!
//! Rust es la fuente de verdad: al iniciar se carga todo del archivo
//! `sonar-local.json` y cada cambio se guarda de inmediato.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Wry};
use tauri_plugin_store::{Store, StoreBuilder};
use tokio::sync::Mutex;

use crate::git_tab::Repo;
use crate::projects::Project;
use crate::settings::Settings;

const STORE_FILE: &str = "sonar-local.json";
const KEY_SETTINGS: &str = "settings";
const KEY_PROJECTS: &str = "projects";
/// Proyectos guardados que no se pudieron leer. Se apartan aquí en vez de perderlos.
const KEY_DISCARDED: &str = "projectsDescartados";
/// Repositorios de la pestaña Git (lista aparte de los proyectos de Sonar).
const KEY_REPOS: &str = "gitRepos";
const KEY_REPOS_DISCARDED: &str = "gitReposDescartados";

pub struct AppState {
    store: Arc<Store<Wry>>,
    pub settings: Mutex<Settings>,
    pub projects: Mutex<Vec<Project>>,
    pub repos: Mutex<Vec<Repo>>,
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
        let projects = load_list::<Project>(&store, KEY_PROJECTS, KEY_DISCARDED);
        let repos = load_list::<Repo>(&store, KEY_REPOS, KEY_REPOS_DISCARDED);

        Ok(Self {
            store,
            settings: Mutex::new(settings),
            projects: Mutex::new(projects),
            repos: Mutex::new(repos),
        })
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), String> {
        self.persist(KEY_SETTINGS, settings)
    }

    pub fn save_projects(&self, projects: &[Project]) -> Result<(), String> {
        self.persist(KEY_PROJECTS, projects)
    }

    pub fn save_repos(&self, repos: &[Repo]) -> Result<(), String> {
        self.persist(KEY_REPOS, repos)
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

/// Lee una lista elemento por elemento: si alguno está dañado, se aparta en
/// `discarded_key` y se conservan los demás (en vez de perder toda la lista).
fn load_list<T: DeserializeOwned + Serialize>(store: &Store<Wry>, key: &str, discarded_key: &str) -> Vec<T> {
    let Some(Value::Array(items)) = store.get(key) else {
        return Vec::new();
    };

    let mut list = Vec::new();
    let mut discarded = Vec::new();
    for item in items {
        match serde_json::from_value::<T>(item.clone()) {
            Ok(p) => list.push(p),
            Err(_) => discarded.push(item),
        }
    }

    if !discarded.is_empty() {
        let mut all = match store.get(discarded_key) {
            Some(Value::Array(prev)) => prev,
            _ => Vec::new(),
        };
        all.extend(discarded);
        store.set(discarded_key, Value::Array(all));
        if let Ok(json) = serde_json::to_value(&list) {
            store.set(key, json);
        }
        let _ = store.save();
    }
    list
}
