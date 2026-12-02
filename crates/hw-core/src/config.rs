//! Configuración en `~/.config/heavyweight/config.toml`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::theme::ColorOverrides;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OptionAsAlt {
    /// Option escribe caracteres (necesario para `@ [ ] { }` en teclado latinoamericano).
    #[default]
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NewTabCwd {
    /// cwd del pane enfocado.
    #[default]
    Pane,
    /// Raíz del proyecto.
    Project,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub font_family: String,
    pub font_size: f32,
    pub ui_font_size: f32,
    /// Interlineado adicional en puntos.
    pub line_height: f32,
    pub scrollback: usize,
    pub option_as_alt: OptionAsAlt,
    /// Shell a lanzar; vacío = `$SHELL`.
    pub shell: String,
    pub animations: bool,
    pub sidebar_width: f32,
    pub new_tab_cwd: NewTabCwd,
    /// Pedir confirmación al cerrar un pane con un agente trabajando.
    pub confirm_close_working: bool,
    /// Pedir confirmación al salir si hay agentes abiertos o procesos en primer plano.
    pub confirm_quit: bool,
    /// Al abrir, reanudar los chats de Claude Code que estaban abiertos.
    pub resume_agents: bool,
    /// Copiar al portapapeles automáticamente al soltar una selección con el mouse.
    pub copy_on_select: bool,
    /// Sonido al cambiar un agente en segundo plano a blocked o listo.
    pub notify_sound: bool,
    /// Rebote del ícono en el Dock cuando un agente en segundo plano necesita atención.
    pub notify_bounce: bool,
    pub colors: ColorOverrides,
    /// Atajos: `"cmd+t" = "new_tab"`. Se mezclan con los por defecto.
    pub keys: BTreeMap<String, String>,
    /// Atajos que Heavyweight traduce solo cuando el pane enfocado corre ese
    /// agente: `[agent_keys.claude] "ctrl+m" = "alt+p"`. `"none"` desactiva.
    pub agent_keys: BTreeMap<String, BTreeMap<String, String>>,
}

/// Traducciones por defecto para agentes conocidos.
pub fn default_agent_keys() -> BTreeMap<String, BTreeMap<String, String>> {
    let mut claude = BTreeMap::new();
    // Claude Code reserva Ctrl+M (lo recibe como Enter): se traduce a Meta+P,
    // su atajo nativo para abrir el selector de modelo.
    claude.insert("ctrl+m".to_string(), "alt+p".to_string());
    let mut m = BTreeMap::new();
    m.insert("claude".to_string(), claude);
    m
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_family: "MesloLGS Nerd Font Mono".into(),
            font_size: 14.0,
            ui_font_size: 13.0,
            line_height: 0.0,
            scrollback: 5000,
            option_as_alt: OptionAsAlt::None,
            shell: String::new(),
            animations: true,
            sidebar_width: 240.0,
            new_tab_cwd: NewTabCwd::Pane,
            confirm_close_working: true,
            confirm_quit: true,
            resume_agents: false,
            copy_on_select: true,
            notify_sound: true,
            notify_bounce: true,
            colors: ColorOverrides::default(),
            keys: BTreeMap::new(),
            agent_keys: default_agent_keys(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("no se pudo leer {}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        c.font_size = c.font_size.clamp(6.0, 72.0);
        c.ui_font_size = c.ui_font_size.clamp(8.0, 32.0);
        c.line_height = c.line_height.clamp(-4.0, 20.0);
        c.sidebar_width = c.sidebar_width.clamp(160.0, 480.0);
        c.scrollback = c.scrollback.min(200_000);
        // Las traducciones por defecto se mantienen salvo que el usuario las pise.
        for (agent, defaults) in default_agent_keys() {
            let entry = c.agent_keys.entry(agent).or_default();
            for (k, v) in defaults {
                entry.entry(k).or_insert(v);
            }
        }
        Ok(c)
    }

    /// Archivo de ejemplo que se escribe la primera vez.
    pub const TEMPLATE: &'static str = r##"# Configuración de Heavyweight. Los cambios se aplican al guardar.

font_family = "MesloLGS Nerd Font Mono"
font_size = 14.0
ui_font_size = 13.0
line_height = 0.0         # puntos extra entre líneas
scrollback = 5000          # líneas por terminal (cada 1000 líneas ≈ 3 MB a 120 columnas)

# "none" deja Option para escribir @ [ ] { } \ | ~ (teclado latinoamericano).
# "left" / "right" / "both" lo convierten en Alt/Meta.
option_as_alt = "none"

shell = ""                 # vacío = $SHELL
animations = true
sidebar_width = 240
new_tab_cwd = "pane"       # "pane" o "project"
confirm_close_working = true
confirm_quit = true
resume_agents = false      # al abrir, reanuda los chats de Claude Code (requiere hw integration install claude)
copy_on_select = true      # copiar automáticamente al soltar una selección con el mouse
notify_sound = true
notify_bounce = true       # rebote del Dock si la ventana no está activa

[colors]
# background = "#282c34"
# foreground = "#abb2bf"
# accent = "#61afef"

[keys]
# "cmd+t" = "new_tab"
# "cmd+shift+a" = "next_attention"

# Atajos que se traducen solo cuando el pane enfocado corre ese agente.
# Claude Code recibe Ctrl+M como Enter; aquí abre el selector de modelo (Meta+P).
[agent_keys.claude]
"ctrl+m" = "alt+p"
"##;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses() {
        let c = Config::parse(Config::TEMPLATE).unwrap();
        assert_eq!(c.option_as_alt, OptionAsAlt::None);
        assert_eq!(c.scrollback, 5000);
        assert!(c.copy_on_select);
        assert!(c.confirm_quit);
        assert!(!c.resume_agents);
    }

    #[test]
    fn agent_keys_defaults_merge() {
        let c = Config::parse("[agent_keys.claude]\n\"ctrl+k\" = \"alt+k\"").unwrap();
        let claude = &c.agent_keys["claude"];
        assert_eq!(claude["ctrl+m"], "alt+p");
        assert_eq!(claude["ctrl+k"], "alt+k");
        let off = Config::parse("[agent_keys.claude]\n\"ctrl+m\" = \"none\"").unwrap();
        assert_eq!(off.agent_keys["claude"]["ctrl+m"], "none");
    }

    #[test]
    fn partial_and_clamped() {
        let c =
            Config::parse("font_size = 200\ncursor_blink = false\n[keys]\n\"cmd+j\" = \"new_tab\"")
                .unwrap();
        assert_eq!(c.font_size, 72.0);
        assert_eq!(c.keys.get("cmd+j").map(String::as_str), Some("new_tab"));
        assert_eq!(c.font_family, Config::default().font_family);
    }
}
