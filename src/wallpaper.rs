//! Logica nativa de fondos de escritorio por monitor.
//!
//! Usa la interfaz COM `IDesktopWallpaper` (Windows 8+) y `SystemParametersInfoW`.
//! Incluye deteccion de directivas de Active Directory (GPO) y verificacion real
//! tras aplicar, para no reportar falsos positivos cuando una GPO fuerza el fondo.

use std::ffi::c_void;
use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ,
    RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Shell::{
    DesktopWallpaper, IDesktopWallpaper, DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FILL,
    DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
};

/// Un monitor detectado por el sistema.
#[derive(Clone)]
pub struct Monitor {
    /// Ruta de dispositivo que identifica el monitor en la API.
    pub id: String,
    /// Texto legible para mostrar en la interfaz.
    pub label: String,
    /// Rectangulo en coordenadas virtuales de pantalla (left, top, right, bottom).
    pub rect: (i32, i32, i32, i32),
}

/// Estado de directivas de grupo (GPO / Active Directory) para el fondo.
#[derive(Clone, Debug, Default)]
pub struct PolicyStatus {
    /// Ruta forzada por `Policies\System\Wallpaper` si existe.
    pub enforced_wallpaper: Option<String>,
    /// Si `NoChangingWallPaper` esta activo en `Policies\ActiveDesktop`.
    pub ui_blocked: bool,
}

/// Resultado real tras intentar aplicar un fondo.
#[derive(Clone, Debug)]
pub enum ApplyOutcome {
    /// El fondo quedo aplicado y verificado.
    Applied,
    /// La API no fallo, pero Windows sigue mostrando el fondo forzado por GPO.
    BlockedByGpo { active_wallpaper: String },
}

/// Modo de ajuste de la imagen al escritorio.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Fill,
    Fit,
    Stretch,
    Tile,
    Center,
    Span,
}

impl Position {
    pub const ALL: [Position; 6] = [
        Position::Fill,
        Position::Fit,
        Position::Stretch,
        Position::Tile,
        Position::Center,
        Position::Span,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Position::Fill => "Rellenar",
            Position::Fit => "Ajustar",
            Position::Stretch => "Expandir",
            Position::Tile => "Mosaico",
            Position::Center => "Centrar",
            Position::Span => "Extender (todas)",
        }
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Position::Fill)
    }

    pub fn to_index(self) -> usize {
        Self::ALL.iter().position(|&p| p == self).unwrap_or(0)
    }

    fn to_dw(self) -> DESKTOP_WALLPAPER_POSITION {
        match self {
            Position::Center => DWPOS_CENTER,
            Position::Tile => DWPOS_TILE,
            Position::Stretch => DWPOS_STRETCH,
            Position::Fit => DWPOS_FIT,
            Position::Fill => DWPOS_FILL,
            Position::Span => DWPOS_SPAN,
        }
    }

    /// (WallpaperStyle, TileWallpaper) para HKCU\Control Panel\Desktop.
    fn reg_style(self) -> (&'static str, &'static str) {
        match self {
            Position::Center => ("0", "0"),
            Position::Tile => ("0", "1"),
            Position::Stretch => ("2", "0"),
            Position::Fit => ("6", "0"),
            Position::Fill => ("10", "0"),
            Position::Span => ("22", "0"),
        }
    }
}

/// Inicializa COM al crearse y lo libera al destruirse (RAII).
struct ComGuard;

impl ComGuard {
    fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        ComGuard
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// Convierte a cadena ancha (UTF-16) terminada en NUL.
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Lee una cadena ancha devuelta por la API hasta el terminador NUL.
unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0isize;
    while *p.0.offset(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(p.0, len as usize);
    String::from_utf16_lossy(slice)
}

/// Normaliza una ruta para APIs Win32 (absoluta y sin prefijo `\\?\`).
fn normalize_path(p: &Path) -> String {
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().into_owned();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// Lee un REG_SZ del registro de Windows.
unsafe fn read_reg_sz(root: HKEY, subkey: &str, name: &str) -> Option<String> {
    let sub_w = to_wide(subkey);
    let name_w = to_wide(name);
    let mut cb: u32 = 0;
    let st = RegGetValueW(
        root,
        PCWSTR(sub_w.as_ptr()),
        PCWSTR(name_w.as_ptr()),
        RRF_RT_REG_SZ,
        None,
        None,
        Some(&mut cb),
    );
    if st.0 != 0 || cb < 2 {
        return None;
    }
    let mut buf = vec![0u16; (cb as usize / 2) + 1];
    let st = RegGetValueW(
        root,
        PCWSTR(sub_w.as_ptr()),
        PCWSTR(name_w.as_ptr()),
        RRF_RT_REG_SZ,
        None,
        Some(buf.as_mut_ptr() as *mut c_void),
        Some(&mut cb),
    );
    if st.0 != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let val = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

/// Lee un REG_DWORD del registro de Windows.
unsafe fn read_reg_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
    let sub_w = to_wide(subkey);
    let name_w = to_wide(name);
    let mut val: u32 = 0;
    let mut cb: u32 = std::mem::size_of::<u32>() as u32;
    let st = RegGetValueW(
        root,
        PCWSTR(sub_w.as_ptr()),
        PCWSTR(name_w.as_ptr()),
        RRF_RT_REG_DWORD,
        None,
        Some(&mut val as *mut u32 as *mut c_void),
        Some(&mut cb),
    );
    if st.0 == 0 {
        Some(val)
    } else {
        None
    }
}

/// Consulta si hay directivas de Active Directory restringiendo el fondo.
pub fn check_gpo_policy() -> PolicyStatus {
    unsafe {
        let enforced = read_reg_sz(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Policies\System",
            "Wallpaper",
        )
        .or_else(|| {
            read_reg_sz(
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Policies\System",
                "Wallpaper",
            )
        });

        let ui_blocked = read_reg_dword(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Policies\ActiveDesktop",
            "NoChangingWallPaper",
        )
        .or_else(|| {
            read_reg_dword(
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Policies\ActiveDesktop",
                "NoChangingWallPaper",
            )
        })
        .unwrap_or(0)
            != 0;

        PolicyStatus {
            enforced_wallpaper: enforced,
            ui_blocked,
        }
    }
}

/// Ejecuta `f` en un hilo con COM inicializado y una instancia de IDesktopWallpaper.
fn with_dw<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce(&IDesktopWallpaper) -> Result<T, String> + Send,
    T: Send,
{
    std::thread::scope(|s| {
        s.spawn(move || {
            let _guard = ComGuard::new();
            let dw: IDesktopWallpaper =
                unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
                    .map_err(|e| e.to_string())?;
            f(&dw)
        })
        .join()
        .map_err(|_| "El hilo COM entro en panico".to_string())?
    })
}

/// Enumera los monitores detectados por el sistema.
pub fn list_monitors() -> Result<Vec<Monitor>, String> {
    with_dw(|dw| unsafe {
        let count = dw.GetMonitorDevicePathCount().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for i in 0..count {
            let pw = dw.GetMonitorDevicePathAt(i).map_err(|e| e.to_string())?;
            let id = pwstr_to_string(pw);
            CoTaskMemFree(Some(pw.0 as *const _));
            if id.is_empty() {
                continue;
            }
            let mon_w = to_wide(&id);
            let (label, rect) = match dw.GetMonitorRECT(PCWSTR(mon_w.as_ptr())) {
                Ok(r) => (
                    format!(
                        "Pantalla {} ({}x{})",
                        i + 1,
                        r.right - r.left,
                        r.bottom - r.top
                    ),
                    (r.left, r.top, r.right, r.bottom),
                ),
                Err(_) => (format!("Pantalla {} (desconectada)", i + 1), (0, 0, 0, 0)),
            };
            out.push(Monitor { id, label, rect });
        }
        Ok(out)
    })
}

/// Obtiene el fondo actualmente activo en Windows para el monitor indicado (o el primero).
pub fn get_active_wallpaper(monitor_id: Option<&str>) -> Option<String> {
    with_dw(|dw| unsafe {
        let target = if let Some(m) = monitor_id {
            m.to_string()
        } else {
            let count = dw.GetMonitorDevicePathCount().map_err(|e| e.to_string())?;
            if count == 0 {
                return Err("Sin monitores".to_string());
            }
            let pw = dw.GetMonitorDevicePathAt(0).map_err(|e| e.to_string())?;
            let id = pwstr_to_string(pw);
            CoTaskMemFree(Some(pw.0 as *const _));
            id
        };
        let mon_w = to_wide(&target);
        let wp = dw
            .GetWallpaper(PCWSTR(mon_w.as_ptr()))
            .map_err(|e| e.to_string())?;
        let s = pwstr_to_string(wp);
        CoTaskMemFree(Some(wp.0 as *const _));
        Ok(s)
    })
    .ok()
}

/// Escribe un valor de texto en HKCU\Control Panel\Desktop.
unsafe fn set_desktop_reg(name: &str, value: &str) -> Result<(), String> {
    let subkey = to_wide("Control Panel\\Desktop");
    let name_w = to_wide(name);
    let val_w = to_wide(value);
    let cb = (val_w.len() * std::mem::size_of::<u16>()) as u32;
    let st = RegSetKeyValueW(
        HKEY_CURRENT_USER,
        PCWSTR(subkey.as_ptr()),
        PCWSTR(name_w.as_ptr()),
        REG_SZ.0,
        Some(val_w.as_ptr() as *const c_void),
        cb,
    );
    if st.0 == 0 {
        Ok(())
    } else {
        Err(format!("RegSetKeyValueW({name}) fallo, codigo {}", st.0))
    }
}

/// Aplica el fondo a todas las pantallas con SystemParametersInfoW + registro.
fn set_wallpaper_all(path: &str, pos: Position) -> Result<(), String> {
    let (style, tile) = pos.reg_style();
    unsafe {
        set_desktop_reg("WallpaperStyle", style)?;
        set_desktop_reg("TileWallpaper", tile)?;
        set_desktop_reg("WallPaper", path)?;
        let w = to_wide(path);
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(w.as_ptr() as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .map_err(|e| format!("SystemParametersInfo: {e}"))
    }
}

/// Fija el fondo y verifica si Windows realmente lo aplico.
pub fn set_wallpaper(
    monitor_id: Option<&str>,
    image: &Path,
    pos: Position,
) -> Result<ApplyOutcome, String> {
    if !image.exists() {
        return Err(format!("El archivo no existe: {}", image.display()));
    }
    let path = normalize_path(image);

    if let Some(m) = monitor_id {
        with_dw(|dw| unsafe {
            dw.SetPosition(pos.to_dw())
                .map_err(|e| format!("SetPosition: {e}"))?;
            let mon = to_wide(m);
            let img = to_wide(&path);
            dw.SetWallpaper(PCWSTR(mon.as_ptr()), PCWSTR(img.as_ptr()))
                .map_err(|e| format!("IDesktopWallpaper::SetWallpaper: {e}"))
        })?;
    } else {
        set_wallpaper_all(&path, pos)?;
    }

    // Verifica que el fondo activo en Explorer coincida con el solicitado.
    if let Some(active) = get_active_wallpaper(monitor_id) {
        if !active.eq_ignore_ascii_case(&path) {
            let policy = check_gpo_policy();
            if policy.enforced_wallpaper.is_some() {
                return Ok(ApplyOutcome::BlockedByGpo {
                    active_wallpaper: active,
                });
            }
        }
    }

    Ok(ApplyOutcome::Applied)
}
