import { useState } from "react";
import { GitTab } from "./components/GitTab";
import { SonarTab } from "./components/SonarTab";
import { Tabs, type TabId } from "./components/Tabs";

// Solo recuerda qué pestaña estaba abierta (preferencia de la interfaz, no estado de negocio).
const TAB_KEY = "abyss.tab";

function initialTab(): TabId {
  return localStorage.getItem(TAB_KEY) === "git" ? "git" : "sonar";
}

function App() {
  const [tab, setTab] = useState<TabId>(initialTab);

  const choose = (t: TabId) => {
    setTab(t);
    localStorage.setItem(TAB_KEY, t);
  };

  // Las dos pestañas quedan montadas (solo se ocultan): un escaneo o un fetch
  // en curso sigue mostrando su progreso al volver.
  return (
    <div className="page">
      <img className="brand" src="/logo-horizontal-abisal.svg" alt="ABYSS" width={139} height={28} />
      <Tabs active={tab} onChange={choose} />
      <div className="tabpanel" role="tabpanel" id="panel-git" aria-labelledby="tab-git" hidden={tab !== "git"}>
        <GitTab active={tab === "git"} />
      </div>
      <div className="tabpanel" role="tabpanel" id="panel-sonar" aria-labelledby="tab-sonar" hidden={tab !== "sonar"}>
        <SonarTab />
      </div>
    </div>
  );
}

export default App;
