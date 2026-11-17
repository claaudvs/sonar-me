import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { errorText, onScanLog, scanLog, type ScanState } from "../lib/tauri";

interface Props {
  id: string;
  name: string;
  scanState?: ScanState;
  onClose: () => void;
}

const STATE_TEXT: Record<ScanState, string> = {
  queued: "En cola",
  running: "Escaneando",
  ok: "Terminado",
  error: "Falló",
  cancelled: "Cancelado",
};

/** Panel con el log del último escaneo de un proyecto. Se actualiza en vivo. */
export function LogDialog({ id, name, scanState, onClose }: Props) {
  const titleId = useId();
  const [lines, setLines] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const preRef = useRef<HTMLPreElement>(null);
  const stickToBottom = useRef(true);

  useEffect(() => {
    let alive = true;
    // Número de la próxima línea esperada. Las que llegan por evento con un
    // número menor ya venían en la foto inicial y se ignoran.
    let next = -1;
    const early: { n: number; line: string }[] = [];

    const unlisten = onScanLog((l) => {
      if (l.id !== id) return;
      if (next < 0) {
        early.push(l);
        return;
      }
      if (l.n < next) return;
      next = l.n + 1;
      setLines((prev) => [...prev, l.line]);
    });

    scanLog(id)
      .then((snap) => {
        if (!alive) return;
        next = snap.next;
        const extra = early.filter((l) => l.n >= next).map((l) => l.line);
        if (extra.length) next = early[early.length - 1].n + 1;
        setLines([...snap.lines, ...extra]);
      })
      .catch((e) => alive && setError(errorText(e)));

    return () => {
      alive = false;
      unlisten.then((fn) => fn());
    };
  }, [id]);

  // Un escaneo nuevo empieza con el log vacío (Rust también lo vacía).
  useEffect(() => {
    if (scanState === "queued") setLines([]);
  }, [scanState]);

  // Escape cierra el panel.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Si el usuario está abajo del todo, seguir mostrando las líneas nuevas.
  useLayoutEffect(() => {
    const pre = preRef.current;
    if (pre && stickToBottom.current) pre.scrollTop = pre.scrollHeight;
  }, [lines]);

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="dialog dialog--log" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="dialog__body">
          <div className="dialog__head dialog__head--tight">
            <h2 id={titleId}>Log de {name}</h2>
            <p className="dialog__text">{scanState ? STATE_TEXT[scanState] : "Último escaneo"}</p>
          </div>
          {error ? (
            <p className="dialog__error" role="alert">
              {error}
            </p>
          ) : (
            <pre
              ref={preRef}
              className="log"
              tabIndex={0}
              aria-label={`Salida del escaneo de ${name}`}
              onScroll={(e) => {
                const el = e.currentTarget;
                stickToBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
              }}
            >
              {lines.length ? lines.join("\n") : "Este proyecto no se escaneó desde que abriste la app."}
            </pre>
          )}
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
