//! Configuración en `~/.config/heavyweight/config.toml`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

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
        }
    }
}

fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

impl TasksConfig {
    pub fn worktrees_dir_path(&self) -> PathBuf {
        expand_tilde(&self.worktrees_dir, &crate::paths::home())
    }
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
agent = "claude"
agent_args = "--model opus"
worktree = true                            # «Crear worktree» viene activado al crear una tarea
worktrees_dir = "~/heavyweight-worktrees"  # ~ se expande al directorio personal
base = "origin/main"                       # rama base del worktree; el fetch usa su remoto
remote = "origin"                          # remoto para el push del PR y para detectar GitHub
# max_agent_tasks = 5                      # límite de tareas abiertas lanzadas por agentes con «hw task new»; sin esta línea no hay límite
allow_task_commands = true                 # los agentes de las tareas usan hw task pr, done, list, show y wait sin pedir permiso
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

fn section_span(text: &str, section: Option<&str>) -> Option<(usize, usize)> {
    let mut start = section.is_none().then_some(0);
    let mut pos = 0usize;
    for line in text.split_inclusive('\n') {
        let line_start = pos;
        pos += line.len();
        if !is_header(line) {
            continue;
        }
        if let Some(start) = start {
            return Some((start, line_start));
        }
        if table_header(line) == section {
            start = Some(pos);
        }
    }
    start.map(|start| (start, text.len()))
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
    let table = match section {
        Some(name) => root.get(name).and_then(toml::Value::as_table),
        None => Some(&root),
    };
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
    let table = match section {
        Some(name) => root.get(name).and_then(toml::Value::as_table),
        None => Some(&root),
    };
    if table.is_some_and(|t| t.contains_key(key)) {
        return Err(format!("la opción `{key}` no pudo quitarse de config.toml"));
    }
    Config::parse(&nuevo).map_err(|e| format!("configuración resultante inválida: {e}"))?;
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

        let home = Path::new("/Users/tester");
        assert_eq!(
            expand_tilde("~/heavyweight-worktrees", home),
            PathBuf::from("/Users/tester/heavyweight-worktrees")
        );
        assert_eq!(expand_tilde("~", home), PathBuf::from("/Users/tester"));
        assert_eq!(
            expand_tilde("/tmp/worktrees", home),
            PathBuf::from("/tmp/worktrees")
        );
        assert_eq!(
            expand_tilde("~otro/worktrees", home),
            PathBuf::from("~otro/worktrees")
        );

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
}
