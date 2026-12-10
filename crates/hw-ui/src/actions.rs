//! Acciones del keymap y del menú: tabs, splits, proyectos, cierre de
//! panes con confirmación y portapapeles.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use hw_core::config::{Config, NewTabCwd};
use hw_core::{AgentState, AgentStatus, Direction, PaneId, SplitDir, paths};
use winit::event_loop::ActiveEventLoop;

use crate::close_guard::{CloseCheck, PendingClose};
use crate::find::Dir;
use crate::keys::Action;
use crate::mouse::Press;
use crate::{App, macos};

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
    )
}

impl App {
    pub(crate) fn new_cwd(&self) -> PathBuf {
        let root = self
            .session
            .active_workspace()
            .map(|w| w.root.clone())
            .unwrap_or_else(paths::home);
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

    /// Recalcula raíz y nombre de cada proyecto según el cwd de su pane enfocado.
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
        if !matches!(a, Action::Close | Action::CloseProject) {
            self.close_guard.cancel();
        }
        if self.settings.is_some()
            && !matches!(
                a,
                Action::Settings | Action::OpenConfig | Action::ReloadConfig | Action::Quit
            )
        {
            self.close_settings();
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
            Action::RenameTab => self.start_tab_rename_active(),
            Action::SplitRight | Action::SplitDown => {
                let dir = if a == Action::SplitRight {
                    SplitDir::Horizontal
                } else {
                    SplitDir::Vertical
                };
                let cwd = self.new_cwd();
                if self.session.split_focused(dir, cwd).is_some() {
                    self.after_layout_change();
                }
            }
            Action::Close => {
                if let Some(p) = self.session.focused_pane() {
                    self.close_pane(p);
                }
            }
            Action::CloseProject => {
                if let Some(ws) = self.session.active_workspace() {
                    let ws_id = ws.id;
                    let panes: Vec<PaneId> = ws.tabs.iter().flat_map(|t| t.tree.leaves()).collect();
                    if self.close_panes(PendingClose::Project(ws_id), &panes, "⌘⇧W otra vez") {
                        self.session.remove_workspace(ws_id);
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
                if let Some(tab) = self.session.active_tab_mut()
                    && let Some(n) = tab.tree.neighbor(tab.focused, d, area)
                {
                    tab.focused = n;
                    tab.zoomed = false;
                    self.after_layout_change();
                }
            }
            Action::Tab(n) => {
                if let Some(ws) = self.session.active_workspace_mut() {
                    let i = if n == 9 {
                        ws.tabs.len().saturating_sub(1)
                    } else {
                        n as usize - 1
                    };
                    if i < ws.tabs.len() {
                        ws.active_tab = i;
                        self.after_layout_change();
                    }
                }
            }
            Action::PrevTab | Action::NextTab => {
                self.session
                    .cycle_tab(if a == Action::NextTab { 1 } else { -1 });
                self.after_layout_change();
            }
            Action::Project(n) => {
                let i = n as usize - 1;
                if i < self.session.workspaces.len() {
                    self.session.active = i;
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
            Action::NavMode => self.toggle_nav(),
            Action::Shortcuts => {
                if self.shortcuts.is_some() {
                    self.close_shortcuts();
                } else {
                    self.open_shortcuts();
                }
            }
            Action::Quit => self.quit(el),
        }
    }

    fn kill_pane(&mut self, p: PaneId) {
        self.reactor.kill(p);
        self.panes.remove(&p);
        self.session.remove_pane(p);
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
        self.reactor.write(p, bytes);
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
