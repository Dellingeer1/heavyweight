use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::editor::{
    EditorProgram, NvimConfig, TOOLS, app_open_command, find_app, install_lazyvim_command,
    install_neovim_command, nvim_command, nvim_config, nvim_open_expr,
};
use hw_core::{PaneId, TaskId, WorkspaceId, WorkspaceView, paths};
use hw_term::CommandSpec;

use crate::App;
use crate::projects::{InfoLine, InfoTone};
use crate::settings::Section;
use crate::task_launch::{StepResult, git_env};

const NVIM_REMOTE_TIMEOUT: Duration = Duration::from_secs(2);
const APP_OPEN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EditorState {
    Reading,
    AppFound(PathBuf),
    AppMissing,
    NvimMissing {
        brew: bool,
        tools: Vec<&'static str>,
    },
    NvimReady {
        config: NvimConfig,
        brew: bool,
        tools: Vec<&'static str>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorView {
    pub program: EditorProgram,
    pub state: EditorState,
}

impl EditorView {
    pub(crate) fn status_text(&self) -> String {
        match &self.state {
            EditorState::Reading => "Buscando…".to_string(),
            EditorState::AppFound(_) => "Listo".to_string(),
            EditorState::AppMissing => format!("{} no está instalado", self.program.name()),
            EditorState::NvimMissing { .. } => "Neovim no está instalado".to_string(),
            EditorState::NvimReady { config, .. } => match config {
                NvimConfig::LazyVim => "Listo, con LazyVim".to_string(),
                NvimConfig::Custom => "Listo, con tu configuración".to_string(),
                NvimConfig::None => "Listo, sin configuración".to_string(),
            },
        }
    }

    pub(crate) fn info_lines(&self) -> Vec<InfoLine> {
        match &self.state {
            EditorState::Reading => Vec::new(),
            EditorState::AppFound(path) => vec![InfoLine {
                label: "App".to_string(),
                text: path.display().to_string(),
                tone: InfoTone::Normal,
            }],
            EditorState::AppMissing => vec![InfoLine {
                label: "Falta".to_string(),
                text: "no está en Aplicaciones".to_string(),
                tone: InfoTone::Alert,
            }],
            EditorState::NvimMissing { brew, .. } => {
                if *brew {
                    install_command(self)
                        .into_iter()
                        .map(|cmd| InfoLine {
                            label: "Comando".to_string(),
                            text: cmd,
                            tone: InfoTone::Normal,
                        })
                        .collect()
                } else {
                    vec![InfoLine {
                        label: "Falta".to_string(),
                        text: "Homebrew, para instalarlo desde aquí (brew.sh)".to_string(),
                        tone: InfoTone::Alert,
                    }]
                }
            }
            EditorState::NvimReady { tools, .. } => {
                if let Some(cmd) = install_command(self) {
                    vec![InfoLine {
                        label: "Comando".to_string(),
                        text: cmd,
                        tone: InfoTone::Normal,
                    }]
                } else if tools.is_empty() {
                    Vec::new()
                } else {
                    vec![InfoLine {
                        label: "Opcional".to_string(),
                        text: format!("sin instalar: {}", tools.join(", ")),
                        tone: InfoTone::Dim,
                    }]
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilePlace {
    pub root: PathBuf,
    pub workspace: WorkspaceId,
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenRequest {
    pub place: FilePlace,
    pub file: PathBuf,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InFlight {
    Nvim(OpenRequest),
    App(EditorProgram),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NvimPane {
    pane: PaneId,
    socket: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NvimAction {
    Reuse { pane: PaneId, socket: PathBuf },
    Starting(PaneId),
    New,
}

#[derive(Debug, Default)]
pub(crate) struct EditorOps {
    pub(crate) view: Option<EditorView>,
    waiting_path: Option<OpenRequest>,
    in_flight: BTreeMap<u64, InFlight>,
    nvims: BTreeMap<PathBuf, NvimPane>,
    next_socket: u64,
}

impl EditorOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight.contains_key(&id)
    }
}

pub(crate) fn find_program(path: &str, name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    for entry in path.split(':') {
        let dir = Path::new(entry);
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&candidate)
            && meta.is_file()
            && meta.permissions().mode() & 0o111 != 0
        {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn socket_path(dir: &Path, pid: u32, n: u64) -> PathBuf {
    dir.join(format!("hw-nvim-{pid}-{n}.sock"))
}

fn nvim_config_dir_from(xdg: Option<&OsStr>, home: &Path) -> PathBuf {
    match xdg.map(Path::new) {
        Some(dir) if dir.is_absolute() => dir.join("nvim"),
        _ => home.join(".config").join("nvim"),
    }
}

pub(crate) fn nvim_config_dir() -> PathBuf {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    nvim_config_dir_from(xdg.as_deref(), &paths::home())
}

fn app_search_dirs() -> [PathBuf; 2] {
    [
        paths::home().join("Applications"),
        PathBuf::from("/Applications"),
    ]
}

fn diagnose_state(
    program: EditorProgram,
    login_path_ready: bool,
    find_app_fn: impl FnOnce(EditorProgram) -> Option<PathBuf>,
    has_program: impl Fn(&str) -> bool,
    read_nvim_config: impl FnOnce() -> NvimConfig,
) -> EditorState {
    match program {
        EditorProgram::Neovim => {
            if !login_path_ready {
                return EditorState::Reading;
            }
            let brew = has_program("brew");
            let tools = TOOLS
                .iter()
                .filter(|(bin, _)| !has_program(bin))
                .map(|(_, pkg)| *pkg)
                .collect();
            if has_program("nvim") {
                EditorState::NvimReady {
                    config: read_nvim_config(),
                    brew,
                    tools,
                }
            } else {
                EditorState::NvimMissing { brew, tools }
            }
        }
        EditorProgram::Zed | EditorProgram::IntelliJ => match find_app_fn(program) {
            Some(path) => EditorState::AppFound(path),
            None => EditorState::AppMissing,
        },
    }
}

pub(crate) fn install_command(view: &EditorView) -> Option<String> {
    match &view.state {
        EditorState::NvimMissing { brew: true, tools } => Some(install_neovim_command(tools)),
        EditorState::NvimReady {
            config: NvimConfig::None,
            brew,
            tools,
        } if *brew || tools.is_empty() => Some(install_lazyvim_command(tools, &nvim_config_dir())),
        _ => None,
    }
}

fn nvim_action(
    entry: Option<&NvimPane>,
    pane_exists: impl FnOnce(PaneId) -> bool,
    socket_exists: impl FnOnce(&Path) -> bool,
) -> NvimAction {
    let Some(entry) = entry else {
        return NvimAction::New;
    };
    if !pane_exists(entry.pane) {
        return NvimAction::New;
    }
    if socket_exists(&entry.socket) {
        NvimAction::Reuse {
            pane: entry.pane,
            socket: entry.socket.clone(),
        }
    } else {
        NvimAction::Starting(entry.pane)
    }
}

impl App {
    pub(crate) fn diagnose_editor(&mut self) {
        let program = self.config.editor.program;
        let login_path_ready = match program {
            EditorProgram::Neovim => self.ensure_login_path(),
            EditorProgram::Zed | EditorProgram::IntelliJ => true,
        };
        let path = if login_path_ready && program == EditorProgram::Neovim {
            self.launches.effective_path()
        } else {
            String::new()
        };
        let state = diagnose_state(
            program,
            login_path_ready,
            |p| find_app(p, &app_search_dirs()),
            |name| find_program(&path, name).is_some(),
            || nvim_config(&nvim_config_dir()),
        );
        self.editor.view = Some(EditorView { program, state });
    }

    fn open_editor_settings(&mut self) {
        self.open_settings_in(Section::Editor, None);
    }

    pub(crate) fn run_editor_install(&mut self) {
        let Some(command) = self.editor.view.as_ref().and_then(install_command) else {
            return;
        };
        self.close_settings();
        if let Some(ws) = self.session.active_workspace() {
            let place = FilePlace {
                root: ws.root.clone(),
                workspace: ws.id,
                task: None,
            };
            self.open_command_tab(&place, command);
        } else if let Some(pane) = self.session.add_tab(paths::home()) {
            self.launches.set_first_command(pane, command);
            self.schedule_save();
            self.after_layout_change();
        }
    }

    pub(crate) fn open_in_editor(&mut self, request: OpenRequest) {
        if !request.place.root.is_dir() {
            self.toast("La carpeta ya no existe");
            return;
        }
        if !request.file.is_file() {
            self.toast("El archivo ya no existe");
            return;
        }
        let program = self.config.editor.program;
        match program {
            EditorProgram::Neovim => self.open_in_neovim(request),
            EditorProgram::Zed | EditorProgram::IntelliJ => self.open_in_app(program, request),
        }
    }

    fn open_in_neovim(&mut self, request: OpenRequest) {
        if !self.ensure_login_path() {
            self.editor.waiting_path = Some(request);
            return;
        }
        let path = self.launches.effective_path();
        let Some(nvim) = find_program(&path, "nvim") else {
            self.open_editor_settings();
            self.toast("Neovim no está instalado: instálalo o elige otro editor");
            return;
        };
        let action = nvim_action(
            self.editor.nvims.get(&request.place.root),
            |pane| {
                self.panes.contains_key(&pane)
                    || (self.launches.has_first_command(pane)
                        && self.session.locate(pane).is_some())
            },
            Path::exists,
        );
        match action {
            NvimAction::Reuse { pane, socket } => {
                self.session.focus_pane(pane);
                self.after_layout_change();
                let cmd_id = self.next_command_id();
                let args = vec![
                    "--server".to_string(),
                    socket.to_string_lossy().into_owned(),
                    "--remote-expr".to_string(),
                    nvim_open_expr(&request.file, request.line),
                ];
                let cwd = Some(request.place.root.clone());
                self.editor
                    .in_flight
                    .insert(cmd_id, InFlight::Nvim(request));
                self.reactor.run_command(
                    cmd_id,
                    CommandSpec {
                        program: nvim.to_string_lossy().into_owned(),
                        args,
                        cwd,
                        env: git_env(&path),
                        timeout: Some(NVIM_REMOTE_TIMEOUT),
                    },
                );
            }
            NvimAction::Starting(pane) => {
                self.session.focus_pane(pane);
                self.after_layout_change();
                self.toast("Neovim está arrancando: vuelve a intentarlo");
            }
            NvimAction::New => self.open_nvim_tab(request),
        }
    }

    fn open_in_app(&mut self, program: EditorProgram, request: OpenRequest) {
        let Some(app) = find_app(program, &app_search_dirs()) else {
            self.open_editor_settings();
            self.toast(format!(
                "{} no está instalado: elige otro editor",
                program.name()
            ));
            return;
        };
        let Some((bin, args)) = app_open_command(
            program,
            &app,
            &request.place.root,
            &request.file,
            request.line,
        ) else {
            return;
        };
        let file_name = request
            .file
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_else(|| request.file.to_string_lossy())
            .into_owned();
        let cmd_id = self.next_command_id();
        let path = self.launches.effective_path();
        self.editor.in_flight.insert(cmd_id, InFlight::App(program));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: bin,
                args,
                cwd: Some(request.place.root),
                env: vec![("PATH".to_string(), path)],
                timeout: Some(APP_OPEN_TIMEOUT),
            },
        );
        self.toast(format!("Abriendo {file_name} en {}", program.name()));
    }

    pub(crate) fn resume_editor(&mut self) {
        if matches!(
            self.editor.view.as_ref().map(|v| &v.state),
            Some(EditorState::Reading)
        ) {
            self.diagnose_editor();
            self.needs_redraw = true;
        }
        if let Some(request) = self.editor.waiting_path.take() {
            self.open_in_editor(request);
        }
    }

    pub(crate) fn editor_command_done(&mut self, id: u64, result: StepResult) {
        let Some(flight) = self.editor.in_flight.remove(&id) else {
            return;
        };
        match flight {
            InFlight::Nvim(request) => {
                if result.ok() {
                    return;
                }
                self.editor.nvims.remove(&request.place.root);
                self.open_nvim_tab(request);
            }
            InFlight::App(program) => {
                if !result.ok() {
                    let detail = if result.timed_out {
                        "tiempo agotado"
                    } else {
                        result
                            .stderr
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .unwrap_or("error desconocido")
                    };
                    log::warn!(
                        "no se pudo abrir {} (código {:?}): {}",
                        program.name(),
                        result.code,
                        detail
                    );
                    self.toast(format!("No se pudo abrir {}", program.name()));
                }
            }
        }
    }

    fn open_nvim_tab(&mut self, request: OpenRequest) {
        let n = self.editor.next_socket;
        self.editor.next_socket += 1;
        let socket = socket_path(&std::env::temp_dir(), std::process::id(), n);
        let _ = std::fs::remove_file(&socket);
        let command = nvim_command(&socket, &request.file, request.line);
        let Some(pane) = self.open_command_tab(&request.place, command) else {
            return;
        };
        self.editor.nvims.retain(|_, entry| {
            self.panes.contains_key(&entry.pane)
                || (self.launches.has_first_command(entry.pane)
                    && self.session.locate(entry.pane).is_some())
        });
        self.editor
            .nvims
            .insert(request.place.root, NvimPane { pane, socket });
    }

    pub(crate) fn open_command_tab(
        &mut self,
        place: &FilePlace,
        command: String,
    ) -> Option<PaneId> {
        match place.task {
            Some(id) => {
                if !self.session.open_task_view(id) {
                    return None;
                }
            }
            None => {
                let idx = self
                    .session
                    .workspaces
                    .iter()
                    .position(|w| w.id == place.workspace)?;
                self.session.activate_workspace(idx);
                self.session.set_view(WorkspaceView::Principal);
            }
        }
        let pane = self.session.add_tab(place.root.clone())?;
        self.launches.set_first_command(pane, command);
        self.schedule_save();
        self.after_layout_change();
        Some(pane)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_program_encuentra_ejecutable_e_ignora_otros() {
        let base = std::env::temp_dir().join(format!("hw-find-program-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir_carpeta = base.join("carpeta");
        let dir_no_exec = base.join("no_exec");
        let dir_exec_1 = base.join("exec_1");
        let dir_exec_2 = base.join("exec_2");
        std::fs::create_dir_all(dir_carpeta.join("nvim")).unwrap();
        std::fs::create_dir_all(&dir_no_exec).unwrap();
        std::fs::create_dir_all(&dir_exec_1).unwrap();
        std::fs::create_dir_all(&dir_exec_2).unwrap();

        let no_exec = dir_no_exec.join("nvim");
        std::fs::write(&no_exec, "").unwrap();
        std::fs::set_permissions(&no_exec, std::fs::Permissions::from_mode(0o644)).unwrap();

        let exec_1 = dir_exec_1.join("nvim");
        std::fs::write(&exec_1, "").unwrap();
        std::fs::set_permissions(&exec_1, std::fs::Permissions::from_mode(0o755)).unwrap();

        let exec_2 = dir_exec_2.join("nvim");
        std::fs::write(&exec_2, "").unwrap();
        std::fs::set_permissions(&exec_2, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(find_program("", "nvim"), None);
        assert_eq!(find_program(".:rel/bin:exec_1", "nvim"), None);
        assert_eq!(find_program(&dir_carpeta.to_string_lossy(), "nvim"), None);
        assert_eq!(find_program(&dir_no_exec.to_string_lossy(), "nvim"), None);

        let path = format!(
            "relativa:{}:{}:{}:{}",
            dir_carpeta.display(),
            dir_no_exec.display(),
            dir_exec_1.display(),
            dir_exec_2.display()
        );
        assert_eq!(find_program(&path, "nvim"), Some(exec_1));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn socket_path_cabe_en_limite_macos() {
        let tmp = Path::new("/var/folders/ab/abcdefghijklmnopqrstuvwxyz0123/T/");
        let path = socket_path(tmp, 99999, 42);
        assert_eq!(
            path,
            PathBuf::from("/var/folders/ab/abcdefghijklmnopqrstuvwxyz0123/T/hw-nvim-99999-42.sock")
        );
        assert!(path.as_os_str().len() <= 104);

        let largo = socket_path(tmp, u32::MAX, 999_999);
        assert!(largo.as_os_str().len() <= 104);
    }

    #[test]
    fn nvim_action_decide_reusar_arrancando_o_nuevo() {
        let entry = NvimPane {
            pane: PaneId(7),
            socket: PathBuf::from("/tmp/hw-nvim-1-0.sock"),
        };

        assert_eq!(nvim_action(None, |_| true, |_| true), NvimAction::New);
        assert_eq!(
            nvim_action(Some(&entry), |_| false, |_| true),
            NvimAction::New
        );
        assert_eq!(
            nvim_action(Some(&entry), |_| true, |_| false),
            NvimAction::Starting(PaneId(7))
        );
        assert_eq!(
            nvim_action(Some(&entry), |_| true, |_| true),
            NvimAction::Reuse {
                pane: PaneId(7),
                socket: PathBuf::from("/tmp/hw-nvim-1-0.sock"),
            }
        );
    }

    #[test]
    fn nvim_config_dir_respeta_xdg_absoluto_y_cae_a_home() {
        let home = Path::new("/Users/ana");
        assert_eq!(
            nvim_config_dir_from(None, home),
            PathBuf::from("/Users/ana/.config/nvim")
        );
        assert_eq!(
            nvim_config_dir_from(Some(OsStr::new("")), home),
            PathBuf::from("/Users/ana/.config/nvim")
        );
        assert_eq!(
            nvim_config_dir_from(Some(OsStr::new("config/relativa")), home),
            PathBuf::from("/Users/ana/.config/nvim")
        );
        assert_eq!(
            nvim_config_dir_from(Some(OsStr::new("/Users/ana/mi-xdg")), home),
            PathBuf::from("/Users/ana/mi-xdg/nvim")
        );
    }

    #[test]
    fn diagnose_state_resuelve_neovim_zed_e_intellij() {
        assert_eq!(
            diagnose_state(
                EditorProgram::Neovim,
                false,
                |_| unreachable!(),
                |_| unreachable!(),
                || unreachable!(),
            ),
            EditorState::Reading
        );

        assert_eq!(
            diagnose_state(
                EditorProgram::Neovim,
                true,
                |_| None,
                |name| matches!(name, "brew" | "rg"),
                || NvimConfig::None,
            ),
            EditorState::NvimMissing {
                brew: true,
                tools: vec!["tree-sitter-cli", "fd"],
            }
        );

        assert_eq!(
            diagnose_state(
                EditorProgram::Neovim,
                true,
                |_| None,
                |_| false,
                || NvimConfig::None,
            ),
            EditorState::NvimMissing {
                brew: false,
                tools: vec!["tree-sitter-cli", "ripgrep", "fd"],
            }
        );

        assert_eq!(
            diagnose_state(
                EditorProgram::Neovim,
                true,
                |_| None,
                |name| matches!(name, "nvim" | "brew" | "tree-sitter" | "rg" | "fd"),
                || NvimConfig::LazyVim,
            ),
            EditorState::NvimReady {
                config: NvimConfig::LazyVim,
                brew: true,
                tools: vec![],
            }
        );

        assert_eq!(
            diagnose_state(
                EditorProgram::Neovim,
                true,
                |_| None,
                |name| name == "nvim",
                || NvimConfig::Custom,
            ),
            EditorState::NvimReady {
                config: NvimConfig::Custom,
                brew: false,
                tools: vec!["tree-sitter-cli", "ripgrep", "fd"],
            }
        );

        let zed = PathBuf::from("/Applications/Zed.app");
        assert_eq!(
            diagnose_state(
                EditorProgram::Zed,
                false,
                |_| Some(zed.clone()),
                |_| unreachable!(),
                || unreachable!(),
            ),
            EditorState::AppFound(zed)
        );
        assert_eq!(
            diagnose_state(
                EditorProgram::IntelliJ,
                false,
                |_| None,
                |_| unreachable!(),
                || unreachable!(),
            ),
            EditorState::AppMissing
        );
    }

    #[test]
    fn install_command_por_estado() {
        let dir = nvim_config_dir();

        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::Reading,
            }),
            None
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Zed,
                state: EditorState::AppFound(PathBuf::from("/Applications/Zed.app")),
            }),
            None
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::IntelliJ,
                state: EditorState::AppMissing,
            }),
            None
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimMissing {
                    brew: false,
                    tools: vec!["ripgrep"],
                },
            }),
            None
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimMissing {
                    brew: true,
                    tools: vec![],
                },
            }),
            Some("brew install neovim".to_string())
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimMissing {
                    brew: true,
                    tools: vec!["tree-sitter-cli", "ripgrep", "fd"],
                },
            }),
            Some("brew install neovim tree-sitter-cli ripgrep fd".to_string())
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::None,
                    brew: true,
                    tools: vec!["ripgrep"],
                },
            }),
            Some(install_lazyvim_command(&["ripgrep"], &dir))
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::None,
                    brew: false,
                    tools: vec![],
                },
            }),
            Some(install_lazyvim_command(&[], &dir))
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::None,
                    brew: false,
                    tools: vec!["fd"],
                },
            }),
            None
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::LazyVim,
                    brew: true,
                    tools: vec![],
                },
            }),
            None
        );
        assert_eq!(
            install_command(&EditorView {
                program: EditorProgram::Neovim,
                state: EditorState::NvimReady {
                    config: NvimConfig::Custom,
                    brew: true,
                    tools: vec!["ripgrep"],
                },
            }),
            None
        );
    }

    #[test]
    fn editor_view_status_y_lineas_en_cada_estado() {
        let dir = nvim_config_dir();

        let reading = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::Reading,
        };
        assert_eq!(reading.status_text(), "Buscando…");
        assert!(reading.info_lines().is_empty());

        let app_found = EditorView {
            program: EditorProgram::Zed,
            state: EditorState::AppFound(PathBuf::from("/Applications/Zed.app")),
        };
        assert_eq!(app_found.status_text(), "Listo");
        assert_eq!(
            app_found.info_lines(),
            vec![InfoLine {
                label: "App".to_string(),
                text: "/Applications/Zed.app".to_string(),
                tone: InfoTone::Normal,
            }]
        );

        let zed_missing = EditorView {
            program: EditorProgram::Zed,
            state: EditorState::AppMissing,
        };
        assert_eq!(zed_missing.status_text(), "Zed no está instalado");
        assert_eq!(
            zed_missing.info_lines(),
            vec![InfoLine {
                label: "Falta".to_string(),
                text: "no está en Aplicaciones".to_string(),
                tone: InfoTone::Alert,
            }]
        );

        let idea_missing = EditorView {
            program: EditorProgram::IntelliJ,
            state: EditorState::AppMissing,
        };
        assert_eq!(
            idea_missing.status_text(),
            "IntelliJ IDEA no está instalado"
        );
        assert_eq!(
            idea_missing.info_lines(),
            vec![InfoLine {
                label: "Falta".to_string(),
                text: "no está en Aplicaciones".to_string(),
                tone: InfoTone::Alert,
            }]
        );

        let nvim_missing_brew = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimMissing {
                brew: true,
                tools: vec!["ripgrep", "fd"],
            },
        };
        assert_eq!(nvim_missing_brew.status_text(), "Neovim no está instalado");
        assert_eq!(
            nvim_missing_brew.info_lines(),
            vec![InfoLine {
                label: "Comando".to_string(),
                text: "brew install neovim ripgrep fd".to_string(),
                tone: InfoTone::Normal,
            }]
        );

        let nvim_missing_no_brew = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimMissing {
                brew: false,
                tools: vec!["ripgrep"],
            },
        };
        assert_eq!(
            nvim_missing_no_brew.status_text(),
            "Neovim no está instalado"
        );
        assert_eq!(
            nvim_missing_no_brew.info_lines(),
            vec![InfoLine {
                label: "Falta".to_string(),
                text: "Homebrew, para instalarlo desde aquí (brew.sh)".to_string(),
                tone: InfoTone::Alert,
            }]
        );

        let lazy_ok = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::LazyVim,
                brew: true,
                tools: vec![],
            },
        };
        assert_eq!(lazy_ok.status_text(), "Listo, con LazyVim");
        assert!(lazy_ok.info_lines().is_empty());

        let lazy_tools = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::LazyVim,
                brew: true,
                tools: vec!["fd"],
            },
        };
        assert_eq!(lazy_tools.status_text(), "Listo, con LazyVim");
        assert_eq!(
            lazy_tools.info_lines(),
            vec![InfoLine {
                label: "Opcional".to_string(),
                text: "sin instalar: fd".to_string(),
                tone: InfoTone::Dim,
            }]
        );

        let custom_ok = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::Custom,
                brew: false,
                tools: vec![],
            },
        };
        assert_eq!(custom_ok.status_text(), "Listo, con tu configuración");
        assert!(custom_ok.info_lines().is_empty());

        let custom_tools = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::Custom,
                brew: false,
                tools: vec!["tree-sitter-cli", "ripgrep"],
            },
        };
        assert_eq!(custom_tools.status_text(), "Listo, con tu configuración");
        assert_eq!(
            custom_tools.info_lines(),
            vec![InfoLine {
                label: "Opcional".to_string(),
                text: "sin instalar: tree-sitter-cli, ripgrep".to_string(),
                tone: InfoTone::Dim,
            }]
        );

        let none_brew_tools = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::None,
                brew: true,
                tools: vec!["ripgrep"],
            },
        };
        assert_eq!(none_brew_tools.status_text(), "Listo, sin configuración");
        assert_eq!(
            none_brew_tools.info_lines(),
            vec![InfoLine {
                label: "Comando".to_string(),
                text: install_lazyvim_command(&["ripgrep"], &dir),
                tone: InfoTone::Normal,
            },]
        );

        let none_no_brew_no_tools = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::None,
                brew: false,
                tools: vec![],
            },
        };
        assert_eq!(
            none_no_brew_no_tools.status_text(),
            "Listo, sin configuración"
        );
        assert_eq!(
            none_no_brew_no_tools.info_lines(),
            vec![InfoLine {
                label: "Comando".to_string(),
                text: install_lazyvim_command(&[], &dir),
                tone: InfoTone::Normal,
            }]
        );

        let none_no_brew_tools = EditorView {
            program: EditorProgram::Neovim,
            state: EditorState::NvimReady {
                config: NvimConfig::None,
                brew: false,
                tools: vec!["fd"],
            },
        };
        assert_eq!(none_no_brew_tools.status_text(), "Listo, sin configuración");
        assert_eq!(
            none_no_brew_tools.info_lines(),
            vec![InfoLine {
                label: "Opcional".to_string(),
                text: "sin instalar: fd".to_string(),
                tone: InfoTone::Dim,
            }]
        );
    }
}
