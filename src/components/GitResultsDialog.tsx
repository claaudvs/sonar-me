import { useEffect, useId } from "react";
import type { GitResult } from "../lib/tauri";
import { CheckIcon, CrossIcon } from "./icons";

interface Props {
  results: GitResult[];
  onClose: () => void;
  /** Título del diálogo. */
  title?: string;
  /** Qué no se pudo hacer: "actualizar", "cambiar de rama"… */
  verb?: string;
  /** Cómo llamar a cada elemento: "proyecto" o "repositorio". */
  noun?: string;
  /** Si está, cada fallo tiene un botón "Ver log". */
  onLog?: (id: string) => void;
}

/** Resultado de una operación de git cuando algún repositorio falló. */
export function GitResultsDialog({ results, onClose, title = "Actualizar a main", verb = "actualizar", noun = "proyecto", onLog }: Props) {
  const titleId = useId();
  const failed = results.filter((r) => !r.ok).length;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog__body">
          <div className="dialog__head dialog__head--tight">
            <h2 id={titleId}>{title}</h2>
            <p className="dialog__text">
              {failed === 1 ? `1 ${noun} no se pudo ${verb}.` : `${failed} ${noun}s no se pudieron ${verb}.`}
            </p>
          </div>
          <div className="tools">
            <ul>
              {results.map((r) => (
                <li key={r.id} className={r.ok ? "tools__item" : "tools__item tools__item--missing"}>
                  {r.ok ? <CheckIcon /> : <CrossIcon />}
                  <span className="tools__text">
                    <strong>{r.name}</strong>
                    <span className="tools__detail">{r.message}</span>
                  </span>
                  {!r.ok && onLog && (
                    <button type="button" className="btn btn--text tools__action" onClick={() => onLog(r.id)}>
                      Ver log
                    </button>
                  )}
                </li>
              ))}
            </ul>
          </div>
          <div className="dialog__actions dialog__actions--flush">
            <button type="button" className="btn btn--text" onClick={onClose} autoFocus>
              Cerrar
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
