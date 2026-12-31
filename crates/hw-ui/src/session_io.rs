//! Archivos en disco: guardado de la sesión y recarga de la configuración.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use hw_core::config::Config;
use hw_core::theme::Theme;
use hw_core::{PaneId, paths, persist};
use hw_term::palette::Palette;
use winit::platform::macos::WindowExtMacOS;

use crate::keys::{AgentKeys, Keymap};
use crate::{App, menu, option_as_alt};

const SAVE_DEBOUNCE: Duration = Duration::from_secs(2);

pub(crate) fn mtime(p: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn font_size_in_use(current: f32, base: f32, file: f32) -> f32 {
    if file == base { current } else { file }
}

impl App {
    pub(crate) fn schedule_save(&mut self) {
        self.save_at = Some(Instant::now() + SAVE_DEBOUNCE);
    }

    /// Actualiza en `PaneMeta` el `cwd` real de cada pane vivo.
    pub(crate) fn sync_pane_cwds(&mut self) {
        let cwds: Vec<(PaneId, PathBuf)> = self
            .panes
            .iter()
            .filter_map(|(id, p)| p.handle.cwd().map(|c| (*id, c)))
            .collect();
        for (id, cwd) in cwds {
            if let Some(m) = self.session.pane_meta_mut(id) {
                m.cwd = cwd;
            }
        }
    }

    pub(crate) fn save_session(&mut self) {
        self.save_at = None;
        self.sync_pane_cwds();
        if let Err(e) = persist::save(&paths::session_file(), &self.session) {
            log::warn!("no se pudo guardar la sesión: {e}");
        }
        if let Err(e) = persist::save_tasks(&paths::tasks_file(), &self.session.tasks_store()) {
            log::warn!("no se pudieron guardar las tareas: {e}");
        }
    }

    pub(crate) fn check_config_changed(&mut self) {
        let m = mtime(&paths::config_file());
        if m != self.config_mtime {
            self.reload_config();
        }
    }

    pub(crate) fn reload_config(&mut self) {
        self.config_mtime = mtime(&paths::config_file());
        let cfg = match Config::load(&paths::config_file()) {
            Ok(c) => c,
            Err(e) => {
                if let Some(m) = &mut self.settings {
                    m.error = Some(crate::settings::config_error_summary(&e));
                    self.needs_redraw = true;
                } else {
                    self.toast(format!("Config inválida: {e}"));
                }
                return;
            }
        };
        if let Some(m) = &mut self.settings {
            m.error = None;
        }
        self.apply_config(cfg);
        self.toast("Configuración recargada");
    }

    pub(crate) fn apply_config(&mut self, mut cfg: Config) {
        let file_font_size = cfg.font_size;
        cfg.font_size =
            font_size_in_use(self.config.font_size, self.font_size_base, file_font_size);

        let colors_changed = cfg.colors != self.config.colors;
        let keys_changed = cfg.keys != self.config.keys || cfg.agent_keys != self.config.agent_keys;
        let option_as_alt_changed = cfg.option_as_alt != self.config.option_as_alt;
        let editor_changed = cfg.editor.program != self.config.editor.program;
        let fonts_changed = cfg.font_family != self.config.font_family
            || cfg.font_size != self.config.font_size
            || cfg.ui_font_size != self.config.ui_font_size
            || cfg.line_height != self.config.line_height;

        if colors_changed {
            let mut theme = Theme::one_dark();
            theme.apply(&cfg.colors);
            self.palette = Palette::from_theme(&theme);
            self.reactor.set_palette(self.palette.clone());
            self.theme = theme;
        }
        if keys_changed {
            self.keymap = Keymap::new(&cfg.keys);
            self.agent_keys = AgentKeys::new(&cfg.agent_keys);
            self.menu = Some(menu::build(&self.keymap));
        }
        if option_as_alt_changed && let Some(w) = &self.window {
            w.set_option_as_alt(option_as_alt(cfg.option_as_alt));
        }
        self.font_size_base = file_font_size;
        self.config = cfg;
        if editor_changed
            && self
                .settings
                .as_ref()
                .is_some_and(|m| m.section == crate::settings::Section::Editor)
        {
            self.diagnose_editor();
        }
        if fonts_changed {
            let fc = self.font_config();
            if let Some(r) = &mut self.renderer {
                r.text.set_config(fc);
            }
        }
        self.invalidate_all();
    }
}

#[cfg(test)]
mod tests {
    use super::font_size_in_use;

    #[test]
    fn conserva_el_zoom_si_el_archivo_no_cambia_el_tamano() {
        assert_eq!(font_size_in_use(16.0, 13.0, 13.0), 16.0);
        assert_eq!(font_size_in_use(10.0, 13.0, 13.0), 10.0);
        assert_eq!(font_size_in_use(13.0, 13.0, 13.0), 13.0);
    }

    #[test]
    fn aplica_el_tamano_del_archivo_cuando_cambia() {
        assert_eq!(font_size_in_use(16.0, 13.0, 14.0), 14.0);
        assert_eq!(font_size_in_use(13.0, 13.0, 15.0), 15.0);
        assert_eq!(font_size_in_use(16.0, 13.0, 16.0), 16.0);
    }
}
