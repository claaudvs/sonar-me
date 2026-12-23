import { useCallback, useEffect, useId, useState } from "react";
import { errorText, gitLog, onGitStatus } from "../lib/tauri";
import { CopyIcon } from "./icons";

interface Props {
  id: string;
  name: string;
  onClose: () => void;
}

/** Comandos, salida completa y código de salida de la última operación de git de un repositorio. */
export function GitLogDialog({ id, name, onClose }: Props) {
  const titleId = useId();
  const [lines, setLines] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const load = useCallback(() => {
    gitLog(id)
      .then((l) => {
        setLines(l);
        setError(null);
      })
      .catch((e) => setError(errorText(e)));
  }, [id]);

  // Se lee al abrir y otra vez cuando termina una operación de este repositorio.
  useEffect(() => {
    load();
    const unlisten = onGitStatus((s) => {
      if (s.id === id && (s.state === "ok" || s.state === "error")) load();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [id, load]);

  // Escape cierra solo este diálogo, aunque haya otro debajo (fase de captura).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText((lines ?? []).join("\n"));
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setError("No se pudo copiar al portapapeles.");
    }
  };

  const empty = lines !== null && lines.length === 0;

  return (
    <div className="scrim scrim--top" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="dialog dialog--log" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog__body">
          <div className="dialog__head dialog__head--tight">
            <h2 id={titleId}>Log de git: {name}</h2>
            <p className="dialog__text">Comandos ejecutados, salida completa de git y código de salida.</p>
          </div>
          {error && (
            <p className="dialog__error" role="alert">
              {error}
            </p>
          )}
          <pre className="log" tabIndex={0} aria-label={`Salida de git de ${name}`}>
            {lines === null
              ? "Cargando…"
              : empty
                ? "Este repositorio no tuvo operaciones de git desde que abriste la app."
                : lines.join("\n")}
          </pre>
          <div className="dialog__actions dialog__actions--flush">
            <button type="button" className="btn btn--text btn--icon" onClick={copy} disabled={!lines || empty}>
              <CopyIcon />
              {copied ? "Copiado" : "Copiar"}
            </button>
            <button type="button" className="btn btn--text" onClick={onClose} autoFocus>
              Cerrar
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
