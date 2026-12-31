use std::collections::{BTreeSet, VecDeque};
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hw_core::git::{
    ChangedFile, DiffTarget, changed_files_args, parse_changed_files, parse_untracked_files,
    untracked_files_args,
};
use hw_core::tree::{
    ChangeMarks, FileTree, Listing, RowKind, TreeStep, ignored_args, in_git_repo, parse_ignored,
    read_folder,
};
use hw_core::{MainScreen, PaneId, ReviewTarget};
use hw_term::CommandSpec;

use crate::editor::{FilePlace, OpenRequest};
use crate::review::{PROJECT_DIR_MISSING, review_base, review_target_alive};
use crate::review_rows::RowScroll;
use crate::task_close::error_detail;
use crate::task_launch::{StepResult, git_env};
use crate::{App, keys};

const IGNORED_TIMEOUT: Duration = Duration::from_secs(10);
const MARKS_TIMEOUT: Duration = Duration::from_secs(30);
const TREE_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

pub(crate) const TREE_KEYS: &[(&str, &str)] = &[
    ("↑↓  jk", "Mover la selección"),
    ("→  l", "Abrir la carpeta o entrar en ella"),
    ("←  h", "Cerrar la carpeta o ir a la que la contiene"),
    (
        "↩  e",
        "Abrir el archivo en el editor, o abrir y cerrar la carpeta",
    ),
    ("Espacio  ⇧Espacio", "Página siguiente o anterior"),
    ("g  G", "Ir al inicio o al final"),
    ("r", "Volver a leer las carpetas abiertas"),
    ("Esc  q", "Cerrar el árbol"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeKey {
    Close,
    Rows(isize),
    Page(isize),
    Top,
    Bottom,
    Expand,
    Collapse,
    Activate,
    Refresh,
}

pub(crate) fn tree_key(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<TreeKey> {
    if mods & (keys::MOD_CMD | keys::MOD_CTRL | keys::MOD_ALT) != 0 {
        return None;
    }
    if let Some(k) = key {
        match k {
            "escape" if mods == 0 => return Some(TreeKey::Close),
            "up" if mods == 0 => return Some(TreeKey::Rows(-1)),
            "down" if mods == 0 => return Some(TreeKey::Rows(1)),
            "left" if mods == 0 => return Some(TreeKey::Collapse),
            "right" if mods == 0 => return Some(TreeKey::Expand),
            "pageup" if mods == 0 => return Some(TreeKey::Page(-1)),
            "pagedown" if mods == 0 => return Some(TreeKey::Page(1)),
            "home" if mods == 0 => return Some(TreeKey::Top),
            "end" if mods == 0 => return Some(TreeKey::Bottom),
            "enter" if mods == 0 => return Some(TreeKey::Activate),
            "space" => {
                return Some(if mods & keys::MOD_SHIFT != 0 {
                    TreeKey::Page(-1)
                } else {
                    TreeKey::Page(1)
                });
            }
            _ => {}
        }
    }
    match text {
        Some("q") => Some(TreeKey::Close),
        Some("k") => Some(TreeKey::Rows(-1)),
        Some("j") => Some(TreeKey::Rows(1)),
        Some("h") => Some(TreeKey::Collapse),
        Some("l") => Some(TreeKey::Expand),
        Some("e") => Some(TreeKey::Activate),
        Some("g") => Some(TreeKey::Top),
        Some("G") => Some(TreeKey::Bottom),
        Some("r") => Some(TreeKey::Refresh),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TreeMemory {
    open: BTreeSet<String>,
    selected: Option<String>,
}

#[derive(Debug)]
enum MarkRead {
    Waiting(u64),
    Done(Vec<ChangedFile>),
}

#[derive(Debug, PartialEq, Eq)]
enum ReadStep {
    Idle,
    Applied,
    Check(String, Listing),
}

#[derive(Debug, PartialEq, Eq)]
enum TreeDone {
    Ignored,
    Waiting,
    Marks,
    Folder { unfiltered: Option<String> },
}

pub(crate) struct TreeScreen {
    pub target: ReviewTarget,
    pub place: FilePlace,
    pub in_git: bool,
    pub tree: FileTree,
    pub marks: ChangeMarks,
    pub scroll: RowScroll,
    base: Option<String>,
    reveal: bool,
    restoring: Option<String>,
    reads: VecDeque<String>,
    reading: Option<(u64, String, Listing)>,
    mark_reads: Option<[MarkRead; 2]>,
}

fn filter_ignored(listing: &mut Listing, result: &StepResult) -> bool {
    let answered = matches!(result.code, Some(0 | 1)) && !result.timed_out && !result.cancelled;
    if answered {
        listing.remove_ignored(&parse_ignored(&result.stdout));
    }
    answered
}

fn folder_dir(root: &Path, path: &str) -> PathBuf {
    if path.is_empty() {
        root.to_path_buf()
    } else {
        root.join(path)
    }
}

impl TreeScreen {
    fn new(
        target: ReviewTarget,
        place: FilePlace,
        in_git: bool,
        base: Option<String>,
        memory: TreeMemory,
    ) -> Self {
        Self {
            target,
            place,
            in_git,
            tree: FileTree::new(memory.open, memory.selected.clone()),
            marks: ChangeMarks::default(),
            scroll: RowScroll::default(),
            base,
            reveal: true,
            restoring: memory.selected,
            reads: VecDeque::new(),
            reading: None,
            mark_reads: None,
        }
    }

    fn memory(&self) -> TreeMemory {
        TreeMemory {
            open: self.tree.open_folders().clone(),
            selected: self
                .restoring
                .clone()
                .or_else(|| self.tree.selected_row().map(|row| row.path.clone())),
        }
    }

    pub(crate) fn window(&mut self, capacity: usize) -> Range<usize> {
        let total = self.tree.rows().len();
        let window = self.scroll.window(total, capacity);
        if !self.reveal || capacity == 0 {
            return window;
        }
        self.reveal = false;
        let Some(selected) = self.tree.selected() else {
            return window;
        };
        let notes = self
            .tree
            .rows()
            .iter()
            .skip(selected + 1)
            .take_while(|row| !row.selectable())
            .count();
        let last = selected + notes.min(capacity - 1);
        let target = if selected < window.start {
            selected
        } else if last >= window.end {
            last + 1 - capacity
        } else {
            return window;
        };
        self.scroll.to(target);
        self.scroll.window(total, capacity)
    }

    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.command_ids().any(|pending| pending == id)
    }

    fn command_ids(&self) -> impl Iterator<Item = u64> {
        let marks = self
            .mark_reads
            .iter()
            .flatten()
            .filter_map(|read| match read {
                MarkRead::Waiting(id) => Some(*id),
                MarkRead::Done(_) => None,
            });
        self.reading.iter().map(|(id, ..)| *id).chain(marks)
    }

    fn queue_open_folders(&mut self) {
        for path in self.tree.to_read() {
            if !self.reads.contains(&path) {
                self.reads.push_back(path);
            }
        }
    }

    fn queue_first(&mut self, path: String) {
        self.reads.retain(|other| *other != path);
        self.reads.push_front(path);
    }

    fn next_read(&mut self) -> ReadStep {
        if self.reading.is_some() {
            return ReadStep::Idle;
        }
        let path = loop {
            let Some(path) = self.reads.pop_front() else {
                return ReadStep::Idle;
            };
            if path.is_empty() || self.tree.open_folders().contains(&path) {
                break path;
            }
        };
        match read_folder(&folder_dir(&self.place.root, &path)) {
            Ok(listing) if self.in_git && !listing.entries.is_empty() => {
                return ReadStep::Check(path, listing);
            }
            Ok(listing) => {
                self.tree.set_folder(&path, listing);
                self.rows_changed();
            }
            Err(err) => self.read_failed(&path, err.kind()),
        }
        ReadStep::Applied
    }

    fn read_failed(&mut self, path: &str, kind: ErrorKind) {
        let gone = matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory);
        if !gone || path.is_empty() {
            self.tree.set_failed(path);
        } else {
            self.tree.remove_folder(path);
            if self.tree.rows().iter().any(|row| row.path == path) {
                let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                self.queue_first(parent.to_string());
            }
        }
        self.rows_changed();
    }

    fn rows_changed(&mut self) {
        if self.restoring.is_some() {
            self.reveal = true;
            if self.reads.is_empty() && self.reading.is_none() {
                self.restoring = None;
            }
        }
    }

    fn marks_args(&self) -> [Vec<String>; 2] {
        let target = match self.base.as_deref() {
            Some(base) => DiffTarget::MergeBase(base),
            None => DiffTarget::Head,
        };
        [changed_files_args(target), untracked_files_args()]
    }

    fn begin_marks(&mut self, ids: [u64; 2]) -> Vec<u64> {
        self.mark_reads
            .replace(ids.map(MarkRead::Waiting))
            .into_iter()
            .flatten()
            .filter_map(|read| match read {
                MarkRead::Waiting(id) => Some(id),
                MarkRead::Done(_) => None,
            })
            .collect()
    }

    fn finish(&mut self, id: u64, result: &StepResult) -> TreeDone {
        if let Some((_, path, mut listing)) = self.reading.take_if(|(pending, ..)| *pending == id) {
            let filtered = filter_ignored(&mut listing, result);
            self.tree.set_folder(&path, listing);
            self.rows_changed();
            return TreeDone::Folder {
                unfiltered: (!filtered).then_some(path),
            };
        }
        self.finish_marks(id, result)
    }

    fn finish_marks(&mut self, id: u64, result: &StepResult) -> TreeDone {
        let Some(reads) = self.mark_reads.as_mut() else {
            return TreeDone::Ignored;
        };
        let Some(slot) = reads
            .iter()
            .position(|read| matches!(read, MarkRead::Waiting(pending) if *pending == id))
        else {
            return TreeDone::Ignored;
        };
        let files = match slot {
            _ if !result.ok() => Vec::new(),
            0 => parse_changed_files(&result.stdout),
            _ => parse_untracked_files(&result.stdout),
        };
        reads[slot] = MarkRead::Done(files);
        let [MarkRead::Done(changed), MarkRead::Done(untracked)] = reads else {
            return TreeDone::Waiting;
        };
        self.marks = ChangeMarks::new(
            changed
                .iter()
                .chain(untracked.iter())
                .map(|file| (file.path.as_str(), file.kind)),
        );
        self.mark_reads = None;
        TreeDone::Marks
    }

    fn step(&mut self, key: TreeKey) -> TreeStep {
        self.restoring = None;
        self.reveal = true;
        let moved = match key {
            TreeKey::Rows(delta) => self.tree.move_by(delta),
            TreeKey::Page(delta) => {
                let page = isize::try_from(self.scroll.page()).unwrap_or(isize::MAX);
                self.tree.move_by(delta.saturating_mul(page))
            }
            TreeKey::Top => self.tree.to_edge(false),
            TreeKey::Bottom => self.tree.to_edge(true),
            TreeKey::Expand => return self.tree.expand(),
            TreeKey::Collapse => return self.tree.collapse(),
            TreeKey::Activate => return self.tree.toggle(),
            TreeKey::Close | TreeKey::Refresh => false,
        };
        if moved {
            TreeStep::Changed
        } else {
            TreeStep::None
        }
    }
}

impl App {
    pub(crate) fn screen_place(&mut self, target: ReviewTarget) -> Result<FilePlace, &'static str> {
        match target {
            ReviewTarget::Task(id) => {
                let root = self.task_active_workdir(id)?;
                let workspace = self
                    .session
                    .workspaces
                    .iter()
                    .find(|ws| ws.tasks.iter().any(|task| task.id == id))
                    .map(|ws| ws.id)
                    .ok_or("La tarea ya no existe")?;
                Ok(FilePlace {
                    root,
                    workspace,
                    task: Some(id),
                })
            }
            ReviewTarget::Project(id) => {
                let root = self
                    .session
                    .workspaces
                    .iter()
                    .find(|ws| ws.id == id)
                    .map(|ws| ws.root.clone())
                    .filter(|root| root.is_dir())
                    .ok_or(PROJECT_DIR_MISSING)?;
                Ok(FilePlace {
                    root,
                    workspace: id,
                    task: None,
                })
            }
        }
    }

    pub(crate) fn open_tree(&mut self, target: ReviewTarget) -> bool {
        let place = match self.screen_place(target) {
            Ok(place) => place,
            Err(msg) => {
                self.toast(msg);
                return false;
            }
        };
        self.drop_tree();
        if !self.session.open_screen(MainScreen::Files(target)) {
            return false;
        }
        let base = target
            .task()
            .and_then(|id| self.session.task(id))
            .and_then(|task| review_base(task, &self.config.tasks.base));
        let memory = self.tree_memory.get(&target).cloned().unwrap_or_default();
        let in_git = in_git_repo(&place.root);
        self.files_tree = Some(TreeScreen::new(target, place, in_git, base, memory));
        self.refresh_tree();
        self.after_layout_change();
        true
    }

    pub(crate) fn toggle_tree(&mut self) {
        if let Some(MainScreen::Files(_)) = self.session.screen {
            self.close_screen();
        } else if let Some(target) = self.code_target() {
            self.open_tree(target);
        }
    }

    pub(crate) fn code_target(&mut self) -> Option<ReviewTarget> {
        if let Some(screen) = self.session.screen {
            return Some(screen.target());
        }
        match self.file_place() {
            Ok(place) => Some(
                place
                    .task
                    .map_or(ReviewTarget::Project(place.workspace), ReviewTarget::Task),
            ),
            Err(msg) => {
                self.toast(msg);
                None
            }
        }
    }

    fn drop_tree(&mut self) {
        if let Some(screen) = self.files_tree.take() {
            for id in screen.command_ids() {
                self.reactor.cancel_command(id);
            }
            self.tree_memory.insert(screen.target, screen.memory());
        }
    }

    pub(crate) fn prune_tree(&mut self) {
        if let Some(screen) = &self.files_tree
            && self.session.screen != Some(MainScreen::Files(screen.target))
        {
            self.drop_tree();
        }
        self.tree_memory
            .retain(|&target, _| review_target_alive(&self.session, target));
    }

    pub(crate) fn refresh_tree(&mut self) {
        let Some(screen) = self.files_tree.as_mut() else {
            return;
        };
        screen.queue_open_folders();
        self.read_folders();
        self.read_tree_marks();
    }

    pub(crate) fn tree_pane_settled(&mut self, pane: PaneId) {
        if self
            .files_tree
            .as_ref()
            .is_some_and(|screen| self.pane_in_target(pane, screen.target))
        {
            self.refresh_tree();
        }
    }

    fn run_tree_command(&self, id: u64, args: Vec<String>, cwd: PathBuf, timeout: Duration) {
        let mut env = git_env(&self.launches.effective_path());
        env.push(("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string()));
        self.reactor.run_command_with_limit(
            id,
            CommandSpec {
                program: "git".to_string(),
                args,
                cwd: Some(cwd),
                env,
                timeout: Some(timeout),
            },
            TREE_OUTPUT_LIMIT,
        );
    }

    fn read_folders(&mut self) {
        loop {
            let started = Instant::now();
            let Some(step) = self.files_tree.as_mut().map(TreeScreen::next_read) else {
                return;
            };
            if step == ReadStep::Idle {
                return;
            }
            self.stats.record_tree(started.elapsed().as_micros() as u64);
            self.needs_redraw = true;
            if let ReadStep::Check(path, listing) = step {
                self.check_ignored(path, listing);
                return;
            }
        }
    }

    fn check_ignored(&mut self, path: String, listing: Listing) {
        let id = self.next_command_id();
        let Some(screen) = self.files_tree.as_mut() else {
            return;
        };
        let args = ignored_args(&listing);
        let cwd = folder_dir(&screen.place.root, &path);
        screen.reading = Some((id, path, listing));
        self.run_tree_command(id, args, cwd, IGNORED_TIMEOUT);
    }

    fn read_tree_marks(&mut self) {
        let ids = [self.next_command_id(), self.next_command_id()];
        let Some(screen) = self.files_tree.as_mut().filter(|screen| screen.in_git) else {
            return;
        };
        let root = screen.place.root.clone();
        let commands = screen.marks_args();
        for replaced in screen.begin_marks(ids) {
            self.reactor.cancel_command(replaced);
        }
        for (id, args) in ids.into_iter().zip(commands) {
            self.run_tree_command(id, args, root.clone(), MARKS_TIMEOUT);
        }
    }

    pub(crate) fn tree_command_done(&mut self, id: u64, result: StepResult) {
        let Some(screen) = self.files_tree.as_mut() else {
            return;
        };
        let started = Instant::now();
        let done = screen.finish(id, &result);
        self.stats.record_tree(started.elapsed().as_micros() as u64);
        match done {
            TreeDone::Ignored | TreeDone::Waiting => {}
            TreeDone::Marks => self.needs_redraw = true,
            TreeDone::Folder { unfiltered } => {
                if let Some(path) = unfiltered {
                    log::warn!(
                        "no se pudo saber qué ignora Git en {}: {}",
                        folder_dir(&screen.place.root, &path).display(),
                        error_detail(&result)
                    );
                }
                self.needs_redraw = true;
                self.read_folders();
            }
        }
    }

    pub(crate) fn tree_input(&mut self, mods: u8, key: Option<&str>, text: Option<&str>) {
        let Some(action) = tree_key(mods, key, text) else {
            return;
        };
        match action {
            TreeKey::Close => self.close_screen(),
            TreeKey::Refresh => self.refresh_tree(),
            TreeKey::Activate => self.tree_activate(),
            _ => self.tree_step(action),
        }
    }

    pub(crate) fn tree_click(&mut self, row: usize) {
        let Some(screen) = self.files_tree.as_mut() else {
            return;
        };
        screen.tree.select(row);
        if screen.tree.selected() == Some(row) {
            self.tree_activate();
        }
    }

    pub(crate) fn tree_wheel(&mut self, rows: f32) {
        if let Some(screen) = self.files_tree.as_mut() {
            screen.restoring = None;
            if screen.scroll.by(rows) {
                self.needs_redraw = true;
            }
        }
    }

    fn tree_step(&mut self, key: TreeKey) {
        let Some(screen) = self.files_tree.as_mut() else {
            return;
        };
        if let TreeStep::Read(path) = screen.step(key) {
            screen.queue_first(path);
            self.read_folders();
        }
        self.needs_redraw = true;
    }

    fn tree_activate(&mut self) {
        let Some((screen, row)) = self
            .files_tree
            .as_ref()
            .and_then(|screen| Some((screen, screen.tree.selected_row()?)))
        else {
            return;
        };
        match row.kind {
            RowKind::Folder { .. } => self.tree_step(TreeKey::Activate),
            RowKind::FolderLink => {
                self.toast("Es un enlace a otra carpeta");
                self.needs_redraw = true;
            }
            RowKind::File => {
                let place = screen.place.clone();
                let file = place.root.join(&row.path);
                self.recent_files.add(&place.root, &row.path);
                self.needs_redraw = true;
                self.open_in_editor(OpenRequest {
                    place,
                    file,
                    line: None,
                });
            }
            RowKind::Loading | RowKind::Empty | RowKind::Failed | RowKind::Cut => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use hw_core::WorkspaceId;
    use hw_core::git::ChangeKind;
    use hw_core::tree::{Entry, EntryKind};

    use super::*;
    use crate::keys::{MOD_ALT, MOD_CMD, MOD_CTRL, MOD_SHIFT};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("hw-ui-arbol-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn screen_at(root: &Path, in_git: bool, memory: TreeMemory) -> TreeScreen {
        TreeScreen::new(
            ReviewTarget::Project(WorkspaceId(1)),
            FilePlace {
                root: root.to_path_buf(),
                workspace: WorkspaceId(1),
                task: None,
            },
            in_git,
            None,
            memory,
        )
    }

    fn screen(memory: TreeMemory) -> TreeScreen {
        screen_at(Path::new("/tmp/hw-no-existe"), true, memory)
    }

    fn memory(open: &[&str], selected: Option<&str>) -> TreeMemory {
        TreeMemory {
            open: open.iter().map(|path| path.to_string()).collect(),
            selected: selected.map(str::to_string),
        }
    }

    fn listing(entries: &[(&str, EntryKind)]) -> Listing {
        Listing {
            entries: entries
                .iter()
                .map(|&(name, kind)| Entry {
                    name: name.to_string(),
                    kind,
                })
                .collect(),
            cut: false,
        }
    }

    fn files(count: usize) -> Listing {
        let names: Vec<String> = (0..count).map(|i| format!("f{i:03}")).collect();
        let entries: Vec<(&str, EntryKind)> = names
            .iter()
            .map(|name| (name.as_str(), EntryKind::File))
            .collect();
        listing(&entries)
    }

    fn result(code: Option<i32>, stdout: &str) -> StepResult {
        StepResult {
            code,
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn paths(screen: &TreeScreen) -> Vec<&str> {
        screen
            .tree
            .rows()
            .iter()
            .filter(|row| row.selectable())
            .map(|row| row.path.as_str())
            .collect()
    }

    #[test]
    fn tree_key_reconoce_flechas_letras_y_paginas() {
        let cases = [
            ("escape", TreeKey::Close),
            ("up", TreeKey::Rows(-1)),
            ("down", TreeKey::Rows(1)),
            ("left", TreeKey::Collapse),
            ("right", TreeKey::Expand),
            ("pageup", TreeKey::Page(-1)),
            ("pagedown", TreeKey::Page(1)),
            ("home", TreeKey::Top),
            ("end", TreeKey::Bottom),
            ("enter", TreeKey::Activate),
            ("space", TreeKey::Page(1)),
        ];
        for (key, expected) in cases {
            assert_eq!(tree_key(0, Some(key), None), Some(expected), "{key}");
            for mods in [MOD_CMD, MOD_CTRL, MOD_ALT] {
                assert_eq!(tree_key(mods, Some(key), None), None, "{key}");
            }
        }
        assert_eq!(
            tree_key(MOD_SHIFT, Some("space"), Some(" ")),
            Some(TreeKey::Page(-1))
        );
        assert_eq!(tree_key(MOD_SHIFT, Some("enter"), None), None);

        let letters = [
            ("q", TreeKey::Close),
            ("k", TreeKey::Rows(-1)),
            ("j", TreeKey::Rows(1)),
            ("h", TreeKey::Collapse),
            ("l", TreeKey::Expand),
            ("e", TreeKey::Activate),
            ("g", TreeKey::Top),
            ("G", TreeKey::Bottom),
            ("r", TreeKey::Refresh),
        ];
        for (text, expected) in letters {
            assert_eq!(tree_key(0, Some(text), Some(text)), Some(expected));
        }
        assert_eq!(tree_key(0, Some("x"), Some("x")), None);
        assert_eq!(tree_key(0, None, None), None);
    }

    #[test]
    fn window_revela_la_seleccion_solo_despues_de_moverla() {
        let mut s = screen(TreeMemory::default());
        s.tree.set_folder("", files(50));

        assert_eq!(s.window(10), 0..10);
        s.step(TreeKey::Bottom);
        assert_eq!(s.window(10), 40..50);

        assert!(s.scroll.by(-20.0));
        assert_eq!(s.window(10), 20..30);
        assert_eq!(s.window(10), 20..30);

        s.step(TreeKey::Rows(-1));
        assert_eq!(s.tree.selected(), Some(48));
        assert_eq!(s.window(10), 39..49);

        s.step(TreeKey::Top);
        assert_eq!(s.window(0), 39..39);
        assert_eq!(s.window(10), 0..10);

        s.step(TreeKey::Page(1));
        assert_eq!(s.tree.selected(), Some(9));
    }

    #[test]
    fn window_muestra_tambien_la_nota_que_sigue_a_la_seleccion() {
        let mut s = screen(TreeMemory::default());
        let mut cut = files(50);
        cut.cut = true;
        s.tree.set_folder("", cut);
        s.step(TreeKey::Bottom);
        assert_eq!(s.tree.selected(), Some(49));
        assert_eq!(s.window(10), 41..51);

        s.step(TreeKey::Bottom);
        assert_eq!(s.window(1), 49..50);
    }

    #[test]
    fn al_reabrir_se_revela_lo_recordado_hasta_terminar_de_leer() {
        let mut s = screen(memory(&["a"], Some("z")));
        s.queue_open_folders();
        assert_eq!(s.reads, ["", "a"]);
        assert_eq!(s.window(5), 0..1);
        assert_eq!(s.memory(), memory(&["a"], Some("z")));

        s.reads.pop_front();
        s.tree.set_folder(
            "",
            listing(&[("a", EntryKind::Folder), ("z", EntryKind::File)]),
        );
        s.rows_changed();
        assert_eq!(s.window(5), 0..3);

        s.reads.pop_front();
        s.tree.set_folder("a", files(20));
        s.rows_changed();
        assert_eq!(
            s.tree.selected_row().map(|row| row.path.as_str()),
            Some("z")
        );
        assert_eq!(s.window(5), 17..22);

        assert!(s.scroll.by(-10.0));
        s.tree.set_folder("a", files(21));
        s.rows_changed();
        assert_eq!(s.window(5), 7..12);
    }

    #[test]
    fn la_cola_no_repite_y_da_prioridad_a_lo_recien_abierto() {
        let mut s = screen(memory(&["a", "a/b", "c"], None));
        s.queue_open_folders();
        s.queue_open_folders();
        assert_eq!(s.reads, ["", "a", "a/b", "c"]);

        s.queue_first("c".to_string());
        assert_eq!(s.reads, ["c", "", "a", "a/b"]);
        s.queue_first("nueva".to_string());
        assert_eq!(s.reads, ["nueva", "c", "", "a", "a/b"]);
    }

    #[test]
    fn next_read_lee_de_a_una_y_salta_lo_que_ya_se_cerro() {
        let dir = TempDir::new("cola");
        std::fs::create_dir(dir.0.join("a")).unwrap();
        std::fs::write(dir.0.join("a/x.rs"), "").unwrap();
        std::fs::create_dir(dir.0.join("vacia")).unwrap();

        let mut s = screen_at(&dir.0, true, memory(&["a", "vacia"], None));
        s.queue_open_folders();
        let ReadStep::Check(path, root) = s.next_read() else {
            panic!("la raíz tiene elementos que consultar");
        };
        assert_eq!(path, "");
        s.reading = Some((7, path, root));
        assert_eq!(s.next_read(), ReadStep::Idle);
        assert_eq!(s.reads, ["a", "vacia"]);
        assert_eq!(
            s.finish(7, &result(Some(1), "")),
            TreeDone::Folder { unfiltered: None }
        );

        s.tree.collapse();
        assert!(!s.tree.open_folders().contains("a"));
        assert_eq!(s.next_read(), ReadStep::Applied);
        assert_eq!(s.next_read(), ReadStep::Idle);
        assert_eq!(paths(&s), ["a", "vacia"]);
        assert!(s.tree.rows().iter().any(|row| row.kind == RowKind::Empty));
    }

    #[test]
    fn sin_git_se_leen_todas_sin_consultar_lo_ignorado() {
        let dir = TempDir::new("sin-git");
        std::fs::create_dir(dir.0.join("a")).unwrap();
        std::fs::write(dir.0.join("a/x.rs"), "").unwrap();

        let mut s = screen_at(&dir.0, false, memory(&["a"], None));
        s.queue_open_folders();
        assert_eq!(s.next_read(), ReadStep::Applied);
        assert_eq!(s.next_read(), ReadStep::Applied);
        assert_eq!(s.next_read(), ReadStep::Idle);
        assert_eq!(paths(&s), ["a", "a/x.rs"]);
    }

    #[test]
    fn una_carpeta_que_ya_no_esta_se_quita_y_se_relee_la_que_la_contenia() {
        let dir = TempDir::new("borrada");
        std::fs::create_dir_all(dir.0.join("a/b")).unwrap();
        std::fs::create_dir(dir.0.join("c")).unwrap();

        let mut s = screen_at(&dir.0, false, memory(&["a", "a/b", "c"], None));
        s.queue_open_folders();
        while s.next_read() != ReadStep::Idle {}
        assert_eq!(paths(&s), ["a", "a/b", "c"]);

        std::fs::remove_dir(dir.0.join("a/b")).unwrap();
        std::fs::remove_dir(dir.0.join("c")).unwrap();
        std::fs::write(dir.0.join("c"), "").unwrap();
        s.queue_first("a/b".to_string());
        assert_eq!(s.next_read(), ReadStep::Applied);
        assert_eq!(s.reads, ["a"]);
        assert_eq!(s.next_read(), ReadStep::Applied);
        assert_eq!(paths(&s), ["a", "c"]);

        s.queue_first("c".to_string());
        while s.next_read() != ReadStep::Idle {}
        assert!(!s.tree.open_folders().contains("c"));
        let row = s.tree.rows().iter().find(|row| row.path == "c").unwrap();
        assert_eq!(row.kind, RowKind::File);
    }

    #[test]
    fn la_raiz_que_no_se_puede_leer_queda_como_fallida() {
        let mut s = screen(TreeMemory::default());
        s.queue_open_folders();
        assert_eq!(s.next_read(), ReadStep::Applied);
        assert_eq!(s.next_read(), ReadStep::Idle);
        assert_eq!(s.tree.rows().len(), 1);
        assert_eq!(s.tree.rows()[0].kind, RowKind::Failed);
    }

    #[test]
    fn filter_ignored_filtra_con_cero_y_uno_y_deja_todo_si_falla() {
        let all = listing(&[("src", EntryKind::Folder), ("target", EntryKind::Folder)]);

        let mut some = all.clone();
        assert!(filter_ignored(&mut some, &result(Some(0), "./target\n")));
        assert_eq!(some, listing(&[("src", EntryKind::Folder)]));

        let mut none = all.clone();
        assert!(filter_ignored(&mut none, &result(Some(1), "")));
        assert_eq!(none, all);

        for failed in [
            result(Some(128), "./target\n"),
            result(None, "./target\n"),
            StepResult {
                timed_out: true,
                ..result(Some(0), "./target\n")
            },
        ] {
            let mut unfiltered = all.clone();
            assert!(!filter_ignored(&mut unfiltered, &failed));
            assert_eq!(unfiltered, all);
        }
    }

    #[test]
    fn finish_ignora_respuestas_ajenas_y_avisa_si_no_se_filtro() {
        let mut s = screen(TreeMemory::default());
        assert_eq!(s.finish(1, &result(Some(0), "")), TreeDone::Ignored);

        s.reading = Some((5, String::new(), files(2)));
        assert!(s.has_command(5));
        assert!(!s.has_command(4));
        assert_eq!(s.finish(4, &result(Some(0), "./f000\n")), TreeDone::Ignored);
        assert!(s.has_command(5));

        assert_eq!(
            s.finish(5, &result(Some(128), "")),
            TreeDone::Folder {
                unfiltered: Some(String::new())
            }
        );
        assert_eq!(paths(&s), ["f000", "f001"]);
        assert_eq!(s.finish(5, &result(Some(0), "")), TreeDone::Ignored);
    }

    #[test]
    fn las_marcas_esperan_a_los_dos_comandos_y_un_fallo_vale_como_vacio() {
        let raw = ":100644 100644 0000000 1111111 M\0src/a.rs\0";
        let mut s = screen(TreeMemory::default());
        assert!(s.begin_marks([1, 2]).is_empty());
        assert_eq!(s.finish(1, &result(Some(0), raw)), TreeDone::Waiting);
        assert!(s.marks.is_empty());
        assert_eq!(s.finish(2, &result(Some(0), "nuevo.rs\0")), TreeDone::Marks);
        assert_eq!(s.marks.file("src/a.rs"), Some(ChangeKind::Modified));
        assert_eq!(s.marks.file("nuevo.rs"), Some(ChangeKind::Untracked));
        assert!(s.marks.folder("src"));

        assert!(s.begin_marks([3, 4]).is_empty());
        assert_eq!(
            s.finish(4, &result(Some(0), "otro.rs\0")),
            TreeDone::Waiting
        );
        assert_eq!(s.begin_marks([5, 6]), [3]);
        assert_eq!(s.finish(3, &result(Some(0), raw)), TreeDone::Ignored);
        assert_eq!(s.marks.len(), 2);

        assert_eq!(s.finish(5, &result(Some(128), raw)), TreeDone::Waiting);
        assert_eq!(s.finish(6, &result(Some(0), "nuevo.rs\0")), TreeDone::Marks);
        assert_eq!(s.marks.len(), 1);
    }
}
