import type { ToolCheck } from "../lib/tauri";

/** Aviso con lo que falta para poder escanear y cómo conseguirlo. */
export function ToolsBanner({ tools }: { tools: ToolCheck[] }) {
  const missing = tools.filter((t) => t.required && !t.ok);
  if (missing.length === 0) return null;

  return (
    <div className="banner banner--tools" role="alert">
      <p className="banner__title">Para escanear falta:</p>
      <ul>
        {missing.map((t) => (
          <li key={t.name}>
            <strong>{t.name}</strong>: {t.help}
          </li>
        ))}
      </ul>
    </div>
  );
}
