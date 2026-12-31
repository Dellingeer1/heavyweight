use std::ops::Range;
use std::time::{Duration, Instant};

use hw_core::search::{
    SearchQuery, SearchResults, SearchTool, error_text, parse_results, search_args,
};
use hw_core::tree::in_git_repo;
use hw_core::{MainScreen, Rect, ReviewTarget};
use hw_term::CommandSpec;

use crate::editor::{FilePlace, OpenRequest, find_program};
use crate::find::{MAX_QUERY_CHARS, case_sensitive};
use crate::find_bar::{first_line, is_regex_toggle};
use crate::keys::{MOD_ALT, MOD_CMD};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::review_rows::RowScroll;
use crate::task_launch::{StepResult, git_env};
use crate::{App, macos};

pub(crate) const SEARCH_KEYS: &[(&str, &str)] = &[
    ("↑  ↓", "Resultado anterior o siguiente"),
    ("⌥↑  ⌥↓", "Archivo anterior o siguiente"),
    ("⇞  ⇟", "Página anterior o siguiente"),
    ("↩", "Abrir el archivo en esa línea"),
    ("⌥⌘W", "Buscar la palabra completa"),
    ("⌥⌘R", "Buscar con una expresión regular"),
    ("Esc", "Cerrar la búsqueda"),
];
const RESULTS_LIMIT: usize = 1024 * 1024;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SearchKey {
    ToggleWord,
    ToggleRegex,
    Rows(isize),
    Files(isize),
    Page(isize),
    Open,
    Close,
    Edit(EditKey),
}

pub(crate) fn is_search_toggle(mods: u8, key: Option<&str>) -> bool {
    is_regex_toggle(mods, key) || (mods == MOD_ALT | MOD_CMD && key == Some("w"))
}

pub(crate) fn search_key(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<SearchKey> {
    if is_search_toggle(mods, key) {
        return Some(if key == Some("w") {
            SearchKey::ToggleWord
        } else {
            SearchKey::ToggleRegex
        });
    }
    match (mods, key) {
        (0, Some("up")) => return Some(SearchKey::Rows(-1)),
        (0, Some("down")) => return Some(SearchKey::Rows(1)),
        (MOD_ALT, Some("up")) => return Some(SearchKey::Files(-1)),
        (MOD_ALT, Some("down")) => return Some(SearchKey::Files(1)),
        (0, Some("pageup")) => return Some(SearchKey::Page(-1)),
        (0, Some("pagedown")) => return Some(SearchKey::Page(1)),
        (_, Some("tab")) => return None,
        _ => {}
    }
    Some(match EditKey::from_parts(mods, key, text)? {
        EditKey::Submit { .. } => SearchKey::Open,
        EditKey::Cancel => SearchKey::Close,
        edit => SearchKey::Edit(edit),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SearchAgain {
    Close,
    SelectText,
}

pub(crate) fn search_again(line: &LineEdit) -> SearchAgain {
    if line.text().is_empty() || line.is_all_selected() {
        SearchAgain::Close
    } else {
        SearchAgain::SelectText
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SearchMemory {
    text: String,
    word: bool,
    regex: bool,
    selected: Option<(String, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SearchState {
    Empty,
    NoGit,
    Searching,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchRow {
    File(usize),
    Hit { file: usize, hit: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnFinish {
    Apply,
    Relaunch,
    Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunStep {
    Nothing,
    Launch,
    Cancel(u64),
    Apply(SearchTool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunningSearch {
    id: u64,
    tool: SearchTool,
    on_finish: OnFinish,
}

#[derive(Debug, Default)]
struct SearchRun(Option<RunningSearch>);

impl SearchRun {
    fn started(&mut self, id: u64, tool: SearchTool) {
        self.0 = Some(RunningSearch {
            id,
            tool,
            on_finish: OnFinish::Apply,
        });
    }

    fn restart(&mut self) -> RunStep {
        if self.0.is_none() {
            return RunStep::Launch;
        }
        self.interrupt(OnFinish::Relaunch)
    }

    fn stop(&mut self) -> RunStep {
        self.interrupt(OnFinish::Discard)
    }

    fn interrupt(&mut self, on_finish: OnFinish) -> RunStep {
        let Some(running) = &mut self.0 else {
            return RunStep::Nothing;
        };
        let already_cancelled = running.on_finish != OnFinish::Apply;
        running.on_finish = on_finish;
        if already_cancelled {
            RunStep::Nothing
        } else {
            RunStep::Cancel(running.id)
        }
    }

    fn finished(&mut self, id: u64) -> RunStep {
        match self.0.take_if(|running| running.id == id) {
            None => RunStep::Nothing,
            Some(running) => match running.on_finish {
                OnFinish::Apply => RunStep::Apply(running.tool),
                OnFinish::Relaunch => RunStep::Launch,
                OnFinish::Discard => RunStep::Nothing,
            },
        }
    }

    fn is_running(&self, id: u64) -> bool {
        self.0.is_some_and(|running| running.id == id)
    }
}

fn search_outcome(
    tool: SearchTool,
    result: &StepResult,
    truncated: bool,
) -> Result<SearchResults, String> {
    if result.timed_out {
        return Err("tardó demasiado".to_string());
    }
    if truncated {
        return Ok(parse_results(tool, &result.stdout, true));
    }
    match result.code {
        Some(0) => Ok(parse_results(tool, &result.stdout, false)),
        Some(1) => Ok(SearchResults::default()),
        Some(_) if !result.stdout.is_empty() => Ok(parse_results(tool, &result.stdout, false)),
        Some(_) if result.stderr.is_empty() => Ok(SearchResults::default()),
        _ => Err(error_text(&result.stderr)),
    }
}

fn result_rows(results: &SearchResults) -> Vec<SearchRow> {
    let mut rows = Vec::with_capacity(results.total + results.files.len());
    for (file, found) in results.files.iter().enumerate() {
        rows.push(SearchRow::File(file));
        rows.extend((0..found.hits.len()).map(|hit| SearchRow::Hit { file, hit }));
    }
    rows
}

pub(crate) struct SearchScreen {
    pub target: ReviewTarget,
    pub place: FilePlace,
    pub line: LineEdit,
    pub word: bool,
    pub regex: bool,
    pub results: SearchResults,
    pub state: SearchState,
    pub scroll: RowScroll,
    pub caret: Option<Rect>,
    rows: Vec<SearchRow>,
    selected: Option<usize>,
    reveal: bool,
    wanted: Option<(String, u32)>,
    run: SearchRun,
    waiting_path: bool,
}

impl SearchScreen {
    fn new(target: ReviewTarget, place: FilePlace, memory: SearchMemory, fresh: bool) -> Self {
        let mut line = LineEdit::new(&memory.text, MAX_QUERY_CHARS);
        if !fresh {
            line.deselect();
        }
        Self {
            target,
            place,
            line,
            word: memory.word,
            regex: memory.regex,
            results: SearchResults::default(),
            state: SearchState::Empty,
            scroll: RowScroll::default(),
            caret: None,
            rows: Vec::new(),
            selected: None,
            reveal: false,
            wanted: memory.selected,
            run: SearchRun::default(),
            waiting_path: false,
        }
    }

    fn memory(&self) -> SearchMemory {
        SearchMemory {
            text: self.line.text().to_string(),
            word: self.word,
            regex: self.regex,
            selected: self.wanted.clone().or_else(|| {
                self.selected_hit()
                    .map(|(path, line)| (path.to_string(), line))
            }),
        }
    }

    fn query(&self) -> SearchQuery {
        let text = self.line.text();
        SearchQuery {
            text: text.to_string(),
            word: self.word,
            regex: self.regex,
            case_sensitive: case_sensitive(text, self.regex),
        }
    }

    pub(crate) fn rows(&self) -> &[SearchRow] {
        &self.rows
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub(crate) fn selected_hit(&self) -> Option<(&str, u32)> {
        self.hit_at(self.selected?)
    }

    fn hit_at(&self, row: usize) -> Option<(&str, u32)> {
        let SearchRow::Hit { file, hit } = *self.rows.get(row)? else {
            return None;
        };
        let found = &self.results.files[file];
        Some((&found.path, found.hits[hit].line))
    }

    fn is_hit(&self, row: usize) -> bool {
        matches!(self.rows.get(row), Some(SearchRow::Hit { .. }))
    }

    pub(crate) fn select(&mut self, row: usize) -> bool {
        if !self.is_hit(row) {
            return false;
        }
        self.wanted = None;
        self.reveal = true;
        let changed = self.selected != Some(row);
        self.selected = Some(row);
        changed
    }

    pub(crate) fn move_by(&mut self, delta: isize) -> bool {
        let Some(from) = self.selected else {
            return false;
        };
        let steps = delta.unsigned_abs();
        let target = if delta < 0 {
            (0..from)
                .rev()
                .filter(|&row| self.is_hit(row))
                .take(steps)
                .last()
        } else {
            (from + 1..self.rows.len())
                .filter(|&row| self.is_hit(row))
                .take(steps)
                .last()
        };
        self.select(target.unwrap_or(from))
    }

    pub(crate) fn move_file(&mut self, delta: isize) -> bool {
        let Some(SearchRow::Hit { file, .. }) = self.selected.map(|row| self.rows[row]) else {
            return false;
        };
        let last = self.results.files.len() - 1;
        let target = file.saturating_add_signed(delta).min(last);
        if target == file {
            return false;
        }
        let first_hit = SearchRow::Hit {
            file: target,
            hit: 0,
        };
        self.rows
            .iter()
            .position(|row| *row == first_hit)
            .is_some_and(|row| self.select(row))
    }

    pub(crate) fn page(&mut self, delta: isize) -> bool {
        let page = isize::try_from(self.scroll.page()).unwrap_or(isize::MAX);
        self.move_by(delta.saturating_mul(page))
    }

    pub(crate) fn window(&mut self, capacity: usize) -> Range<usize> {
        let total = self.rows.len();
        let window = self.scroll.window(total, capacity);
        if !self.reveal || capacity == 0 {
            return window;
        }
        self.reveal = false;
        let Some(selected) = self.selected else {
            return window;
        };
        let with_header = capacity > 1 && !self.is_hit(selected - 1);
        let first = if with_header { selected - 1 } else { selected };
        let top = if first < window.start {
            first
        } else if selected >= window.end {
            selected + 1 - capacity
        } else {
            return window;
        };
        self.scroll.to(top);
        self.scroll.window(total, capacity)
    }

    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.run.is_running(id)
    }

    fn set_results(&mut self, results: SearchResults) {
        self.rows = result_rows(&results);
        self.results = results;
        self.scroll.reset();
        self.reveal = true;
        let wanted = self.wanted.take().and_then(|(path, line)| {
            (0..self.rows.len()).find(|&row| self.hit_at(row) == Some((&path, line)))
        });
        self.selected = wanted.or_else(|| (0..self.rows.len()).find(|&row| self.is_hit(row)));
    }

    fn apply(&mut self, outcome: Result<SearchResults, String>) {
        let results = match outcome {
            Ok(results) => {
                self.state = SearchState::Ready;
                results
            }
            Err(reason) => {
                self.state = SearchState::Failed(reason);
                SearchResults::default()
            }
        };
        self.set_results(results);
    }

    fn restart(&mut self) -> RunStep {
        if self.line.text().is_empty() {
            self.waiting_path = false;
            self.state = SearchState::Empty;
            self.set_results(SearchResults::default());
            return self.run.stop();
        }
        self.state = SearchState::Searching;
        self.run.restart()
    }
}

impl App {
    pub(crate) fn open_search(&mut self, target: ReviewTarget, fresh: bool) -> bool {
        let place = match self.screen_place(target) {
            Ok(place) => place,
            Err(msg) => {
                self.toast(msg);
                return false;
            }
        };
        if !self.session.open_screen(MainScreen::Search(target)) {
            return false;
        }
        self.drop_search();
        self.close_find();
        self.preedit = None;
        let memory = self.search_memory.clone();
        self.search = Some(SearchScreen::new(target, place, memory, fresh));
        self.restart_search();
        self.after_layout_change();
        true
    }

    pub(crate) fn toggle_search(&mut self) {
        if let Some(screen) = self.search.as_mut() {
            match search_again(&screen.line) {
                SearchAgain::Close => self.close_screen(),
                SearchAgain::SelectText => {
                    screen.line.select_all();
                    self.needs_redraw = true;
                }
            }
            return;
        }
        if let Some(target) = self.code_target() {
            self.open_search(target, true);
        }
    }

    fn drop_search(&mut self) {
        if let Some(mut screen) = self.search.take() {
            let step = screen.run.stop();
            self.search_memory = screen.memory();
            self.preedit = None;
            self.run_search_step(step);
        }
    }

    pub(crate) fn prune_search(&mut self) {
        if let Some(screen) = &self.search
            && self.session.screen != Some(MainScreen::Search(screen.target))
        {
            self.drop_search();
        }
    }

    fn restart_search(&mut self) {
        let Some(screen) = self.search.as_mut() else {
            return;
        };
        let step = screen.restart();
        self.needs_redraw = true;
        self.run_search_step(step);
    }

    fn search_edited(&mut self) {
        if let Some(screen) = self.search.as_mut() {
            screen.wanted = None;
            self.restart_search();
        }
    }

    fn run_search_step(&mut self, step: RunStep) {
        match step {
            RunStep::Launch => self.launch_search(),
            RunStep::Cancel(id) => self.reactor.cancel_command(id),
            RunStep::Nothing | RunStep::Apply(_) => {}
        }
    }

    fn launch_search(&mut self) {
        let path_ready = self.ensure_login_path();
        let id = self.next_command_id();
        let Some(screen) = self.search.as_mut() else {
            return;
        };
        screen.waiting_path = false;
        if !in_git_repo(&screen.place.root) {
            screen.state = SearchState::NoGit;
            screen.set_results(SearchResults::default());
            return;
        }
        if !path_ready {
            screen.waiting_path = true;
            return;
        }
        let path = self.launches.effective_path();
        let (tool, program) = match find_program(&path, SearchTool::Ripgrep.program()) {
            Some(rg) => (SearchTool::Ripgrep, rg.to_string_lossy().into_owned()),
            None => (
                SearchTool::GitGrep,
                SearchTool::GitGrep.program().to_string(),
            ),
        };
        let args = search_args(tool, &screen.query());
        let cwd = screen.place.root.clone();
        let mut env = git_env(&path);
        env.push(("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string()));
        screen.run.started(id, tool);
        self.reactor.run_command_until(
            id,
            CommandSpec {
                program,
                args,
                cwd: Some(cwd),
                env,
                timeout: Some(SEARCH_TIMEOUT),
            },
            RESULTS_LIMIT,
        );
    }

    pub(crate) fn resume_search(&mut self) {
        if self
            .search
            .as_ref()
            .is_some_and(|screen| screen.waiting_path)
        {
            self.needs_redraw = true;
            self.launch_search();
        }
    }

    pub(crate) fn search_command_done(&mut self, id: u64, result: StepResult, truncated: bool) {
        let Some(screen) = self.search.as_mut() else {
            return;
        };
        let step = screen.run.finished(id);
        if let RunStep::Apply(tool) = step {
            let started = Instant::now();
            screen.apply(search_outcome(tool, &result, truncated));
            self.stats
                .record_search(started.elapsed().as_micros() as u64);
            self.needs_redraw = true;
        }
        self.run_search_step(step);
    }

    pub(crate) fn search_input(&mut self, mods: u8, key: Option<&str>, text: Option<&str>) {
        let Some(action) = search_key(mods, key, text) else {
            return;
        };
        if self.preedit.is_some() && action != SearchKey::Edit(EditKey::Cut) {
            return;
        }
        let Some(screen) = self.search.as_mut() else {
            return;
        };
        match action {
            SearchKey::ToggleWord => self.toggle_search_word(),
            SearchKey::ToggleRegex => self.toggle_search_regex(),
            SearchKey::Rows(delta) => {
                screen.move_by(delta);
                self.needs_redraw = true;
            }
            SearchKey::Files(delta) => {
                screen.move_file(delta);
                self.needs_redraw = true;
            }
            SearchKey::Page(delta) => {
                screen.page(delta);
                self.needs_redraw = true;
            }
            SearchKey::Open => self.open_search_hit(),
            SearchKey::Close => self.close_screen(),
            SearchKey::Edit(edit) => {
                let before = screen.line.text().to_string();
                let outcome = screen.line.apply(&edit);
                let changed = screen.line.text() != before;
                self.needs_redraw |= outcome != EditOutcome::Unchanged;
                if let EditOutcome::Cut(cut) = outcome
                    && !cut.is_empty()
                {
                    macos::clipboard_set(&cut);
                }
                if changed {
                    self.search_edited();
                }
            }
        }
    }

    pub(crate) fn search_insert(&mut self, text: &str) {
        if let Some(screen) = self.search.as_mut() {
            let before = screen.line.text().to_string();
            self.needs_redraw |= screen.line.insert(first_line(text));
            if screen.line.text() != before {
                self.search_edited();
            }
        }
    }

    pub(crate) fn toggle_search_word(&mut self) {
        if let Some(screen) = self.search.as_mut() {
            screen.word = !screen.word;
            self.search_edited();
        }
    }

    pub(crate) fn toggle_search_regex(&mut self) {
        if let Some(screen) = self.search.as_mut() {
            screen.regex = !screen.regex;
            self.search_edited();
        }
    }

    pub(crate) fn search_click(&mut self, row: usize) {
        let Some(screen) = self.search.as_mut() else {
            return;
        };
        screen.select(row);
        if screen.selected() == Some(row) {
            self.needs_redraw = true;
            self.open_search_hit();
        }
    }

    pub(crate) fn search_wheel(&mut self, rows: f32) {
        if let Some(screen) = self.search.as_mut()
            && screen.scroll.by(rows)
        {
            self.needs_redraw = true;
        }
    }

    fn open_search_hit(&mut self) {
        let Some(screen) = self.search.as_ref() else {
            return;
        };
        let Some((path, line)) = screen.selected_hit() else {
            return;
        };
        let place = screen.place.clone();
        let file = place.root.join(path);
        self.recent_files.add(&place.root, path);
        self.needs_redraw = true;
        self.open_in_editor(OpenRequest {
            place,
            file,
            line: Some(line),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hw_core::WorkspaceId;
    use hw_core::search::{FileHits, LineHit};

    use super::*;
    use crate::keys::{MOD_CTRL, MOD_SHIFT};

    const RG: SearchTool = SearchTool::Ripgrep;

    fn results(files: &[(&str, &[u32])]) -> SearchResults {
        SearchResults {
            files: files
                .iter()
                .map(|&(path, lines)| FileHits {
                    path: path.to_string(),
                    hits: lines
                        .iter()
                        .map(|&line| LineHit {
                            line,
                            text: "x".to_string(),
                            marks: Vec::new(),
                        })
                        .collect(),
                })
                .collect(),
            total: files.iter().map(|(_, lines)| lines.len()).sum(),
            cut: false,
        }
    }

    fn three_files() -> SearchResults {
        results(&[("a.rs", &[1, 2]), ("b.rs", &[5]), ("c.rs", &[7, 8, 9])])
    }

    fn memory(text: &str, selected: Option<(&str, u32)>) -> SearchMemory {
        SearchMemory {
            text: text.to_string(),
            word: false,
            regex: false,
            selected: selected.map(|(path, line)| (path.to_string(), line)),
        }
    }

    fn screen(memory: SearchMemory) -> SearchScreen {
        let target = ReviewTarget::Project(WorkspaceId(1));
        let place = FilePlace {
            root: PathBuf::from("/tmp/hw-no-existe"),
            workspace: WorkspaceId(1),
            task: None,
        };
        SearchScreen::new(target, place, memory, false)
    }

    fn with_three_files() -> SearchScreen {
        let mut screen = screen(memory("x", None));
        screen.apply(Ok(three_files()));
        screen
    }

    fn result(code: Option<i32>, stdout: &str, stderr: &str) -> StepResult {
        StepResult {
            code,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
            timed_out: false,
            cancelled: false,
        }
    }

    #[test]
    fn escribir_con_una_busqueda_en_marcha_cancela_y_lanza_una_sola_vez() {
        let mut run = SearchRun::default();
        assert_eq!(run.restart(), RunStep::Launch);
        run.started(7, RG);
        assert_eq!(run.restart(), RunStep::Cancel(7));
        assert_eq!(run.restart(), RunStep::Nothing);
        assert_eq!(run.restart(), RunStep::Nothing);
        assert_eq!(run.finished(7), RunStep::Launch);
        run.started(8, RG);
        assert_eq!(run.finished(8), RunStep::Apply(RG));
        assert_eq!(run.finished(8), RunStep::Nothing);
        assert_eq!(run.restart(), RunStep::Launch);
    }

    #[test]
    fn una_respuesta_ajena_se_ignora() {
        let mut run = SearchRun::default();
        assert_eq!(run.finished(1), RunStep::Nothing);
        run.started(7, RG);
        assert!(run.is_running(7));
        assert!(!run.is_running(6));
        assert_eq!(run.finished(6), RunStep::Nothing);
        assert!(run.is_running(7));
        assert_eq!(run.finished(7), RunStep::Apply(RG));
    }

    #[test]
    fn vaciar_el_campo_descarta_la_respuesta_y_volver_a_escribir_relanza() {
        let mut run = SearchRun::default();
        assert_eq!(run.stop(), RunStep::Nothing);
        run.started(7, RG);
        assert_eq!(run.stop(), RunStep::Cancel(7));
        assert_eq!(run.stop(), RunStep::Nothing);
        assert_eq!(run.finished(7), RunStep::Nothing);

        run.started(8, RG);
        assert_eq!(run.stop(), RunStep::Cancel(8));
        assert_eq!(run.restart(), RunStep::Nothing);
        assert_eq!(run.finished(8), RunStep::Launch);

        run.started(9, RG);
        assert_eq!(run.restart(), RunStep::Cancel(9));
        assert_eq!(run.stop(), RunStep::Nothing);
        assert_eq!(run.finished(9), RunStep::Nothing);
    }

    #[test]
    fn vaciar_el_campo_no_deja_resultados_ni_nada_elegido() {
        let mut screen = with_three_files();
        assert_eq!(screen.selected_hit(), Some(("a.rs", 1)));
        screen.waiting_path = true;
        screen.line.apply(&EditKey::Cut);
        assert_eq!(screen.restart(), RunStep::Nothing);
        assert_eq!(screen.state, SearchState::Empty);
        assert!(screen.rows().is_empty());
        assert_eq!(screen.selected(), None);
        assert_eq!(screen.selected_hit(), None);
        assert!(!screen.waiting_path);
        assert!(!screen.move_by(1));
        assert!(!screen.move_file(1));
        assert_eq!(screen.window(5), 0..0);
    }

    #[test]
    fn mientras_busca_siguen_los_resultados_anteriores_y_un_espacio_es_texto() {
        let mut screen = with_three_files();
        screen.line = LineEdit::new(" ", 10);
        assert_eq!(screen.restart(), RunStep::Launch);
        assert_eq!(screen.state, SearchState::Searching);
        assert_eq!(screen.rows().len(), 9);
        assert_eq!(screen.selected(), Some(1));
    }

    #[test]
    fn search_outcome_distingue_cada_codigo() {
        let line = "a.rs\x003\0uno\n";
        let git = SearchTool::GitGrep;
        let found = Ok(parse_results(git, line, false));
        assert_eq!(found.as_ref().unwrap().total, 1);
        let none = Ok(SearchResults::default());

        let of = |code, out: &str, err: &str| search_outcome(git, &result(code, out, err), false);
        assert_eq!(of(Some(0), line, ""), found);
        assert_eq!(of(Some(1), "", ""), none);
        assert_eq!(of(Some(2), line, "aviso"), found);
        assert_eq!(of(Some(2), "", ""), none);
        assert_eq!(
            of(Some(128), "", "fatal: algo falló\n"),
            Err("algo falló".to_string())
        );
        assert_eq!(
            of(None, "", "No such file or directory (os error 2)"),
            Err("No such file or directory (os error 2)".to_string())
        );
        assert_eq!(of(None, "", ""), Err("error desconocido".to_string()));

        for code in [None, Some(0), Some(2)] {
            let out = format!("{line}a.rs\x004\0a med");
            let cut = search_outcome(git, &result(code, &out, ""), true).unwrap();
            assert!(cut.cut);
            assert_eq!(cut.total, 1);
        }

        let mut late = result(None, line, "");
        late.timed_out = true;
        assert_eq!(
            search_outcome(git, &late, false),
            Err("tardó demasiado".to_string())
        );
    }

    #[test]
    fn un_error_vacia_los_resultados() {
        let mut screen = with_three_files();
        screen.apply(Err("motivo".to_string()));
        assert_eq!(screen.state, SearchState::Failed("motivo".to_string()));
        assert!(screen.rows().is_empty());
        assert_eq!(screen.selected(), None);
        assert_eq!(screen.results, SearchResults::default());
    }

    #[test]
    fn las_filas_alternan_archivo_y_resultados() {
        let screen = with_three_files();
        assert_eq!(screen.state, SearchState::Ready);
        assert_eq!(
            screen.rows(),
            [
                SearchRow::File(0),
                SearchRow::Hit { file: 0, hit: 0 },
                SearchRow::Hit { file: 0, hit: 1 },
                SearchRow::File(1),
                SearchRow::Hit { file: 1, hit: 0 },
                SearchRow::File(2),
                SearchRow::Hit { file: 2, hit: 0 },
                SearchRow::Hit { file: 2, hit: 1 },
                SearchRow::Hit { file: 2, hit: 2 },
            ]
        );
        assert_eq!(screen.selected(), Some(1));
    }

    #[test]
    fn move_by_salta_encabezados_y_para_en_los_extremos() {
        let mut screen = with_three_files();
        assert!(!screen.move_by(-1));
        assert!(!screen.move_by(0));
        assert!(screen.move_by(2));
        assert_eq!(screen.selected_hit(), Some(("b.rs", 5)));
        assert!(screen.move_by(1));
        assert_eq!(screen.selected_hit(), Some(("c.rs", 7)));
        assert!(screen.move_by(-1));
        assert_eq!(screen.selected_hit(), Some(("b.rs", 5)));
        assert!(screen.move_by(100));
        assert_eq!(screen.selected_hit(), Some(("c.rs", 9)));
        assert!(!screen.move_by(1));
        assert!(screen.move_by(isize::MIN));
        assert_eq!(screen.selected_hit(), Some(("a.rs", 1)));
    }

    #[test]
    fn move_file_va_al_primer_resultado_de_otro_archivo() {
        let mut screen = with_three_files();
        screen.move_by(1);
        assert!(!screen.move_file(-1));
        assert_eq!(screen.selected_hit(), Some(("a.rs", 2)));
        assert!(screen.move_file(1));
        assert_eq!(screen.selected_hit(), Some(("b.rs", 5)));
        assert!(screen.move_file(1));
        assert_eq!(screen.selected_hit(), Some(("c.rs", 7)));
        screen.move_by(2);
        assert!(!screen.move_file(1));
        assert_eq!(screen.selected_hit(), Some(("c.rs", 9)));
        assert!(screen.move_file(-1));
        assert_eq!(screen.selected_hit(), Some(("b.rs", 5)));
    }

    #[test]
    fn select_rechaza_encabezados_y_filas_fuera_de_rango() {
        let mut screen = with_three_files();
        assert!(!screen.select(0));
        assert!(!screen.select(3));
        assert!(!screen.select(9));
        assert_eq!(screen.selected(), Some(1));
        assert!(screen.select(4));
        assert!(!screen.select(4));
        assert_eq!(screen.selected_hit(), Some(("b.rs", 5)));
    }

    #[test]
    fn window_revela_lo_elegido_con_su_encabezado() {
        let mut screen = with_three_files();
        assert_eq!(screen.window(3), 0..3);
        screen.select(8);
        assert_eq!(screen.window(3), 6..9);
        screen.select(6);
        assert_eq!(screen.window(3), 5..8);
        screen.select(4);
        assert_eq!(screen.window(3), 3..6);
        screen.scroll.by(3.0);
        assert_eq!(screen.window(3), 6..9);
        screen.select(1);
        assert_eq!(screen.window(1), 1..2);
        assert_eq!(screen.window(0), 1..1);
    }

    #[test]
    fn page_avanza_segun_lo_que_cabe() {
        let mut screen = with_three_files();
        screen.window(4);
        assert!(screen.page(1));
        assert_eq!(screen.selected_hit(), Some(("c.rs", 7)));
        assert!(screen.page(1));
        assert_eq!(screen.selected_hit(), Some(("c.rs", 9)));
        assert!(!screen.page(1));
        assert!(screen.page(-1));
        assert_eq!(screen.selected_hit(), Some(("b.rs", 5)));
    }

    #[test]
    fn wanted_se_elige_una_sola_vez_y_si_no_aparece_va_la_primera() {
        let mut restored = screen(memory("x", Some(("c.rs", 8))));
        assert_eq!(restored.memory().selected, Some(("c.rs".to_string(), 8)));
        restored.apply(Ok(three_files()));
        assert_eq!(restored.selected_hit(), Some(("c.rs", 8)));
        assert_eq!(restored.window(3), 5..8);
        assert_eq!(restored.memory(), memory("x", Some(("c.rs", 8))));
        restored.apply(Ok(three_files()));
        assert_eq!(restored.selected_hit(), Some(("a.rs", 1)));

        let mut missing = screen(memory("x", Some(("c.rs", 80))));
        missing.apply(Ok(three_files()));
        assert_eq!(missing.selected_hit(), Some(("a.rs", 1)));
    }

    #[test]
    fn el_texto_recordado_se_selecciona_solo_al_abrir_con_el_atajo() {
        let place = screen(SearchMemory::default()).place;
        let target = ReviewTarget::Project(WorkspaceId(1));
        for fresh in [true, false] {
            let opened = SearchScreen::new(target, place.clone(), memory("uno", None), fresh);
            assert_eq!(opened.line.text(), "uno");
            assert_eq!(opened.line.cursor(), 3);
            assert_eq!(opened.line.is_all_selected(), fresh);
        }
    }

    #[test]
    fn la_consulta_distingue_mayusculas_solo_si_las_tiene() {
        let mut lower = screen(memory("uno", None));
        lower.word = true;
        assert_eq!(
            lower.query(),
            SearchQuery {
                text: "uno".into(),
                word: true,
                regex: false,
                case_sensitive: false,
            }
        );
        assert!(screen(memory("Uno", None)).query().case_sensitive);
        let mut regex = screen(memory("\\Suno", None));
        regex.regex = true;
        assert!(!regex.query().case_sensitive);
    }

    #[test]
    fn repetir_el_atajo_cierra_o_selecciona_el_texto() {
        let mut line = LineEdit::new("uno", 10);
        assert_eq!(search_again(&line), SearchAgain::Close);
        line.deselect();
        assert_eq!(search_again(&line), SearchAgain::SelectText);
        line.apply(&EditKey::Cut);
        assert_eq!(search_again(&line), SearchAgain::Close);
    }

    #[test]
    fn search_key_reconoce_cada_tecla() {
        let toggle = MOD_ALT | MOD_CMD;
        let cases = [
            (toggle, "w", None, Some(SearchKey::ToggleWord)),
            (toggle, "r", Some("®"), Some(SearchKey::ToggleRegex)),
            (0, "up", None, Some(SearchKey::Rows(-1))),
            (0, "down", None, Some(SearchKey::Rows(1))),
            (MOD_ALT, "up", None, Some(SearchKey::Files(-1))),
            (MOD_ALT, "down", None, Some(SearchKey::Files(1))),
            (0, "pageup", None, Some(SearchKey::Page(-1))),
            (0, "pagedown", None, Some(SearchKey::Page(1))),
            (0, "enter", Some("\r"), Some(SearchKey::Open)),
            (0, "escape", None, Some(SearchKey::Close)),
            (MOD_CMD, "x", None, Some(SearchKey::Edit(EditKey::Cut))),
            (MOD_SHIFT, "up", None, None),
            (0, "tab", Some("\t"), None),
            (MOD_CMD, "k", None, None),
            (MOD_CTRL, "k", None, None),
        ];
        for (mods, key, text, expected) in cases {
            assert_eq!(search_key(mods, Some(key), text), expected, "{mods} {key}");
        }
        for (mods, key, text) in [(0, "w", "w"), (MOD_ALT, "r", "®"), (0, "space", " ")] {
            assert_eq!(
                search_key(mods, Some(key), Some(text)),
                Some(SearchKey::Edit(EditKey::Text(text.to_string())))
            );
        }
    }

    #[test]
    fn has_command_solo_reconoce_el_proceso_en_marcha() {
        let mut screen = with_three_files();
        assert!(!screen.has_command(3));
        screen.run.started(3, RG);
        assert!(screen.has_command(3));
        assert!(!screen.has_command(4));
    }
}
