//! Atajos de la app y codificación de teclas hacia el PTY (legacy + kitty CSI u).
//!
//! El codificador está inspirado en `alacritty/src/input/keyboard.rs`
//! (Apache-2.0 / MIT), simplificado para Heavyweight.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use alacritty_terminal::term::TermMode;
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    NewTab,
    RenameTab,
    Close,
    SplitRight,
    SplitDown,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    Tab(u8),
    PrevTab,
    NextTab,
    Project(u8),
    PrevProject,
    NextProject,
    ToggleSidebar,
    NextAttention,
    NewProject,
    CloseProject,
    Zoom,
    Clear,
    Copy,
    Paste,
    SelectAll,
    Find,
    FindNext,
    FindPrev,
    FontBigger,
    FontSmaller,
    FontReset,
    Settings,
    OpenConfig,
    ReloadConfig,
    CheckUpdates,
    InstallUpdate,
    ScrollPageUp,
    ScrollPageDown,
    ScrollTop,
    ScrollBottom,
    GoBack,
    GoForward,
    Dashboard,
    TaskList,
    NewTask,
    TaskCard,
    ReviewTask,
    ReviewProject,
    FinishTask,
    NavMode,
    Shortcuts,
    Palette,
    OpenFile,
    FileTree,
    SearchCode,
    Quit,
}

impl Action {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        let num = |p: &str| {
            s.strip_prefix(p)
                .and_then(|n| n.parse::<u8>().ok())
                .filter(|n| (1..=9).contains(n))
        };
        if let Some(n) = num("tab_") {
            return Some(Self::Tab(n));
        }
        if let Some(n) = num("project_") {
            return Some(Self::Project(n));
        }
        Some(match s.as_str() {
            "new_tab" => Self::NewTab,
            "rename_tab" => Self::RenameTab,
            "close" | "close_pane" => Self::Close,
            "split_right" => Self::SplitRight,
            "split_down" => Self::SplitDown,
            "focus_left" => Self::FocusLeft,
            "focus_right" => Self::FocusRight,
            "focus_up" => Self::FocusUp,
            "focus_down" => Self::FocusDown,
            "prev_tab" => Self::PrevTab,
            "next_tab" => Self::NextTab,
            "prev_project" => Self::PrevProject,
            "next_project" => Self::NextProject,
            "toggle_sidebar" => Self::ToggleSidebar,
            "next_attention" => Self::NextAttention,
            "new_project" => Self::NewProject,
            "close_project" => Self::CloseProject,
            "zoom" => Self::Zoom,
            "clear" => Self::Clear,
            "copy" => Self::Copy,
            "paste" => Self::Paste,
            "select_all" => Self::SelectAll,
            "find" => Self::Find,
            "find_next" => Self::FindNext,
            "find_prev" => Self::FindPrev,
            "font_bigger" => Self::FontBigger,
            "font_smaller" => Self::FontSmaller,
            "font_reset" => Self::FontReset,
            "settings" => Self::Settings,
            "open_config" => Self::OpenConfig,
            "reload_config" => Self::ReloadConfig,
            "check_updates" => Self::CheckUpdates,
            "install_update" => Self::InstallUpdate,
            "scroll_page_up" => Self::ScrollPageUp,
            "scroll_page_down" => Self::ScrollPageDown,
            "scroll_top" => Self::ScrollTop,
            "scroll_bottom" => Self::ScrollBottom,
            "go_back" => Self::GoBack,
            "go_forward" => Self::GoForward,
            "dashboard" => Self::Dashboard,
            "task_list" => Self::TaskList,
            "new_task" => Self::NewTask,
            "task_card" => Self::TaskCard,
            "review_task" => Self::ReviewTask,
            "review_project" => Self::ReviewProject,
            "finish_task" => Self::FinishTask,
            "nav_mode" => Self::NavMode,
            "shortcuts" => Self::Shortcuts,
            "palette" => Self::Palette,
            "open_file" => Self::OpenFile,
            "file_tree" => Self::FileTree,
            "search_code" => Self::SearchCode,
            "quit" => Self::Quit,
            _ => return None,
        })
    }

    /// Etiqueta para el menú nativo.
    pub fn label(self) -> String {
        match self {
            Self::NewTab => "Nueva terminal".into(),
            Self::RenameTab => "Renombrar tab".into(),
            Self::Close => "Cerrar terminal".into(),
            Self::SplitRight => "Dividir a la derecha".into(),
            Self::SplitDown => "Dividir hacia abajo".into(),
            Self::FocusLeft => "Foco a la izquierda o tab anterior".into(),
            Self::FocusRight => "Foco a la derecha o tab siguiente".into(),
            Self::FocusUp => "Foco arriba".into(),
            Self::FocusDown => "Foco abajo".into(),
            Self::Tab(n) => format!("Tab {n}"),
            Self::PrevTab => "Tab anterior".into(),
            Self::NextTab => "Tab siguiente".into(),
            Self::Project(n) => format!("Proyecto {n}"),
            Self::PrevProject => "Proyecto anterior".into(),
            Self::NextProject => "Proyecto siguiente".into(),
            Self::ToggleSidebar => "Mostrar/ocultar panel lateral".into(),
            Self::NextAttention => "Siguiente agente que necesita atención".into(),
            Self::NewProject => "Nuevo espacio de trabajo".into(),
            Self::CloseProject => "Cerrar proyecto".into(),
            Self::Zoom => "Zoom del pane".into(),
            Self::Clear => "Limpiar".into(),
            Self::Copy => "Copiar".into(),
            Self::Paste => "Pegar".into(),
            Self::SelectAll => "Seleccionar todo".into(),
            Self::Find => "Buscar…".into(),
            Self::FindNext => "Buscar siguiente".into(),
            Self::FindPrev => "Buscar anterior".into(),
            Self::FontBigger => "Agrandar fuente".into(),
            Self::FontSmaller => "Achicar fuente".into(),
            Self::FontReset => "Tamaño de fuente original".into(),
            Self::Settings => "Configuración…".into(),
            Self::OpenConfig => "Abrir config.toml".into(),
            Self::ReloadConfig => "Recargar configuración".into(),
            Self::CheckUpdates => "Buscar actualizaciones…".into(),
            Self::InstallUpdate => "Instalar actualización…".into(),
            Self::ScrollPageUp => "Subir una página".into(),
            Self::ScrollPageDown => "Bajar una página".into(),
            Self::ScrollTop => "Ir al inicio".into(),
            Self::ScrollBottom => "Ir al final".into(),
            Self::GoBack => "Atrás".into(),
            Self::GoForward => "Adelante".into(),
            Self::Dashboard => "Todas las tareas".into(),
            Self::TaskList => "Lista de tareas".into(),
            Self::NewTask => "Nueva tarea".into(),
            Self::TaskCard => "Ficha de la tarea".into(),
            Self::ReviewTask => "Ver cambios de la tarea".into(),
            Self::ReviewProject => "Ver cambios del proyecto".into(),
            Self::FinishTask => "Terminar tarea".into(),
            Self::NavMode => "Modo navegación".into(),
            Self::Shortcuts => "Atajos de teclado".into(),
            Self::Palette => "Paleta de comandos…".into(),
            Self::OpenFile => "Abrir archivo…".into(),
            Self::FileTree => "Árbol de archivos".into(),
            Self::SearchCode => "Buscar en el código…".into(),
            Self::Quit => "Salir de Heavyweight".into(),
        }
    }
}

pub const MOD_SHIFT: u8 = 1;
pub const MOD_ALT: u8 = 2;
pub const MOD_CTRL: u8 = 4;
pub const MOD_CMD: u8 = 8;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    pub mods: u8,
    /// Tecla en minúsculas: "t", "1", "[", "left", "enter", "pageup"…
    pub key: String,
}

impl Chord {
    pub fn parse(s: &str) -> Option<Self> {
        let mut mods = 0u8;
        let mut key = None;
        let s = s.trim().to_ascii_lowercase();
        // "cmd++" → tecla "+".
        let parts: Vec<&str> = if s.ends_with("++") {
            let mut v: Vec<&str> = s[..s.len() - 2].split('+').collect();
            v.push("+");
            v
        } else {
            s.split('+').collect()
        };
        for part in parts {
            match part.trim() {
                "cmd" | "command" | "super" => mods |= MOD_CMD,
                "ctrl" | "control" => mods |= MOD_CTRL,
                "alt" | "opt" | "option" => mods |= MOD_ALT,
                "shift" => mods |= MOD_SHIFT,
                "" => {}
                k => key = Some(normalize_key(k)),
            }
        }
        let key = key?;
        if key == "?" {
            return Some(Self {
                mods: mods | MOD_SHIFT,
                key: "/".into(),
            });
        }
        Some(Self { mods, key })
    }

    /// Formato que entiende `muda` para el acelerador del menú.
    pub fn to_muda(&self) -> Option<String> {
        let mut s = String::new();
        if self.mods & MOD_CMD != 0 {
            s.push_str("Cmd+");
        }
        if self.mods & MOD_CTRL != 0 {
            s.push_str("Ctrl+");
        }
        if self.mods & MOD_ALT != 0 {
            s.push_str("Alt+");
        }
        if self.mods & MOD_SHIFT != 0 {
            s.push_str("Shift+");
        }
        let k = match self.key.as_str() {
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "up" => "ArrowUp",
            "down" => "ArrowDown",
            "enter" => "Enter",
            "tab" => "Tab",
            "pageup" => "PageUp",
            "pagedown" => "PageDown",
            "home" => "Home",
            "end" => "End",
            "[" => "BracketLeft",
            "]" => "BracketRight",
            "=" => "Equal",
            "-" => "Minus",
            "," => "Comma",
            "." => "Period",
            "/" => "Slash",
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => {
                s.push_str(&k.to_ascii_uppercase());
                return Some(s);
            }
            _ => return None,
        };
        s.push_str(k);
        Some(s)
    }

    pub fn to_symbols(&self) -> String {
        let question = self.key == "/" && self.mods & MOD_SHIFT != 0;
        let mut s = String::new();
        if self.mods & MOD_CMD != 0 {
            s.push('⌘');
        }
        if self.mods & MOD_CTRL != 0 {
            s.push('⌃');
        }
        if self.mods & MOD_ALT != 0 {
            s.push('⌥');
        }
        if self.mods & MOD_SHIFT != 0 && !question {
            s.push('⇧');
        }
        if question {
            s.push('?');
            return s;
        }
        let k = match self.key.as_str() {
            "left" => "←",
            "right" => "→",
            "up" => "↑",
            "down" => "↓",
            "enter" => "↩",
            "tab" => "⇥",
            "escape" => "Esc",
            "backspace" => "⌫",
            "delete" => "⌦",
            "space" => "Space",
            "pageup" => "⇞",
            "pagedown" => "⇟",
            "home" => "↖",
            "end" => "↘",
            other => {
                s.push_str(&other.to_uppercase());
                return s;
            }
        };
        s.push_str(k);
        s
    }
}

fn normalize_key(k: &str) -> String {
    match k {
        "return" => "enter".into(),
        "esc" => "escape".into(),
        "arrowleft" => "left".into(),
        "arrowright" => "right".into(),
        "arrowup" => "up".into(),
        "arrowdown" => "down".into(),
        "plus" => "+".into(),
        "minus" => "-".into(),
        "equal" => "=".into(),
        other => other.into(),
    }
}

pub fn mods_bits(m: ModifiersState) -> u8 {
    let mut b = 0;
    if m.shift_key() {
        b |= MOD_SHIFT;
    }
    if m.alt_key() {
        b |= MOD_ALT;
    }
    if m.control_key() {
        b |= MOD_CTRL;
    }
    if m.super_key() {
        b |= MOD_CMD;
    }
    b
}

/// Nombre de tecla normalizado para buscar atajos (independiente de Option).
pub fn chord_key(event: &KeyEvent) -> Option<String> {
    let key = event.key_without_modifiers();
    Some(match key {
        Key::Character(s) => s.to_lowercase(),
        Key::Named(n) => match n {
            NamedKey::ArrowLeft => "left".into(),
            NamedKey::ArrowRight => "right".into(),
            NamedKey::ArrowUp => "up".into(),
            NamedKey::ArrowDown => "down".into(),
            NamedKey::Enter => "enter".into(),
            NamedKey::Tab => "tab".into(),
            NamedKey::PageUp => "pageup".into(),
            NamedKey::PageDown => "pagedown".into(),
            NamedKey::Home => "home".into(),
            NamedKey::End => "end".into(),
            NamedKey::Escape => "escape".into(),
            NamedKey::Backspace => "backspace".into(),
            NamedKey::Delete => "delete".into(),
            NamedKey::Space => "space".into(),
            _ => return None,
        },
        _ => return None,
    })
}

pub fn produced_text(event: &KeyEvent) -> Option<String> {
    match &event.logical_key {
        Key::Character(s) if !s.is_empty() => Some(s.to_string()),
        _ => None,
    }
}

pub fn chord_text(chord: &Chord) -> Option<String> {
    let mut chars = chord.key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    if chord.mods & MOD_SHIFT == 0 {
        return Some(c.to_string());
    }
    Some(match c {
        '/' => "?".into(),
        c if c.is_ascii_alphabetic() => c.to_ascii_uppercase().to_string(),
        c => c.to_string(),
    })
}

fn chord_by_text(mods: u8, text: &str) -> Chord {
    if text == "?" {
        return Chord {
            mods: mods | MOD_SHIFT,
            key: "/".into(),
        };
    }
    Chord {
        mods: mods & !MOD_SHIFT,
        key: text.to_lowercase(),
    }
}

pub struct Keymap {
    pub map: BTreeMap<Chord, Action>,
}

impl Keymap {
    pub fn new(overrides: &BTreeMap<String, String>) -> Self {
        let mut map = BTreeMap::new();
        let mut bind = |c: &str, a: Action| {
            if let Some(ch) = Chord::parse(c) {
                map.insert(ch, a);
            }
        };
        bind("cmd+t", Action::NewTab);
        bind("cmd+shift+e", Action::RenameTab);
        bind("cmd+w", Action::Close);
        bind("cmd+d", Action::SplitRight);
        bind("cmd+shift+d", Action::SplitDown);
        bind("cmd+alt+left", Action::FocusLeft);
        bind("cmd+alt+right", Action::FocusRight);
        bind("cmd+alt+up", Action::FocusUp);
        bind("cmd+alt+down", Action::FocusDown);
        for n in 1..=9u8 {
            bind(&format!("cmd+{n}"), Action::Tab(n));
            bind(&format!("cmd+alt+{n}"), Action::Project(n));
        }
        bind("cmd+shift+[", Action::PrevTab);
        bind("cmd+shift+]", Action::NextTab);
        bind("ctrl+tab", Action::NextTab);
        bind("ctrl+shift+tab", Action::PrevTab);
        bind("cmd+shift+up", Action::PrevProject);
        bind("cmd+shift+down", Action::NextProject);
        bind("cmd+b", Action::ToggleSidebar);
        bind("ctrl+1", Action::ToggleSidebar);
        bind("cmd+shift+a", Action::NextAttention);
        bind("cmd+n", Action::NewProject);
        bind("cmd+shift+w", Action::CloseProject);
        bind("cmd+enter", Action::Zoom);
        bind("cmd+k", Action::Clear);
        bind("cmd+c", Action::Copy);
        bind("cmd+v", Action::Paste);
        bind("cmd+a", Action::SelectAll);
        bind("cmd+f", Action::Find);
        bind("cmd+g", Action::FindNext);
        bind("cmd+shift+g", Action::FindPrev);
        bind("cmd+=", Action::FontBigger);
        bind("cmd++", Action::FontBigger);
        bind("cmd+-", Action::FontSmaller);
        bind("cmd+0", Action::FontReset);
        bind("cmd+,", Action::Settings);
        bind("cmd+shift+r", Action::ReloadConfig);
        bind("shift+pageup", Action::ScrollPageUp);
        bind("shift+pagedown", Action::ScrollPageDown);
        bind("cmd+home", Action::ScrollTop);
        bind("cmd+end", Action::ScrollBottom);
        bind("cmd+left", Action::GoBack);
        bind("cmd+right", Action::GoForward);
        bind("cmd+shift+l", Action::Dashboard);
        bind("cmd+l", Action::TaskList);
        bind("cmd+shift+n", Action::NewTask);
        bind("cmd+i", Action::TaskCard);
        bind("cmd+shift+v", Action::ReviewTask);
        bind("cmd+alt+v", Action::ReviewProject);
        bind("cmd+j", Action::NavMode);
        bind("cmd+shift+/", Action::Shortcuts);
        bind("cmd+p", Action::Palette);
        bind("cmd+o", Action::OpenFile);
        bind("cmd+shift+o", Action::FileTree);
        bind("cmd+shift+f", Action::SearchCode);
        bind("cmd+q", Action::Quit);
        for (chord, action) in overrides {
            let Some(c) = Chord::parse(chord) else {
                log::warn!("atajo inválido: {chord}");
                continue;
            };
            if action == "none" || action.is_empty() {
                map.remove(&c);
            } else if let Some(a) = Action::parse(action) {
                map.insert(c, a);
            } else {
                log::warn!("acción desconocida: {action}");
            }
        }
        Self { map }
    }

    pub fn lookup(&self, mods: u8, key: &str) -> Option<Action> {
        self.map
            .get(&Chord {
                mods,
                key: key.to_string(),
            })
            .copied()
    }

    pub fn lookup_with_text(&self, mods: u8, key: &str, text: Option<&str>) -> Option<Action> {
        self.lookup(mods, key).or_else(|| {
            let text = text.filter(|t| t.to_lowercase() != key.to_lowercase())?;
            let alt = chord_by_text(mods, text);
            self.map.get(&alt).copied()
        })
    }

    pub fn chords_for(&self, action: Action) -> Vec<&Chord> {
        self.map
            .iter()
            .filter(|(_, a)| **a == action)
            .map(|(c, _)| c)
            .collect()
    }

    /// Primer atajo asignado a una acción (para mostrarlo en el menú).
    pub fn chord_for(&self, action: Action) -> Option<&Chord> {
        self.map.iter().find(|(_, a)| **a == action).map(|(c, _)| c)
    }
}

// ------------------------------------------------------------ codificador

/// Opciones de interpretación de Option.
#[derive(Debug, Clone, Copy)]
pub struct EncodeOpts {
    pub option_as_alt: bool,
}

/// Convierte una tecla en bytes para el PTY. `None` = no enviar nada.
pub fn encode(
    event: &KeyEvent,
    mods: ModifiersState,
    mode: TermMode,
    opts: EncodeOpts,
) -> Option<Vec<u8>> {
    let kitty = mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL);
    let report_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let report_events = mode.contains(TermMode::REPORT_EVENT_TYPES);

    if event.state == ElementState::Released {
        if kitty && report_events && report_all {
            return kitty_encode(event, mods, mode, opts, 3);
        }
        return None;
    }
    if kitty {
        let ev = if event.repeat && report_events { 2 } else { 1 };
        if let Some(b) = kitty_encode(event, mods, mode, opts, ev) {
            return Some(b);
        }
    }
    legacy_encode(event, mods, mode, opts)
}

fn alt_active(mods: ModifiersState, opts: EncodeOpts) -> bool {
    mods.alt_key() && opts.option_as_alt
}

/// Parámetro de modificadores estilo xterm (1 + bits).
fn mod_param(mods: ModifiersState, opts: EncodeOpts) -> u8 {
    let mut m = 0;
    if mods.shift_key() {
        m |= 1;
    }
    if alt_active(mods, opts) {
        m |= 2;
    }
    if mods.control_key() {
        m |= 4;
    }
    if mods.super_key() {
        m |= 8;
    }
    m + 1
}

fn legacy_encode(
    event: &KeyEvent,
    mods: ModifiersState,
    mode: TermMode,
    opts: EncodeOpts,
) -> Option<Vec<u8>> {
    let alt = alt_active(mods, opts);
    let m = mod_param(mods, opts);
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let csi_mod = |final_: &str, ss3: bool| -> Vec<u8> {
        if m > 1 {
            format!("\x1b[1;{m}{final_}").into_bytes()
        } else if ss3 {
            format!("\x1bO{final_}").into_bytes()
        } else {
            format!("\x1b[{final_}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if m > 1 {
            format!("\x1b[{n};{m}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    let esc_prefix = |mut v: Vec<u8>| -> Vec<u8> {
        if alt {
            v.insert(0, 0x1b);
        }
        v
    };

    if let Key::Named(named) = &event.logical_key {
        let bytes = match named {
            NamedKey::Enter => {
                if mods.shift_key() || alt {
                    b"\x1b\r".to_vec()
                } else {
                    b"\r".to_vec()
                }
            }
            NamedKey::Tab => {
                if mods.shift_key() {
                    b"\x1b[Z".to_vec()
                } else {
                    esc_prefix(b"\t".to_vec())
                }
            }
            NamedKey::Backspace => {
                if mods.control_key() {
                    esc_prefix(vec![0x08])
                } else if mods.alt_key() && !opts.option_as_alt {
                    // Option+Backspace borra palabra (convención macOS).
                    vec![0x1b, 0x7f]
                } else {
                    esc_prefix(vec![0x7f])
                }
            }
            NamedKey::Escape => esc_prefix(vec![0x1b]),
            NamedKey::Space => {
                if mods.control_key() {
                    esc_prefix(vec![0])
                } else {
                    esc_prefix(b" ".to_vec())
                }
            }
            NamedKey::ArrowUp => csi_mod("A", app_cursor),
            NamedKey::ArrowDown => csi_mod("B", app_cursor),
            NamedKey::ArrowRight => {
                if mods.alt_key() && !opts.option_as_alt {
                    b"\x1bf".to_vec()
                } else {
                    csi_mod("C", app_cursor)
                }
            }
            NamedKey::ArrowLeft => {
                if mods.alt_key() && !opts.option_as_alt {
                    b"\x1bb".to_vec()
                } else {
                    csi_mod("D", app_cursor)
                }
            }
            NamedKey::Home => csi_mod("H", app_cursor),
            NamedKey::End => csi_mod("F", app_cursor),
            NamedKey::PageUp => tilde(5),
            NamedKey::PageDown => tilde(6),
            NamedKey::Insert => tilde(2),
            NamedKey::Delete => tilde(3),
            NamedKey::F1 => csi_mod("P", true),
            NamedKey::F2 => csi_mod("Q", true),
            NamedKey::F3 => csi_mod("R", true),
            NamedKey::F4 => csi_mod("S", true),
            NamedKey::F5 => tilde(15),
            NamedKey::F6 => tilde(17),
            NamedKey::F7 => tilde(18),
            NamedKey::F8 => tilde(19),
            NamedKey::F9 => tilde(20),
            NamedKey::F10 => tilde(21),
            NamedKey::F11 => tilde(23),
            NamedKey::F12 => tilde(24),
            _ => {
                return event
                    .text
                    .as_ref()
                    .map(|t| esc_prefix(t.as_bytes().to_vec()));
            }
        };
        return Some(bytes);
    }

    // Teclas de carácter.
    if mods.control_key() {
        let base = match event.key_without_modifiers() {
            Key::Character(s) => s.chars().next(),
            _ => None,
        };
        if let Some(c) = base.and_then(control_code) {
            return Some(esc_prefix(vec![c]));
        }
    }
    if alt {
        // Option como Meta: ESC + la tecla sin Option.
        if let Key::Character(s) = event.key_without_modifiers() {
            let s = if mods.shift_key() {
                s.to_uppercase()
            } else {
                s.to_string()
            };
            return Some(esc_prefix(s.into_bytes()));
        }
    }
    event
        .text
        .as_ref()
        .filter(|t| !t.is_empty())
        .map(|t| t.as_bytes().to_vec())
}

fn control_code(c: char) -> Option<u8> {
    let c = c.to_ascii_lowercase();
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        '@' | '2' | ' ' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '7' | '-' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// Protocolo de teclado de kitty (CSI u). `ev`: 1 press, 2 repeat, 3 release.
fn kitty_encode(
    event: &KeyEvent,
    mods: ModifiersState,
    mode: TermMode,
    opts: EncodeOpts,
    ev: u8,
) -> Option<Vec<u8>> {
    let report_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let report_events = mode.contains(TermMode::REPORT_EVENT_TYPES);
    let assoc_text = mode.contains(TermMode::REPORT_ASSOCIATED_TEXT);
    let m = mod_param(mods, opts);
    let has_mods = m > 1;

    enum K {
        Code(u32),
        Csi(u32, char),
        Tilde(u32),
    }

    let k = match &event.logical_key {
        Key::Named(named) => match named {
            NamedKey::Escape => K::Code(27),
            NamedKey::Enter => K::Code(13),
            NamedKey::Tab => K::Code(9),
            NamedKey::Backspace => K::Code(127),
            NamedKey::Space => K::Code(32),
            NamedKey::ArrowUp => K::Csi(1, 'A'),
            NamedKey::ArrowDown => K::Csi(1, 'B'),
            NamedKey::ArrowRight => K::Csi(1, 'C'),
            NamedKey::ArrowLeft => K::Csi(1, 'D'),
            NamedKey::Home => K::Csi(1, 'H'),
            NamedKey::End => K::Csi(1, 'F'),
            NamedKey::F1 => K::Csi(1, 'P'),
            NamedKey::F2 => K::Csi(1, 'Q'),
            NamedKey::F3 => K::Tilde(13),
            NamedKey::F4 => K::Csi(1, 'S'),
            NamedKey::PageUp => K::Tilde(5),
            NamedKey::PageDown => K::Tilde(6),
            NamedKey::Insert => K::Tilde(2),
            NamedKey::Delete => K::Tilde(3),
            NamedKey::F5 => K::Tilde(15),
            NamedKey::F6 => K::Tilde(17),
            NamedKey::F7 => K::Tilde(18),
            NamedKey::F8 => K::Tilde(19),
            NamedKey::F9 => K::Tilde(20),
            NamedKey::F10 => K::Tilde(21),
            NamedKey::F11 => K::Tilde(23),
            NamedKey::F12 => K::Tilde(24),
            _ => return None,
        },
        Key::Character(_) => {
            let base = match event.key_without_modifiers() {
                Key::Character(s) => s.chars().next()?,
                _ => return None,
            };
            // Texto sin modificadores (o solo Shift): se envía tal cual salvo "report all".
            let only_text_mods =
                !mods.control_key() && !mods.super_key() && !alt_active(mods, opts);
            if !report_all && only_text_mods {
                return None;
            }
            K::Code(base.to_lowercase().next().unwrap_or(base) as u32)
        }
        _ => return None,
    };

    // Enter/Tab/Backspace sin modificadores mantienen su forma legacy salvo "report all".
    if let K::Code(c @ (13 | 9 | 127 | 32)) = k
        && !has_mods
        && !report_all
        && ev != 3
    {
        let _ = c;
        return None;
    }
    // Escape sin modificadores con "disambiguate" sí se codifica (CSI 27 u).

    let mut out = String::from("\x1b[");
    let mods_part = |out: &mut String| {
        if has_mods || (report_events && ev != 1) {
            let _ = write!(out, ";{m}");
            if report_events && ev != 1 {
                let _ = write!(out, ":{ev}");
            }
        }
    };
    match k {
        K::Code(c) => {
            let _ = write!(out, "{c}");
            mods_part(&mut out);
            if assoc_text
                && ev != 3
                && let Some(t) = &event.text
                && t.chars().all(|ch| !ch.is_control())
                && !t.is_empty()
            {
                if !(has_mods || (report_events && ev != 1)) {
                    out.push(';');
                }
                out.push(';');
                let cps: Vec<String> = t.chars().map(|ch| (ch as u32).to_string()).collect();
                out.push_str(&cps.join(":"));
            }
            out.push('u');
        }
        K::Csi(n, f) => {
            if has_mods || (report_events && ev != 1) {
                let _ = write!(out, "{n}");
                mods_part(&mut out);
            }
            out.push(f);
        }
        K::Tilde(n) => {
            let _ = write!(out, "{n}");
            mods_part(&mut out);
            out.push('~');
        }
    }
    Some(out.into_bytes())
}

/// Codifica un atajo sintético (p. ej. "alt+p") como si se hubiera tecleado.
/// Devuelve `None` si no es representable en el modo actual.
pub fn encode_chord(chord: &Chord, mode: TermMode) -> Option<Vec<u8>> {
    let kitty = mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL);
    let m = 1
        + (chord.mods & MOD_SHIFT != 0) as u8
        + 2 * (chord.mods & MOD_ALT != 0) as u8
        + 4 * (chord.mods & MOD_CTRL != 0) as u8
        + 8 * (chord.mods & MOD_CMD != 0) as u8;
    let named = |code: u32, legacy: &[u8]| -> Option<Vec<u8>> {
        if kitty && m > 1 {
            Some(format!("\x1b[{code};{m}u").into_bytes())
        } else {
            let mut v = legacy.to_vec();
            if chord.mods & MOD_ALT != 0 {
                v.insert(0, 0x1b);
            }
            Some(v)
        }
    };
    let arrow = |f: char| -> Option<Vec<u8>> {
        Some(
            if m > 1 {
                format!("\x1b[1;{m}{f}")
            } else {
                format!("\x1b[{f}")
            }
            .into_bytes(),
        )
    };
    match chord.key.as_str() {
        "enter" => named(13, b"\r"),
        "tab" => named(9, b"\t"),
        "escape" => named(27, b"\x1b"),
        "space" => named(32, b" "),
        "backspace" => named(127, &[0x7f]),
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        k => {
            let mut chars = k.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            if kitty && m > 1 {
                return Some(
                    format!("\x1b[{};{m}u", c.to_lowercase().next().unwrap_or(c) as u32)
                        .into_bytes(),
                );
            }
            if chord.mods & MOD_CMD != 0 {
                return None; // Sin protocolo kitty no hay forma de enviar Super.
            }
            let mut v = if chord.mods & MOD_CTRL != 0 {
                vec![control_code(c)?]
            } else if chord.mods & MOD_SHIFT != 0 {
                c.to_uppercase().collect::<String>().into_bytes()
            } else {
                c.to_string().into_bytes()
            };
            if chord.mods & MOD_ALT != 0 {
                v.insert(0, 0x1b);
            }
            Some(v)
        }
    }
}

/// Traducciones de atajos por agente, ya parseadas.
pub struct AgentKeys {
    pub map: BTreeMap<String, BTreeMap<Chord, Chord>>,
}

impl AgentKeys {
    pub fn new(cfg: &BTreeMap<String, BTreeMap<String, String>>) -> Self {
        let mut map = BTreeMap::new();
        for (agent, binds) in cfg {
            let mut m = BTreeMap::new();
            for (from, to) in binds {
                if to == "none" || to.is_empty() {
                    continue;
                }
                match (Chord::parse(from), Chord::parse(to)) {
                    (Some(f), Some(t)) => {
                        m.insert(f, t);
                    }
                    _ => log::warn!("agent_keys.{agent}: atajo inválido {from} = {to}"),
                }
            }
            map.insert(agent.clone(), m);
        }
        Self { map }
    }

    pub fn lookup(&self, agent: &str, mods: u8, key: &str) -> Option<&Chord> {
        self.map.get(agent)?.get(&Chord {
            mods,
            key: key.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords() {
        let c = Chord::parse("Cmd+Shift+D").unwrap();
        assert_eq!(
            c,
            Chord {
                mods: MOD_CMD | MOD_SHIFT,
                key: "d".into()
            }
        );
        assert_eq!(Chord::parse("cmd++").unwrap().key, "+");
        assert_eq!(c.to_muda().unwrap(), "Cmd+Shift+D");
        assert_eq!(
            Chord::parse("cmd+alt+left").unwrap().to_muda().unwrap(),
            "Cmd+Alt+ArrowLeft"
        );
        assert_eq!(Chord::parse("cmd+t").unwrap().to_symbols(), "⌘T");
        assert_eq!(Chord::parse("cmd+shift+w").unwrap().to_symbols(), "⌘⇧W");
        assert_eq!(Chord::parse("cmd+alt+left").unwrap().to_symbols(), "⌘⌥←");
    }

    #[test]
    fn keymap_defaults_and_overrides() {
        let mut o = BTreeMap::new();
        o.insert("cmd+j".to_string(), "new_tab".to_string());
        o.insert("cmd+k".to_string(), "none".to_string());
        let k = Keymap::new(&o);
        assert_eq!(k.lookup(MOD_CMD, "t"), Some(Action::NewTab));
        assert_eq!(k.lookup(MOD_CMD, "j"), Some(Action::NewTab));
        assert_eq!(k.lookup(MOD_CMD, "k"), None);
        assert_eq!(k.lookup(MOD_CMD | MOD_ALT, "3"), Some(Action::Project(3)));
        assert_eq!(Action::parse("tab_4"), Some(Action::Tab(4)));
    }

    #[test]
    fn find_bindings() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(k.lookup(MOD_CMD, "f"), Some(Action::Find));
        assert_eq!(k.lookup(MOD_CMD, "g"), Some(Action::FindNext));
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "g"), Some(Action::FindPrev));
        // ⌥⌘R alterna el modo regex dentro de la barra: no es un atajo global.
        assert_eq!(k.lookup(MOD_CMD | MOD_ALT, "r"), None);
        // Sin choques: cada acción de búsqueda tiene un único atajo por defecto.
        for a in [Action::Find, Action::FindNext, Action::FindPrev] {
            assert_eq!(k.map.values().filter(|x| **x == a).count(), 1, "{a:?}");
        }
        assert_eq!(
            k.chord_for(Action::Find).unwrap().to_muda().unwrap(),
            "Cmd+F"
        );
        assert_eq!(
            k.chord_for(Action::FindPrev).unwrap().to_muda().unwrap(),
            "Cmd+Shift+G"
        );
        assert_eq!(Action::parse("find"), Some(Action::Find));
        assert_eq!(Action::parse("find_next"), Some(Action::FindNext));
        assert_eq!(Action::parse("find_prev"), Some(Action::FindPrev));
    }

    #[test]
    fn synthetic_chords() {
        let alt_p = Chord::parse("alt+p").unwrap();
        assert_eq!(encode_chord(&alt_p, TermMode::empty()).unwrap(), b"\x1bp");
        let kitty = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALTERNATE_KEYS;
        assert_eq!(encode_chord(&alt_p, kitty).unwrap(), b"\x1b[112;3u");
        let cmd_p = Chord::parse("cmd+p").unwrap();
        assert_eq!(encode_chord(&cmd_p, kitty).unwrap(), b"\x1b[112;9u");
        assert!(encode_chord(&cmd_p, TermMode::empty()).is_none());
        let ctrl_c = Chord::parse("ctrl+c").unwrap();
        assert_eq!(encode_chord(&ctrl_c, TermMode::empty()).unwrap(), vec![3]);
        let mut cfg = BTreeMap::new();
        cfg.insert(
            "claude".to_string(),
            BTreeMap::from([("ctrl+m".to_string(), "alt+p".to_string())]),
        );
        let ak = AgentKeys::new(&cfg);
        assert_eq!(ak.lookup("claude", MOD_CTRL, "m"), Some(&alt_p));
        assert_eq!(ak.lookup("codex", MOD_CTRL, "m"), None);
    }

    #[test]
    fn control_codes() {
        assert_eq!(control_code('c'), Some(3));
        assert_eq!(control_code('['), Some(27));
        assert_eq!(control_code('é'), None);
    }

    #[test]
    fn settings_atajo_y_etiquetas() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("settings"), Some(Action::Settings));
        assert_eq!(Action::Settings.label(), "Configuración…");
        assert_eq!(Action::OpenConfig.label(), "Abrir config.toml");
        assert_eq!(Action::parse("check_updates"), Some(Action::CheckUpdates));
        assert_eq!(Action::CheckUpdates.label(), "Buscar actualizaciones…");
        assert_eq!(k.lookup(MOD_CMD, ","), Some(Action::Settings));
        assert_eq!(
            k.chord_for(Action::Settings).unwrap().to_muda().unwrap(),
            "Cmd+Comma"
        );
        assert_eq!(k.chord_for(Action::OpenConfig), None);
        assert_eq!(k.chord_for(Action::CheckUpdates), None);
    }

    #[test]
    fn acciones_nuevas_y_sus_atajos() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("nav_mode"), Some(Action::NavMode));
        assert_eq!(Action::parse("shortcuts"), Some(Action::Shortcuts));
        assert_eq!(Action::NavMode.label(), "Modo navegación");
        assert_eq!(Action::Shortcuts.label(), "Atajos de teclado");
        assert_eq!(k.lookup(MOD_CMD, "j"), Some(Action::NavMode));
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "/"), Some(Action::Shortcuts));
        let q = k.chord_for(Action::Shortcuts).unwrap();
        assert_eq!(q.to_symbols(), "⌘?");
        assert_eq!(q.to_muda().unwrap(), "Cmd+Shift+Slash");
        assert!(
            <muda::accelerator::Accelerator as std::str::FromStr>::from_str("Cmd+Shift+Slash")
                .is_ok()
        );
        assert_eq!(Chord::parse("cmd+?"), Some(q.clone()));
        assert_eq!(Chord::parse("cmd+/").unwrap().to_symbols(), "⌘/");
    }

    #[test]
    fn atajo_por_caracter_producido() {
        let k = Keymap::new(&BTreeMap::new());
        let cmd_shift = MOD_CMD | MOD_SHIFT;
        assert_eq!(
            k.lookup_with_text(cmd_shift, "'", Some("?")),
            Some(Action::Shortcuts)
        );
        assert_eq!(
            k.lookup_with_text(cmd_shift, "/", Some("?")),
            Some(Action::Shortcuts)
        );
        assert_eq!(k.lookup_with_text(cmd_shift, "7", Some("/")), None);
        assert_eq!(k.lookup_with_text(cmd_shift, "k", Some("K")), None);
        assert_eq!(k.lookup_with_text(cmd_shift, "t", Some("T")), None);
        assert_eq!(k.lookup_with_text(cmd_shift, "q", Some("Q")), None);
        assert_eq!(
            k.lookup_with_text(cmd_shift, "g", Some("G")),
            Some(Action::FindPrev)
        );
        assert_eq!(k.lookup_with_text(MOD_CMD, "'", Some("'")), None);
        assert_eq!(
            k.lookup_with_text(MOD_CMD, "t", Some("t")),
            Some(Action::NewTab)
        );
        assert_eq!(k.lookup_with_text(MOD_CMD, "t", None), Some(Action::NewTab));
    }

    #[test]
    fn foco_etiquetas_y_atajos() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(
            Action::FocusLeft.label(),
            "Foco a la izquierda o tab anterior"
        );
        assert_eq!(
            Action::FocusRight.label(),
            "Foco a la derecha o tab siguiente"
        );
        assert_eq!(k.lookup(MOD_CMD | MOD_ALT, "left"), Some(Action::FocusLeft));
        assert_eq!(
            k.lookup(MOD_CMD | MOD_ALT, "right"),
            Some(Action::FocusRight)
        );
    }

    #[test]
    fn task_list_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("task_list"), Some(Action::TaskList));
        assert_eq!(Action::TaskList.label(), "Lista de tareas");
        assert_eq!(k.lookup(MOD_CMD, "l"), Some(Action::TaskList));
        let ch = k.chord_for(Action::TaskList).unwrap();
        assert_eq!(ch.to_symbols(), "⌘L");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+L");
    }

    #[test]
    fn new_task_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("new_task"), Some(Action::NewTask));
        assert_eq!(Action::NewTask.label(), "Nueva tarea");
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "n"), Some(Action::NewTask));
        let ch = k.chord_for(Action::NewTask).unwrap();
        assert_eq!(ch.to_symbols(), "⌘⇧N");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+Shift+N");
    }

    #[test]
    fn dashboard_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("dashboard"), Some(Action::Dashboard));
        assert_eq!(Action::Dashboard.label(), "Todas las tareas");
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "l"), Some(Action::Dashboard));
        let ch = k.chord_for(Action::Dashboard).unwrap();
        assert_eq!(ch.to_symbols(), "⌘⇧L");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+Shift+L");
    }

    #[test]
    fn historial_acciones_y_atajos() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("go_back"), Some(Action::GoBack));
        assert_eq!(Action::parse("go_forward"), Some(Action::GoForward));
        assert_eq!(Action::GoBack.label(), "Atrás");
        assert_eq!(Action::GoForward.label(), "Adelante");
        assert_eq!(k.lookup(MOD_CMD, "left"), Some(Action::GoBack));
        assert_eq!(k.lookup(MOD_CMD, "right"), Some(Action::GoForward));
        assert_eq!(k.chord_for(Action::GoBack).unwrap().to_symbols(), "⌘←");
        assert_eq!(k.chord_for(Action::GoForward).unwrap().to_symbols(), "⌘→");

        let mut replaced = BTreeMap::new();
        replaced.insert("cmd+left".to_string(), "prev_tab".to_string());
        replaced.insert("cmd+[".to_string(), "go_back".to_string());
        replaced.insert("cmd+right".to_string(), "next_tab".to_string());
        replaced.insert("cmd+]".to_string(), "go_forward".to_string());
        let kr = Keymap::new(&replaced);
        assert_eq!(kr.lookup(MOD_CMD, "left"), Some(Action::PrevTab));
        assert_eq!(kr.lookup(MOD_CMD, "["), Some(Action::GoBack));
        assert_eq!(kr.lookup(MOD_CMD, "right"), Some(Action::NextTab));
        assert_eq!(kr.lookup(MOD_CMD, "]"), Some(Action::GoForward));

        let mut disabled = BTreeMap::new();
        disabled.insert("cmd+left".to_string(), "none".to_string());
        disabled.insert("cmd+right".to_string(), "none".to_string());
        let kd = Keymap::new(&disabled);
        assert_eq!(kd.lookup(MOD_CMD, "left"), None);
        assert_eq!(kd.lookup(MOD_CMD, "right"), None);
        assert_eq!(kd.chord_for(Action::GoBack), None);
        assert_eq!(kd.chord_for(Action::GoForward), None);
    }

    #[test]
    fn task_card_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("task_card"), Some(Action::TaskCard));
        assert_eq!(Action::TaskCard.label(), "Ficha de la tarea");
        assert_eq!(k.lookup(MOD_CMD, "i"), Some(Action::TaskCard));
        let ch = k.chord_for(Action::TaskCard).unwrap();
        assert_eq!(ch.to_symbols(), "⌘I");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+I");
    }

    #[test]
    fn review_task_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("review_task"), Some(Action::ReviewTask));
        assert_eq!(Action::ReviewTask.label(), "Ver cambios de la tarea");
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "v"), Some(Action::ReviewTask));
        let ch = k.chord_for(Action::ReviewTask).unwrap();
        assert_eq!(ch.to_symbols(), "⌘⇧V");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+Shift+V");
    }

    #[test]
    fn review_project_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("review_project"), Some(Action::ReviewProject));
        assert_eq!(Action::ReviewProject.label(), "Ver cambios del proyecto");
        assert_eq!(
            k.lookup(MOD_CMD | MOD_ALT, "v"),
            Some(Action::ReviewProject)
        );
        let ch = k.chord_for(Action::ReviewProject).unwrap();
        assert_eq!(ch.to_symbols(), "⌘⌥V");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+Alt+V");
    }

    #[test]
    fn palette_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("palette"), Some(Action::Palette));
        assert_eq!(Action::Palette.label(), "Paleta de comandos…");
        assert_eq!(k.lookup(MOD_CMD, "p"), Some(Action::Palette));
        let ch = k.chord_for(Action::Palette).unwrap();
        assert_eq!(ch.to_symbols(), "⌘P");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+P");
    }

    #[test]
    fn file_tree_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("file_tree"), Some(Action::FileTree));
        assert_eq!(Action::FileTree.label(), "Árbol de archivos");
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "o"), Some(Action::FileTree));
        let ch = k.chord_for(Action::FileTree).unwrap();
        assert_eq!(ch.to_symbols(), "⌘⇧O");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+Shift+O");
    }

    #[test]
    fn search_code_accion_y_atajo() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("search_code"), Some(Action::SearchCode));
        assert_eq!(Action::SearchCode.label(), "Buscar en el código…");
        assert_eq!(k.lookup(MOD_CMD | MOD_SHIFT, "f"), Some(Action::SearchCode));
        assert_eq!(k.lookup(MOD_CMD, "f"), Some(Action::Find));
        let ch = k.chord_for(Action::SearchCode).unwrap();
        assert_eq!(ch.to_symbols(), "⌘⇧F");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+Shift+F");
    }

    #[test]
    fn open_file_accion_atajo_y_reasignacion() {
        let k = Keymap::new(&BTreeMap::new());
        assert_eq!(Action::parse("open_file"), Some(Action::OpenFile));
        assert_eq!(Action::OpenFile.label(), "Abrir archivo…");
        assert_eq!(k.lookup(MOD_CMD, "o"), Some(Action::OpenFile));
        let ch = k.chord_for(Action::OpenFile).unwrap();
        assert_eq!(ch.to_symbols(), "⌘O");
        assert_eq!(ch.to_muda().unwrap(), "Cmd+O");

        let mut overrides = BTreeMap::new();
        overrides.insert("cmd+o".to_string(), "none".to_string());
        overrides.insert("cmd+shift+o".to_string(), "open_file".to_string());
        let kr = Keymap::new(&overrides);
        assert_eq!(kr.lookup(MOD_CMD, "o"), None);
        assert_eq!(kr.lookup(MOD_CMD | MOD_SHIFT, "o"), Some(Action::OpenFile));
        assert_eq!(kr.chord_for(Action::OpenFile).unwrap().to_symbols(), "⌘⇧O");
    }
}
