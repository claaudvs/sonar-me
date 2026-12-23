import { useEffect, useId } from "react";

interface Props {
  count: number;
  onConfirm: () => void;
  onClose: () => void;
}

/** Pregunta "¿Estás seguro?" antes de "Actualizar a main". */
export function ConfirmGitDialog({ count, onConfirm, onClose }: Props) {
  const titleId = useId();
  const textId = useId();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section
        className="dialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={textId}
      >
        <div className="dialog__body">
          <div className="dialog__head dialog__head--tight">
            <h2 id={titleId}>¿Actualizar a main?</h2>
            <div id={textId} className="dialog__text">
              <p>
                {count === 1 ? "El proyecto se cambiará" : `Los ${count} proyectos se cambiarán`} a la rama{" "}
                <code>main</code> y se traerán los últimos cambios de <code>origin</code>. Si estabas en otra
                rama, quedarás en <code>main</code>.
              </p>
              <p>Los proyectos con cambios sin confirmar no se tocan.</p>
            </div>
          </div>
          <div className="dialog__actions dialog__actions--flush">
            <button type="button" className="btn btn--text" onClick={onClose} autoFocus>
              Cancelar
            </button>
            <button type="button" className="btn btn--filled" onClick={onConfirm}>
              Actualizar
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
