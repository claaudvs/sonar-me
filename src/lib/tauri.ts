// Única puerta de entrada a Tauri desde React.
// Los `invoke` a los comandos de Rust y los `listen` a sus eventos van aquí.
// Los tipos deben coincidir con los de Rust (ver CLAUDE.md).

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

export type ScanState = "queued" | "running" | "ok" | "error" | "cancelled";

/** Payload del evento `scan://status`. `step` empieza en 1. */
export interface ScanStatus {
  id: string;
  state: ScanState;
  step: number;
  totalSteps: number;
  label: string;
}

/** Payload del evento `scan://log` (línea ya enmascarada). `n` = número de línea en el log. */
export interface ScanLogLine {
  id: string;
  n: number;
  line: string;
}

/** Respuesta de `scan_log`: líneas guardadas y el número de la próxima. */
export interface ScanLogSnapshot {
  lines: string[];
  next: number;
}

/** Resultado del último escaneo hecho desde la app (`at` en ms). */
export interface LastScan {
  at: number;
  state: ScanState;
}

export interface ToolCheck {
  name: string;
  ok: boolean;
  detail: string;
  help: string;
  /** `false` = no impide escanear. */
  required: boolean;
}

export type Gate = "pass" | "fail" | "none";

/** Lo que la lista necesita de cada proyecto. */
export interface ProjectView {
  id: string;
  name: string;
  gate: Gate;
  /** Fecha ISO del último análisis, o null si nunca se escaneó. */
  lastScan: string | null;
  /** Rama git actual, o null si la carpeta no está en un repositorio. */
  branch: string | null;
}

// ---------------------------------------------------------------- Rust ↔ React


export type ProjectKind = "dotnet" | "js";
export type Layer = "frontend" | "bff" | "business";

export interface Project {
  id: string;
  name: string;
  key: string;
  path: string;
  kind: ProjectKind;
  solution?: string;
  sources?: string;
  layer: Layer;
  lastScan?: LastScan;
  /** Rama git actual de la carpeta (la calcula Rust al listar). */
  branch?: string;
}

/** Lo que Rust detecta en una carpeta (valores sugeridos). */
export interface FolderInfo {
  path: string;
  folder: string;
  kind: ProjectKind;
  solutions: string[];
  solution: string | null;
  sources: string | null;
  name: string;
  key: string;
  layer: Layer;
}

export interface NewProject {
  path: string;
  name: string;
  key: string;
  solution: string | null;
  layer: Layer;
}

export interface Settings {
  workspace: string;
  sonarUrl: string;
  tokenFile: string;
  javaHome?: string;
  scannerBin?: string;
}

/** Los errores de Rust llegan como string; esto los deja listos para mostrar. */
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : "Ocurrió un error inesperado.";
}

export const listProjects = () => invoke<Project[]>("list_projects");
export const inspectFolder = (path: string) => invoke<FolderInfo>("inspect_folder", { path });
export const addProject = (project: NewProject) => invoke<Project>("add_project", { project });
export const removeProject = (id: string) => invoke<void>("remove_project", { id });
export const suggestProjects = () => invoke<FolderInfo[]>("suggest_projects");
export const getSettings = () => invoke<Settings>("get_settings");
export const saveSettings = (settings: Settings) => invoke<Settings>("save_settings", { settings });
export const checkTools = () => invoke<ToolCheck[]>("check_tools");
export const scanProject = (id: string) => invoke<void>("scan_project", { id });
export const scanAll = () => invoke<void>("scan_all");

/** Resultado de "Actualizar a main" para un proyecto. */
export interface GitResult {
  id: string;
  name: string;
  ok: boolean;
  message: string;
}
/** `git fetch origin`, `git switch main`, `git pull origin main` en todos los proyectos. */
export const gitUpdateAll = () => invoke<GitResult[]>("git_update_all");
export const cancelScan = (id: string) => invoke<void>("cancel_scan", { id });
export const scanLog = (id: string) => invoke<ScanLogSnapshot>("scan_log", { id });
export const scanStatuses = () => invoke<ScanStatus[]>("scan_statuses");

export interface SonarStatus {
  online: boolean;
  /** null = no se pudo comprobar (sin conexión o sin token). */
  tokenValid: boolean | null;
  hasToken: boolean;
}

/** Datos de un proyecto según SonarQube (también llega por `sonar://project`). */
export interface SonarProject {
  id: string;
  gate: Gate;
  /** Fecha ISO del último análisis; null = "Sin análisis". */
  analysisDate: string | null;
}

export const sonarStatus = () => invoke<SonarStatus>("sonar_status");
export const sonarCreateProject = (id: string) => invoke<void>("sonar_create_project", { id });
export const sonarProjects = () => invoke<SonarProject[]>("sonar_projects");
export const onSonarProject = (cb: (p: SonarProject) => void): Promise<UnlistenFn> =>
  listen<SonarProject>("sonar://project", (e) => cb(e.payload));

export const onScanStatus = (cb: (s: ScanStatus) => void): Promise<UnlistenFn> =>
  listen<ScanStatus>("scan://status", (e) => cb(e.payload));
export const onScanLog = (cb: (l: ScanLogLine) => void): Promise<UnlistenFn> =>
  listen<ScanLogLine>("scan://log", (e) => cb(e.payload));

/** Abre el selector de carpetas del sistema. `null` si el usuario cancela. */
export async function pickFolder(title = "Elegir carpeta del proyecto"): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false, title });
  return typeof picked === "string" ? picked : null;
}

// ---------------------------------------------------------------- pestaña Git

/** Repositorio de la pestaña Git (lista aparte de los proyectos de Sonar). */
export interface Repo {
  id: string;
  name: string;
  /** Raíz del repositorio. */
  path: string;
  /** Rama actual (o los 7 primeros caracteres del commit si no hay rama). */
  branch?: string;
  /** Tiene cambios sin confirmar en archivos versionados. */
  dirty?: boolean;
}

export type GitOpState = "queued" | "running" | "ok" | "error";

/** Payload del evento `git://status`. */
export interface GitStatus {
  id: string;
  state: GitOpState;
  op: "fetch" | "switch";
}

export interface SwitchItem {
  id: string;
  branch: string;
}

export const gitListRepos = () => invoke<Repo[]>("git_list_repos");
export const gitAddRepo = (path: string) => invoke<Repo>("git_add_repo", { path });
export const gitRemoveRepo = (id: string) => invoke<void>("git_remove_repo", { id });
/** Ramas de origin que conoce el repositorio, las más recientes primero (sin ir a la red). */
export const gitBranches = (id: string) => invoke<string[]>("git_branches", { id });
/** `git fetch origin --prune` en todos los repositorios. */
export const gitFetchAll = () => invoke<GitResult[]>("git_fetch_all");
export const gitSwitch = (id: string, branch: string) => invoke<GitResult>("git_switch", { id, branch });
export const gitSwitchMany = (items: SwitchItem[]) => invoke<GitResult[]>("git_switch_many", { items });
/** Comandos, salida completa y código de salida de la última operación del repositorio. */
export const gitLog = (id: string) => invoke<string[]>("git_log", { id });
export const onGitStatus = (cb: (s: GitStatus) => void): Promise<UnlistenFn> =>
  listen<GitStatus>("git://status", (e) => cb(e.payload));
