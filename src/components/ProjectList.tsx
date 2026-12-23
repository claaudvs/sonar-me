import type { ProjectView, ScanStatus } from "../lib/tauri";
import { ProjectRow } from "./ProjectRow";

interface Props {
  projects: ProjectView[];
  statuses: Record<string, ScanStatus>;
  onScan: (id: string) => void;
  onCancel: (id: string) => void;
  onRemove: (id: string) => void;
  onLog: (id: string) => void;
  /** Mientras se actualizan las ramas no se puede escanear. */
  scanDisabled?: boolean;
  newId: string | null;
}

export function ProjectList({ projects, statuses, onScan, onCancel, onRemove, onLog, scanDisabled, newId }: Props) {
  if (projects.length === 0) {
    return (
      <div className="list list--empty">
        <p>Aún no hay proyectos. Usa <strong>Agregar</strong> para elegir la carpeta de uno.</p>
      </div>
    );
  }

  return (
    <ul className="list">
      {projects.map((p) => (
        <ProjectRow
          key={p.id}
          project={p}
          status={statuses[p.id]}
          onScan={onScan}
          onCancel={onCancel}
          onRemove={onRemove}
          onLog={onLog}
          scanDisabled={scanDisabled}
          isNew={p.id === newId}
        />
      ))}
    </ul>
  );
}
