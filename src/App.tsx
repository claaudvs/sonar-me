import { useCallback, useEffect, useState } from "react";
import { AddProjectDialog, type AddOptions } from "./components/AddProjectDialog";
import { ConfirmGitDialog } from "./components/ConfirmGitDialog";
import { GitResultsDialog } from "./components/GitResultsDialog";
import { BranchIcon, PlayIcon, PlusIcon, SettingsIcon, Spinner } from "./components/icons";
import { ProjectList } from "./components/ProjectList";
import { LogDialog } from "./components/LogDialog";
import { SettingsDialog } from "./components/SettingsDialog";
import { Snackbar } from "./components/Snackbar";
import { ToolsBanner } from "./components/ToolsBanner";
import {
  cancelScan,
  checkTools,
  errorText,
  gitUpdateAll,
  listProjects,
  onScanStatus,
  onSonarProject,
  removeProject,
  scanAll,
  scanProject,
  scanStatuses,
  sonarCreateProject,
  sonarProjects,
  sonarStatus,
  type GitResult,
  type Project,
  type ProjectView,
  type ScanStatus,
  type SonarProject,
  type SonarStatus,
  type ToolCheck,
} from "./lib/tauri";

function App() {
  // Los proyectos vienen de Rust; React solo los muestra.
  const [projects, setProjects] = useState<Project[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [newId, setNewId] = useState<string | null>(null);
  const [snack, setSnack] = useState<string | null>(null);

  // Estado de los escaneos: lo manda Rust con `scan://status`.
  const [statuses, setStatuses] = useState<Record<string, ScanStatus>>({});
  const [tools, setTools] = useState<ToolCheck[]>([]);
  const [logId, setLogId] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [confirmGit, setConfirmGit] = useState(false);
  const [gitResults, setGitResults] = useState<GitResult[] | null>(null);
  // Lo que dice SonarQube. Si no responde, se usa la fecha guardada localmente.
  const [sonar, setSonar] = useState<SonarStatus | null>(null);
  const [sonarInfo, setSonarInfo] = useState<Record<string, SonarProject> | null>(null);

  const refreshSonar = useCallback(async () => {
    try {
      const status = await sonarStatus();
      setSonar(status);
      if (!status.online || status.tokenValid === false) {
        setSonarInfo(null);
        return;
      }
      const list = await sonarProjects();
      setSonarInfo(Object.fromEntries(list.map((p) => [p.id, p])));
    } catch {
      setSonarInfo(null);
    }
  }, []);

  // Al abrir y cada 30 s: ¿SonarQube está en línea? ¿El token sirve?
  useEffect(() => {
    refreshSonar();
    const timer = window.setInterval(refreshSonar, 30_000);
    return () => window.clearInterval(timer);
  }, [refreshSonar]);

  // Rust avisa cuando SonarQube terminó de procesar un análisis.
  useEffect(() => {
    const unlisten = onSonarProject((p) => setSonarInfo((m) => (m ? { ...m, [p.id]: p } : m)));
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const reload = useCallback(async () => {
    try {
      setProjects(await listProjects());
      setLoadError(null);
    } catch (e) {
      setLoadError(errorText(e));
    }
  }, []);

  const refreshTools = useCallback(() => {
    checkTools()
      .then(setTools)
      .catch(() => setTools([]));
  }, []);

  useEffect(() => {
    reload();
    refreshTools();
  }, [reload, refreshTools]);

  // Al volver a la app se recarga la lista: la rama git pudo cambiar.
  useEffect(() => {
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, [reload]);

  // Primero se escucha y luego se pide el estado actual, para no perder cambios.
  useEffect(() => {
    let alive = true;
    const unlisten = onScanStatus((status) => {
      setStatuses((s) => ({ ...s, [status.id]: status }));
      // Al terminar, Rust guardó la fecha del último escaneo: recargar.
      if (status.state === "ok" || status.state === "error") reload();
    });
    scanStatuses()
      .then((list) => {
        if (!alive) return;
        // Lo que ya llegó por evento es más nuevo que la foto: no se pisa.
        setStatuses((s) => ({ ...Object.fromEntries(list.map((x) => [x.id, x])), ...s }));
      })
      .catch(() => {});
    return () => {
      alive = false;
      unlisten.then((fn) => fn());
    };
  }, [reload]);

  const scan = async (id: string) => {
    try {
      await scanProject(id);
    } catch (e) {
      setSnack(errorText(e));
    }
  };

  const scanEverything = async () => {
    try {
      await scanAll();
    } catch (e) {
      setSnack(errorText(e));
    }
  };

  const updateToMain = async () => {
    setConfirmGit(false);
    setUpdating(true);
    try {
      const results = await gitUpdateAll();
      await reload();
      if (results.every((r) => r.ok)) {
        setSnack(results.length === 1 ? "El proyecto quedó en main" : "Todos los proyectos quedaron en main");
      } else {
        setGitResults(results);
      }
    } catch (e) {
      setSnack(errorText(e));
    } finally {
      setUpdating(false);
    }
  };

  const cancel = async (id: string) => {
    try {
      await cancelScan(id);
    } catch (e) {
      setSnack(errorText(e));
    }
  };

  const remove = async (id: string) => {
    const name = projects.find((p) => p.id === id)?.name ?? "El proyecto";
    try {
      await removeProject(id);
      await reload();
      setStatuses((s) => {
        const { [id]: _removed, ...rest } = s;
        return rest;
      });
      setSnack(`${name} se quitó de la lista`);
    } catch (e) {
      setSnack(errorText(e));
    }
  };

  const added = async (project: Project, options: AddOptions) => {
    setAdding(false);
    await reload();
    setNewId(project.id);
    let message = `${project.name} se agregó`;
    if (options.create) {
      try {
        await sonarCreateProject(project.id);
      } catch (e) {
        message += `, pero no se pudo crear en SonarQube: ${errorText(e)}`;
      }
    }
    setSnack(message);
    if (options.scan) await scan(project.id);
    refreshSonar();
  };

  const closeSnack = useCallback(() => {
    setSnack(null);
    setNewId(null);
  }, []);

  // La API de SonarQube manda; la fecha local solo si SonarQube no respondió.
  const views: ProjectView[] = projects.map((p) => {
    const info = sonarInfo?.[p.id];
    if (sonarInfo) {
      return {
        id: p.id,
        name: p.name,
        gate: info?.gate ?? "none",
        lastScan: info?.analysisDate ?? null,
        branch: p.branch ?? null,
      };
    }
    return {
      id: p.id,
      name: p.name,
      gate: "none",
      lastScan: p.lastScan ? new Date(p.lastScan.at).toISOString() : null,
      branch: p.branch ?? null,
    };
  });
  const sonarText = !sonar ? "Comprobando SonarQube" : sonar.online ? "SonarQube en línea" : "SonarQube sin conexión";
  const sonarDot = !sonar ? "status__dot status__dot--unknown" : sonar.online ? "status__dot" : "status__dot status__dot--off";
  const logProject = logId ? projects.find((p) => p.id === logId) : undefined;
  const count = projects.length === 1 ? "1 proyecto" : `${projects.length} proyectos`;

  return (
    <div className="page">
      <img className="brand" src="/logo-horizontal-abisal.svg" alt="ABYSS" width={139} height={28} />
      <header className="header">
        <div className="header__title">
          <h1>Proyectos</h1>
          <span className="status" role="status">
            <span className={sonarDot} aria-hidden="true" />
            {sonarText}, {count}
          </span>
        </div>
        <div className="header__actions">
          <button
            type="button"
            className="btn btn--outlined btn--icon"
            disabled={projects.length === 0 || updating}
            onClick={() => setConfirmGit(true)}
            title="Cambia todos los proyectos a main y trae los últimos cambios de origin"
          >
            {updating ? <Spinner /> : <BranchIcon />}
            {updating ? "Actualizando…" : "Actualizar a main"}
          </button>
          <button type="button" className="btn btn--outlined btn--icon" onClick={() => setAdding(true)}>
            <PlusIcon />
            Agregar
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={() => {
              refreshTools();
              setSettingsOpen(true);
            }}
            aria-label="Configuración"
            title="Configuración"
          >
            <SettingsIcon />
          </button>
          <button
            type="button"
            className="btn btn--filled btn--icon"
            disabled={projects.length === 0 || updating}
            onClick={scanEverything}
          >
            <PlayIcon />
            Escanear todos
          </button>
        </div>
      </header>

      <ToolsBanner tools={tools} />

      {sonar?.tokenValid === false && (
        <p className="banner" role="alert">
          El token de SonarQube no es válido. Genera uno nuevo en SonarQube (Mi cuenta → Seguridad) y guárdalo en el
          archivo del token.
        </p>
      )}

      {loadError && (
        <p className="banner" role="alert">
          No se pudieron cargar los proyectos: {loadError}
        </p>
      )}

      <ProjectList
        projects={views}
        statuses={statuses}
        onScan={scan}
        onCancel={cancel}
        onRemove={remove}
        onLog={setLogId}
        scanDisabled={updating}
        newId={newId}
      />

      <p className="footnote">
        Los proyectos se escanean uno a la vez. El resultado aparece en SonarQube unos segundos después de terminar.
      </p>

      {adding && <AddProjectDialog onClose={() => setAdding(false)} onAdded={added} />}
      {logProject && (
        <LogDialog
          id={logProject.id}
          name={logProject.name}
          scanState={statuses[logProject.id]?.state}
          onClose={() => setLogId(null)}
        />
      )}
      {confirmGit && (
        <ConfirmGitDialog count={projects.length} onConfirm={updateToMain} onClose={() => setConfirmGit(false)} />
      )}
      {gitResults && <GitResultsDialog results={gitResults} onClose={() => setGitResults(null)} />}
      {settingsOpen && (
        <SettingsDialog
          tools={tools}
          onClose={() => setSettingsOpen(false)}
          onSaved={() => {
            setSettingsOpen(false);
            setSnack("Configuración guardada");
            refreshTools();
            refreshSonar();
          }}
        />
      )}
      {snack && <Snackbar message={snack} onClose={closeSnack} />}
    </div>
  );
}

export default App;
