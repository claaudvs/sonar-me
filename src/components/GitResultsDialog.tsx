import { useEffect, useId } from "react";
import type { GitResult } from "../lib/tauri";
import { CheckIcon, CrossIcon } from "./icons";

interface Props {
  results: GitResult[];
  onClose: () => void;
}

/** Resultado de "Actualizar a main" cuando algún proyecto no se pudo actualizar. */
export function GitResultsDialog({ results, onClose }: Props) {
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
            <h2 id={titleId}>Actualizar a main</h2>
            <p className="dialog__text">
              {failed === 1 ? "1 proyecto no se pudo actualizar." : `${failed} proyectos no se pudieron actualizar.`}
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
