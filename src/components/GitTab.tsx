import { useCallback, useEffect, useState } from "react";
import { GitLogDialog } from "./GitLogDialog";
import { GitRepoRow } from "./GitRepoRow";
import { GitResultsDialog } from "./GitResultsDialog";
import { BranchIcon, PlusIcon, Spinner, SyncIcon } from "./icons";
import { Snackbar } from "./Snackbar";
import {
  errorText,
  gitAddRepo,
  gitBranches,
  gitFetchAll,
  gitListRepos,
  gitRemoveRepo,
  gitSwitch,
  gitSwitchMany,
  onGitStatus,
  pickFolder,
  type GitResult,
  type GitStatus,
  type Repo,
} from "../lib/tauri";

interface Props {
  /** La pestaña está visible: al mostrarse se recargan las ramas. */
  active: boolean;
}

type Busy = "fetch" | "switch" | null;

interface Results {
  title: string;
  verb: string;
  results: GitResult[];
}

/** Pestaña Git: repositorios, `git fetch origin` en todos y cambio de rama uno por uno o todos. */
export function GitTab({ active }: Props) {
  // Repositorios, ramas y estado de las operaciones: los manda Rust.
  const [repos, setRepos] = useState<Repo[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [branches, setBranches] = useState<Record<string, string[]>>({});
  const [branchErrors, setBranchErrors] = useState<Record<string, string>>({});
  const [statuses, setStatuses] = useState<Record<string, GitStatus>>({});
  // La rama elegida en cada fila es estado de la interfaz (todavía no es una acción).
  const [selected, setSelected] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<Busy>(null);
  const [logRepo, setLogRepo] = useState<string | null>(null);
  const [results, setResults] = useState<Results | null>(null);
  const [newId, setNewId] = useState<string | null>(null);
  const [snack, setSnack] = useState<string | null>(null);

  const loadBranches = useCallback(async (list: Repo[]) => {
    const entries = await Promise.all(
      list.map(async (r) => {
        try {
          return [r.id, await gitBranches(r.id), null] as const;
        } catch (e) {
          return [r.id, [] as string[], errorText(e)] as const;
        }
      }),
    );
    setBranches(Object.fromEntries(entries.map(([id, b]) => [id, b])));
    setBranchErrors(Object.fromEntries(entries.filter(([, , e]) => e).map(([id, , e]) => [id, e as string])));
  }, []);

  const reload = useCallback(async () => {
    try {
      const list = await gitListRepos();
      setRepos(list);
      setLoadError(null);
      await loadBranches(list);
    } catch (e) {
      setLoadError(errorText(e));
    }
  }, [loadBranches]);

  // Al mostrar la pestaña y al volver a la app: la rama pudo cambiar por fuera.
  useEffect(() => {
    if (!active) return;
    reload();
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, [active, reload]);

  useEffect(() => {
    const unlisten = onGitStatus((s) => setStatuses((m) => ({ ...m, [s.id]: s })));
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const add = async () => {
    const path = await pickFolder("Elegir carpeta del repositorio");
    if (!path) return;
    try {
      const repo = await gitAddRepo(path);
      await reload();
      setNewId(repo.id);
      setSnack(`${repo.name} se agregó`);
    } catch (e) {
      setSnack(errorText(e));
    }
  };

  const remove = async (id: string) => {
    const name = repos.find((r) => r.id === id)?.name ?? "El repositorio";
    try {
      await gitRemoveRepo(id);
      setStatuses(({ [id]: _s, ...rest }) => rest);
      setSelected(({ [id]: _b, ...rest }) => rest);
      await reload();
      setSnack(`${name} se quitó de la lista`);
    } catch (e) {
      setSnack(errorText(e));
    }
  };

  const fetchAll = async () => {
    setBusy("fetch");
    try {
      const res = await gitFetchAll();
      // Las ramas pueden haber cambiado: se empieza con los campos vacíos.
      setSelected({});
      await reload();
      if (res.every((r) => r.ok)) {
        setSnack(res.length === 1 ? "Ramas actualizadas desde origin" : `Ramas actualizadas en ${res.length} repositorios`);
      } else {
        setResults({ title: "git fetch origin", verb: "actualizar", results: res });
      }
    } catch (e) {
      setSnack(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  // Tras cambiar de rama, el campo se vacía en los que salieron bien
  // (los que fallaron conservan la rama elegida para reintentar).
  const clearSelected = (res: GitResult[]) => {
    const done = new Set(res.filter((r) => r.ok).map((r) => r.id));
    setSelected((m) => Object.fromEntries(Object.entries(m).filter(([id]) => !done.has(id))));
  };

  const switchOne = async (id: string) => {
    const branch = selected[id]?.trim();
    if (!branch) return;
    setBusy("switch");
    try {
      const r = await gitSwitch(id, branch);
      await reload();
      if (r.ok) clearSelected([r]);
      if (r.ok) setSnack(`${r.name}: ${r.message}`);
      // Si falla, se abre el log con la salida completa de git.
      else setLogRepo(id);
    } catch (e) {
      setSnack(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  // Solo los repositorios con una rama elegida distinta de la actual.
  const pending = repos
    .map((r) => ({ id: r.id, branch: selected[r.id]?.trim() ?? "", current: r.branch }))
    .filter((x) => x.branch !== "" && x.branch !== x.current);

  const switchAll = async () => {
    if (pending.length === 0) return;
    setBusy("switch");
    try {
      const res = await gitSwitchMany(pending.map(({ id, branch }) => ({ id, branch })));
      await reload();
      clearSelected(res);
      if (res.every((r) => r.ok)) {
        setSnack(res.length === 1 ? `${res[0].name}: ${res[0].message}` : `${res.length} repositorios cambiaron de rama`);
      } else {
        setResults({ title: "Cambiar de rama", verb: "cambiar de rama", results: res });
      }
    } catch (e) {
      setSnack(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const closeSnack = useCallback(() => {
    setSnack(null);
    setNewId(null);
  }, []);
  const closeLog = useCallback(() => setLogRepo(null), []);
  const closeResults = useCallback(() => setResults(null), []);

  const dirtyCount = repos.filter((r) => r.dirty).length;
  const count = repos.length === 1 ? "1 repositorio" : `${repos.length} repositorios`;
  const logName = repos.find((r) => r.id === logRepo)?.name;

  return (
    <>
      <header className="header">
        <div className="header__title">
          <h1>Repositorios</h1>
          <span className="status" role="status">
            {count}
            {dirtyCount > 0 && `, ${dirtyCount} con cambios sin confirmar`}
          </span>
        </div>
        <div className="header__actions">
          <button type="button" className="btn btn--outlined btn--icon" onClick={add}>
            <PlusIcon />
            Agregar
          </button>
          <button
            type="button"
            className="btn btn--outlined btn--icon"
            disabled={repos.length === 0 || busy !== null}
            onClick={fetchAll}
            title="git fetch origin --prune en todos los repositorios"
          >
            {busy === "fetch" ? <Spinner /> : <SyncIcon />}
            {busy === "fetch" ? "Haciendo fetch…" : "Fetch de todos"}
          </button>
          <button
            type="button"
            className="btn btn--filled btn--icon"
            disabled={pending.length === 0 || busy !== null}
            onClick={switchAll}
            title="git switch en cada repositorio que tenga una rama elegida"
          >
            {busy === "switch" ? <Spinner /> : <BranchIcon />}
            {pending.length > 0 ? `Cambiar todos (${pending.length})` : "Cambiar todos"}
          </button>
        </div>
      </header>

      {loadError && (
        <p className="banner" role="alert">
          No se pudieron cargar los repositorios: {loadError}
        </p>
      )}

      {repos.length === 0 ? (
        <div className="list list--empty">
          <p>
            Aún no hay repositorios. Usa <strong>Agregar</strong> para elegir la carpeta de uno.
          </p>
        </div>
      ) : (
        <ul className="list">
          {repos.map((r) => (
            <GitRepoRow
              key={r.id}
              repo={r}
              branches={branches[r.id] ?? null}
              branchError={branchErrors[r.id]}
              selected={selected[r.id] ?? ""}
              status={statuses[r.id]}
              disabled={busy !== null}
              isNew={r.id === newId}
              onSelect={(id, b) => setSelected((m) => ({ ...m, [id]: b }))}
              onSwitch={switchOne}
              onLog={setLogRepo}
              onRemove={remove}
            />
          ))}
        </ul>
      )}

      <p className="footnote">
        Las ramas de la lista son las que trajo el último fetch. Si un repositorio tiene cambios sin confirmar, no se
        cambia de rama.
      </p>

      {results && (
        <GitResultsDialog
          title={results.title}
          verb={results.verb}
          noun="repositorio"
          results={results.results}
          onLog={setLogRepo}
          onClose={closeResults}
        />
      )}
      {logRepo && logName && <GitLogDialog id={logRepo} name={logName} onClose={closeLog} />}
      {snack && <Snackbar message={snack} onClose={closeSnack} />}
    </>
  );
}
