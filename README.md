# Abyss

App de escritorio (Windows y macOS) para escanear tus proyectos locales en
un SonarQube que corre en Docker con un solo clic. Muestra cada proyecto con
su quality gate y la fecha de su último escaneo. Desde ahí puedes escanear
uno o todos y actualizar los repositorios git.

Sirve para proyectos **.NET** (con `.sln`, `.slnx` o `.csproj`) y **JS/TS**
(con `package.json`).

---

## Instalación en Windows

### 1. Lo necesario para compilar la app

| Herramienta | Cómo instalarla |
|---|---|
| **Visual Studio Build Tools** con la carga «Desarrollo para el escritorio con C++» | <https://visualstudio.microsoft.com/visual-cpp-build-tools/> |
| **Rust** ≥ 1.85 (toolchain MSVC, la que viene por defecto) | <https://rustup.rs> → `rustup-init.exe` |
| **Node.js** 20 o más nuevo | <https://nodejs.org> |
| **WebView2** | Ya viene con Windows 10 y 11 |

Instala Build Tools **antes** que Rust. Si no, `cargo` falla al enlazar
(`link.exe not found`).

### 2. Compilar

En PowerShell, dentro de la carpeta del repositorio:

```powershell
npm install
npm run tauri build
```

Al terminar, los instaladores quedan en:

- `src-tauri\target\release\bundle\nsis\Abyss_0.1.0_x64-setup.exe`
- `src-tauri\target\release\bundle\msi\Abyss_0.1.0_x64_en-US.msi`

Usa cualquiera de los dos. Como el instalador no está firmado, Windows
SmartScreen puede avisar: «Más información» → «Ejecutar de todas formas».

Para desarrollar con recarga en vivo: `npm run tauri dev`.

> La primera compilación de Rust tarda varios minutos. Las siguientes son rápidas.

---

## Lo que la app necesita para escanear

Al abrir la app, un aviso arriba te dice qué falta. Esta es la lista completa:

### SonarQube en Docker

Con Docker Desktop instalado:

```powershell
docker run -d --name sonarqube -p 9000:9000 sonarqube:community
```

Abre <http://localhost:9000> (usuario `admin` / clave `admin` la primera vez).

### Token de SonarQube

1. En SonarQube: tu avatar → **Mi cuenta → Seguridad** → genera un token.
2. Guárdalo en `%USERPROFILE%\.sonar\token`:

```powershell
New-Item -ItemType Directory -Force "$HOME\.sonar" | Out-Null
Set-Content -Path "$HOME\.sonar\token" -Value "squ_tu_token" -NoNewline -Encoding ascii
```

> ⚠️ Usa `-Encoding ascii` como en el ejemplo. Si escribes el archivo con
> `echo ... > token` en PowerShell 5, se guarda en UTF-16 y el token no se
> lee bien (SonarQube responde 401). Bloc de notas sirve si guardas en «UTF-8»
> y no en «UTF-8 con BOM».

Si prefieres no usar el archivo, define la variable de entorno `SONAR_TOKEN`.
El token nunca se muestra en la interfaz y en el log aparece como `****`.

### Proyectos .NET

- **.NET SDK**: <https://dotnet.microsoft.com/download>
- **dotnet-sonarscanner**:

  ```powershell
  dotnet tool install --global dotnet-sonarscanner
  ```

  Queda en `%USERPROFILE%\.dotnet\tools`, que el instalador del SDK ya pone
  en el PATH. Si la app no lo encuentra, cierra sesión y vuelve a entrar.
- **Java 17 o más nuevo**. La app lo busca en este orden:
  1. El campo «Java (opcional)» de la configuración (la carpeta que contiene `bin\java.exe`).
  2. El Java que `sonar-scanner` descarga en `%USERPROFILE%\.sonar\cache`.
     Si ya escaneaste un proyecto JS/TS, probablemente ya está ahí.
  3. La variable `JAVA_HOME`.

  Si no tienes ninguno, instala por ejemplo Temurin 17
  (<https://adoptium.net>) y marca la opción de definir `JAVA_HOME`.

### Proyectos JS/TS

- **sonar-scanner** (SonarScanner CLI):
  <https://docs.sonarsource.com/sonarqube-server/latest/analyzing-source-code/scanners/sonarscanner/>.
  Descarga el zip de Windows y descomprímelo en
  `%USERPROFILE%\tools\sonar-scanner-<versión>` (por ejemplo
  `C:\Users\tu-usuario\tools\sonar-scanner-7.2.0.5079-windows-x64`).
  La app toma la versión más nueva de esa carpeta. También puedes indicar
  la carpeta `bin` en «sonar-scanner (opcional)» o agregarlo al PATH.

### Actualizar repositorios (opcional)

Necesita **Git for Windows** (<https://git-scm.com>) en el PATH. En cada
repositorio corre `git fetch origin`, `git switch main` y
`git merge --ff-only origin/main`. Salta los repositorios con cambios sin
confirmar, con `main` local adelantado o en un commit suelto (sin rama), para no dejar
nada a medias.

---

## Configuración

En el botón **Configuración**:

| Campo | Para qué sirve |
|---|---|
| **Workspace** | Carpeta donde están tus proyectos. La app sugiere los que encuentra ahí. |
| **URL de SonarQube** | Por defecto `http://localhost:9000`. |
| **Archivo del token** | Por defecto `~/.sonar/token` (`~` = `%USERPROFILE%`). |
| **Java (opcional)** | Carpeta de Java, si no se detecta solo. |
| **sonar-scanner (opcional)** | Carpeta `bin` del escáner, si no se detecta solo. |

## Uso

1. **Agregar proyecto**: elige la carpeta. La app detecta si es .NET o JS/TS.
2. **Escanear**: un escaneo a la vez. Los demás quedan «en cola».
3. **Ver log**: muestra la salida del escáner en vivo. Cancelar detiene también
   los procesos hijos (por ejemplo, `dotnet build`).
4. Al terminar, llega una notificación y la fila muestra el quality gate.

## Problemas comunes

| Síntoma | Qué revisar |
|---|---|
| «Token inválido» / 401 | Token vencido o mal guardado (revisa la codificación del archivo, arriba). |
| SonarQube «sin conexión» | ¿Está corriendo el contenedor? `docker ps` |
| No encuentra `dotnet-sonarscanner` | Abre una terminal nueva y prueba `dotnet-sonarscanner --version`. |
| El escaneo .NET falla en `build` | Prueba `dotnet build` a mano en esa carpeta. |
| JS/TS sin memoria | El escáner usa 4 GB para Node (`sonar.javascript.node.maxspace=4096`). |
| `link.exe not found` al compilar | Faltan las Build Tools de C++ (paso 1). |

En proyectos .NET, el token se pasa como argumento a `dotnet-sonarscanner`
y se puede ver en el Administrador de tareas mientras dura el escaneo. Es
un riesgo aceptado: así lo pide `dotnet-sonarscanner`.

---

## Para desarrollar

- Stack: Tauri v2, Rust en `src-tauri/`, React + TypeScript + Vite en `src/`.
- Reglas y arquitectura: `CLAUDE.md`. Diseño: `docs/DISENO.md`. Hitos: `docs/PLAN.md`.
- Marca: `assets/abyss-marca/README.md`.
