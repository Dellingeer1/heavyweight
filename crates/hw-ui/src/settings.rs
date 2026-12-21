//! Modal de configuración (⌘,): estado, interruptores, guardado en `config.toml`
//! y navegación por teclado.

use hw_core::config::{self, Config};
use hw_core::paths;
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::keys::{self, Action};
use crate::session_io::mtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Agents,
    Tasks,
    Appearance,
    Alerts,
    General,
}

impl Section {
    pub(crate) const ALL: [Section; 5] = [
        Section::Agents,
        Section::Tasks,
        Section::Appearance,
        Section::Alerts,
        Section::General,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Section::Agents => "Agentes",
            Section::Tasks => "Tareas",
            Section::Appearance => "Apariencia",
            Section::Alerts => "Avisos",
            Section::General => "General",
        }
    }

    fn step(self, delta: isize) -> Self {
        let idx = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        let next = (idx as isize + delta).rem_euclid(Self::ALL.len() as isize) as usize;
        Self::ALL[next]
    }
}

pub(crate) enum Control {
    Toggle {
        get: fn(&Config) -> bool,
        set: fn(&mut Config, bool),
    },
}

pub(crate) struct Setting {
    pub section: Section,
    pub table: Option<&'static str>,
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub control: Control,
}

pub(crate) const SETTINGS: [Setting; 10] = [
    Setting {
        section: Section::Agents,
        table: None,
        key: "resume_agents",
        label: "Reanudar chats de Claude",
        help: "Al abrir. Requiere hw integration install claude",
        control: Control::Toggle {
            get: |c| c.resume_agents,
            set: |c, v| c.resume_agents = v,
        },
    },
    Setting {
        section: Section::Agents,
        table: Some("tasks"),
        key: "allow_task_commands",
        label: "Comandos hw task sin permiso",
        help: "pr, done, list, show y wait; hw task new sigue pidiéndolo",
        control: Control::Toggle {
            get: |c| c.tasks.allow_task_commands,
            set: |c, v| c.tasks.allow_task_commands = v,
        },
    },
    Setting {
        section: Section::Agents,
        table: None,
        key: "confirm_close_working",
        label: "Confirmar al cerrar un agente",
        help: "Al cerrar un pane con un agente trabajando",
        control: Control::Toggle {
            get: |c| c.confirm_close_working,
            set: |c, v| c.confirm_close_working = v,
        },
    },
    Setting {
        section: Section::Tasks,
        table: Some("tasks"),
        key: "worktree",
        label: "Worktree en tareas nuevas",
        help: "Valor inicial de «Crear worktree» en el modal de tarea",
        control: Control::Toggle {
            get: |c| c.tasks.worktree,
            set: |c, v| c.tasks.worktree = v,
        },
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "animations",
        label: "Animaciones",
        help: "Panel lateral y spinner de los agentes",
        control: Control::Toggle {
            get: |c| c.animations,
            set: |c, v| c.animations = v,
        },
    },
    Setting {
        section: Section::Alerts,
        table: None,
        key: "notify_sound",
        label: "Sonido de aviso",
        help: "Cuando un agente en segundo plano termina o se bloquea",
        control: Control::Toggle {
            get: |c| c.notify_sound,
            set: |c, v| c.notify_sound = v,
        },
    },
    Setting {
        section: Section::Alerts,
        table: None,
        key: "notify_bounce",
        label: "Rebote en el Dock",
        help: "Si la ventana no está activa y un agente te necesita",
        control: Control::Toggle {
            get: |c| c.notify_bounce,
            set: |c, v| c.notify_bounce = v,
        },
    },
    Setting {
        section: Section::General,
        table: None,
        key: "copy_on_select",
        label: "Copiar al seleccionar",
        help: "Al soltar una selección hecha con el mouse",
        control: Control::Toggle {
            get: |c| c.copy_on_select,
            set: |c, v| c.copy_on_select = v,
        },
    },
    Setting {
        section: Section::General,
        table: None,
        key: "confirm_quit",
        label: "Confirmar al salir",
        help: "Si hay agentes o procesos abiertos",
        control: Control::Toggle {
            get: |c| c.confirm_quit,
            set: |c, v| c.confirm_quit = v,
        },
    },
    Setting {
        section: Section::General,
        table: None,
        key: "check_updates",
        label: "Buscar actualizaciones",
        help: "Al abrir y una vez al día, en GitHub",
        control: Control::Toggle {
            get: |c| c.check_updates,
            set: |c, v| c.check_updates = v,
        },
    },
];

pub(crate) fn section_items(section: Section) -> Vec<usize> {
    SETTINGS
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (s.section == section).then_some(i))
        .collect()
}

pub(crate) fn config_error_summary(error: &str) -> String {
    let mut rest = error;
    while let Some(pos) = rest.find("line ") {
        let after_line = &rest[pos + "line ".len()..];
        let line_digits_len = after_line
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if line_digits_len > 0 {
            let line_num = &after_line[..line_digits_len];
            let after_num = &after_line[line_digits_len..];
            if let Some(after_col) = after_num.strip_prefix(", column ")
                && after_col.bytes().next().is_some_and(|b| b.is_ascii_digit())
            {
                return format!("error en la línea {line_num}");
            }
        }
        rest = after_line;
    }
    error.lines().next().unwrap_or(error).trim().to_string()
}

/// Estado del modal de configuración abierto.
pub(crate) struct SettingsModal {
    pub section: Section,
    pub focus: usize,
    pub scroll: f32,
    pub max_scroll: f32,
    pub reveal: bool,
    pub error: Option<String>,
}

/// Desplaza el foco con vuelta en los extremos.
fn step_focus(focus: usize, count: usize, delta: isize) -> usize {
    (focus as isize + delta).rem_euclid(count as isize) as usize
}

impl App {
    pub(crate) fn open_settings(&mut self) {
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = None;
        self.shortcuts = None;
        let error = Config::load(&paths::config_file())
            .err()
            .map(|e| config_error_summary(&e));
        self.settings = Some(SettingsModal {
            section: self.settings_section,
            focus: 0,
            scroll: 0.0,
            max_scroll: 0.0,
            reveal: false,
            error,
        });
        self.needs_redraw = true;
    }

    pub(crate) fn close_settings(&mut self) {
        self.settings = None;
        self.needs_redraw = true;
    }

    pub(crate) fn select_settings_section(&mut self, section: Section) {
        self.settings_section = section;
        if let Some(m) = &mut self.settings
            && m.section != section
        {
            m.section = section;
            m.focus = 0;
            m.scroll = 0.0;
            m.max_scroll = 0.0;
            m.reveal = false;
            self.needs_redraw = true;
        }
    }

    pub(crate) fn scroll_settings(&mut self, delta_pt: f32) {
        let scale = self.scale;
        if let Some(m) = &mut self.settings {
            let next = (m.scroll + delta_pt * scale).clamp(0.0, m.max_scroll.max(0.0));
            if next != m.scroll {
                m.scroll = next;
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn toggle_setting(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let (get, set) = match setting.control {
            Control::Toggle { get, set } => (get, set),
        };
        let value = !get(&self.config);
        let path = paths::config_file();
        let texto = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::TEMPLATE.to_string(),
            Err(e) => {
                if let Some(m) = &mut self.settings {
                    m.error = Some(config_error_summary(&e.to_string()));
                }
                self.needs_redraw = true;
                return;
            }
        };
        if let Err(e) = Config::parse(&texto) {
            if let Some(m) = &mut self.settings {
                m.error = Some(config_error_summary(&e));
            }
            self.needs_redraw = true;
            return;
        }
        let nuevo = match config::set_bool_in(&texto, setting.table, setting.key, value) {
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
        set(&mut self.config, value);
        self.config_mtime = mtime(&path);
        if let Some(m) = &mut self.settings {
            m.error = None;
        }
        self.needs_redraw = true;
    }

    pub(crate) fn activate_setting(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        match setting.control {
            Control::Toggle { .. } => self.toggle_setting(i),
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
        if mods == keys::MOD_CMD && k == "up" {
            if let Some(section) = self.settings.as_ref().map(|m| m.section) {
                self.select_settings_section(section.step(-1));
            }
            return;
        }
        if mods == keys::MOD_CMD && k == "down" {
            if let Some(section) = self.settings.as_ref().map(|m| m.section) {
                self.select_settings_section(section.step(1));
            }
            return;
        }
        if (mods == 0 && k == "up") || (mods == keys::MOD_SHIFT && k == "tab") {
            if let Some(m) = &mut self.settings {
                let count = section_items(m.section).len() + 1;
                m.focus = step_focus(m.focus, count, -1);
                m.reveal = true;
                self.needs_redraw = true;
            }
            return;
        }
        if mods == 0 && (k == "down" || k == "tab") {
            if let Some(m) = &mut self.settings {
                let count = section_items(m.section).len() + 1;
                m.focus = step_focus(m.focus, count, 1);
                m.reveal = true;
                self.needs_redraw = true;
            }
            return;
        }
        if mods == 0 && (k == "space" || k == " " || k == "enter") {
            if let Some((section, focus)) = self.settings.as_ref().map(|m| (m.section, m.focus)) {
                let items = section_items(section);
                if let Some(&setting_idx) = items.get(focus) {
                    self.activate_setting(setting_idx);
                } else if focus == items.len() {
                    self.action(Action::OpenConfig, el);
                }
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
        assert_eq!(step_focus(0, 4, 1), 1);
        assert_eq!(step_focus(2, 4, 1), 3);
        assert_eq!(step_focus(3, 4, 1), 0);
        assert_eq!(step_focus(0, 4, -1), 3);
        assert_eq!(step_focus(3, 4, -1), 2);
        assert_eq!(step_focus(1, 4, -1), 0);
        assert_eq!(step_focus(0, 2, 1), 1);
        assert_eq!(step_focus(1, 2, 1), 0);
        assert_eq!(step_focus(0, 2, -1), 1);
    }

    #[test]
    fn section_step_da_la_vuelta_en_ambos_extremos() {
        assert_eq!(Section::Agents.step(1), Section::Tasks);
        assert_eq!(Section::Tasks.step(1), Section::Appearance);
        assert_eq!(Section::Appearance.step(1), Section::Alerts);
        assert_eq!(Section::Alerts.step(1), Section::General);
        assert_eq!(Section::General.step(1), Section::Agents);
        assert_eq!(Section::Agents.step(-1), Section::General);
        assert_eq!(Section::General.step(-1), Section::Alerts);
    }

    #[test]
    fn toda_seccion_tiene_opciones_y_toda_opcion_aparece_una_vez() {
        let mut counts = vec![0usize; SETTINGS.len()];
        for section in Section::ALL {
            let items = section_items(section);
            assert!(
                !items.is_empty(),
                "la sección {} no tiene opciones",
                section.title()
            );
            for idx in items {
                counts[idx] += 1;
            }
        }
        for (idx, count) in counts.into_iter().enumerate() {
            assert_eq!(
                count, 1,
                "la opción {} apareció {count} veces",
                SETTINGS[idx].key
            );
        }
    }

    #[test]
    fn toggles_set_y_get_son_coherentes() {
        for s in &SETTINGS {
            match s.control {
                Control::Toggle { get, set } => {
                    let mut cfg = Config::default();
                    set(&mut cfg, true);
                    assert!(get(&cfg), "set(true) no se reflejó en {}", s.key);
                    set(&mut cfg, false);
                    assert!(!get(&cfg), "set(false) no se reflejó en {}", s.key);
                }
            }
        }
    }

    #[test]
    fn toggles_coinciden_con_claves_reales_del_template() {
        for s in &SETTINGS {
            match s.control {
                Control::Toggle { get, .. } => {
                    for v in [true, false] {
                        let nuevo = config::set_bool_in(Config::TEMPLATE, s.table, s.key, v)
                            .unwrap_or_else(|e| panic!("set_bool falló para {} = {v}: {e}", s.key));
                        let parsed = Config::parse(&nuevo).unwrap_or_else(|e| {
                            panic!("Config::parse falló para {} = {v}: {e}", s.key)
                        });
                        assert_eq!(get(&parsed), v, "clave {} con valor {v}", s.key);
                    }
                }
            }
        }
    }

    #[test]
    fn config_error_summary_extrae_linea_o_primera_linea() {
        let err = Config::parse("a = \nb = 1").unwrap_err();
        assert_eq!(config_error_summary(&err), "error en la línea 1");
        assert_eq!(
            config_error_summary("no se pudo leer config.toml\ndetalle en segunda línea"),
            "no se pudo leer config.toml"
        );
    }
}
