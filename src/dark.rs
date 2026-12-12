//! Tema oscuro moderno estilo Fluent para la interfaz Win32.
//!
//! - Barra de titulo oscura (DWM).
//! - Tarjetas con bordes redondeados y paleta oscura coherente.
//! - Botones owner-drawn (`BS_OWNERDRAW`) con colores de acento y estado deshabilitado.
//! - Banner de estado de directiva AD (ambito/advertencia o listo).
//! - Area de vista previa de imagen pintada con GDI+.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use winapi::ctypes::c_void;
use winapi::shared::minwindef::{BOOL, DWORD, LPARAM, LRESULT, TRUE, UINT, WPARAM};
use winapi::shared::windef::{COLORREF, HBRUSH, HDC, HFONT, HWND, POINT, RECT};
use winapi::um::commctrl::{DefSubclassProc, SetWindowSubclass};
use winapi::um::dwmapi::DwmSetWindowAttribute;
use winapi::um::libloaderapi::{GetProcAddress, LoadLibraryW};
use winapi::um::uxtheme::SetWindowTheme;
use winapi::um::wingdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, RoundRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
};
use winapi::um::winuser::{
    AdjustWindowRectEx, DefWindowProcW, DrawTextW, FillRect, GetClientRect, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, InvalidateRect, MapWindowPoints,
    RedrawWindow, SendMessageW, SetWindowLongPtrW, SetWindowPos, BS_OWNERDRAW, DRAWITEMSTRUCT,
    DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, GWL_EXSTYLE, GWL_STYLE, ODS_DISABLED,
    ODS_SELECTED, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND,
    WM_NCCALCSIZE, WM_NCPAINT, WM_SETFONT,
};

use crate::preview;
use crate::App;

// COLORREF = 0x00BBGGRR
const C_BG: COLORREF = 0x001B_1818; // #18181B
const C_CARD: COLORREF = 0x0027_2222; // #222227
const C_CARD_BORDER: COLORREF = 0x003A_3232; // #32323A
const C_PANEL: COLORREF = 0x0032_2A2A; // #2A2A32
const C_TEXT: COLORREF = 0x00F6_F4F4; // #F4F4F6
const C_MUTED: COLORREF = 0x00AA_A1A1; // #A1A1AA

const C_ACCENT: COLORREF = 0x00EB_6325; // #2563EB
const C_ACCENT_PRESS: COLORREF = 0x00D8_4E1D; // #1D4ED8
const C_BTN: COLORREF = 0x0038_302E; // #2E3038
const C_BTN_PRESS: COLORREF = 0x002B_2524; // #24252B
const C_BTN_BORDER: COLORREF = 0x004B_4240; // #40424B
const C_DANGER: COLORREF = 0x0026_26DC; // #DC2626
const C_DANGER_PRESS: COLORREF = 0x001C_1CB9; // #B91C1C
const C_DISABLED_BG: COLORREF = 0x0028_2424;
const C_DISABLED_TEXT: COLORREF = 0x0075_6E6E;

const C_WARN_BG: COLORREF = 0x0015_2633;
const C_WARN_BORDER: COLORREF = 0x000B_9EF5;
const C_WARN_TEXT: COLORREF = 0x0077_D3FC;

const C_OK_BG: COLORREF = 0x0020_2D19;
const C_OK_BORDER: COLORREF = 0x005E_B910;
const C_OK_TEXT: COLORREF = 0x0099_EF6E;

const DWMWA_USE_IMMERSIVE_DARK_MODE: DWORD = 20;
const WM_DPICHANGED: UINT = 0x02E0;

#[derive(Clone, Copy)]
enum FontRole {
    Title,
    Section,
    Body,
    Small,
}

#[derive(Clone, Copy)]
struct BaseCtrl {
    hwnd: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: FontRole,
}

#[derive(Default)]
struct ThemeState {
    gpo_active: bool,
    preview_path: Option<PathBuf>,
    lbl_subtitle: usize,
    lbl_gpo: usize,
    lbl_status: usize,
    lbl_preview_info: usize,
    card_labels: Vec<usize>,
    btn_apply: usize,
    btn_stop: usize,
    preview_box: usize,
    base_ctrls: Vec<BaseCtrl>,
    fonts: [usize; 4],
}

static STATE: OnceLock<Mutex<ThemeState>> = OnceLock::new();

fn state() -> &'static Mutex<ThemeState> {
    STATE.get_or_init(|| Mutex::new(ThemeState::default()))
}

pub fn set_gpo_banner_state(active: bool) {
    if let Ok(mut st) = state().lock() {
        st.gpo_active = active;
    }
}

pub fn set_preview_image(app: &App, path: Option<PathBuf>) {
    if let Ok(mut st) = state().lock() {
        st.preview_path = path;
    }
    if let Some(hwnd) = app.preview_box.handle.hwnd() {
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let lib = LoadLibraryW(wide("user32.dll").as_ptr());
        if lib.is_null() {
            return;
        }
        let proc = GetProcAddress(lib, b"SetProcessDpiAwarenessContext\0".as_ptr() as *const i8);
        if !proc.is_null() {
            let f: extern "system" fn(isize) -> BOOL = std::mem::transmute(proc);
            f(-4); // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
        }
    }
}

unsafe fn get_dpi(hwnd: HWND) -> u32 {
    let lib = LoadLibraryW(wide("user32.dll").as_ptr());
    if !lib.is_null() {
        let proc = GetProcAddress(lib, b"GetDpiForWindow\0".as_ptr() as *const i8);
        if !proc.is_null() {
            let f: extern "system" fn(HWND) -> UINT = std::mem::transmute(proc);
            let d = f(hwnd);
            if d >= 96 {
                return d;
            }
        }
    }
    96
}

unsafe fn make_font(px_96: i32, semibold: bool, dpi: u32) -> HFONT {
    let h = -((px_96 as f64 * dpi as f64 / 96.0).round() as i32);
    let weight = if semibold { FW_SEMIBOLD } else { FW_NORMAL };
    let fam = wide("Segoe UI");
    CreateFontW(
        h,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        (DEFAULT_PITCH | FF_DONTCARE) as u32,
        fam.as_ptr(),
    )
}

unsafe fn rescale_layout(dpi: u32) {
    let new_fonts = [
        make_font(24, true, dpi) as usize,
        make_font(16, true, dpi) as usize,
        make_font(15, false, dpi) as usize,
        make_font(13, false, dpi) as usize,
    ];

    let (ctrls, old_fonts) = {
        let Ok(mut st) = state().lock() else {
            return;
        };
        let old = st.fonts;
        st.fonts = new_fonts;
        (st.base_ctrls.clone(), old)
    };

    let scale = dpi as f64 / 96.0;
    for c in ctrls {
        let hwnd = c.hwnd as HWND;
        let x = (c.x as f64 * scale).round() as i32;
        let y = (c.y as f64 * scale).round() as i32;
        let w = (c.w as f64 * scale).round() as i32;
        let h = (c.h as f64 * scale).round() as i32;
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        let fi = match c.font {
            FontRole::Title => 0,
            FontRole::Section => 1,
            FontRole::Body => 2,
            FontRole::Small => 3,
        };
        SendMessageW(hwnd, WM_SETFONT, new_fonts[fi], 1);
    }

    for f in old_fonts {
        if f != 0 {
            DeleteObject(f as *mut c_void);
        }
    }
}

fn bg_brush() -> HBRUSH {
    static B: OnceLock<usize> = OnceLock::new();
    *B.get_or_init(|| unsafe { CreateSolidBrush(C_BG) as usize }) as HBRUSH
}

fn card_brush() -> HBRUSH {
    static B: OnceLock<usize> = OnceLock::new();
    *B.get_or_init(|| unsafe { CreateSolidBrush(C_CARD) as usize }) as HBRUSH
}

fn panel_brush() -> HBRUSH {
    static B: OnceLock<usize> = OnceLock::new();
    *B.get_or_init(|| unsafe { CreateSolidBrush(C_PANEL) as usize }) as HBRUSH
}

fn warn_brush() -> HBRUSH {
    static B: OnceLock<usize> = OnceLock::new();
    *B.get_or_init(|| unsafe { CreateSolidBrush(C_WARN_BG) as usize }) as HBRUSH
}

fn ok_brush() -> HBRUSH {
    static B: OnceLock<usize> = OnceLock::new();
    *B.get_or_init(|| unsafe { CreateSolidBrush(C_OK_BG) as usize }) as HBRUSH
}

unsafe fn draw_round_box(hdc: HDC, l: i32, t: i32, r: i32, b: i32, fill: COLORREF, border: COLORREF, radius: i32) {
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID as i32, 1, border);
    let old_br = SelectObject(hdc, br as *mut c_void);
    let old_pen = SelectObject(hdc, pen as *mut c_void);
    RoundRect(hdc, l, t, r, b, radius, radius);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(br as *mut c_void);
    DeleteObject(pen as *mut c_void);
}

unsafe fn draw_owner_button(dis: &DRAWITEMSTRUCT, is_primary: bool, is_danger: bool) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let disabled = (dis.itemState & ODS_DISABLED) != 0;
    let selected = (dis.itemState & ODS_SELECTED) != 0;

    // Limpia esquinas exteriores con el fondo de la tarjeta.
    FillRect(hdc, &rc, card_brush());

    let (fill, border, text_col) = if disabled {
        (C_DISABLED_BG, C_CARD_BORDER, C_DISABLED_TEXT)
    } else if is_primary {
        let bg = if selected { C_ACCENT_PRESS } else { C_ACCENT };
        (bg, bg, C_TEXT)
    } else if is_danger {
        let bg = if selected { C_DANGER_PRESS } else { C_DANGER };
        (bg, bg, C_TEXT)
    } else {
        let bg = if selected { C_BTN_PRESS } else { C_BTN };
        (bg, C_BTN_BORDER, C_TEXT)
    };

    draw_round_box(hdc, rc.left, rc.top, rc.right, rc.bottom, fill, border, 8);

    let len = GetWindowTextLengthW(dis.hwndItem);
    if len > 0 {
        let mut buf = vec![0u16; (len + 1) as usize];
        GetWindowTextW(dis.hwndItem, buf.as_mut_ptr(), len + 1);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, text_col);
        let mut text_rc = rc;
        text_rc.left += 6;
        text_rc.right -= 6;
        DrawTextW(
            hdc,
            buf.as_mut_ptr(),
            len,
            &mut text_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }
}

unsafe fn draw_preview_box(dis: &DRAWITEMSTRUCT) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    draw_round_box(hdc, rc.left, rc.top, rc.right, rc.bottom, C_PANEL, C_CARD_BORDER, 8);

    let path_opt = state().lock().ok().and_then(|s| s.preview_path.clone());
    let mut inner = RECT {
        left: rc.left + 8,
        top: rc.top + 8,
        right: rc.right - 8,
        bottom: rc.bottom - 8,
    };

    if let Some(ref path) = path_opt {
        if preview::draw_preview(hdc, &inner, path).is_some() {
            return;
        }
    }

    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, C_MUTED);
    let msg = wide("Selecciona una imagen\npara ver la vista previa");
    DrawTextW(
        hdc,
        msg.as_ptr(),
        -1,
        &mut inner,
        DT_CENTER | DT_VCENTER,
    );
}

/// Subclase para etiquetas STATIC: anula WM_NCCALCSIZE/WM_NCPAINT de NWG que
/// pintan franjas blancas con COLOR_WINDOW al reescalar fuentes por DPI.
unsafe extern "system" fn label_subclass_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE | WM_NCPAINT => DefWindowProcW(hwnd, msg, wparam, lparam),
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

/// Subclase de la ventana: pinta tarjetas, banner, botones owner-drawn y textos en oscuro.
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            let hdc = wparam as HDC;
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            FillRect(hdc, &rc, bg_brush());

            let gpo = state().lock().map(|s| s.gpo_active).unwrap_or(false);
            let scale = get_dpi(hwnd) as f64 / 96.0;
            let s = |v: i32| (v as f64 * scale).round() as i32;

            if gpo {
                draw_round_box(hdc, s(20), s(72), s(800), s(108), C_WARN_BG, C_WARN_BORDER, s(10));
            } else {
                draw_round_box(hdc, s(20), s(72), s(800), s(108), C_OK_BG, C_OK_BORDER, s(10));
            }

            // Tarjeta izquierda superior: Pantalla y Ajuste
            draw_round_box(hdc, s(20), s(120), s(412), s(250), C_CARD, C_CARD_BORDER, s(12));
            // Tarjeta izquierda inferior: Imagenes
            draw_round_box(hdc, s(20), s(262), s(412), s(606), C_CARD, C_CARD_BORDER, s(12));
            // Tarjeta derecha superior: Vista previa
            draw_round_box(hdc, s(426), s(120), s(800), s(394), C_CARD, C_CARD_BORDER, s(12));
            // Tarjeta derecha inferior: Rotacion y Acciones
            draw_round_box(hdc, s(426), s(406), s(800), s(606), C_CARD, C_CARD_BORDER, s(12));

            1
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            let suggested = &*(lparam as *const RECT);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            rescale_layout(new_dpi);
            RedrawWindow(
                hwnd,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
            0
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            let ctrl = dis.hwndItem as usize;
            let (is_primary, is_danger, is_preview) = state()
                .lock()
                .map(|s| {
                    (
                        ctrl == s.btn_apply,
                        ctrl == s.btn_stop,
                        ctrl == s.preview_box,
                    )
                })
                .unwrap_or((false, false, false));

            if is_preview {
                draw_preview_box(dis);
                return 1;
            }
            draw_owner_button(dis, is_primary, is_danger);
            1
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let ctrl = lparam as usize;
            let (is_gpo, gpo_active, is_muted, is_card_lbl) = state()
                .lock()
                .map(|s| {
                    (
                        ctrl == s.lbl_gpo,
                        s.gpo_active,
                        ctrl == s.lbl_subtitle
                            || ctrl == s.lbl_status
                            || ctrl == s.lbl_preview_info,
                        s.card_labels.contains(&ctrl),
                    )
                })
                .unwrap_or((false, false, false, false));

            if is_gpo {
                SetBkMode(hdc, TRANSPARENT as i32);
                if gpo_active {
                    SetTextColor(hdc, C_WARN_TEXT);
                    SetBkColor(hdc, C_WARN_BG);
                    return warn_brush() as LRESULT;
                } else {
                    SetTextColor(hdc, C_OK_TEXT);
                    SetBkColor(hdc, C_OK_BG);
                    return ok_brush() as LRESULT;
                }
            }

            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, if is_muted { C_MUTED } else { C_TEXT });
            if is_card_lbl {
                SetBkColor(hdc, C_CARD);
                card_brush() as LRESULT
            } else {
                SetBkColor(hdc, C_BG);
                bg_brush() as LRESULT
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            SetTextColor(hdc, C_TEXT);
            SetBkColor(hdc, C_PANEL);
            panel_brush() as LRESULT
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

/// Activa el modo oscuro de la app (uxtheme ordinal 135).
unsafe fn set_preferred_app_mode(mode: i32) {
    let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    let proc = GetProcAddress(lib, 135 as *const i8);
    if !proc.is_null() {
        let f: extern "system" fn(i32) -> i32 = std::mem::transmute(proc);
        f(mode);
    }
}

unsafe fn allow_dark_for_window(hwnd: HWND) {
    let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    let proc = GetProcAddress(lib, 133 as *const i8);
    if !proc.is_null() {
        let f: extern "system" fn(HWND, BOOL) -> BOOL = std::mem::transmute(proc);
        f(hwnd, TRUE);
    }
}

unsafe fn make_owner_draw(hwnd: HWND) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !0xF) | (BS_OWNERDRAW as isize));
}

pub fn apply_dark_theme(app: &App) {
    unsafe {
        set_preferred_app_mode(2); // ForceDark

        let Some(win) = app.window.handle.hwnd() else {
            return;
        };

        allow_dark_for_window(win);
        let dark: BOOL = TRUE;
        DwmSetWindowAttribute(
            win,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as DWORD,
        );

        if let Ok(mut st) = state().lock() {
            let capture = |h_opt: Option<HWND>, font: FontRole| -> Option<BaseCtrl> {
                let h = h_opt?;
                let mut rc: RECT = std::mem::zeroed();
                GetWindowRect(h, &mut rc);
                MapWindowPoints(std::ptr::null_mut(), win, &mut rc as *mut RECT as *mut POINT, 2);
                Some(BaseCtrl {
                    hwnd: h as usize,
                    x: rc.left,
                    y: rc.top,
                    w: rc.right - rc.left,
                    h: rc.bottom - rc.top,
                    font,
                })
            };

            st.base_ctrls = [
                capture(app.lbl_title.handle.hwnd(), FontRole::Title),
                capture(app.lbl_subtitle.handle.hwnd(), FontRole::Small),
                capture(app.lbl_gpo.handle.hwnd(), FontRole::Small),
                capture(app.lbl_sec_screen.handle.hwnd(), FontRole::Section),
                capture(app.lbl_monitor.handle.hwnd(), FontRole::Body),
                capture(app.combo_monitor.handle.hwnd(), FontRole::Body),
                capture(app.btn_refresh.handle.hwnd(), FontRole::Body),
                capture(app.lbl_style.handle.hwnd(), FontRole::Body),
                capture(app.combo_style.handle.hwnd(), FontRole::Body),
                capture(app.lbl_images.handle.hwnd(), FontRole::Section),
                capture(app.list_images.handle.hwnd(), FontRole::Body),
                capture(app.btn_add.handle.hwnd(), FontRole::Body),
                capture(app.btn_remove.handle.hwnd(), FontRole::Body),
                capture(app.btn_clear.handle.hwnd(), FontRole::Body),
                capture(app.lbl_sec_preview.handle.hwnd(), FontRole::Section),
                capture(app.preview_box.handle.hwnd(), FontRole::Body),
                capture(app.lbl_preview_info.handle.hwnd(), FontRole::Small),
                capture(app.lbl_sec_actions.handle.hwnd(), FontRole::Section),
                capture(app.chk_overlay.handle.hwnd(), FontRole::Body),
                capture(app.btn_clear_overlay.handle.hwnd(), FontRole::Body),
                capture(app.chk_autostart.handle.hwnd(), FontRole::Body),
                capture(app.lbl_interval.handle.hwnd(), FontRole::Body),
                capture(app.input_interval.handle.hwnd(), FontRole::Body),
                capture(app.lbl_min.handle.hwnd(), FontRole::Body),
                capture(app.btn_apply.handle.hwnd(), FontRole::Body),
                capture(app.btn_start.handle.hwnd(), FontRole::Body),
                capture(app.btn_stop.handle.hwnd(), FontRole::Body),
                capture(app.lbl_status.handle.hwnd(), FontRole::Small),
            ]
            .into_iter()
            .flatten()
            .collect();

            st.lbl_subtitle = app.lbl_subtitle.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.lbl_gpo = app.lbl_gpo.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.lbl_status = app.lbl_status.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.lbl_preview_info = app.lbl_preview_info.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.btn_apply = app.btn_apply.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.btn_stop = app.btn_stop.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.preview_box = app.preview_box.handle.hwnd().map(|h| h as usize).unwrap_or(0);
            st.card_labels = [
                app.lbl_sec_screen.handle.hwnd(),
                app.lbl_monitor.handle.hwnd(),
                app.lbl_style.handle.hwnd(),
                app.lbl_images.handle.hwnd(),
                app.lbl_sec_preview.handle.hwnd(),
                app.lbl_preview_info.handle.hwnd(),
                app.lbl_sec_actions.handle.hwnd(),
                app.chk_overlay.handle.hwnd(),
                app.chk_autostart.handle.hwnd(),
                app.lbl_interval.handle.hwnd(),
                app.lbl_min.handle.hwnd(),
            ]
            .into_iter()
            .flatten()
            .map(|h| h as usize)
            .collect();
        }

        // Subclase para pintar tarjetas, banner y controles.
        SetWindowSubclass(win, Some(subclass_proc), 1, 0);

        // Anula WM_NCCALCSIZE/WM_NCPAINT de NWG en todas las etiquetas STATIC.
        let labels = [
            app.lbl_title.handle.hwnd(),
            app.lbl_subtitle.handle.hwnd(),
            app.lbl_gpo.handle.hwnd(),
            app.lbl_sec_screen.handle.hwnd(),
            app.lbl_monitor.handle.hwnd(),
            app.lbl_style.handle.hwnd(),
            app.lbl_images.handle.hwnd(),
            app.lbl_sec_preview.handle.hwnd(),
            app.lbl_preview_info.handle.hwnd(),
            app.lbl_sec_actions.handle.hwnd(),
            app.lbl_interval.handle.hwnd(),
            app.lbl_min.handle.hwnd(),
            app.lbl_status.handle.hwnd(),
        ];
        for h in labels.into_iter().flatten() {
            SetWindowSubclass(h, Some(label_subclass_proc), 2, 0);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        // Escala inicial segun el DPI del monitor donde abrio la ventana.
        let init_dpi = get_dpi(win);
        if init_dpi != 96 {
            let scale = init_dpi as f64 / 96.0;
            let mut wr = RECT {
                left: 0,
                top: 0,
                right: (820.0 * scale).round() as i32,
                bottom: (652.0 * scale).round() as i32,
            };
            let style = GetWindowLongPtrW(win, GWL_STYLE) as DWORD;
            let ex_style = GetWindowLongPtrW(win, GWL_EXSTYLE) as DWORD;
            AdjustWindowRectEx(&mut wr, style, 0, ex_style);
            SetWindowPos(
                win,
                std::ptr::null_mut(),
                0,
                0,
                wr.right - wr.left,
                wr.bottom - wr.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            rescale_layout(init_dpi);
        }

        // Botones owner-drawn para estilo moderno con bordes redondeados.
        let owner_btns = [
            app.btn_refresh.handle.hwnd(),
            app.btn_add.handle.hwnd(),
            app.btn_remove.handle.hwnd(),
            app.btn_clear.handle.hwnd(),
            app.btn_clear_overlay.handle.hwnd(),
            app.btn_apply.handle.hwnd(),
            app.btn_start.handle.hwnd(),
            app.btn_stop.handle.hwnd(),
            app.preview_box.handle.hwnd(),
        ];
        for h in owner_btns.into_iter().flatten() {
            make_owner_draw(h);
        }

        for h in [app.chk_overlay.handle.hwnd(), app.chk_autostart.handle.hwnd()]
            .into_iter()
            .flatten()
        {
            let empty = wide("");
            SetWindowTheme(h, empty.as_ptr(), empty.as_ptr());
        }

        // Tema oscuro de los controles nativos restantes.
        let explorer = wide("DarkMode_Explorer");
        let cfd = wide("DarkMode_CFD");
        if let Some(h) = app.list_images.handle.hwnd() {
            SetWindowTheme(h, explorer.as_ptr(), std::ptr::null());
        }
        let cfd_ctrls = [
            app.combo_monitor.handle.hwnd(),
            app.combo_style.handle.hwnd(),
            app.input_interval.handle.hwnd(),
        ];
        for h in cfd_ctrls.into_iter().flatten() {
            SetWindowTheme(h, cfd.as_ptr(), std::ptr::null());
        }

        RedrawWindow(
            win,
            std::ptr::null(),
            std::ptr::null_mut(),
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}
