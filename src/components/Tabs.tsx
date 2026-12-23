import { useRef } from "react";

export type TabId = "git" | "sonar";

interface Props {
  active: TabId;
  onChange: (tab: TabId) => void;
}

/** Pestañas habilitadas, en orden. Memory se muestra deshabilitada por ahora. */
const ENABLED: TabId[] = ["git", "sonar"];
const LABELS: Record<TabId, string> = { git: "Git", sonar: "Sonar" };

/** Pestañas principales de Material 3. Flechas izquierda/derecha para moverse. */
export function Tabs({ active, onChange }: Props) {
  const refs = useRef<Partial<Record<TabId, HTMLButtonElement | null>>>({});

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const i = ENABLED.indexOf(active);
    const next = ENABLED[(i + (e.key === "ArrowRight" ? 1 : ENABLED.length - 1)) % ENABLED.length];
    onChange(next);
    refs.current[next]?.focus();
  };

  return (
    <div className="tabs" role="tablist" aria-label="Secciones" onKeyDown={onKeyDown}>
      <button type="button" className="tabs__tab" role="tab" aria-selected={false} aria-disabled="true" disabled title="Próximamente">
        Memory
      </button>
      {ENABLED.map((t) => (
        <button
          key={t}
          ref={(el) => {
            refs.current[t] = el;
          }}
          type="button"
          id={`tab-${t}`}
          className={t === active ? "tabs__tab tabs__tab--on" : "tabs__tab"}
          role="tab"
          aria-selected={t === active}
          aria-controls={`panel-${t}`}
          tabIndex={t === active ? 0 : -1}
          onClick={() => onChange(t)}
        >
          {LABELS[t]}
        </button>
      ))}
    </div>
  );
}
