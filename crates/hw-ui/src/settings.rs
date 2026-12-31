//! Modal de configuración (⌘,): estado, interruptores, guardado en `config.toml`
//! y navegación por teclado.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hw_core::config::{self, Config, ConfigValue, NewTabCwd, OptionAsAlt, ReviewerProfile};
use hw_core::profile::profile_name_error;
use hw_core::project::{MAX_COMMAND_CHARS, MAX_COMMANDS, VerifyCommand};
use hw_core::theme::{Color, Theme};
use hw_core::{DEFAULT_PROFILE, LaunchSpec, LaunchSpecs, Profile, Rect, Session, paths};
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::editor::{EditorState, EditorView, install_command};
use crate::keys::{self, Action, Keymap};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::macos;
use crate::projects::{
    CommandField, Draft, DraftOutcome, InfoLine, ProjectState, ProjectView, check_command_name,
    check_command_run,
};
use crate::session_io::mtime;
use crate::shortcuts::SCROLL_STEP_PT;
use crate::task_launch::resolve_profile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Agents,
    Tasks,
    Projects,
    Editor,
    Appearance,
    Alerts,
    Shortcuts,
    General,
}

impl Section {
    pub(crate) const ALL: [Section; 8] = [
        Section::Agents,
        Section::Tasks,
        Section::Projects,
        Section::Editor,
        Section::Appearance,
        Section::Alerts,
        Section::Shortcuts,
        Section::General,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Section::Agents => "Agentes",
            Section::Tasks => "Tareas",
            Section::Projects => "Proyectos",
            Section::Editor => "Editor",
            Section::Appearance => "Apariencia",
            Section::Alerts => "Avisos",
            Section::Shortcuts => "Atajos",
            Section::General => "General",
        }
    }

    fn step(self, delta: isize) -> Self {
        let idx = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        let next = (idx as isize + delta).rem_euclid(Self::ALL.len() as isize) as usize;
        Self::ALL[next]
    }
}

const PROFILE_TABLE: &str = "profiles";
const NEW_PROFILE_VALUE: &str = "\u{0}nuevo";
const NEW_PROFILE_LABEL: &str = "Nuevo perfil…";
const PROJECT_TABLE: &str = "projects";
const EDITOR_TABLE: &str = "editor";
const NEW_COMMAND_VALUE: &str = "\u{0}nuevo";
const NEW_COMMAND_LABEL: &str = "Nuevo comando…";

pub(crate) struct SettingsView {
    config: Config,
    pub profile_name: String,
    pub profile: Profile,
    pub efforts: Vec<String>,
    pub refiner_profiles: Vec<String>,
    refiner_profile: String,
    pub reviewer_profiles: Vec<String>,
    reviewer_warning: String,
    warning: String,
    pub project: Option<ProjectView>,
    pub editor: Option<EditorView>,
}

impl std::ops::Deref for SettingsView {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl SettingsView {
    pub(crate) fn new(config: Config, specs: &LaunchSpecs, editing: Option<&str>) -> Self {
        let profile_name = config.task_profile_name(editing);
        let profile = resolve_profile(&config, specs, Some(&profile_name));
        let efforts = specs
            .get(&profile.agent)
            .map(|spec| spec.efforts.clone())
            .unwrap_or_default();
        let can_refine = |agent: &str| specs.get(agent).is_some_and(LaunchSpec::can_refine);
        let refiner_profiles = config
            .profile_names()
            .into_iter()
            .filter(|name| config.profile(name).is_some_and(|p| can_refine(&p.agent)))
            .collect();
        let refiner_profile = config.refiner_profile_name(can_refine).unwrap_or_default();
        let can_review = |agent: &str| specs.get(agent).is_some_and(LaunchSpec::can_review);
        let reviewer_profiles = config
            .profile_names()
            .into_iter()
            .filter(|name| config.profile(name).is_some_and(|p| can_review(&p.agent)))
            .collect();
        let reviewer_warning = match config.reviewer_profile(can_review) {
            ReviewerProfile::Off => String::new(),
            ReviewerProfile::Missing(_) => {
                "Ese perfil ya no existe: el revisor no corre".to_string()
            }
            ReviewerProfile::Unable(_) => "El agente de ese perfil no puede revisar".to_string(),
            ReviewerProfile::Ready(name) => {
                let task_name = config.task_profile_name(None);
                let reviewer = resolve_profile(&config, specs, Some(&name));
                let task = resolve_profile(&config, specs, Some(&task_name));
                if reviewer.same_model(&task) {
                    "Usa el mismo agente y modelo que las tareas: no revisará".to_string()
                } else {
                    String::new()
                }
            }
        };
        let warning = hw_core::agent_warning(specs, &profile.agent)
            .unwrap_or_default()
            .to_string();
        Self {
            config,
            profile_name,
            profile,
            efforts,
            refiner_profiles,
            refiner_profile,
            reviewer_profiles,
            reviewer_warning,
            warning,
            project: None,
            editor: None,
        }
    }

    pub(crate) fn with_project(mut self, project: Option<ProjectView>) -> Self {
        self.project = project;
        self
    }

    pub(crate) fn with_editor(mut self, editor: Option<EditorView>) -> Self {
        self.editor = editor;
        self
    }

    pub(crate) fn warning_for(&self, setting: &Setting) -> Option<&str> {
        match (setting.table, setting.key) {
            (Some(PROFILE_TABLE), "agent") if !self.warning.is_empty() => {
                Some(self.warning.as_str())
            }
            (Some("roles"), "reviewer") if !self.reviewer_warning.is_empty() => {
                Some(self.reviewer_warning.as_str())
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NumberSpec {
    pub get: fn(&SettingsView) -> f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub integer: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct LimitSpec {
    pub get: fn(&SettingsView) -> Option<usize>,
    pub initial: usize,
    pub min: usize,
    pub max: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct TextSpec {
    pub get: fn(&SettingsView) -> String,
    pub check: fn(&str) -> Result<(), &'static str>,
    pub placeholder: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) enum ChoiceOptions {
    Fixed(&'static [(&'static str, &'static str)]),
    Profiles,
    RefinerProfiles,
    ReviewerProfiles,
    Agents,
    Efforts,
    Fonts,
    Projects,
    Commands,
}

#[derive(Clone, Copy)]
pub(crate) struct ChoiceSpec {
    pub get: fn(&SettingsView) -> String,
    pub options: ChoiceOptions,
}

#[derive(Clone, Copy)]
pub(crate) struct ColorSpec {
    pub get: fn(&SettingsView) -> Option<String>,
    pub default: fn(&Theme) -> Color,
}

#[derive(Clone, Copy)]
pub(crate) struct InfoSpec {
    pub status: fn(&SettingsView) -> String,
    pub lines: fn(&SettingsView) -> Vec<InfoLine>,
}

pub(crate) enum Control {
    Toggle {
        get: fn(&SettingsView) -> bool,
    },
    Number(NumberSpec),
    Limit(LimitSpec),
    Text(TextSpec),
    Choice(ChoiceSpec),
    Color(ColorSpec),
    Button {
        label: &'static str,
        armed: Option<&'static str>,
    },
    Info(InfoSpec),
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

fn check_profile_name(text: &str) -> Result<(), &'static str> {
    match profile_name_error(text) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn check_model(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Ok(());
    }
    if text.starts_with('-') || text.chars().any(char::is_whitespace) {
        return Err("Escribe el nombre del modelo, sin espacios");
    }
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

pub(crate) const SETTINGS: [Setting; 53] = [
    Setting {
        section: Section::Agents,
        table: Some("roles"),
        key: "task",
        label: "Perfil de las tareas",
        help: "Con cuál trabaja el agente de una tarea nueva",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.task_profile_name(None),
            options: ChoiceOptions::Profiles,
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some("roles"),
        key: "refiner",
        label: "Perfil del refinador",
        help: "Con cuál se refina una tarea pendiente; solo lee el proyecto",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.refiner_profile.clone(),
            options: ChoiceOptions::RefinerProfiles,
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some("roles"),
        key: "reviewer",
        label: "Perfil del revisor",
        help: "Otro agente revisa cada tarea verificada; gasta cuota",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.roles.reviewer.clone(),
            options: ChoiceOptions::ReviewerProfiles,
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "edit",
        label: "Perfil",
        help: "Las opciones de abajo cambian este perfil",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.profile_name.clone(),
            options: ChoiceOptions::Profiles,
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "name",
        label: "Nombre",
        help: "Letras, números, espacios, - y _",
        control: Control::Text(TextSpec {
            get: |c| c.profile_name.clone(),
            check: check_profile_name,
            placeholder: "",
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "agent",
        label: "Agente",
        help: "Quién trabaja en la tarea",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.profile.agent.clone(),
            options: ChoiceOptions::Agents,
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "model",
        label: "Modelo",
        help: "Como lo nombra el agente; vacío usa el suyo",
        control: Control::Text(TextSpec {
            get: |c| c.profile.model.clone(),
            check: check_model,
            placeholder: "el del agente",
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "effort",
        label: "Esfuerzo",
        help: "Cuánto razona antes de responder",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.profile.effort.clone(),
            options: ChoiceOptions::Efforts,
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "args",
        label: "Argumentos extra",
        help: "Se agregan tal cual al comando del agente",
        control: Control::Text(TextSpec {
            get: |c| c.profile.args.clone(),
            check: check_any,
            placeholder: "sin argumentos",
        }),
    },
    Setting {
        section: Section::Agents,
        table: Some(PROFILE_TABLE),
        key: "delete",
        label: "Borrar perfil",
        help: "Las tareas que lo usan pasan al perfil de las tareas",
        control: Control::Button {
            label: "Borrar",
            armed: Some("Borrar de verdad"),
        },
    },
    Setting {
        section: Section::Agents,
        table: None,
        key: "resume_agents",
        label: "Reanudar chats al abrir",
        help: "Los que estaban abiertos. Claude requiere hw integration install claude",
        control: Control::Toggle {
            get: |c| c.resume_agents,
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
        section: Section::Tasks,
        table: Some("tasks"),
        key: "max_agent_tasks",
        label: "Limitar tareas lanzadas por agentes",
        help: "Abiertas a la vez con hw task new; 0 no deja lanzar ninguna",
        control: Control::Limit(LimitSpec {
            get: |c| c.tasks.max_agent_tasks,
            initial: 5,
            min: 0,
            max: 99,
        }),
    },
    Setting {
        section: Section::Tasks,
        table: Some("tasks"),
        key: "verify_parallel",
        label: "Verificaciones a la vez",
        help: "Las demás esperan su turno",
        control: Control::Number(NumberSpec {
            get: |c| c.tasks.verify_parallel as f32,
            min: 1.0,
            max: 8.0,
            step: 1.0,
            integer: true,
        }),
    },
    Setting {
        section: Section::Tasks,
        table: Some("tasks"),
        key: "verify_attempts",
        label: "Intentos del agente",
        help: "Cuántas veces se le devuelve un fallo, de la verificación o del CI, antes de avisarte",
        control: Control::Number(NumberSpec {
            get: |c| c.tasks.verify_attempts as f32,
            min: 1.0,
            max: 10.0,
            step: 1.0,
            integer: true,
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "edit",
        label: "Proyecto",
        help: "Las opciones de abajo son de este proyecto",
        control: Control::Choice(ChoiceSpec {
            get: |v| {
                v.project
                    .as_ref()
                    .map(|p| p.root.to_string_lossy().into_owned())
                    .unwrap_or_default()
            },
            options: ChoiceOptions::Projects,
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "checks",
        label: "Verificación",
        help: "",
        control: Control::Info(InfoSpec {
            status: |v| match &v.project {
                Some(p) => p.status_text().to_string(),
                None => "No hay proyectos abiertos".to_string(),
            },
            lines: |v| match &v.project {
                Some(p) => p.info_lines(),
                None => Vec::new(),
            },
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "approve",
        label: "Aprobar estos comandos",
        help: "Corren con tu usuario y sin sandbox, igual que en tu terminal",
        control: Control::Button {
            label: "Aprobar",
            armed: None,
        },
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "skip",
        label: "No verificar este proyecto",
        help: "Sus tareas llegan como sin verificar",
        control: Control::Button {
            label: "No verificar",
            armed: None,
        },
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "detect",
        label: "Volver a detectar",
        help: "Busca otra vez en la carpeta; no cambia nada hasta que apruebes",
        control: Control::Button {
            label: "Detectar",
            armed: None,
        },
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "missing",
        label: "Lo que le falta",
        help: "Escribe la tarea para que un agente lo agregue; tú la revisas antes de crearla",
        control: Control::Button {
            label: "Crear tarea",
            armed: None,
        },
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "command",
        label: "Comando",
        help: "Las opciones de abajo cambian este comando",
        control: Control::Choice(ChoiceSpec {
            get: |v| {
                v.project
                    .as_ref()
                    .and_then(|p| p.current().map(|_| p.selected.to_string()))
                    .unwrap_or_default()
            },
            options: ChoiceOptions::Commands,
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "name",
        label: "Nombre",
        help: "Cómo se ve en la tarea",
        control: Control::Text(TextSpec {
            get: |v| {
                v.project
                    .as_ref()
                    .and_then(ProjectView::current)
                    .map(|c| c.name.clone())
                    .unwrap_or_default()
            },
            check: check_command_name,
            placeholder: "",
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "run",
        label: "Qué ejecuta",
        help: "En la carpeta de la tarea, con sh",
        control: Control::Text(TextSpec {
            get: |v| {
                v.project
                    .as_ref()
                    .and_then(ProjectView::current)
                    .map(|c| c.run.clone())
                    .unwrap_or_default()
            },
            check: check_command_run,
            placeholder: "cargo test",
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "timeout",
        label: "Tiempo máximo",
        help: "En minutos; pasarse cuenta como fallo",
        control: Control::Number(NumberSpec {
            get: |v| {
                v.project
                    .as_ref()
                    .and_then(ProjectView::current)
                    .map_or(1.0, |c| c.timeout.div_ceil(60).max(1) as f32)
            },
            min: 1.0,
            max: 120.0,
            step: 1.0,
            integer: true,
        }),
    },
    Setting {
        section: Section::Projects,
        table: Some(PROJECT_TABLE),
        key: "remove",
        label: "Quitar comando",
        help: "Deja de correr en este proyecto",
        control: Control::Button {
            label: "Quitar",
            armed: Some("Quitar de verdad"),
        },
    },
    Setting {
        section: Section::Editor,
        table: Some(EDITOR_TABLE),
        key: "program",
        label: "Editor",
        help: "Abre los archivos de ⌘O, el árbol, la búsqueda y el visor",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.config.editor.program.key().to_string(),
            options: ChoiceOptions::Fixed(&[
                ("neovim", "Neovim, dentro de Heavyweight"),
                ("intellij", "IntelliJ IDEA"),
                ("zed", "Zed"),
            ]),
        }),
    },
    Setting {
        section: Section::Editor,
        table: Some(EDITOR_TABLE),
        key: "status",
        label: "Estado",
        help: "",
        control: Control::Info(InfoSpec {
            status: |v| match &v.editor {
                Some(e) => e.status_text(),
                None => "Buscando…".to_string(),
            },
            lines: |v| match &v.editor {
                Some(e) => e.info_lines(),
                None => Vec::new(),
            },
        }),
    },
    Setting {
        section: Section::Editor,
        table: Some(EDITOR_TABLE),
        key: "install",
        label: "Instalar Neovim",
        help: "Corre el comando de arriba en una terminal nueva",
        control: Control::Button {
            label: "Instalar",
            armed: Some("Instalar de verdad"),
        },
    },
    Setting {
        section: Section::Editor,
        table: Some(EDITOR_TABLE),
        key: "install_lazyvim",
        label: "Instalar LazyVim",
        help: "Configuración lista para usar; corre el comando de arriba en una terminal nueva",
        control: Control::Button {
            label: "Instalar",
            armed: Some("Instalar de verdad"),
        },
    },
    Setting {
        section: Section::Appearance,
        table: None,
        key: "font_family",
        label: "Fuente de la terminal",
        help: "Fuentes monoespaciadas instaladas",
        control: Control::Choice(ChoiceSpec {
            get: |c| c.font_family.clone(),
            options: ChoiceOptions::Fonts,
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
        table: Some("colors"),
        key: "background",
        label: "Fondo de la terminal",
        help: "Hex, como #61afef; vacío usa el del tema",
        control: Control::Color(ColorSpec {
            get: |c| c.colors.background.clone(),
            default: |t| t.term_bg,
        }),
    },
    Setting {
        section: Section::Appearance,
        table: Some("colors"),
        key: "foreground",
        label: "Texto de la terminal",
        help: "Hex, como #61afef; vacío usa el del tema",
        control: Control::Color(ColorSpec {
            get: |c| c.colors.foreground.clone(),
            default: |t| t.term_fg,
        }),
    },
    Setting {
        section: Section::Appearance,
        table: Some("colors"),
        key: "accent",
        label: "Color de acento",
        help: "Hex, como #61afef; vacío usa el del tema",
        control: Control::Color(ColorSpec {
            get: |c| c.colors.accent.clone(),
            default: |t| t.accent,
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
        key: "new_tab_cwd",
        label: "Carpeta de las tabs nuevas",
        help: "Dónde empieza una terminal nueva",
        control: Control::Choice(ChoiceSpec {
            get: |c| match c.new_tab_cwd {
                NewTabCwd::Pane => "pane".to_string(),
                NewTabCwd::Project => "project".to_string(),
            },
            options: ChoiceOptions::Fixed(&[
                ("pane", "La del pane enfocado"),
                ("project", "La raíz del proyecto"),
            ]),
        }),
    },
    Setting {
        section: Section::General,
        table: None,
        key: "option_as_alt",
        label: "Option como Alt",
        help: "Con Option libre se escriben @ [ ] { } en teclado latinoamericano",
        control: Control::Choice(ChoiceSpec {
            get: |c| match c.option_as_alt {
                OptionAsAlt::None => "none".to_string(),
                OptionAsAlt::Left => "left".to_string(),
                OptionAsAlt::Right => "right".to_string(),
                OptionAsAlt::Both => "both".to_string(),
            },
            options: ChoiceOptions::Fixed(&[
                ("none", "No"),
                ("left", "Solo la izquierda"),
                ("right", "Solo la derecha"),
                ("both", "Las dos"),
            ]),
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

pub(crate) fn number_spec(control: &Control, view: &SettingsView) -> Option<(NumberSpec, f32)> {
    match control {
        Control::Number(spec) => Some((*spec, (spec.get)(view))),
        Control::Limit(spec) => (spec.get)(view).map(|v| {
            (
                NumberSpec {
                    get: |_| 0.0,
                    min: spec.min as f32,
                    max: spec.max as f32,
                    step: 1.0,
                    integer: true,
                },
                v as f32,
            )
        }),
        Control::Toggle { .. }
        | Control::Text(_)
        | Control::Choice(_)
        | Control::Color(_)
        | Control::Button { .. }
        | Control::Info(_) => None,
    }
}

pub(crate) fn color_value(text: &str) -> Result<Option<String>, &'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(Some(format!("#{}", hex.to_ascii_lowercase())))
    } else {
        Err("Escribe un color como #61afef")
    }
}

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

fn profile_label(name: &str) -> String {
    if name == DEFAULT_PROFILE {
        "Predeterminado".to_string()
    } else {
        name.to_string()
    }
}

fn reviewer_label(value: &str) -> String {
    if value.is_empty() {
        "Ninguno".to_string()
    } else {
        profile_label(value)
    }
}

fn effort_label(value: &str) -> String {
    if value.is_empty() {
        "El del agente".to_string()
    } else {
        value.to_string()
    }
}

fn command_label(value: &str, view: &SettingsView) -> String {
    let Some(project) = view.project.as_ref() else {
        return "Ninguno".to_string();
    };
    if project.commands.is_empty() {
        return "Ninguno".to_string();
    }
    value
        .parse::<usize>()
        .ok()
        .and_then(|idx| project.commands.get(idx))
        .map(|cmd| cmd.name.clone())
        .unwrap_or_else(|| value.to_string())
}

pub(crate) fn choice_label(spec: &ChoiceSpec, value: &str, view: &SettingsView) -> String {
    match spec.options {
        ChoiceOptions::Fixed(pairs) => pairs
            .iter()
            .find_map(|&(v, label)| (v == value).then_some(label))
            .unwrap_or(value)
            .to_string(),
        ChoiceOptions::Profiles | ChoiceOptions::RefinerProfiles => profile_label(value),
        ChoiceOptions::ReviewerProfiles => reviewer_label(value),
        ChoiceOptions::Agents => hw_core::agent::display_name(value),
        ChoiceOptions::Efforts => effort_label(value),
        ChoiceOptions::Fonts => value.to_string(),
        ChoiceOptions::Projects => view
            .project
            .as_ref()
            .and_then(|p| {
                p.roots
                    .iter()
                    .find(|(root, _)| root.to_string_lossy() == value)
                    .map(|(_, name)| name.clone())
            })
            .unwrap_or_else(|| value.to_string()),
        ChoiceOptions::Commands => command_label(value, view),
    }
}

fn project_choice_options(view: &SettingsView) -> Vec<(String, String)> {
    view.project
        .as_ref()
        .map(|p| {
            p.roots
                .iter()
                .map(|(root, name)| (root.to_string_lossy().into_owned(), name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn command_choice_options(view: &SettingsView) -> Vec<(String, String)> {
    view.project
        .as_ref()
        .map(|p| {
            p.commands
                .iter()
                .enumerate()
                .map(|(idx, cmd)| (idx.to_string(), cmd.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn command_menu_options(view: &SettingsView) -> Vec<(String, String)> {
    let mut options = command_choice_options(view);
    if options.len() < MAX_COMMANDS {
        options.push((NEW_COMMAND_VALUE.to_string(), NEW_COMMAND_LABEL.to_string()));
    }
    options
}

fn profile_choice_options(view: &SettingsView) -> Vec<(String, String)> {
    labeled_profiles(view.profile_names())
}

fn labeled_profiles(names: Vec<String>) -> Vec<(String, String)> {
    names
        .into_iter()
        .map(|name| {
            let label = profile_label(&name);
            (name, label)
        })
        .collect()
}

fn profile_edit_menu_options(view: &SettingsView) -> Vec<(String, String)> {
    let mut options = profile_choice_options(view);
    options.push((NEW_PROFILE_VALUE.to_string(), NEW_PROFILE_LABEL.to_string()));
    options
}

fn new_profile_name(names: &[String]) -> String {
    for n in 2usize.. {
        let candidate = format!("perfil {n}");
        if !names.iter().any(|name| name == &candidate) {
            return candidate;
        }
    }
    unreachable!()
}

fn keep_focus(focused_setting: Option<usize>, items: &[usize]) -> usize {
    let Some(setting) = focused_setting else {
        return items.len();
    };
    if let Some(pos) = items.iter().position(|&idx| idx == setting) {
        return pos;
    }
    let table = SETTINGS.get(setting).and_then(|s| s.table);
    if matches!(table, Some(PROFILE_TABLE | PROJECT_TABLE)) {
        return items
            .iter()
            .position(|&idx| SETTINGS[idx].table == table && SETTINGS[idx].key == "edit")
            .unwrap_or(0);
    }
    0
}

fn replace_task_profile(session: &mut Session, old: &str, new: Option<&str>) -> usize {
    let mut changed = 0;
    for task in session.workspaces.iter_mut().flat_map(|ws| &mut ws.tasks) {
        let conversations = task.conversations.iter_mut().map(|c| &mut c.profile);
        for profile in std::iter::once(&mut task.profile).chain(conversations) {
            if profile.as_deref() == Some(old) {
                *profile = new.map(str::to_string);
                changed += 1;
            }
        }
    }
    changed
}

fn effort_choice_options(view: &SettingsView) -> Vec<(String, String)> {
    std::iter::once((String::new(), effort_label("")))
        .chain(view.efforts.iter().map(|e| (e.clone(), e.clone())))
        .collect()
}

fn reviewer_choice_options(view: &SettingsView) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> = std::iter::once((String::new(), reviewer_label("")))
        .chain(labeled_profiles(view.reviewer_profiles.clone()))
        .collect();
    if !view.roles.reviewer.is_empty() && !options.iter().any(|(v, _)| v == &view.roles.reviewer) {
        let name = view.roles.reviewer.clone();
        let label = profile_label(&name);
        options.push((name, label));
    }
    options
}

fn switch_agent(profile: &Profile, agent: &str, memory: &mut BTreeMap<String, Profile>) -> Profile {
    memory.insert(profile.agent.clone(), profile.clone());
    memory.get(agent).cloned().unwrap_or_else(|| Profile {
        agent: agent.to_string(),
        model: String::new(),
        effort: String::new(),
        args: String::new(),
    })
}

fn set_profile_setting_in(
    text: &str,
    view: &SettingsView,
    key: &str,
    value: &str,
) -> Result<String, String> {
    let mut profile = view.profile.clone();
    match key {
        "agent" => {
            profile = switch_agent(&profile, value, &mut BTreeMap::new());
        }
        "model" => profile.model = value.to_string(),
        "effort" => profile.effort = value.to_string(),
        "args" => profile.args = value.to_string(),
        _ => return Err("opción de perfil inválida".into()),
    }
    config::set_profile_in(text, &view.profile_name, &profile)
}

fn agent_choice_options<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> = names
        .into_iter()
        .map(|name| (name.to_string(), hw_core::agent::display_name(name)))
        .collect();
    options.sort_by(|a, b| {
        (a.0 != "claude")
            .cmp(&(b.0 != "claude"))
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    options
}

fn with_current_option(mut options: Vec<(String, String)>, current: &str) -> Vec<(String, String)> {
    if !options.iter().any(|(v, _)| v == current) {
        options.insert(0, (current.to_string(), current.to_string()));
    }
    options
}

fn step_choice(options: &[(String, String)], current: &str, delta: i8) -> Option<String> {
    let idx = options.iter().position(|(v, _)| v == current)?;
    let next = if delta < 0 {
        idx.checked_sub(1)?
    } else if delta > 0 {
        let n = idx + 1;
        (n < options.len()).then_some(n)?
    } else {
        return None;
    };
    Some(options[next].0.clone())
}

fn value_to_save(setting: &Setting, value: Option<ConfigValue>) -> Option<ConfigValue> {
    value.filter(|value| {
        let default_task_profile = setting.table == Some("roles")
            && setting.key == "task"
            && matches!(value, ConfigValue::Text(name) if name == DEFAULT_PROFILE);
        let empty_reviewer_profile = setting.table == Some("roles")
            && setting.key == "reviewer"
            && matches!(value, ConfigValue::Text(name) if name.is_empty());
        !default_task_profile && !empty_reviewer_profile
    })
}

fn setting_visible(setting: &Setting, view: &SettingsView) -> bool {
    match (setting.table, setting.key) {
        (Some("roles"), "task") => view.profile_names().len() > 1,
        (Some("roles"), "refiner") => view.refiner_profiles.len() > 1,
        (Some("roles"), "reviewer") => {
            !view.reviewer_profiles.is_empty() || !view.roles.reviewer.is_empty()
        }
        (Some(PROFILE_TABLE), "name" | "delete") => view.profile_name != DEFAULT_PROFILE,
        (Some(PROFILE_TABLE), "effort") => {
            !view.efforts.is_empty() || !view.profile.effort.is_empty()
        }
        (Some(PROJECT_TABLE), key) => {
            let Some(project) = view.project.as_ref() else {
                return key == "checks";
            };
            if project.error.is_some() {
                return matches!(key, "edit" | "checks");
            }
            match key {
                "edit" | "checks" | "command" => true,
                "approve" => project.pending() && !project.commands.is_empty(),
                "skip" => project.state != ProjectState::NotVerified,
                "detect" => !project.pending(),
                "missing" => !project.diagnosis.missing().is_empty(),
                "name" | "run" | "timeout" | "remove" => project.current().is_some(),
                _ => true,
            }
        }
        (Some(EDITOR_TABLE), "install") => view.editor.as_ref().is_some_and(|e| {
            matches!(e.state, EditorState::NvimMissing { .. }) && install_command(e).is_some()
        }),
        (Some(EDITOR_TABLE), "install_lazyvim") => view.editor.as_ref().is_some_and(|e| {
            matches!(e.state, EditorState::NvimReady { .. }) && install_command(e).is_some()
        }),
        _ => true,
    }
}

pub(crate) fn setting_blocked_by_config_error(setting: &Setting, has_config_error: bool) -> bool {
    if !has_config_error {
        return false;
    }
    if setting.table == Some(PROJECT_TABLE) {
        return false;
    }
    !matches!(
        (setting.table, setting.key),
        (Some(EDITOR_TABLE), "status" | "install" | "install_lazyvim")
    )
}

pub(crate) fn section_items(section: Section, view: &SettingsView) -> Vec<usize> {
    SETTINGS
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (s.section == section && setting_visible(s, view)).then_some(i))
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

pub(crate) const MENU_ROWS: usize = 8;

pub(crate) struct ChoiceMenu {
    pub setting: usize,
    pub options: Vec<(String, String)>,
    pub current: usize,
    pub selected: usize,
    pub scroll: usize,
}

pub(crate) fn menu_scroll(selected: usize, scroll: usize, len: usize) -> usize {
    let max_scroll = len.saturating_sub(MENU_ROWS);
    if max_scroll == 0 {
        return 0;
    }
    let selected = selected.min(len - 1);
    let scroll = scroll.min(max_scroll);
    if selected < scroll {
        selected
    } else if selected >= scroll + MENU_ROWS {
        selected + 1 - MENU_ROWS
    } else {
        scroll
    }
}

fn step_menu_selection(selected: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    (selected as isize + delta).rem_euclid(len as isize) as usize
}

fn menu_jump_char(mods: u8, text: Option<&str>) -> Option<char> {
    if mods & (keys::MOD_CMD | keys::MOD_CTRL | keys::MOD_ALT) != 0 {
        return None;
    }
    let mut chars = text?.chars();
    let ch = chars.next()?;
    if chars.next().is_none() && ch.is_alphanumeric() {
        Some(ch)
    } else {
        None
    }
}

fn menu_jump_by_char(options: &[(String, String)], selected: usize, ch: char) -> Option<usize> {
    let len = options.len();
    if len == 0 {
        return None;
    }
    for offset in 1..=len {
        let idx = (selected + offset) % len;
        if options[idx]
            .1
            .chars()
            .next()
            .is_some_and(|first| first.to_lowercase().eq(ch.to_lowercase()))
        {
            return Some(idx);
        }
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
enum MenuDecision {
    Move(isize),
    Page(isize),
    Home,
    End,
    Jump(char),
    Commit,
    Cancel,
    CloseModal,
    Quit,
    Ignore,
}

fn decide_menu_input(
    mods: u8,
    key: Option<&str>,
    text: Option<&str>,
    keymap: &Keymap,
) -> MenuDecision {
    if mods == 0 {
        match key {
            Some("up") => return MenuDecision::Move(-1),
            Some("down") => return MenuDecision::Move(1),
            Some("pageup") => return MenuDecision::Page(-1),
            Some("pagedown") => return MenuDecision::Page(1),
            Some("home") => return MenuDecision::Home,
            Some("end") => return MenuDecision::End,
            Some("enter" | "space" | " ") => return MenuDecision::Commit,
            Some("escape" | "tab") => return MenuDecision::Cancel,
            _ => {}
        }
    }
    if mods == keys::MOD_SHIFT && key == Some("tab") {
        return MenuDecision::Cancel;
    }
    if let Some(k) = key {
        match keymap.lookup(mods, k) {
            Some(Action::Settings) => return MenuDecision::CloseModal,
            Some(Action::Quit) => return MenuDecision::Quit,
            _ => {}
        }
    }
    if let Some(ch) = menu_jump_char(mods, text) {
        return MenuDecision::Jump(ch);
    }
    MenuDecision::Ignore
}

pub(crate) struct FieldEdit {
    pub setting: usize,
    pub line: LineEdit,
    pub error: Option<String>,
}

/// Estado del modal de configuración abierto.
pub(crate) struct SettingsModal {
    pub section: Section,
    pub profile: Option<String>,
    pub project: Option<PathBuf>,
    pub draft: Option<Draft>,
    pub command: usize,
    pub agent_memory: BTreeMap<String, Profile>,
    pub armed: Option<usize>,
    pub focus: usize,
    pub scroll: f32,
    pub max_scroll: f32,
    pub reveal: bool,
    pub error: Option<String>,
    pub edit: Option<FieldEdit>,
    pub menu: Option<ChoiceMenu>,
    pub menu_anchor: Option<Rect>,
    pub fonts: Option<Vec<(String, String)>>,
}

impl SettingsModal {
    fn set_focus(&mut self, focus: usize) -> bool {
        if self.focus != focus {
            self.focus = focus;
            self.armed = None;
            true
        } else {
            false
        }
    }

    fn select_section(&mut self, section: Section) -> bool {
        if self.section == section {
            return false;
        }
        self.section = section;
        self.focus = 0;
        self.scroll = 0.0;
        self.max_scroll = 0.0;
        self.reveal = false;
        self.edit = None;
        self.menu = None;
        self.armed = None;
        true
    }

    fn select_profile(&mut self, profile: Option<String>) {
        self.profile = profile;
        self.agent_memory.clear();
        self.armed = None;
    }

    fn select_project(&mut self, root: PathBuf) {
        self.project = Some(root);
        self.draft = None;
        self.command = 0;
        self.armed = None;
    }

    fn select_command(&mut self, command: usize) {
        self.command = command;
        self.armed = None;
    }

    fn arm_or_confirm(&mut self, setting: usize) -> bool {
        if self.armed == Some(setting) {
            self.armed = None;
            true
        } else {
            self.armed = Some(setting);
            false
        }
    }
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

#[derive(Debug, PartialEq, Eq)]
enum ShortcutsSectionDecision {
    CloseModal,
    Section(isize),
    Scroll(isize),
    OpenConfig,
    Quit,
    Ignore,
}

fn decide_shortcuts_section_input(
    mods: u8,
    key: &str,
    keymap: &Keymap,
) -> ShortcutsSectionDecision {
    if mods == 0 && key == "escape" {
        return ShortcutsSectionDecision::CloseModal;
    }
    if mods == keys::MOD_CMD && key == "up" {
        return ShortcutsSectionDecision::Section(-1);
    }
    if mods == keys::MOD_CMD && key == "down" {
        return ShortcutsSectionDecision::Section(1);
    }
    if mods == 0 {
        match key {
            "up" => return ShortcutsSectionDecision::Scroll(-1),
            "down" => return ShortcutsSectionDecision::Scroll(1),
            "pageup" => return ShortcutsSectionDecision::Scroll(-10),
            "pagedown" => return ShortcutsSectionDecision::Scroll(10),
            "tab" => return ShortcutsSectionDecision::Ignore,
            "enter" | "space" | " " => return ShortcutsSectionDecision::OpenConfig,
            _ => {}
        }
    }
    if mods == keys::MOD_SHIFT && key == "tab" {
        return ShortcutsSectionDecision::Ignore;
    }
    match keymap.lookup(mods, key) {
        Some(Action::Settings) => ShortcutsSectionDecision::CloseModal,
        Some(Action::Quit) => ShortcutsSectionDecision::Quit,
        _ => ShortcutsSectionDecision::Ignore,
    }
}

impl App {
    pub(crate) fn open_settings_in(&mut self, section: Section, project: Option<PathBuf>) {
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = None;
        self.shortcuts = None;
        self.settings_section = section;
        let error = Config::load(&paths::config_file())
            .err()
            .map(|e| config_error_summary(&e));
        self.settings = Some(SettingsModal {
            section,
            profile: None,
            project,
            draft: None,
            command: 0,
            agent_memory: BTreeMap::new(),
            armed: None,
            focus: 0,
            scroll: 0.0,
            max_scroll: 0.0,
            reveal: false,
            error,
            edit: None,
            menu: None,
            menu_anchor: None,
            fonts: None,
        });
        if section == Section::Projects {
            self.diagnose_selected_project();
        } else if section == Section::Editor {
            self.diagnose_editor();
        }
        self.needs_redraw = true;
    }

    pub(crate) fn open_settings(&mut self) {
        self.open_settings_in(self.settings_section, None);
    }

    pub(crate) fn open_project_settings(&mut self, root: PathBuf) {
        self.open_settings_in(Section::Projects, Some(root));
    }

    pub(crate) fn open_active_project_settings(&mut self) {
        if let Some(root) = self.session.active_workspace().map(|w| w.root.clone()) {
            self.open_project_settings(root);
        }
    }

    pub(crate) fn close_settings(&mut self) {
        self.settings = None;
        self.needs_redraw = true;
    }

    pub(crate) fn select_settings_section(&mut self, section: Section) {
        self.settings_section = section;
        if let Some(m) = &mut self.settings
            && m.select_section(section)
        {
            if section == Section::Projects {
                self.diagnose_selected_project();
            } else if section == Section::Editor {
                self.diagnose_editor();
            }
            self.needs_redraw = true;
        }
    }

    pub(crate) fn focus_settings_item(&mut self, setting_idx: usize) {
        let view = self.settings_view();
        if let Some(m) = &mut self.settings
            && let Some(pos) = section_items(m.section, &view)
                .iter()
                .position(|&idx| idx == setting_idx)
            && m.set_focus(pos)
        {
            self.needs_redraw = true;
        }
    }

    pub(crate) fn focus_settings_open_config(&mut self) {
        let view = self.settings_view();
        if let Some(m) = &mut self.settings {
            let pos = section_items(m.section, &view).len();
            if m.set_focus(pos) {
                self.needs_redraw = true;
            }
        }
    }

    fn focused_setting_idx(&self) -> Option<usize> {
        let m = self.settings.as_ref()?;
        section_items(m.section, &self.settings_view())
            .get(m.focus)
            .copied()
    }

    fn sync_settings_focus(&mut self, focused_setting: Option<usize>) {
        let Some(section) = self.settings.as_ref().map(|m| m.section) else {
            return;
        };
        let items = section_items(section, &self.settings_view());
        let next = keep_focus(focused_setting, &items);
        if let Some(m) = &mut self.settings {
            m.focus = next;
            m.reveal = true;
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

    fn project_settings_view(&self) -> Option<ProjectView> {
        let roots: Vec<(PathBuf, String)> = self
            .session
            .workspaces
            .iter()
            .map(|ws| (ws.root.clone(), ws.name.clone()))
            .collect();
        if roots.is_empty() {
            return None;
        }
        let chosen = self
            .settings
            .as_ref()
            .and_then(|m| m.project.as_ref())
            .filter(|root| roots.iter().any(|(r, _)| r == *root));
        let stale = self.settings.as_ref().is_some_and(|m| m.project.is_some()) && chosen.is_none();
        let root = chosen
            .or_else(|| self.session.active_workspace().map(|ws| &ws.root))
            .or_else(|| roots.first().map(|(r, _)| r))?
            .clone();
        let (draft, command) = if stale {
            (None, 0)
        } else {
            self.settings
                .as_ref()
                .map(|m| (m.draft.as_ref(), m.command))
                .unwrap_or((None, 0))
        };
        Some(self.projects.view(roots, &root, draft, command))
    }

    pub(crate) fn settings_view(&self) -> SettingsView {
        let editing = self.settings.as_ref().and_then(|m| m.profile.as_deref());
        SettingsView::new(self.saved_config(), &self.launch_specs, editing)
            .with_project(self.project_settings_view())
            .with_editor(self.editor.view.clone())
    }

    fn update_config_file(
        &mut self,
        edit: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<(), String> {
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
        let nuevo = edit(&texto)?;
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

    fn save_profile_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        if key == "edit" {
            if let Some(m) = &mut self.settings {
                m.select_profile(Some(value.to_string()));
            }
            self.needs_redraw = true;
            return Ok(());
        }
        let view = self.settings_view();
        if key == "name" {
            let old = view.profile_name.clone();
            self.update_config_file(|texto| config::rename_profile_in(texto, &old, value))?;
            if let Some(m) = &mut self.settings {
                m.profile = Some(value.to_string());
                m.armed = None;
            }
            if replace_task_profile(&mut self.session, &old, Some(value)) > 0 {
                self.schedule_save();
            }
            return Ok(());
        }
        if key == "agent" {
            let mut memory = self
                .settings
                .as_ref()
                .map(|m| m.agent_memory.clone())
                .unwrap_or_default();
            let profile = switch_agent(&view.profile, value, &mut memory);
            self.update_config_file(|texto| {
                config::set_profile_in(texto, &view.profile_name, &profile)
            })?;
            if let Some(m) = &mut self.settings {
                m.agent_memory = memory;
            }
            return Ok(());
        }
        self.update_config_file(|texto| set_profile_setting_in(texto, &view, key, value))
    }

    fn diagnose_selected_project(&mut self) {
        let Some(root) = self.project_settings_view().map(|p| p.root) else {
            return;
        };
        self.projects.diagnose(&root);
    }

    fn focus_project_setting(&mut self, key: &str) -> Option<usize> {
        let view = self.settings_view();
        let items = section_items(Section::Projects, &view);
        let pos = items.iter().position(|&idx| {
            SETTINGS[idx].table == Some(PROJECT_TABLE) && SETTINGS[idx].key == key
        })?;
        let setting_idx = items[pos];
        if let Some(m) = &mut self.settings {
            m.focus = pos;
            m.reveal = true;
            m.armed = None;
        }
        Some(setting_idx)
    }

    fn save_project_commands(&mut self, root: &Path, commands: Vec<VerifyCommand>) -> bool {
        match self.projects.save_commands(root, commands) {
            Ok(()) => {
                if let Some(m) = &mut self.settings {
                    m.draft = None;
                }
                self.needs_redraw = true;
                true
            }
            Err(msg) => {
                self.toast(msg);
                false
            }
        }
    }

    fn apply_project_draft(&mut self, root: &Path, outcome: DraftOutcome) -> bool {
        match outcome {
            DraftOutcome::Keep(draft) => {
                if let Some(m) = &mut self.settings {
                    m.draft = Some(draft);
                }
                self.needs_redraw = true;
                true
            }
            DraftOutcome::Save(commands) => self.save_project_commands(root, commands),
        }
    }

    fn save_project_setting(
        &mut self,
        key: &str,
        value: Option<ConfigValue>,
    ) -> Result<(), String> {
        match key {
            "edit" => {
                let Some(ConfigValue::Text(path)) = value else {
                    return Err("valor de proyecto inválido".into());
                };
                let root = PathBuf::from(path);
                if let Some(m) = &mut self.settings {
                    m.select_project(root.clone());
                }
                self.projects.diagnose(&root);
                self.needs_redraw = true;
                Ok(())
            }
            "command" => {
                let Some(ConfigValue::Text(index)) = value else {
                    return Err("valor de comando inválido".into());
                };
                let Ok(idx) = index.parse::<usize>() else {
                    return Err("índice de comando inválido".into());
                };
                if let Some(m) = &mut self.settings {
                    m.select_command(idx);
                }
                self.needs_redraw = true;
                Ok(())
            }
            "name" | "run" | "timeout" => {
                let Some(project) = self.project_settings_view() else {
                    return Ok(());
                };
                let (field, raw) = match (key, value) {
                    ("name", Some(ConfigValue::Text(text))) => (CommandField::Name, text),
                    ("run", Some(ConfigValue::Text(text))) => (CommandField::Run, text),
                    ("timeout", Some(ConfigValue::Integer(minutes))) => {
                        (CommandField::Timeout, minutes.to_string())
                    }
                    _ => return Err("valor de comando inválido".into()),
                };
                let outcome = project.with_field(field, &raw);
                self.apply_project_draft(&project.root, outcome);
                Ok(())
            }
            _ => Err("opción de proyecto inválida".into()),
        }
    }

    fn create_project_command(&mut self) {
        let Some(project) = self.project_settings_view() else {
            return;
        };
        let (draft, idx) = project.with_new_command();
        if let Some(m) = &mut self.settings {
            m.draft = Some(draft);
            m.select_command(idx);
        }
        if let Some(run_idx) = self.focus_project_setting("run") {
            self.start_settings_edit(run_idx, None);
        }
        self.needs_redraw = true;
    }

    fn press_project_button(&mut self, key: &str) {
        let Some(project) = self.project_settings_view() else {
            return;
        };
        let focused_setting = self.focused_setting_idx();
        match key {
            "approve" => match project.approve() {
                Ok(commands) => {
                    if self.save_project_commands(&project.root, commands) {
                        self.sync_settings_focus(focused_setting);
                    }
                }
                Err((index, msg)) => {
                    if let Some(m) = &mut self.settings {
                        m.select_command(index);
                    }
                    self.focus_project_setting("run");
                    self.toast(msg);
                    self.needs_redraw = true;
                }
            },
            "skip" => {
                if self.save_project_commands(&project.root, Vec::new()) {
                    if let Some(m) = &mut self.settings {
                        m.command = 0;
                    }
                    self.sync_settings_focus(focused_setting);
                }
            }
            "detect" => {
                self.projects.diagnose(&project.root);
                let Some(updated) = self.project_settings_view() else {
                    return;
                };
                let draft = updated.redetected();
                if let Some(m) = &mut self.settings {
                    m.draft = Some(draft);
                    m.command = 0;
                    m.armed = None;
                }
                self.sync_settings_focus(focused_setting);
                self.needs_redraw = true;
            }
            "missing" => {
                self.close_settings();
                self.open_missing_task(project.root);
            }
            "remove" => {
                let outcome = project.without_current();
                let remaining = match &outcome {
                    DraftOutcome::Keep(draft) => draft.commands.len(),
                    DraftOutcome::Save(commands) => commands.len(),
                };
                if self.apply_project_draft(&project.root, outcome) {
                    if let Some(m) = &mut self.settings {
                        m.command = m.command.min(remaining.saturating_sub(1));
                    }
                    self.sync_settings_focus(focused_setting);
                    self.needs_redraw = true;
                }
            }
            _ => {}
        }
    }

    fn save_setting(&mut self, i: usize, value: Option<ConfigValue>) -> Result<(), String> {
        let Some(setting) = SETTINGS.get(i) else {
            return Err("opción de configuración inválida".into());
        };
        let focused_setting = self.focused_setting_idx();
        let result = if setting.table == Some(PROJECT_TABLE) {
            self.save_project_setting(setting.key, value)
        } else if setting.table == Some(PROFILE_TABLE) {
            let Some(ConfigValue::Text(text)) = value else {
                return Err("valor de perfil inválido".into());
            };
            self.save_profile_setting(setting.key, &text)
        } else {
            let value = value_to_save(setting, value);
            self.update_config_file(|texto| match value.as_ref() {
                Some(v) => config::set_value_in(texto, setting.table, setting.key, v),
                None => config::remove_key_in(texto, setting.table, setting.key),
            })
        };
        if result.is_ok() {
            self.sync_settings_focus(focused_setting);
        }
        result
    }

    fn create_profile(&mut self) {
        let view = self.settings_view();
        let name = new_profile_name(&view.profile_names());
        let copy = view.profile.clone();
        if let Err(msg) =
            self.update_config_file(|texto| config::set_profile_in(texto, &name, &copy))
        {
            if self.settings.as_ref().is_none_or(|m| m.error.is_none()) {
                self.toast(msg);
            }
            return;
        }
        if let Some(m) = &mut self.settings {
            m.select_profile(Some(name));
        }
        let new_view = self.settings_view();
        let items = section_items(Section::Agents, &new_view);
        if let Some(pos) = items.iter().position(|&idx| {
            SETTINGS[idx].table == Some(PROFILE_TABLE) && SETTINGS[idx].key == "name"
        }) {
            let name_idx = items[pos];
            if let Some(m) = &mut self.settings {
                m.focus = pos;
                m.reveal = true;
            }
            self.start_settings_edit(name_idx, None);
            if let Some(edit) = self.settings.as_mut().and_then(|m| m.edit.as_mut()) {
                edit.line.select_all();
            }
        }
        self.needs_redraw = true;
    }

    pub(crate) fn press_setting_button(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let Some(has_config_error) = self.settings.as_ref().map(|m| m.error.is_some()) else {
            return;
        };
        if setting_blocked_by_config_error(setting, has_config_error) {
            return;
        }
        let Control::Button { armed, .. } = setting.control else {
            return;
        };
        if armed.is_some() {
            let confirmed = self.settings.as_mut().is_some_and(|m| m.arm_or_confirm(i));
            if !confirmed {
                self.needs_redraw = true;
                return;
            }
        } else if let Some(m) = &mut self.settings {
            m.armed = None;
        }
        if setting.table == Some(PROJECT_TABLE) {
            self.press_project_button(setting.key);
            return;
        }
        if setting.table == Some(EDITOR_TABLE)
            && matches!(setting.key, "install" | "install_lazyvim")
        {
            self.run_editor_install();
            return;
        }
        if setting.table != Some(PROFILE_TABLE) || setting.key != "delete" {
            return;
        }
        let focused_setting = self.focused_setting_idx();
        let name = self.settings_view().profile_name;
        if let Err(msg) = self.update_config_file(|texto| config::remove_profile_in(texto, &name)) {
            if self.settings.as_ref().is_none_or(|m| m.error.is_none()) {
                self.toast(msg);
            }
            return;
        }
        if let Some(m) = &mut self.settings {
            m.select_profile(None);
        }
        if replace_task_profile(&mut self.session, &name, None) > 0 {
            self.schedule_save();
        }
        self.sync_settings_focus(focused_setting);
        self.needs_redraw = true;
    }

    pub(crate) fn toggle_setting(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let view = self.settings_view();
        let next = match setting.control {
            Control::Toggle { get } => Some(ConfigValue::Bool(!get(&view))),
            Control::Limit(spec) => match (spec.get)(&view) {
                Some(_) => None,
                None => Some(ConfigValue::Integer(spec.initial as i64)),
            },
            _ => return,
        };
        if let Err(msg) = self.save_setting(i, next)
            && self.settings.as_ref().is_none_or(|m| m.error.is_none())
        {
            self.toast(msg);
        }
    }

    pub(crate) fn choice_options(&mut self, i: usize) -> Vec<(String, String)> {
        let Some(setting) = SETTINGS.get(i) else {
            return Vec::new();
        };
        let Control::Choice(spec) = setting.control else {
            return Vec::new();
        };
        let view = self.settings_view();
        let current = (spec.get)(&view);
        let base = match spec.options {
            ChoiceOptions::Fixed(pairs) => pairs
                .iter()
                .map(|&(v, label)| (v.to_string(), label.to_string()))
                .collect(),
            ChoiceOptions::Profiles => profile_choice_options(&view),
            ChoiceOptions::RefinerProfiles => labeled_profiles(view.refiner_profiles.clone()),
            ChoiceOptions::ReviewerProfiles => reviewer_choice_options(&view),
            ChoiceOptions::Agents => {
                agent_choice_options(self.launch_specs.keys().map(String::as_str))
            }
            ChoiceOptions::Efforts => effort_choice_options(&view),
            ChoiceOptions::Fonts => {
                let load_fonts = || {
                    hw_render::monospaced_families()
                        .into_iter()
                        .map(|f| (f.clone(), f))
                        .collect()
                };
                match self.settings.as_mut() {
                    Some(m) => m.fonts.get_or_insert_with(load_fonts).clone(),
                    None => load_fonts(),
                }
            }
            ChoiceOptions::Projects => project_choice_options(&view),
            ChoiceOptions::Commands => return command_choice_options(&view),
        };
        with_current_option(base, &current)
    }

    pub(crate) fn step_setting(&mut self, i: usize, delta: i8) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let view = self.settings_view();
        let next_value = if let Some((spec, current)) = number_spec(&setting.control, &view) {
            let next = step_number(current, &spec, delta);
            if next == current {
                return;
            }
            number_value(next, &spec)
        } else if let Control::Choice(spec) = setting.control {
            let current = (spec.get)(&view);
            let options = self.choice_options(i);
            let Some(next) = step_choice(&options, &current, delta) else {
                return;
            };
            ConfigValue::Text(next)
        } else {
            return;
        };
        if let Err(msg) = self.save_setting(i, Some(next_value))
            && self
                .settings
                .as_ref()
                .is_none_or(|m| !setting_blocked_by_config_error(setting, m.error.is_some()))
        {
            self.toast(msg);
        }
    }

    pub(crate) fn activate_setting(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        match setting.control {
            Control::Toggle { .. } | Control::Limit(_) => self.toggle_setting(i),
            Control::Choice(_) => self.open_choice_menu(i),
            Control::Number(_)
            | Control::Text(_)
            | Control::Color(_)
            | Control::Button { .. }
            | Control::Info(_) => {}
        }
    }

    pub(crate) fn open_choice_menu(&mut self, i: usize) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let Some(has_config_error) = self.settings.as_ref().map(|m| m.error.is_some()) else {
            return;
        };
        if setting_blocked_by_config_error(setting, has_config_error) {
            return;
        }
        let Control::Choice(spec) = setting.control else {
            return;
        };
        let view = self.settings_view();
        let current_value = (spec.get)(&view);
        let options = if setting.table == Some(PROFILE_TABLE) && setting.key == "edit" {
            profile_edit_menu_options(&view)
        } else if setting.table == Some(PROJECT_TABLE) && setting.key == "command" {
            command_menu_options(&view)
        } else {
            self.choice_options(i)
        };
        let current = options
            .iter()
            .position(|(v, _)| v == &current_value)
            .unwrap_or(0);
        let scroll = menu_scroll(current, 0, options.len());
        if let Some(m) = &mut self.settings {
            m.menu = Some(ChoiceMenu {
                setting: i,
                options,
                current,
                selected: current,
                scroll,
            });
            m.reveal = true;
            self.needs_redraw = true;
        }
    }

    pub(crate) fn close_choice_menu(&mut self) {
        if let Some(m) = &mut self.settings
            && m.menu.take().is_some()
        {
            self.needs_redraw = true;
        }
    }

    pub(crate) fn choose_menu_item(&mut self, idx: usize) {
        let Some((setting, unchanged, value)) = self
            .settings
            .as_ref()
            .and_then(|m| m.menu.as_ref())
            .and_then(|menu| {
                menu.options
                    .get(idx)
                    .map(|(v, _)| (menu.setting, idx == menu.current, v.clone()))
            })
        else {
            return;
        };
        self.close_choice_menu();
        if SETTINGS.get(setting).is_some_and(|s| {
            s.table == Some(PROFILE_TABLE) && s.key == "edit" && value == NEW_PROFILE_VALUE
        }) {
            self.create_profile();
            return;
        }
        if SETTINGS.get(setting).is_some_and(|s| {
            s.table == Some(PROJECT_TABLE) && s.key == "command" && value == NEW_COMMAND_VALUE
        }) {
            self.create_project_command();
            return;
        }
        if unchanged {
            return;
        }
        if let Err(msg) = self.save_setting(setting, Some(ConfigValue::Text(value)))
            && self.settings.as_ref().is_none_or(|m| {
                SETTINGS
                    .get(setting)
                    .is_none_or(|s| !setting_blocked_by_config_error(s, m.error.is_some()))
            })
        {
            self.toast(msg);
        }
    }

    pub(crate) fn scroll_choice_menu(&mut self, delta: isize) {
        if let Some(menu) = self.settings.as_mut().and_then(|m| m.menu.as_mut()) {
            let max_scroll = menu.options.len().saturating_sub(MENU_ROWS);
            let next = (menu.scroll as isize + delta).clamp(0, max_scroll as isize) as usize;
            if next != menu.scroll {
                menu.scroll = next;
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn start_settings_edit(&mut self, i: usize, typed: Option<&str>) {
        let Some(setting) = SETTINGS.get(i) else {
            return;
        };
        let Some(has_config_error) = self.settings.as_ref().map(|m| m.error.is_some()) else {
            return;
        };
        if setting_blocked_by_config_error(setting, has_config_error) {
            return;
        }
        let view = self.settings_view();
        let current = if let Some((spec, value)) = number_spec(&setting.control, &view) {
            format_number(value, spec.integer)
        } else if let Control::Text(spec) = setting.control {
            (spec.get)(&view)
        } else if let Control::Color(spec) = setting.control {
            (spec.get)(&view).unwrap_or_default()
        } else {
            return;
        };
        let max_len = if setting.table == Some(PROJECT_TABLE) && setting.key == "run" {
            MAX_COMMAND_CHARS
        } else {
            400
        };
        let mut line = LineEdit::new(&current, max_len);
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
        let view = self.settings_view();
        let next_value = if let Some((spec, current)) = SETTINGS
            .get(setting_idx)
            .and_then(|s| number_spec(&s.control, &view))
        {
            let value = match parse_number(&text, &spec) {
                Ok(v) => v,
                Err(msg) => {
                    self.set_settings_edit_error(msg);
                    return false;
                }
            };
            if value == current {
                self.clear_settings_edit();
                return true;
            }
            Some(number_value(value, &spec))
        } else if let Some(Control::Text(spec)) = SETTINGS.get(setting_idx).map(|s| &s.control) {
            let trimmed = text.trim();
            if let Err(msg) = (spec.check)(trimmed) {
                self.set_settings_edit_error(msg.to_string());
                return false;
            }
            if trimmed == (spec.get)(&view) {
                self.clear_settings_edit();
                return true;
            }
            Some(ConfigValue::Text(trimmed.to_string()))
        } else if let Some(Control::Color(spec)) = SETTINGS.get(setting_idx).map(|s| &s.control) {
            let value = match color_value(&text) {
                Ok(v) => v,
                Err(msg) => {
                    self.set_settings_edit_error(msg.to_string());
                    return false;
                }
            };
            if value == (spec.get)(&view) {
                self.clear_settings_edit();
                return true;
            }
            value.map(ConfigValue::Text)
        } else {
            self.clear_settings_edit();
            return true;
        };
        match self.save_setting(setting_idx, next_value) {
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
        let Some(section) = self.settings.as_ref().map(|m| m.section) else {
            return;
        };
        let count = section_items(section, &self.settings_view()).len() + 1;
        if let Some(m) = &mut self.settings {
            let next = step_focus(m.focus, count, delta);
            m.set_focus(next);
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
        if self.settings.as_ref().is_some_and(|m| m.menu.is_some()) {
            match decide_menu_input(mods, key, text, &self.keymap) {
                MenuDecision::Move(delta) => {
                    if let Some(menu) = self.settings.as_mut().and_then(|m| m.menu.as_mut()) {
                        let len = menu.options.len();
                        menu.selected = step_menu_selection(menu.selected, len, delta);
                        menu.scroll = menu_scroll(menu.selected, menu.scroll, len);
                        self.needs_redraw = true;
                    }
                }
                MenuDecision::Page(delta) => {
                    if let Some(menu) = self.settings.as_mut().and_then(|m| m.menu.as_mut()) {
                        let len = menu.options.len();
                        let next = if delta < 0 {
                            menu.selected.saturating_sub(MENU_ROWS)
                        } else {
                            (menu.selected + MENU_ROWS).min(len.saturating_sub(1))
                        };
                        if next != menu.selected {
                            menu.selected = next;
                            menu.scroll = menu_scroll(menu.selected, menu.scroll, len);
                            self.needs_redraw = true;
                        }
                    }
                }
                MenuDecision::Home => {
                    if let Some(menu) = self.settings.as_mut().and_then(|m| m.menu.as_mut()) {
                        let len = menu.options.len();
                        menu.selected = 0;
                        menu.scroll = menu_scroll(menu.selected, menu.scroll, len);
                        self.needs_redraw = true;
                    }
                }
                MenuDecision::End => {
                    if let Some(menu) = self.settings.as_mut().and_then(|m| m.menu.as_mut()) {
                        let len = menu.options.len();
                        menu.selected = len.saturating_sub(1);
                        menu.scroll = menu_scroll(menu.selected, menu.scroll, len);
                        self.needs_redraw = true;
                    }
                }
                MenuDecision::Jump(ch) => {
                    if let Some(menu) = self.settings.as_mut().and_then(|m| m.menu.as_mut())
                        && let Some(next) = menu_jump_by_char(&menu.options, menu.selected, ch)
                    {
                        let len = menu.options.len();
                        menu.selected = next;
                        menu.scroll = menu_scroll(menu.selected, menu.scroll, len);
                        self.needs_redraw = true;
                    }
                }
                MenuDecision::Commit => {
                    if let Some(selected) = self
                        .settings
                        .as_ref()
                        .and_then(|m| m.menu.as_ref())
                        .map(|menu| menu.selected)
                    {
                        self.choose_menu_item(selected);
                    }
                }
                MenuDecision::Cancel => self.close_choice_menu(),
                MenuDecision::CloseModal => self.close_settings(),
                MenuDecision::Quit => self.action(Action::Quit, el),
                MenuDecision::Ignore => {}
            }
            return;
        }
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
        if self
            .settings
            .as_ref()
            .is_some_and(|m| m.section == Section::Shortcuts)
        {
            if let Some(k) = key {
                match decide_shortcuts_section_input(mods, k, &self.keymap) {
                    ShortcutsSectionDecision::CloseModal => self.close_settings(),
                    ShortcutsSectionDecision::Section(delta) => {
                        self.select_settings_section(Section::Shortcuts.step(delta));
                    }
                    ShortcutsSectionDecision::Scroll(steps) => {
                        self.scroll_settings(SCROLL_STEP_PT * steps as f32);
                    }
                    ShortcutsSectionDecision::OpenConfig => self.action(Action::OpenConfig, el),
                    ShortcutsSectionDecision::Quit => self.action(Action::Quit, el),
                    ShortcutsSectionDecision::Ignore => {}
                }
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
                    let items = section_items(section, &self.settings_view());
                    if let Some(&setting_idx) = items.get(focus)
                        && matches!(
                            SETTINGS[setting_idx].control,
                            Control::Number(_) | Control::Limit(_) | Control::Choice(_)
                        )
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
                    let items = section_items(section, &self.settings_view());
                    if let Some(&setting_idx) = items.get(focus) {
                        if matches!(
                            SETTINGS[setting_idx].control,
                            Control::Number(_) | Control::Text(_) | Control::Color(_)
                        ) {
                            self.start_settings_edit(setting_idx, None);
                        } else if matches!(SETTINGS[setting_idx].control, Control::Button { .. }) {
                            self.press_setting_button(setting_idx);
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
            let view = self.settings_view();
            let items = section_items(section, &view);
            if let Some(&setting_idx) = items.get(focus)
                && number_spec(&SETTINGS[setting_idx].control, &view).is_some()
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
        assert_eq!(Section::ALL.len(), 8);
        assert_eq!(Section::Agents.step(1), Section::Tasks);
        assert_eq!(Section::Tasks.step(1), Section::Projects);
        assert_eq!(Section::Projects.step(1), Section::Editor);
        assert_eq!(Section::Editor.step(1), Section::Appearance);
        assert_eq!(Section::Appearance.step(1), Section::Alerts);
        assert_eq!(Section::Alerts.step(1), Section::Shortcuts);
        assert_eq!(Section::Shortcuts.step(1), Section::General);
        assert_eq!(Section::General.step(1), Section::Agents);
        assert_eq!(Section::Agents.step(-1), Section::General);
        assert_eq!(Section::General.step(-1), Section::Shortcuts);
        assert_eq!(Section::Shortcuts.step(-1), Section::Alerts);
        assert_eq!(Section::Appearance.step(-1), Section::Editor);
        assert_eq!(Section::Editor.step(-1), Section::Projects);
        assert_eq!(Section::Projects.step(-1), Section::Tasks);
        assert_eq!(Section::Projects.title(), "Proyectos");
        assert_eq!(Section::Editor.title(), "Editor");
        assert_eq!(Section::Shortcuts.title(), "Atajos");
    }

    #[test]
    fn toda_seccion_tiene_opciones_y_toda_opcion_aparece_una_vez() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse("[profiles.rapido]\nagent = \"claude\"\n").unwrap();
        let view = SettingsView::new(cfg, &specs, Some("rapido"));
        let mut counts = vec![0usize; SETTINGS.len()];
        for section in Section::ALL {
            let items = section_items(section, &view);
            if section == Section::Shortcuts {
                assert!(items.is_empty());
                continue;
            }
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
            if SETTINGS[idx].table == Some(PROJECT_TABLE)
                || (SETTINGS[idx].table == Some(EDITOR_TABLE)
                    && matches!(SETTINGS[idx].key, "install" | "install_lazyvim"))
            {
                continue;
            }
            assert_eq!(
                count, 1,
                "la opción {} apareció {count} veces",
                SETTINGS[idx].key
            );
        }
    }

    #[test]
    fn decide_shortcuts_section_input_maneja_scroll_config_y_cambio_de_seccion() {
        let km = Keymap::new(&std::collections::BTreeMap::new());
        assert_eq!(
            decide_shortcuts_section_input(0, "up", &km),
            ShortcutsSectionDecision::Scroll(-1)
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "down", &km),
            ShortcutsSectionDecision::Scroll(1)
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "pageup", &km),
            ShortcutsSectionDecision::Scroll(-10)
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "pagedown", &km),
            ShortcutsSectionDecision::Scroll(10)
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "tab", &km),
            ShortcutsSectionDecision::Ignore
        );
        assert_eq!(
            decide_shortcuts_section_input(keys::MOD_SHIFT, "tab", &km),
            ShortcutsSectionDecision::Ignore
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "enter", &km),
            ShortcutsSectionDecision::OpenConfig
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "space", &km),
            ShortcutsSectionDecision::OpenConfig
        );
        assert_eq!(
            decide_shortcuts_section_input(0, " ", &km),
            ShortcutsSectionDecision::OpenConfig
        );
        assert_eq!(
            decide_shortcuts_section_input(keys::MOD_CMD, "up", &km),
            ShortcutsSectionDecision::Section(-1)
        );
        assert_eq!(
            decide_shortcuts_section_input(keys::MOD_CMD, "down", &km),
            ShortcutsSectionDecision::Section(1)
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "escape", &km),
            ShortcutsSectionDecision::CloseModal
        );
        assert_eq!(
            decide_shortcuts_section_input(keys::MOD_CMD, ",", &km),
            ShortcutsSectionDecision::CloseModal
        );
        assert_eq!(
            decide_shortcuts_section_input(keys::MOD_CMD, "q", &km),
            ShortcutsSectionDecision::Quit
        );
        assert_eq!(
            decide_shortcuts_section_input(0, "left", &km),
            ShortcutsSectionDecision::Ignore
        );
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
                    let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
                    assert_eq!(get(&view), v, "clave {} con valor {v}", s.key);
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
            if s.table == Some(PROJECT_TABLE) {
                continue;
            }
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
                let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
                assert_eq!((spec.get)(&view), v, "clave {} con valor {v}", s.key);
            }

            if s.key != "scrollback" {
                let under = number_value(spec.min - 1.0, &spec);
                let nuevo = config::set_value_in(Config::TEMPLATE, s.table, s.key, &under)
                    .unwrap_or_else(|e| panic!("set_value_in min-1 falló para {}: {e}", s.key));
                let parsed = Config::parse(&nuevo)
                    .unwrap_or_else(|e| panic!("Config::parse min-1 falló para {}: {e}", s.key));
                let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
                assert_eq!((spec.get)(&view), spec.min, "clave {} con min - 1", s.key);
            }

            let over = number_value(spec.max + 1.0, &spec);
            let nuevo = config::set_value_in(Config::TEMPLATE, s.table, s.key, &over)
                .unwrap_or_else(|e| panic!("set_value_in max+1 falló para {}: {e}", s.key));
            let parsed = Config::parse(&nuevo)
                .unwrap_or_else(|e| panic!("Config::parse max+1 falló para {}: {e}", s.key));
            let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
            assert_eq!((spec.get)(&view), spec.max, "clave {} con max + 1", s.key);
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
            if matches!(s.table, Some(PROFILE_TABLE | PROJECT_TABLE)) {
                continue;
            }
            let Control::Text(spec) = s.control else {
                continue;
            };
            count += 1;
            let valores: &[&str] = match s.key {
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
                let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
                assert_eq!((spec.get)(&view), v, "clave {} con valor {v:?}", s.key);
            }
        }
        assert_eq!(count, 4);
    }

    #[test]
    fn agent_choice_options_pone_claude_primero_y_ordena_el_resto_por_etiqueta() {
        let registry = hw_term::agents::Registry::bundled();
        let options = agent_choice_options(registry.names());
        assert_eq!(
            options.first(),
            Some(&("claude".to_string(), "Claude".to_string()))
        );
        let rest = &options[1..];
        assert!(!rest.is_empty());
        for (value, label) in &options {
            assert_eq!(label, &hw_core::agent::display_name(value));
        }
        for pair in rest.windows(2) {
            assert!(
                pair[0].1.to_lowercase() <= pair[1].1.to_lowercase(),
                "orden incorrecto: {:?} antes de {:?}",
                pair[0],
                pair[1]
            );
        }

        let custom = agent_choice_options(["opencode", "mi-agente", "claude", "aider"]);
        assert_eq!(
            custom,
            vec![
                ("claude".to_string(), "Claude".to_string()),
                ("aider".to_string(), "Aider".to_string()),
                ("mi-agente".to_string(), "Mi-agente".to_string()),
                ("opencode".to_string(), "OpenCode".to_string()),
            ]
        );
    }

    #[test]
    fn with_current_option_agrega_valor_ausente_al_principio() {
        let base = vec![
            ("pane".to_string(), "La del pane enfocado".to_string()),
            ("project".to_string(), "La raíz del proyecto".to_string()),
        ];
        assert_eq!(with_current_option(base.clone(), "project"), base);
        assert_eq!(
            with_current_option(base, "custom"),
            vec![
                ("custom".to_string(), "custom".to_string()),
                ("pane".to_string(), "La del pane enfocado".to_string()),
                ("project".to_string(), "La raíz del proyecto".to_string()),
            ]
        );
    }

    #[test]
    fn step_choice_avanza_y_retrocede_sin_vuelta() {
        let options = vec![
            ("none".to_string(), "No".to_string()),
            ("left".to_string(), "Solo la izquierda".to_string()),
            ("right".to_string(), "Solo la derecha".to_string()),
            ("both".to_string(), "Las dos".to_string()),
        ];
        assert_eq!(step_choice(&options, "none", -1), None);
        assert_eq!(step_choice(&options, "none", 1), Some("left".to_string()));
        assert_eq!(step_choice(&options, "left", -1), Some("none".to_string()));
        assert_eq!(step_choice(&options, "left", 1), Some("right".to_string()));
        assert_eq!(step_choice(&options, "both", -1), Some("right".to_string()));
        assert_eq!(step_choice(&options, "both", 1), None);
        assert_eq!(step_choice(&options, "desconocido", 1), None);
    }

    #[test]
    fn choice_label_resuelve_sin_disco() {
        let view = SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let fixed = ChoiceSpec {
            get: |_| String::new(),
            options: ChoiceOptions::Fixed(&[("none", "No"), ("both", "Las dos")]),
        };
        assert_eq!(choice_label(&fixed, "none", &view), "No");
        assert_eq!(choice_label(&fixed, "both", &view), "Las dos");
        assert_eq!(choice_label(&fixed, "otro", &view), "otro");

        let agents = ChoiceSpec {
            get: |_| String::new(),
            options: ChoiceOptions::Agents,
        };
        assert_eq!(choice_label(&agents, "claude", &view), "Claude");
        assert_eq!(choice_label(&agents, "mi-agente", &view), "Mi-agente");

        let fonts = ChoiceSpec {
            get: |_| String::new(),
            options: ChoiceOptions::Fonts,
        };
        assert_eq!(choice_label(&fonts, "Menlo", &view), "Menlo");
    }

    #[test]
    fn opciones_fijas_van_y_vuelven_por_template_y_get() {
        let mut count = 0usize;
        for s in &SETTINGS {
            let Control::Choice(spec) = s.control else {
                continue;
            };
            let ChoiceOptions::Fixed(pairs) = spec.options else {
                continue;
            };
            count += 1;
            for &(v, _) in pairs {
                let nuevo = config::set_value_in(
                    Config::TEMPLATE,
                    s.table,
                    s.key,
                    &ConfigValue::Text(v.to_string()),
                )
                .unwrap_or_else(|e| panic!("set_value_in falló para {} = {v:?}: {e}", s.key));
                let parsed = Config::parse(&nuevo)
                    .unwrap_or_else(|e| panic!("Config::parse falló para {} = {v:?}: {e}", s.key));
                let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
                assert_eq!((spec.get)(&view), v, "clave {} con valor {v:?}", s.key);
            }
        }
        assert_eq!(count, 3);
    }

    #[test]
    fn menu_scroll_mantiene_seleccion_visible() {
        assert_eq!(menu_scroll(0, 0, 0), 0);
        assert_eq!(menu_scroll(0, 0, 5), 0);
        assert_eq!(menu_scroll(4, 3, 5), 0);
        assert_eq!(menu_scroll(0, 0, 20), 0);
        assert_eq!(menu_scroll(7, 0, 20), 0);
        assert_eq!(menu_scroll(8, 0, 20), 1);
        assert_eq!(menu_scroll(19, 0, 20), 12);
        assert_eq!(menu_scroll(19, 15, 20), 12);
        assert_eq!(menu_scroll(5, 10, 20), 5);
        assert_eq!(menu_scroll(5, 5, 20), 5);
        assert_eq!(menu_scroll(12, 5, 20), 5);
        assert_eq!(menu_scroll(13, 5, 20), 6);
        assert_eq!(menu_scroll(0, 12, 20), 0);
    }

    #[test]
    fn step_menu_selection_da_la_vuelta_en_ambos_extremos() {
        assert_eq!(step_menu_selection(0, 4, 1), 1);
        assert_eq!(step_menu_selection(3, 4, 1), 0);
        assert_eq!(step_menu_selection(0, 4, -1), 3);
        assert_eq!(step_menu_selection(2, 4, -1), 1);
        assert_eq!(step_menu_selection(0, 1, 1), 0);
        assert_eq!(step_menu_selection(0, 1, -1), 0);
        assert_eq!(step_menu_selection(0, 0, 1), 0);
    }

    #[test]
    fn menu_jump_by_char_salta_con_vuelta_y_sin_mayusculas() {
        let options = vec![
            ("none".to_string(), "No".to_string()),
            ("left".to_string(), "Solo la izquierda".to_string()),
            ("right".to_string(), "Solo la derecha".to_string()),
            ("both".to_string(), "Las dos".to_string()),
            ("3270".to_string(), "3270 Nerd Font".to_string()),
        ];
        assert_eq!(menu_jump_by_char(&options, 0, 's'), Some(1));
        assert_eq!(menu_jump_by_char(&options, 1, 's'), Some(2));
        assert_eq!(menu_jump_by_char(&options, 2, 'S'), Some(1));
        assert_eq!(menu_jump_by_char(&options, 0, 'l'), Some(3));
        assert_eq!(menu_jump_by_char(&options, 3, 'L'), Some(3));
        assert_eq!(menu_jump_by_char(&options, 0, '3'), Some(4));
        assert_eq!(menu_jump_by_char(&options, 4, 'n'), Some(0));
        assert_eq!(menu_jump_by_char(&options, 0, 'z'), None);
        assert_eq!(menu_jump_by_char(&[], 0, 'a'), None);
    }

    #[test]
    fn decide_menu_input_clasifica_teclas_de_la_lista() {
        let km = Keymap::new(&std::collections::BTreeMap::new());
        assert_eq!(
            decide_menu_input(0, Some("up"), None, &km),
            MenuDecision::Move(-1)
        );
        assert_eq!(
            decide_menu_input(0, Some("down"), None, &km),
            MenuDecision::Move(1)
        );
        assert_eq!(
            decide_menu_input(0, Some("pageup"), None, &km),
            MenuDecision::Page(-1)
        );
        assert_eq!(
            decide_menu_input(0, Some("pagedown"), None, &km),
            MenuDecision::Page(1)
        );
        assert_eq!(
            decide_menu_input(0, Some("home"), None, &km),
            MenuDecision::Home
        );
        assert_eq!(
            decide_menu_input(0, Some("end"), None, &km),
            MenuDecision::End
        );
        assert_eq!(
            decide_menu_input(0, Some("enter"), None, &km),
            MenuDecision::Commit
        );
        assert_eq!(
            decide_menu_input(0, Some("space"), Some(" "), &km),
            MenuDecision::Commit
        );
        assert_eq!(
            decide_menu_input(0, Some("escape"), None, &km),
            MenuDecision::Cancel
        );
        assert_eq!(
            decide_menu_input(0, Some("tab"), Some("\t"), &km),
            MenuDecision::Cancel
        );
        assert_eq!(
            decide_menu_input(keys::MOD_SHIFT, Some("tab"), None, &km),
            MenuDecision::Cancel
        );
        assert_eq!(
            decide_menu_input(keys::MOD_CMD, Some(","), None, &km),
            MenuDecision::CloseModal
        );
        assert_eq!(
            decide_menu_input(keys::MOD_CMD, Some("q"), None, &km),
            MenuDecision::Quit
        );
        assert_eq!(
            decide_menu_input(0, Some("m"), Some("m"), &km),
            MenuDecision::Jump('m')
        );
        assert_eq!(
            decide_menu_input(keys::MOD_SHIFT, Some("m"), Some("M"), &km),
            MenuDecision::Jump('M')
        );
        assert_eq!(
            decide_menu_input(0, Some("3"), Some("3"), &km),
            MenuDecision::Jump('3')
        );
        assert_eq!(
            decide_menu_input(0, Some("left"), None, &km),
            MenuDecision::Ignore
        );
        assert_eq!(
            decide_menu_input(keys::MOD_CMD, Some("m"), Some("m"), &km),
            MenuDecision::Ignore
        );
        assert_eq!(
            decide_menu_input(0, None, Some("-"), &km),
            MenuDecision::Ignore
        );
    }

    fn limit_setting() -> (&'static Setting, LimitSpec) {
        let view = SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let items = section_items(Section::Tasks, &view);
        let idx = items
            .into_iter()
            .find(|&i| SETTINGS[i].key == "max_agent_tasks")
            .expect("max_agent_tasks en Tasks");
        let setting = &SETTINGS[idx];
        assert_eq!(setting.table, Some("tasks"));
        let Control::Limit(spec) = setting.control else {
            panic!("max_agent_tasks no es Control::Limit");
        };
        (setting, spec)
    }

    #[test]
    fn limit_encender_y_apagar_sobre_template() {
        let (s, spec) = limit_setting();
        let base = SettingsView::new(
            Config::parse(Config::TEMPLATE).unwrap(),
            &LaunchSpecs::default(),
            None,
        );
        assert_eq!((spec.get)(&base), None);
        assert!(number_spec(&s.control, &base).is_none());

        let on1 = config::set_value_in(
            Config::TEMPLATE,
            s.table,
            s.key,
            &ConfigValue::Integer(spec.initial as i64),
        )
        .unwrap();
        let parsed_on1 =
            SettingsView::new(Config::parse(&on1).unwrap(), &LaunchSpecs::default(), None);
        assert_eq!((spec.get)(&parsed_on1), Some(spec.initial));
        let (ns, val) = number_spec(&s.control, &parsed_on1).unwrap();
        assert_eq!(val, spec.initial as f32);
        assert!(ns.integer);
        assert_eq!(ns.step, 1.0);

        let off1 = config::remove_key_in(&on1, s.table, s.key).unwrap();
        let parsed_off1 =
            SettingsView::new(Config::parse(&off1).unwrap(), &LaunchSpecs::default(), None);
        assert_eq!((spec.get)(&parsed_off1), None);
        assert!(number_spec(&s.control, &parsed_off1).is_none());

        let on2 = config::set_value_in(
            &off1,
            s.table,
            s.key,
            &ConfigValue::Integer(spec.initial as i64),
        )
        .unwrap();
        let parsed_on2 =
            SettingsView::new(Config::parse(&on2).unwrap(), &LaunchSpecs::default(), None);
        assert_eq!((spec.get)(&parsed_on2), Some(spec.initial));
        assert_eq!(on2.lines().count(), on1.lines().count());
    }

    #[test]
    fn limit_con_valor_escrito_muestra_ese_valor() {
        let (s, spec) = limit_setting();
        let view = SettingsView::new(
            Config::parse("[tasks]\nmax_agent_tasks = 3\n").unwrap(),
            &LaunchSpecs::default(),
            None,
        );
        assert_eq!((spec.get)(&view), Some(3));
        let (ns, val) = number_spec(&s.control, &view).unwrap();
        assert_eq!(val, 3.0);
        assert_eq!(format_number(val, ns.integer), "3");
    }

    #[test]
    fn limit_respeta_rango_y_paso_entero() {
        let (s, spec) = limit_setting();
        let view = SettingsView::new(
            Config::parse("[tasks]\nmax_agent_tasks = 5\n").unwrap(),
            &LaunchSpecs::default(),
            None,
        );
        let (ns, _) = number_spec(&s.control, &view).unwrap();
        assert_eq!(ns.min, 0.0);
        assert_eq!(ns.max, 99.0);
        assert_eq!(ns.step, 1.0);
        assert!(ns.integer);

        assert_eq!(parse_number("0", &ns), Ok(0.0));
        assert_eq!(parse_number("99", &ns), Ok(99.0));
        assert_eq!(parse_number("-1", &ns), Err("Entre 0 y 99".to_string()));
        assert_eq!(parse_number("100", &ns), Err("Entre 0 y 99".to_string()));
        assert_eq!(
            parse_number("3.5", &ns),
            Err("Escribe un número entero".to_string())
        );

        assert_eq!(step_number(0.0, &ns, -1), 0.0);
        assert_eq!(step_number(0.0, &ns, 1), 1.0);
        assert_eq!(step_number(99.0, &ns, 1), 99.0);
        assert_eq!(step_number(99.0, &ns, -1), 98.0);

        for v in [spec.min, spec.initial, spec.max] {
            let cv = number_value(v as f32, &ns);
            assert_eq!(cv, ConfigValue::Integer(v as i64));
            let nuevo = config::set_value_in(Config::TEMPLATE, s.table, s.key, &cv).unwrap();
            let parsed = SettingsView::new(
                Config::parse(&nuevo).unwrap(),
                &LaunchSpecs::default(),
                None,
            );
            assert_eq!((spec.get)(&parsed), Some(v));
        }
    }

    #[test]
    fn color_value_normaliza_acepta_vacio_y_rechaza_invalidos() {
        assert_eq!(color_value(""), Ok(None));
        assert_eq!(color_value("   \t\n "), Ok(None));
        assert_eq!(color_value("#61afef"), Ok(Some("#61afef".to_string())));
        assert_eq!(color_value("#61AFEF"), Ok(Some("#61afef".to_string())));
        assert_eq!(color_value("61afef"), Ok(Some("#61afef".to_string())));
        assert_eq!(color_value("  61AFEF  "), Ok(Some("#61afef".to_string())));
        assert_eq!(color_value("00aAbB"), Ok(Some("#00aabb".to_string())));

        let err = Err("Escribe un color como #61afef");
        assert_eq!(color_value("#12345"), err);
        assert_eq!(color_value("#1234567"), err);
        assert_eq!(color_value("#gggggg"), err);
        assert_eq!(color_value("+12345"), err);
        assert_eq!(color_value("#"), err);
        assert_eq!(color_value("##123456"), err);
        assert_eq!(color_value("12345"), err);
    }

    #[test]
    fn colores_van_y_vuelven_en_template_y_theme_apply_toma_el_guardado() {
        let default_view = SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let appearance_keys: Vec<&str> = section_items(Section::Appearance, &default_view)
            .into_iter()
            .map(|i| SETTINGS[i].key)
            .collect();
        let sw_pos = appearance_keys
            .iter()
            .position(|&k| k == "sidebar_width")
            .unwrap();
        assert_eq!(
            &appearance_keys[sw_pos + 1..sw_pos + 5],
            &["background", "foreground", "accent", "animations"]
        );

        let base = SettingsView::new(
            Config::parse(Config::TEMPLATE).unwrap(),
            &LaunchSpecs::default(),
            None,
        );
        let default_theme = Theme::one_dark();
        let mut count = 0usize;
        for s in &SETTINGS {
            let Control::Color(spec) = s.control else {
                continue;
            };
            count += 1;
            assert_eq!(s.section, Section::Appearance);
            assert_eq!(s.table, Some("colors"));
            assert_eq!((spec.get)(&base), None);

            let saved = config::set_value_in(
                Config::TEMPLATE,
                s.table,
                s.key,
                &ConfigValue::Text("#112233".to_string()),
            )
            .unwrap_or_else(|e| panic!("set_value_in falló para {}: {e}", s.key));
            let parsed = SettingsView::new(
                Config::parse(&saved)
                    .unwrap_or_else(|e| panic!("Config::parse falló para {}: {e}", s.key)),
                &LaunchSpecs::default(),
                None,
            );
            assert_eq!((spec.get)(&parsed), Some("#112233".to_string()));

            let mut applied = Theme::one_dark();
            applied.apply(&parsed.colors);
            assert_eq!(
                (spec.default)(&applied),
                Color::hex(0x112233),
                "Theme::apply no tomó {}",
                s.key
            );

            let removed = config::remove_key_in(&saved, s.table, s.key)
                .unwrap_or_else(|e| panic!("remove_key_in falló para {}: {e}", s.key));
            let parsed_removed = SettingsView::new(
                Config::parse(&removed)
                    .unwrap_or_else(|e| panic!("Config::parse tras quitar {}: {e}", s.key)),
                &LaunchSpecs::default(),
                None,
            );
            assert_eq!((spec.get)(&parsed_removed), None);

            let mut restored = Theme::one_dark();
            restored.apply(&parsed_removed.colors);
            assert_eq!((spec.default)(&restored), (spec.default)(&default_theme));
        }
        assert_eq!(count, 3);
    }

    #[test]
    fn settings_view_resuelve_perfil_y_efforts() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            "[profiles.rapido]\nagent = \"claude\"\nargs = \"--model haiku --effort low --verbose\"\n\n[profiles.otro]\nagent = \"sin-spec\"\n",
        )
        .unwrap();

        let rapido = SettingsView::new(cfg.clone(), &specs, Some("rapido"));
        assert_eq!(rapido.profile_name, "rapido");
        assert_eq!(rapido.profile.agent, "claude");
        assert_eq!(rapido.profile.model, "haiku");
        assert_eq!(rapido.profile.effort, "low");
        assert_eq!(rapido.profile.args, "--verbose");
        assert!(!rapido.efforts.is_empty());

        let sin_spec = SettingsView::new(cfg, &specs, Some("otro"));
        assert_eq!(sin_spec.profile_name, "otro");
        assert_eq!(sin_spec.profile.agent, "sin-spec");
        assert!(sin_spec.efforts.is_empty());
    }

    #[test]
    fn el_aviso_del_agente_solo_se_ve_en_su_fila() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse("[profiles.pi]\nagent = \"pi\"\n").unwrap();
        let con_aviso = |view: &SettingsView| {
            section_items(Section::Agents, view)
                .into_iter()
                .filter(|&i| view.warning_for(&SETTINGS[i]).is_some())
                .map(|i| SETTINGS[i].key)
                .collect::<Vec<_>>()
        };

        let pi = SettingsView::new(cfg.clone(), &specs, Some("pi"));
        assert_eq!(con_aviso(&pi), vec!["agent"]);
        let claude = SettingsView::new(cfg, &specs, None);
        assert!(con_aviso(&claude).is_empty());
    }

    #[test]
    fn switch_agent_recuerda_valores_por_agente() {
        let mut memory = BTreeMap::new();
        let claude = Profile {
            agent: "claude".into(),
            model: "opus".into(),
            effort: "high".into(),
            args: "--verbose".into(),
        };

        let codex = switch_agent(&claude, "codex", &mut memory);
        assert_eq!(
            codex,
            Profile {
                agent: "codex".into(),
                model: String::new(),
                effort: String::new(),
                args: String::new(),
            }
        );

        let codex_editado = Profile {
            agent: "codex".into(),
            model: "o3".into(),
            effort: "medium".into(),
            args: "--full-auto".into(),
        };
        let vuelta_claude = switch_agent(&codex_editado, "claude", &mut memory);
        assert_eq!(vuelta_claude, claude);

        let vuelta_codex = switch_agent(&vuelta_claude, "codex", &mut memory);
        assert_eq!(vuelta_codex, codex_editado);
    }

    #[test]
    fn etiquetas_y_opciones_de_profiles_y_efforts() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            "[profiles.zeta]\nagent = \"claude\"\n\n[profiles.alfa]\nagent = \"claude\"\n",
        )
        .unwrap();
        let view = SettingsView::new(cfg, &specs, None);

        let profiles_spec = ChoiceSpec {
            get: |_| String::new(),
            options: ChoiceOptions::Profiles,
        };
        assert_eq!(
            choice_label(&profiles_spec, DEFAULT_PROFILE, &view),
            "Predeterminado"
        );
        assert_eq!(choice_label(&profiles_spec, "rapido", &view), "rapido");

        let efforts_spec = ChoiceSpec {
            get: |_| String::new(),
            options: ChoiceOptions::Efforts,
        };
        assert_eq!(choice_label(&efforts_spec, "", &view), "El del agente");
        assert_eq!(choice_label(&efforts_spec, "xhigh", &view), "xhigh");

        assert_eq!(
            profile_choice_options(&view),
            vec![
                (DEFAULT_PROFILE.to_string(), "Predeterminado".to_string()),
                ("alfa".to_string(), "alfa".to_string()),
                ("zeta".to_string(), "zeta".to_string()),
            ]
        );

        let efforts = effort_choice_options(&view);
        assert_eq!(
            efforts.first(),
            Some(&(String::new(), "El del agente".to_string()))
        );
        let expected_tail: Vec<(String, String)> = view
            .efforts
            .iter()
            .map(|e| (e.clone(), e.clone()))
            .collect();
        assert_eq!(&efforts[1..], expected_tail.as_slice());
    }

    #[test]
    fn check_model_valida_vacio_espacios_y_guion_inicial() {
        assert_eq!(check_model(""), Ok(()));
        assert_eq!(check_model("opus"), Ok(()));
        assert_eq!(check_model("claude-sonnet-4-6"), Ok(()));
        assert_eq!(check_model("gpt-5.4"), Ok(()));

        let err = Err("Escribe el nombre del modelo, sin espacios");
        assert_eq!(check_model("-opus"), err);
        assert_eq!(check_model("-"), err);
        assert_eq!(check_model("claude opus"), err);
        assert_eq!(check_model("opus\tfast"), err);
    }

    #[test]
    fn filas_de_perfil_leen_de_view_y_esfuerzo_respeta_visibilidad() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            "[profiles.rapido]\nagent = \"claude\"\nmodel = \"sonnet\"\neffort = \"low\"\nargs = \"--verbose\"\n\n[profiles.sin_esfuerzo]\nagent = \"sin-spec\"\n\n[profiles.con_esfuerzo]\nagent = \"sin-spec\"\neffort = \"high\"\n",
        )
        .unwrap();

        let view = SettingsView::new(cfg.clone(), &specs, Some("rapido"));
        let agent_items = section_items(Section::Agents, &view);
        let keys: Vec<&str> = agent_items.iter().map(|&i| SETTINGS[i].key).collect();
        assert_eq!(
            keys,
            vec![
                "task",
                "refiner",
                "reviewer",
                "edit",
                "name",
                "agent",
                "model",
                "effort",
                "args",
                "delete",
                "resume_agents",
                "allow_task_commands",
                "confirm_close_working",
            ]
        );

        for &idx in &agent_items {
            let s = &SETTINGS[idx];
            if s.table != Some(PROFILE_TABLE) {
                continue;
            }
            if s.key == "delete" {
                assert!(matches!(
                    s.control,
                    Control::Button {
                        label: "Borrar",
                        armed: Some("Borrar de verdad"),
                    }
                ));
                continue;
            }
            let got = match &s.control {
                Control::Choice(spec) => (spec.get)(&view),
                Control::Text(spec) => (spec.get)(&view),
                _ => panic!("control inesperado en {}", s.key),
            };
            let expected = match s.key {
                "edit" | "name" => "rapido",
                "agent" => "claude",
                "model" => "sonnet",
                "effort" => "low",
                "args" => "--verbose",
                other => panic!("clave de perfil inesperada: {other}"),
            };
            assert_eq!(got, expected, "clave {}", s.key);
        }

        let sin_esfuerzo = SettingsView::new(cfg.clone(), &specs, Some("sin_esfuerzo"));
        let keys_sin: Vec<&str> = section_items(Section::Agents, &sin_esfuerzo)
            .into_iter()
            .map(|i| SETTINGS[i].key)
            .collect();
        assert!(!keys_sin.contains(&"effort"));

        let con_esfuerzo = SettingsView::new(cfg, &specs, Some("con_esfuerzo"));
        let keys_con: Vec<&str> = section_items(Section::Agents, &con_esfuerzo)
            .into_iter()
            .map(|i| SETTINGS[i].key)
            .collect();
        assert!(keys_con.contains(&"effort"));
    }

    #[test]
    fn escribir_model_en_predeterminado_migra_agent_args_y_limpia_tasks() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let texto = "[tasks]\nagent = \"claude\"\nagent_args = \"--model opus --effort xhigh\"\nworktree = true\n";
        let cfg = Config::parse(texto).unwrap();
        let view = SettingsView::new(cfg, &specs, None);

        let nuevo = set_profile_setting_in(texto, &view, "model", "sonnet").unwrap();
        let parsed = Config::parse(&nuevo).unwrap();
        assert_eq!(
            parsed.profiles.get(DEFAULT_PROFILE),
            Some(&Profile {
                agent: "claude".into(),
                model: "sonnet".into(),
                effort: "xhigh".into(),
                args: String::new(),
            })
        );

        let mut in_tasks = false;
        let mut tasks_lines = Vec::new();
        for line in nuevo.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                in_tasks = trimmed == "[tasks]";
                continue;
            }
            if in_tasks {
                tasks_lines.push(trimmed);
            }
        }
        assert!(tasks_lines.iter().any(|l| l.starts_with("worktree =")));
        assert!(!tasks_lines.iter().any(|l| l.starts_with("agent =")));
        assert!(!tasks_lines.iter().any(|l| l.starts_with("agent_args =")));
    }

    #[test]
    fn new_profile_name_elige_el_primer_nombre_libre() {
        assert_eq!(new_profile_name(&[]), "perfil 2");
        assert_eq!(new_profile_name(&[DEFAULT_PROFILE.to_string()]), "perfil 2");
        assert_eq!(
            new_profile_name(&[DEFAULT_PROFILE.to_string(), "perfil 2".to_string()]),
            "perfil 3"
        );
        assert_eq!(
            new_profile_name(&[
                DEFAULT_PROFILE.to_string(),
                "perfil 2".to_string(),
                "perfil 4".to_string(),
            ]),
            "perfil 3"
        );
        assert_eq!(
            new_profile_name(&[
                DEFAULT_PROFILE.to_string(),
                "perfil 2".to_string(),
                "perfil 3".to_string(),
                "perfil 4".to_string(),
            ]),
            "perfil 5"
        );
    }

    #[test]
    fn visibilidad_de_filas_en_agentes_segun_perfiles_y_seleccion() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();

        let uno = SettingsView::new(Config::default(), &specs, None);
        let keys_uno: Vec<&str> = section_items(Section::Agents, &uno)
            .into_iter()
            .map(|i| SETTINGS[i].key)
            .collect();
        assert_eq!(
            keys_uno,
            vec![
                "reviewer",
                "edit",
                "agent",
                "model",
                "effort",
                "args",
                "resume_agents",
                "allow_task_commands",
                "confirm_close_working",
            ]
        );

        let cfg_dos = Config::parse("[profiles.rapido]\nagent = \"claude\"\n").unwrap();
        let dos_pred = SettingsView::new(cfg_dos.clone(), &specs, Some(DEFAULT_PROFILE));
        let keys_dos_pred: Vec<&str> = section_items(Section::Agents, &dos_pred)
            .into_iter()
            .map(|i| SETTINGS[i].key)
            .collect();
        assert_eq!(
            keys_dos_pred,
            vec![
                "task",
                "refiner",
                "reviewer",
                "edit",
                "agent",
                "model",
                "effort",
                "args",
                "resume_agents",
                "allow_task_commands",
                "confirm_close_working",
            ]
        );

        let dos_otro = SettingsView::new(cfg_dos, &specs, Some("rapido"));
        let keys_dos_otro: Vec<&str> = section_items(Section::Agents, &dos_otro)
            .into_iter()
            .map(|i| SETTINGS[i].key)
            .collect();
        assert_eq!(
            keys_dos_otro,
            vec![
                "task",
                "refiner",
                "reviewer",
                "edit",
                "name",
                "agent",
                "model",
                "effort",
                "args",
                "delete",
                "resume_agents",
                "allow_task_commands",
                "confirm_close_working",
            ]
        );
    }

    #[test]
    fn keep_focus_mantiene_fila_visible_o_cae_en_perfil_tras_borrar() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg_dos = Config::parse("[profiles.rapido]\nagent = \"claude\"\n").unwrap();
        let antes = section_items(
            Section::Agents,
            &SettingsView::new(cfg_dos, &specs, Some("rapido")),
        );
        let despues = section_items(
            Section::Agents,
            &SettingsView::new(Config::default(), &specs, None),
        );

        let edit_idx = SETTINGS
            .iter()
            .position(|s| s.table == Some(PROFILE_TABLE) && s.key == "edit")
            .unwrap();
        let delete_idx = SETTINGS
            .iter()
            .position(|s| s.table == Some(PROFILE_TABLE) && s.key == "delete")
            .unwrap();
        let agent_idx = SETTINGS
            .iter()
            .position(|s| s.table == Some(PROFILE_TABLE) && s.key == "agent")
            .unwrap();

        assert!(antes.contains(&delete_idx));
        assert!(!despues.contains(&delete_idx));
        assert_eq!(
            keep_focus(Some(delete_idx), &despues),
            despues.iter().position(|&i| i == edit_idx).unwrap()
        );
        assert_eq!(
            keep_focus(Some(agent_idx), &despues),
            despues.iter().position(|&i| i == agent_idx).unwrap()
        );
        assert_eq!(keep_focus(None, &despues), despues.len());
    }

    #[test]
    fn armed_se_arma_se_confirma_y_se_desarma() {
        let mut modal = SettingsModal {
            section: Section::Agents,
            profile: Some("rapido".to_string()),
            project: None,
            draft: None,
            command: 0,
            agent_memory: BTreeMap::new(),
            armed: None,
            focus: 7,
            scroll: 0.0,
            max_scroll: 0.0,
            reveal: false,
            error: None,
            edit: None,
            menu: None,
            menu_anchor: None,
            fonts: None,
        };

        assert!(!modal.arm_or_confirm(8));
        assert_eq!(modal.armed, Some(8));
        assert!(!modal.set_focus(7));
        assert_eq!(modal.armed, Some(8));
        assert!(modal.arm_or_confirm(8));
        assert_eq!(modal.armed, None);

        assert!(!modal.arm_or_confirm(8));
        assert_eq!(modal.armed, Some(8));
        assert!(!modal.arm_or_confirm(12));
        assert_eq!(modal.armed, Some(12));
        assert!(!modal.arm_or_confirm(8));
        assert_eq!(modal.armed, Some(8));
        assert!(modal.arm_or_confirm(8));
        assert_eq!(modal.armed, None);

        assert!(!modal.arm_or_confirm(8));
        assert_eq!(modal.armed, Some(8));
        assert!(modal.set_focus(1));
        assert_eq!(modal.armed, None);

        assert!(!modal.arm_or_confirm(8));
        assert_eq!(modal.armed, Some(8));
        assert!(modal.select_section(Section::Tasks));
        assert_eq!(modal.armed, None);

        assert!(!modal.arm_or_confirm(8));
        assert_eq!(modal.armed, Some(8));
        modal.select_profile(Some(DEFAULT_PROFILE.to_string()));
        assert_eq!(modal.armed, None);
    }

    #[test]
    fn replace_task_profile_actualiza_tareas_y_conversaciones_de_todos_los_proyectos() {
        use std::path::PathBuf;

        use hw_core::task::Conversation;
        use hw_core::{Task, TaskId, TaskStatus};

        let conversation = |profile: &str| Conversation {
            agent: "claude".into(),
            session: "550e8400-e29b-41d4-a716-446655440000".into(),
            cwd: PathBuf::from("/tmp/proyecto-a"),
            profile: Some(profile.into()),
            started: 1,
            last_used: 1,
            refine: false,
        };

        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/proyecto-a"));
        session.add_workspace(PathBuf::from("/tmp/proyecto-b"));
        let (ws1, ws2) = (0, 1);

        let mut t1 = Task::new(TaskId(1), "abierta".into(), String::new(), 1);
        t1.profile = Some("rapido".into());
        let mut t2 = Task::new(TaskId(2), "terminada".into(), String::new(), 2);
        t2.status = TaskStatus::Closed;
        t2.profile = Some("rapido".into());
        let mut t3 = Task::new(TaskId(3), "otro".into(), String::new(), 3);
        t3.profile = Some("lento".into());
        t3.conversations = vec![conversation("rapido"), conversation("lento")];
        let t4 = Task::new(TaskId(4), "sin perfil".into(), String::new(), 4);
        session.workspaces[ws1].tasks.extend([t1, t2, t3, t4]);

        let mut t5 = Task::new(TaskId(5), "en otro proyecto".into(), String::new(), 5);
        t5.status = TaskStatus::Closed;
        t5.profile = Some("rapido".into());
        session.workspaces[ws2].tasks.push(t5);

        assert_eq!(
            replace_task_profile(&mut session, "rapido", Some("veloz")),
            4
        );
        let perfiles = |session: &Session| {
            session.workspaces[ws1].tasks[2]
                .conversations
                .iter()
                .map(|c| c.profile.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            perfiles(&session),
            vec![Some("veloz".to_string()), Some("lento".to_string())]
        );
        assert_eq!(
            session.workspaces[ws1].tasks[0].profile.as_deref(),
            Some("veloz")
        );
        assert_eq!(
            session.workspaces[ws1].tasks[1].profile.as_deref(),
            Some("veloz")
        );
        assert_eq!(
            session.workspaces[ws1].tasks[2].profile.as_deref(),
            Some("lento")
        );
        assert_eq!(session.workspaces[ws1].tasks[3].profile, None);
        assert_eq!(
            session.workspaces[ws2].tasks[0].profile.as_deref(),
            Some("veloz")
        );

        assert_eq!(replace_task_profile(&mut session, "veloz", None), 4);
        assert_eq!(perfiles(&session), vec![None, Some("lento".to_string())]);
        assert_eq!(session.workspaces[ws1].tasks[0].profile, None);
        assert_eq!(session.workspaces[ws1].tasks[1].profile, None);
        assert_eq!(
            session.workspaces[ws1].tasks[2].profile.as_deref(),
            Some("lento")
        );
        assert_eq!(session.workspaces[ws1].tasks[3].profile, None);
        assert_eq!(session.workspaces[ws2].tasks[0].profile, None);
    }

    #[test]
    fn flechas_en_perfil_no_llegan_a_nuevo_perfil() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse("[profiles.rapido]\nagent = \"claude\"\n").unwrap();
        let view = SettingsView::new(cfg, &specs, Some("rapido"));

        assert!(profile_name_error(NEW_PROFILE_VALUE).is_some());

        let menu = profile_edit_menu_options(&view);
        assert_eq!(
            menu.last(),
            Some(&(NEW_PROFILE_VALUE.to_string(), NEW_PROFILE_LABEL.to_string()))
        );

        let step_opts = profile_choice_options(&view);
        assert!(!step_opts.iter().any(|(v, _)| v == NEW_PROFILE_VALUE));
        assert_eq!(
            step_choice(&step_opts, DEFAULT_PROFILE, 1),
            Some("rapido".to_string())
        );
        assert_eq!(step_choice(&step_opts, "rapido", 1), None);
        assert_eq!(
            step_choice(&step_opts, "rapido", -1),
            Some(DEFAULT_PROFILE.to_string())
        );
    }

    fn refiner_setting() -> &'static Setting {
        SETTINGS
            .iter()
            .find(|s| s.table == Some("roles") && s.key == "refiner")
            .unwrap()
    }

    #[test]
    fn el_perfil_del_refinador_solo_ofrece_los_que_pueden_refinar() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let view = |text: &str| SettingsView::new(Config::parse(text).unwrap(), &specs, None);
        let setting = refiner_setting();
        let Control::Choice(spec) = setting.control else {
            panic!("el refinador se elige de una lista");
        };

        let uno = view("[profiles.codex]\nagent = \"codex\"\n");
        assert_eq!(uno.refiner_profiles, [DEFAULT_PROFILE]);
        assert!(!setting_visible(setting, &uno));

        let dos = view(
            "[profiles.rapido]\nagent = \"claude\"\n\n[profiles.codex]\nagent = \"codex\"\n\n[roles]\ntask = \"codex\"\nrefiner = \"rapido\"\n",
        );
        assert_eq!(dos.refiner_profiles, [DEFAULT_PROFILE, "rapido"]);
        assert!(setting_visible(setting, &dos));
        assert_eq!((spec.get)(&dos), "rapido");
        assert_eq!(
            labeled_profiles(dos.refiner_profiles.clone()),
            [
                (DEFAULT_PROFILE.to_string(), "Predeterminado".to_string()),
                ("rapido".to_string(), "rapido".to_string()),
            ]
        );
        assert_eq!(choice_label(&spec, DEFAULT_PROFILE, &dos), "Predeterminado");

        let ninguno = view("[tasks]\nagent = \"codex\"\n");
        assert!(ninguno.refiner_profiles.is_empty());
        assert!(!setting_visible(setting, &ninguno));
    }

    #[test]
    fn el_predeterminado_se_guarda_en_refiner_y_se_borra_en_task() {
        let task = SETTINGS
            .iter()
            .find(|s| s.table == Some("roles") && s.key == "task")
            .unwrap();
        let text = |name: &str| Some(ConfigValue::Text(name.to_string()));
        assert_eq!(value_to_save(task, text(DEFAULT_PROFILE)), None);
        assert_eq!(value_to_save(task, text("rapido")), text("rapido"));
        for name in [DEFAULT_PROFILE, "rapido"] {
            assert_eq!(value_to_save(refiner_setting(), text(name)), text(name));
        }
    }

    fn reviewer_setting() -> &'static Setting {
        SETTINGS
            .iter()
            .find(|s| s.table == Some("roles") && s.key == "reviewer")
            .unwrap()
    }

    #[test]
    fn el_perfil_del_revisor_ofrece_ninguno_los_capaces_y_el_guardado() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let view = |text: &str| SettingsView::new(Config::parse(text).unwrap(), &specs, None);
        let setting = reviewer_setting();
        let Control::Choice(spec) = setting.control else {
            panic!("el revisor se elige de una lista");
        };

        let cero = view("[tasks]\nagent = \"codex\"\n");
        assert!(cero.reviewer_profiles.is_empty());
        assert!(!setting_visible(setting, &cero));
        assert_eq!(
            reviewer_choice_options(&cero),
            [(String::new(), "Ninguno".to_string())]
        );
        assert_eq!(choice_label(&spec, "", &cero), "Ninguno");

        let uno = view("[profiles.codex]\nagent = \"codex\"\n");
        assert_eq!(uno.reviewer_profiles, [DEFAULT_PROFILE]);
        assert!(setting_visible(setting, &uno));
        assert_eq!((spec.get)(&uno), "");
        assert_eq!(
            reviewer_choice_options(&uno),
            [
                (String::new(), "Ninguno".to_string()),
                (DEFAULT_PROFILE.to_string(), "Predeterminado".to_string()),
            ]
        );
        assert_eq!(choice_label(&spec, DEFAULT_PROFILE, &uno), "Predeterminado");

        let varios = view(
            "[profiles.zeta]\nagent = \"antigravity\"\n\n[profiles.alfa]\nagent = \"claude\"\n\n[profiles.codex]\nagent = \"codex\"\n\n[roles]\nreviewer = \"zeta\"\n",
        );
        assert_eq!(varios.reviewer_profiles, [DEFAULT_PROFILE, "alfa", "zeta"]);
        assert!(setting_visible(setting, &varios));
        assert_eq!((spec.get)(&varios), "zeta");
        assert_eq!(
            reviewer_choice_options(&varios),
            [
                (String::new(), "Ninguno".to_string()),
                (DEFAULT_PROFILE.to_string(), "Predeterminado".to_string()),
                ("alfa".to_string(), "alfa".to_string()),
                ("zeta".to_string(), "zeta".to_string()),
            ]
        );
        assert_eq!(choice_label(&spec, "zeta", &varios), "zeta");

        let fantasma_sin_capaces =
            view("[tasks]\nagent = \"codex\"\n\n[roles]\nreviewer = \"fantasma\"\n");
        assert!(fantasma_sin_capaces.reviewer_profiles.is_empty());
        assert!(setting_visible(setting, &fantasma_sin_capaces));
        assert_eq!((spec.get)(&fantasma_sin_capaces), "fantasma");
        assert_eq!(
            reviewer_choice_options(&fantasma_sin_capaces),
            [
                (String::new(), "Ninguno".to_string()),
                ("fantasma".to_string(), "fantasma".to_string()),
            ]
        );
        assert_eq!(
            choice_label(&spec, "fantasma", &fantasma_sin_capaces),
            "fantasma"
        );

        let fantasma_con_capaces = view(
            "[profiles.revisor]\nagent = \"antigravity\"\n\n[roles]\nreviewer = \"fantasma\"\n",
        );
        assert_eq!(
            reviewer_choice_options(&fantasma_con_capaces),
            [
                (String::new(), "Ninguno".to_string()),
                (DEFAULT_PROFILE.to_string(), "Predeterminado".to_string()),
                ("revisor".to_string(), "revisor".to_string()),
                ("fantasma".to_string(), "fantasma".to_string()),
            ]
        );
    }

    #[test]
    fn avisos_del_revisor_en_cada_caso() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let view = |text: &str| SettingsView::new(Config::parse(text).unwrap(), &specs, None);
        let setting = reviewer_setting();

        let apagado = view("");
        assert_eq!(apagado.warning_for(setting), None);

        let faltante = view("[roles]\nreviewer = \"fantasma\"\n");
        assert_eq!(
            faltante.warning_for(setting),
            Some("Ese perfil ya no existe: el revisor no corre")
        );
        assert_eq!(faltante.warning_for(refiner_setting()), None);

        let incapaz =
            view("[profiles.codex]\nagent = \"codex\"\n\n[roles]\nreviewer = \"codex\"\n");
        assert_eq!(
            incapaz.warning_for(setting),
            Some("El agente de ese perfil no puede revisar")
        );

        let mismo_modelo = view(
            "[tasks]\nagent = \"claude\"\nagent_args = \"--model opus\"\n\n[profiles.revisor]\nagent = \"claude\"\nmodel = \"OPUS\"\n\n[roles]\nreviewer = \"revisor\"\n",
        );
        assert_eq!(
            mismo_modelo.warning_for(setting),
            Some("Usa el mismo agente y modelo que las tareas: no revisará")
        );

        let otro_modelo = view(
            "[tasks]\nagent = \"claude\"\nagent_args = \"--model opus\"\n\n[profiles.revisor]\nagent = \"claude\"\nmodel = \"sonnet\"\n\n[roles]\nreviewer = \"revisor\"\n",
        );
        assert_eq!(otro_modelo.warning_for(setting), None);

        let otro_agente = view(
            "[profiles.revisor]\nagent = \"antigravity\"\n\n[roles]\nreviewer = \"revisor\"\n",
        );
        assert_eq!(otro_agente.warning_for(setting), None);
    }

    #[test]
    fn elegir_ninguno_borra_reviewer_y_elegir_perfil_lo_escribe() {
        let setting = reviewer_setting();
        let text = |name: &str| Some(ConfigValue::Text(name.to_string()));
        assert_eq!(value_to_save(setting, text("")), None);
        assert_eq!(
            value_to_save(setting, text(DEFAULT_PROFILE)),
            text(DEFAULT_PROFILE)
        );
        assert_eq!(value_to_save(setting, text("revisor")), text("revisor"));

        let apply = |doc: &str, choice: &str| {
            let value = value_to_save(setting, text(choice));
            match value.as_ref() {
                Some(v) => config::set_value_in(doc, setting.table, setting.key, v).unwrap(),
                None => config::remove_key_in(doc, setting.table, setting.key).unwrap(),
            }
        };

        let escrito = apply("[profiles.revisor]\nagent = \"antigravity\"\n", "revisor");
        assert_eq!(Config::parse(&escrito).unwrap().roles.reviewer, "revisor");

        let borrado = apply(&escrito, "");
        assert_eq!(Config::parse(&borrado).unwrap().roles.reviewer, "");
        assert!(!borrado.contains("reviewer"));
    }

    fn make_project_view(
        state: ProjectState,
        commands: Vec<hw_core::project::VerifyCommand>,
        selected: usize,
        error: Option<String>,
    ) -> ProjectView {
        ProjectView {
            roots: vec![
                (PathBuf::from("/tmp/alpha"), "alpha".to_string()),
                (PathBuf::from("/tmp/beta"), "beta".to_string()),
            ],
            root: PathBuf::from("/tmp/alpha"),
            state,
            commands,
            selected,
            diagnosis: hw_core::recipe::Diagnosis::default(),
            error,
        }
    }

    fn project_setting(key: &str) -> &'static Setting {
        SETTINGS
            .iter()
            .find(|s| s.table == Some(PROJECT_TABLE) && s.key == key)
            .unwrap()
    }

    #[test]
    fn visibilidad_de_proyectos_sin_proyecto_con_error_y_en_los_cuatro_estados() {
        use hw_core::project::VerifyCommand;

        let keys_of = |view: &SettingsView| -> Vec<&'static str> {
            section_items(Section::Projects, view)
                .into_iter()
                .map(|i| SETTINGS[i].key)
                .collect()
        };
        let base = || SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let cmd = VerifyCommand::new("Tests", "cargo test", 600).unwrap();

        let sin_proyecto = base();
        assert_eq!(keys_of(&sin_proyecto), vec!["checks"]);
        let Control::Info(checks_spec) = project_setting("checks").control else {
            panic!("checks debe ser Info");
        };
        assert_eq!(
            (checks_spec.status)(&sin_proyecto),
            "No hay proyectos abiertos"
        );
        assert!((checks_spec.lines)(&sin_proyecto).is_empty());

        let con_error = base().with_project(Some(make_project_view(
            ProjectState::Undecided,
            vec![cmd.clone()],
            0,
            Some("TOML inválido".to_string()),
        )));
        assert_eq!(keys_of(&con_error), vec!["edit", "checks"]);
        assert_eq!((checks_spec.lines)(&con_error).len(), 1);

        let undecided_con = base().with_project(Some(make_project_view(
            ProjectState::Undecided,
            vec![cmd.clone()],
            0,
            None,
        )));
        assert_eq!(
            keys_of(&undecided_con),
            vec![
                "edit", "checks", "approve", "skip", "missing", "command", "name", "run",
                "timeout", "remove",
            ]
        );

        let undecided_sin = base().with_project(Some(make_project_view(
            ProjectState::Undecided,
            Vec::new(),
            0,
            None,
        )));
        assert_eq!(
            keys_of(&undecided_sin),
            vec!["edit", "checks", "skip", "missing", "command"]
        );

        let redetected_con = base().with_project(Some(make_project_view(
            ProjectState::Redetected,
            vec![cmd.clone()],
            0,
            None,
        )));
        assert_eq!(
            keys_of(&redetected_con),
            vec![
                "edit", "checks", "approve", "skip", "missing", "command", "name", "run",
                "timeout", "remove",
            ]
        );

        let redetected_sin = base().with_project(Some(make_project_view(
            ProjectState::Redetected,
            Vec::new(),
            0,
            None,
        )));
        assert_eq!(
            keys_of(&redetected_sin),
            vec!["edit", "checks", "skip", "missing", "command"]
        );

        let verified = base().with_project(Some(make_project_view(
            ProjectState::Verified,
            vec![cmd.clone()],
            0,
            None,
        )));
        assert_eq!(
            keys_of(&verified),
            vec![
                "edit", "checks", "skip", "detect", "missing", "command", "name", "run", "timeout",
                "remove",
            ]
        );

        let not_verified_sin = base().with_project(Some(make_project_view(
            ProjectState::NotVerified,
            Vec::new(),
            0,
            None,
        )));
        assert_eq!(
            keys_of(&not_verified_sin),
            vec!["edit", "checks", "detect", "missing", "command"]
        );

        let not_verified_con = base().with_project(Some(make_project_view(
            ProjectState::NotVerified,
            vec![cmd],
            0,
            None,
        )));
        assert_eq!(
            keys_of(&not_verified_con),
            vec![
                "edit", "checks", "detect", "missing", "command", "name", "run", "timeout",
                "remove",
            ]
        );
    }

    #[test]
    fn fila_missing_se_ve_solo_cuando_falta_algo() {
        use hw_core::recipe::{CheckKind, DetectedCheck, Diagnosis};

        let keys_of = |view: &SettingsView| -> Vec<&'static str> {
            section_items(Section::Projects, view)
                .into_iter()
                .map(|i| SETTINGS[i].key)
                .collect()
        };
        let detected = |kind: CheckKind| DetectedCheck {
            kind,
            name: kind.step_name().to_string(),
            ecosystem: "Rust".to_string(),
            command: (kind != CheckKind::Ci).then(|| "cmd".to_string()),
            source: "Cargo.toml".to_string(),
        };
        let base = || SettingsView::new(Config::default(), &LaunchSpecs::default(), None);

        let mut completo = make_project_view(ProjectState::Verified, Vec::new(), 0, None);
        completo.diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: CheckKind::ALL.into_iter().map(detected).collect(),
        };
        assert!(!keys_of(&base().with_project(Some(completo))).contains(&"missing"));

        let mut falta_ci = make_project_view(ProjectState::Verified, Vec::new(), 0, None);
        falta_ci.diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: vec![
                detected(CheckKind::Tests),
                detected(CheckKind::Lint),
                detected(CheckKind::Format),
            ],
        };
        assert!(keys_of(&base().with_project(Some(falta_ci))).contains(&"missing"));
    }

    #[test]
    fn etiquetas_y_opciones_de_proyectos_y_comandos() {
        use hw_core::project::VerifyCommand;

        let base = || SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let cmd_a = VerifyCommand::new("Tests", "cargo test", 61).unwrap();
        let cmd_b = VerifyCommand::new("Lint", "cargo clippy", 600).unwrap();

        let view = base().with_project(Some(make_project_view(
            ProjectState::Verified,
            vec![cmd_a, cmd_b],
            1,
            None,
        )));

        let Control::Choice(edit_spec) = project_setting("edit").control else {
            panic!("edit debe ser Choice");
        };
        assert_eq!((edit_spec.get)(&view), "/tmp/alpha");
        assert_eq!(choice_label(&edit_spec, "/tmp/alpha", &view), "alpha");
        assert_eq!(choice_label(&edit_spec, "/tmp/beta", &view), "beta");
        assert_eq!(choice_label(&edit_spec, "/tmp/otro", &view), "/tmp/otro");
        assert_eq!(
            project_choice_options(&view),
            vec![
                ("/tmp/alpha".to_string(), "alpha".to_string()),
                ("/tmp/beta".to_string(), "beta".to_string()),
            ]
        );

        let Control::Choice(cmd_spec) = project_setting("command").control else {
            panic!("command debe ser Choice");
        };
        assert_eq!((cmd_spec.get)(&view), "1");
        assert_eq!(choice_label(&cmd_spec, "0", &view), "Tests");
        assert_eq!(choice_label(&cmd_spec, "1", &view), "Lint");
        assert_eq!(choice_label(&cmd_spec, "9", &view), "9");
        assert_eq!(
            command_menu_options(&view),
            vec![
                ("0".to_string(), "Tests".to_string()),
                ("1".to_string(), "Lint".to_string()),
                (NEW_COMMAND_VALUE.to_string(), NEW_COMMAND_LABEL.to_string()),
            ]
        );

        let sin_comandos = base().with_project(Some(make_project_view(
            ProjectState::NotVerified,
            Vec::new(),
            0,
            None,
        )));
        assert_eq!((cmd_spec.get)(&sin_comandos), "");
        assert_eq!(choice_label(&cmd_spec, "", &sin_comandos), "Ninguno");
        assert_eq!(choice_label(&cmd_spec, "", &base()), "Ninguno");
        assert_eq!(
            command_menu_options(&sin_comandos),
            vec![(NEW_COMMAND_VALUE.to_string(), NEW_COMMAND_LABEL.to_string())]
        );

        let llenos: Vec<VerifyCommand> = (0..MAX_COMMANDS)
            .map(|i| VerifyCommand::new(&format!("cmd {i}"), "true", 60).unwrap())
            .collect();
        let al_limite = base().with_project(Some(make_project_view(
            ProjectState::Verified,
            llenos,
            0,
            None,
        )));
        let menu_limite = command_menu_options(&al_limite);
        assert_eq!(menu_limite.len(), MAX_COMMANDS);
        assert!(!menu_limite.iter().any(|(v, _)| v == NEW_COMMAND_VALUE));

        let Control::Number(timeout_spec) = project_setting("timeout").control else {
            panic!("timeout debe ser Number");
        };
        for (secs, mins) in [(1, 1.0), (60, 1.0), (61, 2.0), (600, 10.0), (7200, 120.0)] {
            let v = base().with_project(Some(make_project_view(
                ProjectState::Verified,
                vec![VerifyCommand::new("Tests", "cargo test", secs).unwrap()],
                0,
                None,
            )));
            assert_eq!((timeout_spec.get)(&v), mins);
        }
    }

    #[test]
    fn keep_focus_en_tabla_de_proyectos() {
        use hw_core::project::VerifyCommand;

        let base = || SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let cmd = VerifyCommand::new("Tests", "cargo test", 600).unwrap();

        let antes = section_items(
            Section::Projects,
            &base().with_project(Some(make_project_view(
                ProjectState::Undecided,
                vec![cmd.clone()],
                0,
                None,
            ))),
        );
        let despues_aprobar = section_items(
            Section::Projects,
            &base().with_project(Some(make_project_view(
                ProjectState::Verified,
                vec![cmd],
                0,
                None,
            ))),
        );
        let sin_proyecto = section_items(Section::Projects, &base());

        let idx_of = |key: &str| {
            SETTINGS
                .iter()
                .position(|s| s.table == Some(PROJECT_TABLE) && s.key == key)
                .unwrap()
        };
        let edit_idx = idx_of("edit");
        let approve_idx = idx_of("approve");
        let command_idx = idx_of("command");

        assert!(antes.contains(&approve_idx));
        assert!(!despues_aprobar.contains(&approve_idx));
        assert_eq!(
            keep_focus(Some(approve_idx), &despues_aprobar),
            despues_aprobar.iter().position(|&i| i == edit_idx).unwrap()
        );
        assert_eq!(
            keep_focus(Some(command_idx), &despues_aprobar),
            despues_aprobar
                .iter()
                .position(|&i| i == command_idx)
                .unwrap()
        );
        assert_eq!(keep_focus(Some(approve_idx), &sin_proyecto), 0);
        assert_eq!(keep_focus(None, &despues_aprobar), despues_aprobar.len());
    }

    #[test]
    fn elegir_proyecto_limpia_borrador_comando_y_boton_armado() {
        let draft = Draft {
            commands: vec![VerifyCommand::new("Tests", "cargo test", 600).unwrap()],
            needs_approval: true,
        };
        let mut modal = SettingsModal {
            section: Section::Projects,
            profile: None,
            project: Some(PathBuf::from("/tmp/alpha")),
            draft: Some(draft),
            command: 2,
            agent_memory: BTreeMap::new(),
            armed: Some(26),
            focus: 0,
            scroll: 0.0,
            max_scroll: 0.0,
            reveal: false,
            error: None,
            edit: None,
            menu: None,
            menu_anchor: None,
            fonts: None,
        };

        modal.select_project(PathBuf::from("/tmp/beta"));

        assert_eq!(modal.project, Some(PathBuf::from("/tmp/beta")));
        assert_eq!(modal.draft, None);
        assert_eq!(modal.command, 0);
        assert_eq!(modal.armed, None);
    }

    #[test]
    fn elegir_comando_mantiene_borrador_y_desarma_boton() {
        let draft = Draft {
            commands: vec![
                VerifyCommand::new("Tests", "cargo test", 600).unwrap(),
                VerifyCommand::new("Lint", "cargo clippy", 600).unwrap(),
            ],
            needs_approval: true,
        };
        let mut modal = SettingsModal {
            section: Section::Projects,
            profile: None,
            project: Some(PathBuf::from("/tmp/alpha")),
            draft: Some(draft.clone()),
            command: 0,
            agent_memory: BTreeMap::new(),
            armed: Some(26),
            focus: 0,
            scroll: 0.0,
            max_scroll: 0.0,
            reveal: false,
            error: None,
            edit: None,
            menu: None,
            menu_anchor: None,
            fonts: None,
        };

        modal.select_command(1);

        assert_eq!(modal.project, Some(PathBuf::from("/tmp/alpha")));
        assert_eq!(modal.draft, Some(draft));
        assert_eq!(modal.command, 1);
        assert_eq!(modal.armed, None);
    }

    #[test]
    fn config_invalido_no_bloquea_opciones_de_proyecto_y_si_las_demas() {
        for setting in &SETTINGS {
            assert!(!setting_blocked_by_config_error(setting, false));
            let expected = setting.table != Some(PROJECT_TABLE)
                && !matches!(
                    (setting.table, setting.key),
                    (Some(EDITOR_TABLE), "status" | "install" | "install_lazyvim")
                );
            assert_eq!(
                setting_blocked_by_config_error(setting, true),
                expected,
                "clave {:?}.{}",
                setting.table,
                setting.key
            );
        }
    }

    #[test]
    fn seccion_editor_filas_y_visibilidad_de_botones_en_cada_estado() {
        use hw_core::editor::{EditorProgram, NvimConfig};

        let all_editor: Vec<&str> = SETTINGS
            .iter()
            .filter(|s| s.section == Section::Editor)
            .map(|s| s.key)
            .collect();
        assert_eq!(
            all_editor,
            vec!["program", "status", "install", "install_lazyvim"]
        );

        let keys_of = |editor: Option<EditorView>| -> Vec<&'static str> {
            let view = SettingsView::new(Config::default(), &LaunchSpecs::default(), None)
                .with_editor(editor);
            section_items(Section::Editor, &view)
                .into_iter()
                .map(|i| SETTINGS[i].key)
                .collect()
        };

        assert_eq!(keys_of(None), vec!["program", "status"]);
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::Reading,
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Zed,
                state: EditorState::AppFound(PathBuf::from("/Applications/Zed.app")),
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::IntelliJ,
                state: EditorState::AppMissing,
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimMissing {
                    brew: false,
                    tools: vec!["ripgrep"],
                },
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimMissing {
                    brew: true,
                    tools: vec![],
                },
            })),
            vec!["program", "status", "install"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::LazyVim,
                    brew: true,
                    tools: vec![],
                },
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::Custom,
                    brew: true,
                    tools: vec!["fd"],
                },
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::None,
                    brew: false,
                    tools: vec!["fd"],
                },
            })),
            vec!["program", "status"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::None,
                    brew: false,
                    tools: vec![],
                },
            })),
            vec!["program", "status", "install_lazyvim"]
        );
        assert_eq!(
            keys_of(Some(EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::None,
                    brew: true,
                    tools: vec!["ripgrep"],
                },
            })),
            vec!["program", "status", "install_lazyvim"]
        );

        let sin_vista = SettingsView::new(Config::default(), &LaunchSpecs::default(), None);
        let status_setting = SETTINGS
            .iter()
            .find(|s| s.table == Some(EDITOR_TABLE) && s.key == "status")
            .unwrap();
        let Control::Info(info) = status_setting.control else {
            panic!("status debe ser Control::Info");
        };
        assert_eq!((info.status)(&sin_vista), "Buscando…");
        assert!((info.lines)(&sin_vista).is_empty());

        for key in ["install", "install_lazyvim"] {
            let setting = SETTINGS
                .iter()
                .find(|s| s.table == Some(EDITOR_TABLE) && s.key == key)
                .unwrap();
            assert!(matches!(
                setting.control,
                Control::Button {
                    label: "Instalar",
                    armed: Some("Instalar de verdad"),
                }
            ));
        }
    }

    #[test]
    fn elegir_zed_guarda_editor_program_sin_tocar_el_resto() {
        let setting = SETTINGS
            .iter()
            .find(|s| s.table == Some(EDITOR_TABLE) && s.key == "program")
            .unwrap();
        let Control::Choice(spec) = setting.control else {
            panic!("program debe ser Control::Choice");
        };

        let original = "# configuración personal\nfont_size = 15.0\n\n[tasks]\nworktree = false\n";
        let value = value_to_save(setting, Some(ConfigValue::Text("zed".to_string()))).unwrap();
        let saved = config::set_value_in(original, setting.table, setting.key, &value).unwrap();
        assert_eq!(saved, format!("{original}\n[editor]\nprogram = \"zed\"\n"));

        let parsed = Config::parse(&saved).unwrap();
        let view = SettingsView::new(parsed, &LaunchSpecs::default(), None);
        assert_eq!((spec.get)(&view), "zed");
        assert_eq!(choice_label(&spec, "zed", &view), "Zed");
        assert_eq!(
            choice_label(&spec, "neovim", &view),
            "Neovim, dentro de Heavyweight"
        );
        assert_eq!(choice_label(&spec, "intellij", &view), "IntelliJ IDEA");
        assert_eq!(view.font_size, 15.0);
        assert!(!view.tasks.worktree);
    }
}
