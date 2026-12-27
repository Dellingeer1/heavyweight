//! Peticiones IPC que atiende la UI (el reactor las recibe por el socket).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use hw_core::ipc::{AgentEntry, PaneEntry, Request, Response};
use hw_core::verify::TreeState;
use hw_core::{PaneId, Proposal, Task, TaskId, TaskStatus};

use crate::actions::viewed_task_tab_block;
use crate::keyboard::PendingInput;
use crate::tab_edit::MAX_TAB_NAME_CHARS;
use crate::task_modal::unix_now;
use crate::verify::wait_for_agent;
use crate::verify_gate::{Gate, HeldKind};
use crate::{App, UpdateStatus, keys, png};

const MAX_SUBAGENTS: usize = 200;

fn update_subagent(subagents: &mut HashSet<String>, id: String, active: bool) -> bool {
    if active {
        subagents.len() < MAX_SUBAGENTS && subagents.insert(id)
    } else {
        subagents.remove(&id)
    }
}

fn proposal_for(
    task: &Task,
    from_refiner: bool,
    busy: bool,
    what: &str,
    how: &str,
    criteria: &[String],
    now: u64,
) -> Result<Proposal, &'static str> {
    if !from_refiner {
        return Err("este pane no es del refinador de la tarea");
    }
    if task.status != TaskStatus::Pending {
        return Err("la tarea ya se lanzó: la propuesta no se guardó");
    }
    if busy {
        return Err("la tarea se está lanzando: la propuesta no se guardó");
    }
    Proposal::new(what, how, criteria, now)
}

fn proposal_notice(title: &str, card_chord: Option<String>) -> String {
    match card_chord {
        Some(chord) => format!("Propuesta lista: {chord} para revisarla"),
        None => format!("Propuesta lista: {title}"),
    }
}

fn ipc_chord(token: &str) -> Option<keys::Chord> {
    let mut chars = token.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_uppercase()
    {
        return Some(keys::Chord {
            mods: keys::MOD_SHIFT,
            key: c.to_ascii_lowercase().to_string(),
        });
    }
    keys::Chord::parse(token)
}

fn held_done_response(
    held: Option<HeldKind>,
    take_review: impl FnOnce() -> Option<String>,
) -> Option<Response> {
    match held? {
        HeldKind::Failure(failure) => Some(Response::error(failure.message)),
        HeldKind::Review => take_review().map(Response::error),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum DoneStep {
    Compare,
    Reply(String),
    Deliver,
}

fn done_step(
    task: &mut hw_core::Task,
    gate: &mut Gate,
    tree: Option<&Result<TreeState, String>>,
) -> DoneStep {
    if gate.holds_review(task.id) {
        let Some(review_head) = task.review.as_ref().and_then(|r| r.head.as_deref()) else {
            return DoneStep::Deliver;
        };
        let Some(tree) = tree else {
            return DoneStep::Compare;
        };
        let tree = match tree {
            Ok(tree) => tree,
            Err(reason) => return DoneStep::Reply(reason.clone()),
        };
        if tree.head.as_deref() != Some(review_head) {
            gate.take_held(task.id);
            task.review_pending = false;
        }
        return DoneStep::Deliver;
    }
    let Some(failure) = gate.pending_failure(task.id, task.ready.is_some()) else {
        return DoneStep::Deliver;
    };
    if failure.head.is_none() {
        return DoneStep::Deliver;
    }
    let Some(tree) = tree else {
        return DoneStep::Compare;
    };
    let tree = match tree {
        Ok(tree) => tree,
        Err(reason) => return DoneStep::Reply(reason.clone()),
    };
    let same_commit = tree.head == failure.head && (task.worktree.is_some() || !tree.dirty);
    if !same_commit && gate.asked_to_repeat(task.id) {
        task.clear_verify_failures();
    }
    match (same_commit, gate.take_failure(task.id)) {
        (true, Some(failure)) => DoneStep::Reply(failure.message),
        _ => DoneStep::Deliver,
    }
}

fn should_verify(
    has_approved: bool,
    projects_error: bool,
    holds_failure: bool,
    running: bool,
) -> bool {
    has_approved || (projects_error && (holds_failure || running))
}

fn apply_task_done(
    task: &mut hw_core::Task,
    summary: Option<&str>,
    verify: bool,
    now: u64,
) -> bool {
    let mut changed = task.set_summary(summary);
    if verify {
        changed |= task.clear_ready();
    } else {
        task.verification = None;
        task.mark_ready(None, now);
        changed = true;
    }
    changed
}

impl App {
    pub(crate) fn ipc(&mut self, client: u64, req: Request) -> Option<Response> {
        match req {
            Request::TaskPr { pane, title, body } => {
                let Some(id) = self.task_of_pane(PaneId(pane)) else {
                    return Some(Response::error("este pane no pertenece a una tarea"));
                };
                self.request_pr(id, title, body, client)
                    .err()
                    .map(Response::error)
            }
            Request::TaskWait { id } => self.task_wait(client, id),
            Request::TaskDone { pane, summary } => {
                let resp = self.task_done(client, PaneId(pane), summary);
                if resp.is_some() {
                    self.check_task_waiters();
                }
                resp
            }
            Request::TaskPropose {
                pane,
                what,
                how,
                criteria,
            } => Some(self.task_propose(PaneId(pane), &what, &how, &criteria)),
            other => Some(self.ipc_now(other)),
        }
    }

    fn ipc_now(&mut self, req: Request) -> Response {
        match req {
            Request::ListAgents => {
                let agents = self
                    .agent_rows()
                    .into_iter()
                    .map(|r| AgentEntry {
                        pane: r.pane.0,
                        agent: r.name,
                        status: r.status,
                        workspace: r.workspace,
                        tab: r.tab + 1,
                        title: r.title,
                        summary: None,
                    })
                    .collect();
                Response::Agents { agents }
            }
            Request::ListPanes => {
                let mut panes = Vec::new();
                let focused = self.session.focused_pane();
                let visible = self.visible_panes();
                for w in &self.session.workspaces {
                    for (task, ti, t) in w.all_tabs_with_context() {
                        let tab_label = Some(self.tab_label_for(t, Some(&w.name)));
                        for p in t.tree.leaves() {
                            let pu = self.panes.get(&p);
                            panes.push(PaneEntry {
                                pane: p.0,
                                workspace: w.name.clone(),
                                task: task.map(|tk| tk.title.clone()),
                                tab: ti + 1,
                                cwd: pu
                                    .and_then(|pu| pu.handle.cwd())
                                    .or_else(|| t.panes.get(&p).map(|m| m.cwd.clone()))
                                    .map(|c| c.display().to_string())
                                    .unwrap_or_default(),
                                title: pu.and_then(|pu| pu.title.clone()).unwrap_or_default(),
                                tab_label: tab_label.clone(),
                                agent: pu.and_then(|pu| pu.agent.as_ref().map(|a| a.kind.clone())),
                                focused: focused == Some(p),
                                visible: visible.iter().any(|(v, _)| *v == p),
                                spawned: pu.is_some(),
                                content: visible.iter().find(|(v, _)| *v == p).map(|(_, r)| {
                                    let c = self.content_rect(*r);
                                    let s = self.scale;
                                    [c.x / s, c.y / s, c.w / s, c.h / s]
                                }),
                            });
                        }
                    }
                }
                Response::Panes { panes }
            }
            Request::SendText { pane, text } => {
                if self.panes.contains_key(&PaneId(pane)) {
                    self.write_input(PaneId(pane), text.into_bytes());
                    Response::ok()
                } else {
                    Response::error("pane inexistente o sin iniciar")
                }
            }
            Request::NewTab { cwd, command } => {
                if let Some(reason) = viewed_task_tab_block(&self.session) {
                    self.toast(reason);
                    return Response::error(reason);
                }
                let cwd = cwd.map(PathBuf::from).unwrap_or_else(|| self.new_cwd());
                let Some(pane) = self.session.add_tab(cwd.clone()) else {
                    return Response::error("sin proyecto");
                };
                let size = self.window_size_for(self.content_rect(self.main_rect()));
                self.spawn_pane(pane, cwd, command, None, size);
                self.after_layout_change();
                Response::Pane {
                    ok: true,
                    pane: pane.0,
                }
            }
            Request::Focus { pane } => {
                if self.session.focus_pane(PaneId(pane)) {
                    self.after_layout_change();
                    Response::ok()
                } else {
                    Response::error("pane inexistente")
                }
            }
            Request::RenameTab { pane, name } => {
                let next = name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(MAX_TAB_NAME_CHARS).collect::<String>());
                let tab = match pane {
                    Some(id) => self
                        .session
                        .locate(PaneId(id))
                        .and_then(|loc| self.session.tab_at_mut(loc)),
                    None => self.session.active_tab_mut(),
                };
                if let Some(tab) = tab {
                    tab.name = next;
                    self.schedule_save();
                    self.needs_redraw = true;
                    Response::ok()
                } else {
                    Response::error("tab inexistente")
                }
            }
            Request::Raise => {
                self.raise_window();
                Response::ok()
            }
            Request::OpenProject { path } => {
                let raw = PathBuf::from(path);
                let canon = std::fs::canonicalize(&raw).unwrap_or(raw);
                if !canon.is_dir() {
                    return Response::error(format!("no es una carpeta: {}", canon.display()));
                }
                self.open_folders(vec![canon]);
                Response::ok()
            }
            Request::Stats { reset } => Response::Stats {
                ok: true,
                stats: self.stats_json(reset),
            },
            Request::Snapshot { path } => {
                let scene = self.build_scene();
                let bg = self.theme.window_bg;
                let Some(r) = &mut self.renderer else {
                    return Response::error("sin renderer");
                };
                match r.snapshot(&scene, [bg.r, bg.g, bg.b, 1.0]) {
                    Some((w, h, px)) => match std::fs::write(&path, png::encode(w, h, &px)) {
                        Ok(()) => Response::ok(),
                        Err(e) => Response::error(e.to_string()),
                    },
                    None => Response::error("snapshot falló"),
                }
            }
            Request::Key { keys } => {
                // Se enruta como el teclado: al campo de texto si hay uno
                // abierto, si no al keymap; nunca llega al pane.
                for k in keys.split_whitespace() {
                    if let Some(c) = ipc_chord(k) {
                        self.pending_input.push(PendingInput::Chord(c));
                    }
                }
                Response::ok()
            }
            Request::Type { text } => {
                // Solo para un campo de texto abierto; si no hay, no hace nada.
                if !text.is_empty() {
                    self.pending_input.push(PendingInput::Text(text));
                }
                Response::ok()
            }
            Request::Mouse { x, y, cmd_held } => {
                self.mouse = (x * self.scale, y * self.scale);
                self.link_hover_with(cmd_held);
                self.needs_redraw = true;
                Response::ok()
            }
            Request::UpdateStatus {
                state,
                current,
                latest,
                notes_url,
                message,
            } => {
                self.handle_update_status(UpdateStatus {
                    state,
                    current,
                    latest,
                    notes_url,
                    message,
                });
                Response::ok()
            }
            Request::TaskNew {
                pane,
                title,
                description,
                launch,
                worktree,
                link,
                profile,
                kind,
            } => self.task_new(
                PaneId(pane),
                title,
                description,
                launch,
                worktree,
                link,
                profile,
                kind,
            ),
            Request::TaskList { pane, all } => self.task_list_entries(pane.map(PaneId), all),
            Request::TaskShow { id } => self.task_show(id),
            Request::Subagent { pane, id, active } => {
                if let Some(agent) = self
                    .panes
                    .get_mut(&PaneId(pane))
                    .and_then(|pu| pu.agent.as_mut())
                    && update_subagent(&mut agent.subagents, id, active)
                {
                    self.needs_redraw = true;
                }
                Response::ok()
            }
            _ => Response::error("no soportado"),
        }
    }

    fn deliver_task(&mut self, task_id: TaskId, summary: Option<&str>) -> Option<Response> {
        self.verify_gate.take_last(task_id);
        if self.projects.error().is_some() {
            self.check_projects_changed();
        }
        let has_approved = self
            .task_project_root(task_id)
            .and_then(|root| self.projects.commands(&root))
            .is_some_and(|cmds| !cmds.is_empty());
        let verify = should_verify(
            has_approved,
            self.projects.error().is_some(),
            self.verify_gate.holds_failure(task_id),
            self.verify.runs.is_active(task_id) && !self.verify.is_manual(task_id),
        );
        let Some(task) = self.session.task_mut(task_id) else {
            return Some(Response::error("la tarea no está en curso"));
        };
        if task.is_closed() || !task.is_launched() {
            return Some(Response::error("la tarea no está en curso"));
        }
        if apply_task_done(task, summary, verify, unix_now()) {
            self.schedule_save();
            self.needs_redraw = true;
        }
        if !verify {
            if let Some(aviso) = self.projects.error_notice() {
                self.toast(format!("La tarea llegó sin verificar. {aviso}"));
            }
            return Some(Response::ok());
        }
        let held = self.verify_gate.take_held(task_id);
        let held_review = matches!(held, Some(HeldKind::Review));
        if let Some(resp) = held_done_response(held, || {
            self.take_review_comments(task_id).map(|(_, msg)| msg)
        }) {
            self.needs_redraw = true;
            return Some(resp);
        }
        if held_review
            && let Some(task) = self.session.task_mut(task_id)
            && task.review_pending
        {
            task.review_pending = false;
            self.schedule_save();
            self.needs_redraw = true;
        }
        if let Err(err) = self.start_verification(task_id) {
            return Some(Response::error(err));
        }
        None
    }

    fn task_done(
        &mut self,
        client: u64,
        pane: PaneId,
        summary: Option<String>,
    ) -> Option<Response> {
        let Some(task_id) = self.task_of_pane(pane) else {
            return Some(Response::error("este pane no pertenece a una tarea"));
        };
        let Some(task) = self.session.task(task_id) else {
            return Some(Response::error("la tarea no está en curso"));
        };
        if task.is_closed() || !task.is_launched() {
            return Some(Response::error("la tarea no está en curso"));
        }
        if self.projects.error().is_some() {
            self.check_projects_changed();
        }
        let has_approved = self
            .task_project_root(task_id)
            .and_then(|root| self.projects.commands(&root))
            .is_some_and(|cmds| !cmds.is_empty());
        let needs_compare = (has_approved || self.projects.error().is_some())
            && self.session.task_mut(task_id).is_some_and(|task| {
                done_step(task, &mut self.verify_gate, None) == DoneStep::Compare
            });
        if needs_compare {
            if let Some(task) = self.session.task_mut(task_id)
                && task.set_summary(summary.as_deref())
            {
                self.schedule_save();
            }
            if let Err(reason) = self.compare_failure(task_id) {
                return Some(Response::error(reason));
            }
            self.verify_gate.wait(client, task_id, Instant::now());
            return None;
        }
        let resp = self.deliver_task(task_id, summary.as_deref());
        if resp.is_none() {
            wait_for_agent(
                &mut self.verify,
                &mut self.verify_gate,
                client,
                task_id,
                Instant::now(),
            );
        }
        resp
    }

    pub(crate) fn failure_compared(&mut self, task_id: TaskId, tree: Result<TreeState, String>) {
        if !self.verify_gate.has_waiters(task_id) {
            self.verify_gate.take_clients(task_id);
            return;
        }
        let resp = match self
            .session
            .task_mut(task_id)
            .filter(|t| !t.is_closed() && t.is_launched())
        {
            None => Some(Response::error("la tarea no está en curso")),
            Some(task) => match done_step(task, &mut self.verify_gate, Some(&tree)) {
                DoneStep::Reply(message) => Some(Response::error(message)),
                DoneStep::Deliver | DoneStep::Compare => {
                    self.schedule_save();
                    let resp = self.deliver_task(task_id, None);
                    if resp.is_none() {
                        self.verify.claim(task_id);
                    }
                    resp
                }
            },
        };
        if let Some(resp) = resp {
            for client in self.verify_gate.take_clients(task_id).clients {
                self.reactor.ipc_reply(client, resp.clone());
            }
        }
        self.check_task_waiters();
        self.needs_redraw = true;
    }

    fn task_propose(
        &mut self,
        pane: PaneId,
        what: &str,
        how: &str,
        criteria: &[String],
    ) -> Response {
        let from_refiner = self.session.refine_task_of_pane(pane).is_some();
        let id = self.task_of_pane(pane);
        let busy = id.is_some_and(|id| self.task_busy(id));
        let viewing_terminal = id.is_some()
            && self.viewed_task() == id
            && self.session.review.is_none()
            && self.empty_task_view().is_none();
        let card_chord = viewing_terminal
            .then(|| self.keymap.chord_for(keys::Action::TaskCard))
            .flatten()
            .map(keys::Chord::to_symbols);
        let Some(task) = id.and_then(|id| self.session.task_mut(id)) else {
            return Response::error("este pane no pertenece a una tarea");
        };
        match proposal_for(task, from_refiner, busy, what, how, criteria, unix_now()) {
            Ok(proposal) => task.proposal = Some(proposal),
            Err(reason) => return Response::error(reason),
        }
        let notice = proposal_notice(&task.title, card_chord);
        self.schedule_save();
        self.needs_redraw = true;
        self.toast(notice);
        Response::ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{Chord, MOD_CMD, MOD_SHIFT, chord_text};
    use crate::verify_gate::Failure;

    #[test]
    fn acordes_del_ipc_para_el_modo_navegacion() {
        let c = |t: &str| ipc_chord(t).unwrap();
        assert_eq!(
            c("cmd+j"),
            Chord {
                mods: MOD_CMD,
                key: "j".into()
            }
        );
        assert_eq!(chord_text(&c("G")).as_deref(), Some("G"));
        assert_eq!(chord_text(&c("shift+l")).as_deref(), Some("L"));
        assert_eq!(chord_text(&c("?")).as_deref(), Some("?"));
        assert_eq!(chord_text(&c("shift+/")).as_deref(), Some("?"));
        assert_eq!(c("?").mods, MOD_SHIFT);
        assert_eq!(chord_text(&c("j")).as_deref(), Some("j"));
        assert_eq!(chord_text(&c("esc")), None);
        assert_eq!(chord_text(&c("1")).as_deref(), Some("1"));
    }

    #[test]
    fn subagentes_insertan_quitan_y_respetan_limite() {
        let mut set = HashSet::new();
        assert!(update_subagent(&mut set, "a1".into(), true));
        assert!(!update_subagent(&mut set, "a1".into(), true));
        assert_eq!(set.len(), 1);
        assert!(update_subagent(&mut set, "a1".into(), false));
        assert!(!update_subagent(&mut set, "a1".into(), false));
        assert!(set.is_empty());

        for i in 0..MAX_SUBAGENTS {
            assert!(update_subagent(&mut set, format!("id-{i}"), true));
        }
        assert_eq!(set.len(), MAX_SUBAGENTS);
        assert!(!update_subagent(&mut set, "extra".into(), true));
        assert_eq!(set.len(), MAX_SUBAGENTS);
        assert!(update_subagent(&mut set, "id-0".into(), false));
        assert!(update_subagent(&mut set, "extra".into(), true));
        assert_eq!(set.len(), MAX_SUBAGENTS);
    }

    #[test]
    fn el_aviso_de_propuesta_dice_como_revisarla_si_se_ve_la_terminal() {
        assert_eq!(
            proposal_notice("Arreglar X", Some("⌘I".into())),
            "Propuesta lista: ⌘I para revisarla"
        );
        assert_eq!(
            proposal_notice("Arreglar X", None),
            "Propuesta lista: Arreglar X"
        );
    }

    #[test]
    fn la_propuesta_solo_se_acepta_del_refinador_de_una_tarea_pendiente() {
        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 1);
        task.proposal = Some(Proposal::new("anterior", "", &[], 1).unwrap());
        let criteria = ["pasa los tests".to_string()];

        let proposal =
            proposal_for(&task, true, false, " Agregar X ", "en a.rs", &criteria, 9).unwrap();
        assert_eq!(
            proposal,
            Proposal {
                what: "Agregar X".into(),
                how: "en a.rs".into(),
                criteria: criteria.to_vec(),
                created: 9,
            }
        );

        assert_eq!(
            proposal_for(&task, false, false, "Agregar X", "", &[], 9),
            Err("este pane no es del refinador de la tarea")
        );
        assert_eq!(
            proposal_for(&task, true, false, "  ", "", &[], 9),
            Err("falta qué hacer")
        );
        assert_eq!(
            proposal_for(&task, true, true, "Agregar X", "", &[], 9),
            Err("la tarea se está lanzando: la propuesta no se guardó")
        );
        let too_long = "á".repeat(hw_core::MAX_DESCRIPTION_CHARS + 1);
        assert_eq!(
            proposal_for(&task, true, false, &too_long, "", &[], 9),
            Err("la propuesta es demasiado larga (máximo 20000 caracteres)")
        );
        for status in [TaskStatus::Active, TaskStatus::WithPr, TaskStatus::Closed] {
            task.status = status;
            assert_eq!(
                proposal_for(&task, true, false, "Agregar X", "", &[], 9),
                Err("la tarea ya se lanzó: la propuesta no se guardó")
            );
        }
    }

    #[test]
    fn held_done_response_cubre_sin_retenido_fallo_y_revision() {
        let mut called = false;
        assert_eq!(
            held_done_response(None, || {
                called = true;
                Some("comentarios".into())
            }),
            None
        );
        assert!(!called);

        assert_eq!(
            held_done_response(
                Some(HeldKind::Failure(Failure {
                    message: "fallo".into(),
                    head: Some("abc".into()),
                })),
                || {
                    called = true;
                    Some("comentarios".into())
                }
            ),
            Some(Response::error("fallo"))
        );
        assert!(!called);

        assert_eq!(
            held_done_response(Some(HeldKind::Review), || {
                called = true;
                Some("comentarios".into())
            }),
            Some(Response::error("comentarios"))
        );
        assert!(called);

        let mut called_empty = false;
        assert_eq!(
            held_done_response(Some(HeldKind::Review), || {
                called_empty = true;
                None
            }),
            None
        );
        assert!(called_empty);
    }

    #[test]
    fn apply_task_done_quita_ready_con_comandos_aprobados_y_marca_sin_ellos() {
        use hw_core::verify::{Verification, VerifyOutcome};

        let ver = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc1234".into()),
            finished: 50,
            steps: Vec::new(),
        };

        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.verification = Some(ver.clone());

        assert!(!apply_task_done(&mut task, None, true, 100));
        assert_eq!(task.ready, None);
        assert_eq!(task.verification, Some(ver.clone()));

        assert!(apply_task_done(&mut task, Some("resumen 1"), true, 101));
        assert_eq!(task.summary.as_deref(), Some("resumen 1"));
        assert_eq!(task.ready, None);

        task.mark_ready(None, 102);
        assert!(apply_task_done(&mut task, None, true, 103));
        assert_eq!(task.ready, None);
        assert_eq!(task.summary.as_deref(), Some("resumen 1"));
        assert_eq!(task.verification, Some(ver));

        assert!(apply_task_done(&mut task, Some("resumen 2"), false, 104));
        assert_eq!(task.ready, Some(104));
        assert_eq!(task.summary.as_deref(), Some("resumen 2"));
        assert_eq!(task.verification, None);
    }

    #[test]
    fn should_verify_respeta_lo_pendiente_si_projects_toml_se_rompe_a_mitad() {
        for holds_failure in [false, true] {
            for running in [false, true] {
                assert!(should_verify(true, false, holds_failure, running));
                assert!(!should_verify(false, false, holds_failure, running));
                assert_eq!(
                    should_verify(false, true, holds_failure, running),
                    holds_failure || running
                );
            }
        }
    }

    fn test_failure(message: &str, head: Option<&str>) -> Failure {
        Failure {
            message: message.into(),
            head: head.map(str::to_string),
        }
    }

    fn test_tree(head: Option<&str>, dirty: bool) -> Result<TreeState, String> {
        Ok(TreeState {
            head: head.map(str::to_string),
            dirty,
            edited: dirty,
        })
    }

    #[test]
    fn done_step_mismo_commit_entrega_una_sola_vez_sin_tocar_la_tarea() {
        use hw_core::verify::{Verification, VerifyOutcome};

        let ver = Verification {
            outcome: VerifyOutcome::Failed,
            head: Some("abc1234".into()),
            finished: 50,
            steps: Vec::new(),
        };

        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.verify_failures = 3;
        task.verification = Some(ver.clone());
        task.mark_ready(None, 100);
        let mut gate = Gate::default();
        gate.keep_last(task.id, test_failure("ultimo fallo", Some("abc1234")));

        let same = test_tree(Some("abc1234"), false);
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Reply("ultimo fallo".into())
        );
        assert_eq!(task.ready, Some(100));
        assert_eq!(task.verify_failures, 3);
        assert_eq!(task.verification, Some(ver));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Deliver
        );

        gate.hold(task.id, test_failure("fallo retenido", Some("abc1234")));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Reply("fallo retenido".into())
        );
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Deliver
        );
    }

    #[test]
    fn done_step_otro_commit_entrega_normal_y_descarta_last_y_retenido() {
        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.mark_ready(None, 100);
        let mut gate = Gate::default();
        let other = test_tree(Some("def5678"), false);
        let unborn = test_tree(None, false);

        gate.keep_last(task.id, test_failure("ultimo fallo", Some("abc1234")));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&other)),
            DoneStep::Deliver
        );
        assert_eq!(gate.take_last(task.id), None);

        gate.hold(task.id, test_failure("fallo retenido", Some("abc1234")));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&other)),
            DoneStep::Deliver
        );
        assert!(!gate.holds(task.id));

        gate.hold(task.id, test_failure("fallo retenido", Some("abc1234")));
        gate.keep_last(task.id, test_failure("ultimo fallo", Some("abc1234")));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&unborn)),
            DoneStep::Deliver
        );
        assert!(!gate.holds(task.id));
        assert_eq!(gate.take_last(task.id), None);
    }

    #[test]
    fn done_step_reinicia_los_intentos_solo_si_la_app_pidio_repetir_y_cambio_el_commit() {
        let same = test_tree(Some("abc1234"), false);
        let other = test_tree(Some("def5678"), false);
        for (asked, tree, step, failures) in [
            (true, &same, DoneStep::Reply("fallo".into()), 2),
            (true, &other, DoneStep::Deliver, 0),
            (false, &same, DoneStep::Reply("fallo".into()), 2),
            (false, &other, DoneStep::Deliver, 2),
        ] {
            let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
            task.verify_failures = 2;
            let mut gate = Gate::default();
            gate.hold(task.id, test_failure("fallo", Some("abc1234")));
            if asked {
                assert!(gate.ask_to_repeat(task.id));
            }
            assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Compare);
            assert_eq!(task.verify_failures, 2);
            assert_eq!(done_step(&mut task, &mut gate, Some(tree)), step);
            assert_eq!(task.verify_failures, failures);
            assert!(!gate.holds(task.id));
        }
    }

    #[test]
    fn done_step_sin_arbol_o_con_arbol_ilegible_conserva_el_fallo() {
        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.mark_ready(None, 100);
        let mut gate = Gate::default();
        let last = test_failure("ultimo fallo", Some("abc1234"));
        let held = test_failure("fallo retenido", Some("abc1234"));
        let unreadable: Result<TreeState, String> = Err("sin git".into());

        gate.keep_last(task.id, last.clone());
        assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Compare);
        assert_eq!(gate.pending_failure(task.id, true), Some(&last));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&unreadable)),
            DoneStep::Reply("sin git".into())
        );
        assert_eq!(gate.pending_failure(task.id, true), Some(&last));

        gate.hold(task.id, held.clone());
        assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Compare);
        assert_eq!(gate.pending_failure(task.id, true), Some(&held));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&unreadable)),
            DoneStep::Reply("sin git".into())
        );
        assert_eq!(gate.pending_failure(task.id, true), Some(&held));
    }

    #[test]
    fn done_step_ignora_last_sin_ready_y_fallo_sin_head_sin_sacarlo() {
        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        let mut gate = Gate::default();
        let same = test_tree(Some("abc1234"), false);

        gate.keep_last(task.id, test_failure("fallo vencido", Some("abc1234")));
        assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Deliver);
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Deliver
        );

        task.mark_ready(None, 100);
        let sin_head = test_failure("sin commit", None);
        gate.keep_last(task.id, sin_head.clone());
        assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Deliver);
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Deliver
        );
        assert_eq!(gate.pending_failure(task.id, true), Some(&sin_head));

        gate.hold(task.id, sin_head.clone());
        assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Deliver);
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Deliver
        );
        assert_eq!(
            gate.take_held(task.id),
            Some(HeldKind::Failure(sin_head.clone()))
        );
        assert_eq!(gate.take_last(task.id), Some(sin_head));
    }

    #[test]
    fn done_step_arbol_sucio_depende_de_si_la_tarea_tiene_worktree_propio() {
        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.mark_ready(None, 100);
        let mut gate = Gate::default();
        let dirty_same = test_tree(Some("abc1234"), true);

        gate.keep_last(task.id, test_failure("ultimo fallo", Some("abc1234")));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&dirty_same)),
            DoneStep::Deliver
        );
        assert_eq!(gate.take_last(task.id), None);

        task.worktree = Some(PathBuf::from("/tmp/wt"));
        gate.keep_last(task.id, test_failure("ultimo fallo", Some("abc1234")));
        assert_eq!(
            done_step(&mut task, &mut gate, Some(&dirty_same)),
            DoneStep::Reply("ultimo fallo".into())
        );
        assert_eq!(gate.take_last(task.id), None);
    }

    fn test_review(head: Option<&str>) -> hw_core::AgentReview {
        hw_core::AgentReview {
            outcome: hw_core::ReviewOutcome::Reviewed,
            head: head.map(str::to_string),
            finished: 50,
            reviewer: "revisor".into(),
            reason: String::new(),
            important: 1,
            minor: 0,
            criteria: Vec::new(),
        }
    }

    #[test]
    fn done_step_con_revision_retenida_sin_head_entrega_sin_sacarla() {
        let same = test_tree(Some("abc1234"), false);
        for review in [None, Some(test_review(None))] {
            let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
            task.review = review;
            task.review_pending = true;
            let mut gate = Gate::default();
            gate.hold_review(task.id);

            assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Deliver);
            assert!(gate.holds_review(task.id));
            assert!(task.review_pending);
            assert!(!task.review_used);

            assert_eq!(
                done_step(&mut task, &mut gate, Some(&same)),
                DoneStep::Deliver
            );
            assert!(gate.holds_review(task.id));
            assert!(task.review_pending);
            assert!(!task.review_used);
        }
    }

    #[test]
    fn done_step_con_revision_retenida_sin_arbol_o_ilegible_la_conserva() {
        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.review = Some(test_review(Some("abc1234")));
        task.review_pending = true;
        let mut gate = Gate::default();
        gate.hold_review(task.id);
        let unreadable: Result<TreeState, String> = Err("sin git".into());

        assert_eq!(done_step(&mut task, &mut gate, None), DoneStep::Compare);
        assert!(gate.holds_review(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);

        assert_eq!(
            done_step(&mut task, &mut gate, Some(&unreadable)),
            DoneStep::Reply("sin git".into())
        );
        assert!(gate.holds_review(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);
    }

    #[test]
    fn done_step_con_revision_retenida_y_mismo_head_entrega_sin_sacarla() {
        let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.review = Some(test_review(Some("abc1234")));
        task.review_pending = true;
        let mut gate = Gate::default();
        gate.hold_review(task.id);
        let same = test_tree(Some("abc1234"), false);

        assert_eq!(
            done_step(&mut task, &mut gate, Some(&same)),
            DoneStep::Deliver
        );
        assert!(gate.holds_review(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);
    }

    #[test]
    fn done_step_con_revision_retenida_y_otro_head_la_descarta_para_revisar_de_nuevo() {
        for tree in [test_tree(Some("def5678"), false), test_tree(None, false)] {
            let mut task = hw_core::Task::new(TaskId(1), "T".into(), String::new(), 1);
            task.review = Some(test_review(Some("abc1234")));
            task.review_pending = true;
            let mut gate = Gate::default();
            gate.hold_review(task.id);

            assert_eq!(
                done_step(&mut task, &mut gate, Some(&tree)),
                DoneStep::Deliver
            );
            assert!(!gate.holds_review(task.id));
            assert!(!task.review_pending);
            assert!(!task.review_used);
        }
    }
}
