//! Acciones del keymap y del menú: tabs, splits, proyectos, cierre de
//! panes con confirmación y portapapeles.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use hw_core::config::{Config, NewTabCwd};
use hw_core::{
    AgentState, AgentStatus, Direction, MainScreen, PaneId, Rect, ReviewTarget, Session, SplitDir,
    TaskId, WorkspaceView, paths,
};
use winit::event_loop::ActiveEventLoop;

use crate::close_guard::{CloseCheck, PendingClose};
use crate::find::Dir;
use crate::keys::Action;
use crate::mouse::Press;
use crate::picker::{Picker, PickerContent};
use crate::task_close::{ALREADY_FINISHED, REPEAT_CLICK};
use crate::{App, macos};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    Pane(PaneId),
    Tab(isize),
    None,
}

fn is_review_proposal_notice(msg: &str) -> bool {
    msg.starts_with("Propuesta lista: ") && msg.ends_with(" para revisarla")
}

fn focus_target(dir: Direction, neighbor: Option<PaneId>) -> FocusTarget {
    if let Some(pane) = neighbor {
        return FocusTarget::Pane(pane);
    }
    match dir {
        Direction::Left => FocusTarget::Tab(-1),
        Direction::Right => FocusTarget::Tab(1),
        Direction::Up | Direction::Down => FocusTarget::None,
    }
}

fn cycle_tab_in_session(session: &mut Session, delta: isize) -> bool {
    let prev = session
        .active_workspace()
        .and_then(|w| w.current_active_index());
    session.cycle_tab(delta);
    session
        .active_workspace()
        .and_then(|w| w.current_active_index())
        != prev
}

fn step_focus(session: &mut Session, dir: Direction, area: Rect) -> bool {
    let neighbor = session
        .active_tab()
        .and_then(|tab| tab.tree.neighbor(tab.focused, dir, area));
    match focus_target(dir, neighbor) {
        FocusTarget::Pane(pane) => {
            if let Some(tab) = session.active_tab_mut() {
                tab.focused = pane;
                tab.zoomed = false;
                return true;
            }
            false
        }
        FocusTarget::Tab(delta) => cycle_tab_in_session(session, delta),
        FocusTarget::None => false,
    }
}

fn exits_nav(a: Action) -> bool {
    matches!(
        a,
        Action::NewTab
            | Action::NewProject
            | Action::SplitRight
            | Action::SplitDown
            | Action::RenameTab
            | Action::Find
            | Action::FindNext
            | Action::FindPrev
            | Action::Paste
            | Action::Settings
            | Action::OpenConfig
            | Action::Dashboard
            | Action::TaskList
            | Action::NewTask
            | Action::Palette
            | Action::OpenFile
            | Action::FileTree
            | Action::SearchCode
    )
}

pub(crate) fn viewed_task_tab_block(session: &Session) -> Option<&'static str> {
    if session.dashboard {
        return None;
    }
    let ws = session.active_workspace()?;
    let WorkspaceView::Task(id) = ws.view else {
        return None;
    };
    let task = ws.tasks.iter().find(|t| t.id == id)?;
    if task.is_closed() {
        Some(ALREADY_FINISHED)
    } else if !task.has_workdir() {
        Some("Lanza la tarea para abrir terminales")
    } else {
        None
    }
}

fn default_new_cwd(session: &Session) -> PathBuf {
    session
        .active_workspace()
        .map(|w| {
            if session.dashboard {
                w.root.clone()
            } else {
                w.current_root().to_path_buf()
            }
        })
        .unwrap_or_else(paths::home)
}

impl App {
    pub(crate) fn open_task_card(&mut self) -> bool {
        let opened = self
            .session
            .active_workspace_mut()
            .is_some_and(|ws| ws.open_task_card());
        if opened {
            if self
                .toast
                .as_ref()
                .is_some_and(|toast| is_review_proposal_notice(&toast.msg))
            {
                self.toast = None;
            }
            self.after_layout_change();
        }
        opened
    }

    pub(crate) fn new_cwd(&self) -> PathBuf {
        let root = default_new_cwd(&self.session);
        match self.config.new_tab_cwd {
            NewTabCwd::Project => root,
            NewTabCwd::Pane => {
                let focused = self.session.focused_pane();
                focused
                    .and_then(|p| self.panes.get(&p))
                    .and_then(|p| p.handle.cwd())
                    .or_else(|| {
                        focused
                            .and_then(|p| self.session.pane_meta(p))
                            .map(|m| m.cwd.clone())
                    })
                    .unwrap_or(root)
            }
        }
    }

    pub(crate) fn toggle_sidebar(&mut self) {
        if matches!(self.press, Some(Press::WorkspaceDrag { .. })) {
            self.press = None;
        }
        self.sidebar_anim = Some((self.sidebar_pt(), Instant::now()));
        self.session.sidebar_collapsed = !self.session.sidebar_collapsed;
        self.after_layout_change();
    }

    pub(crate) fn new_tab(&mut self) {
        if let Some(reason) = viewed_task_tab_block(&self.session) {
            self.toast(reason);
            return;
        }
        if let Some(reason) = self.viewed_task_workdir_problem() {
            self.toast(reason);
            return;
        }
        let cwd = self.new_cwd();
        self.session.add_tab(cwd);
        self.after_layout_change();
    }

    /// Nuevo espacio de trabajo, sin diálogos: arranca en la carpeta del pane
    /// actual y su proyecto se deduce (y se actualiza) según su cwd.
    pub(crate) fn new_project(&mut self) {
        let cwd = self.new_cwd();
        self.session.add_workspace(cwd);
        self.after_layout_change();
    }

    /// Recalcula raíz y nombre de cada proyecto usando solo la tarea principal (los worktrees viven fuera del repo y cambiarían la raíz).
    pub(crate) fn refresh_projects(&mut self) {
        self.project_refresh_at = None;
        let mut changed = false;
        for w in &mut self.session.workspaces {
            let Some(tab) = w.tabs.get(w.active_tab) else {
                continue;
            };
            let Some(cwd) = self.panes.get(&tab.focused).and_then(|pu| pu.handle.cwd()) else {
                continue;
            };
            let root = hw_core::project_root(&cwd);
            if root != w.root {
                w.name = hw_core::project_name(&root);
                w.root = root;
                changed = true;
            }
        }
        if changed {
            self.schedule_save();
            self.needs_redraw = true;
        }
    }

    pub(crate) fn action(&mut self, a: Action, el: &ActiveEventLoop) {
        if !matches!(a, Action::Close | Action::CloseProject | Action::FinishTask) {
            self.close_guard.cancel();
        }
        self.task_list.cancel_delete();
        if self.settings.is_some() {
            if self.settings.as_ref().is_some_and(|m| m.edit.is_some()) && self.text_field_action(a)
            {
                return;
            }
            if !matches!(
                a,
                Action::Settings | Action::OpenConfig | Action::ReloadConfig | Action::Quit
            ) {
                self.close_settings();
            }
        }
        if self.task_modal.is_some() {
            if a == Action::Quit {
                self.quit(el);
            } else if self.text_field_action(a) {
                return;
            } else if a == Action::Zoom
                && self
                    .keymap
                    .chord_for(Action::Zoom)
                    .is_some_and(|c| c.mods == crate::keys::MOD_CMD && c.key == "enter")
            {
                self.submit_task_modal();
            }
            return;
        }
        if self.note_editor.is_some() {
            if a == Action::Quit {
                self.quit(el);
            } else if self.text_field_action(a) {
                return;
            } else if a == Action::Zoom
                && self
                    .keymap
                    .chord_for(Action::Zoom)
                    .is_some_and(|c| c.mods == crate::keys::MOD_CMD && c.key == "enter")
            {
                self.submit_note_editor();
            }
            return;
        }
        if self.picker.is_some() {
            if self.text_field_action(a) {
                return;
            }
            if !matches!(a, Action::Palette | Action::OpenFile | Action::Quit) {
                self.close_picker();
            }
        }
        // Con un campo de texto activo, ⌘C, ⌘V y ⌘A son del campo; las demás
        // acciones (salvo volver a renombrar) confirman el renombre. La barra
        // de búsqueda sigue abierta: se cierra sola si cambia el pane enfocado.
        if self.shortcuts.is_some() && !matches!(a, Action::Shortcuts | Action::Quit) {
            self.close_shortcuts();
        }
        if self.nav.is_some() && exits_nav(a) {
            self.exit_nav();
        }
        if self.text_field_action(a) {
            return;
        }
        if !matches!(a, Action::RenameTab) && self.tab_edit.is_some() {
            self.commit_tab_edit();
        }
        match a {
            Action::NewTab => self.new_tab(),
            Action::RenameTab => {
                if !self.session.dashboard && self.session.screen.is_none() {
                    self.start_tab_rename_active();
                }
            }
            Action::SplitRight | Action::SplitDown => {
                let dir = if a == Action::SplitRight {
                    SplitDir::Horizontal
                } else {
                    SplitDir::Vertical
                };
                if let Some(reason) = self.viewed_task_workdir_problem() {
                    self.toast(reason);
                } else {
                    let cwd = self.new_cwd();
                    if self.session.split_focused(dir, cwd).is_some() {
                        self.after_layout_change();
                    }
                }
            }
            Action::Close => {
                if self.session.screen.is_some() {
                    self.close_screen();
                } else if let Some(p) = self.session.focused_pane() {
                    self.close_pane(p);
                }
            }
            Action::CloseProject => {
                if !self.session.dashboard
                    && self.session.screen.is_none()
                    && let Some(ws) = self.session.active_workspace()
                {
                    let ws_id = ws.id;
                    let panes: Vec<PaneId> = ws.all_tabs().flat_map(|t| t.tree.leaves()).collect();
                    let task_ids: Vec<TaskId> = ws.tasks.iter().map(|t| t.id).collect();
                    if self.close_panes(PendingClose::Project(ws_id), &panes, "⌘⇧W otra vez") {
                        for &task_id in &task_ids {
                            self.forget_review(task_id);
                        }
                        self.session.remove_workspace(ws_id);
                        for task_id in task_ids {
                            self.forget_verification(task_id);
                        }
                        self.after_layout_change();
                    }
                }
            }
            Action::FocusLeft | Action::FocusRight | Action::FocusUp | Action::FocusDown => {
                let d = match a {
                    Action::FocusLeft => Direction::Left,
                    Action::FocusRight => Direction::Right,
                    Action::FocusUp => Direction::Up,
                    _ => Direction::Down,
                };
                let area = self.main_rect();
                if step_focus(&mut self.session, d, area) {
                    self.after_layout_change();
                }
            }
            Action::Tab(n) => {
                if !self.session.dashboard
                    && self.session.screen.is_none()
                    && let Some(ws) = self.session.active_workspace_mut()
                {
                    let i = if n == 9 {
                        ws.current_tabs().len().saturating_sub(1)
                    } else {
                        n as usize - 1
                    };
                    if ws.set_current_active(i) {
                        self.after_layout_change();
                    }
                }
            }
            Action::PrevTab | Action::NextTab => {
                let delta = if a == Action::NextTab { 1 } else { -1 };
                if cycle_tab_in_session(&mut self.session, delta) {
                    self.after_layout_change();
                }
            }
            Action::Project(n) => {
                let i = n as usize - 1;
                if self.session.activate_workspace(i) {
                    self.after_layout_change();
                }
            }
            Action::PrevProject | Action::NextProject => {
                self.session
                    .cycle_workspace(if a == Action::NextProject { 1 } else { -1 });
                self.after_layout_change();
            }
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::NextAttention => self.next_attention(),
            Action::NewProject => self.new_project(),
            Action::Zoom => {
                if let Some(tab) = self.session.active_tab_mut()
                    && tab.tree.leaves().len() > 1
                {
                    tab.zoomed = !tab.zoomed;
                    self.after_layout_change();
                }
            }
            Action::Clear => {
                if let Some(p) = self.session.focused_pane()
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    pu.handle.term.lock().grid_mut().clear_history();
                    pu.dirty = true;
                    self.reactor.write(p, b"\x0c".to_vec());
                    self.needs_redraw = true;
                    // Con la barra abierta, vuelve a buscar.
                    self.find_after_clear(p);
                }
            }
            Action::Find => self.open_find(),
            // Sin la barra la abren (y buscan la consulta recordada); con la
            // barra, como ↩ y ⇧↩.
            Action::FindNext | Action::FindPrev => {
                if self.find.is_none() {
                    self.open_find();
                } else if a == Action::FindNext {
                    self.find_step(Dir::Older);
                } else {
                    self.find_step(Dir::Newer);
                }
            }
            Action::Copy => self.copy(),
            Action::Paste => self.paste(),
            Action::SelectAll => {
                if let Some(p) = self.session.focused_pane()
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    let mut term = pu.handle.term.lock();
                    let top = term.grid().topmost_line();
                    let bottom = term.grid().bottommost_line();
                    let last = term.grid().last_column();
                    let mut sel = Selection::new(
                        SelectionType::Simple,
                        Point::new(top, Column(0)),
                        Side::Left,
                    );
                    sel.update(Point::new(bottom, last), Side::Right);
                    term.selection = Some(sel);
                    drop(term);
                    pu.dirty = true;
                    self.needs_redraw = true;
                }
            }
            Action::FontBigger | Action::FontSmaller | Action::FontReset => {
                self.config.font_size = match a {
                    Action::FontBigger => (self.config.font_size + 1.0).min(72.0),
                    Action::FontSmaller => (self.config.font_size - 1.0).max(6.0),
                    _ => self.font_size_base,
                };
                let fc = self.font_config();
                if let Some(r) = &mut self.renderer {
                    r.text.set_config(fc);
                }
                self.invalidate_all();
            }
            Action::Settings => {
                if self.settings.is_some() {
                    self.close_settings();
                } else {
                    self.open_settings();
                }
            }
            Action::OpenConfig => {
                let path = paths::config_file();
                if !path.exists() {
                    let _ = std::fs::create_dir_all(paths::config_dir());
                    let _ = std::fs::write(&path, Config::TEMPLATE);
                }
                macos::open_path(&path);
            }
            Action::ReloadConfig => self.reload_config(),
            Action::CheckUpdates => self.check_updates_manual(),
            Action::InstallUpdate => self.request_install_update(),
            Action::ScrollPageUp
            | Action::ScrollPageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                if let Some(p) = self.session.focused_pane()
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    let s = match a {
                        Action::ScrollPageUp => Scroll::PageUp,
                        Action::ScrollPageDown => Scroll::PageDown,
                        Action::ScrollTop => Scroll::Top,
                        _ => Scroll::Bottom,
                    };
                    pu.handle.term.lock().scroll_display(s);
                    pu.dirty = true;
                    self.needs_redraw = true;
                }
            }
            Action::GoBack => self.go_back(),
            Action::GoForward => self.go_forward(),
            Action::Dashboard => {
                if self.session.toggle_dashboard() {
                    self.after_layout_change();
                }
            }
            Action::TaskList => self.toggle_task_list(),
            Action::NewTask => self.capture_task(),
            Action::TaskCard => {
                if !self.session.dashboard
                    && self.session.screen.is_none()
                    && let Some(ws) = self.session.active_workspace_mut()
                {
                    let in_task = matches!(ws.view, WorkspaceView::Task(_));
                    if ws.close_task_card() {
                        self.after_layout_change();
                    } else if !self.open_task_card() && !in_task {
                        self.toast("Entra a una tarea para ver su ficha");
                    }
                }
            }
            Action::ReviewTask => match self.session.screen {
                Some(MainScreen::Review(_)) => self.close_screen(),
                Some(MainScreen::Files(target) | MainScreen::Search(target)) => {
                    self.open_target_review(target);
                }
                None => {
                    let id = self.viewed_task().or_else(|| {
                        self.in_task_list()
                            .then(|| self.selected_visible_task())
                            .flatten()
                    });
                    match id {
                        Some(id) if self.session.task(id).is_some_and(hw_core::Task::is_closed) => {
                            self.toast(ALREADY_FINISHED);
                        }
                        Some(id) => self.open_review(id),
                        None => self.open_project_review(self.session.active),
                    }
                }
            },
            Action::ReviewProject => {
                let showing_active_project = self.session.active_workspace().is_some_and(|ws| {
                    self.session.screen == Some(MainScreen::Review(ReviewTarget::Project(ws.id)))
                });
                if showing_active_project {
                    self.close_screen();
                } else {
                    self.open_project_review(self.session.active);
                }
            }
            Action::FinishTask => {
                if let Some(id) = self.viewed_task() {
                    self.request_finish_task(id, REPEAT_CLICK);
                }
            }
            Action::NavMode => self.toggle_nav(),
            Action::Shortcuts => {
                if self.shortcuts.is_some() {
                    self.close_shortcuts();
                } else {
                    self.open_shortcuts();
                }
            }
            Action::Palette => {
                if matches!(
                    self.picker,
                    Some(Picker {
                        content: PickerContent::Palette(_),
                        ..
                    })
                ) {
                    self.close_picker();
                } else {
                    self.open_palette();
                }
            }
            Action::OpenFile => {
                if matches!(
                    self.picker,
                    Some(Picker {
                        content: PickerContent::Files(_),
                        ..
                    })
                ) {
                    self.close_picker();
                } else {
                    self.open_files();
                }
            }
            Action::FileTree => self.toggle_tree(),
            Action::SearchCode => self.toggle_search(),
            Action::Quit => self.quit(el),
        }
    }

    pub(crate) fn kill_pane(&mut self, p: PaneId) {
        let task = self.task_of_pane(p);
        self.reactor.kill(p);
        self.panes.remove(&p);
        self.launches.forget_resuming(p);
        self.session.remove_pane(p);
        self.ci_agent_changed(p);
        if let Some(task) = task {
            self.deliver_held(task);
            self.deliver_ci(task);
        }
    }

    fn close_pane(&mut self, p: PaneId) {
        self.close_panes(PendingClose::Pane(p), &[p], "⌘W otra vez");
    }

    pub(crate) fn close_panes(
        &mut self,
        target: PendingClose,
        panes: &[PaneId],
        repeat_hint: &str,
    ) -> bool {
        let working = if self.config.confirm_close_working {
            panes
                .iter()
                .filter(|p| {
                    self.panes
                        .get(p)
                        .and_then(|pu| pu.agent.as_ref())
                        .is_some_and(|a| a.state == AgentState::Working)
                })
                .count()
        } else {
            0
        };
        if let CloseCheck::Confirm(msg) =
            self.close_guard
                .check(target, working, repeat_hint, Instant::now())
        {
            self.toast(msg);
            return false;
        }
        for &p in panes {
            self.kill_pane(p);
        }
        self.after_layout_change();
        self.update_badge();
        true
    }

    fn next_attention(&mut self) {
        // Orden: blocked primero, luego "listo sin ver", recorriendo desde el pane actual.
        let order: Vec<PaneId> = self.session.all_panes();
        let cur = self.session.focused_pane();
        let start = cur
            .and_then(|c| order.iter().position(|p| *p == c))
            .map_or(0, |i| i + 1);
        let n = order.len();
        for want in [AgentStatus::Blocked, AgentStatus::DoneUnseen] {
            for k in 0..n {
                let p = order[(start + k) % n];
                if self
                    .panes
                    .get(&p)
                    .and_then(|pu| pu.agent.as_ref())
                    .is_some_and(|a| a.status() == want)
                {
                    self.session.focus_pane(p);
                    self.after_layout_change();
                    return;
                }
            }
        }
        self.toast("Ningún agente necesita atención");
    }

    fn copy(&mut self) {
        if let Some(p) = self.session.focused_pane() {
            self.copy_pane(p, true);
        }
    }

    pub(crate) fn copy_pane(&mut self, pane: PaneId, notify: bool) {
        let text = self
            .panes
            .get(&pane)
            .and_then(|pu| pu.handle.term.lock().selection_to_string());
        if let Some(text) = text
            && !text.is_empty()
        {
            macos::clipboard_set(&text);
            if notify {
                let done = self.theme.done;
                self.toast_accent("Copiado al portapapeles", done, Duration::from_millis(1600));
            }
        }
    }

    fn paste(&mut self) {
        let Some(text) = macos::clipboard_get() else {
            return;
        };
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let mode = *pu.handle.term.lock().mode();
        let bytes = if mode.contains(TermMode::BRACKETED_PASTE) {
            let clean = text.replace('\x1b', "");
            format!("\x1b[200~{clean}\x1b[201~").into_bytes()
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        };
        self.scroll_to_bottom(p);
        let cleared_by_cancel = self.update_pane_draft(p, &bytes);
        self.reactor.write(p, bytes);
        self.finish_pane_input(p, cleared_by_cancel);
    }

    pub(crate) fn scroll_to_bottom(&mut self, p: PaneId) {
        if let Some(pu) = self.panes.get_mut(&p) {
            let mut term = pu.handle.term.lock();
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
                drop(term);
                pu.dirty = true;
                self.needs_redraw = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_el_aviso_de_revisar_la_propuesta_se_quita_al_abrir_la_ficha() {
        assert!(is_review_proposal_notice(
            "Propuesta lista: ⌘I para revisarla"
        ));
        assert!(!is_review_proposal_notice("Propuesta lista: Arreglar X"));
        assert!(!is_review_proposal_notice(
            "Entra a una tarea para ver su ficha"
        ));
    }

    #[test]
    fn focus_target_con_y_sin_vecino() {
        let vecino = PaneId(42);
        for dir in [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ] {
            assert_eq!(focus_target(dir, Some(vecino)), FocusTarget::Pane(vecino));
        }
        assert_eq!(focus_target(Direction::Left, None), FocusTarget::Tab(-1));
        assert_eq!(focus_target(Direction::Right, None), FocusTarget::Tab(1));
        assert_eq!(focus_target(Direction::Up, None), FocusTarget::None);
        assert_eq!(focus_target(Direction::Down, None), FocusTarget::None);
    }

    #[test]
    fn foco_en_sesion_un_tab_y_un_pane_no_cambia_nada() {
        let mut session = Session::new();
        let p0 = session.add_workspace(PathBuf::from("/tmp"));
        let area = Rect::new(0.0, 0.0, 1000.0, 600.0);

        for dir in [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ] {
            assert!(!step_focus(&mut session, dir, area));
            assert_eq!(session.active_workspace().unwrap().active_tab, 0);
            assert_eq!(session.focused_pane(), Some(p0));
        }
    }

    #[test]
    fn foco_en_sesion_recorre_splits_y_pasa_al_tab_vecino() {
        let mut session = Session::new();
        let p0 = session.add_workspace(PathBuf::from("/tmp"));
        let p1_izq = session.add_tab(PathBuf::from("/tmp")).unwrap();
        let p1_der = session
            .split_focused(SplitDir::Horizontal, PathBuf::from("/tmp"))
            .unwrap();
        let area = Rect::new(0.0, 0.0, 1000.0, 600.0);

        assert_eq!(session.active_workspace().unwrap().active_tab, 1);
        assert_eq!(session.focused_pane(), Some(p1_der));

        assert!(!step_focus(&mut session, Direction::Up, area));
        assert!(!step_focus(&mut session, Direction::Down, area));
        assert_eq!(session.focused_pane(), Some(p1_der));

        assert!(step_focus(&mut session, Direction::Left, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 1);
        assert_eq!(session.focused_pane(), Some(p1_izq));

        assert!(step_focus(&mut session, Direction::Left, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 0);
        assert_eq!(session.focused_pane(), Some(p0));

        assert!(step_focus(&mut session, Direction::Left, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 1);
        assert_eq!(session.focused_pane(), Some(p1_izq));

        assert!(step_focus(&mut session, Direction::Right, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 1);
        assert_eq!(session.focused_pane(), Some(p1_der));

        assert!(step_focus(&mut session, Direction::Right, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 0);
        assert_eq!(session.focused_pane(), Some(p0));

        assert!(step_focus(&mut session, Direction::Right, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 1);
        assert_eq!(session.focused_pane(), Some(p1_der));
    }

    #[test]
    fn foco_en_sesion_con_zoom_mantiene_vecino_y_respaldo() {
        let mut session = Session::new();
        let p0 = session.add_workspace(PathBuf::from("/tmp"));
        let p1_izq = session.add_tab(PathBuf::from("/tmp")).unwrap();
        let p1_der = session
            .split_focused(SplitDir::Horizontal, PathBuf::from("/tmp"))
            .unwrap();
        session.active_tab_mut().unwrap().zoomed = true;
        let area = Rect::new(0.0, 0.0, 1000.0, 600.0);

        assert!(step_focus(&mut session, Direction::Left, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 1);
        assert_eq!(session.focused_pane(), Some(p1_izq));
        assert!(!session.active_tab().unwrap().zoomed);

        session.active_tab_mut().unwrap().zoomed = true;
        assert!(step_focus(&mut session, Direction::Left, area));
        assert_eq!(session.active_workspace().unwrap().active_tab, 0);
        assert_eq!(session.focused_pane(), Some(p0));
        assert!(session.active_workspace().unwrap().tabs[1].zoomed);
        assert_eq!(session.focused_pane(), Some(p0));
        assert_ne!(p0, p1_der);
    }

    #[test]
    fn foco_y_ciclo_de_tabs_respetan_contexto_de_tarea() {
        use hw_core::WorkspaceView;

        let mut session = Session::new();
        let _p_main = session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session.add_task("feat".into(), String::new(), 1).unwrap();
        let area = Rect::new(0.0, 0.0, 1000.0, 600.0);

        session.set_view(WorkspaceView::List);
        assert!(!cycle_tab_in_session(&mut session, 1));
        assert!(!step_focus(&mut session, Direction::Right, area));

        session.set_view(WorkspaceView::Task(tid));
        assert!(!cycle_tab_in_session(&mut session, 1));

        let tp0 = session.add_tab(PathBuf::from("/tmp/wt")).unwrap();
        assert!(!cycle_tab_in_session(&mut session, 1));

        let tp1 = session.add_tab(PathBuf::from("/tmp/wt/sub")).unwrap();
        assert_eq!(
            session.active_workspace().unwrap().current_active_index(),
            Some(1)
        );
        assert_eq!(session.focused_pane(), Some(tp1));

        assert!(cycle_tab_in_session(&mut session, 1));
        assert_eq!(
            session.active_workspace().unwrap().current_active_index(),
            Some(0)
        );
        assert_eq!(session.focused_pane(), Some(tp0));

        assert!(step_focus(&mut session, Direction::Right, area));
        assert_eq!(
            session.active_workspace().unwrap().current_active_index(),
            Some(1)
        );
        assert_eq!(session.focused_pane(), Some(tp1));
    }

    #[test]
    fn detectar_tarea_sin_worktree_para_new_tab() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session
            .add_task("pendiente".into(), String::new(), 1)
            .unwrap();

        assert_eq!(viewed_task_tab_block(&session), None);

        session.set_view(WorkspaceView::List);
        assert_eq!(viewed_task_tab_block(&session), None);

        session.set_view(WorkspaceView::Task(tid));
        assert_eq!(
            viewed_task_tab_block(&session),
            Some("Lanza la tarea para abrir terminales")
        );

        session.task_mut(tid).unwrap().worktree = Some(PathBuf::from("/tmp/wt"));
        assert_eq!(viewed_task_tab_block(&session), None);

        let task = session.task_mut(tid).unwrap();
        task.worktree = None;
        task.use_worktree = false;
        assert_eq!(
            viewed_task_tab_block(&session),
            Some("Lanza la tarea para abrir terminales")
        );
        session.task_mut(tid).unwrap().status = hw_core::TaskStatus::Active;
        assert_eq!(viewed_task_tab_block(&session), None);

        let task = session.task_mut(tid).unwrap();
        task.status = hw_core::TaskStatus::Closed;
        task.use_worktree = true;
        task.worktree = Some(PathBuf::from("/tmp/wt"));
        assert_eq!(viewed_task_tab_block(&session), Some(ALREADY_FINISHED));

        assert!(session.toggle_dashboard());
        assert_eq!(viewed_task_tab_block(&session), None);
        assert!(exits_nav(Action::Dashboard));
        assert!(exits_nav(Action::NewTask));
        assert!(exits_nav(Action::Palette));
        assert!(exits_nav(Action::OpenFile));
        assert!(exits_nav(Action::FileTree));
        assert!(exits_nav(Action::SearchCode));
        assert!(!exits_nav(Action::GoBack));
        assert!(!exits_nav(Action::GoForward));
    }

    #[test]
    fn new_cwd_en_vista_global_usa_raiz_del_proyecto_activo() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session.add_task("t".into(), String::new(), 1).unwrap();
        session.task_mut(tid).unwrap().worktree = Some(PathBuf::from("/tmp/wt"));
        session.set_view(WorkspaceView::Task(tid));

        assert_eq!(default_new_cwd(&session), PathBuf::from("/tmp/wt"));

        assert!(session.toggle_dashboard());
        assert_eq!(default_new_cwd(&session), PathBuf::from("/tmp/repo"));
    }
}
