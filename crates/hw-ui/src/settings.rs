//! Modal de configuración (⌘,): estado, interruptores, guardado en `config.toml`
//! y navegación por teclado.

use hw_core::config::{self, Config};
use hw_core::paths;
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::keys::{self, Action};
use crate::session_io::mtime;

/// Estado del modal de configuración abierto.
pub(crate) struct SettingsModal {
    pub focus: usize,
}

/// Definición de un interruptor booleano mostrado en el modal.
pub(crate) struct Toggle {
    pub section: Option<&'static str>,
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub get: fn(&Config) -> bool,
    pub set: fn(&mut Config, bool),
}

pub(crate) const TOGGLES: [Toggle; 9] = [
    Toggle {
        section: None,
        key: "resume_agents",
        label: "Reanudar chats de Claude",
        help: "Al abrir. Requiere hw integration install claude",
        get: |c| c.resume_agents,
        set: |c, v| c.resume_agents = v,
    },
    Toggle {
        section: None,
        key: "confirm_quit",
        label: "Confirmar al salir",
        help: "Si hay agentes o procesos abiertos",
        get: |c| c.confirm_quit,
        set: |c, v| c.confirm_quit = v,
    },
    Toggle {
        section: None,
        key: "confirm_close_working",
        label: "Confirmar al cerrar un agente",
        help: "Al cerrar un pane con un agente trabajando",
        get: |c| c.confirm_close_working,
        set: |c, v| c.confirm_close_working = v,
    },
    Toggle {
        section: None,
        key: "copy_on_select",
        label: "Copiar al seleccionar",
        help: "Al soltar una selección hecha con el mouse",
        get: |c| c.copy_on_select,
        set: |c, v| c.copy_on_select = v,
    },
    Toggle {
        section: None,
        key: "notify_sound",
        label: "Sonido de aviso",
        help: "Cuando un agente en segundo plano termina o se bloquea",
        get: |c| c.notify_sound,
        set: |c, v| c.notify_sound = v,
    },
    Toggle {
        section: None,
        key: "notify_bounce",
        label: "Rebote en el Dock",
        help: "Si la ventana no está activa y un agente te necesita",
        get: |c| c.notify_bounce,
        set: |c, v| c.notify_bounce = v,
    },
    Toggle {
        section: None,
        key: "animations",
        label: "Animaciones",
        help: "Panel lateral y spinner de los agentes",
        get: |c| c.animations,
        set: |c, v| c.animations = v,
    },
    Toggle {
        section: None,
        key: "check_updates",
        label: "Buscar actualizaciones",
        help: "Al abrir y una vez al día, en GitHub",
        get: |c| c.check_updates,
        set: |c, v| c.check_updates = v,
    },
    Toggle {
        section: Some("tasks"),
        key: "worktree",
        label: "Worktree en tareas nuevas",
        help: "Valor inicial de «Crear worktree» en el modal de tarea",
        get: |c| c.tasks.worktree,
        set: |c, v| c.tasks.worktree = v,
    },
];

/// Índice de foco del botón "Abrir config.toml" (después de los interruptores).
pub(crate) const FOCUS_OPEN_CONFIG: usize = TOGGLES.len();

/// Total de elementos enfocables en el modal (interruptores + botón).
const FOCUS_COUNT: usize = TOGGLES.len() + 1;

/// Desplaza el foco con vuelta en los extremos.
fn step_focus(focus: usize, delta: isize) -> usize {
    (focus as isize + delta).rem_euclid(FOCUS_COUNT as isize) as usize
}

impl App {
    pub(crate) fn open_settings(&mut self) {
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = None;
        self.shortcuts = None;
        self.settings = Some(SettingsModal { focus: 0 });
        self.needs_redraw = true;
    }

    pub(crate) fn close_settings(&mut self) {
        self.settings = None;
        self.needs_redraw = true;
    }

    pub(crate) fn toggle_setting(&mut self, i: usize) {
        let Some(toggle) = TOGGLES.get(i) else {
            return;
        };
        let value = !(toggle.get)(&self.config);
        let path = paths::config_file();
        let texto = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::TEMPLATE.to_string(),
            Err(e) => {
                self.toast(format!("No se pudo leer config.toml: {e}"));
                return;
            }
        };
        if Config::parse(&texto).is_err() {
            self.toast("Config inválida: arregla config.toml antes de cambiar opciones");
            return;
        }
        let nuevo = match config::set_bool_in(&texto, toggle.section, toggle.key, value) {
            Ok(s) => s,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        if let Err(e) = config::write_atomic(&path, &nuevo) {
            self.toast(format!("No se pudo guardar config.toml: {e}"));
            return;
        }
        (toggle.set)(&mut self.config, value);
        self.config_mtime = mtime(&path);
        self.needs_redraw = true;
    }

    pub(crate) fn activate_settings_item(&mut self, i: usize, el: &ActiveEventLoop) {
        if i < TOGGLES.len() {
            self.toggle_setting(i);
        } else if i == FOCUS_OPEN_CONFIG {
            self.action(Action::OpenConfig, el);
        }
    }

    /// Único destino del teclado mientras el modal está abierto.
    pub(crate) fn settings_chord(&mut self, mods: u8, key: Option<&str>, el: &ActiveEventLoop) {
        let Some(k) = key else {
            return;
        };
        if mods == 0 && k == "escape" {
            self.close_settings();
            return;
        }
        if (mods == 0 && k == "up") || (mods == keys::MOD_SHIFT && k == "tab") {
            if let Some(m) = &mut self.settings {
                m.focus = step_focus(m.focus, -1);
                self.needs_redraw = true;
            }
            return;
        }
        if mods == 0 && (k == "down" || k == "tab") {
            if let Some(m) = &mut self.settings {
                m.focus = step_focus(m.focus, 1);
                self.needs_redraw = true;
            }
            return;
        }
        if mods == 0 && (k == "space" || k == " " || k == "enter") {
            if let Some(focus) = self.settings.as_ref().map(|m| m.focus) {
                self.activate_settings_item(focus, el);
            }
            return;
        }
        match self.keymap.lookup(mods, k) {
            Some(Action::Settings) => self.close_settings(),
            Some(Action::Quit) => self.action(Action::Quit, el),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_focus_da_la_vuelta_en_ambos_extremos() {
        assert_eq!(step_focus(0, 1), 1);
        assert_eq!(step_focus(8, 1), FOCUS_OPEN_CONFIG);
        assert_eq!(step_focus(FOCUS_OPEN_CONFIG, 1), 0);
        assert_eq!(step_focus(0, -1), FOCUS_OPEN_CONFIG);
        assert_eq!(step_focus(FOCUS_OPEN_CONFIG, -1), 8);
        assert_eq!(step_focus(1, -1), 0);
    }

    #[test]
    fn toggles_set_y_get_son_coherentes() {
        for t in &TOGGLES {
            let mut cfg = Config::default();
            (t.set)(&mut cfg, true);
            assert!((t.get)(&cfg), "set(true) no se reflejó en {}", t.key);
            (t.set)(&mut cfg, false);
            assert!(!(t.get)(&cfg), "set(false) no se reflejó en {}", t.key);
        }
    }

    #[test]
    fn toggles_coinciden_con_claves_reales_del_template() {
        for t in &TOGGLES {
            for v in [true, false] {
                let nuevo = config::set_bool_in(Config::TEMPLATE, t.section, t.key, v)
                    .unwrap_or_else(|e| panic!("set_bool falló para {} = {v}: {e}", t.key));
                let parsed = Config::parse(&nuevo)
                    .unwrap_or_else(|e| panic!("Config::parse falló para {} = {v}: {e}", t.key));
                assert_eq!((t.get)(&parsed), v, "clave {} con valor {v}", t.key);
            }
        }
    }
}
