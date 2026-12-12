//! Carga y dibujado de vista previa de imagenes usando GDI+ (`gdiplus.dll`) dinamico.
//! Soporta JPG, PNG, BMP, GIF y TIFF sin dependencias externas ni librerias de enlace.

use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

use winapi::shared::minwindef::{BOOL, TRUE};
use winapi::shared::windef::{HDC, RECT};
use winapi::um::libloaderapi::{GetProcAddress, LoadLibraryW};

#[repr(C)]
struct GdiplusStartupInput {
    gdiplus_version: u32,
    debug_event_callback: *const c_void,
    suppress_background_thread: BOOL,
    suppress_external_codecs: BOOL,
}

type FnStartup = unsafe extern "system" fn(*mut usize, *const GdiplusStartupInput, *mut c_void) -> i32;
type FnLoadImage = unsafe extern "system" fn(*const u16, *mut *mut c_void) -> i32;
type FnDisposeImage = unsafe extern "system" fn(*mut c_void) -> i32;
type FnGetDim = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type FnCreateFromHdc = unsafe extern "system" fn(HDC, *mut *mut c_void) -> i32;
type FnDeleteGraphics = unsafe extern "system" fn(*mut c_void) -> i32;
type FnSetInterp = unsafe extern "system" fn(*mut c_void, i32) -> i32;
type FnDrawImageRectI =
    unsafe extern "system" fn(*mut c_void, *mut c_void, i32, i32, i32, i32) -> i32;

struct GdipApi {
    load_image: FnLoadImage,
    dispose_image: FnDisposeImage,
    get_width: FnGetDim,
    get_height: FnGetDim,
    create_from_hdc: FnCreateFromHdc,
    delete_graphics: FnDeleteGraphics,
    set_interp: FnSetInterp,
    draw_image_rect_i: FnDrawImageRectI,
}

unsafe impl Send for GdipApi {}
unsafe impl Sync for GdipApi {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn api() -> Option<&'static GdipApi> {
    static API: OnceLock<Option<GdipApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryW(wide("gdiplus.dll").as_ptr());
        if lib.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let p = GetProcAddress(lib, concat!($name, "\0").as_ptr() as *const i8);
                if p.is_null() {
                    return None;
                }
                std::mem::transmute::<_, $ty>(p)
            }};
        }

        let startup: FnStartup = sym!("GdiplusStartup", FnStartup);
        let mut token: usize = 0;
        let input = GdiplusStartupInput {
            gdiplus_version: 1,
            debug_event_callback: std::ptr::null(),
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        if startup(&mut token, &input, std::ptr::null_mut()) != 0 {
            return None;
        }
        let _ = TRUE;

        Some(GdipApi {
            load_image: sym!("GdipLoadImageFromFile", FnLoadImage),
            dispose_image: sym!("GdipDisposeImage", FnDisposeImage),
            get_width: sym!("GdipGetImageWidth", FnGetDim),
            get_height: sym!("GdipGetImageHeight", FnGetDim),
            create_from_hdc: sym!("GdipCreateFromHDC", FnCreateFromHdc),
            delete_graphics: sym!("GdipDeleteGraphics", FnDeleteGraphics),
            set_interp: sym!("GdipSetInterpolationMode", FnSetInterp),
            draw_image_rect_i: sym!("GdipDrawImageRectI", FnDrawImageRectI),
        })
    })
    .as_ref()
}

/// Dibuja la imagen centrada y ajustada proporcionalmente dentro de `rect`.
/// Devuelve las dimensiones originales `(ancho, alto)` si tuvo exito.
pub unsafe fn draw_preview(hdc: HDC, rect: &RECT, path: &Path) -> Option<(u32, u32)> {
    draw_image_mode(hdc, rect, path, DrawMode::Fit)
}

/// Obtiene las dimensiones `(ancho, alto)` de una imagen sin dibujarla.
pub fn get_image_dimensions(path: &Path) -> Option<(u32, u32)> {
    unsafe {
        let g = api()?;
        let wpath = wide(&path.to_string_lossy());
        let mut img: *mut c_void = std::ptr::null_mut();
        if (g.load_image)(wpath.as_ptr(), &mut img) != 0 || img.is_null() {
            return None;
        }
        let mut iw = 0u32;
        let mut ih = 0u32;
        (g.get_width)(img, &mut iw);
        (g.get_height)(img, &mut ih);
        (g.dispose_image)(img);
        if iw > 0 && ih > 0 {
            Some((iw, ih))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
pub enum DrawMode {
    Fill,
    Fit,
    Stretch,
    Tile,
    Center,
}

/// Dibuja una imagen dentro de `rect` segun el modo de ajuste indicado.
pub unsafe fn draw_image_mode(
    hdc: HDC,
    rect: &RECT,
    path: &Path,
    mode: DrawMode,
) -> Option<(u32, u32)> {
    let g = api()?;
    let wpath = wide(&path.to_string_lossy());
    let mut img: *mut c_void = std::ptr::null_mut();
    if (g.load_image)(wpath.as_ptr(), &mut img) != 0 || img.is_null() {
        return None;
    }

    let mut iw = 0u32;
    let mut ih = 0u32;
    (g.get_width)(img, &mut iw);
    (g.get_height)(img, &mut ih);

    if iw > 0 && ih > 0 {
        let box_w = (rect.right - rect.left).max(1) as f64;
        let box_h = (rect.bottom - rect.top).max(1) as f64;

        let mut gfx: *mut c_void = std::ptr::null_mut();
        if (g.create_from_hdc)(hdc, &mut gfx) == 0 && !gfx.is_null() {
            (g.set_interp)(gfx, 7); // HighQualityBicubic

            match mode {
                DrawMode::Fit => {
                    let scale = (box_w / iw as f64).min(box_h / ih as f64);
                    let dw = (iw as f64 * scale).round() as i32;
                    let dh = (ih as f64 * scale).round() as i32;
                    let dx = rect.left + ((box_w as i32 - dw) / 2);
                    let dy = rect.top + ((box_h as i32 - dh) / 2);
                    (g.draw_image_rect_i)(gfx, img, dx, dy, dw, dh);
                }
                DrawMode::Fill => {
                    let scale = (box_w / iw as f64).max(box_h / ih as f64);
                    let dw = (iw as f64 * scale).round() as i32;
                    let dh = (ih as f64 * scale).round() as i32;
                    let dx = rect.left + ((box_w as i32 - dw) / 2);
                    let dy = rect.top + ((box_h as i32 - dh) / 2);
                    (g.draw_image_rect_i)(gfx, img, dx, dy, dw, dh);
                }
                DrawMode::Stretch => {
                    (g.draw_image_rect_i)(gfx, img, rect.left, rect.top, box_w as i32, box_h as i32);
                }
                DrawMode::Center => {
                    let dx = rect.left + ((box_w as i32 - iw as i32) / 2);
                    let dy = rect.top + ((box_h as i32 - ih as i32) / 2);
                    (g.draw_image_rect_i)(gfx, img, dx, dy, iw as i32, ih as i32);
                }
                DrawMode::Tile => {
                    let mut y = rect.top;
                    while y < rect.bottom {
                        let mut x = rect.left;
                        while x < rect.right {
                            (g.draw_image_rect_i)(gfx, img, x, y, iw as i32, ih as i32);
                            x += iw as i32;
                        }
                        y += ih as i32;
                    }
                }
            }

            (g.delete_graphics)(gfx);
        }
    }

    (g.dispose_image)(img);
    if iw > 0 && ih > 0 {
        Some((iw, ih))
    } else {
        None
    }
}
