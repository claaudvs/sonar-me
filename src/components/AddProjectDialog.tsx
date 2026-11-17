import { useEffect, useId, useRef, useState } from "react";
import {
  addProject,
  errorText,
  inspectFolder,
  pickFolder,
  suggestProjects,
  type FolderInfo,
  type Layer,
  type Project,
} from "../lib/tauri";
import { CheckIconLarge, FolderIcon, RadioIcon } from "./icons";

/** Qué hacer después de agregar. */
export interface AddOptions {
  create: boolean;
  scan: boolean;
}

interface Props {
  onClose: () => void;
  onAdded: (project: Project, options: AddOptions) => void;
}

const KIND_LABEL = { dotnet: "Proyecto .NET", js: "Proyecto JS / TS" } as const;
const LAYERS: { value: Layer; label: string }[] = [
  { value: "frontend", label: "Frontend" },
  { value: "bff", label: "BFF" },
  { value: "business", label: "Business" },
];

/** Diálogo "Agregar proyecto": 1) elegir carpeta, 2) confirmar datos. */
export function AddProjectDialog({ onClose, onAdded }: Props) {
  const [info, setInfo] = useState<FolderInfo | null>(null);

  // Escape cierra el diálogo.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      {info ? (
        <ConfirmStep info={info} onBack={() => setInfo(null)} onAdded={onAdded} />
      ) : (
        <FolderStep onCancel={onClose} onNext={setInfo} />
      )}
    </div>
  );
}

function FolderStep({ onCancel, onNext }: { onCancel: () => void; onNext: (info: FolderInfo) => void }) {
  const titleId = useId();
  const fieldId = useId();
  const [path, setPath] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [suggestions, setSuggestions] = useState<FolderInfo[]>([]);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    suggestProjects().then(setSuggestions).catch(() => setSuggestions([]));
  }, []);

  const browse = async () => {
    try {
      const picked = await pickFolder();
      if (picked) {
        setPath(picked);
        setError(null);
      }
    } catch (e) {
      setError(errorText(e));
    }
  };

  const next = async () => {
    setBusy(true);
    setError(null);
    try {
      onNext(await inspectFolder(path));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
      <form
        className="dialog__body"
        onSubmit={(e) => {
          e.preventDefault();
          next();
        }}
      >
        <div className="dialog__head">
          <h2 id={titleId}>Agregar proyecto</h2>
          <p className="dialog__text">Elige la carpeta del proyecto. El tipo, el nombre y la clave se detectan solos.</p>
        </div>

        <div className={error ? "field field--error" : "field"}>
          <label htmlFor={fieldId}>Carpeta</label>
          <div className="field__box">
            <input
              id={fieldId}
              ref={inputRef}
              className="field__input field__input--mono"
              type="text"
              value={path}
              spellCheck={false}
              autoComplete="off"
              aria-describedby={`${fieldId}-help`}
              aria-invalid={error ? true : undefined}
              onChange={(e) => {
                setPath(e.target.value);
                setError(null);
              }}
            />
            <button type="button" className="icon-btn" onClick={browse} aria-label="Elegir carpeta" title="Elegir carpeta">
              <FolderIcon />
            </button>
          </div>
          <p id={`${fieldId}-help`} className="field__help" role={error ? "alert" : undefined}>
            {error ?? "Pega la ruta o usa el ícono para abrir el selector de carpetas."}
          </p>
        </div>

        {suggestions.length > 0 && (
          <div className="suggest">
            <h3>Sin agregar en tu workspace</h3>
            <ul>
              {suggestions.map((s) => {
                const on = s.path === path;
                return (
                  <li key={s.path}>
                    <button
                      type="button"
                      className={on ? "suggest__item suggest__item--on" : "suggest__item"}
                      aria-pressed={on}
                      onClick={() => {
                        setPath(s.path);
                        setError(null);
                      }}
                    >
                      <RadioIcon on={on} />
                      <span className="suggest__text">
                        <span className="suggest__name">{s.folder}</span>
                        <span className="suggest__kind">{KIND_LABEL[s.kind]}</span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        )}

        <div className="dialog__actions">
          <button type="button" className="btn btn--text" onClick={onCancel}>
            Cancelar
          </button>
          <button type="submit" className="btn btn--filled" disabled={busy || path.trim() === ""}>
            Siguiente
          </button>
        </div>
      </form>
    </section>
  );
}

function ConfirmStep({
  info,
  onBack,
  onAdded,
}: {
  info: FolderInfo;
  onBack: () => void;
  onAdded: (project: Project, options: AddOptions) => void;
}) {
  const titleId = useId();
  const id = useId();
  const [name, setName] = useState(info.name);
  const [key, setKey] = useState(info.key);
  const [solution, setSolution] = useState(info.solution);
  const [layer, setLayer] = useState<Layer>(info.layer);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [create, setCreate] = useState(true);
  const [scan, setScan] = useState(true);
  const nameRef = useRef<HTMLInputElement>(null);

  useEffect(() => nameRef.current?.focus(), []);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      onAdded(await addProject({ path: info.path, name, key, solution, layer }), { create, scan });
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  return (
    <section className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
      <form
        className="dialog__body dialog__body--loose"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <div className="dialog__head dialog__head--tight">
          <h2 id={titleId}>Confirmar datos</h2>
          <div className="detected">
            <span className="chip chip--pass chip--icon chip--tall">
              <CheckIconLarge />
              {KIND_LABEL[info.kind]} detectado
            </span>
            <span className="detected__path" title={info.path}>
              {info.path}
            </span>
          </div>
        </div>

        <div className="field">
          <label htmlFor={`${id}-name`}>Nombre</label>
          <input
            id={`${id}-name`}
            ref={nameRef}
            className="field__input field__input--box"
            type="text"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor={`${id}-key`}>Clave en SonarQube</label>
          <input
            id={`${id}-key`}
            className="field__input field__input--box field__input--mono"
            type="text"
            value={key}
            spellCheck={false}
            autoComplete="off"
            aria-describedby={`${id}-key-help`}
            onChange={(e) => setKey(e.target.value)}
          />
          <p id={`${id}-key-help`} className="field__help">
            Identificador único. Por defecto, el nombre de la carpeta.
          </p>
        </div>

        {info.solutions.length > 0 && (
          <div className="field">
            <label htmlFor={`${id}-sln`}>Solución</label>
            <select
              id={`${id}-sln`}
              className="field__input field__input--box field__select"
              value={solution ?? ""}
              onChange={(e) => setSolution(e.target.value)}
            >
              {info.solutions.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
          </div>
        )}

        <fieldset className="segmented-field">
          <legend>Capa</legend>
          <div className="segmented">
            {LAYERS.map((l) => (
              <button
                key={l.value}
                type="button"
                className={layer === l.value ? "segmented__btn segmented__btn--on" : "segmented__btn"}
                aria-pressed={layer === l.value}
                onClick={() => setLayer(l.value)}
              >
                {layer === l.value && <CheckIconLarge />}
                {l.label}
              </button>
            ))}
          </div>
        </fieldset>

        <div className="checks">
          <label className="check">
            <input type="checkbox" checked={create} onChange={(e) => setCreate(e.target.checked)} />
            <span className="check__text">
              <span>Crear el proyecto en SonarQube</span>
              <span className="check__help">Si ya existe con esa clave, solo se vincula.</span>
            </span>
          </label>
          <label className="check">
            <input type="checkbox" checked={scan} onChange={(e) => setScan(e.target.checked)} />
            <span className="check__text">
              <span>Escanear al terminar</span>
              <span className="check__help">El primer escaneo tarda más porque compila toda la solución.</span>
            </span>
          </label>
        </div>

        {error && (
          <p className="dialog__error" role="alert">
            {error}
          </p>
        )}

        <div className="dialog__actions dialog__actions--flush">
          <button type="button" className="btn btn--text" onClick={onBack}>
            Atrás
          </button>
          <button type="submit" className="btn btn--filled" disabled={busy}>
            {scan ? "Agregar y escanear" : "Agregar proyecto"}
          </button>
        </div>
      </form>
    </section>
  );
}
