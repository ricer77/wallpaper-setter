//! Capa visual sobre el escritorio (estilo Wallpaper Engine).
//!
//! Crea una ventana hija detras de `SHELLDLL_DefView` (iconos del escritorio) y
//! por encima del fondo del sistema, sin modificar directivas de Active Directory
//! ni claves del registro. Compatible con Windows 10, Windows 11 23H2 y Windows 11 24H2/26H2.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use winapi::ctypes::c_void;
use winapi::shared::minwindef::{BOOL, LPARAM, LRESULT, TRUE, UINT, WPARAM};
use winapi::shared::windef::{HDC, HMONITOR, HWND, LPRECT, POINT, RECT};
use winapi::um::libloaderapi::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use winapi::um::wingdi::{
    BitBlt, CombineRgn, CreateCompatibleBitmap, CreateCompatibleDC, CreateRectRgn,
    CreateSolidBrush, DeleteDC, DeleteObject, IntersectClipRect, RestoreDC, SaveDC, SelectObject,
    RGN_OR, SRCCOPY,
};
use winapi::um::winuser::{
    BeginPaint, CreateWindowExW, DefWindowProcW, DestroyWindow, EndPaint, EnumDisplayMonitors,
    EnumWindows, FillRect, FindWindowExW, FindWindowW, GetClientRect, GetWindowLongPtrW,
    InvalidateRect, IsWindow, LoadCursorW, MapWindowPoints, RegisterClassW, SendMessageTimeoutW,
    SetLayeredWindowAttributes, SetParent, SetWindowLongPtrW, SetWindowPos, SetWindowRgn,
    GWL_STYLE, HWND_TOP, IDC_ARROW, LWA_ALPHA, PAINTSTRUCT, SMTO_NORMAL, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};

use crate::preview::{self, DrawMode};
use crate::wallpaper::{Monitor, Position};

#[derive(Clone)]
struct LayerItem {
    path: PathBuf,
    pos: Position,
}

#[derive(Default)]
struct OverlayState {
    hwnd: usize,
    host_parent: usize,
    monitors: Vec<Monitor>,
    all_target: Option<LayerItem>,
    per_monitor: HashMap<String, LayerItem>,
}

static STATE: OnceLock<Mutex<OverlayState>> = OnceLock::new();
static CLASS_REG: OnceLock<bool> = OnceLock::new();

fn state() -> &'static Mutex<OverlayState> {
    STATE.get_or_init(|| Mutex::new(OverlayState::default()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ejecuta `f` con el contexto DPI del hilo en UNAWARE (-1) para que DWM cree la
/// superficie de composicion sobre Progman, sin afectar el DPI Per-Monitor de la UI.
unsafe fn with_unaware_dpi<T, F: FnOnce() -> T>(f: F) -> T {
    let lib = LoadLibraryW(wide("user32.dll").as_ptr());
    let set_ctx: Option<extern "system" fn(isize) -> isize> = if !lib.is_null() {
        let p = GetProcAddress(lib, b"SetThreadDpiAwarenessContext\0".as_ptr() as *const i8);
        if !p.is_null() {
            Some(std::mem::transmute(p))
        } else {
            None
        }
    } else {
        None
    };

    let prev = set_ctx.map(|func| func(-1)); // DPI_AWARENESS_CONTEXT_UNAWARE
    let res = f();
    if let (Some(func), Some(p)) = (set_ctx, prev) {
        if p != 0 {
            func(p);
        }
    }
    res
}

fn to_draw_mode(pos: Position) -> DrawMode {
    match pos {
        Position::Fill | Position::Span => DrawMode::Fill,
        Position::Fit => DrawMode::Fit,
        Position::Stretch => DrawMode::Stretch,
        Position::Tile => DrawMode::Tile,
        Position::Center => DrawMode::Center,
    }
}

struct DesktopHost {
    parent: HWND,
    insert_after: HWND,
}

unsafe extern "system" fn enum_worker_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let def_cls = wide("SHELLDLL_DefView");
    let defview = FindWindowExW(hwnd, std::ptr::null_mut(), def_cls.as_ptr(), std::ptr::null());
    if !defview.is_null() {
        let worker_cls = wide("WorkerW");
        let target = FindWindowExW(
            std::ptr::null_mut(),
            hwnd,
            worker_cls.as_ptr(),
            std::ptr::null(),
        );
        if !target.is_null() {
            *(lparam as *mut HWND) = target;
            return 0;
        }
    }
    TRUE
}

/// Localiza el contenedor del escritorio detras de los iconos.
unsafe fn find_desktop_host() -> Result<DesktopHost, String> {
    let progman_cls = wide("Progman");
    let progman = FindWindowW(progman_cls.as_ptr(), std::ptr::null());
    if progman.is_null() {
        return Err("No se encontro la ventana Progman del escritorio.".to_string());
    }

    let mut res: usize = 0;
    SendMessageTimeoutW(
        progman,
        0x052C,
        0xD,
        0x1,
        SMTO_NORMAL,
        1000,
        &mut res as *mut usize,
    );

    // Windows 11 24H2/26H2: SHELLDLL_DefView es hijo directo de Progman.
    // Con el contexto UNAWARE en la ventana hija, DWM la compone justo detras de SHELLDLL_DefView.
    let def_cls = wide("SHELLDLL_DefView");
    let defview = FindWindowExW(progman, std::ptr::null_mut(), def_cls.as_ptr(), std::ptr::null());
    if !defview.is_null() {
        return Ok(DesktopHost {
            parent: progman,
            insert_after: defview,
        });
    }

    // Windows 10 / 11 <= 23H2: WorkerW hermano detras del WorkerW con SHELLDLL_DefView.
    let mut worker: HWND = std::ptr::null_mut();
    EnumWindows(Some(enum_worker_proc), &mut worker as *mut HWND as LPARAM);
    if !worker.is_null() {
        return Ok(DesktopHost {
            parent: worker,
            insert_after: HWND_TOP,
        });
    }

    Err("No se pudo localizar la capa WorkerW del escritorio.".to_string())
}

unsafe extern "system" fn enum_mon_proc(
    _hmon: HMONITOR,
    _hdc: HDC,
    lprc: LPRECT,
    lparam: LPARAM,
) -> BOOL {
    let vec = &mut *(lparam as *mut Vec<RECT>);
    vec.push(*lprc);
    TRUE
}

/// Obtiene los rectangulos de monitores en coordenadas cliente de `host_parent`
/// (en el mismo espacio DPI del proceso).
unsafe fn monitor_client_rects(host_parent: HWND) -> Vec<RECT> {
    let mut rects: Vec<RECT> = Vec::new();
    EnumDisplayMonitors(
        std::ptr::null_mut(),
        std::ptr::null(),
        Some(enum_mon_proc),
        &mut rects as *mut Vec<RECT> as LPARAM,
    );
    for r in &mut rects {
        MapWindowPoints(
            std::ptr::null_mut(),
            host_parent,
            r as *mut RECT as *mut POINT,
            2,
        );
    }
    rects
}

/// Empareja cada monitor de IDesktopWallpaper (coordenadas fisicas) con el rectangulo
/// cliente de EnumDisplayMonitors usando posicion relativa normalizada.
fn match_monitor_rect(
    mon: &Monitor,
    all_mons: &[Monitor],
    client_rects: &[RECT],
) -> Option<RECT> {
    if client_rects.is_empty() {
        return None;
    }
    if all_mons.len() == 1 || client_rects.len() == 1 {
        return Some(client_rects[0]);
    }
    let min_x = all_mons.iter().map(|m| m.rect.0).min().unwrap_or(0) as f64;
    let min_y = all_mons.iter().map(|m| m.rect.1).min().unwrap_or(0) as f64;
    let max_x = all_mons.iter().map(|m| m.rect.2).max().unwrap_or(1) as f64;
    let max_y = all_mons.iter().map(|m| m.rect.3).max().unwrap_or(1) as f64;
    let mw = (max_x - min_x).max(1.0);
    let mh = (max_y - min_y).max(1.0);
    let mcx = ((mon.rect.0 + mon.rect.2) as f64 * 0.5 - min_x) / mw;
    let mcy = ((mon.rect.1 + mon.rect.3) as f64 * 0.5 - min_y) / mh;

    let cmin_x = client_rects.iter().map(|r| r.left).min().unwrap_or(0) as f64;
    let cmin_y = client_rects.iter().map(|r| r.top).min().unwrap_or(0) as f64;
    let cmax_x = client_rects.iter().map(|r| r.right).max().unwrap_or(1) as f64;
    let cmax_y = client_rects.iter().map(|r| r.bottom).max().unwrap_or(1) as f64;
    let cw = (cmax_x - cmin_x).max(1.0);
    let ch = (cmax_y - cmin_y).max(1.0);

    client_rects
        .iter()
        .copied()
        .min_by(|a, b| {
            let acx = ((a.left + a.right) as f64 * 0.5 - cmin_x) / cw;
            let acy = ((a.top + a.bottom) as f64 * 0.5 - cmin_y) / ch;
            let bcx = ((b.left + b.right) as f64 * 0.5 - cmin_x) / cw;
            let bcy = ((b.top + b.bottom) as f64 * 0.5 - cmin_y) / ch;
            let da = (acx - mcx).powi(2) + (acy - mcy).powi(2);
            let db = (bcx - mcx).powi(2) + (bcy - mcy).powi(2);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);

            let mem_dc = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            let old_bmp = SelectObject(mem_dc, bmp as *mut c_void);

            let black = CreateSolidBrush(0);
            FillRect(mem_dc, &rc, black);
            DeleteObject(black as *mut c_void);

            let (host_parent, monitors, all_target, per_mon) = state()
                .lock()
                .map(|s| {
                    (
                        s.host_parent as HWND,
                        s.monitors.clone(),
                        s.all_target.clone(),
                        s.per_monitor.clone(),
                    )
                })
                .unwrap_or((std::ptr::null_mut(), Vec::new(), None, HashMap::new()));

            if let Some(LayerItem {
                path,
                pos: Position::Span,
            }) = all_target
            {
                preview::draw_image_mode(mem_dc, &rc, &path, DrawMode::Fill);
            } else {
                let client_rects = if !host_parent.is_null() {
                    monitor_client_rects(host_parent)
                } else {
                    Vec::new()
                };

                if monitors.is_empty() || client_rects.is_empty() {
                    if let Some(item) = all_target {
                        preview::draw_image_mode(mem_dc, &rc, &item.path, to_draw_mode(item.pos));
                    }
                } else {
                    for m in &monitors {
                        let chosen = per_mon.get(&m.id).or(all_target.as_ref());
                        let Some(item) = chosen else {
                            continue;
                        };
                        let Some(mon_rc) = match_monitor_rect(m, &monitors, &client_rects) else {
                            continue;
                        };
                        if mon_rc.right <= mon_rc.left || mon_rc.bottom <= mon_rc.top {
                            continue;
                        }
                        let saved = SaveDC(mem_dc);
                        IntersectClipRect(
                            mem_dc,
                            mon_rc.left,
                            mon_rc.top,
                            mon_rc.right,
                            mon_rc.bottom,
                        );
                        preview::draw_image_mode(mem_dc, &mon_rc, &item.path, to_draw_mode(item.pos));
                        RestoreDC(mem_dc, saved);
                    }
                }
            }

            BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(bmp as *mut c_void);
            DeleteDC(mem_dc);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn ensure_overlay_window() -> Result<HWND, String> {
    if let Ok(st) = state().lock() {
        if st.hwnd != 0 && IsWindow(st.hwnd as HWND) != 0 {
            return Ok(st.hwnd as HWND);
        }
    }

    let cls_name = wide("WallpaperSetterOverlay");
    let hinst = GetModuleHandleW(std::ptr::null());
    CLASS_REG.get_or_init(|| {
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc) != 0
    });

    let host = find_desktop_host()?;
    let mut parent_rc: RECT = std::mem::zeroed();
    GetClientRect(host.parent, &mut parent_rc);
    let vw = (parent_rc.right - parent_rc.left).max(1);
    let vh = (parent_rc.bottom - parent_rc.top).max(1);

    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        cls_name.as_ptr(),
        wide("").as_ptr(),
        WS_POPUP | WS_CLIPSIBLINGS,
        0,
        0,
        vw,
        vh,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinst,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        let err = std::io::Error::last_os_error();
        return Err(format!("No se pudo crear la ventana de capa: {err}"));
    }
    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);

    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    SetWindowLongPtrW(
        hwnd,
        GWL_STYLE,
        ((style & !WS_POPUP) | WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS) as isize,
    );
    if SetParent(hwnd, host.parent).is_null() {
        let err = std::io::Error::last_os_error();
        DestroyWindow(hwnd);
        return Err(format!("No se pudo adjuntar la capa al escritorio: {err}"));
    }

    SetWindowPos(
        hwnd,
        host.insert_after,
        0,
        0,
        vw,
        vh,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );

    if let Ok(mut st) = state().lock() {
        st.hwnd = hwnd as usize;
        st.host_parent = host.parent as usize;
    }
    Ok(hwnd)
}

/// Aplica una imagen en la capa visual por encima del fondo del sistema.
pub fn apply_overlay(
    monitors: &[Monitor],
    monitor_id: Option<&str>,
    image: &Path,
    pos: Position,
) -> Result<(), String> {
    if !image.exists() {
        return Err(format!("El archivo no existe: {}", image.display()));
    }

    let hwnd = unsafe { with_unaware_dpi(|| ensure_overlay_window())? };
    if let Ok(mut st) = state().lock() {
        st.monitors = monitors.to_vec();
        let item = LayerItem {
            path: image.to_path_buf(),
            pos,
        };
        match monitor_id {
            Some(id) => {
                st.per_monitor.insert(id.to_string(), item);
            }
            None => {
                st.per_monitor.clear();
                st.all_target = Some(item);
            }
        }
    }

    unsafe {
        with_unaware_dpi(|| -> Result<(), String> {
            let host = find_desktop_host()?;
            let mut parent_rc: RECT = std::mem::zeroed();
            GetClientRect(host.parent, &mut parent_rc);
            let vw = (parent_rc.right - parent_rc.left).max(1);
            let vh = (parent_rc.bottom - parent_rc.top).max(1);
            SetWindowPos(
                hwnd,
                host.insert_after,
                0,
                0,
                vw,
                vh,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );

            // Limita la region visible solo a los monitores con imagen asignada.
            let (monitors, all_target, per_mon) = state()
                .lock()
                .map(|s| (s.monitors.clone(), s.all_target.clone(), s.per_monitor.clone()))
                .unwrap_or_default();
            if all_target.is_some() {
                SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
            } else {
                let client_rects = monitor_client_rects(host.parent);
                let combined = CreateRectRgn(0, 0, 0, 0);
                for m in &monitors {
                    if per_mon.contains_key(&m.id) {
                        if let Some(mr) = match_monitor_rect(m, &monitors, &client_rects) {
                            let rgn = CreateRectRgn(mr.left, mr.top, mr.right, mr.bottom);
                            CombineRgn(combined, combined, rgn, RGN_OR);
                            DeleteObject(rgn as *mut c_void);
                        }
                    }
                }
                SetWindowRgn(hwnd, combined, 1);
            }

            InvalidateRect(hwnd, std::ptr::null(), 1);
            Ok(())
        })?;
    }

    Ok(())
}

/// Elimina la capa visual y restaura la visibilidad del fondo nativo.
pub fn clear_overlay() {
    let hwnd = {
        let Ok(mut st) = state().lock() else {
            return;
        };
        st.all_target = None;
        st.per_monitor.clear();
        let h = st.hwnd;
        st.hwnd = 0;
        st.host_parent = 0;
        h
    };
    if hwnd != 0 {
        unsafe {
            if IsWindow(hwnd as HWND) != 0 {
                DestroyWindow(hwnd as HWND);
            }
        }
    }
}

pub fn is_overlay_active() -> bool {
    state()
        .lock()
        .map(|s| s.hwnd != 0 && unsafe { IsWindow(s.hwnd as HWND) != 0 })
        .unwrap_or(false)
}
