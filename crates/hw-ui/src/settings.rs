//! Modal de configuración (⌘,): estado, interruptores, guardado en `config.toml`
//! y navegación por teclado.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use hw_core::config::{self, Config, ConfigValue};
use hw_core::paths;
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::keys::{self, Action, Keymap};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::macos;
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

#[derive(Clone, Copy)]
pub(crate) struct NumberSpec {
    pub get: fn(&Config) -> f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub integer: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct TextSpec {
    pub get: fn(&Config) -> String,
    pub check: fn(&str) -> Result<(), &'static str>,
    pub placeholder: &'static str,
}

pub(crate) enum Control {
    Toggle { get: fn(&Config) -> bool },
    Number(NumberSpec),
    Text(TextSpec),
}

pub(crate) struct Setting {
    pub section: Section,
    pub table: Option<&'static str>,
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub control: Control,
}

fn check_any(_: &str) -> Result<(), &'static str> {
    Ok(())
}

fn check_worktrees_dir(text: &str) -> Result<(), &'static str> {
    if text == "~" || text.starts_with('/') || text.starts_with("~/") {
        Ok(())
    } else {
        Err("Usa una ruta completa o que empiece con ~/")
    }
}

fn check_branch(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("No puede quedar vacía");
    }
    if text.starts_with('-') || text.chars().any(char::is_whitespace) {
        return Err("No es un nombre de rama válido");
    }
    Ok(())
}

fn check_remote(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("No puede quedar vacío");
    }
    if text.starts_with('-') || text.chars().any(char::is_whitespace) {
        return Err("No es un nombre de remoto válido");
    }
    Ok(())
}

fn check_shell(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Ok(());
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err("No es la ruta de un programa ejecutable");
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return Err("No es la ruta de un programa ejecutable");
    };
    if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
        Ok(())
    } else {
        Err("No es la ruta de un programa ejecutable")
    }
}

pub(crate) const SETTINGS: [Setting; 20] = [
    Setting {
        section: Section::Agents,
        table: None,
        key: "resume_agents",
        label: "Reanudar chats de Claude",
        help: "Al abrir. Requiere hw integration install claude",
        control: Control::Toggle {
            get: |c| c.resume_agents,
        },
    },
    Setting {
        section: Section::Agents,
        table: Some("tasks"),
        key: "agent_args",
        label: "Argumentos del agente",
        help: "Se agregan tal cual al comando de Claude",
        control: Control::Text(TextSpec {
            get: |c| c.tasks.agent_args.clone(),
            check: check_any,
            placeholder: "sin argumentos",
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some("tasks"),
        key: "allow_task_commands",
        label: "Comandos hw task sin permiso",
        help: "pr, done, list, show y wait; hw task new sigue pidiéndolo",
        control: Control::Toggle {
            get: |c| c.tasks.allow_task_commands,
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
        },
    },
    Setting {
        section: Section::Tasks,
        table: Some("tasks"),
        key: "worktrees_dir",
        label: "Carpeta de worktrees",
        help: "~ es tu carpeta personal",
        control: Control::Text(TextSpec {
            get: |c| c.tasks.worktrees_dir.clone(),
            check: check_worktrees_dir,
            placeholder: "",
        }),
    },
    Setting {
        section: Section::Tasks,
        table: Some("tasks"),
        key: "base",
        label: "Rama base",
        help: "De aquí salen los worktrees; con remoto/rama se actualiza antes",
        control: Control::Text(TextSpec {
            get: |c| c.tasks.base.clone(),
            check: check_branch,
            placeholder: "",
        }),
    },
    Setting {
        section: Section::Tasks,
        table: Some("tasks"),
        key: "remote",
        label: "Remoto",
        help: "Para subir la rama y abrir el PR",
        control: Control::Text(TextSpec {
            get: |c| c.tasks.remote.clone(),
            check: check_remote,
            placeholder: "",
        }),
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "font_size",
        label: "Tamaño de la fuente",
        help: "Terminal, en puntos",
        control: Control::Number(NumberSpec {
            get: |c| c.font_size,
            min: 6.0,
            max: 72.0,
            step: 1.0,
            integer: false,
        }),
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "line_height",
        label: "Interlineado",
        help: "Puntos extra entre líneas",
        control: Control::Number(NumberSpec {
            get: |c| c.line_height,
            min: -4.0,
            max: 20.0,
            step: 0.5,
            integer: false,
        }),
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "ui_font_size",
        label: "Tamaño de la interfaz",
        help: "Barras, listas y modales, en puntos",
        control: Control::Number(NumberSpec {
            get: |c| c.ui_font_size,
            min: 8.0,
            max: 32.0,
            step: 1.0,
            integer: false,
        }),
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "sidebar_width",
        label: "Ancho de la barra lateral",
        help: "En puntos",
        control: Control::Number(NumberSpec {
            get: |c| c.sidebar_width,
            min: 160.0,
            max: 480.0,
            step: 10.0,
            integer: true,
        }),
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "animations",
        label: "Animaciones",
        help: "Panel lateral y spinner de los agentes",
        control: Control::Toggle {
            get: |c| c.animations,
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
        },
    },
    Setting {
        section: Section::General,
        table: None,
        key: "shell",
        label: "Shell",
        help: "Para las terminales que abras desde ahora",
        control: Control::Text(TextSpec {
            get: |c| c.shell.clone(),
            check: check_shell,
            placeholder: "$SHELL",
        }),
    },
    Setting {
        section: Section::General,
        table: None,
        key: "scrollback",
        label: "Líneas de historial",
        help: "En las terminales que abras desde ahora; cada 1000 ≈ 3 MB",
        control: Control::Number(NumberSpec {
            get: |c| c.scrollback as f32,
            min: 0.0,
            max: 200_000.0,
            step: 1000.0,
            integer: true,
        }),
    },
    Setting {
        section: Section::General,
        table: None,
        key: "copy_on_select",
        label: "Copiar al seleccionar",
        help: "Al soltar una selección hecha con el mouse",
        control: Control::Toggle {
            get: |c| c.copy_on_select,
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
        },
    },
];

pub(crate) fn format_number(value: f32, integer: bool) -> String {
    if integer {
        return format!("{}", value.round() as i64);
    }
    let rounded = (value * 100.0).round() / 100.0;
    let normalized = if rounded == 0.0 { 0.0 } else { rounded };
    let s = format!("{normalized:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub(crate) fn parse_number(text: &str, spec: &NumberSpec) -> Result<f32, String> {
    let normalized = text.trim().replace(',', ".");
    let parsed: f64 = normalized
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| "Escribe un número".to_string())?;
    if spec.integer && parsed.fract() != 0.0 {
        return Err("Escribe un número entero".to_string());
    }
    if parsed < f64::from(spec.min) || parsed > f64::from(spec.max) {
        return Err(format!(
            "Entre {} y {}",
            format_number(spec.min, spec.integer),
            format_number(spec.max, spec.integer),
        ));
    }
    let value = parsed as f32;
    Ok(if value == 0.0 { 0.0 } else { value })
}

pub(crate) fn step_number(value: f32, spec: &NumberSpec, delta: i8) -> f32 {
    let raw = value + spec.step * f32::from(delta);
    let adjusted = if spec.integer {
        raw.round()
    } else {
        (raw * 100.0).round() / 100.0
    };
    let clamped = adjusted.clamp(spec.min, spec.max);
    if clamped == 0.0 { 0.0 } else { clamped }
}

pub(crate) fn number_value(value: f32, spec: &NumberSpec) -> ConfigValue {
    if spec.integer {
        ConfigValue::Integer(value.round() as i64)
    } else {
        ConfigValue::Float(if value == 0.0 { 0.0 } else { value })
    }
}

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

pub(crate) struct FieldEdit {
    pub setting: usize,
    pub line: LineEdit,
    pub error: Option<String>,
}

/// Estado del modal de configuración abierto.
pub(crate) struct SettingsModal {
    pub section: Section,
    pub focus: usize,
    pub scroll: f32,
    pub max_scroll: f32,
    pub reveal: bool,
    pub error: Option<String>,
    pub edit: Option<FieldEdit>,
}

#[derive(Debug, PartialEq, Eq)]
enum EditDecision {
    Commit,
    CommitAndFocus(isize),
    CommitAndSection(isize),
    Cancel,
    CommitAndClose,
    Quit,
    TextAction(Action),
    Edit(EditKey),
    Ignore,
}

fn decide_edit_input(
    mods: u8,
    key: Option<&str>,
    text: Option<&str>,
    keymap: &Keymap,
) -> EditDecision {
    if mods == 0 && key == Some("enter") {
        return EditDecision::Commit;
    }
    if mods == 0 && key == Some("escape") {
        return EditDecision::Cancel;
    }
    if mods == keys::MOD_CMD && key == Some("up") {
        return EditDecision::CommitAndSection(-1);
    }
    if mods == keys::MOD_CMD && key == Some("down") {
        return EditDecision::CommitAndSection(1);
    }
    if (mods == 0 && key == Some("up")) || (mods == keys::MOD_SHIFT && key == Some("tab")) {
        return EditDecision::CommitAndFocus(-1);
    }
    if mods == 0 && matches!(key, Some("down" | "tab")) {
        return EditDecision::CommitAndFocus(1);
    }
    if let Some(k) = key {
        match keymap.lookup(mods, k) {
            Some(Action::Settings) => return EditDecision::CommitAndClose,
            Some(Action::Quit) => return EditDecision::Quit,
            Some(a @ (Action::SelectAll | Action::Copy | Action::Paste)) => {
                return EditDecision::TextAction(a);
            }
            _ => {}
        }
    }
    match EditKey::from_parts(mods, key, text) {
        Some(ek) => EditDecision::Edit(ek),
        None => EditDecision::Ignore,
    }
}

fn apply_edit_key(edit: &mut FieldEdit, key: &EditKey) -> (bool, Option<String>) {
    match edit.line.apply(key) {
        EditOutcome::Changed => {
            edit.error = None;
            (true, None)
        }
        EditOutcome::Moved => (true, None),
        EditOutcome::Cut(s) => {
            if !s.is_empty() {
                edit.error = None;
            }
            (true, Some(s))
        }
        EditOutcome::Unchanged | EditOutcome::Submit { .. } | EditOutcome::Cancel => (false, None),
    }
}

fn number_start_text(mods: u8, text: Option<&str>) -> Option<&str> {
    if mods & (keys::MOD_CMD | keys::MOD_CTRL | keys::MOD_ALT) != 0 {
        return None;
    }
    let t = text?;
    let mut chars = t.chars();
    let ch = chars.next()?;
    if chars.next().is_none() && (ch.is_ascii_digit() || ch == '-') {
        Some(t)
    } else {
        None
    }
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
            edit: None,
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
            m.edit = None;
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

    pub(crate) fn saved_config(&self) -> Config {
        let mut cfg = self.config.clone();
        cfg.font_size = self.font_size_base;
        cfg
    }

    fn save_setting(&mut self, i: usize, value: Option<ConfigValue>) -> Result<(), String> {
        let Some(setting) = SETTINGS.get(i) else {
            return Err("opción de configuración inválida".into());
        };
        let path = paths::config_file();
        let texto = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::TEMPLATE.to_string(),
            Err(e) => {
                let resumen = config_error_summary(&e.to_string());
                if let Some(m) = &mut self.settings {
                    m.error = Some(resumen.clone());
                }
                self.needs_redraw = true;
                return Err(resumen);
            }
        };
        if let Err(e) = Config::parse(&texto) {
            let resumen = config_error_summary(&e);
            if let Some(m) = &mut self.settings {
                m.error = Some(resumen.clone());
            }
            self.needs_redraw = true;
            return Err(resumen);
        }
        let nuevo = match value.as_ref() {
            Some(v) => config::set_value_in(&texto, setting.table, setting.key, v)?,
            None => config::remove_key_in(&texto, setting.table, setting.key)?,
        };
        config::write_atomic(&path, &nuevo)
            .map_err(|e| format!("No se pudo guardar config.toml: {e}"))?;
        let cfg = Config::parse(&nuevo)?;
        self.apply_config(cfg);
        self.config_mtime = mtime(&path);
        if let Some(m) = &mut self.settings {
            m.error = None;
        }
        self.needs_redraw = true;
        Ok(())
    }

    pub(crate) fn toggle_setting(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let Control::Toggle { get } = setting.control else {
            return;
        };
        let value = !get(&self.saved_config());
        if let Err(msg) = self.save_setting(i, Some(ConfigValue::Bool(value)))
            && self.settings.as_ref().is_none_or(|m| m.error.is_none())
        {
            self.toast(msg);
        }
    }

    pub(crate) fn step_setting(&mut self, i: usize, delta: i8) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let Control::Number(spec) = setting.control else {
            return;
        };
        let current = (spec.get)(&self.saved_config());
        let next = step_number(current, &spec, delta);
        if next == current {
            return;
        }
        if let Err(msg) = self.save_setting(i, Some(number_value(next, &spec)))
            && self.settings.as_ref().is_none_or(|m| m.error.is_none())
        {
            self.toast(msg);
        }
    }

    pub(crate) fn activate_setting(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        match setting.control {
            Control::Toggle { .. } => self.toggle_setting(i),
            Control::Number(_) | Control::Text(_) => {}
        }
    }

    pub(crate) fn start_settings_edit(&mut self, i: usize, typed: Option<&str>) {
        if self.settings.as_ref().is_none_or(|m| m.error.is_some()) {
            return;
        }
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let current = match setting.control {
            Control::Number(spec) => format_number((spec.get)(&self.saved_config()), spec.integer),
            Control::Text(spec) => (spec.get)(&self.saved_config()),
            Control::Toggle { .. } => return,
        };
        let mut line = LineEdit::new(&current, 400);
        if let Some(t) = typed {
            line.insert(t);
        }
        if let Some(m) = &mut self.settings {
            m.edit = Some(FieldEdit {
                setting: i,
                line,
                error: None,
            });
            m.reveal = true;
            self.needs_redraw = true;
        }
    }

    fn clear_settings_edit(&mut self) {
        if let Some(m) = &mut self.settings {
            m.edit = None;
        }
        self.needs_redraw = true;
    }

    fn set_settings_edit_error(&mut self, msg: String) {
        if let Some(m) = &mut self.settings {
            if let Some(edit) = &mut m.edit {
                edit.error = Some(msg);
            }
            m.reveal = true;
        }
        self.needs_redraw = true;
    }

    pub(crate) fn commit_settings_edit(&mut self) -> bool {
        let Some((setting_idx, text)) = self
            .settings
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .map(|e| (e.setting, e.line.text().to_string()))
        else {
            return true;
        };
        let config_value = match SETTINGS.get(setting_idx).map(|s| &s.control) {
            Some(Control::Number(spec)) => {
                let value = match parse_number(&text, spec) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.set_settings_edit_error(msg);
                        return false;
                    }
                };
                if value == (spec.get)(&self.saved_config()) {
                    self.clear_settings_edit();
                    return true;
                }
                number_value(value, spec)
            }
            Some(Control::Text(spec)) => {
                let trimmed = text.trim();
                if let Err(msg) = (spec.check)(trimmed) {
                    self.set_settings_edit_error(msg.to_string());
                    return false;
                }
                if trimmed == (spec.get)(&self.saved_config()) {
                    self.clear_settings_edit();
                    return true;
                }
                ConfigValue::Text(trimmed.to_string())
            }
            _ => {
                self.clear_settings_edit();
                return true;
            }
        };
        match self.save_setting(setting_idx, Some(config_value)) {
            Ok(()) => {
                self.clear_settings_edit();
                true
            }
            Err(msg) => {
                self.set_settings_edit_error(msg);
                false
            }
        }
    }

    fn step_settings_focus(&mut self, delta: isize) {
        if let Some(m) = &mut self.settings {
            let count = section_items(m.section).len() + 1;
            m.focus = step_focus(m.focus, count, delta);
            m.reveal = true;
            self.needs_redraw = true;
        }
    }

    /// Único destino del teclado mientras el modal está abierto.
    pub(crate) fn settings_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if self.settings.as_ref().is_some_and(|m| m.edit.is_some()) {
            match decide_edit_input(mods, key, text, &self.keymap) {
                EditDecision::Commit => {
                    self.commit_settings_edit();
                }
                EditDecision::CommitAndFocus(delta) => {
                    if self.commit_settings_edit() {
                        self.step_settings_focus(delta);
                    }
                }
                EditDecision::CommitAndSection(delta) => {
                    if self.commit_settings_edit()
                        && let Some(section) = self.settings.as_ref().map(|m| m.section)
                    {
                        self.select_settings_section(section.step(delta));
                    }
                }
                EditDecision::Cancel => {
                    if let Some(m) = &mut self.settings {
                        m.edit = None;
                        self.needs_redraw = true;
                    }
                }
                EditDecision::CommitAndClose => {
                    let _ = self.commit_settings_edit();
                    self.close_settings();
                }
                EditDecision::Quit => self.action(Action::Quit, el),
                EditDecision::TextAction(a) => {
                    self.text_field_action(a);
                }
                EditDecision::Edit(ek) => {
                    let mut cut = None;
                    let mut redraw = false;
                    if let Some(edit) = self.settings.as_mut().and_then(|m| m.edit.as_mut()) {
                        (redraw, cut) = apply_edit_key(edit, &ek);
                    }
                    if let Some(s) = cut {
                        macos::clipboard_set(&s);
                    }
                    if redraw {
                        self.needs_redraw = true;
                    }
                }
                EditDecision::Ignore => {}
            }
            return;
        }
        if let Some(k) = key {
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
                self.step_settings_focus(-1);
                return;
            }
            if mods == 0 && (k == "down" || k == "tab") {
                self.step_settings_focus(1);
                return;
            }
            if mods == 0 && (k == "left" || k == "right") {
                if let Some((section, focus)) = self.settings.as_ref().map(|m| (m.section, m.focus))
                {
                    let items = section_items(section);
                    if let Some(&setting_idx) = items.get(focus)
                        && matches!(SETTINGS[setting_idx].control, Control::Number(_))
                    {
                        let delta = if k == "left" { -1 } else { 1 };
                        self.step_setting(setting_idx, delta);
                    }
                }
                return;
            }
            if mods == 0 && (k == "space" || k == " " || k == "enter") {
                if let Some((section, focus)) = self.settings.as_ref().map(|m| (m.section, m.focus))
                {
                    let items = section_items(section);
                    if let Some(&setting_idx) = items.get(focus) {
                        if matches!(
                            SETTINGS[setting_idx].control,
                            Control::Number(_) | Control::Text(_)
                        ) {
                            self.start_settings_edit(setting_idx, None);
                        } else {
                            self.activate_setting(setting_idx);
                        }
                    } else if focus == items.len() {
                        self.action(Action::OpenConfig, el);
                    }
                }
                return;
            }
            match self.keymap.lookup(mods, k) {
                Some(Action::Settings) => {
                    self.close_settings();
                    return;
                }
                Some(Action::Quit) => {
                    self.action(Action::Quit, el);
                    return;
                }
                _ => {}
            }
        }
        if let Some(t) = number_start_text(mods, text)
            && let Some((section, focus)) = self.settings.as_ref().map(|m| (m.section, m.focus))
        {
            let items = section_items(section);
            if let Some(&setting_idx) = items.get(focus)
                && matches!(SETTINGS[setting_idx].control, Control::Number(_))
            {
                self.start_settings_edit(setting_idx, Some(t));
            }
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
    fn toggles_coinciden_con_claves_reales_del_template() {
        for s in &SETTINGS {
            if let Control::Toggle { get } = s.control {
                for v in [true, false] {
                    let nuevo = config::set_value_in(
                        Config::TEMPLATE,
                        s.table,
                        s.key,
                        &ConfigValue::Bool(v),
                    )
                    .unwrap_or_else(|e| panic!("set_value_in falló para {} = {v}: {e}", s.key));
                    let parsed = Config::parse(&nuevo).unwrap_or_else(|e| {
                        panic!("Config::parse falló para {} = {v}: {e}", s.key)
                    });
                    assert_eq!(get(&parsed), v, "clave {} con valor {v}", s.key);
                }
            }
        }
    }

    #[test]
    fn format_number_sin_ceros_sobrantes() {
        assert_eq!(format_number(14.0, false), "14");
        assert_eq!(format_number(13.5, false), "13.5");
        assert_eq!(format_number(-0.5, false), "-0.5");
        assert_eq!(format_number(-0.0, false), "0");
        assert_eq!(format_number(13.25, false), "13.25");
        assert_eq!(format_number(13.1_f32 - 0.5_f32, false), "12.6");
        assert_eq!(format_number(160.0, true), "160");
        assert_eq!(format_number(200_000.0, true), "200000");
        assert_eq!(format_number(-0.0, true), "0");
    }

    #[test]
    fn parse_number_acepta_coma_punto_y_espacios_y_valida_errores() {
        let float_spec = NumberSpec {
            get: |c| c.line_height,
            min: -4.0,
            max: 20.0,
            step: 0.5,
            integer: false,
        };
        assert_eq!(parse_number(" 13.5 ", &float_spec), Ok(13.5));
        assert_eq!(parse_number("  13,5\t", &float_spec), Ok(13.5));
        assert_eq!(parse_number("-0,5", &float_spec), Ok(-0.5));
        assert_eq!(parse_number("-4", &float_spec), Ok(-4.0));
        assert_eq!(parse_number("20", &float_spec), Ok(20.0));
        assert_eq!(
            parse_number("", &float_spec),
            Err("Escribe un número".to_string())
        );
        assert_eq!(
            parse_number("abc", &float_spec),
            Err("Escribe un número".to_string())
        );
        assert_eq!(
            parse_number("NaN", &float_spec),
            Err("Escribe un número".to_string())
        );
        assert_eq!(
            parse_number("inf", &float_spec),
            Err("Escribe un número".to_string())
        );
        assert_eq!(
            parse_number("-5", &float_spec),
            Err("Entre -4 y 20".to_string())
        );
        assert_eq!(
            parse_number("20.5", &float_spec),
            Err("Entre -4 y 20".to_string())
        );

        let int_spec = NumberSpec {
            get: |c| c.sidebar_width,
            min: 160.0,
            max: 480.0,
            step: 10.0,
            integer: true,
        };
        assert_eq!(parse_number(" 240 ", &int_spec), Ok(240.0));
        assert_eq!(
            parse_number("240.5", &int_spec),
            Err("Escribe un número entero".to_string())
        );
        assert_eq!(
            parse_number("240,5", &int_spec),
            Err("Escribe un número entero".to_string())
        );
        assert_eq!(
            parse_number("100", &int_spec),
            Err("Entre 160 y 480".to_string())
        );
        assert_eq!(
            parse_number("500", &int_spec),
            Err("Entre 160 y 480".to_string())
        );
    }

    #[test]
    fn step_number_avanza_y_limita_al_rango() {
        let float_spec = NumberSpec {
            get: |c| c.line_height,
            min: -4.0,
            max: 20.0,
            step: 0.5,
            integer: false,
        };
        assert_eq!(step_number(0.0, &float_spec, 1), 0.5);
        assert_eq!(step_number(0.0, &float_spec, -1), -0.5);
        assert_eq!(step_number(-0.5, &float_spec, 1), 0.0);
        assert_eq!(step_number(-4.0, &float_spec, -1), -4.0);
        assert_eq!(step_number(20.0, &float_spec, 1), 20.0);

        let int_spec = NumberSpec {
            get: |c| c.scrollback as f32,
            min: 0.0,
            max: 200_000.0,
            step: 1000.0,
            integer: true,
        };
        assert_eq!(step_number(10_000.0, &int_spec, 1), 11_000.0);
        assert_eq!(step_number(500.0, &int_spec, -1), 0.0);
        assert_eq!(step_number(199_500.0, &int_spec, 1), 200_000.0);
    }

    #[test]
    fn number_value_elige_integer_o_float() {
        let float_spec = NumberSpec {
            get: |c| c.font_size,
            min: 6.0,
            max: 72.0,
            step: 1.0,
            integer: false,
        };
        assert_eq!(number_value(13.5, &float_spec), ConfigValue::Float(13.5));

        let int_spec = NumberSpec {
            get: |c| c.sidebar_width,
            min: 160.0,
            max: 480.0,
            step: 10.0,
            integer: true,
        };
        assert_eq!(number_value(240.0, &int_spec), ConfigValue::Integer(240));
    }

    #[test]
    fn numeros_van_y_vuelven_y_respetan_limites_de_config_parse() {
        for s in &SETTINGS {
            let Control::Number(spec) = s.control else {
                continue;
            };
            let mid = step_number(spec.min, &spec, 1);
            for v in [spec.min, mid, spec.max] {
                let cv = number_value(v, &spec);
                let nuevo = config::set_value_in(Config::TEMPLATE, s.table, s.key, &cv)
                    .unwrap_or_else(|e| panic!("set_value_in falló para {} = {v}: {e}", s.key));
                let parsed = Config::parse(&nuevo)
                    .unwrap_or_else(|e| panic!("Config::parse falló para {} = {v}: {e}", s.key));
                assert_eq!((spec.get)(&parsed), v, "clave {} con valor {v}", s.key);
            }

            if s.key != "scrollback" {
                let under = number_value(spec.min - 1.0, &spec);
                let nuevo = config::set_value_in(Config::TEMPLATE, s.table, s.key, &under)
                    .unwrap_or_else(|e| panic!("set_value_in min-1 falló para {}: {e}", s.key));
                let parsed = Config::parse(&nuevo)
                    .unwrap_or_else(|e| panic!("Config::parse min-1 falló para {}: {e}", s.key));
                assert_eq!((spec.get)(&parsed), spec.min, "clave {} con min - 1", s.key);
            }

            let over = number_value(spec.max + 1.0, &spec);
            let nuevo = config::set_value_in(Config::TEMPLATE, s.table, s.key, &over)
                .unwrap_or_else(|e| panic!("set_value_in max+1 falló para {}: {e}", s.key));
            let parsed = Config::parse(&nuevo)
                .unwrap_or_else(|e| panic!("Config::parse max+1 falló para {}: {e}", s.key));
            assert_eq!((spec.get)(&parsed), spec.max, "clave {} con max + 1", s.key);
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

    #[test]
    fn decide_edit_input_clasifica_teclas_en_edicion() {
        let km = Keymap::new(&std::collections::BTreeMap::new());
        assert_eq!(
            decide_edit_input(0, Some("enter"), None, &km),
            EditDecision::Commit
        );
        assert_eq!(
            decide_edit_input(0, Some("escape"), None, &km),
            EditDecision::Cancel
        );
        assert_eq!(
            decide_edit_input(0, Some("tab"), Some("\t"), &km),
            EditDecision::CommitAndFocus(1)
        );
        assert_eq!(
            decide_edit_input(0, Some("down"), None, &km),
            EditDecision::CommitAndFocus(1)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_SHIFT, Some("tab"), None, &km),
            EditDecision::CommitAndFocus(-1)
        );
        assert_eq!(
            decide_edit_input(0, Some("up"), None, &km),
            EditDecision::CommitAndFocus(-1)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("up"), None, &km),
            EditDecision::CommitAndSection(-1)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("down"), None, &km),
            EditDecision::CommitAndSection(1)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some(","), None, &km),
            EditDecision::CommitAndClose
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("q"), None, &km),
            EditDecision::Quit
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("a"), None, &km),
            EditDecision::TextAction(Action::SelectAll)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("c"), None, &km),
            EditDecision::TextAction(Action::Copy)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("v"), None, &km),
            EditDecision::TextAction(Action::Paste)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("x"), None, &km),
            EditDecision::Edit(EditKey::Cut)
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("left"), None, &km),
            EditDecision::Edit(EditKey::Left { to_start: true })
        );
        assert_eq!(
            decide_edit_input(0, Some("backspace"), None, &km),
            EditDecision::Edit(EditKey::Backspace {
                word: false,
                to_start: false,
            })
        );
        assert_eq!(
            decide_edit_input(0, Some("5"), Some("5"), &km),
            EditDecision::Edit(EditKey::Text("5".into()))
        );
        assert_eq!(
            decide_edit_input(0, None, Some("."), &km),
            EditDecision::Edit(EditKey::Text(".".into()))
        );
        assert_eq!(
            decide_edit_input(keys::MOD_CMD, Some("t"), None, &km),
            EditDecision::Ignore
        );
    }

    #[test]
    fn apply_edit_key_limpia_error_al_cambiar_y_corta() {
        let mut edit = FieldEdit {
            setting: 4,
            line: LineEdit::new("999", 400),
            error: Some("Entre 6 y 72".into()),
        };
        assert_eq!(
            apply_edit_key(&mut edit, &EditKey::Left { to_start: false }),
            (true, None)
        );
        assert!(edit.error.is_some());

        assert_eq!(
            apply_edit_key(&mut edit, &EditKey::Text("1".into())),
            (true, None)
        );
        assert!(edit.error.is_none());
        assert_eq!(edit.line.text(), "9919");

        edit.error = Some("Entre 6 y 72".into());
        assert_eq!(
            apply_edit_key(&mut edit, &EditKey::Cut),
            (true, Some("9919".into()))
        );
        assert!(edit.error.is_none());
        assert_eq!(edit.line.text(), "");
    }

    #[test]
    fn number_start_text_acepta_solo_digito_o_guion_sin_cmd_ctrl_alt() {
        assert_eq!(number_start_text(0, Some("0")), Some("0"));
        assert_eq!(number_start_text(0, Some("9")), Some("9"));
        assert_eq!(number_start_text(0, Some("-")), Some("-"));
        assert_eq!(number_start_text(keys::MOD_SHIFT, Some("5")), Some("5"));
        assert_eq!(number_start_text(0, Some("a")), None);
        assert_eq!(number_start_text(0, Some(".")), None);
        assert_eq!(number_start_text(0, Some("12")), None);
        assert_eq!(number_start_text(0, Some("")), None);
        assert_eq!(number_start_text(0, None), None);
        assert_eq!(number_start_text(keys::MOD_CMD, Some("-")), None);
        assert_eq!(number_start_text(keys::MOD_CTRL, Some("1")), None);
        assert_eq!(number_start_text(keys::MOD_ALT, Some("1")), None);
    }

    #[test]
    fn check_any_acepta_vacio_y_cualquier_texto() {
        assert_eq!(check_any(""), Ok(()));
        assert_eq!(check_any("--model opus"), Ok(()));
        assert_eq!(check_any("--flag \"con espacios\""), Ok(()));
    }

    #[test]
    fn check_worktrees_dir_valida_rutas_absolutas_o_tilde() {
        assert_eq!(check_worktrees_dir("~"), Ok(()));
        assert_eq!(check_worktrees_dir("~/"), Ok(()));
        assert_eq!(check_worktrees_dir("~/heavyweight-worktrees"), Ok(()));
        assert_eq!(check_worktrees_dir("/"), Ok(()));
        assert_eq!(check_worktrees_dir("/tmp/worktrees"), Ok(()));

        let err = Err("Usa una ruta completa o que empiece con ~/");
        assert_eq!(check_worktrees_dir(""), err);
        assert_eq!(check_worktrees_dir("worktrees"), err);
        assert_eq!(check_worktrees_dir("./worktrees"), err);
        assert_eq!(check_worktrees_dir("../worktrees"), err);
        assert_eq!(check_worktrees_dir("~otro/worktrees"), err);
    }

    #[test]
    fn check_branch_valida_vacio_espacios_y_guion_inicial() {
        assert_eq!(check_branch("main"), Ok(()));
        assert_eq!(check_branch("origin/main"), Ok(()));
        assert_eq!(check_branch("feat/mi-rama"), Ok(()));

        assert_eq!(check_branch(""), Err("No puede quedar vacía"));
        assert_eq!(check_branch("-main"), Err("No es un nombre de rama válido"));
        assert_eq!(check_branch("-"), Err("No es un nombre de rama válido"));
        assert_eq!(
            check_branch("origin main"),
            Err("No es un nombre de rama válido")
        );
        assert_eq!(
            check_branch("origin\tmain"),
            Err("No es un nombre de rama válido")
        );
    }

    #[test]
    fn check_remote_valida_vacio_espacios_y_guion_inicial() {
        assert_eq!(check_remote("origin"), Ok(()));
        assert_eq!(check_remote("upstream"), Ok(()));
        assert_eq!(check_remote("mi-remoto"), Ok(()));

        assert_eq!(check_remote(""), Err("No puede quedar vacío"));
        assert_eq!(
            check_remote("-origin"),
            Err("No es un nombre de remoto válido")
        );
        assert_eq!(check_remote("-"), Err("No es un nombre de remoto válido"));
        assert_eq!(
            check_remote("mi remoto"),
            Err("No es un nombre de remoto válido")
        );
        assert_eq!(
            check_remote("mi\tremoto"),
            Err("No es un nombre de remoto válido")
        );
    }

    #[test]
    fn check_shell_valida_vacio_y_ejecutable_absoluto() {
        assert_eq!(check_shell(""), Ok(()));
        assert_eq!(check_shell("/bin/sh"), Ok(()));

        let err = Err("No es la ruta de un programa ejecutable");
        assert_eq!(check_shell("sh"), err);
        assert_eq!(check_shell("bin/sh"), err);
        assert_eq!(check_shell("/bin"), err);
        assert_eq!(check_shell("/ruta/que/no/existe/shell"), err);

        let dir = std::env::temp_dir().join(format!("hw-check-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let no_exec = dir.join("no-exec");
        std::fs::write(&no_exec, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&no_exec, std::fs::Permissions::from_mode(0o644)).unwrap();
        let exec = dir.join("exec");
        std::fs::write(&exec, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(check_shell(no_exec.to_str().unwrap()), err);
        assert_eq!(check_shell(exec.to_str().unwrap()), Ok(()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn textos_van_y_vuelven_por_template_y_get() {
        let mut count = 0usize;
        for s in &SETTINGS {
            let Control::Text(spec) = s.control else {
                continue;
            };
            count += 1;
            let valores: &[&str] = match s.key {
                "agent_args" => &["", "--model sonnet --verbose"],
                "worktrees_dir" => &["~", "~/otros-worktrees", "/tmp/wt"],
                "base" => &["main", "upstream/develop"],
                "remote" => &["upstream", "mi-remoto"],
                "shell" => &["", "/bin/sh"],
                other => panic!("clave de texto sin casos de prueba: {other}"),
            };
            for &v in valores {
                assert_eq!(
                    (spec.check)(v),
                    Ok(()),
                    "check falló para {} = {v:?}",
                    s.key
                );
                let nuevo = config::set_value_in(
                    Config::TEMPLATE,
                    s.table,
                    s.key,
                    &ConfigValue::Text(v.to_string()),
                )
                .unwrap_or_else(|e| panic!("set_value_in falló para {} = {v:?}: {e}", s.key));
                let parsed = Config::parse(&nuevo)
                    .unwrap_or_else(|e| panic!("Config::parse falló para {} = {v:?}: {e}", s.key));
                assert_eq!((spec.get)(&parsed), v, "clave {} con valor {v:?}", s.key);
            }
        }
        assert_eq!(count, 5);
    }
}
