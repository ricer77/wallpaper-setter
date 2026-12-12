<h1 align="center">🖼️ wallpaper-setter</h1>

<p align="center">
  <b>Fondos de pantalla por monitor para Windows · vista previa · rotación · bandeja del sistema</b><br>
  <i>Per-monitor wallpaper manager for Windows · preview · slideshow · system tray</i>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-2021-000000?logo=rust&logoColor=white" />
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D6?logo=windows&logoColor=white" />
  <img src="https://img.shields.io/badge/GUI-Win32%20nativa-informational" />
  <img src="https://img.shields.io/github/license/ricer77/wallpaper-setter" />
  <img src="https://github.com/ricer77/wallpaper-setter/actions/workflows/ci.yml/badge.svg" />
</p>

<!-- Agrega una captura en docs/screenshot.png y descomenta:
<p align="center">
  <img src="docs/screenshot.png" alt="wallpaper-setter — ventana principal" width="820" />
</p>
-->

<p align="center">
  <a href="#-español">Español</a> · <a href="#-english">English</a>
</p>

---

## 🇪🇸 Español

App de escritorio para Windows, escrita en Rust, que fija el fondo de pantalla **por monitor**,
con vista previa, rotación automática y tema oscuro. Un solo `.exe` de ~1,8 MB, sin instalador
ni dependencias.

### Funciones
- **Por monitor:** elige en qué pantalla aplicar el fondo, o en todas a la vez.
- **Varias imágenes:** agrégalas a una lista; doble clic para aplicar.
- **Vista previa** de la imagen con el modo de ajuste elegido.
- **Modos de ajuste:** rellenar, ajustar, expandir, mosaico, centrar y extender.
- **Rotación:** cambia de imagen cada X minutos (tipo presentación).
- **Modo capa:** dibuja la imagen en una capa sobre el escritorio (detrás de los íconos), sin tocar el fondo del sistema.
- **Bandeja del sistema** e **inicio con Windows** opcional.
- **Detección de directivas:** avisa si una directiva de grupo fija o bloquea el fondo.
- **Interfaz Win32 nativa** con tema oscuro: no usa OpenGL ni DirectX, así que abre en cualquier equipo.

### Uso
1. Descarga `wallpaper.exe` desde [Releases](https://github.com/ricer77/wallpaper-setter/releases) y ábrelo.
2. Elige el **monitor** (o «Todas las pantallas»). Pulsa *Actualizar* si conectas o desconectas pantallas.
3. Pulsa **Agregar...** y selecciona una o varias imágenes.
4. Elige el **ajuste** y, si vas a rotar, el intervalo en minutos.
5. **Aplicar ahora** para la imagen marcada, o **Iniciar rotación** para alternar entre todas.

### Directivas de grupo
La app usa la API normal de Windows (`IDesktopWallpaper` / `SystemParametersInfo`) con los
permisos del usuario: **no pide administrador ni modifica directivas**, solo las lee para informar.
Si una directiva fuerza un fondo, Windows lo volverá a aplicar en el siguiente refresco de directivas.

> En equipos administrados, revisa la política de uso de tu organización antes de cambiar el fondo.

### Compilar
Requiere [Rust](https://rustup.rs/) (toolchain MSVC recomendado).

```powershell
git clone https://github.com/ricer77/wallpaper-setter.git
cd wallpaper-setter
cargo build --release
```

El binario queda en `target\release\wallpaper.exe`.

<details>
<summary>Compilar con el toolchain <code>windows-gnu</code> sin MinGW completo</summary>

El `dlltool` del toolchain GNU necesita `as.exe`. Se puede sustituir por `llvm-ar.exe`
renombrado a `llvm-dlltool.exe`, y usar una ruta de salida corta para evitar errores del linker:

```powershell
$bin = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin"
New-Item -ItemType Directory -Force C:\temp\dlltools | Out-Null
Copy-Item "$bin\llvm-ar.exe" C:\temp\dlltools\llvm-dlltool.exe -Force

$env:PATH = "$bin\self-contained;$env:PATH"
$env:RUSTFLAGS = "-Cdlltool=C:\temp\dlltools\llvm-dlltool.exe"
$env:CARGO_TARGET_DIR = "C:\temp\wp-build"
cargo build --release
```
</details>

### Estructura
| Archivo | Contenido |
|---|---|
| `src/main.rs` | Interfaz gráfica Win32 nativa (`native-windows-gui`), bandeja y rotación |
| `src/wallpaper.rs` | COM `IDesktopWallpaper`: monitores, aplicar fondo y detección de directivas |
| `src/overlay.rs` | Modo capa sobre el escritorio |
| `src/preview.rs` | Vista previa de imágenes (GDI+) |
| `src/dark.rs` | Tema oscuro para los controles Win32 |
| `src/config.rs` | Configuración en `%APPDATA%\wallpaper-setter` e inicio con Windows |

---

## 🇬🇧 English

Native Windows desktop app written in Rust to set the wallpaper **per monitor**, with image
preview, slideshow rotation, optional desktop layer mode, system tray and start-with-Windows.
Single ~1.8 MB executable, no installer. It runs with the current user's permissions and never
modifies group policies (it only reads them to report their status).

```powershell
cargo build --release
```

---

## 🔒 Seguridad / Security

Sin conexión a internet, sin telemetría y sin privilegios de administrador. Ver [SECURITY.md](SECURITY.md).

## 👤 Autor / Author

**Cristóbal Delgado Solis** — [@ricer77](https://github.com/ricer77) · [LinkedIn](https://www.linkedin.com/in/cristobal-delgado-solis/)

## 📄 Licencia / License

[MIT](LICENSE) © 2026 Cristóbal Delgado Solis
