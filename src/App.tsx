import { useCallback, useEffect, useState } from "react";
import { AddProjectDialog } from "./components/AddProjectDialog";
import { PlayIcon, PlusIcon } from "./components/icons";
import { ProjectList } from "./components/ProjectList";
import { LogDialog } from "./components/LogDialog";
import { Snackbar } from "./components/Snackbar";
import { ToolsBanner } from "./components/ToolsBanner";
import {
  cancelScan,
  checkTools,
  errorText,
  listProjects,
  onScanStatus,
  removeProject,
  scanProject,
  scanStatuses,
  type Project,
  type ProjectView,
  type ScanStatus,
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

  const reload = useCallback(async () => {
    try {
      setProjects(await listProjects());
      setLoadError(null);
    } catch (e) {
      setLoadError(errorText(e));
    }
  }, []);

  useEffect(() => {
    reload();
    checkTools()
      .then(setTools)
      .catch(() => setTools([]));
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

  const added = async (project: Project) => {
    setAdding(false);
    await reload();
    setNewId(project.id);
    setSnack(`${project.name} se agregó`);
  };

  const closeSnack = useCallback(() => {
    setSnack(null);
    setNewId(null);
  }, []);

  // El gate llega desde SonarQube en el Hito 5. Por ahora la fecha es la guardada localmente.
  const views: ProjectView[] = projects.map((p) => ({
    id: p.id,
    name: p.name,
    gate: "none",
    lastScan: p.lastScan ? new Date(p.lastScan.at).toISOString() : null,
  }));
  const logProject = logId ? projects.find((p) => p.id === logId) : undefined;
  const count = projects.length === 1 ? "1 proyecto" : `${projects.length} proyectos`;

  return (
    <div className="page">
      <header className="header">
        <div className="header__title">
          <h1>Proyectos</h1>
          <span className="status">{count}</span>
        </div>
        <div className="header__actions">
          <button type="button" className="btn btn--outlined btn--icon" onClick={() => setAdding(true)}>
            <PlusIcon />
            Agregar
          </button>
          <button type="button" className="btn btn--filled btn--icon" disabled={projects.length === 0}>
            <PlayIcon />
            Escanear todos
          </button>
        </div>
      </header>

      <ToolsBanner tools={tools} />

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
      {snack && <Snackbar message={snack} onClose={closeSnack} />}
    </div>
  );
}

export default App;
