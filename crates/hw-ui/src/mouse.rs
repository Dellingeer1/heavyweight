//! Mouse: hit-testing, selección con auto-scroll, arrastres, reporte de
//! mouse al programa, enlaces y rueda.

use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use hw_core::{PaneId, Rect, SplitDir, TaskId, WorkspaceId};
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

use crate::close_guard::PendingClose;
use crate::keys::Action;
use crate::task_close::REPEAT_CLICK;
use crate::task_modal::ModalFocus;
use crate::view::Hit;
use crate::{App, links, macos, view};

/// Hipervínculo OSC 8 bajo el mouse mientras se mantiene `⌘`.
#[derive(Clone, PartialEq)]
pub struct LinkHover {
    pub pane: PaneId,
    /// Celda (fila y columna en pantalla) donde empezó el hover: ancla del tooltip.
    pub cell: (usize, usize),
    pub uri: String,
}

pub(crate) enum Press {
    Divider {
        path: u64,
        depth: u8,
        dir: SplitDir,
        parent: Rect,
    },
    WorkspaceDrag {
        id: WorkspaceId,
        start_y: f32,
        offset_y: f32,
        dragging: bool,
        moved: bool,
    },
    Select {
        pane: PaneId,
        last_scroll: Option<Instant>,
        scroll_acc: f32,
    },
    MouseReport {
        pane: PaneId,
    },
}

/// Velocidad de auto-scroll (líneas/segundo) según la distancia en puntos fuera del borde.
fn select_scroll_speed(overflow_pt: f32) -> f32 {
    let d = overflow_pt.max(0.0);
    (8.0 + d * 0.45 + (d / 20.0).powi(2) * 4.0).min(240.0)
}

impl App {
    pub(crate) fn open_conversation(&mut self, id: TaskId, index: usize) -> bool {
        let Some((agent, session)) = self
            .session
            .task(id)
            .and_then(|t| t.recent_conversations().get(index).copied())
            .map(|c| (c.agent.clone(), c.session.clone()))
        else {
            return false;
        };
        self.resume_conversation(id, &agent, &session)
    }

    pub(crate) fn is_pressing(&self) -> bool {
        self.press.is_some()
    }

    pub(crate) fn workspace_drag(&self) -> Option<(WorkspaceId, f32)> {
        match self.press {
            Some(Press::WorkspaceDrag {
                id,
                offset_y,
                dragging: true,
                ..
            }) => Some((id, offset_y)),
            _ => None,
        }
    }

    fn hit_rect_for(&self, target: &Hit) -> Option<Rect> {
        self.hits
            .iter()
            .rev()
            .find(|h| &h.hit == target)
            .map(|h| h.rect)
    }

    fn update_cursor(&self, hit: Option<&Hit>) {
        if let Some(w) = &self.window {
            w.set_cursor(match hit {
                Some(Hit::Pane(_) | Hit::FindBar | Hit::TaskModalField(_)) => CursorIcon::Text,
                Some(Hit::Divider {
                    dir: SplitDir::Horizontal,
                    ..
                }) => CursorIcon::ColResize,
                Some(Hit::Divider {
                    dir: SplitDir::Vertical,
                    ..
                }) => CursorIcon::RowResize,
                Some(h) if h.is_button() => CursorIcon::Pointer,
                _ => CursorIcon::Default,
            });
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        view::hit_test(&self.hits, x, y)
    }

    pub(crate) fn mouse_moved(&mut self, pos: PhysicalPosition<f64>) {
        self.mouse = (pos.x as f32, pos.y as f32);
        match &mut self.press {
            Some(Press::Divider {
                path,
                depth,
                dir,
                parent,
            }) => {
                let ratio = match dir {
                    SplitDir::Horizontal => (self.mouse.0 - parent.x) / parent.w,
                    SplitDir::Vertical => (self.mouse.1 - parent.y) / parent.h,
                };
                let (path, depth) = (*path, *depth);
                if let Some(tab) = self.session.active_tab_mut() {
                    tab.tree.set_ratio(path, depth, ratio);
                }
                self.invalidate_all();
                self.schedule_save();
                return;
            }
            Some(Press::WorkspaceDrag {
                id,
                start_y,
                offset_y,
                dragging,
                ..
            }) => {
                if !*dragging {
                    if (self.mouse.1 - *start_y).abs() < 4.0 * self.scale {
                        return;
                    }
                    *dragging = true;
                }
                let (id, offset_y) = (*id, *offset_y);
                let Some(cur_idx) = self.session.workspaces.iter().position(|w| w.id == id) else {
                    self.press = None;
                    self.needs_redraw = true;
                    return;
                };
                let has_agents = self.panes.values().any(|p| p.agent.is_some());
                let layout = self.projects_layout(has_agents);
                if let Some(target) = view::workspace_drag_target(self.mouse.1, offset_y, layout)
                    && target != cur_idx
                    && self.session.move_workspace(cur_idx, target)
                {
                    if let Some(Press::WorkspaceDrag { moved, .. }) = &mut self.press {
                        *moved = true;
                    }
                    self.schedule_save();
                }
                if let Some(w) = &self.window {
                    w.set_cursor(CursorIcon::Grabbing);
                }
                self.needs_redraw = true;
                return;
            }
            Some(Press::Select { pane, .. }) => {
                let pane = *pane;
                if let Some((pt, side)) = self.selection_point_at(pane, self.mouse.0, self.mouse.1)
                    && let Some(pu) = self.panes.get_mut(&pane)
                {
                    let mut term = pu.handle.term.lock();
                    if let Some(sel) = term.selection.as_mut() {
                        sel.update(pt, side);
                    }
                    drop(term);
                    pu.dirty = true;
                    self.needs_redraw = true;
                }
                return;
            }
            Some(Press::MouseReport { pane }) => {
                let pane = *pane;
                self.report_motion(pane);
                return;
            }
            None => {}
        }
        let hit = self.hit_at(self.mouse.0, self.mouse.1);
        self.update_cursor(hit.as_ref());
        let hover_button = hit.filter(|h| h.is_button());
        if hover_button != self.hover {
            self.hover = hover_button;
            self.needs_redraw = true;
        }
        self.update_link_hover();
    }

    fn pane_content(&self, pane: PaneId) -> Option<Rect> {
        self.visible_panes()
            .into_iter()
            .find(|(p, _)| *p == pane)
            .map(|(_, r)| self.content_rect(r))
    }

    fn cell_at(&self, pane: PaneId, x: f32, y: f32) -> Option<(Point, Side)> {
        let content = self.pane_content(pane)?;
        let (cw, ch) = self.cell_metrics();
        let pu = self.panes.get(&pane)?;
        let term = pu.handle.term.lock();
        let cols = term.columns();
        let lines = term.screen_lines();
        let (col, side) = if x < content.x {
            (0, Side::Left)
        } else if x >= content.right() {
            (cols - 1, Side::Right)
        } else {
            let fx = (x - content.x) / cw;
            let col = (fx.floor() as usize).min(cols - 1);
            let side = if fx.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            };
            (col, side)
        };
        let row = (((y - content.y) / ch).floor().max(0.0) as usize).min(lines - 1);
        let line = Line(row as i32 - term.grid().display_offset() as i32);
        Some((Point::new(line, Column(col)), side))
    }

    /// Punto de selección durante arrastre: al salir por arriba o abajo del pane
    /// extiende la selección hasta el inicio o final de la línea límite.
    fn selection_point_at(&self, pane: PaneId, x: f32, y: f32) -> Option<(Point, Side)> {
        let content = self.pane_content(pane)?;
        if y < content.y {
            let pu = self.panes.get(&pane)?;
            let term = pu.handle.term.lock();
            let line = Line(-(term.grid().display_offset() as i32));
            return Some((Point::new(line, Column(0)), Side::Left));
        }
        if y >= content.bottom() {
            let pu = self.panes.get(&pane)?;
            let term = pu.handle.term.lock();
            let line = Line(term.screen_lines() as i32 - 1 - term.grid().display_offset() as i32);
            let col = Column(term.columns().saturating_sub(1));
            return Some((Point::new(line, col), Side::Right));
        }
        self.cell_at(pane, x, y)
    }

    /// Auto-scroll al arrastrar una selección fuera del borde superior o inferior del pane.
    pub(crate) fn tick_select_scroll(&mut self, now: Instant) -> Option<Instant> {
        let Some(Press::Select { pane, .. }) = self.press else {
            return None;
        };
        let content = self.pane_content(pane)?;
        let my = self.mouse.1;
        let (above, overflow_px) = if my < content.y {
            (true, content.y - my)
        } else if my >= content.bottom() {
            (false, my - content.bottom())
        } else {
            if let Some(Press::Select {
                last_scroll,
                scroll_acc,
                ..
            }) = &mut self.press
            {
                *last_scroll = None;
                *scroll_acc = 0.0;
            }
            return None;
        };

        let can_scroll = {
            let pu = self.panes.get(&pane)?;
            let term = pu.handle.term.lock();
            let offset = term.grid().display_offset();
            if above {
                offset < term.grid().history_size()
            } else {
                offset > 0
            }
        };
        if !can_scroll {
            if let Some(Press::Select {
                last_scroll,
                scroll_acc,
                ..
            }) = &mut self.press
            {
                *last_scroll = None;
                *scroll_acc = 0.0;
            }
            return None;
        }

        let speed = select_scroll_speed(overflow_px / self.scale);
        let (steps, acc) = {
            let Some(Press::Select {
                last_scroll,
                scroll_acc,
                ..
            }) = &mut self.press
            else {
                return None;
            };
            match *last_scroll {
                None => {
                    *last_scroll = Some(now);
                    *scroll_acc = 0.0;
                    (1i32, 0.0)
                }
                Some(prev) => {
                    let dt = now.duration_since(prev).as_secs_f32().min(0.1);
                    *last_scroll = Some(now);
                    *scroll_acc += speed * dt;
                    let s = scroll_acc.trunc() as i32;
                    *scroll_acc -= s as f32;
                    (s, *scroll_acc)
                }
            }
        };

        let mut still_can_scroll = true;
        if steps > 0
            && let Some(pu) = self.panes.get_mut(&pane)
        {
            let delta = if above { steps } else { -steps };
            let mut term = pu.handle.term.lock();
            let before = term.grid().display_offset();
            term.scroll_display(Scroll::Delta(delta));
            let after = term.grid().display_offset();
            still_can_scroll = if above {
                after < term.grid().history_size()
            } else {
                after > 0
            };
            if after != before {
                let (pt, side) = if above {
                    (Point::new(Line(-(after as i32)), Column(0)), Side::Left)
                } else {
                    (
                        Point::new(
                            Line(term.screen_lines() as i32 - 1 - after as i32),
                            Column(term.columns().saturating_sub(1)),
                        ),
                        Side::Right,
                    )
                };
                if let Some(sel) = term.selection.as_mut() {
                    sel.update(pt, side);
                }
                drop(term);
                pu.dirty = true;
                self.needs_redraw = true;
            }
        }

        if !still_can_scroll {
            return None;
        }
        let wait_ms = (((1.0 - acc).max(0.0) / speed) * 1000.0)
            .ceil()
            .clamp(16.0, 120.0) as u64;
        Some(now + Duration::from_millis(wait_ms))
    }

    fn mouse_mode(&self, pane: PaneId) -> bool {
        !self.modifiers.shift_key()
            && self.panes.get(&pane).is_some_and(|pu| {
                pu.handle
                    .term
                    .lock()
                    .mode()
                    .intersects(TermMode::MOUSE_MODE)
            })
    }

    fn sgr_mouse(&mut self, pane: PaneId, button: u8, press: bool) {
        let Some(content) = self.pane_content(pane) else {
            return;
        };
        let (cw, ch) = self.cell_metrics();
        let col = ((self.mouse.0 - content.x) / cw).floor().max(0.0) as u32 + 1;
        let row = ((self.mouse.1 - content.y) / ch).floor().max(0.0) as u32 + 1;
        let Some(pu) = self.panes.get(&pane) else {
            return;
        };
        let mode = *pu.handle.term.lock().mode();
        let mut b = button as u32;
        if self.modifiers.shift_key() {
            b += 4;
        }
        if self.modifiers.alt_key() {
            b += 8;
        }
        if self.modifiers.control_key() {
            b += 16;
        }
        let seq = if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{b};{col};{row}{}", if press { 'M' } else { 'm' })
        } else {
            let bb = if press { b } else { 3 };
            if col > 223 || row > 223 {
                return;
            }
            let mut s = String::from("\x1b[M");
            s.push(char::from((32 + bb) as u8));
            s.push(char::from((32 + col) as u8));
            s.push(char::from((32 + row) as u8));
            s
        };
        self.reactor.write(pane, seq.into_bytes());
    }

    fn report_motion(&mut self, pane: PaneId) {
        let drag = self.panes.get(&pane).is_some_and(|pu| {
            pu.handle
                .term
                .lock()
                .mode()
                .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
        });
        if drag {
            self.sgr_mouse(pane, 32, true);
        }
    }

    pub(crate) fn mouse_input(
        &mut self,
        state: ElementState,
        button: MouseButton,
        el: &ActiveEventLoop,
    ) {
        let (x, y) = self.mouse;
        if self.settings.is_some() {
            if state == ElementState::Pressed && button == MouseButton::Left {
                let hit = self.hit_at(x, y);
                if self.settings.as_ref().is_some_and(|m| m.menu.is_some()) {
                    match hit {
                        Some(Hit::SettingsMenuItem(idx)) => self.choose_menu_item(idx),
                        Some(Hit::SettingsMenu) => {}
                        _ => self.close_choice_menu(),
                    }
                    return;
                }
                let editing = self
                    .settings
                    .as_ref()
                    .and_then(|m| m.edit.as_ref().map(|e| e.setting));
                match hit {
                    Some(Hit::SettingsField(i)) => {
                        if editing == Some(i) {
                            return;
                        }
                        if editing.is_some() && !self.commit_settings_edit() {
                            return;
                        }
                        self.focus_settings_item(i);
                        self.start_settings_edit(i, None);
                    }
                    Some(
                        Hit::SettingsSection(_)
                        | Hit::SettingsRow(_)
                        | Hit::SettingsStep { .. }
                        | Hit::SettingsChoice(_)
                        | Hit::SettingsButton(_)
                        | Hit::SettingsOpenConfig
                        | Hit::SettingsCard,
                    ) => {
                        if editing.is_some() && !self.commit_settings_edit() {
                            return;
                        }
                        match hit {
                            Some(Hit::SettingsSection(section)) => {
                                self.select_settings_section(section);
                            }
                            Some(Hit::SettingsRow(i)) => {
                                self.focus_settings_item(i);
                                self.activate_setting(i);
                            }
                            Some(Hit::SettingsChoice(i)) => {
                                self.focus_settings_item(i);
                                self.open_choice_menu(i);
                            }
                            Some(Hit::SettingsButton(i)) => {
                                self.focus_settings_item(i);
                                self.press_setting_button(i);
                            }
                            Some(Hit::SettingsStep { setting, delta }) => {
                                self.focus_settings_item(setting);
                                self.step_setting(setting, delta);
                            }
                            Some(Hit::SettingsOpenConfig) => {
                                self.focus_settings_open_config();
                                self.action(Action::OpenConfig, el);
                            }
                            _ => {}
                        }
                    }
                    _ => self.close_settings(),
                }
            }
            return;
        }
        if self.task_modal.is_some() {
            if state == ElementState::Pressed && button == MouseButton::Left {
                match self.hit_at(x, y) {
                    Some(Hit::TaskModalField(focus)) => {
                        if let Some(m) = &mut self.task_modal {
                            if m.focus != focus {
                                self.preedit = None;
                                m.focus = focus;
                            } else {
                                match focus {
                                    ModalFocus::Title => m.title.deselect(),
                                    ModalFocus::Description => m.description.deselect(),
                                    _ => {}
                                }
                            }
                            self.needs_redraw = true;
                        }
                    }
                    Some(Hit::TaskModalToggle(which)) => {
                        if let Some(m) = &mut self.task_modal
                            && m.toggle(which)
                        {
                            self.preedit = None;
                            self.needs_redraw = true;
                        }
                    }
                    Some(Hit::TaskModalProject(delta)) => {
                        if let Some(m) = &mut self.task_modal
                            && m.step_project(delta as isize)
                        {
                            self.preedit = None;
                            self.needs_redraw = true;
                        }
                    }
                    Some(Hit::TaskModalKind(delta)) => {
                        if let Some(m) = &mut self.task_modal
                            && m.step_kind(delta as isize)
                        {
                            self.preedit = None;
                            self.needs_redraw = true;
                        }
                    }
                    Some(Hit::TaskModalProfile(delta)) => {
                        if let Some(m) = &mut self.task_modal
                            && m.step_profile(delta as isize)
                        {
                            self.preedit = None;
                            self.needs_redraw = true;
                        }
                    }
                    Some(Hit::TaskModalCreate) => {
                        if let Some(m) = &mut self.task_modal {
                            m.focus = ModalFocus::Create;
                        }
                        self.submit_task_modal();
                    }
                    Some(Hit::TaskModalCancel) => {
                        self.cancel_task_modal();
                    }
                    Some(Hit::TaskModalCard) => {}
                    _ => self.cancel_task_modal(),
                }
            }
            return;
        }
        if self.note_editor.is_some() {
            if state == ElementState::Pressed && button == MouseButton::Left {
                match self.hit_at(x, y) {
                    Some(Hit::NoteCard) => {}
                    Some(Hit::NoteBackdrop)
                        if self
                            .note_editor
                            .as_ref()
                            .is_some_and(|ed| ed.area.text().is_empty()) =>
                    {
                        self.preedit = None;
                        self.note_editor = None;
                        self.needs_redraw = true;
                    }
                    _ => {}
                }
            }
            return;
        }
        if self.picker.is_some() {
            if state == ElementState::Pressed && button == MouseButton::Left {
                match self.hit_at(x, y) {
                    Some(Hit::PickerRow(row)) => {
                        if let Some(picker) = &mut self.picker {
                            picker.list.select(row);
                        }
                        self.submit_picker(el);
                    }
                    Some(Hit::PickerCard) => {}
                    _ => self.close_picker(),
                }
            }
            return;
        }
        if self.shortcuts.is_some() {
            if state == ElementState::Pressed
                && !matches!(self.hit_at(x, y), Some(Hit::ShortcutsCard))
            {
                self.close_shortcuts();
            }
            return;
        }
        if state == ElementState::Pressed {
            self.exit_nav();
        }
        if state == ElementState::Released {
            match self.press.take() {
                Some(Press::MouseReport { pane }) => {
                    self.sgr_mouse(pane, 0, false);
                }
                Some(Press::Select { pane, .. }) if button == MouseButton::Left => {
                    if self.config.copy_on_select {
                        self.copy_pane(pane, true);
                    }
                }
                Some(other @ Press::Select { .. }) => {
                    self.press = Some(other);
                }
                Some(Press::WorkspaceDrag {
                    dragging, moved, ..
                }) if button == MouseButton::Left => {
                    if moved {
                        self.schedule_save();
                    }
                    if dragging {
                        let hit = self.hit_at(x, y);
                        self.update_cursor(hit.as_ref());
                        self.hover = hit.filter(|h| h.is_button());
                        self.needs_redraw = true;
                    }
                }
                Some(other @ Press::WorkspaceDrag { .. }) => {
                    self.press = Some(other);
                }
                Some(Press::Divider { .. }) => {
                    let hit = self.hit_at(x, y);
                    self.update_cursor(hit.as_ref());
                }
                _ => {}
            }
            return;
        }
        if button != MouseButton::Left {
            if (button == MouseButton::Middle || button == MouseButton::Right)
                && let Some(Hit::Pane(p)) = self.hit_at(x, y)
                && self.mouse_mode(p)
            {
                self.sgr_mouse(p, if button == MouseButton::Middle { 1 } else { 2 }, true);
                self.press = Some(Press::MouseReport { pane: p });
            }
            return;
        }
        let now = Instant::now();
        let clicks = match self.last_click {
            Some((t, (lx, ly), n))
                if now.duration_since(t) < Duration::from_millis(400)
                    && (lx - x).abs() < 6.0
                    && (ly - y).abs() < 6.0 =>
            {
                (n % 3) + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, (x, y), clicks));

        let hit = self.hit_at(x, y);
        if let Some(edit) = &self.tab_edit {
            let clicking_editing_tab = matches!(hit, Some(Hit::Tab(i)) if {
                self.session
                    .workspaces
                    .get(self.session.active)
                    .and_then(|w| w.current_tabs().get(i))
                    .is_some_and(|t| self.session.active == edit.workspace && t.id == edit.tab_id)
            });
            if clicking_editing_tab {
                if let Some(edit) = &mut self.tab_edit {
                    edit.line.deselect();
                    self.needs_redraw = true;
                }
                return;
            }
            self.commit_tab_edit();
        }
        if !matches!(
            hit,
            Some(
                Hit::CloseTab(_)
                    | Hit::TaskFinish(_)
                    | Hit::TaskMerge(_)
                    | Hit::TaskProposalDiscard(_)
                    | Hit::TaskRestoreOriginal(_)
            )
        ) {
            self.close_guard.cancel();
        }
        self.task_list.cancel_delete();
        match hit {
            Some(Hit::Titlebar) => {
                if clicks == 2 {
                    if let Some(w) = &self.window {
                        w.set_maximized(!w.is_maximized());
                    }
                } else if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
            }
            Some(Hit::ToggleSidebar) => self.toggle_sidebar(),
            Some(Hit::UpdateIndicator) => self.click_update_indicator(el),
            Some(Hit::NewProject) => self.new_project(),
            Some(Hit::NewTab) => self.new_tab(),
            Some(Hit::TaskRow(id)) => self.open_task(id),
            Some(Hit::TaskNew) => self.open_task_modal(),
            Some(Hit::TaskPrincipal) => self.open_principal(),
            Some(Hit::TaskLaunch { id, prompt }) => {
                self.launch_task(id, prompt);
            }
            Some(Hit::TaskEdit(id)) => self.open_edit_modal(id),
            Some(Hit::TaskRefine(id)) => self.refine_task(id),
            Some(Hit::TaskProposalAccept(id)) => self.accept_proposal(id),
            Some(Hit::TaskProposalDiscard(id)) => {
                self.request_discard_proposal(id, REPEAT_CLICK);
            }
            Some(Hit::TaskRestoreOriginal(id)) => {
                self.request_restore_original(id, REPEAT_CLICK);
            }
            Some(Hit::TaskRelaunch(id)) => {
                self.relaunch_task(id);
            }
            Some(Hit::TaskOpenAgent(id)) => {
                self.open_task_agent(id);
            }
            Some(Hit::TaskConversation { id, index }) => {
                self.open_conversation(id, index);
            }
            Some(Hit::TaskFinish(id)) => self.request_finish_task(id, REPEAT_CLICK),
            Some(Hit::TaskOpenPr(id)) => self.open_task_pr(id),
            Some(Hit::TaskCheck { id, index }) => self.open_task_check(id, index),
            Some(Hit::TaskOpenLink(id)) => self.open_task_link(id),
            Some(Hit::TaskMerge(id)) => self.request_merge(id, REPEAT_CLICK),
            Some(Hit::TaskReview(id)) => self.open_review(id),
            Some(Hit::TaskVerify(id)) => self.rerun_verification(id),
            Some(Hit::TaskVerifySkip(id)) => self.skip_verification(id),
            Some(Hit::TaskVerifyLog(id)) => self.open_verification_log(id, None),
            Some(Hit::TaskVerifyConfigure(id)) => {
                if let Some(root) = self.task_project_root(id) {
                    self.open_project_settings(root);
                }
            }
            Some(Hit::TaskReviewerRun(id)) => self.request_review(id),
            Some(Hit::TaskReviewerStop(id)) => self.stop_review(id),
            Some(Hit::TaskReviewerSkip(id)) => self.toggle_skip_review(id),
            Some(Hit::TaskCiSend(id)) => self.request_ci_send(id),
            Some(Hit::TaskCard(_)) => {
                self.open_task_card();
            }
            Some(Hit::TaskListMode) => self.toggle_finished_tasks(),
            Some(Hit::TaskKindFilter) => self.cycle_task_kind_filter(),
            Some(Hit::ProjectChecks) => self.open_active_project_settings(),
            Some(Hit::BackToList) => self.toggle_task_list(),
            Some(Hit::Dashboard) => self.open_dashboard(),
            Some(Hit::DashboardProject(i)) => self.open_dashboard_project(i),
            Some(Hit::Workspace(i)) => {
                if let Some(ws) = self.session.workspaces.get(i) {
                    let id = ws.id;
                    let rect = self.hit_rect_for(&Hit::Workspace(i));
                    if self.session.activate_workspace(i) {
                        self.after_layout_change();
                    }
                    if self.session.workspaces.len() > 1
                        && let Some(r) = rect
                    {
                        self.press = Some(Press::WorkspaceDrag {
                            id,
                            start_y: y,
                            offset_y: y - r.y,
                            dragging: false,
                            moved: false,
                        });
                    }
                }
            }
            Some(Hit::ProjectGit(i)) => self.open_project_review(i),
            Some(Hit::Agent(p)) => {
                if self.session.focus_pane(p) {
                    self.after_layout_change();
                }
            }
            Some(Hit::Tab(i)) => {
                if clicks == 2 {
                    self.start_tab_rename(self.session.active, i);
                } else if let Some(ws) = self.session.active_workspace_mut()
                    && ws.set_current_active(i)
                {
                    self.after_layout_change();
                }
            }
            Some(Hit::CloseTab(i)) => {
                if let Some(ws) = self.session.active_workspace()
                    && let Some(tab) = ws.current_tabs().get(i)
                {
                    let tab_id = tab.id;
                    let panes = tab.tree.leaves();
                    self.close_panes(PendingClose::Tab(tab_id), &panes, "clic otra vez");
                }
            }
            Some(Hit::Divider {
                path,
                depth,
                dir,
                parent,
            }) => {
                self.press = Some(Press::Divider {
                    path,
                    depth,
                    dir,
                    parent,
                });
            }
            // Clic en el campo: quita la selección y deja el cursor donde estaba.
            Some(Hit::FindBar) => {
                if let Some(bar) = &mut self.find {
                    bar.line.deselect();
                    self.needs_redraw = true;
                }
            }
            Some(Hit::FindRegex) => self.toggle_find_regex(),
            Some(Hit::Pane(p)) => {
                if self.session.focused_pane() != Some(p) {
                    self.session.focus_pane(p);
                    self.after_layout_change();
                }
                if self.mouse_mode(p) {
                    self.sgr_mouse(p, 0, true);
                    self.press = Some(Press::MouseReport { pane: p });
                    return;
                }
                if self.modifiers.super_key() {
                    self.open_link_at(p);
                    return;
                }
                if let Some((pt, side)) = self.cell_at(p, x, y)
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    let ty = match clicks {
                        2 => SelectionType::Semantic,
                        3 => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };
                    let mut term = pu.handle.term.lock();
                    if self.modifiers.shift_key()
                        && let Some(sel) = term.selection.as_mut()
                    {
                        sel.update(pt, side);
                    } else {
                        term.selection = Some(Selection::new(ty, pt, side));
                    }
                    drop(term);
                    pu.dirty = true;
                    self.needs_redraw = true;
                    self.press = Some(Press::Select {
                        pane: p,
                        last_scroll: None,
                        scroll_acc: 0.0,
                    });
                }
            }
            Some(Hit::ReviewFile(i)) => self.review_select(i),
            Some(Hit::ReviewRow(i)) => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.cursor_to_row(i))
                {
                    self.needs_redraw = true;
                }
            }
            Some(Hit::ReviewSend) => {
                if let Some(id) = self.session.review_task() {
                    self.request_send_notes(id);
                }
            }
            Some(Hit::ReviewEdit) => self.open_review_file(),
            Some(Hit::ReviewClose) => self.close_screen(),
            Some(Hit::TreeRow(i)) => self.tree_click(i),
            Some(Hit::SearchRow(i)) => self.search_click(i),
            Some(Hit::SearchWord) => self.toggle_search_word(),
            Some(Hit::SearchRegex) => self.toggle_search_regex(),
            Some(
                Hit::SettingsBackdrop
                | Hit::SettingsCard
                | Hit::SettingsSection(_)
                | Hit::SettingsRow(_)
                | Hit::SettingsStep { .. }
                | Hit::SettingsField(_)
                | Hit::SettingsChoice(_)
                | Hit::SettingsButton(_)
                | Hit::SettingsMenu
                | Hit::SettingsMenuItem(_)
                | Hit::SettingsOpenConfig
                | Hit::ShortcutsBackdrop
                | Hit::ShortcutsCard
                | Hit::TaskModalBackdrop
                | Hit::TaskModalCard
                | Hit::TaskModalField(_)
                | Hit::TaskModalToggle(_)
                | Hit::TaskModalProject(_)
                | Hit::TaskModalKind(_)
                | Hit::TaskModalProfile(_)
                | Hit::TaskModalCreate
                | Hit::TaskModalCancel
                | Hit::NoteBackdrop
                | Hit::NoteCard
                | Hit::PickerBackdrop
                | Hit::PickerCard
                | Hit::PickerRow(_)
                | Hit::ReviewList
                | Hit::ReviewDiff
                | Hit::TreePanel
                | Hit::SearchPanel,
            )
            | None => {}
        }
    }

    /// Cmd+click: abre la URL bajo el cursor. Un hipervínculo OSC 8 solo se abre
    /// si su destino es web o correo (ver `links::openable`).
    fn open_link_at(&mut self, p: PaneId) {
        let Some((pt, _)) = self.cell_at(p, self.mouse.0, self.mouse.1) else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let term = pu.handle.term.lock();
        if let Some(link) = term.grid()[pt].hyperlink() {
            drop(term);
            let uri = link.uri();
            if links::openable(uri) {
                macos::open_url(uri);
            } else {
                let scheme = links::scheme(uri).unwrap_or_else(|| "sin esquema".into());
                log::warn!("hipervínculo OSC 8 no abierto: esquema {scheme}");
                self.toast(format!("No se abren enlaces {scheme}: solo web y correo"));
            }
            return;
        }
        let row = &term.grid()[pt.line];
        let cols = term.columns();
        let line: String = (0..cols).map(|c| row[Column(c)].c).collect();
        drop(term);
        if let Some(url) = links::url_at(&line, pt.column.0) {
            macos::open_url(url);
        }
    }

    /// Con `⌘` sobre un hipervínculo OSC 8, guarda su destino para mostrarlo en
    /// un tooltip. Sin `⌘` no toca el `Term`, así que mover el mouse sigue sin costo.
    pub(crate) fn update_link_hover(&mut self) {
        self.link_hover_with(self.modifiers.super_key());
    }

    pub(crate) fn link_hover_with(&mut self, cmd: bool) {
        let next = if cmd && !self.is_pressing() {
            match self.hit_at(self.mouse.0, self.mouse.1) {
                Some(Hit::Pane(p)) => self.osc8_link_at(p),
                _ => None,
            }
        } else {
            None
        };
        let same = match (&self.link_hover, &next) {
            (Some(a), Some(b)) => a.pane == b.pane && a.uri == b.uri,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.link_hover = next;
            self.needs_redraw = true;
        }
    }

    fn osc8_link_at(&self, p: PaneId) -> Option<LinkHover> {
        let (pt, _) = self.cell_at(p, self.mouse.0, self.mouse.1)?;
        let term = self.panes.get(&p)?.handle.term.lock();
        let link = term.grid()[pt].hyperlink()?;
        let row = (pt.line.0 + term.grid().display_offset() as i32).max(0) as usize;
        Some(LinkHover {
            pane: p,
            cell: (row, pt.column.0),
            uri: link.uri().to_owned(),
        })
    }

    pub(crate) fn wheel(&mut self, delta: MouseScrollDelta) {
        if self.settings.is_some() {
            if self.settings.as_ref().is_some_and(|m| m.menu.is_some()) {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
                };
                if dy > 0.0 {
                    self.scroll_choice_menu(-1);
                } else if dy < 0.0 {
                    self.scroll_choice_menu(1);
                }
                return;
            }
            let pt = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * crate::shortcuts::SCROLL_STEP_PT,
                MouseScrollDelta::PixelDelta(pos) => -(pos.y as f32) / self.scale,
            };
            self.scroll_settings(pt);
            return;
        }
        if self.picker.is_some() {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y,
                MouseScrollDelta::PixelDelta(pos) => -(pos.y as f32) / (24.0 * self.scale),
            };
            if let Some(picker) = &mut self.picker
                && picker.list.scroll_by(rows)
            {
                self.needs_redraw = true;
            }
            return;
        }
        if self.shortcuts.is_some() {
            let pt = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * crate::shortcuts::SCROLL_STEP_PT,
                MouseScrollDelta::PixelDelta(pos) => -(pos.y as f32) / self.scale,
            };
            self.scroll_shortcuts(pt);
            return;
        }
        if self.task_modal.is_some() || self.note_editor.is_some() {
            return;
        }
        if self.session.review().is_some() {
            let over_list = match self.hit_at(self.mouse.0, self.mouse.1) {
                Some(Hit::ReviewList | Hit::ReviewFile(_)) => true,
                Some(Hit::ReviewDiff | Hit::ReviewRow(_)) => false,
                _ => return,
            };
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    if over_list {
                        -y
                    } else {
                        -y * 3.0
                    }
                }
                MouseScrollDelta::PixelDelta(pos) => {
                    let row_h = if over_list {
                        24.0 * self.scale
                    } else {
                        self.cell_metrics().1
                    };
                    -(pos.y as f32) / row_h
                }
            };
            self.review_wheel(over_list, rows);
            return;
        }
        if self.session.screen.is_some() {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y,
                MouseScrollDelta::PixelDelta(pos) => -(pos.y as f32) / (24.0 * self.scale),
            };
            match self.hit_at(self.mouse.0, self.mouse.1) {
                Some(Hit::TreePanel | Hit::TreeRow(_)) => self.tree_wheel(rows),
                Some(Hit::SearchPanel | Hit::SearchRow(_)) => self.search_wheel(rows),
                _ => {}
            }
            return;
        }
        if self.in_task_list() {
            let (x, y) = self.mouse;
            if self.main_rect().contains(x, y) {
                let rows = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y,
                    MouseScrollDelta::PixelDelta(pos) => {
                        -(pos.y as f32) / view::task_row_pitch(self.scale)
                    }
                };
                if self.task_list.scroll_by(rows) {
                    self.needs_redraw = true;
                }
            }
            return;
        }
        if let Some(id) = self.empty_task_view() {
            let (x, y) = self.mouse;
            if self.main_rect().contains(x, y) {
                let rows = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 3.0,
                    MouseScrollDelta::PixelDelta(pos) => {
                        -(pos.y as f32) / self.task_list.detail_row_h()
                    }
                };
                self.scroll_task_detail(id, rows);
            }
            return;
        }
        // La rueda sobre la barra de búsqueda desplaza su pane.
        let p = match self.hit_at(self.mouse.0, self.mouse.1) {
            Some(Hit::Pane(p)) => p,
            Some(Hit::FindBar | Hit::FindRegex) => match &self.find {
                Some(bar) => bar.pane,
                None => return,
            },
            _ => return,
        };
        let (_, ch) = self.cell_metrics();
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y * 3.0,
            MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / ch,
        };
        let shift = self.modifiers.shift_key();
        let Some(pu) = self.panes.get_mut(&p) else {
            return;
        };
        pu.scroll_acc += lines;
        let whole = pu.scroll_acc.trunc() as i32;
        if whole == 0 {
            return;
        }
        pu.scroll_acc -= whole as f32;
        let mode = *pu.handle.term.lock().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !shift {
            let button = if whole > 0 { 64 } else { 65 };
            for _ in 0..whole.unsigned_abs().min(10) {
                self.sgr_mouse(p, button, true);
            }
        } else if mode.contains(TermMode::ALT_SCREEN)
            && mode.contains(TermMode::ALTERNATE_SCROLL)
            && !shift
        {
            let seq: &[u8] = match (whole > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            let bytes: Vec<u8> = seq.repeat(whole.unsigned_abs().min(20) as usize);
            self.reactor.write(p, bytes);
        } else {
            pu.handle.term.lock().scroll_display(Scroll::Delta(whole));
            pu.dirty = true;
            self.needs_redraw = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_scroll_accelerates_and_caps() {
        let near = select_scroll_speed(2.0);
        let mid = select_scroll_speed(40.0);
        let far = select_scroll_speed(300.0);
        assert!(near >= 8.0 && near < mid);
        assert!(mid < far);
        assert_eq!(far, 240.0);
    }
}
