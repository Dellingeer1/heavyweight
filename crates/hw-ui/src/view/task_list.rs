use std::borrow::Cow;
use std::ops::Range;

use hw_core::git_status::GitStatus;
use hw_core::theme::{Color, Theme};
use hw_core::{
    AgentStatus, Conversation, DEFAULT_PROFILE, PaneId, PrChecks, PrNeed, PrPhase, PrStatus, Rect,
    Task, TaskId, TaskKind, TaskOutcome, TaskStatus,
};
use hw_render::{FontStyle, Layer};

use super::overlays::toast_reserve;
use super::{Hit, HitBox, RADIUS, c, ca, subagents_label};
use crate::App;
use crate::ci_view::{CiInput, can_send_ci, ci_lines};
use crate::keys::{Action, Keymap};
use crate::pr_merge::{MERGE_LABEL, MERGE_TIP, offers_merge};
use crate::reviewer_view::{
    ReviewerActions, ReviewerInput, criteria_lines, merge_badge, reviewer_actions, reviewer_badge,
    reviewer_lines,
};
use crate::task_launch::has_agent_tabs;
use crate::task_list::can_relaunch;
use crate::task_modal::unix_now;
use crate::verify_view::{
    VerifyActions, VerifyBadge, VerifyInput, VerifyLine, VerifyTone, verify_actions, verify_badge,
    verify_lines,
};

const HEADER_TITLE: &str = "Tareas";
const ALL_TASKS_TITLE: &str = "Todas las tareas";
const NEW_TASK_LABEL: &str = "+ Nueva tarea";
const NEW_TASK_TIP: &str = "Nueva tarea (n)";
const PRINCIPAL_LABEL: &str = "Terminales";
const PRINCIPAL_TIP: &str = "Terminales del proyecto (p)";
const FINISHED_TITLE: &str = "Terminadas";
const OPEN_LABEL: &str = "Abiertas";
const SHOW_FINISHED_TIP: &str = "Ver las terminadas (h)";
const SHOW_OPEN_TIP: &str = "Ver las abiertas (h)";
const KIND_FILTER_TIP: &str = "Filtrar las pendientes por tipo (t)";
const PROJECT_CHECKS_TIP: &str = "Elige qué comandos comprueban las tareas de este proyecto";
const EMPTY_KIND_TEXT: &str = "Ninguna pendiente de este tipo";
const EMPTY_FINISHED_TEXT: &str = "Todavía no hay tareas terminadas.";
const FINISH_LABEL: &str = "Terminar";
const FINISH_CONFIRM_LABEL: &str = "¿Terminar?";
const IN_PROGRESS_SECTION_LABEL: &str = "En curso";
pub(super) const FINISH_TIP: &str = "Terminar la tarea, con o sin PR";
const OPEN_PR_LABEL: &str = "Abrir PR";
const OPEN_PR_TIP: &str = "Abrir el PR en el navegador (o)";
const OPEN_LINK_LABEL: &str = "Abrir enlace";
const BY_AGENT_ROW_LABEL: &str = "de un agente";
const BY_AGENT_DETAIL_LABEL: &str = "creada por un agente";
const DISCARDED_LABEL: &str = "descartada";
const READY_LABEL: &str = "para revisar";
const READY_UNVERIFIED_LABEL: &str = "para revisar · sin verificar";
const READY_UNREVIEWED_LABEL: &str = "para revisar · sin revisión automática";
const VERIFYING_LABEL: &str = "verificando";
const REVIEWING_LABEL: &str = "en revisión";
const VERIFY_FAILED_LABEL: &str = "verificación fallida";
const NEEDS_INPUT_LABEL: &str = "necesita input";
const PROPOSAL_READY_LABEL: &str = "propuesta lista";
const REFINING_LABEL: &str = "refinando";
const REFINER_IDLE_LABEL: &str = "refinador en espera";
const SUMMARY_LABEL: &str = "Resumen del agente";
const GIT_SECTION_LABEL: &str = "Git";
const GIT_CLEAN_LABEL: &str = "Todo commiteado";
const GIT_CLEAN_PUSHED_LABEL: &str = "Todo commiteado y subido";
const VERIFICATION_LABEL: &str = "Verificación";
const CI_SECTION_LABEL: &str = "CI";
const CHECK_OPEN_TIP: &str = "Abrir el check";
const REVIEW_SECTION_LABEL: &str = "Revisión";
const CRITERIA_SECTION_LABEL: &str = "Criterios de aceptación";
const PROPOSAL_LABEL: &str = "Propuesta del refinador";
const DESCRIPTION_LABEL: &str = "Descripción actual";
const ORIGINAL_LABEL: &str = "Texto original";
const SCROLLBAR_W: f32 = 3.0;
const SCROLLBAR_MARGIN: f32 = 6.0;
const SCROLLBAR_MIN_H: f32 = 24.0;
const CONVERSATIONS_LABEL: &str = "Conversaciones";
const CONVERSATION_OPEN_LABEL: &str = "abierta";
const CONVERSATION_OPEN_TIP: &str = "Ir a la tab donde está abierta";
const CONVERSATION_RESUME_TIP: &str = "Retomar en una tab nueva";
const MAX_CONVERSATION_ROWS: usize = 5;
const EMPTY_LIST_TEXT: &str = "Sin tareas. Pulsa n para crear una.";
const EMPTY_DASHBOARD_TEXT: &str = "Sin tareas en ningún proyecto. Pulsa n para crear una.";
const PENDING_DELETE_LABEL: &str = "⌫ otra vez para borrar";
const LAUNCHING_LABEL: &str = "preparando…";
const CREATING_PR_LABEL: &str = "creando PR…";
const MERGING_LABEL: &str = "mergeando…";
const CLOSING_LABEL: &str = "cerrando…";
const MISSING_WORKTREE_LABEL: &str = "falta el worktree";
const UNLAUNCHED_BRANCH: &str = "sin lanzar";
const IN_PROJECT_LABEL: &str = "en el proyecto";
const LAUNCH_LABEL: &str = "Lanzar";
const LAUNCH_TIP: &str = "Lanzar con la descripción como prompt (l)";
const RELAUNCH_LABEL: &str = "Relanzar";
const RELAUNCH_TIP: &str = "Recrear el worktree de la tarea (l)";
const LAUNCH_NO_PROMPT_LABEL: &str = "Lanzar sin prompt";
const LAUNCH_NO_PROMPT_TIP: &str = "Lanzar y abrir el agente sin prompt (a)";
const EDIT_LABEL: &str = "Editar";
const EDIT_TIP: &str = "Editar la tarea (e)";
const ACCEPT_LABEL: &str = "Aceptar";
const ACCEPT_TIP: &str = "Usar la propuesta como descripción (↩)";
const ADJUST_LABEL: &str = "Ajustar";
const ADJUST_TIP: &str = "Editar la propuesta antes de usarla (e)";
const DISCARD_PROPOSAL_LABEL: &str = "Descartar";
const DISCARD_PROPOSAL_TIP: &str = "Descartar la propuesta (⌫)";
const REFINE_LABEL: &str = "Refinar";
const REFINE_TIP: &str = "Un agente aclara la tarea sin modificar el proyecto (r)";
const REFINER_LABEL: &str = "Refinador";
const REFINER_TIP: &str = "Ir a la tab del refinador (r)";
const RESTORE_LABEL: &str = "Texto original";
const RESTORE_TIP: &str = "Volver a la descripción de antes de refinar";
const OPEN_AGENT_LABEL: &str = "Iniciar agente";
const OPEN_AGENT_TIP: &str = "Iniciar el agente sin prompt (a)";
const NEW_TERMINAL_LABEL: &str = "Nueva terminal";
const REVIEW_LABEL: &str = "Ver cambios";
const REVIEW_TIP: &str = "Ver los cambios de la tarea (v)";
const VERIFY_LABEL: &str = "Verificar";
const VERIFY_AGAIN_LABEL: &str = "Verificar otra vez";
const VERIFY_TIP: &str = "Ejecutar los comandos de verificación (t)";
const VERIFY_SKIP_LABEL: &str = "Omitir verificación";
const VERIFY_SKIP_TIP: &str = "Omitir la verificación y dejar la tarea para revisar (s)";
const VERIFY_LOG_LABEL: &str = "Ver registro";
const VERIFY_LOG_TIP: &str = "Abrir el registro de la verificación (g)";
const VERIFY_CONFIGURE_LABEL: &str = "Configurar verificación";
const VERIFY_CONFIGURE_TIP: &str = "Configurar los comandos de verificación del proyecto";
const REVIEWER_RUN_LABEL: &str = "Revisar";
const REVIEWER_RUN_AGAIN_LABEL: &str = "Revisar otra vez";
const REVIEWER_RUN_TIP: &str = "Pedir la revisión a otro agente (r)";
const REVIEWER_STOP_LABEL: &str = "Cancelar revisión";
const REVIEWER_STOP_TIP: &str = "Detener la revisión y dejar la tarea para revisar (u)";
const REVIEWER_SKIP_LABEL: &str = "Omitir revisor";
const REVIEWER_SKIP_TIP: &str = "No usar el revisor en esta tarea (u)";
const REVIEWER_USE_LABEL: &str = "Usar revisor";
const REVIEWER_USE_TIP: &str = "Volver a usar el revisor en esta tarea (u)";
const CI_SEND_LABEL: &str = "Enviar el fallo del CI";
const CI_SEND_TIP: &str = "Se lo escribe al agente (i)";
const LAUNCHING_DETAIL_TEXT: &str = "Preparando el worktree…";

pub(crate) fn task_new_tab_tooltip(keymap: &Keymap) -> String {
    match keymap.chord_for(Action::NewTab) {
        Some(chord) => format!("{NEW_TERMINAL_LABEL} ({})", chord.to_symbols()),
        None => NEW_TERMINAL_LABEL.to_string(),
    }
}

pub(crate) fn format_age(created: u64, now: u64) -> String {
    let Some(secs) = now.checked_sub(created) else {
        return "ahora".into();
    };
    if secs < 60 {
        "ahora".into()
    } else if secs < 3600 {
        format!("hace {} min", secs / 60)
    } else if secs < 86_400 {
        format!("hace {} h", secs / 3600)
    } else {
        format!("hace {} d", secs / 86_400)
    }
}

pub(crate) fn task_status_badge(
    status: TaskStatus,
    live: Option<AgentStatus>,
    ready: bool,
    need: Option<PrNeed>,
    pr_closed: bool,
    verify: Option<VerifyBadge>,
    theme: &Theme,
) -> (&'static str, Color) {
    if status == TaskStatus::Closed {
        return ("terminada", theme.done);
    }
    if live == Some(AgentStatus::Blocked) {
        return (NEEDS_INPUT_LABEL, theme.blocked);
    }
    if verify == Some(VerifyBadge::Running) {
        return (VERIFYING_LABEL, theme.working);
    }
    if verify == Some(VerifyBadge::Reviewing) {
        return (REVIEWING_LABEL, theme.working);
    }
    if live == Some(AgentStatus::Working) {
        return ("trabajando", theme.working);
    }
    if ready {
        return match verify {
            Some(VerifyBadge::Failed) => (VERIFY_FAILED_LABEL, theme.blocked),
            Some(VerifyBadge::Unverified) => (READY_UNVERIFIED_LABEL, theme.done),
            Some(VerifyBadge::Unreviewed) => (READY_UNREVIEWED_LABEL, theme.done),
            _ => (READY_LABEL, theme.done),
        };
    }
    if let Some(need) = need {
        return match need {
            PrNeed::ChecksFailed => ("fallan los checks", theme.blocked),
            PrNeed::ChangesRequested => ("cambios pedidos", theme.blocked),
            PrNeed::Conflict => ("con conflictos", theme.blocked),
            PrNeed::Merged => ("mergeado", theme.done),
        };
    }
    if live == Some(AgentStatus::DoneUnseen) {
        return ("listo", theme.done);
    }
    if pr_closed {
        return ("PR cerrado", theme.text_dim);
    }
    match status {
        TaskStatus::Active => ("en reposo", theme.idle),
        TaskStatus::WithPr => ("con PR", theme.accent),
        TaskStatus::Pending => ("pendiente", theme.text_dim),
        TaskStatus::Closed => ("terminada", theme.done),
    }
}

fn pr_column(number: u64, status: Option<&PrStatus>, theme: &Theme) -> (String, Color) {
    let base = format!("#{number}");
    let Some(status) = status else {
        return (base, theme.text_dim);
    };
    if status.phase != PrPhase::Open {
        return (base, theme.text_dim);
    }
    let mut text = base;
    if status.draft {
        text.push_str(" borrador");
    }
    let color = match status.checks {
        PrChecks::Passed => {
            text.push_str(" ✓");
            theme.done
        }
        PrChecks::Failed => {
            text.push_str(" ✗");
            theme.blocked
        }
        PrChecks::Pending => {
            text.push_str(" …");
            theme.text_dim
        }
        PrChecks::None => theme.text_dim,
    };
    (text, color)
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct RowStatusFlags {
    pub launching: bool,
    pub creating_pr: bool,
    pub merging: bool,
    pub closing: bool,
    pub missing_worktree: bool,
    pub pending_delete: bool,
    pub discarded: bool,
    pub ready: bool,
    pub need: Option<PrNeed>,
    pub pr_closed: bool,
    pub subagents: usize,
    pub proposal: bool,
    pub verify: Option<VerifyBadge>,
}

pub(crate) fn task_row_pitch(scale: f32) -> f32 {
    42.0 * scale
}

pub(crate) fn finish_label(armed: bool) -> &'static str {
    if armed {
        FINISH_CONFIRM_LABEL
    } else {
        FINISH_LABEL
    }
}

fn is_discarded(task: &Task) -> bool {
    task.outcome == Some(TaskOutcome::Discarded)
}

fn task_age(task: &Task, now: u64) -> String {
    let since = if task.is_closed() {
        task.finished_at()
    } else {
        task.created
    };
    format_age(since, now)
}

pub(crate) fn main_tab_subagents(task: &Task, pane_subagents: impl Fn(PaneId) -> usize) -> usize {
    let Some(tab) = task.tabs.iter().find(|t| Some(t.id) == task.main_tab) else {
        return 0;
    };
    tab.tree.leaves().into_iter().map(pane_subagents).sum()
}

fn refine_badge(
    live: Option<AgentStatus>,
    proposal: bool,
    theme: &Theme,
) -> Option<(&'static str, Color)> {
    if proposal {
        return Some((PROPOSAL_READY_LABEL, theme.done));
    }
    Some(match live? {
        AgentStatus::Working => (REFINING_LABEL, theme.working),
        AgentStatus::Blocked | AgentStatus::DoneUnseen => (NEEDS_INPUT_LABEL, theme.blocked),
        AgentStatus::Idle => (REFINER_IDLE_LABEL, theme.idle),
    })
}

pub(crate) fn task_row_status(
    status: TaskStatus,
    live: Option<AgentStatus>,
    flags: RowStatusFlags,
    theme: &Theme,
) -> (Color, Cow<'static, str>, Color) {
    if flags.launching {
        return (theme.working, Cow::Borrowed(LAUNCHING_LABEL), theme.working);
    }
    if flags.creating_pr {
        return (
            theme.working,
            Cow::Borrowed(CREATING_PR_LABEL),
            theme.working,
        );
    }
    if flags.merging {
        return (theme.working, Cow::Borrowed(MERGING_LABEL), theme.working);
    }
    if flags.closing {
        return (theme.working, Cow::Borrowed(CLOSING_LABEL), theme.working);
    }
    if flags.missing_worktree {
        return (
            theme.blocked,
            Cow::Borrowed(MISSING_WORKTREE_LABEL),
            theme.blocked,
        );
    }
    let (base_label, dot_color) = if flags.discarded {
        (DISCARDED_LABEL, theme.text_dim)
    } else if status == TaskStatus::Pending
        && let Some(badge) = refine_badge(live, flags.proposal, theme)
    {
        badge
    } else {
        task_status_badge(
            status,
            live,
            flags.ready,
            flags.need,
            flags.pr_closed,
            flags.verify,
            theme,
        )
    };
    if flags.pending_delete {
        (
            dot_color,
            Cow::Borrowed(PENDING_DELETE_LABEL),
            theme.blocked,
        )
    } else if base_label == "trabajando"
        && let Some(sub) = subagents_label(flags.subagents)
    {
        (
            dot_color,
            Cow::Owned(format!("{base_label} · {sub}")),
            dot_color,
        )
    } else {
        (dot_color, Cow::Borrowed(base_label), dot_color)
    }
}

fn task_place(task: &Task) -> Option<&str> {
    let branch = task.branch.as_deref().map(str::trim);
    branch
        .filter(|b| !b.is_empty())
        .or((!task.use_worktree).then_some(IN_PROJECT_LABEL))
}

fn kind_color(kind: TaskKind, theme: &Theme) -> Color {
    match kind {
        TaskKind::Idea => theme.text_dim,
        TaskKind::Feature => theme.accent,
        TaskKind::Fix => theme.ansi[5],
    }
}

fn kind_filter_label(kind_filter: Option<TaskKind>) -> &'static str {
    match kind_filter {
        None => "Tipo: todas",
        Some(TaskKind::Idea) => "Tipo: ideas",
        Some(TaskKind::Feature) => "Tipo: features",
        Some(TaskKind::Fix) => "Tipo: fixes",
    }
}

fn pending_section_label(kind_filter: Option<TaskKind>) -> &'static str {
    match kind_filter {
        None => "Pendientes",
        Some(TaskKind::Idea) => "Pendientes · ideas",
        Some(TaskKind::Feature) => "Pendientes · features",
        Some(TaskKind::Fix) => "Pendientes · fixes",
    }
}

fn detail_meta(
    task: &Task,
    pr_status: Option<&PrStatus>,
    now: u64,
    theme: &Theme,
) -> Option<String> {
    let worktree = (!task.is_closed())
        .then_some(task.worktree.as_deref())
        .flatten()
        .map(hw_core::paths::tildify);
    let pr = task
        .pr
        .as_ref()
        .map(|p| pr_column(p.number, pr_status, theme).0);
    let age = task.is_closed().then(|| task_age(task, now));
    let origin = task.by_agent.then(|| BY_AGENT_DETAIL_LABEL.to_string());
    let profile = task
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| format!("Perfil {name}"));
    let parts: Vec<String> = task
        .kind
        .map(|kind| kind.label().to_string())
        .into_iter()
        .chain(task_place(task).map(str::to_string))
        .chain(worktree)
        .chain(pr)
        .chain(age)
        .chain(origin)
        .chain(profile)
        .collect();
    (!parts.is_empty()).then(|| parts.join("  ·  "))
}

pub(crate) fn row_place(task: &Task) -> &str {
    if task.status == TaskStatus::Pending && task.branch.is_none() {
        return UNLAUNCHED_BRANCH;
    }
    task_place(task).unwrap_or(UNLAUNCHED_BRANCH)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DetailButton {
    pub label: String,
    pub tooltip: String,
    pub hit: Hit,
}

impl DetailButton {
    fn new(label: impl Into<String>, tooltip: impl Into<String>, hit: Hit) -> Self {
        Self {
            label: label.into(),
            tooltip: tooltip.into(),
            hit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DetailActions {
    pub verify: VerifyActions,
    pub reviewer: ReviewerActions,
    pub ci_send: bool,
}

pub(crate) fn task_detail_buttons(
    task: &Task,
    missing_worktree: bool,
    busy: bool,
    finish_armed: bool,
    offers_merge: bool,
    actions: DetailActions,
    keymap: &Keymap,
) -> Vec<DetailButton> {
    if busy {
        return Vec::new();
    }
    let id = task.id;
    let link_button = task
        .link
        .as_deref()
        .and_then(hw_core::task::valid_link)
        .map(|url| DetailButton::new(OPEN_LINK_LABEL, url, Hit::TaskOpenLink(id)));
    if task.is_closed() {
        let mut buttons = Vec::new();
        if task.pr.is_some() {
            buttons.push(DetailButton::new(
                OPEN_PR_LABEL,
                OPEN_PR_TIP,
                Hit::TaskOpenPr(id),
            ));
        }
        if let Some(button) = link_button {
            buttons.push(button);
        }
        return buttons;
    }
    let finish_button = DetailButton::new(
        finish_label(finish_armed),
        format!("{FINISH_TIP} (c)"),
        Hit::TaskFinish(id),
    );
    let mut buttons = Vec::new();
    if can_relaunch(task, missing_worktree) {
        buttons.push(DetailButton::new(
            RELAUNCH_LABEL,
            RELAUNCH_TIP,
            Hit::TaskRelaunch(id),
        ));
    } else if !missing_worktree && task.has_workdir() {
        if !has_agent_tabs(task) {
            buttons.push(DetailButton::new(
                OPEN_AGENT_LABEL,
                OPEN_AGENT_TIP,
                Hit::TaskOpenAgent(id),
            ));
        }
        buttons.push(DetailButton::new(
            NEW_TERMINAL_LABEL,
            task_new_tab_tooltip(keymap),
            Hit::NewTab,
        ));
        buttons.push(DetailButton::new(
            REVIEW_LABEL,
            REVIEW_TIP,
            Hit::TaskReview(id),
        ));
        if actions.verify.run {
            let label = if task.verification.is_some() {
                VERIFY_AGAIN_LABEL
            } else {
                VERIFY_LABEL
            };
            buttons.push(DetailButton::new(label, VERIFY_TIP, Hit::TaskVerify(id)));
        }
        if actions.verify.skip {
            buttons.push(DetailButton::new(
                VERIFY_SKIP_LABEL,
                VERIFY_SKIP_TIP,
                Hit::TaskVerifySkip(id),
            ));
        }
        if actions.verify.log {
            buttons.push(DetailButton::new(
                VERIFY_LOG_LABEL,
                VERIFY_LOG_TIP,
                Hit::TaskVerifyLog(id),
            ));
        }
        if actions.verify.configure {
            buttons.push(DetailButton::new(
                VERIFY_CONFIGURE_LABEL,
                VERIFY_CONFIGURE_TIP,
                Hit::TaskVerifyConfigure(id),
            ));
        }
        if actions.reviewer.run {
            let label = if task.review.is_some() {
                REVIEWER_RUN_AGAIN_LABEL
            } else {
                REVIEWER_RUN_LABEL
            };
            buttons.push(DetailButton::new(
                label,
                REVIEWER_RUN_TIP,
                Hit::TaskReviewerRun(id),
            ));
        }
        if actions.reviewer.stop {
            buttons.push(DetailButton::new(
                REVIEWER_STOP_LABEL,
                REVIEWER_STOP_TIP,
                Hit::TaskReviewerStop(id),
            ));
        }
        if let Some(skip) = actions.reviewer.skip {
            let (label, tip) = if skip {
                (REVIEWER_SKIP_LABEL, REVIEWER_SKIP_TIP)
            } else {
                (REVIEWER_USE_LABEL, REVIEWER_USE_TIP)
            };
            buttons.push(DetailButton::new(label, tip, Hit::TaskReviewerSkip(id)));
        }
        if actions.ci_send {
            buttons.push(DetailButton::new(
                CI_SEND_LABEL,
                CI_SEND_TIP,
                Hit::TaskCiSend(id),
            ));
        }
        if offers_merge {
            buttons.push(DetailButton::new(
                MERGE_LABEL,
                MERGE_TIP,
                Hit::TaskMerge(id),
            ));
        }
    } else if task.worktree.is_none() && task.status == TaskStatus::Pending {
        let (label, tip) = if task.refine_tab.is_some() {
            (REFINER_LABEL, REFINER_TIP)
        } else {
            (REFINE_LABEL, REFINE_TIP)
        };
        let refine = DetailButton::new(label, tip, Hit::TaskRefine(id));
        if task.proposal.is_some() {
            return vec![
                DetailButton::new(ACCEPT_LABEL, ACCEPT_TIP, Hit::TaskProposalAccept(id)),
                DetailButton::new(ADJUST_LABEL, ADJUST_TIP, Hit::TaskEdit(id)),
                DetailButton::new(
                    DISCARD_PROPOSAL_LABEL,
                    DISCARD_PROPOSAL_TIP,
                    Hit::TaskProposalDiscard(id),
                ),
                refine,
                finish_button,
            ];
        }
        buttons.push(DetailButton::new(
            LAUNCH_LABEL,
            LAUNCH_TIP,
            Hit::TaskLaunch { id, prompt: true },
        ));
        buttons.push(DetailButton::new(
            LAUNCH_NO_PROMPT_LABEL,
            LAUNCH_NO_PROMPT_TIP,
            Hit::TaskLaunch { id, prompt: false },
        ));
        buttons.push(DetailButton::new(EDIT_LABEL, EDIT_TIP, Hit::TaskEdit(id)));
        buttons.push(refine);
        if task.original.is_some() {
            buttons.push(DetailButton::new(
                RESTORE_LABEL,
                RESTORE_TIP,
                Hit::TaskRestoreOriginal(id),
            ));
        }
    }
    if let Some(button) = link_button {
        buttons.push(button);
    }
    buttons.push(finish_button);
    buttons
}

pub(crate) fn flow_buttons(widths: &[f32], gap: f32, max_w: f32) -> Vec<(usize, f32)> {
    let mut row = 0;
    let mut x = 0.0;
    widths
        .iter()
        .map(|&w| {
            if x > 0.0 && x + w > max_w {
                row += 1;
                x = 0.0;
            }
            let at = (row, x);
            x += w + gap;
            at
        })
        .collect()
}

pub(crate) fn wrap_words(
    text: &str,
    max_w: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for para in text.lines() {
        let mut words = para.split_whitespace();
        let Some(first) = words.next() else {
            out.push(String::new());
            continue;
        };
        let mut current = String::new();
        for word in std::iter::once(first).chain(words) {
            if current.is_empty() {
                push_word(&mut out, &mut current, word, max_w, &mut measure);
            } else {
                let candidate = format!("{current} {word}");
                if measure(&candidate) <= max_w {
                    current = candidate;
                } else {
                    out.push(std::mem::take(&mut current));
                    push_word(&mut out, &mut current, word, max_w, &mut measure);
                }
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

fn push_word(
    out: &mut Vec<String>,
    current: &mut String,
    word: &str,
    max_w: f32,
    measure: &mut impl FnMut(&str) -> f32,
) {
    if max_w <= 0.0 || measure(word) <= max_w {
        current.push_str(word);
        return;
    }
    let mut rest = word;
    while !rest.is_empty() {
        if measure(rest) <= max_w {
            current.push_str(rest);
            return;
        }
        let mut cut = 0;
        for (idx, ch) in rest.char_indices() {
            let next = idx + ch.len_utf8();
            if measure(&rest[..next]) <= max_w {
                cut = next;
            } else {
                break;
            }
        }
        if cut == 0 {
            cut = rest.chars().next().map_or(rest.len(), char::len_utf8);
        }
        let (head, tail) = rest.split_at(cut);
        if tail.is_empty() {
            current.push_str(head);
            return;
        }
        out.push(head.to_string());
        rest = tail;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ListRow<T> {
    Project {
        index: usize,
        name: String,
        count: usize,
    },
    Section {
        label: String,
        count: usize,
    },
    Task(T),
}

fn build_list_rows<T>(
    groups: Vec<(usize, String, Vec<T>)>,
    dashboard: bool,
    pending_label: Option<&str>,
    is_pending: impl Fn(&T) -> bool,
) -> Vec<ListRow<T>> {
    let mut rows = Vec::new();
    for (index, name, tasks) in groups {
        if tasks.is_empty() {
            continue;
        }
        if dashboard {
            rows.push(ListRow::Project {
                index,
                name,
                count: tasks.len(),
            });
        }
        let Some(pending_label) = pending_label else {
            rows.extend(tasks.into_iter().map(ListRow::Task));
            continue;
        };
        let (pending, in_progress): (Vec<T>, Vec<T>) = tasks.into_iter().partition(&is_pending);
        let shows_in_progress = !dashboard && !in_progress.is_empty();
        let shows_pending = !pending.is_empty() && (!dashboard || !in_progress.is_empty());
        if shows_in_progress {
            rows.push(ListRow::Section {
                label: IN_PROGRESS_SECTION_LABEL.to_string(),
                count: in_progress.len(),
            });
        }
        rows.extend(in_progress.into_iter().map(ListRow::Task));
        if shows_pending {
            rows.push(ListRow::Section {
                label: pending_label.to_string(),
                count: pending.len(),
            });
        }
        rows.extend(pending.into_iter().map(ListRow::Task));
    }
    rows
}

fn reveal_range<T>(rows: &[ListRow<T>], selected: impl Fn(&T) -> bool) -> Option<(usize, usize)> {
    let i = rows
        .iter()
        .position(|r| matches!(r, ListRow::Task(t) if selected(t)))?;
    let headers = rows[..i]
        .iter()
        .rev()
        .take_while(|r| !matches!(r, ListRow::Task(_)))
        .count();
    Some((i - headers, i))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetailLineKind {
    Label,
    Body,
    Dim,
    Good,
    Bad,
}

#[derive(Debug, Clone, PartialEq)]
struct DetailLine {
    text: String,
    kind: DetailLineKind,
    hit: Option<Hit>,
}

#[derive(Debug, Clone, PartialEq)]
struct DetailSection {
    label: Option<&'static str>,
    lines: Vec<DetailLine>,
}

fn verify_tone_kind(tone: VerifyTone) -> DetailLineKind {
    match tone {
        VerifyTone::Normal => DetailLineKind::Body,
        VerifyTone::Good => DetailLineKind::Good,
        VerifyTone::Bad => DetailLineKind::Bad,
        VerifyTone::Dim => DetailLineKind::Dim,
    }
}

fn detail_sections(
    task: &Task,
    git: Option<&GitStatus>,
    verify: Option<&VerifyInput<'_>>,
    ci: Option<&CiInput<'_>>,
    reviewer: Option<&ReviewerInput<'_>>,
) -> Vec<DetailSection> {
    let section = |label, text: &str, kind| {
        (!text.trim().is_empty()).then(|| DetailSection {
            label,
            lines: vec![DetailLine {
                text: text.to_string(),
                kind,
                hit: None,
            }],
        })
    };
    let tone_section = |label, lines: Vec<VerifyLine>| {
        (!lines.is_empty()).then(|| DetailSection {
            label: Some(label),
            lines: lines
                .into_iter()
                .map(|line| DetailLine {
                    text: line.text,
                    kind: verify_tone_kind(line.tone),
                    hit: None,
                })
                .collect(),
        })
    };
    let proposal = task.proposal.as_ref().map(|p| p.text());
    let original = task
        .original
        .as_deref()
        .filter(|_| task.status == TaskStatus::Pending);
    let description_label = proposal.is_some().then_some(DESCRIPTION_LABEL);
    let git_section = task.is_launched().then_some(git).flatten().map(|status| {
        let (text, kind) = if status.is_clean() {
            let text = if status.ahead == Some(0) {
                GIT_CLEAN_PUSHED_LABEL
            } else {
                GIT_CLEAN_LABEL
            };
            (text.to_string(), DetailLineKind::Dim)
        } else {
            (status.describe().join(" · "), DetailLineKind::Body)
        };
        DetailSection {
            label: Some(GIT_SECTION_LABEL),
            lines: vec![DetailLine {
                text,
                kind,
                hit: None,
            }],
        }
    });
    let verify_section = (task.is_launched() || (task.is_closed() && task.verification.is_some()))
        .then_some(verify)
        .flatten()
        .and_then(|input| tone_section(VERIFICATION_LABEL, verify_lines(input)));
    let ci_section = task.pr.is_some().then_some(ci).flatten().and_then(|input| {
        let lines = ci_lines(input);
        (!lines.is_empty()).then(|| DetailSection {
            label: Some(CI_SECTION_LABEL),
            lines: lines
                .into_iter()
                .map(|line| DetailLine {
                    text: line.text,
                    kind: verify_tone_kind(line.tone),
                    hit: line
                        .check
                        .map(|index| Hit::TaskCheck { id: task.id, index }),
                })
                .collect(),
        })
    });
    let show_reviewer = task.is_launched() || (task.is_closed() && task.review.is_some());
    let reviewer_section = show_reviewer
        .then_some(reviewer)
        .flatten()
        .and_then(|input| tone_section(REVIEW_SECTION_LABEL, reviewer_lines(input)));
    let criteria_section = show_reviewer
        .then_some(reviewer)
        .flatten()
        .and_then(|input| tone_section(CRITERIA_SECTION_LABEL, criteria_lines(input)));
    [
        section(
            Some(PROPOSAL_LABEL),
            proposal.as_deref().unwrap_or_default(),
            DetailLineKind::Body,
        ),
        section(description_label, &task.description, DetailLineKind::Dim),
        section(
            Some(ORIGINAL_LABEL),
            original.unwrap_or_default(),
            DetailLineKind::Dim,
        ),
        section(
            Some(SUMMARY_LABEL),
            task.summary.as_deref().unwrap_or_default(),
            DetailLineKind::Body,
        ),
        git_section,
        verify_section,
        ci_section,
        reviewer_section,
        criteria_section,
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn detail_text(
    sections: &[DetailSection],
    max_w: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<DetailLine> {
    let mut lines = Vec::new();
    for section in sections {
        if !lines.is_empty() {
            lines.push(DetailLine {
                text: String::new(),
                kind: DetailLineKind::Dim,
                hit: None,
            });
        }
        if let Some(label) = section.label {
            lines.push(DetailLine {
                text: label.to_string(),
                kind: DetailLineKind::Label,
                hit: None,
            });
        }
        for line in &section.lines {
            lines.extend(
                wrap_words(&line.text, max_w, &mut measure)
                    .into_iter()
                    .map(|text| DetailLine {
                        text,
                        kind: line.kind,
                        hit: line.hit.clone(),
                    }),
            );
        }
    }
    lines
}

fn detail_capacity(
    lines: usize,
    room_h: f32,
    conversations_h: f32,
    gap: f32,
    step: f32,
) -> (usize, bool) {
    if lines == 0 {
        return (0, conversations_h <= room_h);
    }
    let fits = |h: f32| ((h - gap) / step).floor().max(0.0) as usize;
    match fits(room_h - conversations_h) {
        0 => (fits(room_h).clamp(1, lines), false),
        rows => (rows.min(lines), true),
    }
}

fn detail_area(main: Rect, text_fits: bool, reserve: f32) -> Rect {
    if text_fits {
        main
    } else {
        Rect::new(main.x, main.y, main.w, (main.h - reserve).max(0.0))
    }
}

fn detail_footer_top(y: f32, main: Rect, footer_h: f32) -> f32 {
    y.min(main.bottom() - footer_h).max(main.y)
}

fn detail_thumb(view_h: f32, rows: &Range<usize>, total: usize, min_h: f32) -> Option<(f32, f32)> {
    let max_scroll = total.saturating_sub(rows.len());
    if max_scroll == 0 || view_h <= 0.0 {
        return None;
    }
    let thumb_h = (view_h * rows.len() as f32 / total as f32)
        .max(min_h)
        .min(view_h);
    let progress = (rows.start as f32 / max_scroll as f32).min(1.0);
    Some(((view_h - thumb_h) * progress, thumb_h))
}

fn conversation_label(conv: &Conversation) -> String {
    let agent = hw_core::agent::display_name(&conv.agent);
    let label = match conv
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(profile) if profile == DEFAULT_PROFILE => format!("{agent} · Predeterminado"),
        Some(profile) => format!("{agent} · {profile}"),
        None => agent,
    };
    if conv.refine {
        format!("{label} · refinador")
    } else {
        label
    }
}

fn older_label(n: usize) -> String {
    if n == 1 {
        "y 1 más antigua".into()
    } else {
        format!("y {n} más antiguas")
    }
}

fn conversation_rows(total: usize, room_rows: usize) -> usize {
    if total == 0 {
        return 0;
    }
    room_rows.clamp(1, total.min(MAX_CONVERSATION_ROWS))
}

struct DetailConversation {
    label: String,
    right: String,
    open: bool,
}

fn dashboard_summary(
    tasks: impl IntoIterator<
        Item = (
            TaskStatus,
            Option<AgentStatus>,
            bool,
            Option<PrNeed>,
            bool,
            Option<VerifyBadge>,
        ),
    >,
) -> Option<String> {
    let mut blocked = 0usize;
    let mut verify_failed = 0usize;
    let mut proposals = 0usize;
    let mut ready_count = 0usize;
    let mut pr_issues = 0usize;
    let mut merged = 0usize;
    let mut done = 0usize;
    let mut working = 0usize;
    let mut pending = 0usize;
    for (status, live, ready, need, proposal, verify) in tasks {
        if status == TaskStatus::Closed {
            continue;
        }
        let refining = status == TaskStatus::Pending;
        if refining && proposal {
            proposals += 1;
            continue;
        }
        match live {
            Some(AgentStatus::Blocked) => blocked += 1,
            Some(AgentStatus::DoneUnseen) if refining => blocked += 1,
            _ if matches!(verify, Some(VerifyBadge::Running | VerifyBadge::Reviewing)) => {
                working += 1
            }
            Some(AgentStatus::Working) => working += 1,
            _ if ready && verify == Some(VerifyBadge::Failed) => verify_failed += 1,
            _ if ready => ready_count += 1,
            _ if matches!(
                need,
                Some(PrNeed::ChecksFailed | PrNeed::ChangesRequested | PrNeed::Conflict)
            ) =>
            {
                pr_issues += 1;
            }
            _ if need == Some(PrNeed::Merged) => merged += 1,
            Some(AgentStatus::DoneUnseen) => done += 1,
            Some(AgentStatus::Idle) | None => {
                if status == TaskStatus::Pending {
                    pending += 1;
                }
            }
        }
    }
    let mut parts = Vec::new();
    if blocked == 1 {
        parts.push("1 necesita input".to_string());
    } else if blocked > 1 {
        parts.push(format!("{blocked} necesitan input"));
    }
    if verify_failed > 0 {
        parts.push(format!("{verify_failed} con verificación fallida"));
    }
    if proposals == 1 {
        parts.push("1 propuesta lista".to_string());
    } else if proposals > 1 {
        parts.push(format!("{proposals} propuestas listas"));
    }
    if ready_count > 0 {
        parts.push(format!("{ready_count} {READY_LABEL}"));
    }
    if pr_issues > 0 {
        parts.push(format!("{pr_issues} PR con problemas"));
    }
    if merged == 1 {
        parts.push("1 mergeada".to_string());
    } else if merged > 1 {
        parts.push(format!("{merged} mergeadas"));
    }
    if done == 1 {
        parts.push("1 lista".to_string());
    } else if done > 1 {
        parts.push(format!("{done} listas"));
    }
    if working > 0 {
        parts.push(format!("{working} trabajando"));
    }
    if pending == 1 {
        parts.push("1 pendiente".to_string());
    } else if pending > 1 {
        parts.push(format!("{pending} pendientes"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

struct TaskRowView {
    id: TaskId,
    title: String,
    kind: Option<TaskKind>,
    status: TaskStatus,
    live: Option<AgentStatus>,
    flags: RowStatusFlags,
    branch: String,
    git: String,
    pr: Option<(String, Color)>,
    age: String,
    by_agent: bool,
    selected: bool,
}

fn counted(label: &str, n: usize) -> String {
    if n == 0 {
        label.to_string()
    } else {
        format!("{label} ({n})")
    }
}

fn project_checks_label(detected: usize) -> String {
    if detected == 1 {
        "1 comando detectado · Revisar".to_string()
    } else {
        format!("{detected} comandos detectados · Revisar")
    }
}

fn list_header_buttons(
    dashboard: bool,
    show_finished: bool,
    open: usize,
    finished: usize,
    pending: usize,
    kind_filter: Option<TaskKind>,
    detected: usize,
) -> Vec<DetailButton> {
    let (label, tip) = if show_finished {
        (counted(OPEN_LABEL, open), SHOW_OPEN_TIP)
    } else {
        (counted(FINISHED_TITLE, finished), SHOW_FINISHED_TIP)
    };
    let mut buttons = Vec::with_capacity(5);
    if !dashboard && !show_finished && detected > 0 {
        buttons.push(DetailButton::new(
            project_checks_label(detected),
            PROJECT_CHECKS_TIP,
            Hit::ProjectChecks,
        ));
    }
    if !show_finished && (pending > 0 || kind_filter.is_some()) {
        buttons.push(DetailButton::new(
            kind_filter_label(kind_filter),
            KIND_FILTER_TIP,
            Hit::TaskKindFilter,
        ));
    }
    buttons.push(DetailButton::new(label, tip, Hit::TaskListMode));
    buttons.push(DetailButton::new(
        NEW_TASK_LABEL,
        NEW_TASK_TIP,
        Hit::TaskNew,
    ));
    if !dashboard {
        buttons.push(DetailButton::new(
            PRINCIPAL_LABEL,
            PRINCIPAL_TIP,
            Hit::TaskPrincipal,
        ));
    }
    buttons
}

impl App {
    fn task_subagents(&self, task: &Task) -> usize {
        main_tab_subagents(task, |p| {
            self.panes
                .get(&p)
                .and_then(|pu| pu.agent.as_ref())
                .map_or(0, |a| a.subagents.len())
        })
    }

    pub(super) fn draw_task_list(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, main: Rect) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));

        let dashboard = self.session.dashboard;
        let show_finished = self.task_list.show_finished();
        let (ws_name, open, finished, detected) = if dashboard {
            let finished = self
                .session
                .workspaces
                .iter()
                .flat_map(|w| &w.tasks)
                .filter(|t| t.is_closed())
                .count();
            let total: usize = self.session.workspaces.iter().map(|w| w.tasks.len()).sum();
            (None, total - finished, finished, 0)
        } else {
            let Some((name, open, finished, detected)) = self.session.active_workspace().map(|w| {
                let finished = w.tasks.iter().filter(|t| t.is_closed()).count();
                (
                    w.name.clone(),
                    w.tasks.len() - finished,
                    finished,
                    self.projects.detected(&w.root),
                )
            }) else {
                return;
            };
            (Some(name), open, finished, detected)
        };
        let header_title = if show_finished {
            FINISHED_TITLE
        } else if dashboard {
            ALL_TASKS_TITLE
        } else {
            HEADER_TITLE
        };
        let kind_filter = self.task_list.kind_filter();
        let pending = self
            .session
            .workspaces
            .iter()
            .enumerate()
            .filter(|(i, _)| dashboard || *i == self.session.active)
            .flat_map(|(_, w)| &w.tasks)
            .filter(|t| t.status == TaskStatus::Pending)
            .count();
        let buttons = list_header_buttons(
            dashboard,
            show_finished,
            open,
            finished,
            pending,
            kind_filter,
            detected,
        );

        let selected_id = self.task_list.selected;
        let pending_delete = self.task_list.pending_delete;
        let allow_hover = self.settings.is_none()
            && self.task_modal.is_none()
            && self.shortcuts.is_none()
            && self.picker.is_none();
        let now = unix_now();

        let groups: Vec<(usize, String, Vec<TaskRowView>)> = self
            .task_groups()
            .into_iter()
            .map(|(ws_i, tasks)| {
                let (name, root) = self
                    .session
                    .workspaces
                    .get(ws_i)
                    .map(|w| (w.name.clone(), Some(w.root.as_path())))
                    .unwrap_or_default();
                let task_rows = tasks
                    .into_iter()
                    .map(|(task, live)| {
                        let selected = selected_id == Some(task.id);
                        let branch = row_place(task).to_string();
                        let git = root
                            .and_then(|root| self.task_git(task, root))
                            .map(GitStatus::counters)
                            .unwrap_or_default();
                        let pr_status = self.pr_states.get(task.id);
                        let pr = task.pr.as_ref().map(|p| pr_column(p.number, pr_status, &t));
                        let verify_phase = (!task.is_closed())
                            .then(|| self.verify.runs.phase(task.id))
                            .flatten();
                        let verify = merge_badge(
                            verify_badge(&VerifyInput {
                                phase: verify_phase.as_ref(),
                                verification: task.verification.as_ref(),
                                tree: None,
                                commands: None,
                                projects_error: false,
                                ready: task.ready.is_some(),
                                failures: 0,
                                attempts: 0,
                            }),
                            reviewer_badge(&self.reviewer_input(task)),
                        );
                        TaskRowView {
                            id: task.id,
                            title: task.title.clone(),
                            kind: task.kind,
                            status: task.status,
                            live,
                            flags: RowStatusFlags {
                                launching: self.is_launching(task.id),
                                creating_pr: self.is_creating_pr(task.id),
                                merging: self.merge_ops.is_merging(task.id),
                                closing: self.is_closing(task.id),
                                missing_worktree: self.task_list.is_missing(task.id),
                                pending_delete: selected && pending_delete == Some(task.id),
                                discarded: is_discarded(task),
                                ready: task.ready.is_some(),
                                need: pr_status.and_then(PrStatus::need),
                                pr_closed: pr_status.is_some_and(|p| p.phase == PrPhase::Closed),
                                subagents: self.task_subagents(task),
                                proposal: task.proposal.is_some(),
                                verify,
                            },
                            branch,
                            git,
                            pr,
                            age: task_age(task, now),
                            by_agent: task.by_agent,
                            selected,
                        }
                    })
                    .collect();
                (ws_i, name, task_rows)
            })
            .collect();
        let subtitle = if dashboard {
            if show_finished {
                None
            } else {
                dashboard_summary(groups.iter().flat_map(|(_, _, tasks)| {
                    tasks.iter().map(|r| {
                        let flags = &r.flags;
                        (
                            r.status,
                            r.live,
                            flags.ready,
                            flags.need,
                            flags.proposal,
                            flags.verify,
                        )
                    })
                }))
            }
        } else {
            ws_name
        };
        let pending_label = (!show_finished).then(|| pending_section_label(kind_filter));
        let rows = build_list_rows(groups, dashboard, pending_label, |r| {
            r.status == TaskStatus::Pending
        });

        let pad_x = (24.0 * s).min((main.w * 0.1).max(8.0 * s));
        let pad_top = 20.0 * s;
        let pad_bottom = 16.0 * s;
        let x0 = (main.x + pad_x).round();
        let x1 = (main.right() - pad_x).round();
        let content_w = (x1 - x0).max(1.0);

        let (bold_a, bold_lh, ui_a, ui_lh, small_a, small_lh, hdr_title_w, btn_text_ws) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let htw = ts.measure(header_title, FontStyle::UiBold);
            let btws: Vec<f32> = buttons
                .iter()
                .map(|b| ts.measure(&b.label, FontStyle::UiSmall))
                .collect();
            (ba, blh, ua, ulh, sa, slh, htw, btws)
        };

        let btn_h = (small_lh + 10.0 * s).max(26.0 * s).round();
        let btn_pad_x = 10.0 * s;
        let btn_gap = 8.0 * s;
        let hdr_h = btn_h.max(bold_lh);
        let hdr_y = (main.y + pad_top).round();
        let btn_y = (hdr_y + (hdr_h - btn_h) / 2.0).round();
        let btn_baseline = (btn_y + (btn_h - small_lh) / 2.0 + small_a).round();

        let mut btn_right = x1;
        for (button, text_w) in buttons.into_iter().zip(btn_text_ws).rev() {
            let w = (text_w + 2.0 * btn_pad_x).round();
            let rect = Rect::new((btn_right - w).round(), btn_y, w, btn_h);
            let is_kind_filter = button.hit == Hit::TaskKindFilter;
            if matches!(button.hit, Hit::TaskKindFilter | Hit::ProjectChecks) && rect.x < x0 {
                continue;
            }
            btn_right = rect.x - btn_gap;
            let hover = allow_hover && self.hovered(rect);
            let highlighted = matches!(button.hit, Hit::TaskNew | Hit::ProjectChecks)
                || (is_kind_filter && kind_filter.is_some());
            let (bg, border, fg) = if highlighted {
                (
                    ca(t.accent, if hover { 0.24 } else { 0.14 }),
                    ca(t.accent, if hover { 0.85 } else { 0.55 }),
                    c(if hover { t.text_bright } else { t.accent }),
                )
            } else {
                (
                    c(if hover { t.hover_bg } else { t.active_bg }),
                    ca(t.text_dim, if hover { 0.45 } else { 0.25 }),
                    c(if hover { t.text_bright } else { t.text }),
                )
            };
            l.bordered(rect.x, rect.y, rect.w, rect.h, 6.0 * s, bg, 1.0 * s, border);
            let ts = self.ts();
            l.text(
                ts,
                &button.label,
                rect.x + btn_pad_x,
                btn_baseline,
                FontStyle::UiSmall,
                fg,
                text_w + 2.0,
            );
            hits.push(HitBox {
                rect,
                hit: button.hit,
                tooltip: Some(button.tooltip),
            });
        }
        let left_limit = (btn_right + btn_gap - 12.0 * s).max(x0);
        {
            let ts = self.ts();
            let title_avail = (left_limit - x0).max(0.0);
            if title_avail > 0.0 {
                l.text(
                    ts,
                    header_title,
                    x0,
                    (hdr_y + (hdr_h - bold_lh) / 2.0 + bold_a).round(),
                    FontStyle::UiBold,
                    c(t.text_bright),
                    title_avail,
                );
            }
            if let Some(subtitle) = &subtitle {
                let proj_x = x0 + hdr_title_w + 10.0 * s;
                let proj_avail = (left_limit - proj_x).max(0.0);
                if proj_avail > 8.0 * s {
                    l.text(
                        ts,
                        subtitle,
                        proj_x,
                        (hdr_y + (hdr_h - ui_lh) / 2.0 + ui_a).round(),
                        FontStyle::Ui,
                        c(t.text_dim),
                        proj_avail,
                    );
                }
            }
        }

        let sep_y = (hdr_y + hdr_h + 12.0 * s).round();
        l.rect(x0, sep_y, content_w, (1.0 * s).max(1.0), c(t.border));
        let list_y = sep_y + 12.0 * s;

        let avail_h = (main.bottom() - pad_bottom - list_y).max(0.0);
        if rows.is_empty() {
            let empty_text = if show_finished {
                EMPTY_FINISHED_TEXT
            } else if kind_filter.is_some() && open > 0 {
                EMPTY_KIND_TEXT
            } else if dashboard {
                EMPTY_DASHBOARD_TEXT
            } else {
                EMPTY_LIST_TEXT
            };
            let ts = self.ts();
            let ew = ts.measure(empty_text, FontStyle::Ui).min(content_w);
            let ex = main.x + (main.w - ew) / 2.0;
            let ey = (list_y + (avail_h - ui_lh).max(0.0) / 2.0 + ui_a).round();
            l.text(
                ts,
                empty_text,
                ex,
                ey,
                FontStyle::Ui,
                c(t.text_dim),
                content_w,
            );
            return;
        }

        let row_gap = 4.0 * s;
        let row_h = (ui_lh + 18.0 * s).max(task_row_pitch(s) - row_gap).round();
        let pitch = row_h + row_gap;
        let capacity = if avail_h >= row_h {
            ((avail_h + row_gap) / pitch).floor() as usize
        } else {
            0
        };
        let reveal = selected_id.and_then(|sel| reveal_range(&rows, |r| r.id == sel));
        let range = self.task_list.visible_rows(rows.len(), capacity, reveal);

        let meta_gap = 12.0 * s;
        let right_pad = 12.0 * s;
        let dot_d = 7.0 * s;
        let label_gap = 10.0 * s;
        let shows_kinds = rows
            .iter()
            .any(|r| matches!(r, ListRow::Task(row) if row.kind.is_some()));
        let kind_col_w = if shows_kinds {
            let ts = self.ts();
            TaskKind::ALL
                .into_iter()
                .map(|kind| ts.measure(kind.id(), FontStyle::UiSmall))
                .fold(0.0, f32::max)
                + 10.0 * s
        } else {
            0.0
        };

        for (vis_i, item) in rows[range].iter().enumerate() {
            let ry = (list_y + vis_i as f32 * pitch).round();
            let rect = Rect::new(x0, ry, content_w, row_h);
            let hover = allow_hover && self.hovered(rect);
            let row = match item {
                ListRow::Project { index, name, count } => {
                    if hover {
                        l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.hover_bg));
                    }
                    hits.push(HitBox {
                        rect,
                        hit: Hit::DashboardProject(*index),
                        tooltip: Some(format!("Ver las tareas de {name}")),
                    });
                    let count_text = count.to_string();
                    let ts = self.ts();
                    let count_w = ts.measure(&count_text, FontStyle::UiSmall);
                    let name_x = rect.x + 12.0 * s;
                    let max_right = rect.right() - right_pad;
                    let avail = (max_right - name_x).max(0.0);
                    let count_gap = 8.0 * s;
                    let name_max_w = (avail - count_w - count_gap).max(0.0);
                    let drawn_name_w = if name_max_w > 0.0 {
                        l.text(
                            ts,
                            name,
                            name_x,
                            (rect.y + (rect.h - bold_lh) / 2.0 + bold_a).round(),
                            FontStyle::UiBold,
                            c(if hover { t.text_bright } else { t.text }),
                            name_max_w,
                        )
                    } else {
                        0.0
                    };
                    let count_x = name_x + drawn_name_w + count_gap;
                    let count_avail = (max_right - count_x).max(0.0);
                    if count_avail >= count_w.min(8.0 * s) {
                        l.text(
                            ts,
                            &count_text,
                            count_x,
                            (rect.y + (rect.h - small_lh) / 2.0 + small_a).round(),
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            count_avail,
                        );
                    }
                    continue;
                }
                ListRow::Section { label, count } => {
                    let ts = self.ts();
                    let (label_a, label_lh) = ts.ui_line(FontStyle::UiSmallBold);
                    let baseline = (rect.bottom() - 4.0 * s - label_lh + label_a).round();
                    let label_x = rect.x + 14.0 * s - dot_d / 2.0;
                    let max_right = rect.right() - right_pad;
                    let count_text = count.to_string();
                    let count_gap = 8.0 * s;
                    let count_w = ts.measure(&count_text, FontStyle::UiSmall);
                    let label_max_w = (max_right - label_x - count_w - count_gap).max(0.0);
                    if label_max_w > 0.0 {
                        let label_w = l.text(
                            ts,
                            label,
                            label_x,
                            baseline,
                            FontStyle::UiSmallBold,
                            c(t.text_dim),
                            label_max_w,
                        );
                        l.text(
                            ts,
                            &count_text,
                            label_x + label_w + count_gap,
                            baseline,
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            count_w + 1.0,
                        );
                    }
                    continue;
                }
                ListRow::Task(row) => row,
            };
            if row.selected {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.active_bg));
            } else if hover {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.hover_bg));
            }
            hits.push(HitBox {
                rect,
                hit: Hit::TaskRow(row.id),
                tooltip: None,
            });

            let (dot_color, status_label, status_color) =
                task_row_status(row.status, row.live, row.flags, &t);

            self.dot(
                l,
                rect.x + 14.0 * s,
                rect.y + rect.h / 2.0,
                dot_d,
                dot_color,
                None,
            );

            let kind_x = rect.x + 28.0 * s;
            let left_start = kind_x + kind_col_w;
            let title_baseline = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();
            let meta_baseline = (rect.y + (rect.h - small_lh) / 2.0 + small_a).round();
            let title_color = if row.selected || hover {
                c(t.text_bright)
            } else {
                c(t.text)
            };

            let ts = self.ts();
            if let Some(kind) = row.kind {
                l.text(
                    ts,
                    kind.id(),
                    kind_x,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(kind_color(kind, &t)),
                    kind_col_w,
                );
            }
            let age_w = ts.measure(&row.age, FontStyle::UiSmall);
            let pr_w = row
                .pr
                .as_ref()
                .map_or(0.0, |(p, _)| ts.measure(p, FontStyle::UiSmall));
            let git_w = if row.git.is_empty() {
                0.0
            } else {
                ts.measure(&row.git, FontStyle::UiSmall)
            };
            let branch_max_w = (rect.w * 0.24).clamp(64.0 * s, 200.0 * s);
            let branch_w = ts
                .measure(&row.branch, FontStyle::UiSmall)
                .min(branch_max_w);
            let label_w = ts.measure(&status_label, FontStyle::UiSmall);

            let mut rx = rect.right() - right_pad;
            let min_left_end = left_start + 120.0 * s;

            if rx - age_w > min_left_end {
                let ax = rx - age_w;
                l.text(
                    ts,
                    &row.age,
                    ax,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    age_w + 1.0,
                );
                rx = ax - meta_gap;
            }
            if let Some((pr, pr_color)) = &row.pr
                && rx - pr_w > min_left_end
            {
                let px = rx - pr_w;
                l.text(
                    ts,
                    pr,
                    px,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(*pr_color),
                    pr_w + 1.0,
                );
                rx = px - meta_gap;
            }
            if !row.git.is_empty() && rx - git_w > min_left_end {
                let gx = rx - git_w;
                l.text(
                    ts,
                    &row.git,
                    gx,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(t.text),
                    git_w + 1.0,
                );
                rx = gx - meta_gap;
            }
            if rx - branch_w > min_left_end {
                let bx = rx - branch_w;
                l.text(
                    ts,
                    &row.branch,
                    bx,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    branch_max_w,
                );
                rx = bx - meta_gap;
            }

            let left_end = rx.max(left_start);
            let left_avail = (left_end - left_start).max(0.0);
            let label_reserve = label_w.min((left_avail - 60.0 * s).max(0.0));
            let title_max_w = (left_avail - label_reserve - label_gap).max(0.0);
            let drawn_title_w = if title_max_w > 0.0 {
                l.text(
                    ts,
                    &row.title,
                    left_start,
                    title_baseline,
                    FontStyle::Ui,
                    title_color,
                    title_max_w,
                )
            } else {
                0.0
            };
            let label_x = left_start + drawn_title_w + label_gap;
            let label_avail = (left_end - label_x).max(0.0);
            if label_avail > 8.0 * s {
                let drawn_label_w = l.text(
                    ts,
                    &status_label,
                    label_x,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(status_color),
                    label_avail,
                );
                if row.by_agent {
                    let origin_w = ts.measure(BY_AGENT_ROW_LABEL, FontStyle::UiSmall);
                    let origin_x = label_x + drawn_label_w + label_gap;
                    if origin_x + origin_w <= left_end {
                        l.text(
                            ts,
                            BY_AGENT_ROW_LABEL,
                            origin_x,
                            meta_baseline,
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            origin_w + 1.0,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn draw_task_detail(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        main: Rect,
        id: TaskId,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));

        let launching = self.is_launching(id);
        let creating_pr = self.is_creating_pr(id);
        let merging = self.merge_ops.is_merging(id);
        let closing = self.is_closing(id);
        let busy = launching || creating_pr || merging || closing;
        let missing_worktree = self.task_list.is_missing(id);
        let finish_armed = self.finish_armed(id);
        let now = unix_now();
        let pr_status = self.pr_states.get(id);
        let need = pr_status.and_then(PrStatus::need);
        let pr_closed = pr_status.is_some_and(|p| p.phase == PrPhase::Closed);
        let verify_phase = self.verify.runs.phase(id);
        let verify_tree = self.tree_state(id);
        let verify_attempts = self.config.tasks.verify_attempts as u32;
        let Some((
            title,
            sections,
            status,
            live,
            discarded,
            ready,
            subagents,
            proposal,
            verify,
            meta,
            conversations,
            buttons,
        )) = self
            .session
            .active_workspace()
            .and_then(|ws| {
                let commands = self.projects.commands(&ws.root).map(<[_]>::len);
                ws.tasks
                    .iter()
                    .find(|task| task.id == id)
                    .map(|task| (task, ws.root.as_path(), commands))
            })
            .map(|(task, root, commands)| {
                let git = self.task_git(task, root);
                let verify_input = VerifyInput {
                    phase: (!task.is_closed())
                        .then_some(verify_phase.as_ref())
                        .flatten(),
                    verification: task.verification.as_ref(),
                    tree: (!task.is_closed()).then_some(verify_tree).flatten(),
                    commands,
                    projects_error: self.projects.error().is_some(),
                    ready: task.ready.is_some(),
                    failures: task.verify_failures,
                    attempts: verify_attempts,
                };
                let ci_input = self.ci_input(task);
                let reviewer_input = self.reviewer_input(task);
                let conversations = task
                    .recent_conversations()
                    .into_iter()
                    .map(|conv| {
                        let open = self
                            .conversation_pane(task, &conv.agent, &conv.session)
                            .is_some();
                        DetailConversation {
                            label: conversation_label(conv),
                            right: if open {
                                CONVERSATION_OPEN_LABEL.into()
                            } else {
                                format_age(conv.last_used, now)
                            },
                            open,
                        }
                    })
                    .collect::<Vec<_>>();
                (
                    task.title.clone(),
                    detail_sections(
                        task,
                        git,
                        Some(&verify_input),
                        Some(&ci_input),
                        Some(&reviewer_input),
                    ),
                    task.status,
                    self.task_live_status(task),
                    is_discarded(task),
                    task.ready.is_some(),
                    self.task_subagents(task),
                    task.proposal.as_ref().map(|p| p.created),
                    merge_badge(verify_badge(&verify_input), reviewer_badge(&reviewer_input)),
                    detail_meta(task, pr_status, now, &t),
                    conversations,
                    task_detail_buttons(
                        task,
                        missing_worktree,
                        busy,
                        finish_armed,
                        offers_merge(task, pr_status, merging),
                        DetailActions {
                            verify: verify_actions(&verify_input),
                            reviewer: reviewer_actions(&reviewer_input),
                            ci_send: can_send_ci(&ci_input),
                        },
                        &self.keymap,
                    ),
                )
            })
        else {
            return;
        };

        let (_, status_label, status_color) = task_row_status(
            status,
            live,
            RowStatusFlags {
                launching,
                creating_pr,
                merging,
                closing,
                missing_worktree,
                pending_delete: false,
                discarded,
                ready,
                need,
                pr_closed,
                subagents,
                proposal: proposal.is_some(),
                verify,
            },
            &t,
        );
        let pad_x = (24.0 * s).min((main.w * 0.1).max(8.0 * s));
        let pad_y = 24.0 * s;
        let col_w = (main.w - 2.0 * pad_x).min(560.0 * s).max(1.0);
        let col_x = (main.x + (main.w - col_w) / 2.0).round();

        let (bold_a, bold_lh, ui_a, ui_lh, small_a, small_lh, lines, label_ws) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let lines = detail_text(&sections, col_w, |line| ts.measure(line, FontStyle::Ui));
            let label_ws: Vec<f32> = buttons
                .iter()
                .map(|b| ts.measure(&b.label, FontStyle::Ui))
                .collect();
            (ba, blh, ua, ulh, sa, slh, lines, label_ws)
        };

        let meta_gap = 8.0 * s;
        let meta_h = small_lh.max(14.0 * s);
        let desc_top_gap = 16.0 * s;
        let desc_step = ui_lh + 4.0 * s;
        let summary_label_gap = 4.0 * s;
        let summary_header_h = small_lh + summary_label_gap;
        let btn_h = (ui_lh + 10.0 * s).round();
        let btn_pad_x = 12.0 * s;
        let btn_gap = 10.0 * s;
        let btn_ws: Vec<f32> = label_ws
            .iter()
            .map(|w| (w + 2.0 * btn_pad_x).min(col_w).round())
            .collect();
        let btn_slots = flow_buttons(&btn_ws, btn_gap, col_w);
        let footer_h = if let Some(&(last_row, _)) = btn_slots.last() {
            btn_h + last_row as f32 * (btn_h + btn_gap)
        } else if launching {
            ui_lh
        } else {
            0.0
        };
        let footer_gap = if footer_h > 0.0 { 20.0 * s } else { 0.0 };

        let fixed_h = bold_lh + meta_gap + meta_h + footer_gap + footer_h;
        let conv_total = conversations.len();
        let conv_row_h = (btn_h - 4.0 * s).round();
        let conv_row_gap = 2.0 * s;
        let conv_step = conv_row_h + conv_row_gap;
        let conv_chrome_h = desc_top_gap + summary_header_h;
        let older_gap = 4.0 * s;
        let older_h = older_gap + small_lh;
        let conv_min_h = if conv_total > 0 {
            conv_chrome_h + conv_row_h + if conv_total > 1 { older_h } else { 0.0 }
        } else {
            0.0
        };
        let room_in = |area: Rect| (area.h - 2.0 * pad_y - fixed_h).max(0.0);
        let capacity_in = |area: Rect| {
            detail_capacity(
                lines.len(),
                room_in(area),
                conv_min_h,
                desc_top_gap,
                desc_step,
            )
        };
        let text_fits = capacity_in(main).0 == lines.len();
        let area = detail_area(main, text_fits, toast_reserve(ui_lh, s));
        let room_h = room_in(area);
        let (capacity, shows_conversations) = capacity_in(area);
        let text_rows =
            self.task_list
                .detail_rows((id, proposal), lines.len(), capacity, desc_step);
        let text_h = if text_rows.is_empty() {
            0.0
        } else {
            text_rows.len() as f32 * desc_step - 4.0 * s
        };
        let text_block_h = if text_rows.is_empty() {
            0.0
        } else {
            desc_top_gap + text_h
        };
        let conv_avail_h = (room_h - text_block_h).max(0.0);
        let room_rows = if conv_total == 0 {
            0
        } else if conv_total <= MAX_CONVERSATION_ROWS
            && conv_avail_h
                >= conv_chrome_h
                    + conv_total as f32 * conv_row_h
                    + (conv_total - 1) as f32 * conv_row_gap
        {
            conv_total
        } else {
            let rows_h = (conv_avail_h - conv_chrome_h - older_h).max(0.0);
            if rows_h >= conv_row_h {
                1 + ((rows_h - conv_row_h) / conv_step).floor() as usize
            } else {
                0
            }
        };
        let conv_n = if shows_conversations {
            conversation_rows(conv_total, room_rows)
        } else {
            0
        };
        let hidden_convs = conv_total.saturating_sub(conv_n);
        let conv_block_h = if conv_n == 0 {
            0.0
        } else {
            conv_chrome_h
                + conv_n as f32 * conv_row_h
                + (conv_n - 1) as f32 * conv_row_gap
                + if hidden_convs > 0 { older_h } else { 0.0 }
        };
        let total_h = fixed_h + text_block_h + conv_block_h;
        let mut y = (area.y + ((area.h - total_h) / 2.0).max(0.0)).round();

        {
            let ts = self.ts();
            l.text(
                ts,
                &title,
                col_x,
                (y + bold_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                col_w,
            );
        }
        y += bold_lh + meta_gap;

        self.dot(
            l,
            col_x + 4.0 * s,
            y + meta_h / 2.0,
            7.0 * s,
            status_color,
            None,
        );
        let status_x = col_x + 14.0 * s;
        let meta_baseline = (y + (meta_h - small_lh) / 2.0 + small_a).round();
        {
            let ts = self.ts();
            let drawn_status = l.text(
                ts,
                &status_label,
                status_x,
                meta_baseline,
                FontStyle::UiSmall,
                c(status_color),
                (col_x + col_w - status_x).max(0.0),
            );
            if let Some(meta) = &meta {
                let sep_x = status_x + drawn_status;
                let meta_avail = (col_x + col_w - sep_x).max(0.0);
                if meta_avail > 12.0 * s {
                    let meta_text = format!("  ·  {meta}");
                    l.text(
                        ts,
                        &meta_text,
                        sep_x,
                        meta_baseline,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        meta_avail,
                    );
                }
            }
        }
        y += meta_h;

        let allow_hover =
            self.settings.is_none() && self.shortcuts.is_none() && self.picker.is_none();
        if !text_rows.is_empty() {
            y += desc_top_gap;
            for (i, line) in lines[text_rows.clone()].iter().enumerate() {
                if line.text.is_empty() {
                    continue;
                }
                let row_y = (y + i as f32 * desc_step).round();
                if let Some(hit) = &line.hit {
                    let row_rect = Rect::new(col_x, row_y, col_w, desc_step);
                    if allow_hover && self.hovered(row_rect) {
                        l.rounded(
                            row_rect.x,
                            row_rect.y,
                            row_rect.w,
                            row_rect.h,
                            6.0 * s,
                            c(t.hover_bg),
                        );
                    }
                    hits.push(HitBox {
                        rect: row_rect,
                        hit: hit.clone(),
                        tooltip: Some(CHECK_OPEN_TIP.into()),
                    });
                }
                let (style, color, baseline) = match line.kind {
                    DetailLineKind::Label => (
                        FontStyle::UiSmall,
                        t.text_dim,
                        (ui_lh - small_lh) / 2.0 + small_a,
                    ),
                    DetailLineKind::Body => (FontStyle::Ui, t.text, ui_a),
                    DetailLineKind::Dim => (FontStyle::Ui, t.text_dim, ui_a),
                    DetailLineKind::Good => (FontStyle::Ui, t.done, ui_a),
                    DetailLineKind::Bad => (FontStyle::Ui, t.blocked, ui_a),
                };
                let ts = self.ts();
                l.text(
                    ts,
                    &line.text,
                    col_x,
                    (y + i as f32 * desc_step + baseline).round(),
                    style,
                    c(color),
                    col_w,
                );
            }
            if let Some((thumb_y, thumb_h)) =
                detail_thumb(text_h, &text_rows, lines.len(), SCROLLBAR_MIN_H * s)
            {
                let bar_w = SCROLLBAR_W * s;
                let bar_x = (col_x + col_w + SCROLLBAR_MARGIN * s).min(main.right() - bar_w);
                l.rounded(
                    bar_x.round(),
                    (y + thumb_y).round(),
                    bar_w,
                    thumb_h.round(),
                    bar_w / 2.0,
                    ca(t.text_dim, 0.6),
                );
            }
            y += text_h;
        }

        let closed = status == TaskStatus::Closed;
        if conv_n > 0 {
            y += desc_top_gap;
            {
                let ts = self.ts();
                l.text(
                    ts,
                    CONVERSATIONS_LABEL,
                    col_x,
                    (y + small_a).round(),
                    FontStyle::UiSmall,
                    if closed {
                        ca(t.text_dim, 0.65)
                    } else {
                        c(t.text_dim)
                    },
                    col_w,
                );
            }
            y += summary_header_h;
            let conv_pad_x = 8.0 * s;
            for (i, conv) in conversations.iter().take(conv_n).enumerate() {
                let row_rect = Rect::new(col_x, y.round(), col_w, conv_row_h);
                let hover = !closed && allow_hover && self.hovered(row_rect);
                if hover {
                    l.rounded(
                        row_rect.x,
                        row_rect.y,
                        row_rect.w,
                        row_rect.h,
                        6.0 * s,
                        c(t.hover_bg),
                    );
                }
                let left_color = if closed {
                    ca(t.text_dim, 0.65)
                } else if hover {
                    c(t.text_bright)
                } else {
                    c(t.text)
                };
                let right_color = if closed {
                    ca(t.text_dim, 0.65)
                } else if conv.open {
                    c(t.accent)
                } else {
                    c(t.text_dim)
                };
                let left_baseline = (row_rect.y + (row_rect.h - ui_lh) / 2.0 + ui_a).round();
                let right_baseline = (row_rect.y + (row_rect.h - small_lh) / 2.0 + small_a).round();
                {
                    let ts = self.ts();
                    let right_w = ts.measure(&conv.right, FontStyle::UiSmall);
                    let right_x =
                        (row_rect.right() - conv_pad_x - right_w).max(row_rect.x + conv_pad_x);
                    let left_x = row_rect.x + conv_pad_x;
                    let left_max = (right_x - 10.0 * s - left_x).max(0.0);
                    if left_max > 0.0 {
                        l.text(
                            ts,
                            &conv.label,
                            left_x,
                            left_baseline,
                            FontStyle::Ui,
                            left_color,
                            left_max,
                        );
                    }
                    let right_max = (row_rect.right() - conv_pad_x - right_x).max(0.0);
                    if right_max > 0.0 {
                        l.text(
                            ts,
                            &conv.right,
                            right_x,
                            right_baseline,
                            FontStyle::UiSmall,
                            right_color,
                            right_max,
                        );
                    }
                }
                if !closed {
                    hits.push(HitBox {
                        rect: row_rect,
                        hit: Hit::TaskConversation { id, index: i },
                        tooltip: Some(
                            if conv.open {
                                CONVERSATION_OPEN_TIP
                            } else {
                                CONVERSATION_RESUME_TIP
                            }
                            .into(),
                        ),
                    });
                }
                y += conv_row_h;
                if i + 1 < conv_n {
                    y += conv_row_gap;
                }
            }
            if hidden_convs > 0 {
                y += older_gap;
                let older = older_label(hidden_convs);
                let ts = self.ts();
                l.text(
                    ts,
                    &older,
                    col_x,
                    (y + small_a).round(),
                    FontStyle::UiSmall,
                    if closed {
                        ca(t.text_dim, 0.65)
                    } else {
                        c(t.text_dim)
                    },
                    col_w,
                );
                y += small_lh;
            }
        }

        y = detail_footer_top(y + footer_gap, main, footer_h);
        if !buttons.is_empty() {
            for (i, button) in buttons.into_iter().enumerate() {
                let (row, dx) = btn_slots[i];
                let rect = Rect::new(
                    (col_x + dx).round(),
                    (y + row as f32 * (btn_h + btn_gap)).round(),
                    btn_ws[i],
                    btn_h,
                );
                let hover = allow_hover && self.hovered(rect);
                let finish = matches!(button.hit, Hit::TaskFinish(_));
                let (bg, border, fg) = if finish && finish_armed {
                    (
                        ca(t.blocked, if hover { 0.24 } else { 0.14 }),
                        ca(t.blocked, if hover { 0.85 } else { 0.55 }),
                        c(t.blocked),
                    )
                } else if i == 0 && !finish {
                    (
                        ca(t.accent, if hover { 0.24 } else { 0.14 }),
                        ca(t.accent, if hover { 0.85 } else { 0.55 }),
                        c(if hover { t.text_bright } else { t.accent }),
                    )
                } else {
                    (
                        c(if hover { t.hover_bg } else { t.active_bg }),
                        ca(t.text_dim, if hover { 0.45 } else { 0.25 }),
                        c(if hover { t.text_bright } else { t.text }),
                    )
                };
                l.bordered(rect.x, rect.y, rect.w, rect.h, 7.0 * s, bg, 1.0 * s, border);
                let label_max = (rect.w - 16.0 * s).max(1.0);
                let label_x = rect.x + (rect.w - label_ws[i].min(label_max)) / 2.0;
                let ts = self.ts();
                l.text(
                    ts,
                    &button.label,
                    label_x,
                    (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round(),
                    FontStyle::Ui,
                    fg,
                    label_max,
                );
                hits.push(HitBox {
                    rect,
                    hit: button.hit,
                    tooltip: Some(button.tooltip),
                });
            }
        } else if launching {
            let ts = self.ts();
            l.text(
                ts,
                LAUNCHING_DETAIL_TEXT,
                col_x,
                (y + ui_a).round(),
                FontStyle::Ui,
                c(t.text_dim),
                col_w,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::collections::{BTreeMap, HashMap};
    use std::path::PathBuf;

    use hw_core::git_status::GitStatus;
    use hw_core::theme::Theme;
    use hw_core::{
        AgentStatus, Conversation, DEFAULT_PROFILE, PaneId, PaneTree, PrChecks, PrInfo, PrNeed,
        PrPhase, PrStatus, Proposal, Rect, Session, SplitDir, Tab, TabId, Task, TaskId, TaskKind,
        TaskOutcome, TaskStatus,
    };

    use super::{
        CLOSING_LABEL, CREATING_PR_LABEL, DetailActions, DetailButton, DetailLineKind, Hit,
        LAUNCHING_LABEL, ListRow, MERGING_LABEL, MISSING_WORKTREE_LABEL, PENDING_DELETE_LABEL,
        READY_LABEL, RowStatusFlags, build_list_rows, conversation_label, conversation_rows,
        dashboard_summary, detail_area, detail_capacity, detail_footer_top, detail_meta,
        detail_sections, detail_text, detail_thumb, flow_buttons, format_age, is_discarded,
        kind_color, list_header_buttons, main_tab_subagents, older_label, pending_section_label,
        pr_column, reveal_range, row_place, task_age, task_detail_buttons, task_new_tab_tooltip,
        task_place, task_row_status, task_status_badge, wrap_words,
    };
    use crate::keys::Keymap;
    use crate::reviewer_view::{ReviewerActions, ReviewerInput, reviewer_actions};
    use crate::verify::VerifyPhase;
    use crate::verify_view::{VerifyActions, VerifyBadge, VerifyInput, verify_badge};
    use crate::view::overlays::toast_reserve;

    const NO_VERIFY: DetailActions = DetailActions {
        verify: VerifyActions {
            run: false,
            skip: false,
            log: false,
            configure: false,
        },
        reviewer: ReviewerActions {
            run: false,
            stop: false,
            skip: None,
        },
        ci_send: false,
    };

    fn only_verify(verify: VerifyActions) -> DetailActions {
        DetailActions {
            verify,
            reviewer: NO_VERIFY.reviewer,
            ci_send: false,
        }
    }

    fn only_reviewer(reviewer: ReviewerActions) -> DetailActions {
        DetailActions {
            verify: NO_VERIFY.verify,
            reviewer,
            ci_send: false,
        }
    }

    #[test]
    fn antiguedad_cubre_todos_los_cortes_y_futuro() {
        let base = 10_000;
        assert_eq!(format_age(base, base), "ahora");
        assert_eq!(format_age(base, base + 59), "ahora");
        assert_eq!(format_age(base, base + 60), "hace 1 min");
        assert_eq!(format_age(base, base + 59 * 60), "hace 59 min");
        assert_eq!(format_age(base, base + 59 * 60 + 59), "hace 59 min");
        assert_eq!(format_age(base, base + 3600), "hace 1 h");
        assert_eq!(format_age(base, base + 23 * 3600), "hace 23 h");
        assert_eq!(format_age(base, base + 86_399), "hace 23 h");
        assert_eq!(format_age(base, base + 86_400), "hace 1 d");
        assert_eq!(format_age(base, base + 3 * 86_400), "hace 3 d");
        assert_eq!(format_age(base + 120, base), "ahora");
    }

    #[test]
    fn etiqueta_y_color_segun_estado_vivo_y_de_tarea() {
        let theme = Theme::one_dark();

        assert_eq!(
            task_status_badge(
                TaskStatus::Pending,
                Some(AgentStatus::Blocked),
                false,
                None,
                false,
                None,
                &theme
            ),
            ("necesita input", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                None,
                false,
                None,
                &theme
            ),
            ("listo", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                false,
                None,
                false,
                None,
                &theme
            ),
            ("trabajando", theme.working)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Idle),
                false,
                None,
                false,
                None,
                &theme
            ),
            ("en reposo", theme.idle)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Active, None, false, None, false, None, &theme),
            ("en reposo", theme.idle)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                Some(AgentStatus::Idle),
                false,
                None,
                false,
                None,
                &theme
            ),
            ("con PR", theme.accent)
        );
        assert_eq!(
            task_status_badge(TaskStatus::WithPr, None, false, None, false, None, &theme),
            ("con PR", theme.accent)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Pending,
                Some(AgentStatus::Idle),
                false,
                None,
                false,
                None,
                &theme
            ),
            ("pendiente", theme.text_dim)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Pending, None, false, None, false, None, &theme),
            ("pendiente", theme.text_dim)
        );

        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Blocked),
                true,
                None,
                false,
                None,
                &theme
            ),
            ("necesita input", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                true,
                None,
                false,
                None,
                &theme
            ),
            ("trabajando", theme.working)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::DoneUnseen),
                true,
                None,
                false,
                None,
                &theme
            ),
            (READY_LABEL, theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Idle),
                true,
                None,
                false,
                None,
                &theme
            ),
            (READY_LABEL, theme.done)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Active, None, true, None, false, None, &theme),
            (READY_LABEL, theme.done)
        );
        assert_eq!(
            task_status_badge(TaskStatus::WithPr, None, true, None, false, None, &theme),
            (READY_LABEL, theme.done)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Closed, None, true, None, false, None, &theme),
            ("terminada", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Closed,
                Some(AgentStatus::Idle),
                true,
                None,
                false,
                None,
                &theme
            ),
            ("terminada", theme.done)
        );

        assert_eq!(
            task_row_status(
                TaskStatus::Pending,
                None,
                RowStatusFlags {
                    pending_delete: true,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.text_dim,
                Cow::Borrowed(PENDING_DELETE_LABEL),
                theme.blocked
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Pending,
                None,
                RowStatusFlags {
                    launching: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(LAUNCHING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Pending,
                None,
                RowStatusFlags {
                    launching: true,
                    pending_delete: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(LAUNCHING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Idle),
                RowStatusFlags {
                    creating_pr: true,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.working,
                Cow::Borrowed(CREATING_PR_LABEL),
                theme.working
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                Some(AgentStatus::Blocked),
                RowStatusFlags {
                    closing: true,
                    pending_delete: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(CLOSING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                None,
                RowStatusFlags {
                    creating_pr: true,
                    closing: true,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.working,
                Cow::Borrowed(CREATING_PR_LABEL),
                theme.working
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                Some(AgentStatus::Blocked),
                RowStatusFlags {
                    merging: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(MERGING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                None,
                RowStatusFlags {
                    creating_pr: true,
                    merging: true,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.working,
                Cow::Borrowed(CREATING_PR_LABEL),
                theme.working
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                None,
                RowStatusFlags {
                    merging: true,
                    closing: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(MERGING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    missing_worktree: true,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.blocked,
                Cow::Borrowed(MISSING_WORKTREE_LABEL),
                theme.blocked
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    launching: true,
                    missing_worktree: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(LAUNCHING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                None,
                RowStatusFlags {
                    closing: true,
                    missing_worktree: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed(CLOSING_LABEL), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags::default(),
                &theme
            ),
            (theme.working, Cow::Borrowed("trabajando"), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Idle),
                RowStatusFlags {
                    ready: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.done, Cow::Borrowed(READY_LABEL), theme.done)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                None,
                RowStatusFlags {
                    missing_worktree: true,
                    ready: true,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.blocked,
                Cow::Borrowed(MISSING_WORKTREE_LABEL),
                theme.blocked
            )
        );
    }

    fn labels_and_hits(buttons: Vec<DetailButton>) -> Vec<(String, Hit)> {
        buttons.into_iter().map(|b| (b.label, b.hit)).collect()
    }

    fn expected<const N: usize>(buttons: [(&str, Hit); N]) -> Vec<(String, Hit)> {
        buttons
            .into_iter()
            .map(|(label, hit)| (label.to_string(), hit))
            .collect()
    }

    fn launched_task(id: u64, status: TaskStatus) -> Task {
        let mut task = Task::new(TaskId(id), "Activa".into(), String::new(), 20);
        task.status = status;
        task.worktree = Some(PathBuf::from("/tmp/wt/activa"));
        task.branch = Some("hw/activa".into());
        task
    }

    #[test]
    fn botones_de_detalle_para_pendiente_lanzada_y_sin_worktree() {
        let km = Keymap::new(&BTreeMap::new());
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &pending, false, false, false, false, NO_VERIFY, &km
            )),
            expected([
                (
                    "Lanzar",
                    Hit::TaskLaunch {
                        id: TaskId(1),
                        prompt: true,
                    }
                ),
                (
                    "Lanzar sin prompt",
                    Hit::TaskLaunch {
                        id: TaskId(1),
                        prompt: false,
                    }
                ),
                ("Editar", Hit::TaskEdit(TaskId(1))),
                ("Refinar", Hit::TaskRefine(TaskId(1))),
                ("Terminar", Hit::TaskFinish(TaskId(1))),
            ])
        );
        assert!(
            task_detail_buttons(&pending, false, true, false, false, NO_VERIFY, &km).is_empty()
        );

        let active = launched_task(2, TaskStatus::Active);
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &active, false, false, false, false, NO_VERIFY, &km
            )),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(TaskId(2))),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(TaskId(2))),
                ("Terminar", Hit::TaskFinish(TaskId(2))),
            ])
        );
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &active, false, false, false, true, NO_VERIFY, &km
            )),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(TaskId(2))),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(TaskId(2))),
                ("Aprobar y mergear", Hit::TaskMerge(TaskId(2))),
                ("Terminar", Hit::TaskFinish(TaskId(2))),
            ])
        );
        assert!(task_detail_buttons(&active, true, true, false, false, NO_VERIFY, &km).is_empty());

        for status in [TaskStatus::Active, TaskStatus::WithPr] {
            assert_eq!(
                labels_and_hits(task_detail_buttons(
                    &launched_task(2, status),
                    true,
                    false,
                    false,
                    true,
                    NO_VERIFY,
                    &km
                )),
                expected([
                    ("Relanzar", Hit::TaskRelaunch(TaskId(2))),
                    ("Terminar", Hit::TaskFinish(TaskId(2))),
                ])
            );
        }
        assert_eq!(
            task_detail_buttons(&active, false, false, true, false, NO_VERIFY, &km)
                .last()
                .map(|b| b.label.as_str()),
            Some("¿Terminar?")
        );

        let mut closed = launched_task(2, TaskStatus::Closed);
        assert!(task_detail_buttons(&closed, true, false, false, false, NO_VERIFY, &km).is_empty());
        closed.pr = Some(PrInfo {
            number: 12,
            url: "https://example.invalid/pr/12".into(),
        });
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &closed, false, false, false, true, NO_VERIFY, &km
            )),
            expected([("Abrir PR", Hit::TaskOpenPr(TaskId(2)))])
        );
    }

    #[test]
    fn encabezado_alterna_entre_terminadas_y_abiertas() {
        let labels = |dashboard, show, open, finished| -> Vec<String> {
            list_header_buttons(dashboard, show, open, finished, 0, None, 0)
                .into_iter()
                .map(|b| b.label)
                .collect()
        };
        assert_eq!(
            labels(false, false, 4, 3),
            ["Terminadas (3)", "+ Nueva tarea", "Terminales"]
        );
        assert_eq!(labels(false, false, 4, 0)[0], "Terminadas");
        assert_eq!(labels(false, true, 4, 3)[0], "Abiertas (4)");

        assert_eq!(
            labels(true, false, 4, 3),
            ["Terminadas (3)", "+ Nueva tarea"]
        );
        assert_eq!(labels(true, false, 4, 0), ["Terminadas", "+ Nueva tarea"]);
        assert_eq!(labels(true, true, 4, 3), ["Abiertas (4)", "+ Nueva tarea"]);
        assert_eq!(labels(true, true, 0, 3), ["Abiertas", "+ Nueva tarea"]);
    }

    #[test]
    fn encabezado_filtra_por_tipo_si_hay_pendientes_o_filtro_activo() {
        let first = |show_finished, pending, filter| {
            let button =
                list_header_buttons(false, show_finished, 4, 3, pending, filter, 0).remove(0);
            (button.label, button.hit)
        };
        let filter_button = |label: &str| (label.to_string(), Hit::TaskKindFilter);
        assert_eq!(first(false, 2, None), filter_button("Tipo: todas"));
        for (kind, label) in [
            (TaskKind::Idea, "Tipo: ideas"),
            (TaskKind::Feature, "Tipo: features"),
            (TaskKind::Fix, "Tipo: fixes"),
        ] {
            assert_eq!(first(false, 2, Some(kind)), filter_button(label));
            assert_eq!(first(false, 0, Some(kind)), filter_button(label));
        }
        assert_eq!(first(false, 0, None).1, Hit::TaskListMode);
        assert_eq!(first(true, 2, None).1, Hit::TaskListMode);
        assert_eq!(first(true, 2, Some(TaskKind::Fix)).1, Hit::TaskListMode);
    }

    #[test]
    fn encabezado_muestra_comandos_detectados_por_revisar() {
        let none = list_header_buttons(false, false, 4, 3, 2, None, 0);
        assert!(!none.iter().any(|b| b.hit == Hit::ProjectChecks));

        let one = list_header_buttons(false, false, 4, 3, 2, None, 1);
        assert_eq!(one[0].hit, Hit::ProjectChecks);
        assert_eq!(one[0].label, "1 comando detectado · Revisar");
        assert_eq!(
            one[0].tooltip,
            "Elige qué comandos comprueban las tareas de este proyecto"
        );
        assert_eq!(one[1].hit, Hit::TaskKindFilter);

        let three = list_header_buttons(false, false, 4, 3, 0, None, 3);
        assert_eq!(three[0].hit, Hit::ProjectChecks);
        assert_eq!(three[0].label, "3 comandos detectados · Revisar");
        assert_eq!(
            three[0].tooltip,
            "Elige qué comandos comprueban las tareas de este proyecto"
        );
        assert_eq!(three[1].hit, Hit::TaskListMode);

        let in_dashboard = list_header_buttons(true, false, 4, 3, 2, None, 3);
        assert!(!in_dashboard.iter().any(|b| b.hit == Hit::ProjectChecks));

        let in_finished = list_header_buttons(false, true, 4, 3, 2, None, 3);
        assert!(!in_finished.iter().any(|b| b.hit == Hit::ProjectChecks));
    }

    #[test]
    fn el_tipo_tiene_color_propio_y_abre_los_metadatos_de_la_ficha() {
        let theme = Theme::one_dark();
        assert_eq!(
            TaskKind::ALL.map(|kind| kind_color(kind, &theme)),
            [theme.text_dim, theme.accent, theme.ansi[5]]
        );

        let mut pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        pending.kind = Some(TaskKind::Idea);
        assert_eq!(
            detail_meta(&pending, None, 7200, &theme).as_deref(),
            Some("Idea")
        );
        let mut active = launched_task(2, TaskStatus::Active);
        active.kind = Some(TaskKind::Fix);
        assert_eq!(
            detail_meta(&active, None, 7200, &theme).as_deref(),
            Some("Fix  ·  hw/activa  ·  /tmp/wt/activa")
        );
    }

    #[test]
    fn construccion_de_filas_agrupadas_y_rango_a_revelar() {
        let groups = vec![
            (0, "Alpha".to_string(), vec![TaskId(1), TaskId(2)]),
            (1, "Vacio".to_string(), vec![]),
            (2, "Beta".to_string(), vec![TaskId(3)]),
        ];
        let grouped = build_list_rows(groups.clone(), true, None, |_| false);
        assert_eq!(
            grouped,
            vec![
                ListRow::Project {
                    index: 0,
                    name: "Alpha".to_string(),
                    count: 2,
                },
                ListRow::Task(TaskId(1)),
                ListRow::Task(TaskId(2)),
                ListRow::Project {
                    index: 2,
                    name: "Beta".to_string(),
                    count: 1,
                },
                ListRow::Task(TaskId(3)),
            ]
        );

        assert_eq!(reveal_range(&grouped, |&id| id == TaskId(1)), Some((0, 1)));
        assert_eq!(reveal_range(&grouped, |&id| id == TaskId(2)), Some((2, 2)));
        assert_eq!(reveal_range(&grouped, |&id| id == TaskId(3)), Some((3, 4)));
        assert_eq!(reveal_range(&grouped, |&id| id == TaskId(99)), None);

        let flat = build_list_rows(groups, false, None, |_| false);
        assert_eq!(
            flat,
            vec![
                ListRow::Task(TaskId(1)),
                ListRow::Task(TaskId(2)),
                ListRow::Task(TaskId(3)),
            ]
        );
        assert_eq!(reveal_range(&flat, |&id| id == TaskId(1)), Some((0, 0)));
        assert_eq!(reveal_range(&flat, |&id| id == TaskId(2)), Some((1, 1)));
        assert_eq!(reveal_range(&flat, |&id| id == TaskId(3)), Some((2, 2)));
    }

    fn section(label: &str, count: usize) -> ListRow<u64> {
        ListRow::Section {
            label: label.into(),
            count,
        }
    }

    fn project(index: usize, count: usize) -> ListRow<u64> {
        ListRow::Project {
            index,
            name: format!("p{index}"),
            count,
        }
    }

    fn sectioned_rows(
        groups: &[&[u64]],
        dashboard: bool,
        pending_label: Option<&str>,
    ) -> Vec<ListRow<u64>> {
        let groups = groups
            .iter()
            .enumerate()
            .map(|(i, tasks)| (i, format!("p{i}"), tasks.to_vec()))
            .collect();
        build_list_rows(groups, dashboard, pending_label, |&id| id >= 10)
    }

    #[test]
    fn la_vista_de_un_proyecto_separa_en_curso_y_pendientes() {
        let label = Some("Pendientes");
        let both = sectioned_rows(&[&[1, 2, 10]], false, label);
        assert_eq!(
            both,
            vec![
                section("En curso", 2),
                ListRow::Task(1),
                ListRow::Task(2),
                section("Pendientes", 1),
                ListRow::Task(10),
            ]
        );
        assert_eq!(reveal_range(&both, |&id| id == 1), Some((0, 1)));
        assert_eq!(reveal_range(&both, |&id| id == 2), Some((2, 2)));
        assert_eq!(reveal_range(&both, |&id| id == 10), Some((3, 4)));

        assert_eq!(
            sectioned_rows(&[&[1]], false, label),
            vec![section("En curso", 1), ListRow::Task(1)]
        );
        assert_eq!(
            sectioned_rows(&[&[10, 11]], false, label),
            vec![
                section("Pendientes", 2),
                ListRow::Task(10),
                ListRow::Task(11)
            ]
        );
        assert_eq!(
            sectioned_rows(&[&[1, 2]], false, None),
            vec![ListRow::Task(1), ListRow::Task(2)]
        );
    }

    #[test]
    fn la_vista_global_solo_separa_las_pendientes_si_hay_en_curso() {
        let rows = sectioned_rows(&[&[1, 10], &[11], &[2]], true, Some("Pendientes · ideas"));
        assert_eq!(
            rows,
            vec![
                project(0, 2),
                ListRow::Task(1),
                section("Pendientes · ideas", 1),
                ListRow::Task(10),
                project(1, 1),
                ListRow::Task(11),
                project(2, 1),
                ListRow::Task(2),
            ]
        );
        assert_eq!(reveal_range(&rows, |&id| id == 1), Some((0, 1)));
        assert_eq!(reveal_range(&rows, |&id| id == 10), Some((2, 3)));
        assert_eq!(reveal_range(&rows, |&id| id == 11), Some((4, 5)));
    }

    #[test]
    fn revelar_incluye_la_seccion_y_el_proyecto_que_estan_encima() {
        let rows = [
            ListRow::Task(1),
            project(1, 1),
            section("Pendientes", 1),
            ListRow::Task(10),
        ];
        assert_eq!(reveal_range(&rows, |&id| id == 10), Some((1, 3)));
    }

    #[test]
    fn la_seccion_de_pendientes_nombra_el_filtro_activo() {
        assert_eq!(pending_section_label(None), "Pendientes");
        assert_eq!(
            TaskKind::ALL.map(|kind| pending_section_label(Some(kind))),
            [
                "Pendientes · ideas",
                "Pendientes · features",
                "Pendientes · fixes"
            ]
        );
    }

    #[test]
    fn resumen_global_con_singular_plural_y_partes_en_cero() {
        assert_eq!(dashboard_summary([]), None);
        assert_eq!(
            dashboard_summary([
                (TaskStatus::Active, None, false, None, false, None),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Idle),
                    false,
                    None,
                    false,
                    None
                ),
                (TaskStatus::WithPr, None, false, None, false, None),
                (TaskStatus::Closed, None, false, None, false, None),
                (
                    TaskStatus::Closed,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (TaskStatus::Closed, None, true, None, false, None),
            ]),
            None
        );
        assert_eq!(
            dashboard_summary([
                (TaskStatus::Pending, None, false, None, false, None),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some("1 necesita input · 1 lista · 1 trabajando · 1 pendiente")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (TaskStatus::Pending, None, false, None, false, None),
                (
                    TaskStatus::Pending,
                    Some(AgentStatus::Idle),
                    false,
                    None,
                    false,
                    None
                ),
                (TaskStatus::Pending, None, false, None, false, None),
                (TaskStatus::Pending, None, false, None, false, None),
            ])
            .as_deref(),
            Some("2 necesitan input · 2 listas · 3 trabajando · 4 pendientes")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::Pending,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    None
                ),
                (TaskStatus::Pending, None, false, None, false, None),
            ])
            .as_deref(),
            Some("1 necesita input · 1 pendiente")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some("2 trabajando")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Blocked),
                    true,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::DoneUnseen),
                    true,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    true,
                    None,
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some("1 necesita input · 1 para revisar · 1 lista · 1 trabajando")
        );
        assert_eq!(
            dashboard_summary([
                (TaskStatus::Active, None, true, None, false, None),
                (TaskStatus::Pending, None, true, None, false, None),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::DoneUnseen),
                    true,
                    None,
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some("3 para revisar")
        );
    }

    fn detail_lines(task: &Task) -> Vec<(String, DetailLineKind)> {
        detail_text(
            &detail_sections(task, None, None, None, None),
            12.0,
            |text| text.chars().count() as f32,
        )
        .into_iter()
        .map(|line| (line.text, line.kind))
        .collect()
    }

    fn lines<const N: usize>(lines: [(&str, DetailLineKind); N]) -> Vec<(String, DetailLineKind)> {
        lines
            .into_iter()
            .map(|(text, kind)| (text.to_string(), kind))
            .collect()
    }

    #[test]
    fn el_texto_de_la_ficha_ordena_propuesta_descripcion_original_y_resumen() {
        use DetailLineKind::{Body, Dim, Label};

        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 1);
        assert!(detail_lines(&task).is_empty());
        task.description = "  \n ".into();
        assert!(detail_lines(&task).is_empty());

        task.description = "uno dos tres cuatro".into();
        let description = [("uno dos tres", Dim), ("cuatro", Dim)];
        assert_eq!(detail_lines(&task), lines(description));

        task.original = Some("antes".into());
        let [d1, d2] = description;
        let original = [("", Dim), ("Texto original", Label), ("antes", Dim)];
        let [o0, o1, o2] = original;
        assert_eq!(detail_lines(&task), lines([d1, d2, o0, o1, o2]));

        task.proposal = Some(Proposal::new("hacer X", "", &[], 1).unwrap());
        task.summary = Some("hecho".into());
        let proposal = [("Propuesta del refinador", Label), ("hacer X", Body)];
        let [p1, p2] = proposal;
        let current = ("Descripción actual", Label);
        let summary = [("", Dim), ("Resumen del agente", Label), ("hecho", Body)];
        let [s0, s1, s2] = summary;
        assert_eq!(
            detail_lines(&task),
            lines([p1, p2, ("", Dim), current, d1, d2, o0, o1, o2, s0, s1, s2])
        );

        task.description.clear();
        task.original = None;
        assert_eq!(detail_lines(&task), lines([p1, p2, s0, s1, s2]));
        task.proposal = None;
        assert_eq!(detail_lines(&task), lines([s1, s2]));
    }

    #[test]
    fn una_tarea_lanzada_no_muestra_su_texto_original() {
        use DetailLineKind::Dim;

        let mut task = launched_task(2, TaskStatus::Active);
        task.description = "refinada".into();
        task.original = Some("antes".into());
        for status in [TaskStatus::Active, TaskStatus::WithPr, TaskStatus::Closed] {
            task.status = status;
            assert_eq!(detail_lines(&task), lines([("refinada", Dim)]));
        }
    }

    #[test]
    fn la_ficha_muestra_al_menos_una_linea_y_cede_primero_las_conversaciones() {
        let capacity = |lines, room| detail_capacity(lines, room, 50.0, 10.0, 20.0);
        assert_eq!(capacity(3, 200.0), (3, true));
        assert_eq!(capacity(30, 200.0), (7, true));
        assert_eq!(capacity(30, 80.0), (1, true));
        assert_eq!(capacity(30, 79.0), (3, false));
        assert_eq!(capacity(30, 0.0), (1, false));
        assert_eq!(capacity(0, 50.0), (0, true));
        assert_eq!(capacity(0, 49.0), (0, false));
    }

    #[test]
    fn los_botones_de_la_ficha_no_salen_de_la_isla() {
        let main = Rect::new(0.0, 100.0, 400.0, 200.0);
        assert_eq!(detail_footer_top(150.0, main, 30.0), 150.0);
        assert_eq!(detail_footer_top(290.0, main, 30.0), 270.0);
        assert_eq!(detail_footer_top(290.0, main, 500.0), 100.0);
    }

    #[test]
    fn la_ficha_larga_deja_los_botones_por_encima_del_aviso() {
        let main = Rect::new(0.0, 100.0, 400.0, 600.0);
        let (footer_h, reserve) = (30.0, toast_reserve(17.0, 2.0));
        assert_eq!(detail_area(main, true, reserve), main);
        let area = detail_area(main, false, reserve);
        assert_eq!((area.x, area.y, area.w), (main.x, main.y, main.w));
        assert_eq!(area.bottom(), main.bottom() - reserve);
        let top = detail_footer_top(area.bottom() - footer_h, main, footer_h);
        assert_eq!(top + footer_h, main.bottom() - reserve);

        let low = Rect::new(0.0, 100.0, 400.0, 50.0);
        assert_eq!(detail_area(low, false, reserve).h, 0.0);
        assert_eq!(detail_footer_top(400.0, low, footer_h), 120.0);
    }

    #[test]
    fn la_barra_de_la_ficha_solo_sale_si_el_texto_no_cabe() {
        assert_eq!(detail_thumb(100.0, &(0..5), 5, 24.0), None);
        assert_eq!(detail_thumb(0.0, &(0..5), 10, 24.0), None);
        assert_eq!(detail_thumb(100.0, &(0..5), 10, 24.0), Some((0.0, 50.0)));
        assert_eq!(detail_thumb(100.0, &(5..10), 10, 24.0), Some((50.0, 50.0)));
        assert_eq!(
            detail_thumb(100.0, &(90..100), 100, 24.0),
            Some((76.0, 24.0))
        );
    }

    #[test]
    fn fila_y_ficha_de_una_tarea_terminada() {
        let theme = Theme::one_dark();
        let row = |discarded| {
            task_row_status(
                TaskStatus::Closed,
                None,
                RowStatusFlags {
                    discarded,
                    ..Default::default()
                },
                &theme,
            )
        };
        assert_eq!(
            row(false),
            (theme.done, Cow::Borrowed("terminada"), theme.done)
        );
        assert_eq!(
            row(true),
            (theme.text_dim, Cow::Borrowed("descartada"), theme.text_dim)
        );

        let mut task = launched_task(2, TaskStatus::Closed);
        task.created = 0;
        assert_eq!(task_age(&task, 7200), "hace 2 h");
        task.finished = Some(3600);
        assert_eq!(task_age(&task, 7200), "hace 1 h");
        assert_eq!(
            detail_meta(&task, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  hace 1 h")
        );
        assert!(!is_discarded(&task));
        task.outcome = Some(TaskOutcome::Discarded);
        assert!(is_discarded(&task));

        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert_eq!(detail_meta(&pending, None, 7200, &theme), None);
    }

    #[test]
    fn tarea_sin_worktree_ofrece_agente_y_terminal_en_el_proyecto() {
        let km = Keymap::new(&BTreeMap::new());
        let mut task = Task::new(TaskId(3), "En el proyecto".into(), String::new(), 10);
        task.use_worktree = false;
        assert_eq!(row_place(&task), "sin lanzar");
        assert_eq!(task_place(&task), Some("en el proyecto"));
        assert_eq!(
            task_detail_buttons(&task, false, false, false, false, NO_VERIFY, &km)[0].label,
            "Lanzar"
        );

        task.status = TaskStatus::Active;
        assert_eq!(row_place(&task), "en el proyecto");
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &task, false, false, false, false, NO_VERIFY, &km
            )),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(TaskId(3))),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(TaskId(3))),
                ("Terminar", Hit::TaskFinish(TaskId(3))),
            ])
        );
        assert_eq!(
            row_place(&launched_task(2, TaskStatus::Active)),
            "hw/activa"
        );
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert_eq!(task_place(&pending), None);
    }

    #[test]
    fn los_botones_muestran_su_tecla_solo_en_el_tooltip() {
        let km = Keymap::new(&BTreeMap::new());
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let active = launched_task(2, TaskStatus::Active);
        let all_verify = DetailActions {
            verify: VerifyActions {
                run: true,
                skip: true,
                log: true,
                configure: true,
            },
            reviewer: ReviewerActions {
                run: true,
                stop: true,
                skip: Some(true),
            },
            ci_send: true,
        };
        let use_reviewer = only_reviewer(ReviewerActions {
            run: false,
            stop: false,
            skip: Some(false),
        });
        let mut buttons = Vec::new();
        for group in [
            list_header_buttons(false, false, 1, 1, 1, None, 0),
            list_header_buttons(false, false, 1, 1, 1, None, 2),
            list_header_buttons(false, false, 1, 1, 1, Some(TaskKind::Fix), 0),
            list_header_buttons(false, true, 1, 1, 1, None, 0),
            list_header_buttons(true, false, 1, 1, 1, None, 0),
            list_header_buttons(true, true, 1, 1, 1, None, 0),
            task_detail_buttons(&pending, false, false, false, false, NO_VERIFY, &km),
            task_detail_buttons(&active, false, false, false, false, all_verify, &km),
            task_detail_buttons(&active, false, false, false, false, use_reviewer, &km),
            task_detail_buttons(&active, false, false, false, true, NO_VERIFY, &km),
            task_detail_buttons(&active, true, false, false, false, NO_VERIFY, &km),
        ] {
            buttons.extend(group);
        }
        for button in buttons {
            assert!(!button.label.contains("  "), "{}", button.label);
            if matches!(button.hit, Hit::ProjectChecks | Hit::TaskVerifyConfigure(_)) {
                assert!(!button.tooltip.is_empty(), "{}", button.label);
                assert!(
                    !button.tooltip.ends_with(')'),
                    "{}: {}",
                    button.label,
                    button.tooltip
                );
            } else {
                assert!(
                    button.tooltip.ends_with(')') && button.tooltip.contains(" ("),
                    "{}: {}",
                    button.label,
                    button.tooltip
                );
            }
        }
    }

    #[test]
    fn los_botones_pasan_a_otra_fila_si_no_caben() {
        assert!(flow_buttons(&[], 10.0, 100.0).is_empty());
        assert_eq!(
            flow_buttons(&[40.0, 50.0], 10.0, 100.0),
            vec![(0, 0.0), (0, 50.0)]
        );
        assert_eq!(
            flow_buttons(&[40.0, 51.0, 30.0], 10.0, 100.0),
            vec![(0, 0.0), (1, 0.0), (1, 61.0)]
        );
        assert_eq!(
            flow_buttons(&[120.0, 120.0], 10.0, 100.0),
            vec![(0, 0.0), (1, 0.0)]
        );
    }

    #[test]
    fn hits_de_lista_de_tareas_son_botones() {
        assert!(Hit::TaskRow(TaskId(1)).is_button());
        assert!(Hit::TaskNew.is_button());
        assert!(Hit::TaskPrincipal.is_button());
        assert!(
            Hit::TaskLaunch {
                id: TaskId(1),
                prompt: true,
            }
            .is_button()
        );
        assert!(
            Hit::TaskLaunch {
                id: TaskId(1),
                prompt: false,
            }
            .is_button()
        );
        assert!(Hit::TaskEdit(TaskId(1)).is_button());
        assert!(Hit::TaskRefine(TaskId(1)).is_button());
        assert!(Hit::TaskProposalAccept(TaskId(1)).is_button());
        assert!(Hit::TaskProposalDiscard(TaskId(1)).is_button());
        assert!(Hit::TaskRestoreOriginal(TaskId(1)).is_button());
        assert!(Hit::TaskRelaunch(TaskId(1)).is_button());
        assert!(Hit::TaskOpenAgent(TaskId(1)).is_button());
        assert!(
            Hit::TaskConversation {
                id: TaskId(1),
                index: 0,
            }
            .is_button()
        );
        assert!(Hit::TaskOpenPr(TaskId(1)).is_button());
        assert!(Hit::TaskOpenLink(TaskId(1)).is_button());
        assert!(Hit::TaskMerge(TaskId(1)).is_button());
        assert!(Hit::TaskReview(TaskId(1)).is_button());
        assert!(Hit::TaskVerify(TaskId(1)).is_button());
        assert!(Hit::TaskVerifySkip(TaskId(1)).is_button());
        assert!(Hit::TaskVerifyLog(TaskId(1)).is_button());
        assert!(Hit::TaskVerifyConfigure(TaskId(1)).is_button());
        assert!(Hit::TaskReviewerRun(TaskId(1)).is_button());
        assert!(Hit::TaskReviewerStop(TaskId(1)).is_button());
        assert!(Hit::TaskReviewerSkip(TaskId(1)).is_button());
        assert!(Hit::BackToList.is_button());
    }

    #[test]
    fn tooltip_nueva_terminal_en_tarea_refleja_keymap() {
        let default_map = Keymap::new(&BTreeMap::new());
        assert_eq!(task_new_tab_tooltip(&default_map), "Nueva terminal (⌘T)");

        let mut custom = BTreeMap::new();
        custom.insert("cmd+t".to_string(), "none".to_string());
        custom.insert("cmd+shift+t".to_string(), "new_tab".to_string());
        assert_eq!(
            task_new_tab_tooltip(&Keymap::new(&custom)),
            "Nueva terminal (⌘⇧T)"
        );

        let mut unbound = BTreeMap::new();
        unbound.insert("cmd+t".to_string(), "none".to_string());
        assert_eq!(
            task_new_tab_tooltip(&Keymap::new(&unbound)),
            "Nueva terminal"
        );
    }

    #[test]
    fn ajuste_por_palabras_vacio_saltos_y_palabras_largas() {
        let mono = |s: &str| s.chars().count() as f32 * 10.0;

        assert!(wrap_words("", 80.0, mono).is_empty());
        assert!(wrap_words("   \n  \t ", 80.0, mono).is_empty());

        assert_eq!(
            wrap_words("uno dos tres cuatro", 80.0, mono),
            vec!["uno dos", "tres", "cuatro"]
        );

        assert_eq!(
            wrap_words("primera línea\n\nsegunda línea\r\ntercera", 200.0, mono),
            vec!["primera línea", "", "segunda línea", "tercera"]
        );

        assert_eq!(
            wrap_words("a supercalifragilistico b", 50.0, mono),
            vec!["a", "super", "calif", "ragil", "istic", "o b"]
        );

        assert_eq!(wrap_words("ñandú", 30.0, mono), vec!["ñan", "dú"]);

        assert_eq!(wrap_words("abc", 5.0, mono), vec!["a", "b", "c"]);
    }

    fn make_pr_status(phase: PrPhase, draft: bool, checks: PrChecks) -> PrStatus {
        PrStatus {
            phase,
            draft,
            checks,
            list: Vec::new(),
            changes_requested: false,
            approved: false,
            conflict: false,
            head: String::new(),
        }
    }

    #[test]
    fn etiquetas_de_pr_y_prioridad_sobre_otros_estados() {
        let theme = Theme::one_dark();

        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                None,
                false,
                Some(PrNeed::ChecksFailed),
                false,
                None,
                &theme
            ),
            ("fallan los checks", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                None,
                false,
                Some(PrNeed::ChangesRequested),
                false,
                None,
                &theme
            ),
            ("cambios pedidos", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                None,
                false,
                Some(PrNeed::Conflict),
                false,
                None,
                &theme
            ),
            ("con conflictos", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                None,
                false,
                Some(PrNeed::Merged),
                false,
                None,
                &theme
            ),
            ("mergeado", theme.done)
        );
        assert_eq!(
            task_status_badge(TaskStatus::WithPr, None, false, None, true, None, &theme),
            ("PR cerrado", theme.text_dim)
        );

        for need in [
            PrNeed::ChecksFailed,
            PrNeed::ChangesRequested,
            PrNeed::Conflict,
            PrNeed::Merged,
        ] {
            assert_eq!(
                task_status_badge(
                    TaskStatus::WithPr,
                    Some(AgentStatus::Blocked),
                    false,
                    Some(need),
                    false,
                    None,
                    &theme
                ),
                ("necesita input", theme.blocked)
            );
            assert_eq!(
                task_status_badge(
                    TaskStatus::WithPr,
                    Some(AgentStatus::Working),
                    false,
                    Some(need),
                    false,
                    None,
                    &theme
                ),
                ("trabajando", theme.working)
            );
            assert_eq!(
                task_status_badge(
                    TaskStatus::WithPr,
                    None,
                    true,
                    Some(need),
                    false,
                    None,
                    &theme
                ),
                (READY_LABEL, theme.done)
            );
        }

        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                Some(PrNeed::ChecksFailed),
                false,
                None,
                &theme
            ),
            ("fallan los checks", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                Some(PrNeed::Merged),
                false,
                None,
                &theme
            ),
            ("mergeado", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                None,
                true,
                None,
                &theme
            ),
            ("listo", theme.done)
        );

        assert_eq!(
            task_status_badge(
                TaskStatus::Closed,
                Some(AgentStatus::Blocked),
                true,
                Some(PrNeed::ChecksFailed),
                true,
                None,
                &theme
            ),
            ("terminada", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Closed,
                Some(AgentStatus::Working),
                false,
                Some(PrNeed::Merged),
                false,
                None,
                &theme
            ),
            ("terminada", theme.done)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Closed, None, false, None, true, None, &theme),
            ("terminada", theme.done)
        );

        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                None,
                RowStatusFlags {
                    need: Some(PrNeed::Conflict),
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.blocked,
                Cow::Borrowed("con conflictos"),
                theme.blocked
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                None,
                RowStatusFlags {
                    pr_closed: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.text_dim, Cow::Borrowed("PR cerrado"), theme.text_dim)
        );
    }

    #[test]
    fn columna_de_pr_formatea_estado_borrador_y_checks_con_sus_colores() {
        let theme = Theme::one_dark();

        assert_eq!(pr_column(42, None, &theme), ("#42".into(), theme.text_dim));

        let open_none = make_pr_status(PrPhase::Open, false, PrChecks::None);
        assert_eq!(
            pr_column(42, Some(&open_none), &theme),
            ("#42".into(), theme.text_dim)
        );

        let draft_none = make_pr_status(PrPhase::Open, true, PrChecks::None);
        assert_eq!(
            pr_column(42, Some(&draft_none), &theme),
            ("#42 borrador".into(), theme.text_dim)
        );

        let passed = make_pr_status(PrPhase::Open, false, PrChecks::Passed);
        assert_eq!(
            pr_column(42, Some(&passed), &theme),
            ("#42 ✓".into(), theme.done)
        );

        let failed = make_pr_status(PrPhase::Open, false, PrChecks::Failed);
        assert_eq!(
            pr_column(42, Some(&failed), &theme),
            ("#42 ✗".into(), theme.blocked)
        );

        let pending = make_pr_status(PrPhase::Open, false, PrChecks::Pending);
        assert_eq!(
            pr_column(42, Some(&pending), &theme),
            ("#42 …".into(), theme.text_dim)
        );

        let draft_passed = make_pr_status(PrPhase::Open, true, PrChecks::Passed);
        assert_eq!(
            pr_column(42, Some(&draft_passed), &theme),
            ("#42 borrador ✓".into(), theme.done)
        );

        let merged = make_pr_status(PrPhase::Merged, true, PrChecks::Passed);
        assert_eq!(
            pr_column(42, Some(&merged), &theme),
            ("#42".into(), theme.text_dim)
        );

        let closed = make_pr_status(PrPhase::Closed, false, PrChecks::Failed);
        assert_eq!(
            pr_column(42, Some(&closed), &theme),
            ("#42".into(), theme.text_dim)
        );
    }

    #[test]
    fn metadatos_de_detalle_incluyen_pr() {
        let theme = Theme::one_dark();
        let mut task = launched_task(5, TaskStatus::WithPr);
        task.pr = Some(PrInfo {
            number: 18,
            url: "https://example.invalid/pr/18".into(),
        });

        assert_eq!(
            detail_meta(&task, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  /tmp/wt/activa  ·  #18")
        );

        let open_passed = make_pr_status(PrPhase::Open, false, PrChecks::Passed);
        assert_eq!(
            detail_meta(&task, Some(&open_passed), 7200, &theme).as_deref(),
            Some("hw/activa  ·  /tmp/wt/activa  ·  #18 ✓")
        );

        let draft_failed = make_pr_status(PrPhase::Open, true, PrChecks::Failed);
        assert_eq!(
            detail_meta(&task, Some(&draft_failed), 7200, &theme).as_deref(),
            Some("hw/activa  ·  /tmp/wt/activa  ·  #18 borrador ✗")
        );

        task.status = TaskStatus::Closed;
        task.finished = Some(3600);
        let merged = make_pr_status(PrPhase::Merged, false, PrChecks::Passed);
        assert_eq!(
            detail_meta(&task, Some(&merged), 7200, &theme).as_deref(),
            Some("hw/activa  ·  #18  ·  hace 1 h")
        );

        let mut without_branch = Task::new(TaskId(6), "Sin rama".into(), String::new(), 10);
        without_branch.pr = Some(PrInfo {
            number: 9,
            url: "https://example.invalid/pr/9".into(),
        });
        assert_eq!(
            detail_meta(&without_branch, Some(&open_passed), 7200, &theme).as_deref(),
            Some("#9 ✓")
        );
    }

    #[test]
    fn resumen_global_cuenta_pr_con_problemas_y_mergeadas_sin_duplicar() {
        assert_eq!(
            dashboard_summary([(
                TaskStatus::WithPr,
                None,
                false,
                Some(PrNeed::ChecksFailed),
                false,
                None
            )])
            .as_deref(),
            Some("1 PR con problemas")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::WithPr,
                    None,
                    false,
                    Some(PrNeed::ChangesRequested),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    None,
                    false,
                    Some(PrNeed::Conflict),
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some("2 PR con problemas")
        );
        assert_eq!(
            dashboard_summary([(
                TaskStatus::WithPr,
                None,
                false,
                Some(PrNeed::Merged),
                false,
                None
            )])
            .as_deref(),
            Some("1 mergeada")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::WithPr,
                    None,
                    false,
                    Some(PrNeed::Merged),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    None,
                    false,
                    Some(PrNeed::Merged),
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some("2 mergeadas")
        );

        assert_eq!(
            dashboard_summary([
                (TaskStatus::Pending, None, false, None, false, None),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Working),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    None,
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    None,
                    false,
                    Some(PrNeed::Merged),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    None,
                    false,
                    Some(PrNeed::ChecksFailed),
                    false,
                    None
                ),
                (TaskStatus::Active, None, true, None, false, None),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some(
                "1 necesita input · 1 para revisar · 1 PR con problemas · 1 mergeada · 1 lista · 1 trabajando · 1 pendiente"
            )
        );

        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::Blocked),
                    true,
                    Some(PrNeed::ChecksFailed),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::Working),
                    true,
                    Some(PrNeed::Conflict),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::DoneUnseen),
                    true,
                    Some(PrNeed::ChangesRequested),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    Some(PrNeed::ChecksFailed),
                    false,
                    None
                ),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::DoneUnseen),
                    false,
                    Some(PrNeed::Merged),
                    false,
                    None
                ),
                (
                    TaskStatus::Pending,
                    None,
                    false,
                    Some(PrNeed::Merged),
                    false,
                    None
                ),
                (
                    TaskStatus::Closed,
                    None,
                    false,
                    Some(PrNeed::ChecksFailed),
                    false,
                    None
                ),
                (
                    TaskStatus::Closed,
                    None,
                    false,
                    Some(PrNeed::Merged),
                    false,
                    None
                ),
            ])
            .as_deref(),
            Some(
                "1 necesita input · 1 para revisar · 1 PR con problemas · 2 mergeadas · 1 trabajando"
            )
        );
    }

    #[test]
    fn etiqueta_de_fila_muestra_subagentes_solo_cuando_esta_trabajando() {
        let theme = Theme::one_dark();
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    subagents: 1,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.working,
                Cow::Owned("trabajando · 1 subagente".into()),
                theme.working
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    subagents: 3,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.working,
                Cow::Owned("trabajando · 3 subagentes".into()),
                theme.working
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Blocked),
                RowStatusFlags {
                    subagents: 3,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.blocked,
                Cow::Borrowed("necesita input"),
                theme.blocked
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Idle),
                RowStatusFlags {
                    subagents: 2,
                    ..Default::default()
                },
                &theme
            ),
            (theme.idle, Cow::Borrowed("en reposo"), theme.idle)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    pending_delete: true,
                    subagents: 2,
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.working,
                Cow::Borrowed(PENDING_DELETE_LABEL),
                theme.blocked
            )
        );
    }

    #[test]
    fn subagentes_de_la_tarea_suman_solo_la_tab_principal() {
        let main_tab = Tab {
            id: TabId(10),
            name: None,
            tree: PaneTree::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                a: Box::new(PaneTree::Leaf(PaneId(1))),
                b: Box::new(PaneTree::Leaf(PaneId(2))),
            },
            focused: PaneId(1),
            zoomed: false,
            panes: BTreeMap::new(),
        };
        let extra_tab = Tab {
            id: TabId(20),
            name: None,
            tree: PaneTree::Leaf(PaneId(3)),
            focused: PaneId(3),
            zoomed: false,
            panes: BTreeMap::new(),
        };
        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 0);
        task.tabs = vec![main_tab, extra_tab];

        let counts = HashMap::from([(PaneId(1), 2), (PaneId(2), 1), (PaneId(3), 5)]);
        let lookup = |p: PaneId| counts.get(&p).copied().unwrap_or(0);

        assert_eq!(main_tab_subagents(&task, lookup), 0);
        task.main_tab = Some(TabId(99));
        assert_eq!(main_tab_subagents(&task, lookup), 0);
        task.main_tab = Some(TabId(10));
        assert_eq!(main_tab_subagents(&task, lookup), 3);
    }

    fn detail_labels(task: &Task, busy: bool) -> Vec<String> {
        let km = Keymap::new(&BTreeMap::new());
        task_detail_buttons(task, false, busy, false, false, NO_VERIFY, &km)
            .into_iter()
            .map(|b| b.label)
            .collect()
    }

    #[test]
    fn botones_de_una_pendiente_con_propuesta() {
        let km = Keymap::new(&BTreeMap::new());
        let id = TaskId(1);
        let mut task = Task::new(id, "Pendiente".into(), "idea".into(), 10);
        task.proposal = Some(Proposal::new("qué", "", &[], 1).unwrap());
        task.original = Some("antes".into());
        let buttons = |task: &Task, refine: &str| {
            assert_eq!(
                labels_and_hits(task_detail_buttons(
                    task, false, false, false, false, NO_VERIFY, &km
                )),
                expected([
                    ("Aceptar", Hit::TaskProposalAccept(id)),
                    ("Ajustar", Hit::TaskEdit(id)),
                    ("Descartar", Hit::TaskProposalDiscard(id)),
                    (refine, Hit::TaskRefine(id)),
                    ("Terminar", Hit::TaskFinish(id)),
                ])
            );
        };
        buttons(&task, "Refinar");
        task.refine_tab = Some(TabId(7));
        buttons(&task, "Refinador");
        assert!(detail_labels(&task, true).is_empty());

        for status in [TaskStatus::Active, TaskStatus::Closed] {
            let mut launched = launched_task(2, status);
            launched.proposal = task.proposal.clone();
            launched.original = task.original.clone();
            let plain = launched_task(2, status);
            assert_eq!(
                detail_labels(&launched, false),
                detail_labels(&plain, false)
            );
        }
    }

    #[test]
    fn botones_de_una_pendiente_sin_propuesta_con_original_y_refinador() {
        let mut task = Task::new(TaskId(1), "Pendiente".into(), "idea".into(), 10);
        task.original = Some("antes".into());
        task.link = Some("https://example.com/1".into());
        assert_eq!(
            detail_labels(&task, false),
            [
                "Lanzar",
                "Lanzar sin prompt",
                "Editar",
                "Refinar",
                "Texto original",
                "Abrir enlace",
                "Terminar",
            ]
        );
        task.refine_tab = Some(TabId(7));
        task.original = None;
        assert_eq!(
            detail_labels(&task, false),
            [
                "Lanzar",
                "Lanzar sin prompt",
                "Editar",
                "Refinador",
                "Abrir enlace",
                "Terminar",
            ]
        );
    }

    #[test]
    fn una_lanzada_con_solo_la_tab_del_refinador_puede_iniciar_su_agente() {
        let mut session = Session::new();
        session.add_workspace("/tmp/repo".into());
        let id = session.add_task("t".into(), String::new(), 1).unwrap();
        session.add_refine_tab(id, "/tmp/repo".into()).unwrap();
        let task = session.task_mut(id).unwrap();
        task.status = TaskStatus::Active;
        task.use_worktree = false;
        assert_eq!(detail_labels(task, false)[0], "Iniciar agente");
        session.add_task_tab(id, "/tmp/repo".into()).unwrap();
        let task = session.task(id).unwrap();
        assert_eq!(detail_labels(task, false)[0], "Nueva terminal");
    }

    #[test]
    fn etiquetas_del_refinador_solo_en_pendientes() {
        let theme = Theme::one_dark();
        let label = |status, live, flags| {
            let (_, label, color) = task_row_status(status, live, flags, &theme);
            (label.into_owned(), color)
        };
        let ready = RowStatusFlags {
            proposal: true,
            ..Default::default()
        };
        let none = RowStatusFlags::default();
        let pending = [
            (None, "pendiente", theme.text_dim),
            (Some(AgentStatus::Working), "refinando", theme.working),
            (Some(AgentStatus::Blocked), "necesita input", theme.blocked),
            (
                Some(AgentStatus::DoneUnseen),
                "necesita input",
                theme.blocked,
            ),
            (Some(AgentStatus::Idle), "refinador en espera", theme.idle),
        ];
        for (live, text, color) in pending {
            assert_eq!(
                label(TaskStatus::Pending, live, none),
                (text.to_string(), color)
            );
            assert_eq!(
                label(TaskStatus::Pending, live, ready),
                ("propuesta lista".to_string(), theme.done)
            );
            for status in [TaskStatus::Active, TaskStatus::WithPr, TaskStatus::Closed] {
                let (text, color) =
                    task_status_badge(status, live, false, None, false, None, &theme);
                for flags in [none, ready] {
                    assert_eq!(label(status, live, flags), (text.to_string(), color));
                }
            }
        }

        let busy = [
            (
                RowStatusFlags {
                    launching: true,
                    ..ready
                },
                LAUNCHING_LABEL,
            ),
            (
                RowStatusFlags {
                    pending_delete: true,
                    ..ready
                },
                PENDING_DELETE_LABEL,
            ),
        ];
        for (flags, text) in busy {
            let live = Some(AgentStatus::Working);
            assert_eq!(label(TaskStatus::Pending, live, flags).0, text);
        }
    }

    #[test]
    fn resumen_global_cuenta_las_propuestas_aparte_de_las_listas() {
        let pending = |live, proposal| (TaskStatus::Pending, live, false, None, proposal, None);
        let done = Some(AgentStatus::DoneUnseen);
        assert_eq!(
            dashboard_summary([pending(done, true)]).as_deref(),
            Some("1 propuesta lista")
        );
        assert_eq!(
            dashboard_summary([
                pending(done, true),
                pending(None, true),
                pending(done, false),
                pending(None, false),
                (TaskStatus::Active, done, false, None, true, None),
                (TaskStatus::Active, None, true, None, false, None),
            ])
            .as_deref(),
            Some("1 necesita input · 2 propuestas listas · 1 para revisar · 1 lista · 1 pendiente")
        );
    }

    #[test]
    fn botones_de_la_ficha_con_y_sin_enlace() {
        let km = Keymap::new(&BTreeMap::new());
        let url = "https://linear.app/equipo/issue/ENG-42";

        let mut pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert!(
            task_detail_buttons(&pending, false, false, false, false, NO_VERIFY, &km)
                .iter()
                .all(|b| b.hit != Hit::TaskOpenLink(TaskId(1)))
        );

        pending.link = Some(url.into());
        let pending_buttons =
            task_detail_buttons(&pending, false, false, false, false, NO_VERIFY, &km);
        assert_eq!(
            labels_and_hits(pending_buttons.clone()),
            expected([
                (
                    "Lanzar",
                    Hit::TaskLaunch {
                        id: TaskId(1),
                        prompt: true,
                    }
                ),
                (
                    "Lanzar sin prompt",
                    Hit::TaskLaunch {
                        id: TaskId(1),
                        prompt: false,
                    }
                ),
                ("Editar", Hit::TaskEdit(TaskId(1))),
                ("Refinar", Hit::TaskRefine(TaskId(1))),
                ("Abrir enlace", Hit::TaskOpenLink(TaskId(1))),
                ("Terminar", Hit::TaskFinish(TaskId(1))),
            ])
        );
        assert_eq!(pending_buttons[4].tooltip, url);

        let mut active = launched_task(2, TaskStatus::Active);
        active.link = Some(url.into());
        let active_buttons =
            task_detail_buttons(&active, false, false, false, false, NO_VERIFY, &km);
        assert_eq!(
            labels_and_hits(active_buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(TaskId(2))),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(TaskId(2))),
                ("Abrir enlace", Hit::TaskOpenLink(TaskId(2))),
                ("Terminar", Hit::TaskFinish(TaskId(2))),
            ])
        );
        assert_eq!(active_buttons[3].tooltip, url);

        let mut closed = launched_task(3, TaskStatus::Closed);
        assert!(
            task_detail_buttons(&closed, false, false, false, false, NO_VERIFY, &km).is_empty()
        );

        closed.link = Some(url.into());
        let closed_only_link =
            task_detail_buttons(&closed, false, false, false, false, NO_VERIFY, &km);
        assert_eq!(
            labels_and_hits(closed_only_link.clone()),
            expected([("Abrir enlace", Hit::TaskOpenLink(TaskId(3)))])
        );
        assert_eq!(closed_only_link[0].tooltip, url);

        closed.pr = Some(PrInfo {
            number: 12,
            url: "https://example.invalid/pr/12".into(),
        });
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &closed, false, false, false, false, NO_VERIFY, &km
            )),
            expected([
                ("Abrir PR", Hit::TaskOpenPr(TaskId(3))),
                ("Abrir enlace", Hit::TaskOpenLink(TaskId(3))),
            ])
        );

        let mut invalid = Task::new(TaskId(4), "Invalido".into(), String::new(), 10);
        invalid.link = Some("javascript:alert(1)".into());
        assert!(
            task_detail_buttons(&invalid, false, false, false, false, NO_VERIFY, &km)
                .iter()
                .all(|b| b.hit != Hit::TaskOpenLink(TaskId(4)))
        );
    }

    #[test]
    fn editar_no_aparece_en_tareas_lanzadas_terminadas_ni_ocupadas() {
        let km = Keymap::new(&BTreeMap::new());
        let has_edit = |buttons: Vec<DetailButton>| {
            buttons
                .iter()
                .any(|b| matches!(b.hit, Hit::TaskEdit(_)) || b.label == "Editar")
        };

        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let pending_buttons =
            task_detail_buttons(&pending, false, false, false, false, NO_VERIFY, &km);
        let edit_btn = pending_buttons
            .iter()
            .find(|b| b.hit == Hit::TaskEdit(TaskId(1)))
            .expect("una pendiente debe ofrecer Editar");
        assert_eq!(edit_btn.label, "Editar");
        assert_eq!(edit_btn.tooltip, "Editar la tarea (e)");

        assert!(!has_edit(task_detail_buttons(
            &pending, false, true, false, false, NO_VERIFY, &km
        )));

        let active = launched_task(2, TaskStatus::Active);
        assert!(!has_edit(task_detail_buttons(
            &active, false, false, false, false, NO_VERIFY, &km
        )));
        assert!(!has_edit(task_detail_buttons(
            &active, true, false, false, false, NO_VERIFY, &km
        )));

        let with_pr = launched_task(3, TaskStatus::WithPr);
        assert!(!has_edit(task_detail_buttons(
            &with_pr, false, false, false, false, NO_VERIFY, &km
        )));

        let mut in_project = Task::new(TaskId(4), "En el proyecto".into(), String::new(), 10);
        in_project.use_worktree = false;
        in_project.status = TaskStatus::Active;
        assert!(!has_edit(task_detail_buttons(
            &in_project,
            false,
            false,
            false,
            false,
            NO_VERIFY,
            &km
        )));

        let closed = launched_task(5, TaskStatus::Closed);
        assert!(!has_edit(task_detail_buttons(
            &closed, false, false, false, false, NO_VERIFY, &km
        )));
    }

    #[test]
    fn metadatos_de_detalle_con_by_agent() {
        let theme = Theme::one_dark();

        let mut pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert_eq!(detail_meta(&pending, None, 7200, &theme), None);
        pending.by_agent = true;
        assert_eq!(
            detail_meta(&pending, None, 7200, &theme).as_deref(),
            Some("creada por un agente")
        );

        let mut active = launched_task(2, TaskStatus::Active);
        active.by_agent = true;
        assert_eq!(
            detail_meta(&active, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  /tmp/wt/activa  ·  creada por un agente")
        );

        active.pr = Some(PrInfo {
            number: 18,
            url: "https://example.invalid/pr/18".into(),
        });
        active.status = TaskStatus::Closed;
        active.finished = Some(3600);
        assert_eq!(
            detail_meta(&active, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  #18  ·  hace 1 h  ·  creada por un agente")
        );
    }

    #[test]
    fn botones_de_detalle_ocultan_iniciar_agente_con_tabs_abiertas() {
        let km = Keymap::new(&BTreeMap::new());
        let mut task = launched_task(10, TaskStatus::Active);

        assert!(
            task_detail_buttons(&task, false, false, false, false, NO_VERIFY, &km)
                .iter()
                .any(|b| b.hit == Hit::TaskOpenAgent(TaskId(10)))
        );

        task.tabs.push(Tab {
            id: TabId(1),
            name: None,
            tree: PaneTree::Leaf(PaneId(1)),
            focused: PaneId(1),
            zoomed: false,
            panes: BTreeMap::new(),
        });
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &task, false, false, false, false, NO_VERIFY, &km
            )),
            expected([
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(TaskId(10))),
                ("Terminar", Hit::TaskFinish(TaskId(10))),
            ])
        );
    }

    #[test]
    fn metadatos_de_detalle_muestran_worktree_solo_si_esta_abierta() {
        let theme = Theme::one_dark();
        let mut task = launched_task(11, TaskStatus::Active);
        assert_eq!(
            detail_meta(&task, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  /tmp/wt/activa")
        );

        task.status = TaskStatus::Closed;
        task.finished = Some(3600);
        assert_eq!(
            detail_meta(&task, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  hace 1 h")
        );
    }

    #[test]
    fn metadatos_de_detalle_con_y_sin_perfil() {
        let theme = Theme::one_dark();

        let mut pending = Task::new(TaskId(20), "Pendiente".into(), String::new(), 10);
        assert_eq!(detail_meta(&pending, None, 7200, &theme), None);

        pending.profile = Some("rapido".into());
        assert_eq!(
            detail_meta(&pending, None, 7200, &theme).as_deref(),
            Some("Perfil rapido")
        );

        pending.profile = Some(hw_core::DEFAULT_PROFILE.into());
        assert_eq!(
            detail_meta(&pending, None, 7200, &theme).as_deref(),
            Some("Perfil predeterminado")
        );

        let mut active = launched_task(21, TaskStatus::Active);
        active.by_agent = true;
        active.profile = Some("rapido".into());
        assert_eq!(
            detail_meta(&active, None, 7200, &theme).as_deref(),
            Some("hw/activa  ·  /tmp/wt/activa  ·  creada por un agente  ·  Perfil rapido")
        );
    }

    #[test]
    fn etiqueta_de_conversacion_muestra_agente_y_perfil() {
        let make = |agent: &str, profile: Option<&str>| Conversation {
            agent: agent.into(),
            session: "s1".into(),
            cwd: PathBuf::from("/tmp/proyecto"),
            profile: profile.map(str::to_string),
            started: 1,
            last_used: 2,
            refine: false,
        };
        assert_eq!(conversation_label(&make("claude", None)), "Claude");
        assert_eq!(
            conversation_label(&make("claude", Some(DEFAULT_PROFILE))),
            "Claude · Predeterminado"
        );
        assert_eq!(
            conversation_label(&make("codex", Some("rapido"))),
            "Codex · rapido"
        );
        assert_eq!(conversation_label(&make("gemini", Some("   "))), "Gemini");
        let refiner = |profile| Conversation {
            refine: true,
            ..make("claude", profile)
        };
        assert_eq!(
            conversation_label(&refiner(Some("refi"))),
            "Claude · refi · refinador"
        );
        assert_eq!(conversation_label(&refiner(None)), "Claude · refinador");
    }

    #[test]
    fn etiqueta_de_conversaciones_mas_antiguas() {
        assert_eq!(older_label(1), "y 1 más antigua");
        assert_eq!(older_label(2), "y 2 más antiguas");
        assert_eq!(older_label(3), "y 3 más antiguas");
    }

    #[test]
    fn filas_de_conversacion_respetan_minimo_y_tope() {
        assert_eq!(conversation_rows(0, 0), 0);
        assert_eq!(conversation_rows(0, 5), 0);
        assert_eq!(conversation_rows(1, 0), 1);
        assert_eq!(conversation_rows(1, 4), 1);
        assert_eq!(conversation_rows(3, 0), 1);
        assert_eq!(conversation_rows(3, 2), 2);
        assert_eq!(conversation_rows(3, 5), 3);
        assert_eq!(conversation_rows(8, 0), 1);
        assert_eq!(conversation_rows(8, 3), 3);
        assert_eq!(conversation_rows(8, 5), 5);
        assert_eq!(conversation_rows(8, 10), 5);
    }

    #[test]
    fn botones_de_verificacion_segun_estado_y_tooltips() {
        use std::time::Instant;

        use hw_core::verify::{StepEnd, Verification, VerifyOutcome, VerifyStep};

        use super::verify_actions;

        let km = Keymap::new(&BTreeMap::new());
        let id = TaskId(7);
        let mut active = launched_task(7, TaskStatus::Active);

        let unverified = VerifyInput {
            phase: None,
            verification: None,
            tree: None,
            commands: Some(2),
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_verify(verify_actions(&unverified)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Verificar", Hit::TaskVerify(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert!(buttons[3].tooltip.ends_with(" (t)"));

        let running = VerifyPhase::Running {
            index: 0,
            total: 2,
            name: "Tests".into(),
            started: Instant::now(),
        };
        let running_input = VerifyInput {
            phase: Some(&running),
            verification: None,
            tree: None,
            commands: Some(2),
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_verify(verify_actions(&running_input)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Omitir verificación", Hit::TaskVerifySkip(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert!(buttons[3].tooltip.ends_with(" (s)"));

        let failed = Verification {
            outcome: VerifyOutcome::Failed,
            head: Some("abc1234".into()),
            finished: 100,
            steps: vec![VerifyStep {
                name: "Tests".into(),
                run: None,
                end: StepEnd::Failed,
                code: Some(1),
                secs: 4,
            }],
        };
        active.verification = Some(failed.clone());
        let failed_input = VerifyInput {
            phase: None,
            verification: Some(&failed),
            tree: None,
            commands: Some(2),
            projects_error: false,
            ready: false,
            failures: 1,
            attempts: 3,
        };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            true,
            only_verify(verify_actions(&failed_input)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Verificar otra vez", Hit::TaskVerify(id)),
                ("Omitir verificación", Hit::TaskVerifySkip(id)),
                ("Ver registro", Hit::TaskVerifyLog(id)),
                ("Aprobar y mergear", Hit::TaskMerge(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert!(buttons[3].tooltip.ends_with(" (t)"));
        assert!(buttons[4].tooltip.ends_with(" (s)"));
        assert!(buttons[5].tooltip.ends_with(" (g)"));

        let no_commands = VerifyInput {
            phase: None,
            verification: None,
            tree: None,
            commands: None,
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        active.verification = None;
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_verify(verify_actions(&no_commands)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Configurar verificación", Hit::TaskVerifyConfigure(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert!(!buttons[3].tooltip.is_empty());
        assert!(!buttons[3].tooltip.ends_with(')'));

        let broken_projects = VerifyInput {
            phase: None,
            verification: None,
            tree: None,
            commands: None,
            projects_error: true,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_verify(verify_actions(&broken_projects)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );

        let all = only_verify(VerifyActions {
            run: true,
            skip: true,
            log: true,
            configure: true,
        });
        let pending = Task::new(TaskId(8), "Pendiente".into(), String::new(), 10);
        assert!(
            task_detail_buttons(&pending, false, false, false, false, all, &km)
                .iter()
                .all(|b| !matches!(
                    b.hit,
                    Hit::TaskVerify(_)
                        | Hit::TaskVerifySkip(_)
                        | Hit::TaskVerifyLog(_)
                        | Hit::TaskVerifyConfigure(_)
                ))
        );
        let closed = launched_task(9, TaskStatus::Closed);
        assert!(task_detail_buttons(&closed, false, false, false, false, all, &km).is_empty());
    }

    #[test]
    fn seccion_de_verificacion_en_la_ficha_segun_estado_y_tonos() {
        use DetailLineKind::{Bad, Body, Dim, Good, Label};
        use hw_core::verify::{StepEnd, Verification, VerifyOutcome, VerifyStep};

        let render = |task: &Task, input: &VerifyInput<'_>| -> Vec<(String, DetailLineKind)> {
            detail_text(
                &detail_sections(task, None, Some(input), None, None),
                120.0,
                |text| text.chars().count() as f32,
            )
            .into_iter()
            .map(|line| (line.text, line.kind))
            .collect()
        };

        let pending = Task::new(TaskId(1), "Pendiente".into(), "desc".into(), 10);
        let no_commands = VerifyInput {
            phase: None,
            verification: None,
            tree: None,
            commands: None,
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        assert_eq!(render(&pending, &no_commands), lines([("desc", Dim)]));

        let mut active = launched_task(2, TaskStatus::Active);
        active.summary = Some("hecho".into());
        let failed = Verification {
            outcome: VerifyOutcome::Failed,
            head: Some("abc123456".into()),
            finished: 100,
            steps: vec![
                VerifyStep {
                    name: "Tests".into(),
                    run: None,
                    end: StepEnd::Passed,
                    code: Some(0),
                    secs: 12,
                },
                VerifyStep {
                    name: "Lint".into(),
                    run: None,
                    end: StepEnd::Failed,
                    code: Some(1),
                    secs: 3,
                },
            ],
        };
        active.verification = Some(failed.clone());
        let failed_input = VerifyInput {
            phase: None,
            verification: Some(&failed),
            tree: None,
            commands: Some(2),
            projects_error: false,
            ready: true,
            failures: 2,
            attempts: 3,
        };
        assert_eq!(
            render(&active, &failed_input),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Verificación", Label),
                ("Falló (intento 2 de 3) · commit abc1234", Bad),
                ("✓ Tests · 12 s", Good),
                ("✗ Lint · 3 s", Bad),
            ])
        );

        let running = VerifyPhase::Checking;
        let running_input = VerifyInput {
            phase: Some(&running),
            verification: None,
            tree: None,
            commands: Some(2),
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        assert_eq!(
            render(&active, &running_input),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Verificación", Label),
                ("Preparando la verificación…", Body),
            ])
        );

        let quiet_input = VerifyInput {
            phase: None,
            verification: None,
            tree: None,
            commands: Some(2),
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        assert_eq!(
            render(&active, &quiet_input),
            lines([("Resumen del agente", Label), ("hecho", Body)])
        );

        let mut closed = launched_task(3, TaskStatus::Closed);
        assert!(render(&closed, &no_commands).is_empty());

        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("deadbeef".into()),
            finished: 200,
            steps: vec![VerifyStep {
                name: "Tests".into(),
                run: None,
                end: StepEnd::Passed,
                code: Some(0),
                secs: 5,
            }],
        };
        closed.verification = Some(passed.clone());
        let closed_input = VerifyInput {
            phase: None,
            verification: Some(&passed),
            tree: None,
            commands: None,
            projects_error: false,
            ready: true,
            failures: 0,
            attempts: 3,
        };
        assert_eq!(
            render(&closed, &closed_input),
            lines([
                ("Verificación", Label),
                ("Pasó · commit deadbee", Good),
                ("✓ Tests · 5 s", Good),
            ])
        );
    }

    #[test]
    fn etiqueta_de_verificacion_y_prioridad_en_estado_de_tarea() {
        let theme = Theme::one_dark();

        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                false,
                None,
                false,
                Some(VerifyBadge::Running),
                &theme
            ),
            ("verificando", theme.working)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Running),
                &theme
            ),
            ("verificando", theme.working)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Blocked),
                false,
                None,
                false,
                Some(VerifyBadge::Running),
                &theme
            ),
            ("necesita input", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Closed,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Running),
                &theme
            ),
            ("terminada", theme.done)
        );

        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Failed),
                &theme
            ),
            ("verificación fallida", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::WithPr,
                Some(AgentStatus::Idle),
                true,
                Some(PrNeed::ChecksFailed),
                false,
                Some(VerifyBadge::Failed),
                &theme
            ),
            ("verificación fallida", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                false,
                None,
                false,
                Some(VerifyBadge::Failed),
                &theme
            ),
            ("en reposo", theme.idle)
        );

        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Unverified),
                &theme
            ),
            ("para revisar · sin verificar", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                false,
                None,
                false,
                Some(VerifyBadge::Unverified),
                &theme
            ),
            ("en reposo", theme.idle)
        );

        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                false,
                None,
                false,
                Some(VerifyBadge::Reviewing),
                &theme
            ),
            ("en revisión", theme.working)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Reviewing),
                &theme
            ),
            ("en revisión", theme.working)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                Some(AgentStatus::Blocked),
                false,
                None,
                false,
                Some(VerifyBadge::Reviewing),
                &theme
            ),
            ("necesita input", theme.blocked)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Closed,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Reviewing),
                &theme
            ),
            ("terminada", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Unreviewed),
                &theme
            ),
            ("para revisar · sin revisión automática", theme.done)
        );
        assert_eq!(
            task_status_badge(
                TaskStatus::Active,
                None,
                false,
                None,
                false,
                Some(VerifyBadge::Unreviewed),
                &theme
            ),
            ("en reposo", theme.idle)
        );

        assert_eq!(
            task_status_badge(TaskStatus::Active, None, true, None, false, None, &theme),
            (READY_LABEL, theme.done)
        );

        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    subagents: 2,
                    verify: Some(VerifyBadge::Running),
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, Cow::Borrowed("verificando"), theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                None,
                RowStatusFlags {
                    ready: true,
                    verify: Some(VerifyBadge::Failed),
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.blocked,
                Cow::Borrowed("verificación fallida"),
                theme.blocked
            )
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                None,
                RowStatusFlags {
                    ready: true,
                    verify: Some(VerifyBadge::Unverified),
                    ..Default::default()
                },
                &theme
            ),
            (
                theme.done,
                Cow::Borrowed("para revisar · sin verificar"),
                theme.done
            )
        );
    }

    #[test]
    fn tareas_sin_verificacion_conservan_su_etiqueta_salvo_listas() {
        use hw_core::verify::{Verification, VerifyOutcome};

        let theme = Theme::one_dark();
        let row = |status, live, ready, verification: Option<&Verification>, phase| {
            let verify = verify_badge(&VerifyInput {
                phase,
                verification,
                tree: None,
                commands: None,
                projects_error: false,
                ready,
                failures: 0,
                attempts: 0,
            });
            task_row_status(
                status,
                live,
                RowStatusFlags {
                    ready,
                    verify,
                    ..Default::default()
                },
                &theme,
            )
        };

        for (status, live) in [
            (TaskStatus::Pending, None),
            (TaskStatus::Active, None),
            (TaskStatus::Active, Some(AgentStatus::Idle)),
            (TaskStatus::Active, Some(AgentStatus::Working)),
            (TaskStatus::Active, Some(AgentStatus::Blocked)),
            (TaskStatus::Active, Some(AgentStatus::DoneUnseen)),
            (TaskStatus::WithPr, None),
            (TaskStatus::Closed, None),
        ] {
            let expected = task_row_status(status, live, RowStatusFlags::default(), &theme);
            assert_eq!(row(status, live, false, None, None), expected);
        }

        assert_eq!(
            row(TaskStatus::Active, None, true, None, None),
            (
                theme.done,
                Cow::Borrowed("para revisar · sin verificar"),
                theme.done
            )
        );
        assert_eq!(
            row(TaskStatus::Closed, None, true, None, None),
            (theme.done, Cow::Borrowed("terminada"), theme.done)
        );

        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: None,
            finished: 10,
            steps: Vec::new(),
        };
        let failed = Verification {
            outcome: VerifyOutcome::Failed,
            head: None,
            finished: 10,
            steps: Vec::new(),
        };
        let checking = VerifyPhase::Checking;

        assert_eq!(
            row(TaskStatus::Active, None, true, Some(&passed), None),
            (theme.done, Cow::Borrowed(READY_LABEL), theme.done)
        );
        assert_eq!(
            row(TaskStatus::Active, None, true, Some(&failed), None),
            (
                theme.blocked,
                Cow::Borrowed("verificación fallida"),
                theme.blocked
            )
        );
        assert_eq!(
            row(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                false,
                None,
                Some(&checking)
            ),
            (theme.working, Cow::Borrowed("verificando"), theme.working)
        );
    }

    #[test]
    fn resumen_global_cuenta_verificacion_fallida_y_verificando() {
        assert_eq!(
            dashboard_summary([(
                TaskStatus::Active,
                None,
                true,
                None,
                false,
                Some(VerifyBadge::Failed)
            )])
            .as_deref(),
            Some("1 con verificación fallida")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::Active,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Failed)
                ),
                (
                    TaskStatus::WithPr,
                    Some(AgentStatus::Idle),
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Failed)
                ),
            ])
            .as_deref(),
            Some("2 con verificación fallida")
        );
        assert_eq!(
            dashboard_summary([
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Running)
                ),
                (
                    TaskStatus::Active,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Failed)
                ),
                (TaskStatus::Pending, None, false, None, true, None),
                (
                    TaskStatus::Active,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Unverified)
                ),
                (
                    TaskStatus::Active,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Running)
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Idle),
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Running)
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Idle),
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Failed)
                ),
                (
                    TaskStatus::Closed,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Failed)
                ),
                (
                    TaskStatus::Closed,
                    None,
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Running)
                ),
                (
                    TaskStatus::Active,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Reviewing)
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Idle),
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Reviewing)
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Blocked),
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Reviewing)
                ),
                (
                    TaskStatus::Closed,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Reviewing)
                ),
                (
                    TaskStatus::Active,
                    None,
                    true,
                    None,
                    false,
                    Some(VerifyBadge::Unreviewed)
                ),
                (
                    TaskStatus::Active,
                    Some(AgentStatus::Idle),
                    false,
                    None,
                    false,
                    Some(VerifyBadge::Unreviewed)
                ),
            ])
            .as_deref(),
            Some(
                "2 necesitan input · 1 con verificación fallida · 1 propuesta lista · 2 para revisar · 4 trabajando"
            )
        );
    }

    #[test]
    fn orden_de_lista_mantiene_tarea_lista_con_verificacion_fallida_entre_las_que_esperan() {
        use hw_core::verify::{Verification, VerifyOutcome};

        let mut working = launched_task(1, TaskStatus::Active);
        working.created = 30;
        let mut ready_failed = launched_task(2, TaskStatus::Active);
        ready_failed.created = 20;
        ready_failed.ready = Some(100);
        ready_failed.verification = Some(Verification {
            outcome: VerifyOutcome::Failed,
            head: None,
            finished: 100,
            steps: Vec::new(),
        });
        let mut ready_passed = launched_task(3, TaskStatus::Active);
        ready_passed.created = 10;
        ready_passed.ready = Some(90);
        ready_passed.verification = Some(Verification {
            outcome: VerifyOutcome::Passed,
            head: None,
            finished: 90,
            steps: Vec::new(),
        });

        let mut ready_plain = ready_failed.clone();
        ready_plain.verification = None;

        let ordered_failed: Vec<TaskId> = hw_core::sort_for_list([
            (&working, Some(AgentStatus::Working), None),
            (&ready_failed, None, None),
            (&ready_passed, None, None),
        ])
        .into_iter()
        .map(|(t, _)| t.id)
        .collect();

        let ordered_plain: Vec<TaskId> = hw_core::sort_for_list([
            (&working, Some(AgentStatus::Working), None),
            (&ready_plain, None, None),
            (&ready_passed, None, None),
        ])
        .into_iter()
        .map(|(t, _)| t.id)
        .collect();

        assert_eq!(ordered_failed, ordered_plain);
        assert_eq!(ordered_failed, vec![TaskId(3), TaskId(2), TaskId(1)]);
    }

    #[test]
    fn botones_del_revisor_en_la_ficha_segun_estado() {
        use hw_core::{AgentReview, ReviewOutcome};

        let km = Keymap::new(&BTreeMap::new());
        let id = TaskId(11);
        let mut active = launched_task(11, TaskStatus::Active);

        let base = ReviewerInput {
            on: true,
            own_worktree: true,
            running: None,
            holding: false,
            review: None,
            tree: None,
            ready: false,
            skip: false,
        };

        let off = ReviewerInput { on: false, ..base };
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &active,
                false,
                false,
                false,
                false,
                only_reviewer(reviewer_actions(&off)),
                &km,
            )),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );

        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_reviewer(reviewer_actions(&base)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Revisar", Hit::TaskReviewerRun(id)),
                ("Omitir revisor", Hit::TaskReviewerSkip(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert_eq!(buttons[3].tooltip, "Pedir la revisión a otro agente (r)");
        assert_eq!(buttons[4].tooltip, "No usar el revisor en esta tarea (u)");

        let running = ReviewerInput {
            running: Some("codex"),
            ..base
        };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_reviewer(reviewer_actions(&running)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Cancelar revisión", Hit::TaskReviewerStop(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert_eq!(
            buttons[3].tooltip,
            "Detener la revisión y dejar la tarea para revisar (u)"
        );

        let holding = ReviewerInput {
            holding: true,
            ..base
        };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_reviewer(reviewer_actions(&holding)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Cancelar revisión", Hit::TaskReviewerStop(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );

        let reviewed = AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("abc1234".into()),
            finished: 100,
            reviewer: "codex".into(),
            reason: String::new(),
            important: 0,
            minor: 0,
            criteria: Vec::new(),
        };
        active.review = Some(reviewed.clone());
        let reviewed_input = ReviewerInput {
            review: Some(&reviewed),
            ready: true,
            ..base
        };
        let with_verify_and_merge = DetailActions {
            verify: VerifyActions {
                run: false,
                skip: false,
                log: true,
                configure: false,
            },
            reviewer: reviewer_actions(&reviewed_input),
            ci_send: false,
        };
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &active,
                false,
                false,
                false,
                true,
                with_verify_and_merge,
                &km,
            )),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Ver registro", Hit::TaskVerifyLog(id)),
                ("Revisar otra vez", Hit::TaskReviewerRun(id)),
                ("Aprobar y mergear", Hit::TaskMerge(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );

        let failed = AgentReview {
            outcome: ReviewOutcome::Failed,
            head: None,
            finished: 100,
            reviewer: "codex".into(),
            reason: "tiempo agotado".into(),
            important: 0,
            minor: 0,
            criteria: Vec::new(),
        };
        active.review = Some(failed.clone());
        let failed_input = ReviewerInput {
            review: Some(&failed),
            ready: true,
            ..base
        };
        assert_eq!(
            labels_and_hits(task_detail_buttons(
                &active,
                false,
                false,
                false,
                false,
                only_reviewer(reviewer_actions(&failed_input)),
                &km,
            )),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Revisar otra vez", Hit::TaskReviewerRun(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );

        active.review = None;
        let skipped = ReviewerInput { skip: true, ..base };
        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            false,
            only_reviewer(reviewer_actions(&skipped)),
            &km,
        );
        assert_eq!(
            labels_and_hits(buttons.clone()),
            expected([
                ("Iniciar agente", Hit::TaskOpenAgent(id)),
                ("Nueva terminal", Hit::NewTab),
                ("Ver cambios", Hit::TaskReview(id)),
                ("Revisar", Hit::TaskReviewerRun(id)),
                ("Usar revisor", Hit::TaskReviewerSkip(id)),
                ("Terminar", Hit::TaskFinish(id)),
            ])
        );
        assert_eq!(
            buttons[4].tooltip,
            "Volver a usar el revisor en esta tarea (u)"
        );

        let all = only_reviewer(ReviewerActions {
            run: true,
            stop: true,
            skip: Some(true),
        });
        let pending = Task::new(TaskId(12), "Pendiente".into(), String::new(), 10);
        assert!(
            task_detail_buttons(&pending, false, false, false, false, all, &km)
                .iter()
                .all(|b| !matches!(
                    b.hit,
                    Hit::TaskReviewerRun(_) | Hit::TaskReviewerStop(_) | Hit::TaskReviewerSkip(_)
                ))
        );
        let closed = launched_task(13, TaskStatus::Closed);
        assert!(task_detail_buttons(&closed, false, false, false, false, all, &km).is_empty());
        assert!(task_detail_buttons(&active, false, true, false, false, all, &km).is_empty());
        assert!(
            task_detail_buttons(&active, true, false, false, false, all, &km)
                .iter()
                .all(|b| !matches!(
                    b.hit,
                    Hit::TaskReviewerRun(_) | Hit::TaskReviewerStop(_) | Hit::TaskReviewerSkip(_)
                ))
        );
    }

    #[test]
    fn secciones_del_revisor_en_la_ficha_segun_estado() {
        use DetailLineKind::{Bad, Body, Dim, Good, Label};
        use hw_core::verify::{StepEnd, Verification, VerifyOutcome, VerifyStep};
        use hw_core::{AgentReview, CriterionReport, CriterionResult, ReviewOutcome};

        let render = |task: &Task,
                      verify: Option<&VerifyInput<'_>>,
                      reviewer: &ReviewerInput<'_>|
         -> Vec<(String, DetailLineKind)> {
            detail_text(
                &detail_sections(task, None, verify, None, Some(reviewer)),
                120.0,
                |text| text.chars().count() as f32,
            )
            .into_iter()
            .map(|line| (line.text, line.kind))
            .collect()
        };

        let base = ReviewerInput {
            on: true,
            own_worktree: true,
            running: None,
            holding: false,
            review: None,
            tree: None,
            ready: false,
            skip: false,
        };

        let mut active = launched_task(20, TaskStatus::Active);
        active.summary = Some("hecho".into());

        let off = ReviewerInput { on: false, ..base };
        assert_eq!(
            render(&active, None, &off),
            lines([("Resumen del agente", Label), ("hecho", Body)])
        );

        let reviewed_with_criteria = AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("abc123456".into()),
            finished: 100,
            reviewer: "codex".into(),
            reason: String::new(),
            important: 2,
            minor: 0,
            criteria: vec![
                CriterionReport {
                    text: "Cubre vacíos".into(),
                    result: CriterionResult::Met,
                    reason: String::new(),
                },
                CriterionReport {
                    text: "Valida errores".into(),
                    result: CriterionResult::Unmet,
                    reason: "falta nulo".into(),
                },
                CriterionReport {
                    text: "Sin regresiones".into(),
                    result: CriterionResult::Unknown,
                    reason: String::new(),
                },
            ],
        };

        let running = ReviewerInput {
            running: Some("codex"),
            review: Some(&reviewed_with_criteria),
            ..base
        };
        assert_eq!(
            render(&active, None, &running),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Revisión", Label),
                ("Revisando · codex", Body),
            ])
        );

        let holding = ReviewerInput {
            holding: true,
            review: Some(&reviewed_with_criteria),
            ..base
        };
        assert_eq!(
            render(&active, None, &holding),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Revisión", Label),
                (
                    "2 comentarios importantes esperan a que el agente termine su turno",
                    Body
                ),
                ("", Dim),
                ("Criterios de aceptación", Label),
                ("✓ Cubre vacíos", Good),
                ("✗ Valida errores — falta nulo", Bad),
                ("? Sin regresiones", Dim),
            ])
        );

        let reviewed_no_criteria = AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("abc123456".into()),
            finished: 100,
            reviewer: "codex".into(),
            reason: String::new(),
            important: 0,
            minor: 0,
            criteria: Vec::new(),
        };
        let no_criteria_input = ReviewerInput {
            review: Some(&reviewed_no_criteria),
            ready: true,
            ..base
        };
        assert_eq!(
            render(&active, None, &no_criteria_input),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Revisión", Label),
                ("Sin comentarios · codex · commit abc1234", Good),
            ])
        );

        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc123456".into()),
            finished: 90,
            steps: vec![VerifyStep {
                name: "Tests".into(),
                run: None,
                end: StepEnd::Passed,
                code: Some(0),
                secs: 5,
            }],
        };
        active.verification = Some(passed.clone());
        let verify_input = VerifyInput {
            phase: None,
            verification: Some(&passed),
            tree: None,
            commands: Some(1),
            projects_error: false,
            ready: true,
            failures: 0,
            attempts: 3,
        };
        let with_criteria_input = ReviewerInput {
            review: Some(&reviewed_with_criteria),
            ready: true,
            ..base
        };
        assert_eq!(
            render(&active, Some(&verify_input), &with_criteria_input),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Verificación", Label),
                ("Pasó · commit abc1234", Good),
                ("✓ Tests · 5 s", Good),
                ("", Dim),
                ("Revisión", Label),
                ("2 importantes · codex · commit abc1234", Body),
                ("", Dim),
                ("Criterios de aceptación", Label),
                ("✓ Cubre vacíos", Good),
                ("✗ Valida errores — falta nulo", Bad),
                ("? Sin regresiones", Dim),
            ])
        );

        active.verification = None;
        let failed = AgentReview {
            outcome: ReviewOutcome::Failed,
            head: None,
            finished: 100,
            reviewer: "codex".into(),
            reason: "tiempo agotado".into(),
            important: 0,
            minor: 0,
            criteria: Vec::new(),
        };
        let failed_input = ReviewerInput {
            review: Some(&failed),
            ready: true,
            ..base
        };
        assert_eq!(
            render(&active, None, &failed_input),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Revisión", Label),
                ("Sin revisión automática: tiempo agotado", Bad),
            ])
        );

        let skipped = ReviewerInput { skip: true, ..base };
        assert_eq!(
            render(&active, None, &skipped),
            lines([
                ("Resumen del agente", Label),
                ("hecho", Body),
                ("", Dim),
                ("Revisión", Label),
                ("Omitida en esta tarea", Dim),
            ])
        );

        let pending = Task::new(TaskId(21), "Pendiente".into(), "desc".into(), 10);
        assert_eq!(render(&pending, None, &skipped), lines([("desc", Dim)]));

        let mut closed = launched_task(22, TaskStatus::Closed);
        assert!(render(&closed, None, &skipped).is_empty());

        closed.review = Some(reviewed_with_criteria.clone());
        let closed_reviewed = ReviewerInput {
            review: closed.review.as_ref(),
            ready: false,
            ..base
        };
        assert_eq!(
            render(&closed, None, &closed_reviewed),
            lines([
                ("Revisión", Label),
                ("2 importantes · codex · commit abc1234", Body),
                ("", Dim),
                ("Criterios de aceptación", Label),
                ("✓ Cubre vacíos", Good),
                ("✗ Valida errores — falta nulo", Bad),
                ("? Sin regresiones", Dim),
            ])
        );
    }

    #[test]
    fn seccion_ci_va_despues_de_verificacion_y_solo_con_pr() {
        use DetailLineKind::{Bad, Good, Label};
        use hw_core::pr::{CheckState, PrCheck};
        use hw_core::verify::{StepEnd, Verification, VerifyOutcome, VerifyStep};

        use crate::ci_view::CiInput;

        let mut task = launched_task(30, TaskStatus::Active);
        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc123456".into()),
            finished: 90,
            steps: vec![VerifyStep {
                name: "Tests".into(),
                run: None,
                end: StepEnd::Passed,
                code: Some(0),
                secs: 5,
            }],
        };
        task.verification = Some(passed.clone());
        let verify_input = VerifyInput {
            phase: None,
            verification: Some(&passed),
            tree: None,
            commands: Some(1),
            projects_error: false,
            ready: true,
            failures: 0,
            attempts: 3,
        };
        let pr_status = PrStatus {
            phase: PrPhase::Open,
            draft: false,
            checks: PrChecks::Failed,
            list: vec![
                PrCheck {
                    name: "test".into(),
                    workflow: "CI".into(),
                    state: CheckState::Passed,
                    url: "https://example.com/0".into(),
                    external: false,
                },
                PrCheck {
                    name: "clippy".into(),
                    workflow: String::new(),
                    state: CheckState::Failed,
                    url: String::new(),
                    external: false,
                },
            ],
            changes_requested: false,
            approved: false,
            conflict: false,
            head: "abc1234".into(),
        };
        let ci_input = CiInput {
            status: Some(&pr_status),
            waiting: false,
            holding: false,
            sent: None,
            failures: 0,
            attempts: 3,
        };
        let reviewer_input = ReviewerInput {
            on: true,
            own_worktree: true,
            running: Some("codex"),
            holding: false,
            review: None,
            tree: None,
            ready: false,
            skip: false,
        };

        let without_pr = detail_sections(
            &task,
            None,
            Some(&verify_input),
            Some(&ci_input),
            Some(&reviewer_input),
        );
        let labels_without_pr: Vec<Option<&str>> = without_pr.iter().map(|s| s.label).collect();
        assert_eq!(
            labels_without_pr,
            vec![Some("Verificación"), Some("Revisión")]
        );

        task.pr = Some(PrInfo {
            number: 42,
            url: "https://github.com/org/repo/pull/42".into(),
        });
        let with_pr = detail_sections(
            &task,
            None,
            Some(&verify_input),
            Some(&ci_input),
            Some(&reviewer_input),
        );
        let labels_with_pr: Vec<Option<&str>> = with_pr.iter().map(|s| s.label).collect();
        assert_eq!(
            labels_with_pr,
            vec![Some("Verificación"), Some("CI"), Some("Revisión")]
        );
        assert_eq!(
            with_pr[1].lines,
            vec![
                super::DetailLine {
                    text: "✓ CI / test".into(),
                    kind: Good,
                    hit: Some(Hit::TaskCheck {
                        id: task.id,
                        index: 0,
                    }),
                },
                super::DetailLine {
                    text: "✗ clippy · falló".into(),
                    kind: Bad,
                    hit: None,
                },
            ]
        );
        assert!(with_pr[0].lines.iter().all(|line| line.hit.is_none()));
        assert!(with_pr[2].lines.iter().all(|line| line.hit.is_none()));
        assert_eq!(
            detail_text(&with_pr[1..2], 100.0, |text| text.chars().count() as f32)[0].kind,
            Label
        );
    }

    #[test]
    fn detail_text_conserva_el_hit_en_las_lineas_partidas() {
        use DetailLineKind::Bad;

        let hit = Hit::TaskCheck {
            id: TaskId(7),
            index: 2,
        };
        let sections = vec![super::DetailSection {
            label: Some("CI"),
            lines: vec![super::DetailLine {
                text: "uno dos tres cuatro".into(),
                kind: Bad,
                hit: Some(hit.clone()),
            }],
        }];
        let rendered = detail_text(&sections, 8.0, |text| text.chars().count() as f32);
        assert_eq!(
            rendered,
            vec![
                super::DetailLine {
                    text: "CI".into(),
                    kind: DetailLineKind::Label,
                    hit: None,
                },
                super::DetailLine {
                    text: "uno dos".into(),
                    kind: Bad,
                    hit: Some(hit.clone()),
                },
                super::DetailLine {
                    text: "tres".into(),
                    kind: Bad,
                    hit: Some(hit.clone()),
                },
                super::DetailLine {
                    text: "cuatro".into(),
                    kind: Bad,
                    hit: Some(hit),
                },
            ]
        );
    }

    #[test]
    fn boton_de_enviar_fallo_del_ci_segun_disponibilidad_y_estado_de_tarea() {
        let km = Keymap::new(&BTreeMap::new());
        let id = TaskId(21);
        let active = launched_task(21, TaskStatus::Active);
        let with_reviewer_and_ci = DetailActions {
            verify: NO_VERIFY.verify,
            reviewer: ReviewerActions {
                run: true,
                stop: false,
                skip: Some(true),
            },
            ci_send: true,
        };
        let without_ci = DetailActions {
            ci_send: false,
            ..with_reviewer_and_ci
        };

        let buttons = task_detail_buttons(
            &active,
            false,
            false,
            false,
            true,
            with_reviewer_and_ci,
            &km,
        );
        let labels: Vec<(&str, &Hit)> =
            buttons.iter().map(|b| (b.label.as_str(), &b.hit)).collect();
        assert_eq!(
            labels,
            vec![
                ("Iniciar agente", &Hit::TaskOpenAgent(id)),
                ("Nueva terminal", &Hit::NewTab),
                ("Ver cambios", &Hit::TaskReview(id)),
                ("Revisar", &Hit::TaskReviewerRun(id)),
                ("Omitir revisor", &Hit::TaskReviewerSkip(id)),
                ("Enviar el fallo del CI", &Hit::TaskCiSend(id)),
                ("Aprobar y mergear", &Hit::TaskMerge(id)),
                ("Terminar", &Hit::TaskFinish(id)),
            ]
        );
        assert_eq!(buttons[5].tooltip, "Se lo escribe al agente (i)");
        assert!(Hit::TaskCiSend(id).is_button());

        assert!(
            task_detail_buttons(&active, false, false, false, true, without_ci, &km)
                .iter()
                .all(|b| !matches!(b.hit, Hit::TaskCiSend(_)))
        );

        let pending = Task::new(TaskId(22), "Pendiente".into(), String::new(), 10);
        assert!(
            task_detail_buttons(
                &pending,
                false,
                false,
                false,
                false,
                with_reviewer_and_ci,
                &km
            )
            .iter()
            .all(|b| !matches!(b.hit, Hit::TaskCiSend(_)))
        );

        let closed = launched_task(23, TaskStatus::Closed);
        assert!(
            task_detail_buttons(
                &closed,
                false,
                false,
                false,
                false,
                with_reviewer_and_ci,
                &km
            )
            .is_empty()
        );
        assert!(
            task_detail_buttons(
                &active,
                false,
                true,
                false,
                false,
                with_reviewer_and_ci,
                &km
            )
            .is_empty()
        );
        assert!(
            task_detail_buttons(
                &active,
                true,
                false,
                false,
                false,
                with_reviewer_and_ci,
                &km
            )
            .iter()
            .all(|b| !matches!(b.hit, Hit::TaskCiSend(_)))
        );
    }

    #[test]
    fn seccion_git_con_cambios() {
        let task = launched_task(30, TaskStatus::Active);
        let status = GitStatus {
            branch: Some("feat/git".into()),
            head: Some("deadbeef".into()),
            upstream: Some("origin/feat/git".into()),
            ahead: Some(2),
            behind: Some(1),
            changed: 3,
        };
        let sections = detail_sections(&task, Some(&status), None, None, None);
        assert_eq!(
            sections,
            vec![super::DetailSection {
                label: Some("Git"),
                lines: vec![super::DetailLine {
                    text: "3 archivos sin commitear · 2 commits sin subir · 1 commit por bajar"
                        .into(),
                    kind: DetailLineKind::Body,
                    hit: None,
                }],
            }]
        );
    }

    #[test]
    fn seccion_git_limpia_y_subida() {
        let task = launched_task(31, TaskStatus::WithPr);
        let status = GitStatus {
            branch: Some("feat/git".into()),
            head: Some("deadbeef".into()),
            upstream: Some("origin/feat/git".into()),
            ahead: Some(0),
            behind: Some(0),
            changed: 0,
        };
        let sections = detail_sections(&task, Some(&status), None, None, None);
        assert_eq!(
            sections,
            vec![super::DetailSection {
                label: Some("Git"),
                lines: vec![super::DetailLine {
                    text: "Todo commiteado y subido".into(),
                    kind: DetailLineKind::Dim,
                    hit: None,
                }],
            }]
        );
    }

    #[test]
    fn seccion_git_limpia_sin_rama_remota() {
        let task = launched_task(32, TaskStatus::Active);
        let status = GitStatus {
            branch: Some("feat/local".into()),
            head: Some("deadbeef".into()),
            upstream: None,
            ahead: None,
            behind: None,
            changed: 0,
        };
        let sections = detail_sections(&task, Some(&status), None, None, None);
        assert_eq!(
            sections,
            vec![super::DetailSection {
                label: Some("Git"),
                lines: vec![super::DetailLine {
                    text: "Todo commiteado".into(),
                    kind: DetailLineKind::Dim,
                    hit: None,
                }],
            }]
        );
    }

    #[test]
    fn seccion_git_sin_estado() {
        let task = launched_task(33, TaskStatus::Active);
        let sections = detail_sections(&task, None, None, None, None);
        assert!(sections.is_empty());
    }

    #[test]
    fn seccion_git_en_tarea_pendiente() {
        let task = Task::new(TaskId(34), "Pendiente".into(), String::new(), 10);
        let status = GitStatus {
            changed: 2,
            ..GitStatus::default()
        };
        let sections = detail_sections(&task, Some(&status), None, None, None);
        assert!(sections.is_empty());
    }

    #[test]
    fn seccion_git_en_tarea_terminada() {
        let task = launched_task(35, TaskStatus::Closed);
        let status = GitStatus {
            changed: 2,
            ..GitStatus::default()
        };
        let sections = detail_sections(&task, Some(&status), None, None, None);
        assert!(sections.is_empty());
    }

    #[test]
    fn seccion_git_aparece_antes_de_verificacion() {
        let mut task = launched_task(36, TaskStatus::Active);
        task.summary = Some("Resumen listo".into());
        let status = GitStatus {
            ahead: Some(1),
            changed: 0,
            ..GitStatus::default()
        };
        let verify_input = VerifyInput {
            phase: Some(&VerifyPhase::Running {
                index: 0,
                total: 1,
                name: "Tests".into(),
                started: std::time::Instant::now(),
            }),
            verification: None,
            tree: None,
            commands: Some(1),
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 0,
        };
        let sections = detail_sections(&task, Some(&status), Some(&verify_input), None, None);
        let labels: Vec<Option<&str>> = sections.iter().map(|s| s.label).collect();
        assert_eq!(
            labels,
            vec![
                Some("Resumen del agente"),
                Some("Git"),
                Some("Verificación"),
            ]
        );
    }
}
