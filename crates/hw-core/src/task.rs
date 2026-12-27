use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agent::AgentStatus;
use crate::model::{Tab, TabId, WorkspaceId};
use crate::note::{MAX_NOTE_CHARS, MAX_QUOTE_CHARS, NoteSide, ReviewNote};
use crate::pr::PrNeed;
use crate::resume::ResumeInfo;
use crate::reviewer::{AgentReview, Importance, PlacedComment, ReviewOutcome};
use crate::verify::Verification;

pub const DEFAULT_BASE: &str = "origin/main";
pub const MAX_DESCRIPTION_CHARS: usize = 20_000;
pub const MAX_SUMMARY_CHARS: usize = 2000;
pub const MAX_CONVERSATIONS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TaskId(pub u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Pending,
    Active,
    WithPr,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOutcome {
    Done,
    Discarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Idea,
    Feature,
    Fix,
}

impl TaskKind {
    pub const ALL: [TaskKind; 3] = [TaskKind::Idea, TaskKind::Feature, TaskKind::Fix];

    pub fn id(self) -> &'static str {
        match self {
            TaskKind::Idea => "idea",
            TaskKind::Feature => "feature",
            TaskKind::Fix => "fix",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TaskKind::Idea => "Idea",
            TaskKind::Feature => "Feature",
            TaskKind::Fix => "Fix",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        Self::ALL
            .into_iter()
            .find(|kind| kind.id().eq_ignore_ascii_case(text))
    }

    pub fn commit_type(self) -> Option<&'static str> {
        match self {
            TaskKind::Idea => None,
            TaskKind::Feature => Some("feat"),
            TaskKind::Fix => Some("fix"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrInfo {
    pub number: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub agent: String,
    pub session: String,
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default)]
    pub started: u64,
    #[serde(default)]
    pub last_used: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub what: String,
    #[serde(default)]
    pub how: String,
    #[serde(default)]
    pub criteria: Vec<String>,
    #[serde(default)]
    pub created: u64,
}

impl Proposal {
    pub fn new(
        what: &str,
        how: &str,
        criteria: &[String],
        created: u64,
    ) -> Result<Self, &'static str> {
        let what = what.trim();
        if what.is_empty() {
            return Err("falta qué hacer");
        }
        let proposal = Self {
            what: what.into(),
            how: how.trim().into(),
            criteria: criteria
                .iter()
                .map(|c| single_line(c))
                .filter(|c| !c.is_empty())
                .collect(),
            created,
        };
        if proposal.text().chars().count() > MAX_DESCRIPTION_CHARS {
            return Err("la propuesta es demasiado larga (máximo 20000 caracteres)");
        }
        Ok(proposal)
    }

    pub fn text(&self) -> String {
        let mut text = self.what.clone();
        if !self.how.is_empty() {
            text.push_str("\n\nCómo:\n");
            text.push_str(&self.how);
        }
        if !self.criteria.is_empty() {
            text.push_str("\n\nCriterios de aceptación:");
            for criterion in &self.criteria {
                text.push_str("\n- [ ] ");
                text.push_str(criterion);
            }
        }
        text.truncate(text.trim_end().len());
        text
    }
}

fn single_line(text: &str) -> String {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn default_base() -> String {
    DEFAULT_BASE.into()
}

fn default_use_worktree() -> bool {
    true
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default = "default_use_worktree")]
    pub use_worktree: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<PathBuf>,
    #[serde(default = "default_base")]
    pub base: String,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_tab: Option<TabId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PrInfo>,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub prompt_sent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TaskOutcome>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ReviewNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversations: Vec<Conversation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refine_tab: Option<TabId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub verify_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<AgentReview>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_pending: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_used: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_review: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ci_watching: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ci_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_sent: Option<String>,
}

impl Task {
    pub fn new(id: TaskId, title: String, description: String, created: u64) -> Self {
        Self {
            id,
            title,
            description,
            kind: None,
            order: None,
            status: TaskStatus::Pending,
            use_worktree: true,
            branch: None,
            worktree: None,
            base: default_base(),
            tabs: Vec::new(),
            active_tab: 0,
            main_tab: None,
            pr: None,
            created,
            prompt_sent: false,
            finished: None,
            outcome: None,
            notes: Vec::new(),
            ready: None,
            summary: None,
            by_agent: false,
            link: None,
            profile: None,
            conversations: Vec::new(),
            proposal: None,
            original: None,
            refine_tab: None,
            verification: None,
            verify_failures: 0,
            review: None,
            review_pending: false,
            review_used: false,
            skip_review: false,
            ci_watching: false,
            ci_failures: 0,
            ci_sent: None,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.status == TaskStatus::Closed
    }

    pub fn finished_at(&self) -> u64 {
        self.finished.unwrap_or(self.created)
    }

    pub fn is_launched(&self) -> bool {
        matches!(self.status, TaskStatus::Active | TaskStatus::WithPr)
    }

    pub fn workdir<'a>(&'a self, project_root: &'a Path) -> Option<&'a Path> {
        if self.use_worktree {
            self.worktree.as_deref()
        } else {
            self.is_launched().then_some(project_root)
        }
    }

    pub fn has_workdir(&self) -> bool {
        self.workdir(Path::new("")).is_some()
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn add_note(
        &mut self,
        path: String,
        side: NoteSide,
        line: u32,
        quote: String,
        text: String,
        created: u64,
    ) -> Option<u64> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let text: String = trimmed.chars().take(MAX_NOTE_CHARS).collect();
        let quote: String = quote.chars().take(MAX_QUOTE_CHARS).collect();
        let id = self.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        self.notes.push(ReviewNote {
            id,
            path,
            side,
            line,
            quote,
            text,
            created,
            sent: None,
            reviewer: None,
        });
        Some(id)
    }

    pub fn set_reviewer_notes(&mut self, comments: &[PlacedComment], created: u64) {
        self.notes
            .retain(|n| !(n.reviewer.is_some() && n.sent.is_none()));
        for comment in comments {
            if self
                .add_note(
                    comment.path.clone(),
                    NoteSide::New,
                    comment.line,
                    comment.quote.clone(),
                    comment.text.clone(),
                    created,
                )
                .is_some()
                && let Some(note) = self.notes.last_mut()
            {
                note.reviewer = Some(comment.importance);
            }
        }
    }

    pub fn remove_note(&mut self, id: u64) -> bool {
        let before = self.notes.len();
        self.notes.retain(|n| n.id != id);
        self.notes.len() != before
    }

    pub fn pending_notes(&self) -> Vec<&ReviewNote> {
        let mut pending: Vec<&ReviewNote> =
            self.notes.iter().filter(|n| n.sent.is_none()).collect();
        pending.sort_by_key(|n| (n.path.as_str(), n.line, n.id));
        pending
    }

    pub fn pending_important_notes(&self) -> Vec<&ReviewNote> {
        self.pending_notes()
            .into_iter()
            .filter(|n| n.reviewer == Some(Importance::Important))
            .collect()
    }

    pub fn settle_interrupted_review(&mut self, now: u64) -> bool {
        if !self.review_pending {
            return false;
        }
        self.review_pending = false;
        if self.is_closed() {
            return true;
        }
        if self.pending_important_notes().is_empty() {
            self.review = Some(AgentReview {
                outcome: ReviewOutcome::Failed,
                head: None,
                finished: now,
                reviewer: String::new(),
                reason: "se interrumpió antes de terminar".into(),
                important: 0,
                minor: 0,
                criteria: Vec::new(),
            });
        }
        self.mark_ready(None, now);
        true
    }

    pub fn mark_notes_sent(&mut self, ids: &[u64], at: u64) {
        for note in &mut self.notes {
            if note.sent.is_none() && ids.contains(&note.id) {
                note.sent = Some(at);
            }
        }
    }

    pub fn reopen_notes(&mut self, ids: &[u64]) {
        for note in &mut self.notes {
            if ids.contains(&note.id) {
                note.sent = None;
            }
        }
    }

    pub fn set_summary(&mut self, summary: Option<&str>) -> bool {
        let Some(trimmed) = summary.map(str::trim).filter(|s| !s.is_empty()) else {
            return false;
        };
        let next: String = trimmed.chars().take(MAX_SUMMARY_CHARS).collect();
        if self.summary.as_deref() == Some(next.as_str()) {
            return false;
        }
        self.summary = Some(next);
        true
    }

    pub fn mark_ready(&mut self, summary: Option<&str>, at: u64) {
        self.ready = Some(at);
        self.set_summary(summary);
    }

    pub fn clear_ready(&mut self) -> bool {
        self.ready.take().is_some()
    }

    pub fn clear_verify_failures(&mut self) -> bool {
        std::mem::take(&mut self.verify_failures) != 0
    }

    pub fn refine_description(&mut self, text: String) {
        if self.original.is_none() && !self.description.is_empty() && self.description != text {
            self.original = Some(std::mem::take(&mut self.description));
        }
        self.description = text;
    }

    pub fn accept_proposal(&mut self) -> bool {
        if self.status != TaskStatus::Pending {
            return false;
        }
        let Some(proposal) = self.proposal.take() else {
            return false;
        };
        self.refine_description(proposal.text());
        true
    }

    pub fn discard_proposal(&mut self) -> bool {
        self.proposal.take().is_some()
    }

    pub fn restore_original(&mut self) -> bool {
        if self.status != TaskStatus::Pending {
            return false;
        }
        let Some(original) = self.original.take() else {
            return false;
        };
        self.description = original;
        true
    }

    pub fn record_conversation(
        &mut self,
        info: &ResumeInfo,
        profile: Option<String>,
        now: u64,
        refine: bool,
    ) {
        if let Some(conv) = self
            .conversations
            .iter_mut()
            .find(|c| c.agent == info.agent && c.session == info.session)
        {
            conv.cwd = info.cwd.clone();
            conv.last_used = now;
            conv.refine |= refine;
            if conv.profile.is_none() {
                conv.profile = profile;
            }
            return;
        }
        self.conversations.push(Conversation {
            agent: info.agent.clone(),
            session: info.session.clone(),
            cwd: info.cwd.clone(),
            profile,
            started: now,
            last_used: now,
            refine,
        });
        while self.conversations.len() > MAX_CONVERSATIONS {
            let Some((oldest, _)) = self.conversations[..self.conversations.len() - 1]
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| c.last_used)
            else {
                break;
            };
            self.conversations.remove(oldest);
        }
    }

    pub fn touch_conversation(&mut self, agent: &str, session: &str, now: u64) {
        if let Some(conv) = self
            .conversations
            .iter_mut()
            .find(|c| c.agent == agent && c.session == session)
        {
            conv.last_used = now;
        }
    }

    pub fn recent_conversations(&self) -> Vec<&Conversation> {
        let mut indexed: Vec<(usize, &Conversation)> =
            self.conversations.iter().enumerate().collect();
        indexed.sort_by_key(|(i, c)| std::cmp::Reverse((c.last_used, *i)));
        indexed.into_iter().map(|(_, c)| c).collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceView {
    List,
    #[default]
    Principal,
    Task(TaskId),
}

fn default_tasks_version() -> u32 {
    TasksStore::VERSION
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectTasks {
    pub workspace: WorkspaceId,
    pub root: PathBuf,
    #[serde(default)]
    pub view: WorkspaceView,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TasksStore {
    #[serde(default = "default_tasks_version")]
    pub version: u32,
    #[serde(default)]
    pub projects: Vec<ProjectTasks>,
}

impl TasksStore {
    pub const VERSION: u32 = 1;
}

impl Default for TasksStore {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            projects: Vec::new(),
        }
    }
}

pub fn list_rank(
    status: TaskStatus,
    live: Option<AgentStatus>,
    ready: bool,
    need: Option<PrNeed>,
) -> Option<u8> {
    let quiet_rank = match status {
        TaskStatus::Closed => return None,
        TaskStatus::Pending => return Some(10),
        TaskStatus::Active => 8,
        TaskStatus::WithPr => 9,
    };
    if live == Some(AgentStatus::Blocked) {
        return Some(0);
    }
    if live != Some(AgentStatus::Working) {
        if ready {
            return Some(1);
        }
        if let Some(need) = need {
            return Some(match need {
                PrNeed::ChecksFailed => 2,
                PrNeed::ChangesRequested => 3,
                PrNeed::Conflict => 4,
                PrNeed::Merged => 5,
            });
        }
    }
    Some(match live {
        Some(AgentStatus::DoneUnseen) => 6,
        Some(AgentStatus::Working) => 7,
        Some(AgentStatus::Idle) | None => quiet_rank,
        Some(AgentStatus::Blocked) => unreachable!(),
    })
}

pub(crate) type TaskOrderKey = (bool, u32, u64, TaskId);

pub(crate) fn task_order_key(task: &Task) -> TaskOrderKey {
    let order = task.order.filter(|_| task.status == TaskStatus::Pending);
    (
        order.is_none(),
        order.unwrap_or_default(),
        task.created,
        task.id,
    )
}

pub fn sort_for_list<'a>(
    items: impl IntoIterator<Item = (&'a Task, Option<AgentStatus>, Option<PrNeed>)>,
) -> Vec<(&'a Task, Option<AgentStatus>)> {
    let mut ranked: Vec<(u8, TaskOrderKey, &'a Task, Option<AgentStatus>)> = items
        .into_iter()
        .filter_map(|(task, live, need)| {
            let rank = list_rank(task.status, live, task.ready.is_some(), need)?;
            Some((rank, task_order_key(task), task, live))
        })
        .collect();
    ranked.sort_by_key(|(rank, order, _, _)| (*rank, *order));
    ranked
        .into_iter()
        .map(|(_, _, task, live)| (task, live))
        .collect()
}

pub fn sort_finished<'a>(tasks: impl IntoIterator<Item = &'a Task>) -> Vec<&'a Task> {
    let mut finished: Vec<&Task> = tasks.into_iter().filter(|t| t.is_closed()).collect();
    finished.sort_by_key(|t| std::cmp::Reverse((t.finished_at(), t.id)));
    finished
}

pub fn valid_link(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let bytes = trimmed.as_bytes();
    let rest = if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        &trimmed[8..]
    } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        &trimmed[7..]
    } else {
        return None;
    };
    if rest.is_empty()
        || trimmed.chars().count() > 2000
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn agent_task_count<'a>(tasks: impl IntoIterator<Item = &'a Task>) -> usize {
    tasks
        .into_iter()
        .filter(|t| t.by_agent && t.is_launched())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_task(id: u64, status: TaskStatus, created: u64) -> Task {
        let mut t = Task::new(TaskId(id), format!("t{id}"), String::new(), created);
        t.status = status;
        t
    }

    #[test]
    fn carpeta_de_trabajo_con_y_sin_worktree() {
        let root = Path::new("/tmp/proyecto");
        let wt = PathBuf::from("/tmp/wt/a");
        for (status, launched) in [
            (TaskStatus::Pending, false),
            (TaskStatus::Active, true),
            (TaskStatus::WithPr, true),
            (TaskStatus::Closed, false),
        ] {
            let mut t = make_task(1, status, 1);
            assert_eq!(t.is_launched(), launched);
            assert_eq!(t.workdir(root), None);
            assert!(!t.has_workdir());

            t.worktree = Some(wt.clone());
            assert_eq!(t.workdir(root), Some(wt.as_path()));
            assert!(t.has_workdir());

            t.worktree = None;
            t.use_worktree = false;
            assert_eq!(t.workdir(root), launched.then_some(root));
            assert_eq!(t.has_workdir(), launched);
        }
    }

    #[test]
    fn el_tipo_es_opcional_y_va_y_vuelve_en_json() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.kind, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("kind"));

        for kind in TaskKind::ALL {
            let mut t = make_task(8, TaskStatus::Pending, 1);
            t.kind = Some(kind);
            let json = serde_json::to_string(&t).unwrap();
            assert!(json.contains(&format!(r#""kind":"{}""#, kind.id())));
            assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
        }
    }

    #[test]
    fn el_orden_es_opcional_y_va_y_vuelve_en_json() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.order, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("order"));

        let mut t = make_task(8, TaskStatus::Pending, 1);
        t.order = Some(3);
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""order":3"#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    #[test]
    fn el_tipo_se_lee_sin_distinguir_mayusculas_ni_espacios() {
        for kind in TaskKind::ALL {
            assert_eq!(TaskKind::parse(kind.id()), Some(kind));
            assert_eq!(TaskKind::parse(kind.label()), Some(kind));
        }
        assert_eq!(TaskKind::parse("  FIX \n"), Some(TaskKind::Fix));
        assert_eq!(TaskKind::parse(""), None);
        assert_eq!(TaskKind::parse("feat"), None);

        assert_eq!(
            TaskKind::ALL.map(TaskKind::commit_type),
            [None, Some("feat"), Some("fix")]
        );
    }

    #[test]
    fn use_worktree_es_true_en_tareas_guardadas_por_versiones_anteriores() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert!(old.use_worktree);

        let mut t = make_task(8, TaskStatus::Active, 1);
        t.use_worktree = false;
        let back: Task = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
    }

    #[test]
    fn las_terminadas_van_de_la_mas_reciente_a_la_mas_antigua() {
        let finished = |id, created, finished| {
            let mut t = make_task(id, TaskStatus::Closed, created);
            t.finished = finished;
            t
        };
        let tasks = [
            finished(1, 10, Some(500)),
            make_task(2, TaskStatus::Active, 999),
            finished(3, 700, None),
            finished(4, 20, Some(500)),
            make_task(5, TaskStatus::Pending, 999),
        ];
        let ids: Vec<u64> = sort_finished(&tasks).iter().map(|t| t.id.0).collect();
        assert_eq!(ids, vec![3, 4, 1]);
    }

    #[test]
    fn cierre_con_fecha_y_resultado_es_opcional_al_leer() {
        let old: Task = serde_json::from_str(r#"{"id":7,"status":"closed","created":42}"#).unwrap();
        assert_eq!((old.finished, old.outcome), (None, None));
        assert_eq!(old.finished_at(), 42);
        assert!(!serde_json::to_string(&old).unwrap().contains("outcome"));

        let mut t = old;
        t.finished = Some(99);
        t.outcome = Some(TaskOutcome::Discarded);
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""outcome":"discarded""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    #[test]
    fn list_rank_por_estado_agente_y_pr() {
        assert_eq!(list_rank(TaskStatus::Closed, None, false, None), None);
        assert_eq!(
            list_rank(
                TaskStatus::Closed,
                Some(AgentStatus::Blocked),
                false,
                Some(PrNeed::ChecksFailed)
            ),
            None
        );
        assert_eq!(
            list_rank(TaskStatus::Closed, Some(AgentStatus::Working), false, None),
            None
        );
        assert_eq!(list_rank(TaskStatus::Closed, None, true, None), None);
        assert_eq!(
            list_rank(TaskStatus::Closed, Some(AgentStatus::Idle), true, None),
            None
        );
        assert_eq!(
            list_rank(TaskStatus::Pending, Some(AgentStatus::Blocked), false, None),
            Some(10)
        );
        assert_eq!(
            list_rank(
                TaskStatus::Active,
                Some(AgentStatus::Blocked),
                true,
                Some(PrNeed::ChecksFailed)
            ),
            Some(0)
        );
        assert_eq!(
            list_rank(TaskStatus::Active, Some(AgentStatus::Idle), true, None),
            Some(1)
        );
        assert_eq!(
            list_rank(TaskStatus::WithPr, None, true, Some(PrNeed::ChecksFailed)),
            Some(1)
        );
        assert_eq!(
            list_rank(
                TaskStatus::Pending,
                Some(AgentStatus::DoneUnseen),
                true,
                None
            ),
            Some(10)
        );
        assert_eq!(
            list_rank(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                Some(PrNeed::ChecksFailed)
            ),
            Some(2)
        );
        assert_eq!(
            list_rank(
                TaskStatus::WithPr,
                Some(AgentStatus::Idle),
                false,
                Some(PrNeed::ChangesRequested)
            ),
            Some(3)
        );
        assert_eq!(
            list_rank(TaskStatus::WithPr, None, false, Some(PrNeed::Conflict)),
            Some(4)
        );
        assert_eq!(
            list_rank(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                Some(PrNeed::Merged)
            ),
            Some(5)
        );
        assert_eq!(
            list_rank(
                TaskStatus::WithPr,
                Some(AgentStatus::DoneUnseen),
                false,
                None
            ),
            Some(6)
        );
        assert_eq!(
            list_rank(TaskStatus::Active, Some(AgentStatus::Working), false, None),
            Some(7)
        );
        assert_eq!(
            list_rank(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                true,
                Some(PrNeed::ChecksFailed)
            ),
            Some(7)
        );
        assert_eq!(
            list_rank(TaskStatus::Active, Some(AgentStatus::Idle), false, None),
            Some(8)
        );
        assert_eq!(list_rank(TaskStatus::Active, None, false, None), Some(8));
        assert_eq!(
            list_rank(TaskStatus::WithPr, Some(AgentStatus::Idle), false, None),
            Some(9)
        );
        assert_eq!(list_rank(TaskStatus::WithPr, None, false, None), Some(9));
        assert_eq!(
            list_rank(TaskStatus::Pending, Some(AgentStatus::Idle), false, None),
            Some(10)
        );
        assert_eq!(list_rank(TaskStatus::Pending, None, false, None), Some(10));
    }

    #[test]
    fn una_pendiente_tiene_siempre_el_mismo_rango() {
        for live in [
            None,
            Some(AgentStatus::Blocked),
            Some(AgentStatus::Working),
            Some(AgentStatus::DoneUnseen),
            Some(AgentStatus::Idle),
        ] {
            for ready in [false, true] {
                for need in [None, Some(PrNeed::ChecksFailed), Some(PrNeed::Merged)] {
                    assert_eq!(list_rank(TaskStatus::Pending, live, ready, need), Some(10));
                }
            }
        }
    }

    #[test]
    fn sort_for_list_respeta_el_orden_manual_solo_en_las_pendientes() {
        let ordered = |id, status, created, order| {
            let mut t = make_task(id, status, created);
            t.order = order;
            t
        };
        let tasks = [
            ordered(1, TaskStatus::Pending, 10, None),
            ordered(2, TaskStatus::Pending, 20, Some(1)),
            ordered(3, TaskStatus::Pending, 30, Some(0)),
            ordered(4, TaskStatus::Pending, 5, None),
            ordered(5, TaskStatus::Active, 40, Some(9)),
            ordered(6, TaskStatus::Active, 50, Some(0)),
            ordered(7, TaskStatus::Pending, 15, Some(1)),
        ];
        let ids: Vec<u64> = sort_for_list(tasks.iter().map(|t| (t, None, None)))
            .into_iter()
            .map(|(t, _)| t.id.0)
            .collect();
        assert_eq!(ids, vec![5, 6, 3, 7, 2, 4, 1]);
    }

    #[test]
    fn sort_for_list_ordena_por_rango_created_e_id_y_omite_cerradas() {
        let t_closed = make_task(1, TaskStatus::Closed, 1);
        let t_pending_b = make_task(20, TaskStatus::Pending, 100);
        let t_pending_a = make_task(10, TaskStatus::Pending, 100);
        let t_pending_old = make_task(30, TaskStatus::Pending, 50);
        let t_with_pr = make_task(4, TaskStatus::WithPr, 10);
        let t_active = make_task(5, TaskStatus::Active, 10);
        let t_working = make_task(6, TaskStatus::Active, 999);
        let t_done = make_task(7, TaskStatus::Active, 999);
        let mut t_ready = make_task(9, TaskStatus::Active, 999);
        t_ready.mark_ready(Some("ok"), 50);
        let t_blocked = make_task(8, TaskStatus::WithPr, 999);
        let t_pr_failed = make_task(11, TaskStatus::WithPr, 999);
        let t_pr_changes = make_task(12, TaskStatus::WithPr, 999);
        let t_pr_conflict = make_task(13, TaskStatus::WithPr, 999);
        let t_pr_merged = make_task(14, TaskStatus::WithPr, 999);

        let ordered = sort_for_list([
            (&t_pending_b, None, None),
            (
                &t_closed,
                Some(AgentStatus::Blocked),
                Some(PrNeed::ChecksFailed),
            ),
            (&t_with_pr, None, None),
            (
                &t_working,
                Some(AgentStatus::Working),
                Some(PrNeed::ChecksFailed),
            ),
            (&t_pending_a, None, None),
            (&t_pr_merged, None, Some(PrNeed::Merged)),
            (&t_blocked, Some(AgentStatus::Blocked), None),
            (
                &t_pr_conflict,
                Some(AgentStatus::Idle),
                Some(PrNeed::Conflict),
            ),
            (&t_active, Some(AgentStatus::Idle), None),
            (&t_done, Some(AgentStatus::DoneUnseen), None),
            (&t_pr_changes, None, Some(PrNeed::ChangesRequested)),
            (&t_ready, Some(AgentStatus::Idle), None),
            (
                &t_pr_failed,
                Some(AgentStatus::DoneUnseen),
                Some(PrNeed::ChecksFailed),
            ),
            (&t_pending_old, None, None),
        ]);

        let ids: Vec<(TaskId, Option<AgentStatus>)> =
            ordered.into_iter().map(|(t, live)| (t.id, live)).collect();
        assert_eq!(
            ids,
            vec![
                (TaskId(8), Some(AgentStatus::Blocked)),
                (TaskId(9), Some(AgentStatus::Idle)),
                (TaskId(11), Some(AgentStatus::DoneUnseen)),
                (TaskId(12), None),
                (TaskId(13), Some(AgentStatus::Idle)),
                (TaskId(14), None),
                (TaskId(7), Some(AgentStatus::DoneUnseen)),
                (TaskId(6), Some(AgentStatus::Working)),
                (TaskId(5), Some(AgentStatus::Idle)),
                (TaskId(4), None),
                (TaskId(30), None),
                (TaskId(10), None),
                (TaskId(20), None),
            ]
        );
    }

    #[test]
    fn add_note_asigna_ids_y_rechaza_texto_vacio() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        assert_eq!(
            t.add_note(
                "src/a.rs".into(),
                NoteSide::New,
                1,
                String::new(),
                "   \n\t  ".into(),
                100
            ),
            None
        );
        assert!(t.notes.is_empty());

        let id1 = t.add_note(
            "src/a.rs".into(),
            NoteSide::New,
            1,
            String::new(),
            "  primero  ".into(),
            100,
        );
        let id2 = t.add_note(
            "src/a.rs".into(),
            NoteSide::Old,
            2,
            String::new(),
            "segundo".into(),
            101,
        );
        assert_eq!(id1, Some(1));
        assert_eq!(id2, Some(2));
        assert_eq!(t.notes[0].text, "primero");

        assert!(t.remove_note(1));
        assert!(!t.remove_note(99));
        let id3 = t.add_note(
            "src/a.rs".into(),
            NoteSide::New,
            3,
            String::new(),
            "tercero".into(),
            102,
        );
        assert_eq!(id3, Some(3));
    }

    #[test]
    fn add_note_recorta_texto_y_cita() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let largo = "á".repeat(MAX_NOTE_CHARS + 50);
        let cita_larga = "é".repeat(MAX_QUOTE_CHARS + 20);
        let id = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                1,
                cita_larga,
                format!("  {largo}  "),
                100,
            )
            .unwrap();
        assert_eq!(id, 1);
        assert_eq!(t.notes[0].text.chars().count(), MAX_NOTE_CHARS);
        assert_eq!(t.notes[0].quote.chars().count(), MAX_QUOTE_CHARS);
    }

    #[test]
    fn pending_notes_ordena_y_mark_notes_sent_solo_marca_pendientes() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let id1 = t
            .add_note(
                "src/b.rs".into(),
                NoteSide::New,
                10,
                "".into(),
                "uno".into(),
                1,
            )
            .unwrap();
        let id2 = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                20,
                "".into(),
                "dos".into(),
                2,
            )
            .unwrap();
        let id3 = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::Old,
                5,
                "".into(),
                "tres".into(),
                3,
            )
            .unwrap();
        let id4 = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                5,
                "".into(),
                "cuatro".into(),
                4,
            )
            .unwrap();

        let orden: Vec<u64> = t.pending_notes().iter().map(|n| n.id).collect();
        assert_eq!(orden, vec![id3, id4, id2, id1]);

        t.mark_notes_sent(&[id2, id3], 500);
        let pendientes: Vec<u64> = t.pending_notes().iter().map(|n| n.id).collect();
        assert_eq!(pendientes, vec![id4, id1]);

        t.mark_notes_sent(&[id2, id4], 900);
        assert_eq!(
            t.notes.iter().find(|n| n.id == id2).unwrap().sent,
            Some(500)
        );
        assert_eq!(
            t.notes.iter().find(|n| n.id == id4).unwrap().sent,
            Some(900)
        );
        assert_eq!(t.notes.iter().find(|n| n.id == id1).unwrap().sent, None);
    }

    #[test]
    fn reopen_notes_solo_reabre_los_ids_indicados() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let id1 = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                1,
                "".into(),
                "uno".into(),
                1,
            )
            .unwrap();
        let id2 = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                2,
                "".into(),
                "dos".into(),
                2,
            )
            .unwrap();
        let id3 = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                3,
                "".into(),
                "tres".into(),
                3,
            )
            .unwrap();

        t.mark_notes_sent(&[id1, id2, id3], 500);
        assert!(t.pending_notes().is_empty());

        t.reopen_notes(&[id2, 999]);
        assert_eq!(
            t.notes.iter().find(|n| n.id == id1).unwrap().sent,
            Some(500)
        );
        assert_eq!(t.notes.iter().find(|n| n.id == id2).unwrap().sent, None);
        assert_eq!(
            t.notes.iter().find(|n| n.id == id3).unwrap().sent,
            Some(500)
        );
        let pendientes: Vec<u64> = t.pending_notes().iter().map(|n| n.id).collect();
        assert_eq!(pendientes, vec![id2]);
    }

    #[test]
    fn tarea_sin_notes_se_lee_y_no_serializa_vacio() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert!(old.notes.is_empty());
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("notes"));

        let mut t = old;
        t.add_note(
            "src/a.rs".into(),
            NoteSide::Old,
            4,
            "x".into(),
            "revisar".into(),
            12,
        );
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""notes""#));
        assert!(json.contains(r#""side":"old""#));
        assert!(!json.contains(r#""sent""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    #[test]
    fn mark_ready_recorta_trunca_y_conserva_resumen_anterior() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        assert_eq!((t.ready, t.summary.as_deref()), (None, None));

        t.mark_ready(Some("   resumen inicial \n\t "), 100);
        assert_eq!(t.ready, Some(100));
        assert_eq!(t.summary.as_deref(), Some("resumen inicial"));

        t.mark_ready(Some("   \n\t  "), 200);
        assert_eq!(t.ready, Some(200));
        assert_eq!(t.summary.as_deref(), Some("resumen inicial"));

        t.mark_ready(None, 300);
        assert_eq!(t.ready, Some(300));
        assert_eq!(t.summary.as_deref(), Some("resumen inicial"));

        let largo = "á".repeat(MAX_SUMMARY_CHARS + 50);
        t.mark_ready(Some(&format!("  {largo}  ")), 400);
        assert_eq!(t.ready, Some(400));
        let resumen = t.summary.as_deref().unwrap();
        assert_eq!(resumen.chars().count(), MAX_SUMMARY_CHARS);
        assert!(resumen.chars().all(|c| c == 'á'));
    }

    #[test]
    fn clear_ready_quita_la_marca_y_conserva_el_resumen() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        assert!(!t.clear_ready());

        t.mark_ready(Some("terminado"), 123);
        assert!(t.clear_ready());
        assert_eq!(t.ready, None);
        assert_eq!(t.summary.as_deref(), Some("terminado"));
        assert!(!t.clear_ready());
    }

    #[test]
    fn tarea_sin_ready_ni_summary_se_lee_y_no_escribe_esas_claves() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.ready, None);
        assert_eq!(old.summary, None);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("ready"));
        assert!(!json.contains("summary"));

        let mut t = old;
        t.mark_ready(Some("resumen"), 555);
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""ready":555"#));
        assert!(json.contains(r#""summary":"resumen""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    #[test]
    fn valid_link_acepta_y_rechaza_urls() {
        assert_eq!(
            valid_link("http://example.com/1"),
            Some("http://example.com/1".into())
        );
        assert_eq!(
            valid_link("  https://example.com/issues/42  "),
            Some("https://example.com/issues/42".into())
        );
        assert_eq!(
            valid_link("HTTPS://Example.COM/T-1"),
            Some("HTTPS://Example.COM/T-1".into())
        );
        assert_eq!(
            valid_link("Http://localhost:8080/x"),
            Some("Http://localhost:8080/x".into())
        );

        assert_eq!(valid_link(""), None);
        assert_eq!(valid_link("   "), None);
        assert_eq!(valid_link("file:///etc/passwd"), None);
        assert_eq!(valid_link("javascript:alert(1)"), None);
        assert_eq!(valid_link("https://example.com/con espacio"), None);
        assert_eq!(valid_link("https://example.com/a\nb"), None);
        assert_eq!(valid_link("https://example.com/a\x00b"), None);
        assert_eq!(valid_link("http://"), None);
        assert_eq!(valid_link("https://"), None);
        assert_eq!(valid_link("HTTPS://"), None);

        let exacto = format!("https://{}", "a".repeat(2000 - 8));
        assert_eq!(valid_link(&exacto), Some(exacto));
        let demasiado_largo = format!("https://{}", "a".repeat(2001 - 8));
        assert_eq!(valid_link(&demasiado_largo), None);
    }

    #[test]
    fn agent_task_count_cuenta_solo_tareas_lanzadas_de_agente() {
        let mut tareas = [
            make_task(1, TaskStatus::Pending, 1),
            make_task(2, TaskStatus::Active, 2),
            make_task(3, TaskStatus::WithPr, 3),
            make_task(4, TaskStatus::Closed, 4),
            make_task(5, TaskStatus::Pending, 5),
            make_task(6, TaskStatus::Active, 6),
            make_task(7, TaskStatus::WithPr, 7),
            make_task(8, TaskStatus::Closed, 8),
        ];
        for t in &mut tareas[0..4] {
            t.by_agent = true;
        }
        assert_eq!(agent_task_count(&tareas), 2);
    }

    #[test]
    fn tarea_sin_by_agent_ni_link_se_lee_y_no_escribe_esas_claves() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert!(!old.by_agent);
        assert_eq!(old.link, None);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("by_agent"));
        assert!(!json.contains("link"));

        let mut t = old;
        t.by_agent = true;
        t.link = Some("https://example.invalid/issues/9".into());
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""by_agent":true"#));
        assert!(json.contains(r#""link":"https://example.invalid/issues/9""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    #[test]
    fn tarea_sin_profile_se_lee_y_no_escribe_la_clave() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.profile, None);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("profile"));

        let mut t = old;
        t.profile = Some("rapido".into());
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""profile":"rapido""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    fn make_resume(agent: &str, session: &str, cwd: &str) -> ResumeInfo {
        ResumeInfo {
            agent: agent.into(),
            session: session.into(),
            cwd: PathBuf::from(cwd),
        }
    }

    #[test]
    fn record_conversation_agrega_y_actualiza_sin_duplicar() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let s1 = "550e8400-e29b-41d4-a716-446655440001";

        t.record_conversation(
            &make_resume("claude", s1, "/tmp/a"),
            Some("rapido".into()),
            100,
            false,
        );
        assert_eq!(t.conversations.len(), 1);
        assert_eq!(
            t.conversations[0],
            Conversation {
                agent: "claude".into(),
                session: s1.into(),
                cwd: PathBuf::from("/tmp/a"),
                profile: Some("rapido".into()),
                started: 100,
                last_used: 100,
                refine: false,
            }
        );

        t.record_conversation(&make_resume("claude", s1, "/tmp/b"), None, 200, false);
        assert_eq!(t.conversations.len(), 1);
        assert_eq!(t.conversations[0].cwd, PathBuf::from("/tmp/b"));
        assert_eq!(t.conversations[0].started, 100);
        assert_eq!(t.conversations[0].last_used, 200);
        assert_eq!(t.conversations[0].profile.as_deref(), Some("rapido"));

        t.record_conversation(
            &make_resume("claude", s1, "/tmp/c"),
            Some("lento".into()),
            300,
            false,
        );
        assert_eq!(t.conversations.len(), 1);
        assert_eq!(t.conversations[0].cwd, PathBuf::from("/tmp/c"));
        assert_eq!(t.conversations[0].started, 100);
        assert_eq!(t.conversations[0].last_used, 300);
        assert_eq!(t.conversations[0].profile.as_deref(), Some("rapido"));
    }

    #[test]
    fn record_conversation_distingue_mismo_id_en_otro_agente() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let s1 = "550e8400-e29b-41d4-a716-446655440001";

        t.record_conversation(&make_resume("claude", s1, "/tmp/a"), None, 100, false);
        t.record_conversation(&make_resume("codex", s1, "/tmp/a"), None, 150, false);

        assert_eq!(t.conversations.len(), 2);
        assert_eq!(t.conversations[0].agent, "claude");
        assert_eq!(t.conversations[1].agent, "codex");
    }

    #[test]
    fn record_conversation_respeta_tope_de_cincuenta_y_conserva_la_nueva() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        for i in 0..MAX_CONVERSATIONS {
            let sid = format!("550e8400-e29b-41d4-a716-44665544{:04x}", i);
            let ts = if i == 7 { 5 } else { 100 + i as u64 };
            t.record_conversation(&make_resume("claude", &sid, "/tmp/a"), None, ts, false);
        }
        assert_eq!(t.conversations.len(), MAX_CONVERSATIONS);

        let nueva = "550e8400-e29b-41d4-a716-44665544ffff";
        t.record_conversation(&make_resume("claude", nueva, "/tmp/a"), None, 1, false);

        assert_eq!(t.conversations.len(), MAX_CONVERSATIONS);
        let eliminada = format!("550e8400-e29b-41d4-a716-44665544{:04x}", 7);
        assert!(!t.conversations.iter().any(|c| c.session == eliminada));
        assert!(t.conversations.iter().any(|c| c.session == nueva));
    }

    #[test]
    fn recent_conversations_ordena_por_ultimo_uso_y_desempata_por_orden_inverso() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let s1 = "550e8400-e29b-41d4-a716-446655440001";
        let s2 = "550e8400-e29b-41d4-a716-446655440002";
        let s3 = "550e8400-e29b-41d4-a716-446655440003";
        let s4 = "550e8400-e29b-41d4-a716-446655440004";

        t.record_conversation(&make_resume("claude", s1, "/tmp/a"), None, 100, false);
        t.record_conversation(&make_resume("claude", s2, "/tmp/a"), None, 200, false);
        t.record_conversation(&make_resume("claude", s3, "/tmp/a"), None, 200, false);
        t.record_conversation(&make_resume("claude", s4, "/tmp/a"), None, 50, false);

        let orden: Vec<&str> = t
            .recent_conversations()
            .into_iter()
            .map(|c| c.session.as_str())
            .collect();
        assert_eq!(orden, vec![s3, s2, s1, s4]);

        t.touch_conversation("claude", s4, 500);
        t.touch_conversation("claude", "inexistente", 999);
        let orden: Vec<&str> = t
            .recent_conversations()
            .into_iter()
            .map(|c| c.session.as_str())
            .collect();
        assert_eq!(orden, vec![s4, s3, s2, s1]);
        assert_eq!(t.conversations[3].started, 50);
        assert_eq!(t.conversations[3].last_used, 500);
    }

    #[test]
    fn tarea_sin_conversations_se_lee_vacia_y_no_escribe_la_clave() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert!(old.conversations.is_empty());
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("conversations"));

        let mut t = old;
        let s1 = "550e8400-e29b-41d4-a716-446655440001";
        let s2 = "550e8400-e29b-41d4-a716-446655440002";
        t.record_conversation(
            &make_resume("claude", s1, "/tmp/a"),
            Some("predeterminado".into()),
            100,
            false,
        );
        t.record_conversation(&make_resume("codex", s2, "/tmp/b"), None, 200, false);

        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""conversations""#));
        assert!(json.contains(r#""profile":"predeterminado""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    fn propuesta(what: &str) -> Proposal {
        Proposal::new(what, "", &[], 1).unwrap()
    }

    #[test]
    fn tarea_y_conversacion_sin_los_campos_del_refinador_se_leen_y_no_los_escriben() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(
            (&old.proposal, &old.original, old.refine_tab),
            (&None, &None, None)
        );
        let json = serde_json::to_string(&old).unwrap();
        for key in ["proposal", "original", "refine_tab"] {
            assert!(!json.contains(key), "{key}");
        }

        let conv: Conversation =
            serde_json::from_str(r#"{"agent":"claude","session":"s1","cwd":"/tmp/a"}"#).unwrap();
        assert!(!conv.refine);
        assert!(!serde_json::to_string(&conv).unwrap().contains("refine"));
    }

    #[test]
    fn los_campos_del_refinador_van_y_vuelven_en_json() {
        let mut t = make_task(8, TaskStatus::Pending, 1);
        t.proposal = Some(Proposal::new("qué", "cómo", &["uno".into(), "dos".into()], 42).unwrap());
        t.original = Some("lo que escribió la persona".into());
        t.refine_tab = Some(TabId(9));
        t.record_conversation(&make_resume("claude", "s1", "/tmp/a"), None, 5, true);
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""refine_tab":9"#));
        assert!(json.contains(r#""refine":true"#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);

        let minimal: Proposal = serde_json::from_str(r#"{"what":"solo qué"}"#).unwrap();
        assert_eq!(
            minimal,
            Proposal {
                what: "solo qué".into(),
                how: String::new(),
                criteria: Vec::new(),
                created: 0,
            }
        );
    }

    #[test]
    fn el_texto_de_la_propuesta_en_los_cuatro_casos() {
        let criteria = ["pasa los tests".to_string(), "sin warnings".to_string()];
        let text = |how: &str, criteria: &[String]| {
            Proposal::new("  Agregar X \n", how, criteria, 1)
                .unwrap()
                .text()
        };
        assert_eq!(text(" \n ", &[]), "Agregar X");
        assert_eq!(
            text("  en a.rs\n\ny b.rs\n", &[]),
            "Agregar X\n\nCómo:\nen a.rs\n\ny b.rs"
        );
        assert_eq!(
            text("", &criteria),
            "Agregar X\n\nCriterios de aceptación:\n- [ ] pasa los tests\n- [ ] sin warnings"
        );
        assert_eq!(
            text("en a.rs", &criteria),
            "Agregar X\n\nCómo:\nen a.rs\n\nCriterios de aceptación:\n- [ ] pasa los tests\n- [ ] sin warnings"
        );
    }

    #[test]
    fn los_criterios_quedan_en_una_linea_y_sin_vacios() {
        let criteria = [
            String::new(),
            " \n\t ".into(),
            "  uno\ndos\r\ntres  ".into(),
            "cuatro".into(),
        ];
        let proposal = Proposal::new("qué", "", &criteria, 7).unwrap();
        assert_eq!(proposal.criteria, ["uno dos tres", "cuatro"]);
        assert_eq!(proposal.created, 7);
    }

    #[test]
    fn propuesta_vacia_o_demasiado_larga_es_un_error() {
        assert_eq!(
            Proposal::new(" \n ", "cómo", &["c".into()], 1),
            Err("falta qué hacer")
        );
        let exacta = "á".repeat(MAX_DESCRIPTION_CHARS);
        assert!(Proposal::new(&exacta, "", &[], 1).is_ok());
        let error = Err("la propuesta es demasiado larga (máximo 20000 caracteres)");
        assert_eq!(Proposal::new(&format!("{exacta}á"), "", &[], 1), error);
        assert_eq!(Proposal::new(&exacta, "x", &[], 1), error);
    }

    #[test]
    fn aceptar_dos_propuestas_conserva_el_texto_de_la_persona() {
        let mut t = make_task(1, TaskStatus::Pending, 1);
        t.description = "idea".into();
        assert!(!t.accept_proposal());

        t.proposal = Some(propuesta("primera"));
        assert!(t.accept_proposal());
        assert_eq!(t.description, "primera");
        assert_eq!(t.original.as_deref(), Some("idea"));
        assert_eq!(t.proposal, None);

        t.proposal = Some(propuesta("segunda"));
        assert!(t.accept_proposal());
        assert_eq!(t.description, "segunda");
        assert_eq!(t.original.as_deref(), Some("idea"));
    }

    #[test]
    fn aceptar_sin_descripcion_o_con_la_misma_no_guarda_original() {
        for description in ["", "igual"] {
            let mut t = make_task(1, TaskStatus::Pending, 1);
            t.description = description.into();
            t.proposal = Some(propuesta("igual"));
            assert!(t.accept_proposal());
            assert_eq!(t.description, "igual");
            assert_eq!(t.original, None);
        }
    }

    #[test]
    fn una_tarea_lanzada_no_acepta_la_propuesta_ni_vuelve_al_original() {
        for status in [TaskStatus::Active, TaskStatus::WithPr, TaskStatus::Closed] {
            let mut t = make_task(1, status, 1);
            t.description = "actual".into();
            t.original = Some("antes".into());
            t.proposal = Some(propuesta("nueva"));
            let before = t.clone();
            assert!(!t.accept_proposal());
            assert!(!t.restore_original());
            assert_eq!(t, before);
        }
    }

    #[test]
    fn descartar_la_propuesta_no_cambia_la_descripcion() {
        let mut t = make_task(1, TaskStatus::Pending, 1);
        t.description = "idea".into();
        assert!(!t.discard_proposal());
        t.proposal = Some(propuesta("nueva"));
        assert!(t.discard_proposal());
        assert_eq!(t.proposal, None);
        assert_eq!(t.description, "idea");
        assert_eq!(t.original, None);
    }

    #[test]
    fn restaurar_vuelve_al_original_una_vez() {
        let mut t = make_task(1, TaskStatus::Pending, 1);
        t.description = "idea".into();
        assert!(!t.restore_original());
        t.refine_description("refinada".into());
        assert!(t.restore_original());
        assert_eq!(t.description, "idea");
        assert_eq!(t.original, None);
        assert!(!t.restore_original());
    }

    #[test]
    fn record_conversation_solo_puede_pasar_a_ser_de_refinador() {
        let mut t = make_task(1, TaskStatus::Pending, 1);
        let normal = make_resume("claude", "s1", "/tmp/a");
        t.record_conversation(&normal, None, 1, false);
        assert!(!t.conversations[0].refine);
        t.record_conversation(&normal, None, 2, true);
        assert!(t.conversations[0].refine);
        t.record_conversation(&normal, None, 3, false);
        assert!(t.conversations[0].refine);

        t.record_conversation(&make_resume("claude", "s2", "/tmp/a"), None, 4, true);
        assert!(t.conversations[1].refine);
    }

    #[test]
    fn verificacion_y_fallos_son_opcionales_y_se_limpian() {
        use crate::verify::{StepEnd, VerifyOutcome, VerifyStep};

        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.verification, None);
        assert_eq!(old.verify_failures, 0);
        let old_json = serde_json::to_string(&old).unwrap();
        assert!(!old_json.contains("verification"));
        assert!(!old_json.contains("verify_failures"));

        let mut t = old;
        assert!(!t.clear_verify_failures());
        t.verify_failures = 2;
        t.verification = Some(Verification {
            outcome: VerifyOutcome::Failed,
            head: Some("abc123".into()),
            finished: 500,
            steps: vec![VerifyStep {
                name: "Tests".into(),
                run: None,
                end: StepEnd::Failed,
                code: Some(101),
                secs: 12,
            }],
        });

        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""verification""#));
        assert!(json.contains(r#""verify_failures":2"#));
        assert!(json.contains(r#""outcome":"failed""#));
        assert!(json.contains(r#""end":"failed""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);

        assert!(t.clear_verify_failures());
        assert_eq!(t.verify_failures, 0);
        assert!(!t.clear_verify_failures());
    }

    #[test]
    fn set_summary_recorta_sin_marcar_lista_y_respeta_resumen_previo() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        assert!(!t.set_summary(None));
        assert!(!t.set_summary(Some("   \n\t ")));
        assert_eq!(t.summary, None);
        assert_eq!(t.ready, None);

        assert!(t.set_summary(Some("  hecho  ")));
        assert_eq!(t.summary.as_deref(), Some("hecho"));
        assert_eq!(t.ready, None);

        assert!(!t.set_summary(Some("hecho")));
        assert!(!t.set_summary(Some("   ")));
        assert_eq!(t.summary.as_deref(), Some("hecho"));

        let largo = "á".repeat(MAX_SUMMARY_CHARS + 50);
        assert!(t.set_summary(Some(&largo)));
        assert_eq!(
            t.summary.as_deref().map(|s| s.chars().count()),
            Some(MAX_SUMMARY_CHARS)
        );
        assert_eq!(t.ready, None);
    }

    #[test]
    fn campos_de_revision_son_opcionales_y_van_y_vuelven_en_json() {
        use crate::reviewer::{CriterionReport, CriterionResult};

        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.review, None);
        assert!(!old.review_pending);
        assert!(!old.review_used);
        assert!(!old.skip_review);
        let old_json = serde_json::to_string(&old).unwrap();
        assert!(!old_json.contains("review"));
        assert!(!old_json.contains("skip_review"));

        let mut t = old;
        t.review_pending = true;
        t.review_used = true;
        t.skip_review = true;
        t.review = Some(AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("abc1234".into()),
            finished: 900,
            reviewer: "agy".into(),
            reason: String::new(),
            important: 1,
            minor: 2,
            criteria: vec![CriterionReport {
                text: "Sin regresiones".into(),
                result: CriterionResult::Met,
                reason: "Todo pasa".into(),
            }],
        });

        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""review":"#));
        assert!(json.contains(r#""review_pending":true"#));
        assert!(json.contains(r#""review_used":true"#));
        assert!(json.contains(r#""skip_review":true"#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }

    #[test]
    fn set_reviewer_notes_reemplaza_solo_pendientes_del_revisor_y_respeta_limites() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        let humana_id = t
            .add_note(
                "src/a.rs".into(),
                NoteSide::Old,
                4,
                "vieja".into(),
                "nota humana".into(),
                11,
            )
            .unwrap();

        t.set_reviewer_notes(
            &[
                PlacedComment {
                    path: "src/b.rs".into(),
                    line: 10,
                    quote: "uno".into(),
                    importance: Importance::Important,
                    text: "enviada luego".into(),
                },
                PlacedComment {
                    path: "src/c.rs".into(),
                    line: 20,
                    quote: "dos".into(),
                    importance: Importance::Minor,
                    text: "pendiente vieja".into(),
                },
            ],
            20,
        );
        let enviada_id = t
            .notes
            .iter()
            .find(|n| n.text == "enviada luego")
            .unwrap()
            .id;
        t.mark_notes_sent(&[enviada_id], 25);

        let texto_largo = "x".repeat(MAX_NOTE_CHARS + 50);
        let cita_larga = "q".repeat(MAX_QUOTE_CHARS + 50);
        t.set_reviewer_notes(
            &[
                PlacedComment {
                    path: "src/vacio.rs".into(),
                    line: 1,
                    quote: String::new(),
                    importance: Importance::Important,
                    text: "   \n ".into(),
                },
                PlacedComment {
                    path: "src/d.rs".into(),
                    line: 30,
                    quote: cita_larga,
                    importance: Importance::Important,
                    text: texto_largo,
                },
            ],
            30,
        );

        assert_eq!(t.notes.len(), 3);
        assert!(
            t.notes
                .iter()
                .any(|n| n.id == humana_id && n.reviewer.is_none())
        );
        assert!(
            t.notes
                .iter()
                .any(|n| n.id == enviada_id && n.sent == Some(25))
        );
        assert!(!t.notes.iter().any(|n| n.text == "pendiente vieja"));

        let nueva = t.notes.iter().find(|n| n.path == "src/d.rs").unwrap();
        assert_eq!(nueva.side, NoteSide::New);
        assert_eq!(nueva.reviewer, Some(Importance::Important));
        assert_eq!(nueva.sent, None);
        assert_eq!(nueva.created, 30);
        assert_eq!(nueva.text.chars().count(), MAX_NOTE_CHARS);
        assert_eq!(nueva.quote.chars().count(), MAX_QUOTE_CHARS);
        assert!(nueva.id > enviada_id);
    }

    #[test]
    fn pending_important_notes_filtra_y_conserva_el_orden_de_pending_notes() {
        let mut t = make_task(1, TaskStatus::Active, 10);
        t.add_note(
            "src/a.rs".into(),
            NoteSide::New,
            1,
            String::new(),
            "humana".into(),
            11,
        );
        t.set_reviewer_notes(
            &[
                PlacedComment {
                    path: "src/z.rs".into(),
                    line: 5,
                    quote: String::new(),
                    importance: Importance::Important,
                    text: "tercera".into(),
                },
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 9,
                    quote: String::new(),
                    importance: Importance::Important,
                    text: "segunda".into(),
                },
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 2,
                    quote: String::new(),
                    importance: Importance::Minor,
                    text: "menor".into(),
                },
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 3,
                    quote: String::new(),
                    importance: Importance::Important,
                    text: "primera".into(),
                },
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 1,
                    quote: String::new(),
                    importance: Importance::Important,
                    text: "ya enviada".into(),
                },
            ],
            20,
        );
        let enviada = t.notes.iter().find(|n| n.text == "ya enviada").unwrap().id;
        t.mark_notes_sent(&[enviada], 25);

        let texts: Vec<&str> = t
            .pending_important_notes()
            .into_iter()
            .map(|n| n.text.as_str())
            .collect();
        assert_eq!(texts, vec!["primera", "segunda", "tercera"]);
    }

    #[test]
    fn settle_interrupted_review_cubre_todos_los_casos() {
        let mut sin_pendiente = make_task(1, TaskStatus::Active, 10);
        assert!(!sin_pendiente.settle_interrupted_review(100));
        assert_eq!(sin_pendiente.review, None);
        assert_eq!(sin_pendiente.ready, None);

        let mut cerrada = make_task(2, TaskStatus::Closed, 10);
        cerrada.review_pending = true;
        assert!(cerrada.settle_interrupted_review(100));
        assert!(!cerrada.review_pending);
        assert_eq!(cerrada.review, None);
        assert_eq!(cerrada.ready, None);

        let mut sin_importantes = make_task(3, TaskStatus::Active, 10);
        sin_importantes.review_pending = true;
        sin_importantes.set_reviewer_notes(
            &[PlacedComment {
                path: "src/a.rs".into(),
                line: 1,
                quote: String::new(),
                importance: Importance::Minor,
                text: "solo menor".into(),
            }],
            50,
        );
        assert!(sin_importantes.settle_interrupted_review(200));
        assert!(!sin_importantes.review_pending);
        assert_eq!(sin_importantes.ready, Some(200));
        assert_eq!(
            sin_importantes.review,
            Some(AgentReview {
                outcome: ReviewOutcome::Failed,
                head: None,
                finished: 200,
                reviewer: String::new(),
                reason: "se interrumpió antes de terminar".into(),
                important: 0,
                minor: 0,
                criteria: Vec::new(),
            })
        );

        let mut con_importantes = make_task(4, TaskStatus::Active, 10);
        con_importantes.review_pending = true;
        let previa = AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("1234567".into()),
            finished: 80,
            reviewer: "agy".into(),
            reason: String::new(),
            important: 1,
            minor: 0,
            criteria: Vec::new(),
        };
        con_importantes.review = Some(previa.clone());
        con_importantes.set_reviewer_notes(
            &[PlacedComment {
                path: "src/a.rs".into(),
                line: 1,
                quote: String::new(),
                importance: Importance::Important,
                text: "importante".into(),
            }],
            80,
        );
        assert!(con_importantes.settle_interrupted_review(300));
        assert!(!con_importantes.review_pending);
        assert_eq!(con_importantes.review, Some(previa));
        assert_eq!(con_importantes.ready, Some(300));
    }

    #[test]
    fn ci_watching_se_omite_si_es_falso_y_lee_json_viejo_sin_el_campo() {
        let mut t = make_task(1, TaskStatus::WithPr, 10);
        assert!(!t.ci_watching);

        let json_falso = serde_json::to_string(&t).unwrap();
        assert!(!json_falso.contains("ci_watching"));

        let leida: Task = serde_json::from_str(&json_falso).unwrap();
        assert!(!leida.ci_watching);

        t.ci_watching = true;
        let json_cierto = serde_json::to_string(&t).unwrap();
        assert!(json_cierto.contains("\"ci_watching\":true"));
        let leida_cierta: Task = serde_json::from_str(&json_cierto).unwrap();
        assert!(leida_cierta.ci_watching);
    }

    #[test]
    fn campos_de_ci_se_omiten_por_defecto_van_y_vuelven_y_leen_json_viejo() {
        let old: Task = serde_json::from_str(r#"{"id":7,"title":"vieja"}"#).unwrap();
        assert_eq!(old.ci_failures, 0);
        assert_eq!(old.ci_sent, None);
        let old_json = serde_json::to_string(&old).unwrap();
        assert!(!old_json.contains("ci_failures"));
        assert!(!old_json.contains("ci_sent"));

        let mut t = make_task(8, TaskStatus::WithPr, 10);
        assert_eq!(t.ci_failures, 0);
        assert_eq!(t.ci_sent, None);
        let default_json = serde_json::to_string(&t).unwrap();
        assert!(!default_json.contains("ci_failures"));
        assert!(!default_json.contains("ci_sent"));

        t.ci_failures = 2;
        t.ci_sent = Some("abc1234".into());
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains(r#""ci_failures":2"#));
        assert!(json.contains(r#""ci_sent":"abc1234""#));
        assert_eq!(serde_json::from_str::<Task>(&json).unwrap(), t);
    }
}
