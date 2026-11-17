import { useEffect, useId, useState } from "react";
import { errorText, getSettings, pickFolder, saveSettings, type Settings, type ToolCheck } from "../lib/tauri";
import { CheckIcon, CrossIcon, FolderIcon } from "./icons";

interface Props {
  tools: ToolCheck[];
  onClose: () => void;
  onSaved: () => void;
}

type Field = keyof Settings;

const FIELDS: { key: Field; label: string; help: string; folder?: string; mono?: boolean }[] = [
  {
    key: "workspace",
    label: "Workspace",
    help: "Carpeta donde están tus proyectos. Se usa para sugerirlos al agregar.",
    folder: "Elegir workspace",
    mono: true,
  },
  { key: "sonarUrl", label: "URL de SonarQube", help: "Por defecto http://localhost:9000.", mono: true },
  {
    key: "tokenFile",
    label: "Archivo del token",
    help: "Archivo con el token de SonarQube. Si no existe, se usa la variable SONAR_TOKEN.",
    mono: true,
  },
  {
    key: "javaHome",
    label: "Java (opcional)",
    help: "Carpeta JAVA_HOME. Vacío = se detecta solo.",
    folder: "Elegir carpeta de Java",
    mono: true,
  },
  {
    key: "scannerBin",
    label: "sonar-scanner (opcional)",
    help: "Carpeta bin de sonar-scanner. Vacío = se detecta solo.",
    folder: "Elegir carpeta de sonar-scanner",
    mono: true,
  },
];

/** Diálogo de configuración: edita lo que guarda Rust y muestra qué herramientas se encontraron. */
export function SettingsDialog({ tools, onClose, onSaved }: Props) {
  const titleId = useId();
  const id = useId();
  const [values, setValues] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    getSettings()
      .then(setValues)
      .catch((e) => setError(errorText(e)));
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const set = (key: Field, value: string) => setValues((v) => (v ? { ...v, [key]: value } : v));

  const browse = async (key: Field, title: string) => {
    const picked = await pickFolder(title).catch(() => null);
    if (picked) set(key, picked);
  };

  const submit = async () => {
    if (!values) return;
    setBusy(true);
    setError(null);
    try {
      await saveSettings(values);
      onSaved();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <form
          className="dialog__body dialog__body--loose"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <div className="dialog__head dialog__head--tight">
            <h2 id={titleId}>Configuración</h2>
          </div>

          {values &&
            FIELDS.map((f) => {
              const fieldId = `${id}-${f.key}`;
              const input = (
                <input
                  id={fieldId}
                  className={
                    f.folder
                      ? `field__input${f.mono ? " field__input--mono" : ""}`
                      : `field__input field__input--box${f.mono ? " field__input--mono" : ""}`
                  }
                  type="text"
                  value={values[f.key] ?? ""}
                  spellCheck={false}
                  autoComplete="off"
                  aria-describedby={`${fieldId}-help`}
                  onChange={(e) => set(f.key, e.target.value)}
                />
              );
              return (
                <div className="field" key={f.key}>
                  <label htmlFor={fieldId}>{f.label}</label>
                  {f.folder ? (
                    <div className="field__box">
                      {input}
                      <button
                        type="button"
                        className="icon-btn"
                        onClick={() => browse(f.key, f.folder!)}
                        aria-label={f.folder}
                        title={f.folder}
                      >
                        <FolderIcon />
                      </button>
                    </div>
                  ) : (
                    input
                  )}
                  <p id={`${fieldId}-help`} className="field__help">
                    {f.help}
                  </p>
                </div>
              );
            })}

          {tools.length > 0 && (
            <div className="tools">
              <h3>Herramientas</h3>
              <ul>
                {tools.map((t) => (
                  <li key={t.name} className={t.ok ? "tools__item" : "tools__item tools__item--missing"}>
                    {t.ok ? <CheckIcon /> : <CrossIcon />}
                    <span className="tools__text">
                      <span>
                        <strong>{t.name}</strong>
                        {t.ok ? "" : t.required ? " (falta)" : " (opcional)"}
                      </span>
                      <span className="tools__detail">{t.ok ? t.detail : t.help}</span>
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}

          {error && (
            <p className="dialog__error" role="alert">
              {error}
            </p>
          )}

          <div className="dialog__actions dialog__actions--flush">
            <button type="button" className="btn btn--text" onClick={onClose}>
              Cancelar
            </button>
            <button type="submit" className="btn btn--filled" disabled={busy || !values}>
              Guardar
            </button>
          </div>
        </form>
      </section>
    </div>
  );
}
