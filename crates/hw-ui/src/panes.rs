//! Procesos de los panes y eventos del reactor: lanzar shells, escribir
//! la entrada, procesar la salida y los cambios de estado de los agentes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::term::test::TermSize;
use hw_core::resume::ResumeInfo;
use hw_core::{AgentState, PaneCtx, PaneId, PaneMeta, Rect, Task, TaskId, git, paths};
use hw_term::{ReactorEvent, SpawnOptions};

use crate::conversations::{build_resume_command, conversation_profile};
use crate::refine::refiner_to_resume;
use crate::stats::{INPUT_PROBE_TTL, InputProbe};
use crate::task_launch::{StepResult, hw_binary};
use crate::verify_gate::Gate;
use crate::{AgentUi, App, PaneUi, macos, term_view, view};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandOwner {
    Launch,
    Pr,
    Close,
    Review,
    PrStatus,
    Merge,
    Verify,
    None,
}

pub(crate) fn command_owner(
    in_launch: bool,
    in_pr: bool,
    in_close: bool,
    in_review: bool,
    in_pr_status: bool,
    in_merge: bool,
    in_verify: bool,
) -> CommandOwner {
    if in_launch {
        CommandOwner::Launch
    } else if in_pr {
        CommandOwner::Pr
    } else if in_close {
        CommandOwner::Close
    } else if in_review {
        CommandOwner::Review
    } else if in_pr_status {
        CommandOwner::PrStatus
    } else if in_merge {
        CommandOwner::Merge
    } else if in_verify {
        CommandOwner::Verify
    } else {
        CommandOwner::None
    }
}

fn is_printable(byte: u8) -> bool {
    byte >= 0x20 && byte != 0x7f
}

fn escape_sequence_len(bytes: &[u8]) -> usize {
    match bytes.get(1) {
        None => 1,
        Some(b'[') => {
            let mut i = 2;
            while i < bytes.len() && (0x20..=0x3f).contains(&bytes[i]) {
                i += 1;
            }
            if i < bytes.len() { i + 1 } else { i }
        }
        Some(b'O') => bytes.len().min(3),
        Some(_) => 2,
    }
}

pub(crate) fn draft_after_input(draft: bool, bytes: &[u8]) -> bool {
    let mut state = draft;
    let mut in_paste = false;
    let mut i = 0;
    while i < bytes.len() {
        if in_paste {
            if bytes[i..].starts_with(b"\x1b[201~") {
                in_paste = false;
                i += 6;
            } else {
                if is_printable(bytes[i]) {
                    state = true;
                }
                i += 1;
            }
        } else if bytes[i..].starts_with(b"\x1b[200~") {
            in_paste = true;
            i += 6;
        } else if bytes[i] == 0x1b {
            i += escape_sequence_len(&bytes[i..]);
        } else if matches!(bytes[i], b'\r' | 0x03 | 0x15) {
            state = false;
            i += 1;
        } else {
            if is_printable(bytes[i]) {
                state = true;
            }
            i += 1;
        }
    }
    state
}

pub(crate) fn starts_new_work(prev: Option<AgentState>, next: AgentState) -> bool {
    prev == Some(AgentState::Idle) && next == AgentState::Working
}

pub(crate) fn clears_ready(task: &Task, tab: usize) -> bool {
    let Some(t) = task.tabs.get(tab) else {
        return false;
    };
    task.main_tab.is_none() || task.main_tab == Some(t.id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NewWorkEffect {
    pub save: bool,
    pub cancel_verify: bool,
    pub cancel_review: bool,
}

pub(crate) fn apply_new_work(task: &mut Task, gate: &mut Gate, manual: bool) -> NewWorkEffect {
    let mut save = task.clear_ready();
    gate.take_last(task.id);
    let mut cancel_verify = false;
    let mut cancel_review = false;
    if !gate.take_written(task.id) {
        if !gate.asked_to_repeat(task.id) {
            save |= task.clear_verify_failures();
            gate.take_held(task.id);
        }
        if task.review_used || task.review_pending {
            task.review_used = false;
            task.review_pending = false;
            save = true;
        }
        if task.ci_failures != 0 {
            task.ci_failures = 0;
            save = true;
        }
        cancel_verify = !manual && !gate.has_waiters(task.id);
        cancel_review = true;
    }
    NewWorkEffect {
        save,
        cancel_verify,
        cancel_review,
    }
}

pub(crate) fn take_spawn_resume(
    resume_agents: bool,
    has_pending_first: bool,
    meta: Option<&mut PaneMeta>,
) -> (PathBuf, Option<ResumeInfo>) {
    let Some(meta) = meta else {
        return (paths::home(), None);
    };
    if !has_pending_first
        && resume_agents
        && let Some(r) = meta.resume.take()
    {
        return (meta.cwd.clone(), Some(r));
    }
    (meta.cwd.clone(), None)
}

impl App {
    pub(crate) fn task_of_pane(&self, pane: PaneId) -> Option<TaskId> {
        let loc = self.session.locate(pane)?;
        match loc.ctx {
            PaneCtx::Principal => None,
            PaneCtx::Task(i) => self.session.workspaces[loc.workspace]
                .tasks
                .get(i)
                .map(|t| t.id),
        }
    }

    pub(crate) fn next_command_id(&mut self) -> u64 {
        self.next_cmd_id += 1;
        self.next_cmd_id
    }
    /// Lanza el proceso del pane si aún no existe (restauración perezosa) y
    /// ajusta su tamaño al rect visible.
    pub fn ensure_spawned(&mut self, pane: PaneId, content: Rect) {
        let size = self.window_size_for(content);
        if let Some(pu) = self.panes.get_mut(&pane) {
            if pu.size.num_cols != size.num_cols
                || pu.size.num_lines != size.num_lines
                || pu.size.cell_width != size.cell_width
                || pu.size.cell_height != size.cell_height
            {
                pu.size = size;
                pu.handle.term.lock().resize(TermSize::new(
                    size.num_cols as usize,
                    size.num_lines as usize,
                ));
                self.reactor.resize(pane, size);
                pu.dirty = true;
            }
            return;
        }
        let has_pending_first = self.launches.has_first_command(pane);
        let (fallback_cwd, pending_resume) = take_spawn_resume(
            self.config.resume_agents,
            has_pending_first,
            self.session.pane_meta_mut(pane),
        );
        let (cwd, resume_command) = if let Some(r) = pending_resume {
            self.schedule_save();
            let task_id = self.task_of_pane(pane);
            if let Some(id) = refiner_to_resume(&self.session, pane, &r) {
                match self.refiner_resume_command(id, &r.agent, &r.session) {
                    Some((root, cmd)) => {
                        self.launches.set_resuming(pane, r);
                        (root, Some(cmd))
                    }
                    None => (fallback_cwd, None),
                }
            } else if r.cwd.is_dir()
                && let Some(spec) = self.launch_specs.get(&r.agent)
            {
                let (instructions, profile) = match task_id {
                    Some(id) => {
                        let task = self.session.task(id);
                        let use_worktree = task.is_none_or(|t| t.use_worktree);
                        let kind = task.and_then(|t| t.kind);
                        let profile = if let Some(task) = task
                            && let Some(conv) = task
                                .conversations
                                .iter()
                                .find(|c| c.agent == r.agent && c.session == r.session)
                        {
                            Some(conversation_profile(
                                &self.config,
                                &self.launch_specs,
                                conv,
                                task.profile.as_deref(),
                            ))
                        } else {
                            let p = self.task_profile(id);
                            (p.agent == r.agent).then_some(p)
                        };
                        (Some(git::task_instructions(use_worktree, kind)), profile)
                    }
                    None => (None, None),
                };
                let hw = hw_binary();
                match build_resume_command(
                    &r.agent,
                    spec,
                    &r.session,
                    profile.as_ref(),
                    instructions.as_deref(),
                    self.config.tasks.allow_task_commands,
                    &paths::integrations_dir(),
                    &hw,
                ) {
                    Some(cmd) => {
                        self.launches.set_resuming(pane, r.clone());
                        (r.cwd, Some(cmd))
                    }
                    None => (fallback_cwd, None),
                }
            } else {
                (fallback_cwd, None)
            }
        } else {
            (fallback_cwd, None)
        };
        let first_command = self.launches.take_first_command(pane, resume_command);
        self.spawn_pane(pane, cwd, None, first_command, size);
    }

    pub(crate) fn spawn_pane(
        &mut self,
        pane: PaneId,
        cwd: PathBuf,
        command: Option<String>,
        first_command: Option<String>,
        size: WindowSize,
    ) {
        let opts = SpawnOptions {
            cwd,
            command,
            first_command,
            shell: Some(self.config.shell.clone()).filter(|s| !s.is_empty()),
            scrollback: self.config.scrollback,
            size,
            socket: paths::socket_path(),
        };
        match self.reactor.spawn(pane, &opts) {
            Ok(handle) => {
                self.panes.insert(
                    pane,
                    PaneUi {
                        handle,
                        title: None,
                        agent: None,
                        size,
                        cache: term_view::PaneCache::default(),
                        dirty: true,
                        draft: false,
                        scroll_acc: 0.0,
                        scrollback: opts.scrollback,
                    },
                );
            }
            Err(e) => {
                log::error!("no se pudo lanzar el shell: {e}");
                self.toast(format!("No se pudo lanzar el shell: {e}"));
            }
        }
    }

    pub(crate) fn update_pane_draft(&mut self, p: PaneId, bytes: &[u8]) -> bool {
        let Some(pu) = self.panes.get_mut(&p) else {
            return false;
        };
        let was = pu.draft;
        pu.draft = draft_after_input(was, bytes);
        was && !pu.draft && matches!(bytes, b"\x03" | b"\x15")
    }

    pub(crate) fn finish_pane_input(&mut self, p: PaneId, cleared_by_cancel: bool) {
        if cleared_by_cancel && let Some(task_id) = self.task_of_pane(p) {
            self.deliver_held(task_id);
            self.deliver_ci(task_id);
        }
    }

    /// Escribe entrada del usuario en un pane y empieza a medir la latencia hasta
    /// el primer frame con la respuesta. Mide una entrada a la vez: si ya hay una
    /// pendiente y reciente en el mismo pane, se conserva la más antigua.
    pub(crate) fn write_input(&mut self, p: PaneId, bytes: Vec<u8>) {
        let now = Instant::now();
        let keep = self
            .input_probe
            .is_some_and(|pr| pr.pane == p && now.duration_since(pr.at) < INPUT_PROBE_TTL);
        // Solo el pane enfocado: es visible, así que su salida produce un frame.
        if !keep && self.session.focused_pane() == Some(p) && !self.hidden() {
            self.input_probe = Some(InputProbe {
                pane: p,
                at: now,
                output_seen: false,
            });
        }
        let cleared_by_cancel = self.update_pane_draft(p, &bytes);
        self.reactor.write(p, bytes);
        self.finish_pane_input(p, cleared_by_cancel);
    }

    pub(crate) fn drain_reactor(&mut self) {
        let out = self.reactor.take();
        let visible: Vec<PaneId> = self.visible_panes().into_iter().map(|(p, _)| p).collect();
        if !out.dirty.is_empty() && self.project_refresh_at.is_none() {
            // Tras un `cd` el prompt se redibuja: revisar el cwd un poco después.
            self.project_refresh_at = Some(Instant::now() + Duration::from_millis(400));
        }
        for p in out.dirty {
            // Salida en el pane de la barra de búsqueda: la actual, el cursor y
            // el origen se corrigen antes de usarlos (`FindBar::sync`).
            if let Some(bar) = self.find.as_mut().filter(|b| b.pane == p) {
                bar.output = true;
            }
            if let Some(pu) = self.panes.get_mut(&p) {
                pu.dirty = true;
                if visible.contains(&p) {
                    self.needs_redraw = true;
                }
            }
            if let Some(probe) = &mut self.input_probe
                && probe.pane == p
                && visible.contains(&p)
            {
                probe.output_seen = true;
            }
        }
        for ev in out.events {
            match ev {
                ReactorEvent::Exited { pane, .. } => self.pane_exited(pane),
                ReactorEvent::Title { pane, title } => {
                    let loc = self.session.locate(pane);
                    let visible_labels = |app: &Self, l: hw_core::PaneLoc| {
                        let ws = &app.session.workspaces[l.workspace];
                        let tab = app.session.tab_at(l)?;
                        let task_title = match l.ctx {
                            hw_core::PaneCtx::Principal => None,
                            hw_core::PaneCtx::Task(ki) => {
                                ws.tasks.get(ki).map(|t| t.title.as_str())
                            }
                        };
                        let agent_title = app.agent_title_for(pane, tab, Some(&ws.name));
                        let row_title = view::agent_row_title(task_title, agent_title.as_deref())
                            .map(str::to_string);
                        Some((app.tab_label_for(tab, Some(&ws.name)), row_title))
                    };
                    let before = loc.and_then(|l| visible_labels(self, l));
                    if let Some(pu) = self.panes.get_mut(&pane) {
                        pu.title = title;
                    }
                    let after = loc.and_then(|l| visible_labels(self, l));
                    if before != after {
                        self.needs_redraw = true;
                    }
                }
                ReactorEvent::Bell { pane } => {
                    if (!visible.contains(&pane) || !self.window_focused)
                        && self.config.notify_bounce
                    {
                        macos::request_attention();
                    }
                }
                ReactorEvent::ClipboardStore { text } => macos::clipboard_set(&text),
                ReactorEvent::Agent { pane, agent } => {
                    match &agent {
                        Some(snap) => {
                            if let Some(info) = self.launches.take_resuming(pane, &snap.kind) {
                                self.record_conversation(pane, info);
                            }
                        }
                        None => self.forget_resume(pane),
                    }
                    self.agent_changed(pane, agent, &visible);
                }
                ReactorEvent::AgentSession { pane, session } => match session {
                    Some(s) => self.record_resume(pane, s),
                    None => self.forget_resume(pane),
                },
                ReactorEvent::Ipc { client, request } => {
                    if let Some(resp) = self.ipc(client, request) {
                        self.reactor.ipc_reply(client, resp);
                    }
                }
                ReactorEvent::ClientGone { client } => self.verify_gate.leave(client),
                ReactorEvent::CommandDone {
                    id,
                    code,
                    stdout,
                    stderr,
                    truncated,
                    timed_out,
                    cancelled,
                } => {
                    log::debug!(
                        "comando {id} terminado: code={code:?} truncated={truncated} timed_out={timed_out} cancelled={cancelled}"
                    );
                    if self.reviewer.has_command(id) {
                        self.reviewer_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                        );
                        continue;
                    }
                    if self.ci.has_command(id) {
                        self.ci_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                        );
                        continue;
                    }
                    if self.git_states.has_command(id) {
                        self.git_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                        );
                        continue;
                    }
                    if self
                        .files_tree
                        .as_ref()
                        .is_some_and(|tree| tree.has_command(id))
                    {
                        self.tree_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                        );
                        continue;
                    }
                    if self
                        .search
                        .as_ref()
                        .is_some_and(|search| search.has_command(id))
                    {
                        self.search_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                            truncated,
                        );
                        continue;
                    }
                    if self.has_files_command(id) {
                        self.files_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                            truncated,
                        );
                        continue;
                    }
                    if self.editor.has_command(id) {
                        self.editor_command_done(
                            id,
                            StepResult {
                                code,
                                stdout,
                                stderr,
                                timed_out,
                                cancelled,
                            },
                        );
                        continue;
                    }
                    match command_owner(
                        self.launches.has_command(id),
                        self.pr_ops.has_command(id),
                        self.close_ops.has_command(id),
                        self.review.as_ref().is_some_and(|r| r.has_command(id)),
                        self.pr_states.has_command(id),
                        self.merge_ops.has_command(id),
                        self.verify.has_command(id),
                    ) {
                        CommandOwner::Launch => {
                            let _ = self.launch_command_done(
                                id, code, stdout, stderr, timed_out, cancelled,
                            );
                        }
                        CommandOwner::Pr => {
                            let _ = self
                                .pr_command_done(id, code, stdout, stderr, timed_out, cancelled);
                        }
                        CommandOwner::Close => {
                            let _ = self
                                .close_command_done(id, code, stdout, stderr, timed_out, cancelled);
                        }
                        CommandOwner::Review => {
                            self.review_command_done(
                                id,
                                StepResult {
                                    code,
                                    stdout,
                                    stderr,
                                    timed_out,
                                    cancelled,
                                },
                                truncated,
                            );
                        }
                        CommandOwner::PrStatus => {
                            let _ = self.pr_status_done(
                                id,
                                StepResult {
                                    code,
                                    stdout,
                                    stderr,
                                    timed_out,
                                    cancelled,
                                },
                            );
                        }
                        CommandOwner::Merge => {
                            let _ = self.merge_command_done(
                                id,
                                StepResult {
                                    code,
                                    stdout,
                                    stderr,
                                    timed_out,
                                    cancelled,
                                },
                            );
                        }
                        CommandOwner::Verify => {
                            self.verify_command_done(
                                id,
                                StepResult {
                                    code,
                                    stdout,
                                    stderr,
                                    timed_out,
                                    cancelled,
                                },
                            );
                        }
                        CommandOwner::None => {}
                    }
                }
                ReactorEvent::Fatal { error } => self.reactor_error = Some(error),
            }
        }
        self.check_task_waiters();
    }

    fn record_resume(&mut self, pane: PaneId, session: hw_term::AgentSession) {
        if !self
            .launch_specs
            .get(&session.kind)
            .is_some_and(hw_core::LaunchSpec::can_resume)
        {
            return;
        }
        let Some(meta) = self.session.pane_meta_mut(pane) else {
            return;
        };
        let cwd = match session.cwd {
            Some(c) if c.is_absolute() => c,
            _ => meta.cwd.clone(),
        };
        let Some(info) = hw_core::resume::ResumeInfo::new(&session.kind, &session.id, cwd) else {
            return;
        };
        self.record_conversation(pane, info);
    }

    fn record_conversation(&mut self, pane: PaneId, info: ResumeInfo) {
        let mut save = false;
        if let Some(meta) = self.session.pane_meta_mut(pane)
            && meta.resume.as_ref() != Some(&info)
        {
            meta.resume = Some(info.clone());
            save = true;
        }
        let refine = self.session.refine_task_of_pane(pane).is_some();
        let refiner_profile = refine.then(|| self.refiner_profile_name()).flatten();
        if let Some(task_id) = self.task_of_pane(pane)
            && let Some(task) = self.session.task_mut(task_id)
        {
            let profile_name = if refine {
                refiner_profile
            } else {
                Some(self.config.task_profile_name(task.profile.as_deref()))
            };
            let profile = profile_name.filter(|name| {
                self.config
                    .profile(name)
                    .is_some_and(|p| p.agent == info.agent)
            });
            task.record_conversation(&info, profile, crate::task_modal::unix_now(), refine);
            save = true;
        }
        if save {
            self.schedule_save();
        }
    }

    fn forget_resume(&mut self, pane: PaneId) {
        let task_id = self.task_of_pane(pane);
        let Some(resume) = self
            .session
            .pane_meta_mut(pane)
            .and_then(|m| m.resume.take())
        else {
            return;
        };
        if let Some(task_id) = task_id
            && let Some(task) = self.session.task_mut(task_id)
        {
            task.touch_conversation(
                &resume.agent,
                &resume.session,
                crate::task_modal::unix_now(),
            );
        }
        self.schedule_save();
    }

    fn agent_changed(
        &mut self,
        pane: PaneId,
        snap: Option<hw_term::AgentSnapshot>,
        visible: &[PaneId],
    ) {
        let seen = self.window_focused && visible.contains(&pane);
        let notify_sound = self.config.notify_sound;
        let loc = self.session.locate(pane);
        let ws_name = loc.map(|l| self.session.workspaces[l.workspace].name.clone());
        let cwd = self.session.pane_meta(pane).map(|m| m.cwd.clone());
        let Some(pu) = self.panes.get_mut(&pane) else {
            return;
        };
        let prev_state = pu.agent.as_ref().map(|a| a.state);
        let next_state = snap.as_ref().map(|s| s.state);
        let mut attention = false;
        let mut settled = false;
        match snap {
            None => {
                pu.draft = false;
                if let Some(prev) = pu.agent.take() {
                    settled = prev.state == AgentState::Working;
                    if let Some(t) = pu.title.as_deref()
                        && view::is_agent_like_title(
                            &prev.kind,
                            t,
                            cwd.as_deref(),
                            ws_name.as_deref(),
                        )
                    {
                        pu.title = None;
                    }
                }
            }
            Some(s) => {
                let now = Instant::now();
                match &mut pu.agent {
                    Some(a) => {
                        if a.state != s.state {
                            let was_working = a.state == AgentState::Working;
                            settled = was_working;
                            a.since = now;
                            if s.state == AgentState::Idle && was_working && !seen {
                                a.unseen = true;
                                attention = true;
                            }
                            if s.state == AgentState::Blocked && !seen {
                                attention = true;
                            }
                            if s.state == AgentState::Working {
                                a.unseen = false;
                            }
                        }
                        if s.state == AgentState::Working {
                            a.worked = true;
                        }
                        if s.state == AgentState::Idle {
                            a.subagents.clear();
                        }
                        a.state = s.state;
                        a.kind = s.kind;
                        a.reported = s.reported;
                    }
                    None => {
                        attention = s.state == AgentState::Blocked && !seen;
                        pu.agent = Some(AgentUi {
                            kind: s.kind,
                            state: s.state,
                            reported: s.reported,
                            since: now,
                            unseen: false,
                            worked: s.state == AgentState::Working,
                            subagents: HashSet::new(),
                        });
                    }
                }
            }
        }
        let mut new_work = None;
        if let Some(next) = next_state
            && starts_new_work(prev_state, next)
            && let Some(l) = loc
            && let PaneCtx::Task(i) = l.ctx
            && let Some(task) = self.session.workspaces[l.workspace].tasks.get_mut(i)
            && clears_ready(task, l.tab)
        {
            let manual = self.verify.is_manual(task.id);
            new_work = Some((task.id, apply_new_work(task, &mut self.verify_gate, manual)));
        }
        if let Some((task_id, effect)) = new_work {
            if effect.save {
                self.schedule_save();
            }
            if effect.cancel_verify {
                self.cancel_verification(task_id);
            }
            if effect.cancel_review {
                self.cancel_review(task_id);
            }
        }
        if attention {
            if notify_sound {
                macos::play_sound("Glass");
            }
            if !self.window_focused && self.config.notify_bounce {
                macos::request_attention();
            }
        }
        self.update_badge();
        self.needs_redraw = true;
        if settled {
            self.review_pane_settled(pane);
            self.tree_pane_settled(pane);
            self.refresh_pane_git(pane);
        }
        if self.has_notes_tracking() {
            self.notes_agent_changed(pane);
        }
        self.ci_agent_changed(pane);
        if let Some(l) = loc
            && let PaneCtx::Task(i) = l.ctx
            && let Some(task_id) = self.session.workspaces[l.workspace]
                .tasks
                .get(i)
                .map(|t| t.id)
        {
            self.deliver_held(task_id);
            self.deliver_ci(task_id);
        }
    }

    pub(crate) fn update_badge(&mut self) {
        let n = self
            .panes
            .values()
            .filter(|p| {
                p.agent
                    .as_ref()
                    .is_some_and(|a| a.status().needs_attention())
            })
            .count();
        if n != self.badge {
            self.badge = n;
            let label = n.to_string();
            macos::set_badge(if n == 0 { None } else { Some(&label) });
        }
    }

    /// Limpia "listo sin ver" de los panes del tab visible.
    pub(crate) fn mark_seen_visible(&mut self) {
        if !self.window_focused {
            return;
        }
        let vis: Vec<PaneId> = self.visible_panes().into_iter().map(|(p, _)| p).collect();
        let mut changed = false;
        for p in vis {
            if let Some(a) = self.panes.get_mut(&p).and_then(|pu| pu.agent.as_mut())
                && a.unseen
            {
                a.unseen = false;
                changed = true;
            }
        }
        if changed {
            self.update_badge();
            self.needs_redraw = true;
        }
    }

    fn pane_exited(&mut self, pane: PaneId) {
        self.panes.remove(&pane);
        self.launches.forget_resuming(pane);
        if self.has_notes_tracking() {
            self.notes_agent_changed(pane);
        }
        self.ci_agent_changed(pane);
        if let Some(task_id) = self.task_of_pane(pane) {
            self.deliver_held(task_id);
            self.deliver_ci(task_id);
        }
        if self.session.remove_pane(pane) {
            self.after_layout_change();
        }
        self.prune_find();
        self.update_badge();
    }

    pub(crate) fn after_layout_change(&mut self) {
        self.prune_review();
        self.prune_tree();
        self.prune_search();
        self.prune_tab_edit();
        self.prune_find();
        self.prune_task_list();
        self.record_place();
        self.refresh_projects();
        self.mark_seen_visible();
        self.invalidate_all();
        self.schedule_save();
        self.refresh_pr_states();
        self.refresh_git_on_view_change();
        self.refresh_active_diagnosis();
        self.check_task_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_owner_prioriza_launch_luego_pr_cierre_revision_estado_y_merge() {
        assert_eq!(
            command_owner(true, false, false, false, false, false, false),
            CommandOwner::Launch
        );
        assert_eq!(
            command_owner(true, true, true, true, true, true, true),
            CommandOwner::Launch
        );
        assert_eq!(
            command_owner(false, true, false, false, false, false, false),
            CommandOwner::Pr
        );
        assert_eq!(
            command_owner(false, true, true, true, true, true, true),
            CommandOwner::Pr
        );
        assert_eq!(
            command_owner(false, false, true, false, false, false, false),
            CommandOwner::Close
        );
        assert_eq!(
            command_owner(false, false, true, true, true, true, true),
            CommandOwner::Close
        );
        assert_eq!(
            command_owner(false, false, false, true, false, false, false),
            CommandOwner::Review
        );
        assert_eq!(
            command_owner(false, false, false, true, true, true, true),
            CommandOwner::Review
        );
        assert_eq!(
            command_owner(false, false, false, false, true, false, false),
            CommandOwner::PrStatus
        );
        assert_eq!(
            command_owner(false, false, false, false, true, true, true),
            CommandOwner::PrStatus
        );
        assert_eq!(
            command_owner(false, false, false, false, false, true, false),
            CommandOwner::Merge
        );
        assert_eq!(
            command_owner(false, false, false, false, false, true, true),
            CommandOwner::Merge
        );
        assert_eq!(
            command_owner(false, false, false, false, false, false, true),
            CommandOwner::Verify
        );
        assert_eq!(
            command_owner(false, false, false, false, false, false, false),
            CommandOwner::None
        );
    }

    #[test]
    fn starts_new_work_solo_cuenta_de_idle_a_working() {
        let prevs = [
            None,
            Some(AgentState::Idle),
            Some(AgentState::Working),
            Some(AgentState::Blocked),
        ];
        let nexts = [AgentState::Working, AgentState::Idle, AgentState::Blocked];
        for prev in prevs {
            for next in nexts {
                let esperado = prev == Some(AgentState::Idle) && next == AgentState::Working;
                assert_eq!(starts_new_work(prev, next), esperado);
            }
        }
    }

    #[test]
    fn clears_ready_respeta_tab_principal_e_indice() {
        use hw_core::{PaneTree, Tab, TabId};
        use std::collections::BTreeMap;

        let make_tab = |id: u64, pane: u64| Tab {
            id: TabId(id),
            name: None,
            tree: PaneTree::Leaf(PaneId(pane)),
            focused: PaneId(pane),
            zoomed: false,
            panes: BTreeMap::new(),
        };

        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 0);
        task.tabs.push(make_tab(10, 1));
        task.tabs.push(make_tab(20, 2));

        assert!(clears_ready(&task, 0));
        assert!(clears_ready(&task, 1));
        assert!(!clears_ready(&task, 2));

        task.main_tab = Some(TabId(10));
        assert!(clears_ready(&task, 0));
        assert!(!clears_ready(&task, 1));
        assert!(!clears_ready(&task, 2));
    }

    #[test]
    fn take_spawn_resume_conserva_meta_resume_si_hay_primer_comando_pendiente() {
        let info = ResumeInfo::new(
            "claude",
            "550e8400-e29b-41d4-a716-446655440000",
            PathBuf::from("/tmp/conv"),
        )
        .unwrap();
        let mut meta = PaneMeta {
            cwd: PathBuf::from("/tmp/panel"),
            name: None,
            resume: Some(info.clone()),
        };

        let (cwd, resume) = take_spawn_resume(true, true, Some(&mut meta));
        assert_eq!(cwd, PathBuf::from("/tmp/panel"));
        assert_eq!(resume, None);
        assert_eq!(meta.resume, Some(info.clone()));

        let (cwd, resume) = take_spawn_resume(true, false, Some(&mut meta));
        assert_eq!(cwd, PathBuf::from("/tmp/panel"));
        assert_eq!(resume, Some(info));
        assert_eq!(meta.resume, None);
    }

    #[test]
    fn apply_new_work_de_la_app_no_reinicia_intentos() {
        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 0);
        task.verify_failures = 2;
        task.review_used = true;
        task.review_pending = true;
        let mut gate = Gate::default();
        gate.mark_written(task.id);

        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: false,
                cancel_verify: false,
                cancel_review: false,
            }
        );
        assert_eq!(task.verify_failures, 2);
        assert!(task.review_used);
        assert!(task.review_pending);

        task.mark_ready(None, 10);
        gate.mark_written(task.id);
        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: true,
                cancel_verify: false,
                cancel_review: false,
            }
        );
        assert_eq!(task.ready, None);
        assert_eq!(task.verify_failures, 2);
        assert!(task.review_used);
        assert!(task.review_pending);
    }

    #[test]
    fn apply_new_work_de_la_persona_reinicia_intentos_y_cancela_sin_esperadores() {
        let mut task = Task::new(TaskId(2), "t".into(), String::new(), 0);
        task.verify_failures = 2;
        let mut gate = Gate::default();
        gate.hold(task.id, "fallo pendiente".into());
        gate.wait(99, TaskId(3), Instant::now());

        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: true,
                cancel_verify: true,
                cancel_review: true,
            }
        );
        assert_eq!(task.verify_failures, 0);
        assert!(!gate.holds(task.id));
        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: false,
                cancel_verify: true,
                cancel_review: true,
            }
        );

        task.mark_ready(None, 20);
        task.verify_failures = 1;
        gate.hold(task.id, "otro fallo".into());
        gate.wait(10, task.id, Instant::now());
        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: true,
                cancel_verify: false,
                cancel_review: true,
            }
        );
        assert_eq!(task.ready, None);
        assert_eq!(task.verify_failures, 0);
        assert!(!gate.holds(task.id));

        gate.leave(10);
        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: false,
                cancel_verify: true,
                cancel_review: true,
            }
        );
    }

    #[test]
    fn apply_new_work_conserva_el_fallo_si_la_app_pidio_escribirle_al_agente() {
        let mut task = Task::new(TaskId(7), "t".into(), String::new(), 0);
        task.verify_failures = 1;
        task.review_used = true;
        let mut gate = Gate::default();
        gate.hold(task.id, "fallo sin hooks".into());
        assert!(gate.ask_to_repeat(task.id));

        for save in [true, false] {
            assert_eq!(
                apply_new_work(&mut task, &mut gate, false),
                NewWorkEffect {
                    save,
                    cancel_verify: true,
                    cancel_review: true,
                }
            );
            assert_eq!(task.verify_failures, 1);
            assert!(!task.review_used);
            assert!(gate.holds_failure(task.id));
        }

        assert_eq!(gate.take_failure(task.id), Some("fallo sin hooks".into()));
        assert!(apply_new_work(&mut task, &mut gate, false).save);
        assert_eq!(task.verify_failures, 0);
    }

    #[test]
    fn apply_new_work_de_la_persona_limpia_estado_de_revision() {
        let mut task = Task::new(TaskId(5), "t".into(), String::new(), 0);
        task.review_used = true;
        let mut gate = Gate::default();

        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: true,
                cancel_verify: true,
                cancel_review: true,
            }
        );
        assert!(!task.review_used);
        assert!(!task.review_pending);

        task.review_pending = true;
        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: true,
                cancel_verify: true,
                cancel_review: true,
            }
        );
        assert!(!task.review_used);
        assert!(!task.review_pending);
    }

    #[test]
    fn apply_new_work_no_cancela_verificacion_pedida_por_la_persona() {
        let mut task = Task::new(TaskId(4), "t".into(), String::new(), 0);
        task.verify_failures = 2;
        task.mark_ready(None, 30);
        let mut gate = Gate::default();
        gate.hold(task.id, "fallo pendiente".into());

        assert_eq!(
            apply_new_work(&mut task, &mut gate, true),
            NewWorkEffect {
                save: true,
                cancel_verify: false,
                cancel_review: true,
            }
        );
        assert_eq!(task.ready, None);
        assert_eq!(task.verify_failures, 0);
        assert!(!gate.holds(task.id));
    }

    #[test]
    fn apply_new_work_descarta_el_ultimo_fallo_de_la_app_y_de_la_persona() {
        let mut task = Task::new(TaskId(6), "t".into(), String::new(), 0);
        let mut gate = Gate::default();
        gate.keep_last(task.id, "fallo de app".into());
        gate.keep_last(TaskId(99), "otra tarea".into());
        gate.mark_written(task.id);

        apply_new_work(&mut task, &mut gate, false);
        assert_eq!(gate.take_last(task.id), None);
        assert_eq!(gate.take_last(TaskId(99)), Some("otra tarea".into()));

        gate.keep_last(task.id, "fallo de persona".into());
        gate.keep_last(TaskId(99), "otra tarea".into());

        apply_new_work(&mut task, &mut gate, false);
        assert_eq!(gate.take_last(task.id), None);
        assert_eq!(gate.take_last(TaskId(99)), Some("otra tarea".into()));
    }

    #[test]
    fn apply_new_work_reinicia_ci_failures_solo_si_escribe_la_persona() {
        let mut task = Task::new(TaskId(8), "t".into(), String::new(), 0);
        task.ci_failures = 2;
        let mut gate = Gate::default();
        gate.mark_written(task.id);

        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: false,
                cancel_verify: false,
                cancel_review: false,
            }
        );
        assert_eq!(task.ci_failures, 2);

        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: true,
                cancel_verify: true,
                cancel_review: true,
            }
        );
        assert_eq!(task.ci_failures, 0);

        assert_eq!(
            apply_new_work(&mut task, &mut gate, false),
            NewWorkEffect {
                save: false,
                cancel_verify: true,
                cancel_review: true,
            }
        );
        assert_eq!(task.ci_failures, 0);
    }

    #[test]
    fn draft_after_input_cubre_todos_los_casos() {
        assert!(!draft_after_input(true, b"\r"));
        assert!(!draft_after_input(true, b"\x03"));
        assert!(!draft_after_input(true, b"\x15"));
        assert!(!draft_after_input(false, b"\r"));

        assert!(draft_after_input(false, b"a"));
        assert!(draft_after_input(false, b" "));
        assert!(draft_after_input(false, "ñ".as_bytes()));
        assert!(draft_after_input(false, b"\x1b[200~hola\x1b[201~"));
        assert!(draft_after_input(false, "\x1b[200~áéí\x1b[201~".as_bytes()));
        assert!(!draft_after_input(false, b"\x1b[200~\x1b[201~"));
        assert!(draft_after_input(true, b"\x1b[200~\x1b[201~"));

        assert!(!draft_after_input(false, b"hola\r"));
        assert!(!draft_after_input(true, b"hola\r"));
        assert!(draft_after_input(false, b"hola\rmundo"));
        assert!(!draft_after_input(true, b"hola\x03"));
        assert!(!draft_after_input(true, b"hola\x15"));
        assert!(draft_after_input(false, b"hola\x15nuevo"));
        assert!(!draft_after_input(false, b"\x1b[200~hola\x1b[201~\r"));
        assert!(!draft_after_input(true, b"\x1b[200~hola\x1b[201~\x03"));
        assert!(draft_after_input(false, b"\x1b[200~hola\rmundo\x1b[201~"));
        assert!(draft_after_input(false, b"hola\x1b\r"));
        assert!(draft_after_input(false, b"\x1b\rhola"));
        assert!(!draft_after_input(true, b"hola\r\x1b[A"));

        for seq in [
            &b"\x1b\r"[..],
            b"\x1b[A",
            b"\x1b[<0;10;20M",
            b"\x1b[I",
            b"\x1b[O",
            b"\x7f",
            b"\x08",
            b"",
        ] {
            assert!(!draft_after_input(false, seq));
            assert!(draft_after_input(true, seq));
        }
    }
}
