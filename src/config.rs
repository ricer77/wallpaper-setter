//! Persistencia de configuracion en `%APPDATA%\wallpaper-setter\config.txt`
//! y registro de inicio automatico con Windows en `HKCU\...\Run`.

use std::ffi::c_void;
use std::path::PathBuf;

use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "WallpaperSetter";

pub struct AppConfig {
    pub monitor_idx: usize,
    pub style_idx: usize,
    pub interval_min: u32,
    pub use_overlay: Option<bool>,
    pub rotating: bool,
    pub active_image: Option<PathBuf>,
    pub images: Vec<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            monitor_idx: 0,
            style_idx: 0,
            interval_min: 10,
            use_overlay: None,
            rotating: false,
            active_image: None,
            images: Vec::new(),
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("wallpaper-setter").join("config.txt"))
}

pub fn load_config() -> AppConfig {
    let Some(path) = config_path() else {
        return AppConfig::default();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return AppConfig::default();
    };
    let mut cfg = AppConfig::default();
    for line in text.lines() {
        if let Some(val) = line.strip_prefix("monitor=") {
            if let Ok(idx) = val.trim().parse::<usize>() {
                cfg.monitor_idx = idx;
            }
        } else if let Some(val) = line.strip_prefix("style=") {
            if let Ok(idx) = val.trim().parse::<usize>() {
                cfg.style_idx = idx;
            }
        } else if let Some(val) = line.strip_prefix("interval=") {
            if let Ok(m) = val.trim().parse::<u32>() {
                cfg.interval_min = m.clamp(1, 1440);
            }
        } else if let Some(val) = line.strip_prefix("overlay=") {
            cfg.use_overlay = Some(val.trim() == "1");
        } else if let Some(val) = line.strip_prefix("rotating=") {
            cfg.rotating = val.trim() == "1";
        } else if let Some(val) = line.strip_prefix("active=") {
            let p = PathBuf::from(val.trim());
            if p.exists() {
                cfg.active_image = Some(p);
            }
        } else if let Some(val) = line.strip_prefix("image=") {
            let p = PathBuf::from(val.trim());
            if p.exists() && !cfg.images.contains(&p) {
                cfg.images.push(p);
            }
        }
    }
    cfg
}

pub fn save_config(cfg: &AppConfig) {
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut out = format!(
        "monitor={}\nstyle={}\ninterval={}\nrotating={}\n",
        cfg.monitor_idx,
        cfg.style_idx,
        cfg.interval_min,
        if cfg.rotating { 1 } else { 0 }
    );
    if let Some(ov) = cfg.use_overlay {
        out.push_str(&format!("overlay={}\n", if ov { 1 } else { 0 }));
    }
    if let Some(ref active) = cfg.active_image {
        out.push_str(&format!("active={}\n", active.display()));
    }
    for img in &cfg.images {
        out.push_str(&format!("image={}\n", img.display()));
    }
    let _ = std::fs::write(path, out);
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let sub_w = to_wide(RUN_SUBKEY);
        let val_w = to_wide(RUN_VALUE);
        let mut cb: u32 = 0;
        let st = RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            PCWSTR(val_w.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut cb),
        );
        st.0 == 0 && cb > 2
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    unsafe {
        let sub_w = to_wide(RUN_SUBKEY);
        let val_w = to_wide(RUN_VALUE);
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --minimized", exe.display());
            let cmd_w = to_wide(&cmd);
            let cb = (cmd_w.len() * std::mem::size_of::<u16>()) as u32;
            let st = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR(val_w.as_ptr()),
                REG_SZ.0,
                Some(cmd_w.as_ptr() as *const c_void),
                cb,
            );
            if st.0 != 0 {
                return Err(format!("No se pudo registrar el inicio automatico ({})", st.0));
            }
        } else {
            let st = RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR(val_w.as_ptr()),
            );
            // ERROR_FILE_NOT_FOUND (2) no es error al desactivar.
            if st.0 != 0 && st.0 != 2 {
                return Err(format!("No se pudo quitar el inicio automatico ({})", st.0));
            }
        }
    }
    Ok(())
}
