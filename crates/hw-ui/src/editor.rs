use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::editor::{nvim_command, nvim_open_expr};
use hw_core::{PaneId, TaskId, WorkspaceId, WorkspaceView};
use hw_term::CommandSpec;

use crate::App;
use crate::task_launch::{StepResult, git_env};

const NVIM_REMOTE_TIMEOUT: Duration = Duration::from_secs(2);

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
    waiting_path: Option<OpenRequest>,
    in_flight: BTreeMap<u64, OpenRequest>,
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
    pub(crate) fn open_in_editor(&mut self, request: OpenRequest) {
        if !request.place.root.is_dir() {
            self.toast("La carpeta ya no existe");
            return;
        }
        if !request.file.is_file() {
            self.toast("El archivo ya no existe");
            return;
        }
        if !self.ensure_login_path() {
            self.editor.waiting_path = Some(request);
            return;
        }
        let path = self.launches.effective_path();
        let Some(nvim) = find_program(&path, "nvim") else {
            self.toast("Neovim no está instalado");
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
                self.editor.in_flight.insert(cmd_id, request);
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
            NvimAction::New => {
                self.open_nvim_tab(request);
            }
        }
    }

    pub(crate) fn resume_editor(&mut self) {
        if let Some(request) = self.editor.waiting_path.take() {
            self.open_in_editor(request);
        }
    }

    pub(crate) fn editor_command_done(&mut self, id: u64, result: StepResult) {
        let Some(request) = self.editor.in_flight.remove(&id) else {
            return;
        };
        if result.ok() {
            return;
        }
        self.editor.nvims.remove(&request.place.root);
        self.open_nvim_tab(request);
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
}
