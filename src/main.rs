// App de escritorio (GUI Win32 nativa, tema oscuro Fluent) para gestionar fondos
// de pantalla en Windows por monitor, con vista previa, capa sobre escritorio,
// bandeja del sistema (system tray), inicio con Windows y rotacion.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod dark;
mod overlay;
mod preview;
mod wallpaper;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use native_windows_gui as nwg;

use config::{is_autostart_enabled, load_config, save_config, set_autostart, AppConfig};
use wallpaper::{
    check_gpo_policy, list_monitors, set_wallpaper, ApplyOutcome, Monitor, Position,
};

/// Estado mutable de la app.
#[derive(Default)]
struct State {
    monitors: Vec<Monitor>,
    images: Vec<PathBuf>,
    active_image: Option<PathBuf>,
    rotating: bool,
    idx: usize,
    secs_left: i64,
    interval_min: u32,
}

#[derive(Default)]
pub struct App {
    window: nwg::Window,
    font_title: nwg::Font,
    font_section: nwg::Font,
    font_body: nwg::Font,
    font_small: nwg::Font,

    tray_icon: nwg::Icon,
    tray: nwg::TrayNotification,
    tray_menu: nwg::Menu,
    tray_open: nwg::MenuItem,
    tray_exit: nwg::MenuItem,

    lbl_title: nwg::Label,
    lbl_subtitle: nwg::Label,
    lbl_gpo: nwg::Label,

    // Tarjeta: Pantalla y Ajuste
    lbl_sec_screen: nwg::Label,
    lbl_monitor: nwg::Label,
    combo_monitor: nwg::ComboBox<String>,
    btn_refresh: nwg::Button,
    lbl_style: nwg::Label,
    combo_style: nwg::ComboBox<String>,

    // Tarjeta: Imagenes
    lbl_images: nwg::Label,
    list_images: nwg::ListBox<String>,
    btn_add: nwg::Button,
    btn_remove: nwg::Button,
    btn_clear: nwg::Button,

    // Tarjeta: Vista previa
    lbl_sec_preview: nwg::Label,
    preview_box: nwg::Button,
    lbl_preview_info: nwg::Label,

    // Tarjeta: Rotacion y Acciones
    lbl_sec_actions: nwg::Label,
    chk_overlay: nwg::CheckBox,
    btn_clear_overlay: nwg::Button,
    chk_autostart: nwg::CheckBox,
    lbl_interval: nwg::Label,
    input_interval: nwg::TextInput,
    lbl_min: nwg::Label,
    btn_apply: nwg::Button,
    btn_start: nwg::Button,
    btn_stop: nwg::Button,

    lbl_status: nwg::Label,

    timer: nwg::AnimationTimer,

    state: RefCell<State>,
}

impl App {
    fn file_name(p: &std::path::Path) -> String {
        p.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.to_string_lossy().into_owned())
    }

    fn target_id(&self) -> Option<String> {
        let sel = self.combo_monitor.selection().unwrap_or(0);
        if sel == 0 {
            None
        } else {
            self.state.borrow().monitors.get(sel - 1).map(|m| m.id.clone())
        }
    }

    fn current_position(&self) -> Position {
        let sel = self.combo_style.selection().unwrap_or(0);
        Position::from_index(sel)
    }

    fn set_status(&self, s: &str) {
        self.lbl_status.set_text(s);
    }

    fn persist(&self) {
        let (images, active_image, rotating) = {
            let st = self.state.borrow();
            (st.images.clone(), st.active_image.clone(), st.rotating)
        };
        let cfg = AppConfig {
            monitor_idx: self.combo_monitor.selection().unwrap_or(0),
            style_idx: self.current_position().to_index(),
            interval_min: self.read_interval(),
            use_overlay: Some(self.use_overlay()),
            rotating,
            active_image,
            images,
        };
        save_config(&cfg);
    }

    fn hide_to_tray(&self) {
        self.window.set_visible(false);
        self.persist();
    }

    fn restore_from_tray(&self) {
        self.window.set_visible(true);
        self.window.restore();
        self.window.set_focus();
    }

    fn exit_app(&self) {
        self.timer.stop();
        self.persist();
        overlay::clear_overlay();
        nwg::stop_thread_dispatch();
    }

    fn toggle_autostart(&self) {
        let enabled = self.chk_autostart.check_state() == nwg::CheckBoxState::Checked;
        match set_autostart(enabled) {
            Ok(()) => {
                if enabled {
                    self.set_status("Inicio automatico con Windows activado (iniciara en bandeja).");
                } else {
                    self.set_status("Inicio automatico con Windows desactivado.");
                }
            }
            Err(e) => {
                self.chk_autostart.set_check_state(if enabled {
                    nwg::CheckBoxState::Unchecked
                } else {
                    nwg::CheckBoxState::Checked
                });
                self.set_status(&format!("Error al configurar inicio automatico: {e}"));
            }
        }
    }

    fn refresh_policy_banner(&self) {
        let policy = check_gpo_policy();
        if let Some(ref wp) = policy.enforced_wallpaper {
            let name = Self::file_name(std::path::Path::new(wp));
            dark::set_gpo_banner_state(true);
            self.lbl_gpo.set_text(&format!(
                "AD activa: fuerza \"{name}\"  —  Modo Capa activado para mostrar otro fondo"
            ));
        } else if policy.ui_blocked {
            dark::set_gpo_banner_state(false);
            self.lbl_gpo.set_text(
                "UI de Windows bloqueada por AD, sin fondo forzado • Listo para aplicar por API",
            );
        } else {
            dark::set_gpo_banner_state(false);
            self.lbl_gpo
                .set_text("Sin restricciones de Active Directory • Listo para aplicar por monitor");
        }
    }

    fn refresh_monitors(&self, select_idx: Option<usize>) {
        match list_monitors() {
            Ok(mons) => {
                let mut items = vec!["Todas las pantallas".to_string()];
                items.extend(mons.iter().map(|m| m.label.clone()));
                let sel = select_idx
                    .unwrap_or_else(|| self.combo_monitor.selection().unwrap_or(0))
                    .min(items.len().saturating_sub(1));
                self.combo_monitor.set_collection(items);
                self.combo_monitor.set_selection(Some(sel));
                self.set_status(&format!("{} monitor(es) detectado(s). Listo.", mons.len()));
                self.state.borrow_mut().monitors = mons;
            }
            Err(e) => self.set_status(&format!("Error detectando monitores: {e}")),
        }
    }

    fn update_preview_from_selection(&self) {
        let path = {
            let st = self.state.borrow();
            let sel = self.list_images.selection().unwrap_or(0);
            st.images.get(sel).cloned()
        };
        if let Some(ref p) = path {
            let name = Self::file_name(p);
            if let Some((w, h)) = preview::get_image_dimensions(p) {
                self.lbl_preview_info
                    .set_text(&format!("{name}  •  {w} × {h} px"));
            } else {
                self.lbl_preview_info.set_text(&name);
            }
        } else {
            self.lbl_preview_info.set_text("Sin imagen seleccionada");
        }
        dark::set_preview_image(self, path);
    }

    fn add_images(&self) {
        let mut dialog = nwg::FileDialog::default();
        if nwg::FileDialog::builder()
            .title("Elige una o varias imagenes")
            .action(nwg::FileDialogAction::Open)
            .multiselect(true)
            .filters("Imagenes(*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff)")
            .build(&mut dialog)
            .is_err()
        {
            return;
        }
        if dialog.run(Some(&self.window)) {
            if let Ok(items) = dialog.get_selected_items() {
                let mut added = 0;
                {
                    let mut st = self.state.borrow_mut();
                    for it in items {
                        let p = PathBuf::from(it);
                        if !st.images.contains(&p) {
                            st.images.push(p);
                            added += 1;
                        }
                    }
                }
                self.sync_image_list();
                self.persist();
                self.update_preview_from_selection();
                self.set_status(&format!("{added} imagen(es) agregada(s)."));
            }
        }
    }

    fn sync_image_list(&self) {
        let names: Vec<String> = {
            let st = self.state.borrow();
            st.images.iter().map(|p| Self::file_name(p)).collect()
        };
        let has_items = !names.is_empty();
        self.list_images.set_collection(names);
        if has_items && self.list_images.selection().is_none() {
            self.list_images.set_selection(Some(0));
        }
    }

    fn remove_selected(&self) {
        if let Some(sel) = self.list_images.selection() {
            {
                let mut st = self.state.borrow_mut();
                if sel < st.images.len() {
                    st.images.remove(sel);
                }
            }
            self.sync_image_list();
            self.persist();
            self.update_preview_from_selection();
            self.set_status("Imagen quitada de la lista.");
        }
    }

    fn clear_images(&self) {
        {
            let mut st = self.state.borrow_mut();
            st.images.clear();
            st.active_image = None;
        }
        self.sync_image_list();
        self.persist();
        self.update_preview_from_selection();
        self.set_status("Lista de imagenes vaciada.");
    }

    fn use_overlay(&self) -> bool {
        self.chk_overlay.check_state() == nwg::CheckBoxState::Checked
    }

    fn apply_selected_backend(
        &self,
        target: Option<&str>,
        img: &std::path::Path,
        pos: Position,
    ) -> Result<ApplyOutcome, String> {
        if self.use_overlay() {
            let mons = self.state.borrow().monitors.clone();
            overlay::apply_overlay(&mons, target, img, pos)?;
            self.btn_clear_overlay.set_enabled(true);
            Ok(ApplyOutcome::Applied)
        } else {
            set_wallpaper(target, img, pos)
        }
    }

    fn clear_overlay_action(&self) {
        overlay::clear_overlay();
        self.state.borrow_mut().active_image = None;
        self.btn_clear_overlay.set_enabled(false);
        self.persist();
        self.set_status("Capa visual eliminada. Fondo del sistema visible.");
    }

    /// Aplica una imagen. `index` None = la seleccionada o la primera.
    fn apply_image(&self, index: Option<usize>) -> bool {
        let img = {
            let st = self.state.borrow();
            let i = index.or_else(|| self.list_images.selection()).unwrap_or(0);
            st.images.get(i).cloned()
        };
        let Some(img) = img else {
            self.set_status("Agrega o selecciona una imagen primero.");
            return false;
        };
        let target = self.target_id();
        let pos = self.current_position();
        dark::set_preview_image(self, Some(img.clone()));

        match self.apply_selected_backend(target.as_deref(), &img, pos) {
            Ok(ApplyOutcome::Applied) => {
                self.state.borrow_mut().active_image = Some(img.clone());
                self.persist();
                let mode_tag = if self.use_overlay() { " (capa)" } else { "" };
                self.set_status(&format!(
                    "Aplicado correctamente{mode_tag}: {}",
                    Self::file_name(&img)
                ));
                true
            }
            Ok(ApplyOutcome::BlockedByGpo { active_wallpaper }) => {
                let active_name = Self::file_name(std::path::Path::new(&active_wallpaper));
                self.set_status(&format!(
                    "Bloqueado por directiva AD: Windows mantiene \"{active_name}\". Activa \"Modo Capa\"."
                ));
                false
            }
            Err(e) => {
                self.set_status(&format!("Error al aplicar: {e}"));
                false
            }
        }
    }

    fn read_interval(&self) -> u32 {
        self.input_interval
            .text()
            .trim()
            .parse::<u32>()
            .unwrap_or(10)
            .clamp(1, 1440)
    }

    fn start_rotation(&self) {
        if self.state.borrow().images.is_empty() {
            self.set_status("Agrega al menos una imagen.");
            return;
        }
        let interval = self.read_interval();
        {
            let mut st = self.state.borrow_mut();
            st.rotating = true;
            st.idx = 0;
            st.interval_min = interval;
            st.secs_left = 0;
        }
        self.persist();
        self.btn_start.set_enabled(false);
        self.btn_stop.set_enabled(true);
        self.input_interval.set_readonly(true);
        self.timer.start();
        self.tick();
    }

    fn stop_rotation(&self) {
        self.timer.stop();
        self.state.borrow_mut().rotating = false;
        self.persist();
        self.btn_start.set_enabled(true);
        self.btn_stop.set_enabled(false);
        self.input_interval.set_readonly(false);
        self.set_status("Rotacion detenida.");
    }

    /// Tick del temporizador (cada segundo) mientras rota.
    fn tick(&self) {
        let (rotating, mut secs_left, interval_min) = {
            let st = self.state.borrow();
            (st.rotating, st.secs_left, st.interval_min)
        };
        if !rotating {
            return;
        }
        if secs_left <= 0 {
            let (img, pos_idx, total) = {
                let st = self.state.borrow();
                let n = st.images.len().max(1);
                let i = st.idx % n;
                (st.images.get(i).cloned(), i, n)
            };
            if let Some(img) = img {
                let target = self.target_id();
                let pos = self.current_position();
                dark::set_preview_image(self, Some(img.clone()));
                match self.apply_selected_backend(target.as_deref(), &img, pos) {
                    Ok(ApplyOutcome::Applied) => {
                        self.state.borrow_mut().active_image = Some(img.clone());
                        self.set_status(&format!(
                            "Rotando {}/{}: {}",
                            pos_idx + 1,
                            total,
                            Self::file_name(&img)
                        ));
                    }
                    Ok(ApplyOutcome::BlockedByGpo { active_wallpaper }) => {
                        let active_name = Self::file_name(std::path::Path::new(&active_wallpaper));
                        self.set_status(&format!(
                            "Rotacion bloqueada por AD (Windows mantiene \"{active_name}\")"
                        ));
                    }
                    Err(e) => {
                        self.set_status(&format!("Error en rotacion: {e}"));
                    }
                }
            }
            let mut st = self.state.borrow_mut();
            st.idx = st.idx.wrapping_add(1);
            st.secs_left = interval_min as i64 * 60;
        } else {
            secs_left -= 1;
            self.state.borrow_mut().secs_left = secs_left;
            let (idx, total) = {
                let st = self.state.borrow();
                (st.idx, st.images.len().max(1))
            };
            let shown = if total > 0 { ((idx + total - 1) % total) + 1 } else { 1 };
            self.set_status(&format!(
                "Rotando {}/{} • Proximo cambio en {}m {:02}s",
                shown,
                total,
                secs_left / 60,
                secs_left % 60
            ));
        }
    }
}

mod app_ui {
    use super::*;
    use native_windows_gui as nwg;
    use std::ops::Deref;

    pub struct AppUi {
        inner: Rc<App>,
        handler: RefCell<Option<nwg::EventHandler>>,
    }

    impl nwg::NativeUi<AppUi> for App {
        fn build_ui(mut data: App) -> Result<AppUi, nwg::NwgError> {
            use nwg::Event as E;

            let start_minimized = std::env::args().any(|a| a == "--minimized");
            let cfg = load_config();
            data.state.borrow_mut().images = cfg.images.clone();
            data.state.borrow_mut().active_image = cfg.active_image.clone();

            nwg::Font::builder()
                .family("Segoe UI Semibold")
                .size(24)
                .build(&mut data.font_title)?;

            nwg::Font::builder()
                .family("Segoe UI Semibold")
                .size(16)
                .build(&mut data.font_section)?;

            nwg::Font::builder()
                .family("Segoe UI")
                .size(15)
                .build(&mut data.font_body)?;

            nwg::Font::builder()
                .family("Segoe UI")
                .size(13)
                .build(&mut data.font_small)?;

            nwg::Icon::builder()
                .source_bin(Some(include_bytes!("../assets/app.ico")))
                .build(&mut data.tray_icon)?;

            let win_flags = if start_minimized {
                nwg::WindowFlags::WINDOW
            } else {
                nwg::WindowFlags::WINDOW | nwg::WindowFlags::VISIBLE
            };

            nwg::Window::builder()
                .size((820, 652))
                .center(true)
                .title("Wallpaper Setter")
                .icon(Some(&data.tray_icon))
                .flags(win_flags)
                .build(&mut data.window)?;

            // --- Bandeja del sistema (System Tray) ---
            nwg::TrayNotification::builder()
                .parent(&data.window)
                .icon(Some(&data.tray_icon))
                .tip(Some("Wallpaper Setter (clic para abrir)"))
                .build(&mut data.tray)?;

            nwg::Menu::builder()
                .popup(true)
                .parent(&data.window)
                .build(&mut data.tray_menu)?;
            nwg::MenuItem::builder()
                .text("Abrir Wallpaper Setter")
                .parent(&data.tray_menu)
                .build(&mut data.tray_open)?;
            nwg::MenuItem::builder()
                .text("Salir")
                .parent(&data.tray_menu)
                .build(&mut data.tray_exit)?;

            // --- Cabecera ---
            nwg::Label::builder()
                .text("Fondo de escritorio")
                .font(Some(&data.font_title))
                .size((420, 32))
                .position((20, 12))
                .parent(&data.window)
                .build(&mut data.lbl_title)?;
            nwg::Label::builder()
                .text("Gestiona fondos por monitor, vista previa y rotacion automatica.")
                .font(Some(&data.font_small))
                .size((580, 22))
                .position((20, 44))
                .parent(&data.window)
                .build(&mut data.lbl_subtitle)?;

            // --- Banner GPO ---
            nwg::Label::builder()
                .text("Verificando directivas...")
                .font(Some(&data.font_small))
                .size((752, 22))
                .position((34, 80))
                .parent(&data.window)
                .build(&mut data.lbl_gpo)?;

            // --- Tarjeta Izquierda Superior: Pantalla y Ajuste ---
            nwg::Label::builder()
                .text("Pantalla y Ajuste")
                .font(Some(&data.font_section))
                .size((360, 24))
                .position((34, 130))
                .parent(&data.window)
                .build(&mut data.lbl_sec_screen)?;
            nwg::Label::builder()
                .text("Monitor")
                .font(Some(&data.font_body))
                .size((66, 24))
                .position((34, 166))
                .parent(&data.window)
                .build(&mut data.lbl_monitor)?;
            nwg::ComboBox::builder()
                .font(Some(&data.font_body))
                .size((192, 28))
                .position((104, 162))
                .collection(vec!["Todas las pantallas".to_string()])
                .selected_index(Some(0))
                .parent(&data.window)
                .build(&mut data.combo_monitor)?;
            nwg::Button::builder()
                .text("Actualizar")
                .font(Some(&data.font_body))
                .size((94, 28))
                .position((304, 161))
                .parent(&data.window)
                .build(&mut data.btn_refresh)?;

            nwg::Label::builder()
                .text("Ajuste")
                .font(Some(&data.font_body))
                .size((66, 24))
                .position((34, 206))
                .parent(&data.window)
                .build(&mut data.lbl_style)?;
            let styles: Vec<String> =
                Position::ALL.iter().map(|p| p.label().to_string()).collect();
            let style_sel = cfg.style_idx.min(Position::ALL.len().saturating_sub(1));
            nwg::ComboBox::builder()
                .font(Some(&data.font_body))
                .size((294, 28))
                .position((104, 202))
                .collection(styles)
                .selected_index(Some(style_sel))
                .parent(&data.window)
                .build(&mut data.combo_style)?;

            // --- Tarjeta Izquierda Inferior: Imagenes ---
            nwg::Label::builder()
                .text("Imagenes (doble clic para aplicar)")
                .font(Some(&data.font_section))
                .size((360, 24))
                .position((34, 272))
                .parent(&data.window)
                .build(&mut data.lbl_images)?;
            nwg::ListBox::builder()
                .font(Some(&data.font_body))
                .size((364, 246))
                .position((34, 302))
                .parent(&data.window)
                .build(&mut data.list_images)?;
            nwg::Button::builder()
                .text("Agregar...")
                .font(Some(&data.font_body))
                .size((118, 34))
                .position((34, 558))
                .parent(&data.window)
                .build(&mut data.btn_add)?;
            nwg::Button::builder()
                .text("Quitar")
                .font(Some(&data.font_body))
                .size((114, 34))
                .position((160, 558))
                .parent(&data.window)
                .build(&mut data.btn_remove)?;
            nwg::Button::builder()
                .text("Vaciar")
                .font(Some(&data.font_body))
                .size((116, 34))
                .position((282, 558))
                .parent(&data.window)
                .build(&mut data.btn_clear)?;

            // --- Tarjeta Derecha Superior: Vista previa ---
            nwg::Label::builder()
                .text("Vista previa")
                .font(Some(&data.font_section))
                .size((346, 24))
                .position((440, 130))
                .parent(&data.window)
                .build(&mut data.lbl_sec_preview)?;
            nwg::Button::builder()
                .text("")
                .font(Some(&data.font_body))
                .size((346, 196))
                .position((440, 160))
                .parent(&data.window)
                .build(&mut data.preview_box)?;
            nwg::Label::builder()
                .text("Sin imagen seleccionada")
                .font(Some(&data.font_small))
                .size((346, 22))
                .position((440, 364))
                .parent(&data.window)
                .build(&mut data.lbl_preview_info)?;

            // --- Tarjeta Derecha Inferior: Rotacion y Acciones ---
            nwg::Label::builder()
                .text("Rotacion y Acciones")
                .font(Some(&data.font_section))
                .size((346, 24))
                .position((440, 416))
                .parent(&data.window)
                .build(&mut data.lbl_sec_actions)?;
            let gpo_enforced = check_gpo_policy().enforced_wallpaper.is_some();
            let overlay_checked = cfg.use_overlay.unwrap_or(gpo_enforced);
            nwg::CheckBox::builder()
                .text("Modo Capa (sobre fondo AD)")
                .font(Some(&data.font_body))
                .check_state(if overlay_checked {
                    nwg::CheckBoxState::Checked
                } else {
                    nwg::CheckBoxState::Unchecked
                })
                .size((228, 24))
                .position((440, 448))
                .parent(&data.window)
                .build(&mut data.chk_overlay)?;
            nwg::Button::builder()
                .text("Quitar capa")
                .font(Some(&data.font_body))
                .size((110, 30))
                .position((676, 444))
                .parent(&data.window)
                .build(&mut data.btn_clear_overlay)?;

            nwg::CheckBox::builder()
                .text("Iniciar con Windows (en bandeja)")
                .font(Some(&data.font_body))
                .check_state(if is_autostart_enabled() {
                    nwg::CheckBoxState::Checked
                } else {
                    nwg::CheckBoxState::Unchecked
                })
                .size((260, 24))
                .position((440, 478))
                .parent(&data.window)
                .build(&mut data.chk_autostart)?;

            nwg::Label::builder()
                .text("Cambiar cada")
                .font(Some(&data.font_body))
                .size((100, 24))
                .position((440, 514))
                .parent(&data.window)
                .build(&mut data.lbl_interval)?;
            nwg::TextInput::builder()
                .text(&cfg.interval_min.to_string())
                .font(Some(&data.font_body))
                .size((58, 26))
                .position((544, 511))
                .parent(&data.window)
                .build(&mut data.input_interval)?;
            nwg::Label::builder()
                .text("minutos")
                .font(Some(&data.font_body))
                .size((80, 24))
                .position((610, 514))
                .parent(&data.window)
                .build(&mut data.lbl_min)?;

            nwg::Button::builder()
                .text("Aplicar ahora")
                .font(Some(&data.font_body))
                .size((114, 36))
                .position((440, 554))
                .parent(&data.window)
                .build(&mut data.btn_apply)?;
            nwg::Button::builder()
                .text("Iniciar rotacion")
                .font(Some(&data.font_body))
                .size((124, 36))
                .position((562, 554))
                .parent(&data.window)
                .build(&mut data.btn_start)?;
            nwg::Button::builder()
                .text("Detener")
                .font(Some(&data.font_body))
                .size((92, 36))
                .position((694, 554))
                .parent(&data.window)
                .build(&mut data.btn_stop)?;

            // --- Barra de estado ---
            nwg::Label::builder()
                .text("Detectando monitores...")
                .font(Some(&data.font_small))
                .size((780, 24))
                .position((20, 618))
                .parent(&data.window)
                .build(&mut data.lbl_status)?;

            // --- Temporizador (1s) ---
            nwg::AnimationTimer::builder()
                .parent(&data.window)
                .interval(Duration::from_secs(1))
                .build(&mut data.timer)?;

            let ui = AppUi {
                inner: Rc::new(data),
                handler: Default::default(),
            };

            ui.btn_stop.set_enabled(false);
            ui.btn_clear_overlay.set_enabled(overlay::is_overlay_active());
            ui.refresh_policy_banner();
            dark::apply_dark_theme(&ui.inner);

            let app = ui.inner.clone();
            let window_handle = ui.window.handle;
            let handler = nwg::full_bind_event_handler(&window_handle, move |evt, evt_data, handle| {
                match evt {
                    E::OnButtonClick => {
                        if handle == app.btn_refresh.handle {
                            app.refresh_monitors(None);
                            app.refresh_policy_banner();
                        } else if handle == app.btn_add.handle {
                            app.add_images();
                        } else if handle == app.btn_remove.handle {
                            app.remove_selected();
                        } else if handle == app.btn_clear.handle {
                            app.clear_images();
                        } else if handle == app.btn_apply.handle {
                            app.apply_image(None);
                        } else if handle == app.btn_start.handle {
                            app.start_rotation();
                        } else if handle == app.btn_stop.handle {
                            app.stop_rotation();
                        } else if handle == app.btn_clear_overlay.handle {
                            app.clear_overlay_action();
                        } else if handle == app.chk_overlay.handle {
                            app.persist();
                        } else if handle == app.chk_autostart.handle {
                            app.toggle_autostart();
                        }
                    }
                    E::OnListBoxSelect => {
                        if handle == app.list_images.handle {
                            app.update_preview_from_selection();
                        }
                    }
                    E::OnListBoxDoubleClick => {
                        if handle == app.list_images.handle {
                            app.apply_image(None);
                        }
                    }
                    E::OnComboxBoxSelection => {
                        if handle == app.combo_style.handle || handle == app.combo_monitor.handle {
                            app.persist();
                        }
                    }
                    E::OnTimerTick => {
                        if handle == app.timer.handle {
                            app.tick();
                        }
                    }
                    E::OnContextMenu => {
                        if handle == app.tray.handle {
                            let (x, y) = nwg::GlobalCursor::position();
                            app.tray_menu.popup(x, y);
                        }
                    }
                    E::OnMousePress(nwg::MousePressEvent::MousePressLeftUp) => {
                        if handle == app.tray.handle {
                            app.restore_from_tray();
                        }
                    }
                    E::OnMenuItemSelected => {
                        if handle == app.tray_open.handle {
                            app.restore_from_tray();
                        } else if handle == app.tray_exit.handle {
                            app.exit_app();
                        }
                    }
                    E::OnWindowMinimize => {
                        if handle == app.window.handle {
                            app.hide_to_tray();
                        }
                    }
                    E::OnWindowClose => {
                        if handle == app.window.handle {
                            if let nwg::EventData::OnWindowClose(ref close_data) = evt_data {
                                close_data.close(false);
                            }
                            app.hide_to_tray();
                        }
                    }
                    _ => {}
                }
            });
            *ui.handler.borrow_mut() = Some(handler);

            ui.inner.sync_image_list();
            if let Some(ref active) = cfg.active_image {
                if let Some(pos) = cfg.images.iter().position(|p| p == active) {
                    ui.inner.list_images.set_selection(Some(pos));
                }
            }
            ui.inner.update_preview_from_selection();
            ui.inner.refresh_monitors(Some(cfg.monitor_idx));

            if cfg.rotating && !cfg.images.is_empty() {
                ui.inner.start_rotation();
            } else if start_minimized {
                if let Some(ref active) = cfg.active_image {
                    if let Some(pos) = cfg.images.iter().position(|p| p == active) {
                        ui.inner.apply_image(Some(pos));
                    }
                }
            }

            Ok(ui)
        }
    }

    impl Drop for AppUi {
        fn drop(&mut self) {
            if let Some(h) = self.handler.borrow_mut().take() {
                nwg::unbind_event_handler(&h);
            }
        }
    }

    impl Deref for AppUi {
        type Target = App;
        fn deref(&self) -> &App {
            &self.inner
        }
    }
}

use nwg::NativeUi;

fn main() {
    dark::enable_per_monitor_dpi();
    nwg::init().expect("Error al iniciar la interfaz");
    let _ = nwg::Font::set_global_family("Segoe UI");
    let _app = App::build_ui(Default::default()).expect("Error al construir la interfaz");
    nwg::dispatch_thread_events();
}
