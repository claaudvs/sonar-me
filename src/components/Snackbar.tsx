import { useEffect } from "react";
import { CloseIcon } from "./icons";

interface Props {
  message: string;
  onClose: () => void;
}

/** Aviso abajo al centro. Se cierra solo a los 6 s. */
export function Snackbar({ message, onClose }: Props) {
  useEffect(() => {
    const timer = window.setTimeout(onClose, 6000);
    return () => window.clearTimeout(timer);
  }, [message, onClose]);

  return (
    <div className="snackbar" role="status">
      <span className="snackbar__text">{message}</span>
      <button type="button" className="icon-btn icon-btn--inverse" onClick={onClose} aria-label="Cerrar aviso">
        <CloseIcon />
      </button>
    </div>
  );
}
