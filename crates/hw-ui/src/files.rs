use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hw_core::files::{FileList, LIST_ARGS, split_line_suffix, split_name};
use hw_core::fuzzy::{FuzzyIndex, FuzzyQuery, match_positions};
use hw_core::tree::in_git_repo;
use hw_core::{ReviewTarget, Session, TaskId, WorkspaceId};
use hw_term::CommandSpec;

use crate::App;
use crate::editor::FilePlace;
use crate::picker::{Picker, PickerContent, PickerList};
use crate::task_close::error_detail;
use crate::task_launch::{StepResult, git_env};

const MAX_RECENT: usize = 20;
const FILES_LIMIT: usize = 16 * 1024 * 1024;
const FILES_TIMEOUT: Duration = Duration::from_secs(10);
const NO_PROJECT: &str = "Abre un proyecto para buscar sus archivos";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilesState {
    Loading(u64),
    Ready { cut: bool },
    NoGit,
    Failed,
}

pub(crate) struct FilePicker {
    pub place: FilePlace,
    pub files: FileList,
    pub state: FilesState,
}

#[derive(Debug, Default)]
pub(crate) struct RecentFiles {
    by_root: BTreeMap<PathBuf, Vec<String>>,
}

impl RecentFiles {
    pub fn add(&mut self, root: &Path, path: &str) {
        let list = self.by_root.entry(root.to_path_buf()).or_default();
        if let Some(pos) = list.iter().position(|item| item == path) {
            list.remove(pos);
        }
        list.insert(0, path.to_string());
        list.truncate(MAX_RECENT);
    }

    pub fn get(&self, root: &Path) -> &[String] {
        self.by_root.get(root).map_or(&[], Vec::as_slice)
    }
}

pub(crate) fn file_highlights(query: &FuzzyQuery, path: &str) -> (Vec<usize>, Vec<usize>) {
    let (dir, name) = split_name(path);
    let positions = match_positions(query, path, true);
    if dir.len() + name.len() == path.len() {
        return (positions, Vec::new());
    }
    let dir_len = dir.chars().count();
    let mut name_hits = Vec::new();
    let mut dir_hits = Vec::new();
    for pos in positions {
        if pos < dir_len {
            dir_hits.push(pos);
        } else if pos > dir_len {
            name_hits.push(pos - dir_len - 1);
        }
    }
    (name_hits, dir_hits)
}

#[derive(Debug, PartialEq, Eq)]
enum FilePlaceChoice {
    Ready(FilePlace),
    TaskWorkdir {
        workspace: WorkspaceId,
        task: TaskId,
    },
}

fn choose_file_place(
    session: &Session,
    shown: Option<(ReviewTarget, &Path)>,
    viewed_task: Option<TaskId>,
) -> Result<FilePlaceChoice, &'static str> {
    if let Some((target, workdir)) = shown {
        match target {
            ReviewTarget::Project(workspace) => {
                return Ok(FilePlaceChoice::Ready(FilePlace {
                    root: workdir.to_path_buf(),
                    workspace,
                    task: None,
                }));
            }
            ReviewTarget::Task(task_id) => {
                if let Some(workspace) = session
                    .workspaces
                    .iter()
                    .find(|w| w.tasks.iter().any(|t| t.id == task_id))
                    .map(|w| w.id)
                {
                    return Ok(FilePlaceChoice::Ready(FilePlace {
                        root: workdir.to_path_buf(),
                        workspace,
                        task: Some(task_id),
                    }));
                }
            }
        }
    }
    if let Some(id) = viewed_task
        && let Some(task) = session.task(id)
        && !task.is_closed()
        && task.has_workdir()
    {
        let workspace = session.active_workspace().map(|w| w.id).ok_or(NO_PROJECT)?;
        return Ok(FilePlaceChoice::TaskWorkdir {
            workspace,
            task: id,
        });
    }
    let ws = session.active_workspace().ok_or(NO_PROJECT)?;
    Ok(FilePlaceChoice::Ready(FilePlace {
        root: ws.root.clone(),
        workspace: ws.id,
        task: None,
    }))
}

#[derive(Debug, PartialEq, Eq)]
enum FilesOutcome {
    Ignored,
    Ready(u64),
    NoGit,
    Failed(String),
}

fn finish_files_picker(
    picker: &mut Picker,
    recent: &RecentFiles,
    id: u64,
    result: StepResult,
    truncated: bool,
    in_git: bool,
) -> FilesOutcome {
    let PickerContent::Files(fp) = &mut picker.content else {
        return FilesOutcome::Ignored;
    };
    if fp.state != FilesState::Loading(id) {
        return FilesOutcome::Ignored;
    }
    if result.ok() {
        let files = FileList::parse(result.stdout, truncated);
        let first: Vec<u32> = recent
            .get(&fp.place.root)
            .iter()
            .filter_map(|path| files.position(path))
            .collect();
        let started = Instant::now();
        let index = files.index();
        picker.list.set_index(index, first);
        let us = started.elapsed().as_micros() as u64;
        fp.files = files;
        fp.state = FilesState::Ready { cut: truncated };
        return FilesOutcome::Ready(us);
    }
    if !in_git {
        fp.state = FilesState::NoGit;
        return FilesOutcome::NoGit;
    }
    fp.state = FilesState::Failed;
    FilesOutcome::Failed(error_detail(&result).to_string())
}

impl App {
    pub(crate) fn file_place(&mut self) -> Result<FilePlace, &'static str> {
        let shown = self
            .review
            .as_ref()
            .map(|r| (r.target, r.workdir.as_path()))
            .or_else(|| {
                self.files_tree
                    .as_ref()
                    .map(|tree| (tree.target, tree.place.root.as_path()))
            })
            .or_else(|| {
                self.search
                    .as_ref()
                    .map(|search| (search.target, search.place.root.as_path()))
            });
        match choose_file_place(&self.session, shown, self.viewed_task())? {
            FilePlaceChoice::Ready(place) => Ok(place),
            FilePlaceChoice::TaskWorkdir { workspace, task } => Ok(FilePlace {
                root: self.task_active_workdir(task)?,
                workspace,
                task: Some(task),
            }),
        }
    }

    pub(crate) fn has_files_command(&self, id: u64) -> bool {
        matches!(
            &self.picker,
            Some(Picker {
                content: PickerContent::Files(FilePicker {
                    state: FilesState::Loading(pending),
                    ..
                }),
                ..
            }) if *pending == id
        )
    }

    pub(crate) fn open_files(&mut self) {
        let place = match self.file_place() {
            Ok(place) => place,
            Err(msg) => {
                self.toast(msg);
                return;
            }
        };
        self.close_picker();
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        let id = self.next_command_id();
        let cwd = place.root.clone();
        let list = PickerList::new(FuzzyIndex::default(), Vec::new()).with_clean(split_line_suffix);
        self.picker = Some(Picker {
            list,
            content: PickerContent::Files(FilePicker {
                place,
                files: FileList::default(),
                state: FilesState::Loading(id),
            }),
            caret: None,
        });
        self.needs_redraw = true;
        let mut env = git_env(&self.launches.effective_path());
        env.push(("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string()));
        self.reactor.run_command_with_limit(
            id,
            CommandSpec {
                program: "git".to_string(),
                args: LIST_ARGS.iter().map(|arg| (*arg).to_string()).collect(),
                cwd: Some(cwd),
                env,
                timeout: Some(FILES_TIMEOUT),
            },
            FILES_LIMIT,
        );
    }

    pub(crate) fn files_command_done(&mut self, id: u64, result: StepResult, truncated: bool) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let in_git = match &picker.content {
            PickerContent::Files(fp) => in_git_repo(&fp.place.root),
            _ => return,
        };
        match finish_files_picker(picker, &self.recent_files, id, result, truncated, in_git) {
            FilesOutcome::Ignored => {}
            FilesOutcome::Ready(us) => {
                self.stats.record_picker(us);
                self.needs_redraw = true;
            }
            FilesOutcome::NoGit => {
                self.needs_redraw = true;
            }
            FilesOutcome::Failed(detail) => {
                if let PickerContent::Files(fp) = &picker.content {
                    log::warn!(
                        "no se pudieron listar los archivos en {}: {detail}",
                        fp.place.root.display()
                    );
                }
                self.needs_redraw = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recientes_ordena_deduplica_limita_y_separa_por_carpeta() {
        let mut recientes = RecentFiles::default();
        let alfa = Path::new("/tmp/alfa");
        let beta = Path::new("/tmp/beta");

        assert!(recientes.get(alfa).is_empty());

        recientes.add(alfa, "a.rs");
        recientes.add(alfa, "b.rs");
        recientes.add(alfa, "a.rs");
        recientes.add(beta, "otro.rs");

        assert_eq!(recientes.get(alfa), ["a.rs", "b.rs"]);
        assert_eq!(recientes.get(beta), ["otro.rs"]);

        for i in 0..25 {
            recientes.add(alfa, &format!("f{i}.rs"));
        }
        let lista = recientes.get(alfa);
        assert_eq!(lista.len(), 20);
        assert_eq!(lista[0], "f24.rs");
        assert_eq!(lista[19], "f5.rs");
        assert!(!lista.iter().any(|p| p == "f4.rs"));
    }

    #[test]
    fn file_highlights_reparte_entre_nombre_y_carpeta() {
        let ruta = "crates/hw-ui/src/keys.rs";

        assert_eq!(
            file_highlights(&FuzzyQuery::new("keys"), ruta),
            (vec![0, 1, 2, 3], vec![])
        );
        assert_eq!(
            file_highlights(&FuzzyQuery::new("ui keys"), ruta),
            (vec![0, 1, 2, 3], vec![10, 11])
        );
        assert_eq!(
            file_highlights(&FuzzyQuery::new("src/keys"), ruta),
            (vec![0, 1, 2, 3], vec![13, 14, 15])
        );
        assert_eq!(
            file_highlights(&FuzzyQuery::new(""), ruta),
            (vec![], vec![])
        );
    }

    #[test]
    fn file_highlights_sin_carpeta_y_con_tildes() {
        assert_eq!(
            file_highlights(&FuzzyQuery::new("key"), "keys.rs"),
            (vec![0, 1, 2], vec![])
        );
        assert_eq!(
            file_highlights(&FuzzyQuery::new("cafe arbol"), "mis notas/café/árbol.md"),
            (vec![0, 1, 2, 3, 4], vec![10, 11, 12, 13])
        );
        assert_eq!(
            file_highlights(&FuzzyQuery::new("/keys"), "/keys.rs"),
            (vec![0, 1, 2, 3], vec![])
        );
    }

    #[test]
    fn choose_file_place_prioriza_visor_tarea_y_proyecto_activo() {
        let vacia = Session::new();
        assert_eq!(
            choose_file_place(&vacia, None, None),
            Err("Abre un proyecto para buscar sus archivos")
        );

        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/alfa"));
        session.add_workspace(PathBuf::from("/tmp/beta"));
        let ws_alfa = session.workspaces[0].id;
        let ws_beta = session.workspaces[1].id;

        session.active = 0;
        let t_pendiente = session
            .add_task("pendiente".into(), String::new(), 0)
            .unwrap();

        session.active = 1;
        let t_activa = session.add_task("activa".into(), String::new(), 0).unwrap();
        session.task_mut(t_activa).unwrap().worktree = Some(PathBuf::from("/tmp/wt-activa"));
        session.task_mut(t_activa).unwrap().status = hw_core::TaskStatus::Active;

        let t_cerrada = session
            .add_task("cerrada".into(), String::new(), 0)
            .unwrap();
        session.task_mut(t_cerrada).unwrap().worktree = Some(PathBuf::from("/tmp/wt-cerrada"));
        session.task_mut(t_cerrada).unwrap().status = hw_core::TaskStatus::Closed;

        assert_eq!(
            choose_file_place(
                &session,
                Some((ReviewTarget::Project(ws_alfa), Path::new("/tmp/alfa"))),
                Some(t_activa),
            ),
            Ok(FilePlaceChoice::Ready(FilePlace {
                root: PathBuf::from("/tmp/alfa"),
                workspace: ws_alfa,
                task: None,
            }))
        );

        assert_eq!(
            choose_file_place(
                &session,
                Some((ReviewTarget::Task(t_pendiente), Path::new("/tmp/wt-visor"))),
                Some(t_activa),
            ),
            Ok(FilePlaceChoice::Ready(FilePlace {
                root: PathBuf::from("/tmp/wt-visor"),
                workspace: ws_alfa,
                task: Some(t_pendiente),
            }))
        );

        assert_eq!(
            choose_file_place(&session, None, Some(t_activa)),
            Ok(FilePlaceChoice::TaskWorkdir {
                workspace: ws_beta,
                task: t_activa,
            })
        );

        assert_eq!(
            choose_file_place(&session, None, Some(t_cerrada)),
            Ok(FilePlaceChoice::Ready(FilePlace {
                root: PathBuf::from("/tmp/beta"),
                workspace: ws_beta,
                task: None,
            }))
        );

        assert_eq!(
            choose_file_place(&session, None, Some(t_pendiente)),
            Ok(FilePlaceChoice::Ready(FilePlace {
                root: PathBuf::from("/tmp/beta"),
                workspace: ws_beta,
                task: None,
            }))
        );

        assert_eq!(
            choose_file_place(&session, None, None),
            Ok(FilePlaceChoice::Ready(FilePlace {
                root: PathBuf::from("/tmp/beta"),
                workspace: ws_beta,
                task: None,
            }))
        );
    }

    fn picker_archivos(id: u64) -> Picker {
        Picker {
            list: PickerList::new(FuzzyIndex::default(), Vec::new()).with_clean(split_line_suffix),
            content: PickerContent::Files(FilePicker {
                place: FilePlace {
                    root: PathBuf::from("/tmp/repo"),
                    workspace: WorkspaceId(1),
                    task: None,
                },
                files: FileList::default(),
                state: FilesState::Loading(id),
            }),
            caret: None,
        }
    }

    #[test]
    fn finish_files_picker_maneja_ok_recientes_nogit_fallo_e_id_ajeno() {
        let mut recientes = RecentFiles::default();
        recientes.add(Path::new("/tmp/repo"), "faltante.rs");
        recientes.add(Path::new("/tmp/repo"), "src/b.rs");
        recientes.add(Path::new("/tmp/repo"), "src/a.rs");

        let mut picker = picker_archivos(7);
        let ok = StepResult {
            code: Some(0),
            stdout: "README.md\0src/a.rs\0src/b.rs\0incompleto".to_string(),
            stderr: String::new(),
            timed_out: false,
            cancelled: false,
        };
        assert_eq!(
            finish_files_picker(&mut picker, &recientes, 99, ok.clone(), true, true),
            FilesOutcome::Ignored
        );
        let outcome = finish_files_picker(&mut picker, &recientes, 7, ok, true, true);
        assert!(matches!(outcome, FilesOutcome::Ready(_)));
        assert_eq!(picker.list.rows, vec![1, 2, 0]);
        let PickerContent::Files(fp) = &picker.content else {
            panic!("se esperaba picker de archivos");
        };
        assert_eq!(fp.state, FilesState::Ready { cut: true });
        assert_eq!(fp.files.len(), 3);

        let mut no_git = picker_archivos(8);
        let err_no_git = StepResult {
            code: Some(128),
            stdout: String::new(),
            stderr:
                "fatal: no es un repositorio git (ni ninguno de los directorios superiores): .git\n"
                    .to_string(),
            timed_out: false,
            cancelled: false,
        };
        assert_eq!(
            finish_files_picker(&mut no_git, &recientes, 8, err_no_git, false, false),
            FilesOutcome::NoGit
        );
        let PickerContent::Files(fp) = &no_git.content else {
            panic!("se esperaba picker de archivos");
        };
        assert_eq!(fp.state, FilesState::NoGit);

        let mut fallo = picker_archivos(9);
        let timeout = StepResult {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            cancelled: false,
        };
        assert_eq!(
            finish_files_picker(&mut fallo, &recientes, 9, timeout, false, true),
            FilesOutcome::Failed("tiempo agotado".to_string())
        );
        let PickerContent::Files(fp) = &fallo.content else {
            panic!("se esperaba picker de archivos");
        };
        assert_eq!(fp.state, FilesState::Failed);

        let mut roto = picker_archivos(10);
        let err_en_repo = StepResult {
            code: Some(128),
            stdout: String::new(),
            stderr: "fatal: índice corrupto\n".to_string(),
            timed_out: false,
            cancelled: false,
        };
        assert_eq!(
            finish_files_picker(&mut roto, &recientes, 10, err_en_repo, false, true),
            FilesOutcome::Failed("fatal: índice corrupto".to_string())
        );
    }
}
