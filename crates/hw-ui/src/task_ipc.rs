use hw_core::config::Config;
use hw_core::ipc::{Response, TaskEntry};
use hw_core::task::{MAX_DESCRIPTION_CHARS, agent_task_count, valid_link};
use hw_core::{AgentStatus, PaneId, Task, TaskId, TaskKind, TaskOutcome, TaskStatus, Workspace};

use crate::App;
use crate::task_modal::{MAX_TASK_TITLE_CHARS, unix_now};

const MAX_TASK_WAITERS: usize = 32;

pub(crate) struct TaskWaiter {
    client: u64,
    id: TaskId,
    seen_agent: bool,
}

pub(crate) fn task_state(
    task: &Task,
    live: Option<AgentStatus>,
    launching: bool,
    closing: bool,
) -> &'static str {
    if task.is_closed() {
        return if task.outcome == Some(TaskOutcome::Discarded) {
            "descartada"
        } else {
            "terminada"
        };
    }
    if launching {
        return "preparando";
    }
    if closing {
        return "terminando";
    }
    if live == Some(AgentStatus::Blocked) {
        return "necesita input";
    }
    if live == Some(AgentStatus::Working) {
        return "trabajando";
    }
    if task.review_pending {
        return "en revisión";
    }
    if task.ready.is_some() {
        return "para revisar";
    }
    if task.status == TaskStatus::Pending {
        return "pendiente";
    }
    match live {
        Some(AgentStatus::Idle | AgentStatus::DoneUnseen) => "en reposo",
        None => match task.status {
            TaskStatus::WithPr => "con PR",
            TaskStatus::Active => "sin agente",
            TaskStatus::Pending | TaskStatus::Closed => unreachable!(),
        },
        Some(AgentStatus::Blocked | AgentStatus::Working) => unreachable!(),
    }
}

fn validate_profile(cfg: &Config, raw: Option<String>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let name = raw.trim();
    if cfg.profile(name).is_some() {
        Ok(Some(name.to_string()))
    } else {
        let available = cfg.profile_names().join(", ");
        Err(format!("no existe el perfil «{name}»; hay: {available}"))
    }
}

fn launch_limit_error(open: usize, max: Option<usize>) -> Option<String> {
    let max = max?;
    (open >= max).then(|| {
        format!(
            "ya hay {open} tareas abiertas lanzadas por agentes (máximo {max}): espera a que la persona las revise"
        )
    })
}

fn open_agent_tasks<'a>(
    tasks: impl IntoIterator<Item = &'a Task>,
    is_launching: impl Fn(TaskId) -> bool,
) -> usize {
    let mut preparing = 0;
    let launched = agent_task_count(tasks.into_iter().inspect(|t| {
        if t.by_agent && !t.is_launched() && !t.is_closed() && is_launching(t.id) {
            preparing += 1;
        }
    }));
    launched + preparing
}

fn is_wait_verifying(
    running: bool,
    holding: bool,
    reviewing: bool,
    written: bool,
    agent_alive: bool,
) -> bool {
    running || holding || reviewing || (written && agent_alive)
}

fn wait_settled(
    task: &Task,
    live: Option<AgentStatus>,
    busy: bool,
    verifying: bool,
    worked: bool,
    seen_agent: bool,
) -> bool {
    match live {
        _ if task.is_closed() => true,
        _ if busy => false,
        Some(AgentStatus::Blocked) => true,
        _ if verifying => false,
        Some(AgentStatus::Working) => false,
        _ if task.ready.is_some() => true,
        Some(AgentStatus::Idle | AgentStatus::DoneUnseen) => worked,
        None => seen_agent || task.status == TaskStatus::Pending,
    }
}

impl App {
    fn entry_for(&self, project: &str, task: &Task) -> TaskEntry {
        let live = self.main_agent_status(task);
        let closing = self.is_closing(task.id) || self.merge_ops.is_merging(task.id);
        TaskEntry {
            id: task.id.0,
            project: project.to_string(),
            title: task.title.clone(),
            state: task_state(task, live, self.is_launching(task.id), closing).to_string(),
            description: task.description.clone(),
            branch: task.branch.clone(),
            worktree: task.worktree.as_ref().map(|p| p.display().to_string()),
            pr: task.pr.as_ref().map(|p| p.number),
            pr_url: task.pr.as_ref().map(|p| p.url.clone()),
            summary: task.summary.clone(),
            link: task.link.clone(),
            by_agent: task.by_agent,
            profile: task.profile.clone(),
            kind: task.kind,
        }
    }

    fn task_entry(&self, id: TaskId) -> Option<TaskEntry> {
        self.session.workspaces.iter().find_map(|ws| {
            ws.tasks
                .iter()
                .find(|t| t.id == id)
                .map(|task| self.entry_for(&ws.name, task))
        })
    }

    fn main_agent_worked(&self, task: &Task) -> bool {
        task.tabs
            .iter()
            .find(|t| Some(t.id) == task.main_tab)
            .is_some_and(|tab| {
                tab.tree.leaves().into_iter().any(|p| {
                    self.panes
                        .get(&p)
                        .and_then(|pu| pu.agent.as_ref())
                        .is_some_and(|a| a.worked)
                })
            })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn task_new(
        &mut self,
        pane: PaneId,
        title: String,
        description: String,
        launch: bool,
        worktree: Option<bool>,
        link: Option<String>,
        profile: Option<String>,
        kind: Option<TaskKind>,
    ) -> Response {
        let Some(loc) = self.session.locate(pane) else {
            return Response::error("pane inexistente");
        };
        let workspace_id = self.session.workspaces[loc.workspace].id;

        let title: String = title
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(MAX_TASK_TITLE_CHARS)
            .collect();
        if title.is_empty() {
            return Response::error("la tarea necesita un título");
        }

        let description = description.trim();
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            return Response::error("la descripción es demasiado larga (máximo 20000 caracteres)");
        }
        let description = description.to_string();

        let link = match link {
            Some(raw) => match valid_link(&raw) {
                Some(valid) => Some(valid),
                None => return Response::error("el enlace debe empezar con http:// o https://"),
            },
            None => None,
        };

        let profile = match validate_profile(&self.config, profile) {
            Ok(profile) => profile,
            Err(msg) => return Response::error(msg),
        };

        if launch {
            let open = open_agent_tasks(
                self.session.workspaces.iter().flat_map(|w| w.tasks.iter()),
                |id| self.is_launching(id),
            );
            if let Some(msg) = launch_limit_error(open, self.config.tasks.max_agent_tasks) {
                return Response::error(msg);
            }
        }

        let Some(id) =
            self.session
                .add_task_to(workspace_id, title.clone(), description, unix_now())
        else {
            return Response::error("pane inexistente");
        };
        if let Some(task) = self.session.task_mut(id) {
            task.by_agent = true;
            task.link = link;
            task.profile = profile;
            task.kind = Some(kind.unwrap_or(TaskKind::Idea));
            task.use_worktree = worktree.unwrap_or(self.config.tasks.worktree);
        }

        if launch && !self.launch_task(id, true) {
            self.schedule_save();
            self.needs_redraw = true;
            return Response::error("la tarea se creó, pero no se pudo lanzar");
        }

        self.schedule_save();
        self.needs_redraw = true;
        self.toast(format!("Un agente creó la tarea: {title}"));
        self.task_show(id.0)
    }

    pub(crate) fn task_list_entries(&self, pane: Option<PaneId>, all: bool) -> Response {
        let workspaces: &[Workspace] = if all {
            &self.session.workspaces
        } else if let Some(pane) = pane {
            let Some(loc) = self.session.locate(pane) else {
                return Response::error("pane inexistente");
            };
            &self.session.workspaces[loc.workspace..=loc.workspace]
        } else {
            &self.session.workspaces
        };
        let mut tasks = Vec::new();
        for ws in workspaces {
            for task in &ws.tasks {
                if task.is_closed() {
                    continue;
                }
                let mut entry = self.entry_for(&ws.name, task);
                entry.description.clear();
                tasks.push(entry);
            }
        }
        Response::Tasks { ok: true, tasks }
    }

    pub(crate) fn task_show(&self, id: u64) -> Response {
        match self.task_entry(TaskId(id)) {
            Some(task) => Response::Task {
                ok: true,
                task: Box::new(task),
            },
            None => Response::error(format!("no existe la tarea {id}")),
        }
    }

    fn wait_busy(&self, id: TaskId) -> bool {
        self.is_launching(id) || self.is_closing(id) || self.merge_ops.is_merging(id)
    }

    fn wait_verifying(&self, id: TaskId, live: Option<AgentStatus>) -> bool {
        is_wait_verifying(
            self.verify.runs.is_active(id),
            self.verify_gate.blocks_wait(id, self.task_agent_pane(id)),
            self.reviewer.is_active(id),
            self.verify_gate.is_written(id),
            live.is_some(),
        )
    }

    fn wait_worked(&self, task: &Task) -> bool {
        self.main_agent_worked(task)
            || self
                .verify_gate
                .failure_stuck(task.id, self.task_agent_pane(task.id))
    }

    pub(crate) fn task_wait(&mut self, client: u64, id: u64) -> Option<Response> {
        let task_id = TaskId(id);
        let Some(task) = self.session.task(task_id) else {
            return Some(Response::error(format!("no existe la tarea {id}")));
        };
        let live = self.main_agent_status(task);
        let busy = self.wait_busy(task_id);
        let verifying = self.wait_verifying(task_id, live);
        let worked = self.wait_worked(task);
        let seen_agent = live.is_some();
        if wait_settled(task, live, busy, verifying, worked, seen_agent) {
            return Some(self.task_show(id));
        }
        if self.task_waiters.len() >= MAX_TASK_WAITERS {
            return Some(Response::error("demasiadas esperas a la vez"));
        }
        self.task_waiters.push(TaskWaiter {
            client,
            id: task_id,
            seen_agent,
        });
        None
    }

    pub(crate) fn check_task_waiters(&mut self) {
        if self.task_waiters.is_empty() {
            return;
        }
        let mut pending = Vec::new();
        let mut replies = Vec::new();
        for mut waiter in std::mem::take(&mut self.task_waiters) {
            let Some(task) = self.session.task(waiter.id) else {
                replies.push((waiter.client, Response::error("la tarea ya no existe")));
                continue;
            };
            let live = self.main_agent_status(task);
            if live.is_some() {
                waiter.seen_agent = true;
            }
            let busy = self.wait_busy(waiter.id);
            let verifying = self.wait_verifying(waiter.id, live);
            let worked = self.wait_worked(task);
            if wait_settled(task, live, busy, verifying, worked, waiter.seen_agent) {
                replies.push((waiter.client, self.task_show(waiter.id.0)));
            } else {
                pending.push(waiter);
            }
        }
        self.task_waiters = pending;
        for (client, resp) in replies {
            self.reactor.ipc_reply(client, resp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tarea(status: TaskStatus) -> Task {
        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 10);
        task.status = status;
        task
    }

    #[test]
    fn task_state_cubre_todos_los_casos() {
        let mut descartada = tarea(TaskStatus::Closed);
        descartada.outcome = Some(TaskOutcome::Discarded);
        assert_eq!(
            task_state(&descartada, Some(AgentStatus::Working), true, true),
            "descartada"
        );

        let mut terminada = tarea(TaskStatus::Closed);
        terminada.outcome = Some(TaskOutcome::Done);
        assert_eq!(task_state(&terminada, None, false, true), "terminada");
        assert_eq!(
            task_state(&tarea(TaskStatus::Closed), None, false, false),
            "terminada"
        );

        let activa = tarea(TaskStatus::Active);
        assert_eq!(
            task_state(&activa, Some(AgentStatus::Blocked), true, true),
            "preparando"
        );
        assert_eq!(
            task_state(&activa, Some(AgentStatus::Blocked), false, true),
            "terminando"
        );
        assert_eq!(task_state(&activa, None, false, true), "terminando");
        assert_eq!(
            task_state(&activa, Some(AgentStatus::Blocked), false, false),
            "necesita input"
        );
        assert_eq!(
            task_state(&activa, Some(AgentStatus::Working), false, false),
            "trabajando"
        );

        let mut en_revision = tarea(TaskStatus::Active);
        en_revision.review_pending = true;
        en_revision.ready = Some(100);
        assert_eq!(
            task_state(&en_revision, Some(AgentStatus::Blocked), false, false),
            "necesita input"
        );
        assert_eq!(
            task_state(&en_revision, Some(AgentStatus::Working), false, false),
            "trabajando"
        );
        assert_eq!(
            task_state(&en_revision, Some(AgentStatus::Idle), false, false),
            "en revisión"
        );
        assert_eq!(
            task_state(&en_revision, Some(AgentStatus::DoneUnseen), false, false),
            "en revisión"
        );
        assert_eq!(task_state(&en_revision, None, false, false), "en revisión");

        let mut lista = tarea(TaskStatus::Active);
        lista.ready = Some(100);
        assert_eq!(
            task_state(&lista, Some(AgentStatus::Blocked), false, false),
            "necesita input"
        );
        assert_eq!(
            task_state(&lista, Some(AgentStatus::Working), false, false),
            "trabajando"
        );
        assert_eq!(
            task_state(&lista, Some(AgentStatus::Idle), false, false),
            "para revisar"
        );
        assert_eq!(task_state(&lista, None, false, false), "para revisar");

        let pendiente = tarea(TaskStatus::Pending);
        assert_eq!(task_state(&pendiente, None, false, false), "pendiente");
        assert_eq!(
            task_state(&pendiente, Some(AgentStatus::Idle), false, false),
            "pendiente"
        );

        assert_eq!(
            task_state(&activa, Some(AgentStatus::Idle), false, false),
            "en reposo"
        );
        assert_eq!(
            task_state(&activa, Some(AgentStatus::DoneUnseen), false, false),
            "en reposo"
        );

        let con_pr = tarea(TaskStatus::WithPr);
        assert_eq!(task_state(&con_pr, None, false, false), "con PR");
        assert_eq!(task_state(&activa, None, false, false), "sin agente");
    }

    #[test]
    fn is_wait_verifying_tabla_completa() {
        assert!(!is_wait_verifying(false, false, false, false, false));
        assert!(!is_wait_verifying(false, false, false, false, true));
        assert!(!is_wait_verifying(false, false, false, true, false));
        assert!(is_wait_verifying(false, false, false, true, true));

        for running in [false, true] {
            for holding in [false, true] {
                for reviewing in [false, true] {
                    for written in [false, true] {
                        for agent_alive in [false, true] {
                            let expected =
                                running || holding || reviewing || (written && agent_alive);
                            assert_eq!(
                                is_wait_verifying(
                                    running,
                                    holding,
                                    reviewing,
                                    written,
                                    agent_alive
                                ),
                                expected,
                                "running={running} holding={holding} reviewing={reviewing} written={written} agent_alive={agent_alive}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wait_settled_cubre_todos_los_casos() {
        let cerrada = tarea(TaskStatus::Closed);
        assert!(wait_settled(
            &cerrada,
            Some(AgentStatus::Working),
            true,
            false,
            false,
            false
        ));
        assert!(wait_settled(&cerrada, None, true, false, false, true));

        let activa = tarea(TaskStatus::Active);
        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::Blocked),
            true,
            false,
            true,
            true
        ));
        assert!(!wait_settled(&activa, None, true, false, false, true));
        assert!(wait_settled(
            &activa,
            Some(AgentStatus::Blocked),
            false,
            false,
            false,
            false
        ));
        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::Working),
            false,
            false,
            true,
            true
        ));

        let mut lista = tarea(TaskStatus::Active);
        lista.ready = Some(100);
        assert!(!wait_settled(
            &lista,
            Some(AgentStatus::Working),
            false,
            false,
            true,
            true
        ));
        assert!(wait_settled(
            &lista,
            Some(AgentStatus::Idle),
            false,
            false,
            false,
            false
        ));
        assert!(wait_settled(&lista, None, false, false, false, false));

        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::Idle),
            false,
            false,
            false,
            true
        ));
        assert!(wait_settled(
            &activa,
            Some(AgentStatus::Idle),
            false,
            false,
            true,
            false
        ));
        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::DoneUnseen),
            false,
            false,
            false,
            true
        ));
        assert!(wait_settled(
            &activa,
            Some(AgentStatus::DoneUnseen),
            false,
            false,
            true,
            false
        ));

        assert!(!wait_settled(&activa, None, false, false, false, false));
        assert!(wait_settled(&activa, None, false, false, false, true));

        let con_pr = tarea(TaskStatus::WithPr);
        assert!(!wait_settled(&con_pr, None, false, false, false, false));
        assert!(wait_settled(&con_pr, None, false, false, false, true));

        let pendiente = tarea(TaskStatus::Pending);
        assert!(wait_settled(&pendiente, None, false, false, false, false));
        assert!(!wait_settled(&pendiente, None, true, false, false, false));
    }

    #[test]
    fn wait_settled_con_verificacion_en_marcha_por_estado_del_agente() {
        let cerrada = tarea(TaskStatus::Closed);
        assert!(wait_settled(
            &cerrada,
            Some(AgentStatus::Working),
            false,
            true,
            false,
            false
        ));
        assert!(wait_settled(&cerrada, None, false, true, false, true));

        let activa = tarea(TaskStatus::Active);
        assert!(wait_settled(
            &activa,
            Some(AgentStatus::Blocked),
            false,
            true,
            false,
            false
        ));
        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::Working),
            false,
            true,
            true,
            true
        ));
        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::Idle),
            false,
            true,
            true,
            true
        ));
        assert!(!wait_settled(
            &activa,
            Some(AgentStatus::DoneUnseen),
            false,
            true,
            true,
            true
        ));
        assert!(!wait_settled(&activa, None, false, true, true, true));

        let mut lista = tarea(TaskStatus::Active);
        lista.ready = Some(100);
        assert!(wait_settled(
            &lista,
            Some(AgentStatus::Blocked),
            false,
            true,
            false,
            false
        ));
        assert!(!wait_settled(
            &lista,
            Some(AgentStatus::Idle),
            false,
            true,
            true,
            true
        ));
        assert!(!wait_settled(&lista, None, false, true, true, true));

        let pendiente = tarea(TaskStatus::Pending);
        assert!(!wait_settled(&pendiente, None, false, true, false, false));
    }

    #[test]
    fn launch_limit_error_respeta_el_tope() {
        assert_eq!(launch_limit_error(100, None), None);
        assert_eq!(launch_limit_error(0, Some(3)), None);
        assert_eq!(
            launch_limit_error(3, Some(3)).as_deref(),
            Some(
                "ya hay 3 tareas abiertas lanzadas por agentes (máximo 3): espera a que la persona las revise"
            )
        );
        assert_eq!(
            launch_limit_error(0, Some(0)).as_deref(),
            Some(
                "ya hay 0 tareas abiertas lanzadas por agentes (máximo 0): espera a que la persona las revise"
            )
        );
    }

    #[test]
    fn open_agent_tasks_cuenta_lanzadas_y_preparando_sin_duplicar() {
        let mut pendiente_preparando = tarea(TaskStatus::Pending);
        pendiente_preparando.id = TaskId(1);
        pendiente_preparando.by_agent = true;

        let mut pendiente_sin_lanzar = tarea(TaskStatus::Pending);
        pendiente_sin_lanzar.id = TaskId(2);
        pendiente_sin_lanzar.by_agent = true;

        let mut activa_y_en_launch = tarea(TaskStatus::Active);
        activa_y_en_launch.id = TaskId(3);
        activa_y_en_launch.by_agent = true;

        let mut con_pr = tarea(TaskStatus::WithPr);
        con_pr.id = TaskId(4);
        con_pr.by_agent = true;

        let mut cerrada = tarea(TaskStatus::Closed);
        cerrada.id = TaskId(5);
        cerrada.by_agent = true;

        let mut humana_preparando = tarea(TaskStatus::Pending);
        humana_preparando.id = TaskId(6);

        let mut humana_activa = tarea(TaskStatus::Active);
        humana_activa.id = TaskId(7);

        let tareas = [
            pendiente_preparando,
            pendiente_sin_lanzar,
            activa_y_en_launch,
            con_pr,
            cerrada,
            humana_preparando,
            humana_activa,
        ];
        let count = open_agent_tasks(tareas.iter(), |id| {
            matches!(id, TaskId(1) | TaskId(3) | TaskId(5) | TaskId(6))
        });
        assert_eq!(count, 3);
    }

    #[test]
    fn validate_profile_acepta_existentes_recorta_y_lista_disponibles() {
        let cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "codex"
"#,
        )
        .unwrap();

        assert_eq!(validate_profile(&cfg, None), Ok(None));
        assert_eq!(
            validate_profile(&cfg, Some("  rapido  ".into())),
            Ok(Some("rapido".into()))
        );
        assert_eq!(
            validate_profile(&cfg, Some("predeterminado".into())),
            Ok(Some("predeterminado".into()))
        );
        assert_eq!(
            validate_profile(&cfg, Some("  inexistente ".into())),
            Err("no existe el perfil «inexistente»; hay: predeterminado, rapido".into())
        );
    }
}
