//! Configuración en `~/.config/heavyweight/config.toml`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::editor::EditorProgram;
use crate::profile::{DEFAULT_PROFILE, Profile, RolesConfig, profile_name_error};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TasksConfig {
    pub agent: String,
    pub agent_args: String,
    pub worktree: bool,
    pub worktrees_dir: String,
    pub base: String,
    pub remote: String,
    pub max_agent_tasks: Option<usize>,
    pub allow_task_commands: bool,
    pub verify_parallel: usize,
    pub verify_attempts: usize,
}

impl Default for TasksConfig {
    fn default() -> Self {
        Self {
            agent: "claude".into(),
            agent_args: "--model opus".into(),
            worktree: true,
            worktrees_dir: "~/heavyweight-worktrees".into(),
            base: "origin/main".into(),
            remote: "origin".into(),
            max_agent_tasks: None,
            allow_task_commands: true,
            verify_parallel: 1,
            verify_attempts: 3,
        }
    }
}

impl TasksConfig {
    pub fn worktrees_dir_path(&self) -> PathBuf {
        crate::paths::expand_home(&self.worktrees_dir)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub program: EditorProgram,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewerProfile {
    Off,
    Missing(String),
    Unable(String),
    Ready(String),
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
    pub check_updates: bool,
    pub colors: ColorOverrides,
    /// Atajos: `"cmd+t" = "new_tab"`. Se mezclan con los por defecto.
    pub keys: BTreeMap<String, String>,
    /// Atajos que Heavyweight traduce solo cuando el pane enfocado corre ese
    /// agente: `[agent_keys.claude] "ctrl+m" = "alt+p"`. `"none"` desactiva.
    pub agent_keys: BTreeMap<String, BTreeMap<String, String>>,
    pub tasks: TasksConfig,
    pub editor: EditorConfig,
    pub profiles: BTreeMap<String, Profile>,
    pub roles: RolesConfig,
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
            check_updates: true,
            colors: ColorOverrides::default(),
            keys: BTreeMap::new(),
            agent_keys: default_agent_keys(),
            tasks: TasksConfig::default(),
            editor: EditorConfig::default(),
            profiles: BTreeMap::new(),
            roles: RolesConfig::default(),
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
        c.tasks.verify_parallel = c.tasks.verify_parallel.clamp(1, 8);
        c.tasks.verify_attempts = c.tasks.verify_attempts.clamp(1, 10);
        // Las traducciones por defecto se mantienen salvo que el usuario las pise.
        for (agent, defaults) in default_agent_keys() {
            let entry = c.agent_keys.entry(agent).or_default();
            for (k, v) in defaults {
                entry.entry(k).or_insert(v);
            }
        }
        Ok(c)
    }

    pub fn profile(&self, name: &str) -> Option<Profile> {
        if let Some(p) = self.profiles.get(name) {
            return Some(p.clone());
        }
        if name == DEFAULT_PROFILE {
            return Some(Profile {
                agent: self.tasks.agent.clone(),
                model: String::new(),
                effort: String::new(),
                args: self.tasks.agent_args.clone(),
            });
        }
        None
    }

    pub fn profile_names(&self) -> Vec<String> {
        let mut others: Vec<String> = self
            .profiles
            .keys()
            .filter(|k| k.as_str() != DEFAULT_PROFILE)
            .cloned()
            .collect();
        others.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        let mut names = Vec::with_capacity(others.len() + 1);
        names.push(DEFAULT_PROFILE.to_string());
        names.extend(others);
        names
    }

    pub fn task_profile_name(&self, chosen: Option<&str>) -> String {
        if let Some(name) = chosen
            && !name.is_empty()
            && self.profile(name).is_some()
        {
            return name.to_string();
        }
        if !self.roles.task.is_empty() && self.profile(&self.roles.task).is_some() {
            return self.roles.task.clone();
        }
        DEFAULT_PROFILE.to_string()
    }

    pub fn refiner_profile_name(&self, can_refine: impl Fn(&str) -> bool) -> Option<String> {
        [
            self.roles.refiner.clone(),
            self.task_profile_name(None),
            DEFAULT_PROFILE.to_string(),
        ]
        .into_iter()
        .chain(self.profile_names())
        .find(|name| self.profile(name).is_some_and(|p| can_refine(&p.agent)))
    }

    pub fn reviewer_profile(&self, can_review: impl Fn(&str) -> bool) -> ReviewerProfile {
        let name = self.roles.reviewer.trim();
        if name.is_empty() {
            return ReviewerProfile::Off;
        }
        let Some(profile) = self.profile(name) else {
            return ReviewerProfile::Missing(name.to_string());
        };
        if !can_review(&profile.agent) {
            return ReviewerProfile::Unable(name.to_string());
        }
        ReviewerProfile::Ready(name.to_string())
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
check_updates = true       # buscar actualizaciones al abrir y una vez al día

[colors]
# background = "#282c34"
# foreground = "#abb2bf"
# accent = "#61afef"

[keys]
# "cmd+t" = "new_tab"
# "cmd+shift+a" = "next_attention"
# "cmd+l" = "task_list"        # lista de tareas del proyecto
# "cmd+j" = "nav_mode"         # modo navegación (teclas de vim; ? muestra los atajos)
# "cmd+shift+/" = "shortcuts"  # panel de atajos (⌘?)

# Atajos que se traducen solo cuando el pane enfocado corre ese agente.
# Claude Code recibe Ctrl+M como Enter; aquí abre el selector de modelo (Meta+P).
[agent_keys.claude]
"ctrl+m" = "alt+p"

# Tareas con git worktree y agente.
[tasks]
# `agent` y `agent_args` forman el perfil «predeterminado» mientras no exista [profiles.predeterminado].
agent = "claude"
agent_args = "--model opus"
worktree = true                            # «Crear worktree» viene activado al crear una tarea
worktrees_dir = "~/heavyweight-worktrees"  # ~ se expande al directorio personal
base = "origin/main"                       # rama base del worktree; el fetch usa su remoto
remote = "origin"                          # remoto para el push del PR y para detectar GitHub
# max_agent_tasks = 5                      # límite de tareas abiertas lanzadas por agentes con «hw task new»; sin esta línea no hay límite
allow_task_commands = true                 # los agentes de las tareas usan hw task pr, done, list, show y wait sin pedir permiso
verify_parallel = 1                        # verificaciones que corren a la vez; las demás esperan su turno
verify_attempts = 3                        # veces que un fallo (de la verificación o del CI) vuelve al agente antes de avisarte

# Editor que abre los archivos (⌘O, el árbol, la búsqueda y «e» en el visor).
[editor]
program = "neovim"         # "neovim" (dentro de Heavyweight), "intellij" o "zed"

# Perfiles de agente reutilizables.
# [profiles.rapido]
# agent = "claude"
# model = "sonnet"
# effort = "low"
# args = ""

# Perfiles por rol: `task` es el agente de las tareas (vacío = predeterminado); `refiner` refina
# las tareas pendientes (por ahora solo Claude Code; vacío usa el de las tareas si puede);
# `reviewer` revisa cada tarea en segundo plano cuando pasa la verificación (vacío = apagado; por
# ahora sirven Claude Code y Antigravity CLI, y debe usar otro agente u otro modelo que el de la tarea).
# [roles]
# task = "rapido"
# refiner = "rapido"
# reviewer = "revisor"
"##;
}

/// Indica si una línea de la zona de primer nivel tiene la forma `clave = valor`.
fn is_kv_line(content: &str) -> bool {
    let t = content.trim_start();
    if t.is_empty() || t.starts_with('#') || t.starts_with('[') {
        return false;
    }
    let before_comment = t.split('#').next().unwrap_or("");
    before_comment
        .split_once('=')
        .is_some_and(|(k, _)| !k.trim().is_empty())
}

fn is_header(line: &str) -> bool {
    line.trim_start().starts_with('[')
}

fn table_header(line: &str) -> Option<&str> {
    let inner = line.trim_start().strip_prefix('[')?;
    if inner.starts_with('[') {
        return None;
    }
    inner.split_once(']').map(|(name, _)| name.trim())
}

fn section_path(section: &str) -> Option<Vec<String>> {
    let table = format!("[{section}]\n").parse::<toml::Table>().ok()?;
    let mut path = Vec::new();
    let mut current = &table;
    while !current.is_empty() {
        if current.len() != 1 {
            return None;
        }
        let (key, value) = current.iter().next()?;
        path.push(key.clone());
        current = value.as_table()?;
    }
    (!path.is_empty()).then_some(path)
}

fn table_at<'a>(root: &'a toml::Table, section: Option<&str>) -> Option<&'a toml::Table> {
    let Some(name) = section else {
        return Some(root);
    };
    let path = section_path(name)?;
    let mut current = root;
    for key in &path {
        current = current.get(key)?.as_table()?;
    }
    Some(current)
}

fn section_matches(header: &str, target: &str, target_path: Option<&[String]>) -> bool {
    if header == target {
        return true;
    }
    let Some(target_path) = target_path else {
        return false;
    };
    section_path(header).as_deref() == Some(target_path)
}

fn section_block(text: &str, section: &str) -> Option<(usize, usize, usize)> {
    let target_path = section_path(section);
    let mut found: Option<(usize, usize)> = None;
    let mut pos = 0usize;
    for line in text.split_inclusive('\n') {
        let line_start = pos;
        pos += line.len();
        if !is_header(line) {
            continue;
        }
        if let Some((header_start, body_start)) = found {
            return Some((header_start, body_start, line_start));
        }
        if let Some(header) = table_header(line)
            && section_matches(header, section, target_path.as_deref())
        {
            found = Some((line_start, pos));
        }
    }
    found.map(|(header_start, body_start)| (header_start, body_start, text.len()))
}

fn section_span(text: &str, section: Option<&str>) -> Option<(usize, usize)> {
    let Some(section) = section else {
        let mut pos = 0usize;
        for line in text.split_inclusive('\n') {
            if is_header(line) {
                return Some((0, pos));
            }
            pos += line.len();
        }
        return Some((0, text.len()));
    };
    section_block(text, section).map(|(_, body_start, body_end)| (body_start, body_end))
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConfigValue {
    Bool(bool),
    Integer(i64),
    Float(f32),
    Text(String),
}

fn format_config_value(value: &ConfigValue) -> Result<String, String> {
    match value {
        ConfigValue::Bool(v) => Ok(if *v { "true" } else { "false" }.into()),
        ConfigValue::Integer(v) => Ok(v.to_string()),
        ConfigValue::Float(v) => {
            if !v.is_finite() {
                return Err("el valor decimal debe ser finito".into());
            }
            Ok(format!("{v:?}"))
        }
        ConfigValue::Text(s) => {
            if s.chars().any(char::is_control) {
                return Err(
                    "el texto no puede tener saltos de línea ni caracteres de control".into(),
                );
            }
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    _ => out.push(ch),
                }
            }
            out.push('"');
            Ok(out)
        }
    }
}

fn value_len(rest_val: &str, key: &str) -> Result<usize, String> {
    if rest_val.starts_with("\"\"\"")
        || rest_val.starts_with("'''")
        || rest_val.starts_with('[')
        || rest_val.starts_with('{')
    {
        return Err(format!(
            "`{key}` tiene un valor de varias líneas o compuesto: cámbialo en config.toml"
        ));
    }
    if rest_val.starts_with('"') {
        let mut escaped = false;
        for (i, b) in rest_val.as_bytes().iter().enumerate().skip(1) {
            if escaped {
                escaped = false;
            } else if *b == b'\\' {
                escaped = true;
            } else if *b == b'"' {
                return Ok(i + 1);
            }
        }
        return Ok(rest_val.len());
    }
    if let Some(after_open) = rest_val.strip_prefix('\'') {
        return Ok(after_open
            .find('\'')
            .map(|i| i + 2)
            .unwrap_or(rest_val.len()));
    }
    Ok(rest_val.find([' ', '\t', '#']).unwrap_or(rest_val.len()))
}

struct KeyMatch {
    line_start: usize,
    line_end: usize,
    indent_end: usize,
    val_start: usize,
    val_end: usize,
    content_end: usize,
}

struct SectionSearch {
    found: Option<KeyMatch>,
    last_kv_end: Option<usize>,
}

fn find_key_in_span(
    text: &str,
    span_start: usize,
    span_end: usize,
    key: &str,
) -> Result<SectionSearch, String> {
    let mut pos = span_start;
    let mut found = None;
    let mut last_kv_end = None;
    for raw in text[span_start..span_end].split_inclusive('\n') {
        let line_start = pos;
        pos += raw.len();
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let trimmed = content.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix(key)
            && rest.trim_start().starts_with('=')
        {
            let leading_ws = content.len() - trimmed.len();
            let after_key = leading_ws + key.len();
            let eq_rel = content[after_key..].find('=').expect("verificado arriba");
            let eq_pos = after_key + eq_rel;
            let after_eq = &content[eq_pos + 1..];
            let val_ws = after_eq.len() - after_eq.trim_start_matches([' ', '\t']).len();
            let val_rel = eq_pos + 1 + val_ws;
            let len = value_len(&content[val_rel..], key)?;
            found = Some(KeyMatch {
                line_start,
                line_end: pos,
                indent_end: line_start + leading_ws,
                val_start: line_start + val_rel,
                val_end: line_start + val_rel + len,
                content_end: line_start + content.len(),
            });
            break;
        }

        if is_kv_line(content) {
            last_kv_end = Some(pos);
        }
    }
    Ok(SectionSearch { found, last_kv_end })
}

fn matches_toml_value(parsed: Option<&toml::Value>, expected: &ConfigValue) -> bool {
    match (parsed, expected) {
        (Some(toml::Value::Boolean(a)), ConfigValue::Bool(b)) => a == b,
        (Some(toml::Value::Integer(a)), ConfigValue::Integer(b)) => a == b,
        (Some(toml::Value::Float(a)), ConfigValue::Float(b)) => (*a as f32) == *b,
        (Some(toml::Value::Integer(a)), ConfigValue::Float(b)) => (*a as f32) == *b,
        (Some(toml::Value::String(a)), ConfigValue::Text(b)) => a == b,
        _ => false,
    }
}

/// Cambia una clave booleana de primer nivel en `config.toml` conservando todo
/// lo demás (comentarios, espacios, otras secciones) byte a byte.
pub fn set_bool(text: &str, key: &str, value: bool) -> Result<String, String> {
    set_value_in(text, None, key, &ConfigValue::Bool(value))
}

pub fn set_bool_in(
    text: &str,
    section: Option<&str>,
    key: &str,
    value: bool,
) -> Result<String, String> {
    set_value_in(text, section, key, &ConfigValue::Bool(value))
}

pub fn set_value_in(
    text: &str,
    section: Option<&str>,
    key: &str,
    value: &ConfigValue,
) -> Result<String, String> {
    if key.is_empty() {
        return Err("la clave de configuración no puede estar vacía".into());
    }
    let val_str = format_config_value(value)?;
    let new_line = format!("{key} = {val_str}\n");
    let mut nuevo = String::with_capacity(text.len() + new_line.len() + 16);

    if let Some((span_start, span_end)) = section_span(text, section) {
        let search = find_key_in_span(text, span_start, span_end, key)?;
        if let Some(m) = search.found {
            nuevo.push_str(&text[..m.val_start]);
            nuevo.push_str(&val_str);
            nuevo.push_str(&text[m.val_end..]);
        } else {
            let insert_at = search.last_kv_end.unwrap_or(if section.is_some() {
                span_start
            } else {
                span_end
            });
            nuevo.push_str(&text[..insert_at]);
            if !nuevo.is_empty() && !nuevo.ends_with('\n') {
                nuevo.push('\n');
            }
            nuevo.push_str(&new_line);
            nuevo.push_str(&text[insert_at..]);
        }
    } else if let Some(name) = section {
        nuevo.push_str(text);
        if !nuevo.is_empty() {
            if !nuevo.ends_with('\n') {
                nuevo.push('\n');
            }
            nuevo.push('\n');
        }
        nuevo.push_str(&format!("[{name}]\n{new_line}"));
    }

    let root = nuevo
        .parse::<toml::Table>()
        .map_err(|e| format!("no se pudo verificar config.toml: {e}"))?;
    let table = table_at(&root, section);
    if !matches_toml_value(table.and_then(|t| t.get(key)), value) {
        return Err(format!("la opción `{key}` no quedó con el valor esperado"));
    }
    Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
    Ok(nuevo)
}

pub fn remove_key_in(text: &str, section: Option<&str>, key: &str) -> Result<String, String> {
    if key.is_empty() {
        return Err("la clave de configuración no puede estar vacía".into());
    }
    let Some((span_start, span_end)) = section_span(text, section) else {
        return Ok(text.to_string());
    };
    let search = find_key_in_span(text, span_start, span_end, key)?;
    let Some(m) = search.found else {
        return Ok(text.to_string());
    };

    let has_comment = text[m.val_end..m.content_end].trim_start().starts_with('#');
    let mut nuevo = String::with_capacity(text.len() + 2);
    if has_comment {
        nuevo.push_str(&text[..m.indent_end]);
        nuevo.push_str("# ");
        nuevo.push_str(&text[m.indent_end..]);
    } else {
        nuevo.push_str(&text[..m.line_start]);
        nuevo.push_str(&text[m.line_end..]);
    }

    let root = nuevo
        .parse::<toml::Table>()
        .map_err(|e| format!("no se pudo verificar config.toml: {e}"))?;
    let table = table_at(&root, section);
    if table.is_some_and(|t| t.contains_key(key)) {
        return Err(format!("la opción `{key}` no pudo quitarse de config.toml"));
    }
    Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
    Ok(nuevo)
}

pub fn profile_section(name: &str) -> String {
    if !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        format!("profiles.{name}")
    } else {
        let mut escaped = String::with_capacity(name.len());
        for ch in name.chars() {
            match ch {
                '\\' => escaped.push_str("\\\\"),
                '"' => escaped.push_str("\\\""),
                _ => escaped.push(ch),
            }
        }
        format!("profiles.\"{escaped}\"")
    }
}

pub fn set_profile_in(text: &str, name: &str, profile: &Profile) -> Result<String, String> {
    if let Some(err) = profile_name_error(name) {
        return Err(err.to_string());
    }
    let section = profile_section(name);
    let mut nuevo = set_value_in(
        text,
        Some(&section),
        "agent",
        &ConfigValue::Text(profile.agent.clone()),
    )?;
    nuevo = set_value_in(
        &nuevo,
        Some(&section),
        "model",
        &ConfigValue::Text(profile.model.clone()),
    )?;
    nuevo = set_value_in(
        &nuevo,
        Some(&section),
        "effort",
        &ConfigValue::Text(profile.effort.clone()),
    )?;
    nuevo = set_value_in(
        &nuevo,
        Some(&section),
        "args",
        &ConfigValue::Text(profile.args.clone()),
    )?;
    if name == DEFAULT_PROFILE {
        nuevo = remove_key_in(&nuevo, Some("tasks"), "agent")?;
        nuevo = remove_key_in(&nuevo, Some("tasks"), "agent_args")?;
    }
    let parsed =
        Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
    if parsed.profile(name).as_ref() != Some(profile) {
        return Err(format!(
            "el perfil `{name}` no quedó con los valores esperados"
        ));
    }
    Ok(nuevo)
}

pub fn remove_profile_in(text: &str, name: &str) -> Result<String, String> {
    if name == DEFAULT_PROFILE {
        return Err("El perfil predeterminado no se puede borrar".into());
    }
    let section = profile_section(name);
    let Some((header_start, body_start, body_end)) = section_block(text, &section) else {
        return Ok(text.to_string());
    };
    let cut_end = if body_end < text.len() {
        let mut end = body_end;
        let lines: Vec<&str> = text[body_start..body_end].split_inclusive('\n').collect();
        for line in lines.iter().rev() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                end -= line.len();
            } else {
                break;
            }
        }
        end
    } else {
        body_end
    };

    let mut before = &text[..header_start];
    let mut after = &text[cut_end..];
    if after.is_empty() {
        if let Some(stripped) = before.strip_suffix("\n\n") {
            before = &text[..stripped.len() + 1];
        }
    } else if before.is_empty() || before.ends_with("\n\n") {
        while let Some(rest) = after.strip_prefix('\n') {
            after = rest;
        }
    }

    let mut nuevo = String::with_capacity(before.len() + after.len());
    nuevo.push_str(before);
    nuevo.push_str(after);

    let mut parsed =
        Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
    let roles = roles_with_profile(&parsed.roles, name);
    if !roles.is_empty() {
        for role in roles {
            nuevo = remove_key_in(&nuevo, Some("roles"), role)?;
        }
        parsed =
            Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
    }
    if parsed.profiles.contains_key(name) {
        return Err(format!(
            "el perfil `{name}` no pudo borrarse de config.toml"
        ));
    }
    Ok(nuevo)
}

fn roles_with_profile(roles: &RolesConfig, name: &str) -> Vec<&'static str> {
    [
        ("task", &roles.task),
        ("refiner", &roles.refiner),
        ("reviewer", &roles.reviewer),
    ]
    .into_iter()
    .filter_map(|(role, profile)| (profile == name).then_some(role))
    .collect()
}

pub fn rename_profile_in(text: &str, old: &str, new: &str) -> Result<String, String> {
    if old == DEFAULT_PROFILE {
        return Err("El perfil predeterminado no se puede renombrar".into());
    }
    if let Some(err) = profile_name_error(new) {
        return Err(err.to_string());
    }
    if new == DEFAULT_PROFILE {
        return Err("Ya hay un perfil con ese nombre".into());
    }
    let old_section = profile_section(old);
    let Some((header_start, body_start, _)) = section_block(text, &old_section) else {
        return Err(format!("no existe el perfil `{old}`"));
    };
    let parsed_before = Config::parse(text).map_err(|e| format!("configuración inválida: {e}"))?;
    let new_section = profile_section(new);
    if section_block(text, &new_section).is_some() || parsed_before.profiles.contains_key(new) {
        return Err("Ya hay un perfil con ese nombre".into());
    }

    let header_line = &text[header_start..body_start];
    let open = header_line
        .find('[')
        .ok_or_else(|| "encabezado de perfil inválido".to_string())?;
    let close = header_line[open + 1..]
        .find(']')
        .map(|i| open + 1 + i)
        .ok_or_else(|| "encabezado de perfil inválido".to_string())?;

    let mut nuevo = String::with_capacity(text.len() + new_section.len());
    nuevo.push_str(&text[..header_start + open + 1]);
    nuevo.push_str(&new_section);
    nuevo.push_str(&text[header_start + close..]);

    for role in roles_with_profile(&parsed_before.roles, old) {
        nuevo = set_value_in(
            &nuevo,
            Some("roles"),
            role,
            &ConfigValue::Text(new.to_string()),
        )?;
    }

    let parsed =
        Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
    if !parsed.profiles.contains_key(new) || parsed.profiles.contains_key(old) {
        return Err(format!("no se pudo renombrar el perfil `{old}` a `{new}`"));
    }
    Ok(nuevo)
}

/// Escribe `text` en `path` de forma atómica (temporal + `sync_data` + `rename`).
/// Si `path` existe (incluso como symlink), escribe sobre su destino canónico.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let target = if path.exists() {
        std::fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    if let Some(dir) = target.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp_os = target.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_data()?;
    }
    std::fs::rename(&tmp, &target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses() {
        let c = Config::parse(Config::TEMPLATE).unwrap();
        assert_eq!(c, Config::default());
        assert_eq!(c.option_as_alt, OptionAsAlt::None);
        assert_eq!(c.scrollback, 5000);
        assert!(c.copy_on_select);
        assert!(c.confirm_quit);
        assert!(!c.resume_agents);
        assert!(c.check_updates);
        assert_eq!(c.tasks.agent, "claude");
        assert_eq!(c.tasks.agent_args, "--model opus");
        assert!(c.tasks.worktree);
        assert_eq!(c.tasks.worktrees_dir, "~/heavyweight-worktrees");
        assert_eq!(c.tasks.base, "origin/main");
        assert_eq!(c.tasks.remote, "origin");
        assert_eq!(c.tasks.max_agent_tasks, None);
        assert!(c.tasks.allow_task_commands);
        assert_eq!(c.tasks.verify_parallel, 1);
        assert_eq!(c.tasks.verify_attempts, 3);
        assert_eq!(c.editor.program, EditorProgram::Neovim);
    }

    #[test]
    fn editor_config_por_defecto_y_sin_tabla() {
        assert_eq!(EditorConfig::default().program, EditorProgram::Neovim);
        assert_eq!(Config::default().editor.program, EditorProgram::Neovim);

        let vacia = Config::parse("").unwrap();
        assert_eq!(vacia.editor.program, EditorProgram::Neovim);

        let sin_tabla = Config::parse("font_size = 15.0\n[tasks]\nworktree = false\n").unwrap();
        assert_eq!(sin_tabla.editor.program, EditorProgram::Neovim);

        let tabla_vacia = Config::parse("[editor]\n").unwrap();
        assert_eq!(tabla_vacia.editor.program, EditorProgram::Neovim);
    }

    #[test]
    fn editor_config_acepta_cada_valor_y_rechaza_desconocido() {
        for program in EditorProgram::ALL {
            let src = format!("[editor]\nprogram = \"{}\"\n", program.key());
            let c = Config::parse(&src).unwrap();
            assert_eq!(c.editor.program, program);
        }

        let err = Config::parse("[editor]\nprogram = \"vscode\"\n").unwrap_err();
        assert!(err.contains("vscode"), "error: {err}");
        assert!(err.contains("neovim"), "error: {err}");
        assert!(err.contains("intellij"), "error: {err}");
        assert!(err.contains("zed"), "error: {err}");
    }

    #[test]
    fn set_value_in_editor_program_en_template_y_sin_tabla() {
        for program in EditorProgram::ALL {
            let nuevo = set_value_in(
                Config::TEMPLATE,
                Some("editor"),
                "program",
                &ConfigValue::Text(program.key().into()),
            )
            .unwrap();
            assert_eq!(Config::parse(&nuevo).unwrap().editor.program, program);
            if program == EditorProgram::Neovim {
                assert_eq!(nuevo, Config::TEMPLATE);
            } else {
                let (antes, despues) =
                    assert_solo_cambia_una_linea(Config::TEMPLATE, &nuevo, "program");
                assert_eq!(
                    antes.split_once('#').map(|(_, c)| c),
                    despues.split_once('#').map(|(_, c)| c)
                );
                let vuelta = set_value_in(
                    &nuevo,
                    Some("editor"),
                    "program",
                    &ConfigValue::Text(EditorProgram::Neovim.key().into()),
                )
                .unwrap();
                assert_eq!(vuelta, Config::TEMPLATE);
            }
        }

        let err = set_value_in(
            Config::TEMPLATE,
            Some("editor"),
            "program",
            &ConfigValue::Text("vscode".into()),
        )
        .unwrap_err();
        assert!(err.contains("vscode"), "error: {err}");

        let sin_tabla = "# comentario\nfont_size = 15.0\n\n[tasks]\nworktree = false\n";
        let agregado = set_value_in(
            sin_tabla,
            Some("editor"),
            "program",
            &ConfigValue::Text("zed".into()),
        )
        .unwrap();
        assert_eq!(
            agregado,
            format!("{sin_tabla}\n[editor]\nprogram = \"zed\"\n")
        );
        let parsed = Config::parse(&agregado).unwrap();
        assert_eq!(parsed.editor.program, EditorProgram::Zed);
        assert_eq!(parsed.font_size, 15.0);
        assert!(!parsed.tasks.worktree);
    }

    #[test]
    fn tasks_config_defaults_y_expansion_de_tilde() {
        let vacia = Config::parse("").unwrap();
        assert_eq!(vacia.tasks, TasksConfig::default());

        let parcial =
            Config::parse("[tasks]\nbase = \"origin/develop\"\nremote = \"upstream\"").unwrap();
        assert_eq!(parcial.tasks.agent, "claude");
        assert_eq!(parcial.tasks.agent_args, "--model opus");
        assert_eq!(parcial.tasks.worktrees_dir, "~/heavyweight-worktrees");
        assert_eq!(parcial.tasks.base, "origin/develop");
        assert_eq!(parcial.tasks.remote, "upstream");
        assert_eq!(parcial.tasks.max_agent_tasks, None);
        assert!(parcial.tasks.allow_task_commands);

        let default_tasks = TasksConfig::default();
        assert_eq!(
            default_tasks.worktrees_dir_path(),
            crate::paths::home().join("heavyweight-worktrees")
        );
        let absoluto = TasksConfig {
            worktrees_dir: "/tmp/mis-worktrees".into(),
            ..TasksConfig::default()
        };
        assert_eq!(
            absoluto.worktrees_dir_path(),
            PathBuf::from("/tmp/mis-worktrees")
        );
    }

    #[test]
    fn tasks_config_acepta_max_agent_tasks_cero() {
        let c = Config::parse("[tasks]\nmax_agent_tasks = 0").unwrap();
        assert_eq!(c.tasks.max_agent_tasks, Some(0));
    }

    #[test]
    fn tasks_config_max_agent_tasks_opcional() {
        assert_eq!(TasksConfig::default().max_agent_tasks, None);
        let c = Config::parse("[tasks]\nmax_agent_tasks = 3").unwrap();
        assert_eq!(c.tasks.max_agent_tasks, Some(3));
    }

    #[test]
    fn tasks_config_max_agent_tasks_en_template_con_set_y_remove() {
        let con_limite = set_value_in(
            Config::TEMPLATE,
            Some("tasks"),
            "max_agent_tasks",
            &ConfigValue::Integer(5),
        )
        .unwrap();
        assert_eq!(
            Config::parse(&con_limite).unwrap().tasks.max_agent_tasks,
            Some(5)
        );
        let sin_limite = remove_key_in(&con_limite, Some("tasks"), "max_agent_tasks").unwrap();
        assert_eq!(
            Config::parse(&sin_limite).unwrap().tasks.max_agent_tasks,
            None
        );
    }

    #[test]
    fn tasks_config_permite_apagar_comandos_de_tarea() {
        let c = Config::parse("[tasks]\nallow_task_commands = false").unwrap();
        assert!(!c.tasks.allow_task_commands);
        assert_eq!(c.tasks.agent, "claude");
        assert_eq!(c.tasks.max_agent_tasks, None);
        assert!(c.tasks.worktree);
    }

    #[test]
    fn tasks_config_ajusta_verify_parallel_y_verify_attempts_al_rango() {
        let bajos = Config::parse("[tasks]\nverify_parallel = 0\nverify_attempts = 0").unwrap();
        assert_eq!(bajos.tasks.verify_parallel, 1);
        assert_eq!(bajos.tasks.verify_attempts, 1);

        let altos = Config::parse("[tasks]\nverify_parallel = 9\nverify_attempts = 11").unwrap();
        assert_eq!(altos.tasks.verify_parallel, 8);
        assert_eq!(altos.tasks.verify_attempts, 10);

        let en_rango = Config::parse("[tasks]\nverify_parallel = 4\nverify_attempts = 6").unwrap();
        assert_eq!(en_rango.tasks.verify_parallel, 4);
        assert_eq!(en_rango.tasks.verify_attempts, 6);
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

    #[test]
    fn set_bool_cambia_cada_booleano_del_template_sin_tocar_el_resto() {
        type BoolGetter = fn(&Config) -> bool;
        let casos: [(&str, BoolGetter); 8] = [
            ("resume_agents", |c| c.resume_agents),
            ("confirm_quit", |c| c.confirm_quit),
            ("confirm_close_working", |c| c.confirm_close_working),
            ("copy_on_select", |c| c.copy_on_select),
            ("notify_sound", |c| c.notify_sound),
            ("notify_bounce", |c| c.notify_bounce),
            ("animations", |c| c.animations),
            ("check_updates", |c| c.check_updates),
        ];
        let orig_lines: Vec<&str> = Config::TEMPLATE.lines().collect();
        for (key, get) in casos {
            let orig_val = get(&Config::parse(Config::TEMPLATE).unwrap());
            let nuevo = set_bool(Config::TEMPLATE, key, !orig_val).unwrap();
            let parsed = Config::parse(&nuevo).unwrap();
            assert_eq!(get(&parsed), !orig_val, "clave {key}");

            let new_lines: Vec<&str> = nuevo.lines().collect();
            assert_eq!(orig_lines.len(), new_lines.len(), "clave {key}");
            let mut changed = 0;
            for (a, b) in orig_lines.iter().zip(&new_lines) {
                if a != b {
                    changed += 1;
                    assert!(a.trim_start().starts_with(key), "línea cambiada: {a}");
                    // El comentario final y el espaciado posterior se conservan intactos.
                    if let Some((_, comment)) = a.split_once('#') {
                        assert_eq!(b.split_once('#').map(|(_, c)| c), Some(comment));
                    }
                }
            }
            assert_eq!(changed, 1, "solo debe cambiar la línea de {key}");
        }
    }

    #[test]
    fn set_bool_inserta_clave_ausente_en_primer_nivel() {
        let src = "font_size = 14.0\n\n[colors]\nbackground = \"#282c34\"\n\n[agent_keys.claude]\n\"ctrl+m\" = \"alt+p\"\n";
        let nuevo = set_bool(src, "resume_agents", true).unwrap();
        let parsed = Config::parse(&nuevo).unwrap();
        assert!(parsed.resume_agents);
        assert!(nuevo.starts_with("font_size = 14.0\nresume_agents = true\n\n[colors]\n"));

        // Sin ninguna clave de primer nivel: inserta antes del primer encabezado.
        let solo_tablas = "[colors]\nbackground = \"#282c34\"\n";
        let nuevo2 = set_bool(solo_tablas, "animations", false).unwrap();
        assert_eq!(
            nuevo2,
            "animations = false\n[colors]\nbackground = \"#282c34\"\n"
        );
        assert!(!Config::parse(&nuevo2).unwrap().animations);
    }

    #[test]
    fn set_bool_ignora_clave_comentada_y_prefijos_similares() {
        let src = "# copy_on_select = true\ncopy_on_select_x = true\n\n[colors]\n";
        let nuevo = set_bool(src, "copy_on_select", false).unwrap();
        assert!(nuevo.contains("# copy_on_select = true\n"));
        assert!(nuevo.contains("copy_on_select_x = true\n"));
        assert!(nuevo.contains("copy_on_select = false\n"));
        assert!(!Config::parse(&nuevo).unwrap().copy_on_select);
    }

    #[test]
    fn set_bool_en_texto_sin_encabezados() {
        let sin_salto = "# solo comentario";
        let nuevo = set_bool(sin_salto, "notify_sound", false).unwrap();
        assert_eq!(nuevo, "# solo comentario\nnotify_sound = false\n");
        assert!(!Config::parse(&nuevo).unwrap().notify_sound);

        let vacio = "";
        let nuevo2 = set_bool(vacio, "notify_bounce", false).unwrap();
        assert_eq!(nuevo2, "notify_bounce = false\n");
        assert!(!Config::parse(&nuevo2).unwrap().notify_bounce);
    }

    fn set_task_worktree(src: &str, value: bool) -> String {
        let nuevo = set_bool_in(src, Some("tasks"), "worktree", value).unwrap();
        assert_eq!(Config::parse(&nuevo).unwrap().tasks.worktree, value);
        nuevo
    }

    #[test]
    fn set_bool_in_cambia_la_clave_de_su_seccion_y_conserva_el_resto() {
        let nuevo = set_task_worktree(Config::TEMPLATE, false);
        let changed: Vec<(&str, &str)> = Config::TEMPLATE
            .lines()
            .zip(nuevo.lines())
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(changed.len(), 1);
        assert!(changed[0].0.starts_with("worktree = true "));
        assert!(changed[0].1.starts_with("worktree = false "));
        assert_eq!(set_task_worktree(&nuevo, true), Config::TEMPLATE);
    }

    #[test]
    fn set_bool_in_agrega_la_clave_o_la_seccion_si_faltan() {
        assert_eq!(
            set_task_worktree(
                "[tasks] # nota\nbase = \"a/b\"\nworktrees_dir = \"~/w\"\n\n[colors]\n",
                false
            ),
            "[tasks] # nota\nbase = \"a/b\"\nworktrees_dir = \"~/w\"\nworktree = false\n\n[colors]\n"
        );
        assert_eq!(
            set_task_worktree("[ tasks ]\n\n[colors]\n", false),
            "[ tasks ]\nworktree = false\n\n[colors]\n"
        );
        assert_eq!(
            set_task_worktree("[tasks]", false),
            "[tasks]\nworktree = false\n"
        );
        assert_eq!(
            set_task_worktree("animations = true\n[keys]\n\"cmd+j\" = \"new_tab\"", false),
            "animations = true\n[keys]\n\"cmd+j\" = \"new_tab\"\n\n[tasks]\nworktree = false\n"
        );
        assert_eq!(set_task_worktree("", false), "[tasks]\nworktree = false\n");
    }

    #[test]
    fn set_bool_in_no_confunde_otras_secciones_ni_claves() {
        let src = "worktree = 1\n[otra]\nworktree = true\n[tasks.extra]\nworktree = true\n";
        let nuevo = set_task_worktree(src, false);
        assert_eq!(nuevo, format!("{src}\n[tasks]\nworktree = false\n"));

        let src =
            "[tasks]\n# worktree = true\nworktrees_dir = \"~/w\"\n[tasks.extra]\nworktree = true\n";
        assert_eq!(
            set_task_worktree(src, false),
            "[tasks]\n# worktree = true\nworktrees_dir = \"~/w\"\nworktree = false\n[tasks.extra]\nworktree = true\n"
        );

        assert!(set_bool_in("[[tasks]]\n", Some("tasks"), "worktree", true).is_err());
        assert!(
            set_bool_in(
                "tasks = { base = \"a/b\" }\n",
                Some("tasks"),
                "worktree",
                true
            )
            .is_err()
        );
    }

    #[test]
    fn write_atomic_archivo_normal_y_symlink() {
        let dir =
            std::env::temp_dir().join(format!("hw-config-atomic-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Archivo normal en subcarpeta nueva.
        let normal = dir.join("sub/config.toml");
        write_atomic(&normal, "animations = false\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&normal).unwrap(),
            "animations = false\n"
        );

        // Symlink a un archivo de dotfiles: el symlink sigue siéndolo y cambia el destino.
        let real = dir.join("dotfiles/config.toml");
        write_atomic(&real, "animations = true\n").unwrap();
        let link = dir.join("link-config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write_atomic(&link, "animations = false\n").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "animations = false\n"
        );
        assert_eq!(
            std::fs::read_to_string(&link).unwrap(),
            "animations = false\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn assert_solo_cambia_una_linea(original: &str, nuevo: &str, key: &str) -> (String, String) {
        let orig_lines: Vec<&str> = original.lines().collect();
        let new_lines: Vec<&str> = nuevo.lines().collect();
        assert_eq!(orig_lines.len(), new_lines.len(), "clave {key}");
        let mut changed = Vec::new();
        for (a, b) in orig_lines.iter().zip(&new_lines) {
            if a != b {
                changed.push(((*a).to_string(), (*b).to_string()));
            }
        }
        assert_eq!(changed.len(), 1, "solo debe cambiar la línea de {key}");
        assert!(
            changed[0].0.trim_start().starts_with(key),
            "línea cambiada: {}",
            changed[0].0
        );
        changed.pop().unwrap()
    }

    #[test]
    fn set_value_in_cambia_cada_tipo_en_template_y_conserva_comentario() {
        let con_scrollback = set_value_in(
            Config::TEMPLATE,
            None,
            "scrollback",
            &ConfigValue::Integer(12_000),
        )
        .unwrap();
        let (antes, despues) =
            assert_solo_cambia_una_linea(Config::TEMPLATE, &con_scrollback, "scrollback");
        assert_eq!(Config::parse(&con_scrollback).unwrap().scrollback, 12_000);
        assert_eq!(
            despues,
            "scrollback = 12000          # líneas por terminal (cada 1000 líneas ≈ 3 MB a 120 columnas)"
        );
        assert_eq!(
            antes.split_once('#').map(|(_, c)| c),
            despues.split_once('#').map(|(_, c)| c)
        );

        let con_font = set_value_in(
            Config::TEMPLATE,
            None,
            "font_size",
            &ConfigValue::Float(13.5),
        )
        .unwrap();
        let (_, despues_font) =
            assert_solo_cambia_una_linea(Config::TEMPLATE, &con_font, "font_size");
        assert_eq!(Config::parse(&con_font).unwrap().font_size, 13.5);
        assert_eq!(despues_font, "font_size = 13.5");

        let con_font_entero = set_value_in(
            Config::TEMPLATE,
            None,
            "font_size",
            &ConfigValue::Float(16.0),
        )
        .unwrap();
        let (_, despues_font_entero) =
            assert_solo_cambia_una_linea(Config::TEMPLATE, &con_font_entero, "font_size");
        assert_eq!(Config::parse(&con_font_entero).unwrap().font_size, 16.0);
        assert_eq!(despues_font_entero, "font_size = 16.0");

        let con_shell = set_value_in(
            Config::TEMPLATE,
            None,
            "shell",
            &ConfigValue::Text("/bin/zsh".into()),
        )
        .unwrap();
        let (antes_shell, despues_shell) =
            assert_solo_cambia_una_linea(Config::TEMPLATE, &con_shell, "shell");
        assert_eq!(Config::parse(&con_shell).unwrap().shell, "/bin/zsh");
        assert_eq!(
            despues_shell,
            "shell = \"/bin/zsh\"                 # vacío = $SHELL"
        );
        assert_eq!(
            antes_shell.split_once('#').map(|(_, c)| c),
            despues_shell.split_once('#').map(|(_, c)| c)
        );

        let con_args = set_value_in(
            Config::TEMPLATE,
            Some("tasks"),
            "agent_args",
            &ConfigValue::Text("--model sonnet".into()),
        )
        .unwrap();
        let (_, despues_args) =
            assert_solo_cambia_una_linea(Config::TEMPLATE, &con_args, "agent_args");
        assert_eq!(
            Config::parse(&con_args).unwrap().tasks.agent_args,
            "--model sonnet"
        );
        assert_eq!(despues_args, "agent_args = \"--model sonnet\"");
    }

    #[test]
    fn set_value_in_texto_con_numeral_comillas_y_barras_ida_y_vuelta() {
        let valor = r#"--prompt "a # b" --dir C:\trabajo\repo"#;
        let nuevo = set_value_in(
            Config::TEMPLATE,
            Some("tasks"),
            "agent_args",
            &ConfigValue::Text(valor.into()),
        )
        .unwrap();
        assert_eq!(Config::parse(&nuevo).unwrap().tasks.agent_args, valor);

        let vuelta = set_value_in(
            &nuevo,
            Some("tasks"),
            "agent_args",
            &ConfigValue::Text("--model opus".into()),
        )
        .unwrap();
        assert_eq!(vuelta, Config::TEMPLATE);
    }

    #[test]
    fn set_value_in_reemplaza_cadena_con_numeral_interno_sin_romper_comentario() {
        let src = "shell = \"/bin/zsh # raro \\\"x\\\" \\\\ y\"  # nota final\n";
        let nuevo =
            set_value_in(src, None, "shell", &ConfigValue::Text("/bin/bash".into())).unwrap();
        assert_eq!(nuevo, "shell = \"/bin/bash\"  # nota final\n");
        assert_eq!(Config::parse(&nuevo).unwrap().shell, "/bin/bash");
    }

    #[test]
    fn set_value_in_reemplaza_cadena_literal() {
        let src = "shell = '/bin/zsh # literal'  # nota\n";
        let nuevo =
            set_value_in(src, None, "shell", &ConfigValue::Text("/bin/fish".into())).unwrap();
        assert_eq!(nuevo, "shell = \"/bin/fish\"  # nota\n");
        assert_eq!(Config::parse(&nuevo).unwrap().shell, "/bin/fish");
    }

    #[test]
    fn set_value_in_inserta_accent_en_colors_del_template() {
        let nuevo = set_value_in(
            Config::TEMPLATE,
            Some("colors"),
            "accent",
            &ConfigValue::Text("#e06c75".into()),
        )
        .unwrap();
        assert_eq!(
            Config::parse(&nuevo).unwrap().colors.accent.as_deref(),
            Some("#e06c75")
        );
        assert!(nuevo.contains("[colors]\naccent = \"#e06c75\"\n# background = \"#282c34\"\n"));
    }

    #[test]
    fn set_value_in_rechaza_valores_compuestos_y_multilinea() {
        let casos = [
            ("shell", "shell = \"\"\"\n/bin/zsh\n\"\"\"\n"),
            ("shell", "shell = '''\n/bin/zsh\n'''\n"),
            ("shell", "shell = [\"/bin/zsh\"]\n"),
            ("shell", "shell = { path = \"/bin/zsh\" }\n"),
        ];
        for (key, src) in casos {
            let err =
                set_value_in(src, None, key, &ConfigValue::Text("/bin/bash".into())).unwrap_err();
            assert_eq!(
                err,
                format!(
                    "`{key}` tiene un valor de varias líneas o compuesto: cámbialo en config.toml"
                )
            );
        }
    }

    #[test]
    fn set_value_in_rechaza_texto_con_salto_de_linea_o_control() {
        for malo in ["a\nb", "a\rb", "a\tb", "a\x07b"] {
            let err = set_value_in(
                Config::TEMPLATE,
                None,
                "shell",
                &ConfigValue::Text(malo.into()),
            )
            .unwrap_err();
            assert_eq!(
                err,
                "el texto no puede tener saltos de línea ni caracteres de control"
            );
        }
    }

    #[test]
    fn set_value_in_rechaza_float_no_finito() {
        for valor in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(
                set_value_in(
                    Config::TEMPLATE,
                    None,
                    "font_size",
                    &ConfigValue::Float(valor)
                )
                .is_err()
            );
        }
    }

    #[test]
    fn remove_key_in_ausente_sin_comentario_con_comentario_y_con_numeral_interno() {
        assert_eq!(
            remove_key_in(Config::TEMPLATE, Some("colors"), "accent").unwrap(),
            Config::TEMPLATE
        );
        assert_eq!(
            remove_key_in(Config::TEMPLATE, Some("inexistente"), "accent").unwrap(),
            Config::TEMPLATE
        );

        let sin_comentario = "[colors]\naccent = \"#61afef\"\n";
        let quitada = remove_key_in(sin_comentario, Some("colors"), "accent").unwrap();
        assert_eq!(quitada, "[colors]\n");
        assert!(Config::parse(&quitada).unwrap().colors.accent.is_none());

        let con_comentario = "font_size = 14.0\n  scrollback = 5000  # líneas\nanimations = true\n";
        let comentada = remove_key_in(con_comentario, None, "scrollback").unwrap();
        assert_eq!(
            comentada,
            "font_size = 14.0\n  # scrollback = 5000  # líneas\nanimations = true\n"
        );
        assert_eq!(
            Config::parse(&comentada).unwrap().scrollback,
            Config::default().scrollback
        );

        let repuesta =
            set_value_in(&comentada, None, "scrollback", &ConfigValue::Integer(8000)).unwrap();
        assert_eq!(Config::parse(&repuesta).unwrap().scrollback, 8000);
        let quitada_de_nuevo = remove_key_in(&repuesta, None, "scrollback").unwrap();
        assert_eq!(quitada_de_nuevo, comentada);

        let con_numeral_en_cadena = "shell = \"/bin/zsh # no es comentario\"\n";
        let borrada = remove_key_in(con_numeral_en_cadena, None, "shell").unwrap();
        assert_eq!(borrada, "");
        assert_eq!(Config::parse(&borrada).unwrap().shell, "");
    }

    #[test]
    fn borrar_el_perfil_del_rol_vuelve_al_predeterminado() {
        let src = "[roles]\ntask = \"rapido\"\n\n[profiles.rapido]\nmodel = \"haiku\"\n";
        let nuevo = remove_profile_in(src, "rapido").unwrap();
        let c = Config::parse(&nuevo).unwrap();
        assert!(c.profiles.is_empty());
        assert_eq!(c.roles.task, "");
        assert_eq!(c.task_profile_name(None), DEFAULT_PROFILE);
    }

    #[test]
    fn perfil_predeterminado_derivado_de_tasks() {
        let c = Config::parse("[tasks]\nagent_args = \"--model opus --effort xhigh\"\n").unwrap();
        assert_eq!(
            c.profile(DEFAULT_PROFILE),
            Some(Profile {
                agent: "claude".into(),
                model: String::new(),
                effort: String::new(),
                args: "--model opus --effort xhigh".into(),
            })
        );
        assert_eq!(c.profile("otro"), None);
        assert_eq!(c.profile_names(), vec![DEFAULT_PROFILE.to_string()]);
        assert_eq!(c.task_profile_name(None), DEFAULT_PROFILE);
    }

    #[test]
    fn profile_names_ordena_predeterminado_primero_y_resto_sin_mayusculas() {
        let src = r#"
[profiles.zeta]
agent = "claude"
[profiles.Alpha]
agent = "claude"
[profiles.beta]
agent = "codex"
[profiles.predeterminado]
agent = "claude"
"#;
        let c = Config::parse(src).unwrap();
        assert_eq!(
            c.profile_names(),
            vec![
                DEFAULT_PROFILE.to_string(),
                "Alpha".to_string(),
                "beta".to_string(),
                "zeta".to_string(),
            ]
        );
    }

    #[test]
    fn task_profile_name_cae_a_roles_y_luego_a_predeterminado() {
        let sin_perfil = Config::parse("[roles]\ntask = \"fantasma\"\n").unwrap();
        assert_eq!(sin_perfil.task_profile_name(None), DEFAULT_PROFILE);
        assert_eq!(
            sin_perfil.task_profile_name(Some("tampoco")),
            DEFAULT_PROFILE
        );

        let con_perfil = Config::parse(
            "[profiles.rapido]\nagent = \"claude\"\n[profiles.lento]\nagent = \"claude\"\n[roles]\ntask = \"rapido\"\n",
        )
        .unwrap();
        assert_eq!(con_perfil.task_profile_name(None), "rapido");
        assert_eq!(con_perfil.task_profile_name(Some("inexistente")), "rapido");
        assert_eq!(con_perfil.task_profile_name(Some("lento")), "lento");
        assert_eq!(
            con_perfil.task_profile_name(Some(DEFAULT_PROFILE)),
            DEFAULT_PROFILE
        );
    }

    #[test]
    fn profile_section_formatea_claves_simples_y_con_comillas() {
        assert_eq!(profile_section("rapido"), "profiles.rapido");
        assert_eq!(profile_section("mi-perfil_2"), "profiles.mi-perfil_2");
        assert_eq!(
            profile_section("Revisión rápida"),
            "profiles.\"Revisión rápida\""
        );
    }

    #[test]
    fn set_profile_in_crea_y_actualiza_perfil_con_espacios_y_tildes_conservando_el_resto() {
        let inicial = Profile {
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: "low".into(),
            args: "--verbose".into(),
        };
        let creado = set_profile_in(Config::TEMPLATE, "Revisión rápida", &inicial).unwrap();
        assert!(creado.starts_with(Config::TEMPLATE));
        assert!(creado.contains("[profiles.\"Revisión rápida\"]\n"));
        assert_eq!(
            Config::parse(&creado).unwrap().profile("Revisión rápida"),
            Some(inicial)
        );

        let actualizado = Profile {
            agent: "codex".into(),
            model: "o3".into(),
            effort: "high".into(),
            args: "--full-auto".into(),
        };
        let cambiado = set_profile_in(&creado, "Revisión rápida", &actualizado).unwrap();
        assert!(cambiado.starts_with(Config::TEMPLATE));
        assert_eq!(
            Config::parse(&cambiado).unwrap().profile("Revisión rápida"),
            Some(actualizado)
        );
    }

    #[test]
    fn set_profile_in_predeterminado_quita_claves_de_tasks_y_conserva_las_demas() {
        let p = Profile {
            agent: "codex".into(),
            model: "o4-mini".into(),
            effort: "medium".into(),
            args: "--sandbox workspace-write".into(),
        };
        let nuevo = set_profile_in(Config::TEMPLATE, DEFAULT_PROFILE, &p).unwrap();
        let parsed = Config::parse(&nuevo).unwrap();
        assert_eq!(parsed.profile(DEFAULT_PROFILE), Some(p));
        assert!(parsed.tasks.worktree);
        assert_eq!(parsed.tasks.base, "origin/main");
        assert_eq!(parsed.tasks.remote, "origin");
        assert_eq!(parsed.tasks.worktrees_dir, "~/heavyweight-worktrees");
        assert!(parsed.tasks.allow_task_commands);

        let root = nuevo.parse::<toml::Table>().unwrap();
        let tasks = root.get("tasks").and_then(toml::Value::as_table).unwrap();
        assert!(!tasks.contains_key("agent"));
        assert!(!tasks.contains_key("agent_args"));
        assert!(tasks.contains_key("worktree"));
        assert!(tasks.contains_key("base"));
    }

    #[test]
    fn set_profile_in_args_con_comillas_y_barras_invertidas_ida_y_vuelta() {
        let p = Profile {
            agent: "claude".into(),
            model: "opus".into(),
            effort: "high".into(),
            args: r#"--prompt "revisar \"todo\" #1" --dir C:\trabajo\repo"#.into(),
        };
        let nuevo = set_profile_in(Config::TEMPLATE, "rapido", &p).unwrap();
        assert_eq!(Config::parse(&nuevo).unwrap().profile("rapido"), Some(p));
    }

    #[test]
    fn set_profile_in_reconoce_encabezados_equivalentes() {
        for header in [
            "[profiles.rapido]",
            "[ profiles . rapido ]",
            "[profiles.\"rapido\"]",
        ] {
            let src = format!("{header}\nagent = \"claude\"\nmodel = \"haiku\"\n");
            let p = Profile {
                agent: "claude".into(),
                model: "sonnet".into(),
                effort: "low".into(),
                args: String::new(),
            };
            let nuevo = set_profile_in(&src, "rapido", &p).unwrap();
            assert_eq!(nuevo.matches("agent =").count(), 1, "header: {header}");
            assert_eq!(Config::parse(&nuevo).unwrap().profile("rapido"), Some(p));
        }
    }

    #[test]
    fn remove_profile_in_en_medio_conserva_comentario_de_la_seccion_siguiente() {
        let src = "[tasks]\nworktree = true\n\n[profiles.rapido]\nagent = \"claude\"\nmodel = \"sonnet\"\n\n# Configuración de roles\n[roles]\ntask = \"predeterminado\"\n";
        let nuevo = remove_profile_in(src, "rapido").unwrap();
        assert_eq!(
            nuevo,
            "[tasks]\nworktree = true\n\n# Configuración de roles\n[roles]\ntask = \"predeterminado\"\n"
        );
        let parsed = Config::parse(&nuevo).unwrap();
        assert!(!parsed.profiles.contains_key("rapido"));
        assert_eq!(parsed.roles.task, "predeterminado");
    }

    #[test]
    fn remove_profile_in_ausente_y_predeterminado() {
        assert_eq!(
            remove_profile_in(Config::TEMPLATE, "inexistente").unwrap(),
            Config::TEMPLATE
        );
        assert_eq!(
            remove_profile_in(Config::TEMPLATE, DEFAULT_PROFILE).unwrap_err(),
            "El perfil predeterminado no se puede borrar"
        );
    }

    #[test]
    fn rename_profile_in_conserva_comentarios_y_actualiza_roles_task() {
        let src = "[profiles.rapido] # encabezado\n# comentario interno\nagent = \"claude\"\nmodel = \"sonnet\" # modelo\n\n[roles]\ntask = \"rapido\"\n";
        let nuevo = rename_profile_in(src, "rapido", "Revisión rápida").unwrap();
        assert_eq!(
            nuevo,
            "[profiles.\"Revisión rápida\"] # encabezado\n# comentario interno\nagent = \"claude\"\nmodel = \"sonnet\" # modelo\n\n[roles]\ntask = \"Revisión rápida\"\n"
        );
        let parsed = Config::parse(&nuevo).unwrap();
        assert!(!parsed.profiles.contains_key("rapido"));
        assert_eq!(parsed.profile("Revisión rápida").unwrap().model, "sonnet");
        assert_eq!(parsed.roles.task, "Revisión rápida");
    }

    #[test]
    fn rename_profile_in_y_set_profile_in_validan_errores() {
        let src = "[profiles.rapido]\nagent = \"claude\"\n[profiles.lento]\nagent = \"claude\"\n";
        assert_eq!(
            rename_profile_in(src, DEFAULT_PROFILE, "otro").unwrap_err(),
            "El perfil predeterminado no se puede renombrar"
        );
        assert_eq!(
            rename_profile_in(src, "rapido", DEFAULT_PROFILE).unwrap_err(),
            "Ya hay un perfil con ese nombre"
        );
        assert_eq!(
            rename_profile_in(src, "rapido", "lento").unwrap_err(),
            "Ya hay un perfil con ese nombre"
        );
        assert!(rename_profile_in(src, "ausente", "nuevo").is_err());

        let p = Profile::default();
        for malo in ["", " a", "a]b", "a\"b", "a\nb", &"a".repeat(33)] {
            assert!(set_profile_in(src, malo, &p).is_err(), "set: {malo:?}");
            assert!(
                rename_profile_in(src, "rapido", malo).is_err(),
                "rename: {malo:?}"
            );
        }
    }

    #[test]
    fn refiner_profile_name_elige_el_primero_que_puede_refinar() {
        let config = |roles: &str, default_agent: &str| {
            Config::parse(&format!(
                r#"
[profiles.predeterminado]
agent = "{default_agent}"
[profiles.zeta]
agent = "claude"
[profiles.alfa]
agent = "claude"
[profiles.codex]
agent = "codex"
[roles]
{roles}
"#
            ))
            .unwrap()
        };
        let claude = |agent: &str| agent == "claude";
        let name = |roles: &str, default_agent: &str| {
            config(roles, default_agent).refiner_profile_name(claude)
        };

        let both = "task = \"alfa\"\nrefiner = \"zeta\"";
        assert_eq!(name(both, "claude").as_deref(), Some("zeta"));
        for refiner in ["", "fantasma", "codex"] {
            let roles = format!("task = \"zeta\"\nrefiner = \"{refiner}\"");
            assert_eq!(name(&roles, "claude").as_deref(), Some("zeta"));
        }
        let task_no_puede = "task = \"codex\"";
        assert_eq!(
            name(task_no_puede, "claude").as_deref(),
            Some(DEFAULT_PROFILE)
        );
        assert_eq!(name(task_no_puede, "codex").as_deref(), Some("alfa"));
        assert_eq!(config(both, "claude").refiner_profile_name(|_| false), None);
    }

    #[test]
    fn una_config_sin_refiner_queda_en_automatico() {
        let c = Config::parse("[roles]\ntask = \"rapido\"\n").unwrap();
        assert_eq!(c.roles.refiner, "");
        assert_eq!(
            Config::default().refiner_profile_name(|agent| agent == "claude"),
            Some(DEFAULT_PROFILE.to_string())
        );
    }

    #[test]
    fn el_template_documenta_los_dos_roles() {
        let text = Config::TEMPLATE
            .replace("# [roles]", "[roles]")
            .replace("# task = \"rapido\"", "task = \"rapido\"")
            .replace("# refiner = \"rapido\"", "refiner = \"rapido\"");
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.roles.task, "rapido");
        assert_eq!(c.roles.refiner, "rapido");
    }

    #[test]
    fn borrar_y_renombrar_un_perfil_actualiza_los_roles_que_lo_usan() {
        let profiles =
            "[profiles.rapido]\nagent = \"claude\"\n\n[profiles.lento]\nagent = \"claude\"\n\n";
        for (task, refiner) in [
            ("lento", "rapido"),
            ("rapido", "rapido"),
            ("rapido", "lento"),
        ] {
            let src = format!("{profiles}[roles]\ntask = \"{task}\"\nrefiner = \"{refiner}\"\n");
            let expected = |replacement: &str| {
                [task, refiner].map(|name| {
                    if name == "rapido" {
                        replacement.to_string()
                    } else {
                        name.to_string()
                    }
                })
            };

            let removed = Config::parse(&remove_profile_in(&src, "rapido").unwrap()).unwrap();
            assert_eq!([removed.roles.task, removed.roles.refiner], expected(""));

            let renamed =
                Config::parse(&rename_profile_in(&src, "rapido", "veloz").unwrap()).unwrap();
            assert_eq!(
                [renamed.roles.task, renamed.roles.refiner],
                expected("veloz")
            );
        }
    }

    #[test]
    fn reviewer_profile_cubre_apagado_faltante_incapaz_y_listo() {
        let config = |reviewer: &str, default_agent: &str| {
            Config::parse(&format!(
                r#"
[profiles.predeterminado]
agent = "{default_agent}"
[profiles.revisor]
agent = "agy"
[profiles.codex]
agent = "codex"
[roles]
reviewer = "{reviewer}"
"#
            ))
            .unwrap()
        };
        let puede = |agent: &str| matches!(agent, "claude" | "agy");

        assert_eq!(
            config("", "claude").reviewer_profile(puede),
            ReviewerProfile::Off
        );
        assert_eq!(
            config("   ", "claude").reviewer_profile(puede),
            ReviewerProfile::Off
        );
        assert_eq!(
            config("fantasma", "claude").reviewer_profile(puede),
            ReviewerProfile::Missing("fantasma".into())
        );
        assert_eq!(
            config("codex", "claude").reviewer_profile(puede),
            ReviewerProfile::Unable("codex".into())
        );
        assert_eq!(
            config("revisor", "codex").reviewer_profile(puede),
            ReviewerProfile::Ready("revisor".into())
        );
        assert_eq!(
            config("  revisor ", "codex").reviewer_profile(puede),
            ReviewerProfile::Ready("revisor".into())
        );
        assert_eq!(
            config(DEFAULT_PROFILE, "claude").reviewer_profile(puede),
            ReviewerProfile::Ready(DEFAULT_PROFILE.into())
        );
    }

    #[test]
    fn una_config_sin_reviewer_queda_apagada() {
        let c = Config::parse("[roles]\ntask = \"rapido\"\nrefiner = \"rapido\"\n").unwrap();
        assert_eq!(c.roles.reviewer, "");
        assert_eq!(c.reviewer_profile(|_| true), ReviewerProfile::Off);
        assert_eq!(
            Config::default().reviewer_profile(|_| true),
            ReviewerProfile::Off
        );
    }

    #[test]
    fn el_template_documenta_el_rol_reviewer() {
        let text = Config::TEMPLATE
            .replace("# [roles]", "[roles]")
            .replace("# reviewer = \"revisor\"", "reviewer = \"revisor\"");
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.roles.reviewer, "revisor");
    }

    #[test]
    fn borrar_y_renombrar_un_perfil_actualiza_el_rol_reviewer() {
        let profiles =
            "[profiles.rapido]\nagent = \"claude\"\n\n[profiles.lento]\nagent = \"agy\"\n\n";
        let src = format!(
            "{profiles}[roles]\ntask = \"lento\"\nrefiner = \"rapido\"\nreviewer = \"rapido\"\n"
        );

        let removed = Config::parse(&remove_profile_in(&src, "rapido").unwrap()).unwrap();
        assert_eq!(removed.roles.task, "lento");
        assert_eq!(removed.roles.refiner, "");
        assert_eq!(removed.roles.reviewer, "");

        let renamed = Config::parse(&rename_profile_in(&src, "rapido", "veloz").unwrap()).unwrap();
        assert_eq!(renamed.roles.task, "lento");
        assert_eq!(renamed.roles.refiner, "veloz");
        assert_eq!(renamed.roles.reviewer, "veloz");
    }
}
