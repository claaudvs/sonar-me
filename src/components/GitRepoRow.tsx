import { useId } from "react";
import type { GitStatus, Repo } from "../lib/tauri";
import { BranchIcon, LogIcon, Spinner, TrashIcon } from "./icons";

interface Props {
  repo: Repo;
  /** Ramas de origin (null = todavía cargando). */
  branches: string[] | null;
  branchError?: string;
  selected: string;
  status?: GitStatus;
  /** Hay otra operación de git en curso: no se puede cambiar de rama. */
  disabled: boolean;
  isNew: boolean;
  onSelect: (id: string, branch: string) => void;
  onSwitch: (id: string) => void;
  onLog: (id: string) => void;
  onRemove: (id: string) => void;
}

const RUNNING_TEXT = { fetch: "Haciendo fetch", switch: "Cambiando de rama" } as const;
const ERROR_TEXT = { fetch: "Falló el fetch", switch: "No se pudo cambiar de rama" } as const;

export function GitRepoRow({
  repo,
  branches,
  branchError,
  selected,
  status,
  disabled,
  isNew,
  onSelect,
  onSwitch,
  onLog,
  onRemove,
}: Props) {
  const listId = useId();
  const busy = status?.state === "running" || status?.state === "queued";
  const target = selected.trim();
  const canSwitch = !disabled && !busy && target !== "" && target !== repo.branch;

  return (
    <li className={isNew ? "row row--new" : "row"}>
      <div className="row__main row__main--git">
        <div className="row__text">
          <div className="row__title">
            <span className="row__name">{repo.name}</span>
            {busy && (
              <span className="chip chip--run">
                <Spinner />
                {status?.state === "queued" ? "En espera" : RUNNING_TEXT[status!.op]}
              </span>
            )}
            {repo.dirty && !busy && (
              <span className="chip chip--outline" title="Hay archivos modificados sin confirmar: no se puede cambiar de rama">
                Cambios sin confirmar
              </span>
            )}
            {isNew && <span className="badge">Nuevo</span>}
          </div>
          <span className="row__meta">
            <span className="row__meta-item row__meta-item--branch" title={`Rama actual: ${repo.branch ?? "desconocida"}`}>
              <BranchIcon />
              <span className="sr-only">Rama actual: </span>
              <span className="row__branch">{repo.branch ?? "Sin rama"}</span>
            </span>
          </span>
          {status?.state === "error" && (
            <button type="button" className="row__sub row__sub--error row__link" onClick={() => onLog(repo.id)}>
              {ERROR_TEXT[status.op]}: ver log
            </button>
          )}
          {branchError && <span className="row__sub row__sub--error">{branchError}</span>}
        </div>

        <div className="branch-picker">
          <input
            className="branch-picker__input"
            list={listId}
            value={selected}
            placeholder={branches === null ? "Cargando ramas…" : branches.length ? "Rama remota" : "Sin ramas: haz fetch"}
            aria-label={`Rama a la que cambiar ${repo.name}`}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => onSelect(repo.id, e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && canSwitch && onSwitch(repo.id)}
          />
          <datalist id={listId}>
            {branches?.map((b) => (
              <option key={b} value={b} />
            ))}
          </datalist>
          <button
            type="button"
            className="btn btn--tonal btn--compact"
            disabled={!canSwitch}
            onClick={() => onSwitch(repo.id)}
            title={target && target === repo.branch ? "Ya está en esa rama" : `git switch ${target || "<rama>"}`}
          >
            Cambiar
          </button>
        </div>

        <div className="row__icons">
          <button
            type="button"
            className="icon-btn"
            onClick={() => onLog(repo.id)}
            aria-label={`Ver log de git de ${repo.name}`}
            title="Ver log de git"
          >
            <LogIcon />
          </button>
          <button
            type="button"
            className="icon-btn"
            disabled={busy || disabled}
            onClick={() => onRemove(repo.id)}
            aria-label={`Quitar ${repo.name} de la lista`}
            title="Quitar de la lista"
          >
            <TrashIcon />
          </button>
        </div>
      </div>
    </li>
  );
}
