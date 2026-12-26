use std::collections::{HashMap, HashSet};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use hw_core::config::ReviewerProfile;
use hw_core::note::reviewer_message;
use hw_core::reviewer::{
    PlacedComment, REVIEW_INSTRUCTIONS, REVIEW_SCHEMA, acceptance_criteria, parse_review,
    place_comments, review_prompt,
};
use hw_core::verify::parse_tree_state;
use hw_core::{
    AgentReview, AgentState, CriterionReport, Importance, PaneId, Profile, ReviewArgs,
    ReviewOutcome, Task, TaskId, paths,
};
use hw_term::CommandSpec;

use crate::App;
use crate::note_send::paste_and_submit;
use crate::review::review_base;
use crate::task_launch::{StepResult, git_env, split_profile};
use crate::task_modal::unix_now;
use crate::verify_gate::Gate;

pub(crate) const PREPARE_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const REVIEW_TIMEOUT: Duration = Duration::from_secs(15 * 60);
pub(crate) const CLEANUP_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const COPY_PREFIX: &str = "heavyweight-revisor-";

const PREPARE_SCRIPT: &str = r#"set -e
src=$1 copy=$2 base=$3 head=$4
if [ -z "$head" ]; then
  [ -z "$(git -C "$src" status --porcelain)" ] || { echo 'hay cambios sin commit' >&2; exit 1; }
  head=$(git -C "$src" rev-parse HEAD)
fi
base=$(git -C "$src" merge-base "$base" "$head")
printf '%s\0%s\0' "$head" "$base"
git -C "$src" diff --name-only --no-renames -z "$base" "$head"
if git -C "$src" diff --quiet "$base" "$head"; then exit 0; fi
git clone --quiet --no-hardlinks --no-checkout --origin origin -- "$src" "$copy"
git -C "$copy" remote remove origin
git -C "$copy" -c core.hooksPath=/dev/null checkout --quiet --detach "$head""#;

const CLEANUP_SCRIPT: &str =
    r#"for i in 1 2 3 4 5; do rm -rf -- "$@" && exit 0; sleep 0.2; done; exit 1"#;

const SWEEP_SCRIPT: &str = r#"for d in "$1"/heavyweight-revisor-*; do
  [ -d "$d" ] && [ ! -L "$d" ] || continue
  pid=${d##*-}
  case "$pid" in
    ""|*[!0-9]*) continue ;;
  esac
  kill -0 "$pid" 2>/dev/null || rm -rf -- "$d"
done"#;

const MAX_QUOTE_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FAILURE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub(crate) head: String,
    pub(crate) base: String,
    pub(crate) changed: Vec<String>,
}

impl Prepared {
    pub(crate) fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }
}

pub(crate) fn copies_root(temp: &Path, pid: u32) -> PathBuf {
    temp.join(format!("{COPY_PREFIX}{pid}"))
}

pub(crate) fn copy_path(root: &Path, task: TaskId, n: u64) -> PathBuf {
    root.join(format!("{}-{n}", task.0))
}

pub(crate) fn create_copies_root(root: &Path) -> std::io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(root) {
        Ok(()) => {
            std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(root)?;
            if meta.file_type().is_dir() {
                std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
                Ok(())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "la ruta existe y no es una carpeta",
                ))
            }
        }
        Err(err) => Err(err),
    }
}

pub(crate) fn prepare_spec(
    src: &Path,
    copy: &Path,
    base: &str,
    head: Option<&str>,
    mut env: Vec<(String, String)>,
) -> CommandSpec {
    env.push(("GIT_LFS_SKIP_SMUDGE".to_string(), "1".to_string()));
    CommandSpec {
        program: "/bin/sh".to_string(),
        args: vec![
            "-c".to_string(),
            PREPARE_SCRIPT.to_string(),
            "sh".to_string(),
            src.to_string_lossy().into_owned(),
            copy.to_string_lossy().into_owned(),
            base.to_string(),
            head.unwrap_or("").to_string(),
        ],
        cwd: None,
        env,
        timeout: Some(PREPARE_TIMEOUT),
    }
}

fn is_commit_hash(s: &str) -> bool {
    (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn parse_prepared(stdout: &str) -> Option<Prepared> {
    let mut parts = stdout.split('\0');
    let head = parts.next()?;
    let base = parts.next()?;
    if !is_commit_hash(head) || !is_commit_hash(base) {
        return None;
    }
    let changed = parts
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    Some(Prepared {
        head: head.to_string(),
        base: base.to_string(),
        changed,
    })
}

pub(crate) fn review_spec(
    program: String,
    args: Vec<String>,
    copy: PathBuf,
    env: Vec<(String, String)>,
) -> CommandSpec {
    CommandSpec {
        program,
        args,
        cwd: Some(copy),
        env,
        timeout: Some(REVIEW_TIMEOUT),
    }
}

pub(crate) fn cleanup_spec(paths: &[PathBuf]) -> CommandSpec {
    let mut args = Vec::with_capacity(paths.len() + 3);
    args.push("-c".to_string());
    args.push(CLEANUP_SCRIPT.to_string());
    args.push("sh".to_string());
    for path in paths {
        args.push(path.to_string_lossy().into_owned());
    }
    CommandSpec {
        program: "/bin/sh".to_string(),
        args,
        cwd: None,
        env: Vec::new(),
        timeout: Some(CLEANUP_TIMEOUT),
    }
}

pub(crate) fn sweep_spec(temp: &Path) -> CommandSpec {
    CommandSpec {
        program: "/bin/sh".to_string(),
        args: vec![
            "-c".to_string(),
            SWEEP_SCRIPT.to_string(),
            "sh".to_string(),
            temp.to_string_lossy().into_owned(),
        ],
        cwd: None,
        env: Vec::new(),
        timeout: Some(CLEANUP_TIMEOUT),
    }
}

pub(crate) fn quote_at(copy: &Path, path: &str, line: u32) -> String {
    let Some(index) = line.checked_sub(1).map(|n| n as usize) else {
        return String::new();
    };
    let rel = Path::new(path);
    let mut components = rel.components();
    if components.clone().next().is_none()
        || !components.all(|component| matches!(component, Component::Normal(_)))
    {
        return String::new();
    }
    let Ok(copy_root) = std::fs::canonicalize(copy) else {
        return String::new();
    };
    let Ok(target) = std::fs::canonicalize(copy_root.join(rel)) else {
        return String::new();
    };
    if !target.starts_with(&copy_root) {
        return String::new();
    }
    let Ok(meta) = std::fs::metadata(&target) else {
        return String::new();
    };
    if !meta.is_file() || meta.len() > MAX_QUOTE_FILE_BYTES {
        return String::new();
    }
    let Ok(bytes) = std::fs::read(&target) else {
        return String::new();
    };
    if bytes.len() as u64 > MAX_QUOTE_FILE_BYTES {
        return String::new();
    }
    let Some(raw) = bytes.split(|&b| b == b'\n').nth(index) else {
        return String::new();
    };
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    String::from_utf8_lossy(raw).into_owned()
}

pub(crate) fn failure_reason(result: &StepResult) -> String {
    if result.timed_out {
        return "pasó de 15 minutos".to_string();
    }
    if result.code.is_none() && result.stderr.contains("No such file or directory") {
        return "no se encontró el programa".to_string();
    }
    if let Some(line) = result
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        return line.chars().take(MAX_FAILURE_CHARS).collect();
    }
    "terminó con un error".to_string()
}

fn prepare_failure(result: &StepResult) -> String {
    if result.timed_out {
        return "la copia del proyecto tardó demasiado".to_string();
    }
    failure_reason(result)
}

pub(crate) fn reviewer_label(profile: &Profile) -> String {
    let agent = hw_core::agent::display_name(profile.agent.trim());
    let parts: Vec<&str> = [agent.as_str(), profile.model.trim(), profile.effort.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(" · ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AutoReview {
    Ready,
    SameModel,
    Unavailable(String),
    Start,
}

pub(crate) fn decide_auto(
    task: &Task,
    reviewer: &ReviewerProfile,
    same_model: bool,
    head: Option<&str>,
) -> AutoReview {
    if task.worktree.is_none()
        || matches!(reviewer, ReviewerProfile::Off)
        || task.skip_review
        || task.review_used
    {
        return AutoReview::Ready;
    }
    if let (Some(head), Some(review)) = (head, task.review.as_ref())
        && review.head.as_deref() == Some(head)
        && matches!(
            review.outcome,
            ReviewOutcome::Reviewed | ReviewOutcome::Cancelled
        )
    {
        return AutoReview::Ready;
    }
    match reviewer {
        ReviewerProfile::Missing(name) => {
            AutoReview::Unavailable(format!("el perfil «{name}» no existe"))
        }
        ReviewerProfile::Unable(name) => {
            AutoReview::Unavailable(format!("el agente del perfil «{name}» no puede revisar"))
        }
        ReviewerProfile::Off => AutoReview::Ready,
        ReviewerProfile::Ready(_) => {
            if same_model {
                AutoReview::SameModel
            } else {
                AutoReview::Start
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AfterVerified {
    Ready,
    Reviewing,
    Comments(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HeldReviewAction {
    Continue,
    Comments(String),
    Reviewing,
}

fn take_task_review_comments(task: &mut Task, now: u64) -> Option<(Vec<u64>, String)> {
    let notes = task.pending_important_notes();
    let head = task
        .review
        .as_ref()
        .and_then(|r| r.head.as_deref())
        .unwrap_or("");
    let message = reviewer_message(&notes, head)?;
    let ids: Vec<u64> = notes.iter().map(|n| n.id).collect();
    task.mark_notes_sent(&ids, now);
    task.review_pending = false;
    task.review_used = true;
    Some((ids, message))
}

pub(crate) fn settle_sent_review(task: &mut Task, gate: &mut Gate) -> bool {
    if !gate.holds_review(task.id) || !task.pending_important_notes().is_empty() {
        return false;
    }
    gate.take_held(task.id);
    task.review_pending = false;
    task.review_used = true;
    gate.mark_written(task.id);
    true
}

fn release_task(task: &mut Task, verifying: bool, now: u64) {
    if !task.review_pending {
        return;
    }
    task.review_pending = false;
    if !task.is_closed() && !verifying {
        task.mark_ready(None, now);
    }
}

fn delivered_review_label(count: usize) -> String {
    if count == 1 {
        "El agente recibió 1 comentario importante del revisor".to_string()
    } else {
        format!("El agente recibió {count} comentarios importantes del revisor")
    }
}

fn resolve_held_review(
    gate: &mut Gate,
    task: &mut Task,
    waiting: bool,
    now: u64,
) -> HeldReviewAction {
    if !gate.holds_review(task.id) {
        return HeldReviewAction::Continue;
    }
    if waiting {
        gate.take_held(task.id);
        match take_task_review_comments(task, now) {
            Some((_, message)) => HeldReviewAction::Comments(message),
            None => {
                task.review_pending = false;
                HeldReviewAction::Continue
            }
        }
    } else {
        task.review_pending = true;
        HeldReviewAction::Reviewing
    }
}

fn decide_manual(reviewer: &ReviewerProfile, same_model: bool) -> Result<(), String> {
    match reviewer {
        ReviewerProfile::Off => Err("Elige el perfil del revisor en ⌘,".to_string()),
        ReviewerProfile::Missing(name) => {
            Err(format!("No se pudo revisar: el perfil «{name}» no existe"))
        }
        ReviewerProfile::Unable(name) => Err(format!(
            "No se pudo revisar: el agente del perfil «{name}» no puede revisar"
        )),
        ReviewerProfile::Ready(_) => {
            if same_model {
                Err(
                    "El revisor usa el mismo agente y modelo que programó: elige otro perfil en ⌘,"
                        .to_string(),
                )
            } else {
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReviewEnd {
    Reviewed,
    Failed(String),
    Outdated,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReviewSave {
    None,
    Reviewed,
    Failed(String),
    FailedUnlessReviewed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewResolution {
    pub(crate) save: ReviewSave,
    pub(crate) toast: Option<String>,
    pub(crate) ready: bool,
    pub(crate) hold: bool,
    pub(crate) deliver: bool,
}

pub(crate) fn resolve_review_end(
    end: ReviewEnd,
    automatic: bool,
    busy: bool,
    important: bool,
    agent: Option<(PaneId, AgentState, bool)>,
) -> ReviewResolution {
    match end {
        ReviewEnd::Reviewed => {
            if important {
                let agent_reports = agent.is_some_and(|(_, _, reported)| reported);
                if busy || agent_reports {
                    ReviewResolution {
                        save: ReviewSave::Reviewed,
                        toast: None,
                        ready: false,
                        hold: true,
                        deliver: !busy,
                    }
                } else {
                    ReviewResolution {
                        save: ReviewSave::Reviewed,
                        toast: Some(
                            "El revisor dejó comentarios importantes, pero el agente no está abierto para recibirlos"
                                .to_string(),
                        ),
                        ready: automatic && !busy,
                        hold: false,
                        deliver: false,
                    }
                }
            } else {
                ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: automatic && !busy,
                    hold: false,
                    deliver: false,
                }
            }
        }
        ReviewEnd::Failed(reason) => {
            if automatic {
                ReviewResolution {
                    save: ReviewSave::Failed(reason),
                    toast: None,
                    ready: !busy,
                    hold: false,
                    deliver: false,
                }
            } else {
                ReviewResolution {
                    toast: Some(format!("La revisión falló: {reason}")),
                    save: ReviewSave::FailedUnlessReviewed(reason),
                    ready: false,
                    hold: false,
                    deliver: false,
                }
            }
        }
        ReviewEnd::Outdated => {
            if automatic && !busy {
                ReviewResolution {
                    save: ReviewSave::Failed(
                        "hubo commits nuevos mientras se revisaba".to_string(),
                    ),
                    toast: None,
                    ready: true,
                    hold: false,
                    deliver: false,
                }
            } else if automatic {
                ReviewResolution {
                    save: ReviewSave::None,
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                }
            } else {
                ReviewResolution {
                    save: ReviewSave::None,
                    toast: Some(
                        "La revisión se descartó: hubo commits nuevos mientras se hacía"
                            .to_string(),
                    ),
                    ready: false,
                    hold: false,
                    deliver: false,
                }
            }
        }
        ReviewEnd::Nothing => ReviewResolution {
            save: ReviewSave::None,
            toast: (!automatic).then(|| "No hay commits que revisar".to_string()),
            ready: automatic && !busy,
            hold: false,
            deliver: false,
        },
    }
}

fn has_json_envelope(stdout: &str) -> bool {
    let is_object = |s: &str| {
        matches!(
            serde_json::from_str::<serde_json::Value>(s),
            Ok(serde_json::Value::Object(_))
        )
    };
    is_object(stdout)
        || stdout
            .lines()
            .rev()
            .filter(|line| !line.trim().is_empty())
            .any(is_object)
}

enum Stage {
    Preparing,
    WaitingPath(Prepared),
    Running,
    Confirming,
}

pub(crate) struct ReviewJob {
    automatic: bool,
    stage: Stage,
    command: Option<u64>,
    copy: PathBuf,
    head: Option<String>,
    reviewer: String,
    profile: Profile,
    title: String,
    description: String,
    criteria: Vec<String>,
    changed: Vec<String>,
    comments: Vec<PlacedComment>,
    report: Vec<CriterionReport>,
}

#[derive(Default)]
pub(crate) struct ReviewerOps {
    jobs: HashMap<TaskId, ReviewJob>,
    cleanups: HashSet<u64>,
    root: Option<PathBuf>,
    copies: u64,
}

impl ReviewerOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.cleanups.contains(&id) || self.jobs.values().any(|job| job.command == Some(id))
    }

    pub(crate) fn is_active(&self, task: TaskId) -> bool {
        self.jobs.contains_key(&task)
    }

    pub(crate) fn head(&self, task: TaskId) -> Option<&str> {
        self.jobs.get(&task).and_then(|job| job.head.as_deref())
    }

    pub(crate) fn label(&self, task: TaskId) -> Option<&str> {
        self.jobs.get(&task).map(|job| job.reviewer.as_str())
    }

    fn find_by_command(&self, id: u64) -> Option<TaskId> {
        self.jobs
            .iter()
            .find_map(|(&task, job)| (job.command == Some(id)).then_some(task))
    }
}

impl App {
    pub(crate) fn review_after_verified(&mut self, id: TaskId, waiting: bool) -> AfterVerified {
        let Some(head) = self
            .session
            .task(id)
            .filter(|task| !task.is_closed())
            .map(|task| task.verification.as_ref().and_then(|v| v.head.clone()))
        else {
            return AfterVerified::Ready;
        };

        if let Some(task) = self.session.task_mut(id) {
            match resolve_held_review(&mut self.verify_gate, task, waiting, unix_now()) {
                HeldReviewAction::Continue => {}
                HeldReviewAction::Comments(message) => {
                    self.sync_review_notes();
                    self.schedule_save();
                    return AfterVerified::Comments(message);
                }
                HeldReviewAction::Reviewing => {
                    self.schedule_save();
                    self.needs_redraw = true;
                    self.deliver_held(id);
                    return AfterVerified::Reviewing;
                }
            }
        }

        if self.reviewer.is_active(id) {
            if head.is_some() && self.reviewer.head(id) == head.as_deref() {
                if let Some(job) = self.reviewer.jobs.get_mut(&id) {
                    job.automatic = true;
                }
                if let Some(task) = self.session.task_mut(id) {
                    task.review_pending = true;
                }
                self.schedule_save();
                self.needs_redraw = true;
                return AfterVerified::Reviewing;
            }
            self.cancel_review(id);
        }

        let reviewer_profile = self
            .config
            .reviewer_profile(|agent| self.launch_specs.get(agent).is_some_and(|s| s.can_review()));
        let (resolved_profile, same_model) = match &reviewer_profile {
            ReviewerProfile::Ready(name) => {
                let profile = split_profile(
                    self.config.profile(name).unwrap_or_default(),
                    &self.launch_specs,
                );
                let same = profile.same_model(&self.task_profile(id));
                (Some(profile), same)
            }
            _ => (None, false),
        };
        let reviewer_name = resolved_profile
            .as_ref()
            .map(reviewer_label)
            .unwrap_or_default();

        let decision = {
            let Some(task) = self.session.task(id) else {
                return AfterVerified::Ready;
            };
            decide_auto(task, &reviewer_profile, same_model, head.as_deref())
        };

        match decision {
            AutoReview::Ready => {
                if let Some(task) = self.session.task_mut(id)
                    && let Some(review) = task.review.as_ref()
                    && matches!(
                        review.outcome,
                        ReviewOutcome::Failed | ReviewOutcome::SameModel
                    )
                    && review.head.as_deref() != head.as_deref()
                {
                    task.review = None;
                    self.schedule_save();
                    self.needs_redraw = true;
                }
                AfterVerified::Ready
            }
            AutoReview::SameModel => {
                if let Some(task) = self.session.task_mut(id) {
                    task.review = Some(AgentReview {
                        outcome: ReviewOutcome::SameModel,
                        head,
                        finished: unix_now(),
                        reviewer: reviewer_name,
                        reason: "usa el mismo agente y modelo que programó".to_string(),
                        important: 0,
                        minor: 0,
                        criteria: Vec::new(),
                    });
                    self.schedule_save();
                    self.needs_redraw = true;
                }
                AfterVerified::Ready
            }
            AutoReview::Unavailable(reason) => {
                if let Some(task) = self.session.task_mut(id) {
                    task.review = Some(AgentReview {
                        outcome: ReviewOutcome::Failed,
                        head,
                        finished: unix_now(),
                        reviewer: reviewer_name,
                        reason,
                        important: 0,
                        minor: 0,
                        criteria: Vec::new(),
                    });
                    self.schedule_save();
                    self.needs_redraw = true;
                }
                AfterVerified::Ready
            }
            AutoReview::Start => match self.start_review(id, true, head.clone()) {
                Ok(()) => {
                    if let Some(task) = self.session.task_mut(id) {
                        task.review_pending = true;
                    }
                    self.schedule_save();
                    self.needs_redraw = true;
                    AfterVerified::Reviewing
                }
                Err(reason) => {
                    if let Some(task) = self.session.task_mut(id) {
                        task.review = Some(AgentReview {
                            outcome: ReviewOutcome::Failed,
                            head,
                            finished: unix_now(),
                            reviewer: reviewer_name,
                            reason,
                            important: 0,
                            minor: 0,
                            criteria: Vec::new(),
                        });
                        self.schedule_save();
                        self.needs_redraw = true;
                    }
                    AfterVerified::Ready
                }
            },
        }
    }

    pub(crate) fn start_review(
        &mut self,
        id: TaskId,
        automatic: bool,
        head: Option<String>,
    ) -> Result<(), String> {
        let profile = match self
            .config
            .reviewer_profile(|agent| self.launch_specs.get(agent).is_some_and(|s| s.can_review()))
        {
            ReviewerProfile::Ready(name) => split_profile(
                self.config.profile(&name).unwrap_or_default(),
                &self.launch_specs,
            ),
            ReviewerProfile::Off => return Err("no hay un perfil revisor configurado".to_string()),
            ReviewerProfile::Missing(name) => {
                return Err(format!("el perfil «{name}» no existe"));
            }
            ReviewerProfile::Unable(name) => {
                return Err(format!("el agente del perfil «{name}» no puede revisar"));
            }
        };

        let workdir = self.task_active_workdir(id).map_err(str::to_string)?;
        let (base, title, description, criteria) = {
            let Some(task) = self.session.task(id) else {
                return Err("la tarea ya no existe".to_string());
            };
            let Some(base) = review_base(task, &self.config.tasks.base) else {
                return Err("la tarea no tiene una rama propia que comparar".to_string());
            };
            let criteria = acceptance_criteria(&task.description);
            (base, task.title.clone(), task.description.clone(), criteria)
        };

        let root = match &self.reviewer.root {
            Some(root) => root.clone(),
            None => {
                let root = copies_root(&std::env::temp_dir(), std::process::id());
                create_copies_root(&root)
                    .map_err(|err| format!("no se pudo crear la carpeta del revisor: {err}"))?;
                self.reviewer.root = Some(root.clone());
                root
            }
        };

        self.reviewer.copies += 1;
        let copy = copy_path(&root, id, self.reviewer.copies);
        self.ensure_login_path();
        let cmd_id = self.next_command_id();
        let spec = prepare_spec(
            &workdir,
            &copy,
            &base,
            head.as_deref(),
            git_env(&self.launches.effective_path()),
        );
        let reviewer = reviewer_label(&profile);
        self.reviewer.jobs.insert(
            id,
            ReviewJob {
                automatic,
                stage: Stage::Preparing,
                command: Some(cmd_id),
                copy,
                head,
                reviewer,
                profile,
                title,
                description,
                criteria,
                changed: Vec::new(),
                comments: Vec::new(),
                report: Vec::new(),
            },
        );
        self.reactor.run_command(cmd_id, spec);
        self.needs_redraw = true;
        Ok(())
    }

    pub(crate) fn reviewer_command_done(&mut self, command_id: u64, result: StepResult) {
        if self.reviewer.cleanups.remove(&command_id) {
            if !result.ok() && !result.cancelled {
                log::warn!(
                    "no se pudo limpiar la copia del revisor: {}",
                    failure_reason(&result)
                );
            }
            return;
        }
        if result.cancelled {
            return;
        }
        let Some(id) = self.reviewer.find_by_command(command_id) else {
            return;
        };
        let stage = {
            let Some(job) = self.reviewer.jobs.get_mut(&id) else {
                return;
            };
            job.command = None;
            match &job.stage {
                Stage::Preparing => 0u8,
                Stage::Running => 1u8,
                Stage::Confirming => 2u8,
                Stage::WaitingPath(_) => return,
            }
        };

        match stage {
            0 => {
                if !result.ok() {
                    self.finish_review(id, ReviewEnd::Failed(prepare_failure(&result)));
                    return;
                }
                let Some(prepared) = parse_prepared(&result.stdout) else {
                    self.finish_review(
                        id,
                        ReviewEnd::Failed("no se pudo leer el cambio".to_string()),
                    );
                    return;
                };
                if prepared.is_empty() {
                    self.finish_review(id, ReviewEnd::Nothing);
                    return;
                }
                if let Some(job) = self.reviewer.jobs.get_mut(&id) {
                    job.head = Some(prepared.head.clone());
                    job.changed = prepared.changed.clone();
                }
                if self.ensure_login_path() {
                    self.launch_reviewer(id, prepared);
                } else if let Some(job) = self.reviewer.jobs.get_mut(&id) {
                    job.stage = Stage::WaitingPath(prepared);
                }
            }
            1 => {
                let Some((copy, criteria, changed)) = self
                    .reviewer
                    .jobs
                    .get(&id)
                    .map(|job| (job.copy.clone(), job.criteria.clone(), job.changed.clone()))
                else {
                    return;
                };
                let copy_str = copy.to_string_lossy().into_owned();
                let canon_str = std::fs::canonicalize(&copy)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned());
                let mut roots = vec![copy_str.as_str()];
                if let Some(canon) = canon_str.as_deref()
                    && canon != copy_str.as_str()
                {
                    roots.push(canon);
                }

                if !result.ok() {
                    let reason = if result.timed_out || !has_json_envelope(&result.stdout) {
                        failure_reason(&result)
                    } else {
                        match parse_review(&result.stdout, &criteria, &roots) {
                            Err(err) => err,
                            Ok(_) => failure_reason(&result),
                        }
                    };
                    self.finish_review(id, ReviewEnd::Failed(reason));
                    return;
                }

                match parse_review(&result.stdout, &criteria, &roots) {
                    Ok(parsed) => {
                        let placed = place_comments(parsed.comments, &changed, |path, line| {
                            quote_at(&copy, path, line)
                        });
                        if let Some(job) = self.reviewer.jobs.get_mut(&id) {
                            job.comments = placed;
                            job.report = parsed.criteria;
                        }
                        match self.task_active_workdir(id) {
                            Ok(cwd) => {
                                let cmd_id = self.next_command_id();
                                if let Some(job) = self.reviewer.jobs.get_mut(&id) {
                                    job.stage = Stage::Confirming;
                                    job.command = Some(cmd_id);
                                }
                                let spec = self.tree_state_spec(cwd);
                                self.reactor.run_command(cmd_id, spec);
                            }
                            Err(_) => {
                                self.finish_review(id, ReviewEnd::Reviewed);
                            }
                        }
                    }
                    Err(reason) => {
                        self.finish_review(id, ReviewEnd::Failed(reason));
                    }
                }
            }
            2 => {
                let job_head = self.reviewer.jobs.get(&id).and_then(|job| job.head.clone());
                let state = result
                    .ok()
                    .then(|| parse_tree_state(&result.stdout))
                    .flatten();
                let outdated = state.as_ref().is_some_and(|state| state.head != job_head);
                if let Some(state) = state {
                    self.remember_tree(id, state);
                }
                let end = if outdated {
                    ReviewEnd::Outdated
                } else {
                    ReviewEnd::Reviewed
                };
                self.finish_review(id, end);
            }
            _ => {}
        }
    }

    fn launch_reviewer(&mut self, id: TaskId, prepared: Prepared) {
        let Some((profile, title, description, criteria, copy)) =
            self.reviewer.jobs.get(&id).map(|job| {
                (
                    job.profile.clone(),
                    job.title.clone(),
                    job.description.clone(),
                    job.criteria.clone(),
                    job.copy.clone(),
                )
            })
        else {
            return;
        };

        let Some(spec) = self.launch_specs.get(&profile.agent) else {
            self.finish_review(
                id,
                ReviewEnd::Failed("no se pudo preparar al revisor".to_string()),
            );
            return;
        };
        let Some(review_cfg) = spec.review.as_ref() else {
            self.finish_review(
                id,
                ReviewEnd::Failed("no se pudo preparar al revisor".to_string()),
            );
            return;
        };

        let permissions = if review_cfg.permissions.trim().is_empty() {
            String::new()
        } else {
            let path = paths::expand_home(&review_cfg.permissions);
            let settings = match std::fs::read_to_string(&path) {
                Ok(text) => Some(text),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => {
                    self.finish_review(
                        id,
                        ReviewEnd::Failed(format!(
                            "no se pudieron leer los permisos de {}",
                            profile.agent
                        )),
                    );
                    return;
                }
            };
            let Some(json) = hw_core::review_permissions(settings.as_deref()) else {
                self.finish_review(
                    id,
                    ReviewEnd::Failed(format!(
                        "no se pudieron leer los permisos de {}",
                        profile.agent
                    )),
                );
                return;
            };
            json
        };

        let prompt = review_prompt(
            &title,
            &description,
            &criteria,
            &prepared.base,
            &prepared.head,
        );
        let Some((program, args)) = spec.review_command(&ReviewArgs {
            model: &profile.model,
            effort: &profile.effort,
            instructions: REVIEW_INSTRUCTIONS,
            prompt: &prompt,
            schema: REVIEW_SCHEMA,
            permissions: &permissions,
        }) else {
            self.finish_review(
                id,
                ReviewEnd::Failed("no se pudo preparar al revisor".to_string()),
            );
            return;
        };

        let cmd_id = self.next_command_id();
        if let Some(job) = self.reviewer.jobs.get_mut(&id) {
            job.stage = Stage::Running;
            job.command = Some(cmd_id);
        }
        let spec = review_spec(
            program,
            args,
            copy,
            git_env(&self.launches.effective_path()),
        );
        self.reactor.run_command(cmd_id, spec);
        self.needs_redraw = true;
    }

    pub(crate) fn resume_waiting_reviews(&mut self) {
        let waiting: Vec<(TaskId, Prepared)> = self
            .reviewer
            .jobs
            .iter_mut()
            .filter_map(|(&id, job)| match &job.stage {
                Stage::WaitingPath(_) => {
                    let Stage::WaitingPath(prepared) =
                        std::mem::replace(&mut job.stage, Stage::Running)
                    else {
                        unreachable!()
                    };
                    Some((id, prepared))
                }
                _ => None,
            })
            .collect();
        for (id, prepared) in waiting {
            self.launch_reviewer(id, prepared);
        }
    }

    fn finish_review(&mut self, id: TaskId, end: ReviewEnd) {
        let Some(job) = self.reviewer.jobs.remove(&id) else {
            return;
        };
        self.drop_copy(job.copy);
        if let ReviewEnd::Failed(reason) = &end {
            log::warn!("revisión de tarea {} falló: {reason}", id.0);
        }
        let busy = self.verify.runs.is_active(id) && !self.verify.is_manual(id);
        let has_important = matches!(end, ReviewEnd::Reviewed)
            && job
                .comments
                .iter()
                .any(|c| c.importance == Importance::Important);
        let agent = has_important.then(|| self.task_agent_pane(id)).flatten();
        let resolution = resolve_review_end(end, job.automatic, busy, has_important, agent);
        let finished = unix_now();
        let mut sync_notes = false;
        let mut task_open = false;

        if let Some(task) = self.session.task_mut(id) {
            if task.is_closed() {
                if job.automatic {
                    task.review_pending = false;
                }
            } else {
                task_open = true;
                match resolution.save {
                    ReviewSave::None => {}
                    ReviewSave::Reviewed => {
                        let important = job
                            .comments
                            .iter()
                            .filter(|c| c.importance == Importance::Important)
                            .count() as u32;
                        let minor = job
                            .comments
                            .iter()
                            .filter(|c| c.importance == Importance::Minor)
                            .count() as u32;
                        task.set_reviewer_notes(&job.comments, finished);
                        task.review = Some(AgentReview {
                            outcome: ReviewOutcome::Reviewed,
                            head: job.head,
                            finished,
                            reviewer: job.reviewer,
                            reason: String::new(),
                            important,
                            minor,
                            criteria: job.report,
                        });
                        sync_notes = true;
                    }
                    ReviewSave::Failed(reason) => {
                        task.review = Some(AgentReview {
                            outcome: ReviewOutcome::Failed,
                            head: job.head,
                            finished,
                            reviewer: job.reviewer,
                            reason,
                            important: 0,
                            minor: 0,
                            criteria: Vec::new(),
                        });
                    }
                    ReviewSave::FailedUnlessReviewed(reason) => {
                        let keep = task
                            .review
                            .as_ref()
                            .is_some_and(|r| r.outcome == ReviewOutcome::Reviewed);
                        if !keep {
                            task.review = Some(AgentReview {
                                outcome: ReviewOutcome::Failed,
                                head: job.head,
                                finished,
                                reviewer: job.reviewer,
                                reason,
                                important: 0,
                                minor: 0,
                                criteria: Vec::new(),
                            });
                        }
                    }
                }
                if job.automatic && !resolution.hold {
                    task.review_pending = false;
                }
                if resolution.ready {
                    task.mark_ready(None, finished);
                }
            }
        }

        if sync_notes {
            self.sync_review_notes();
        }
        if task_open && resolution.hold {
            self.verify_gate.hold_review(id);
            if resolution.deliver {
                self.deliver_held(id);
            }
        }
        if let Some(msg) = resolution.toast {
            self.toast(msg);
        }
        self.schedule_save();
        self.check_task_waiters();
        self.needs_redraw = true;
        self.deliver_ci(id);
    }

    pub(crate) fn take_review_comments(&mut self, id: TaskId) -> Option<(Vec<u64>, String)> {
        let task = self.session.task_mut(id).filter(|t| !t.is_closed())?;
        let taken = take_task_review_comments(task, unix_now())?;
        self.sync_review_notes();
        self.schedule_save();
        Some(taken)
    }

    pub(crate) fn write_review_comments(&mut self, id: TaskId, pane: PaneId) {
        let Some((ids, message)) = self.take_review_comments(id) else {
            self.release_review(id);
            return;
        };
        let count = ids.len();
        self.scroll_to_bottom(pane);
        self.reactor.write(pane, paste_and_submit(&message));
        self.verify_gate.mark_written(id);
        self.notes_unconfirmed.retain(|(_, p, _)| *p != pane);
        self.notes_unconfirmed.push((id, pane, ids));
        self.toast(delivered_review_label(count));
    }

    pub(crate) fn release_review(&mut self, id: TaskId) {
        let verifying = self.verify.runs.is_active(id) && !self.verify.is_manual(id);
        if let Some(task) = self.session.task_mut(id) {
            release_task(task, verifying, unix_now());
        }
        self.schedule_save();
        self.check_task_waiters();
        self.needs_redraw = true;
        self.deliver_ci(id);
    }

    pub(crate) fn is_reviewing(&self, id: TaskId) -> bool {
        self.reviewer.is_active(id) || self.verify_gate.holds_review(id)
    }

    pub(crate) fn request_review(&mut self, id: TaskId) {
        if self.is_reviewing(id) {
            return;
        }
        if self
            .session
            .task(id)
            .is_none_or(|task| task.is_closed() || task.worktree.is_none())
        {
            return;
        }
        let reviewer_profile = self
            .config
            .reviewer_profile(|agent| self.launch_specs.get(agent).is_some_and(|s| s.can_review()));
        let same_model = match &reviewer_profile {
            ReviewerProfile::Ready(name) => {
                let profile = split_profile(
                    self.config.profile(name).unwrap_or_default(),
                    &self.launch_specs,
                );
                profile.same_model(&self.task_profile(id))
            }
            _ => false,
        };
        if let Err(msg) = decide_manual(&reviewer_profile, same_model) {
            self.toast(msg);
            return;
        }
        if let Err(err) = self.start_review(id, false, None) {
            self.toast(format!("No se pudo revisar: {err}"));
        }
    }

    pub(crate) fn stop_review(&mut self, id: TaskId) {
        if let Some(job) = self.drop_job(id) {
            if job.automatic {
                if let Some(task) = self.session.task_mut(id)
                    && !task.is_closed()
                {
                    task.review = Some(AgentReview {
                        outcome: ReviewOutcome::Cancelled,
                        head: job.head,
                        finished: unix_now(),
                        reviewer: job.reviewer,
                        reason: String::new(),
                        important: 0,
                        minor: 0,
                        criteria: Vec::new(),
                    });
                }
                self.release_review(id);
            } else {
                self.toast("Revisión cancelada");
                self.needs_redraw = true;
            }
            return;
        }
        if self.verify_gate.holds_review(id) {
            self.verify_gate.take_held(id);
            self.release_review(id);
        }
    }

    pub(crate) fn toggle_skip_review(&mut self, id: TaskId) {
        let Some(task) = self.session.task_mut(id) else {
            return;
        };
        task.skip_review = !task.skip_review;
        self.schedule_save();
        self.needs_redraw = true;
    }

    fn drop_job(&mut self, id: TaskId) -> Option<ReviewJob> {
        let job = self.reviewer.jobs.remove(&id)?;
        if let Some(cmd_id) = job.command {
            self.reactor.cancel_command(cmd_id);
        }
        self.drop_copy(job.copy.clone());
        Some(job)
    }

    pub(crate) fn cancel_review(&mut self, id: TaskId) {
        let dropped = self.drop_job(id).is_some();
        let mut changed = false;
        if let Some(task) = self.session.task_mut(id)
            && task.review_pending
        {
            task.review_pending = false;
            changed = true;
        }
        if changed {
            self.schedule_save();
        }
        if dropped || changed {
            self.needs_redraw = true;
        }
    }

    pub(crate) fn forget_review(&mut self, id: TaskId) {
        let dropped = self.drop_job(id).is_some();
        let settled = self
            .session
            .task_mut(id)
            .is_some_and(|task| task.settle_interrupted_review(unix_now()));
        if settled {
            self.schedule_save();
        }
        if dropped || settled {
            self.check_task_waiters();
            self.needs_redraw = true;
        }
    }

    fn drop_copy(&mut self, path: PathBuf) {
        let cmd_id = self.next_command_id();
        self.reviewer.cleanups.insert(cmd_id);
        let spec = cleanup_spec(&[path]);
        self.reactor.run_command(cmd_id, spec);
    }

    pub(crate) fn sweep_review_copies(&mut self) {
        let cmd_id = self.next_command_id();
        self.reviewer.cleanups.insert(cmd_id);
        let spec = sweep_spec(&std::env::temp_dir());
        self.reactor.run_command(cmd_id, spec);
    }

    pub(crate) fn remove_review_copies_on_exit(&mut self) {
        let Some(root) = self.reviewer.root.take() else {
            return;
        };
        let spec = cleanup_spec(&[root]);
        let mut cmd = std::process::Command::new(&spec.program);
        cmd.args(&spec.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0);
        if let Err(err) = cmd.spawn() {
            log::warn!("no se pudo lanzar la limpieza del revisor al salir: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::process::{Command, Output};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("hw-reviewer-{label}-{}-{seq}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn run_spec(spec: &CommandSpec) -> Output {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args);
        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=qa", "-c", "user.email=qa@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} falló: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn setup_repo_with_origin(base_dir: &Path) -> (PathBuf, String) {
        let origin = base_dir.join("origin.git");
        let src = base_dir.join("src");
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&src).unwrap();

        git(&origin, &["init", "--bare", "-b", "main"]);
        git(&src, &["init", "-b", "main"]);
        git(&src, &["remote", "add", "origin", origin.to_str().unwrap()]);

        std::fs::write(src.join("base.txt"), "base\n").unwrap();
        std::fs::write(src.join("borrado.txt"), "quitar\n").unwrap();
        git(&src, &["add", "."]);
        git(&src, &["commit", "-m", "base"]);
        git(&src, &["push", "-u", "origin", "main"]);

        let base_commit = git(&src, &["rev-parse", "HEAD"]).trim().to_string();
        (src, base_commit)
    }

    #[test]
    fn constantes_y_rutas_de_copias() {
        assert_eq!(PREPARE_TIMEOUT, Duration::from_secs(120));
        assert_eq!(REVIEW_TIMEOUT, Duration::from_secs(900));
        assert_eq!(CLEANUP_TIMEOUT, Duration::from_secs(60));
        assert_eq!(COPY_PREFIX, "heavyweight-revisor-");

        let root = copies_root(Path::new("/tmp"), 4242);
        assert_eq!(root, PathBuf::from("/tmp/heavyweight-revisor-4242"));
        assert_eq!(
            copy_path(&root, TaskId(7), 3),
            PathBuf::from("/tmp/heavyweight-revisor-4242/7-3")
        );
    }

    #[test]
    fn create_copies_root_crea_0700_acepta_carpeta_y_rechaza_archivo_o_enlace() {
        let tmp = TempDir::new("root");
        let root = copies_root(tmp.path(), 123);

        create_copies_root(&root).unwrap();
        assert_eq!(
            std::fs::symlink_metadata(&root)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        create_copies_root(&root).unwrap();

        let nested = tmp.path().join("no-existe").join("hija");
        assert!(create_copies_root(&nested).is_err());

        let file = tmp.path().join("archivo");
        std::fs::write(&file, "x").unwrap();
        assert!(create_copies_root(&file).is_err());

        let target = tmp.path().join("destino");
        std::fs::create_dir(&target).unwrap();
        let link = tmp.path().join("enlace");
        symlink(&target, &link).unwrap();
        assert!(create_copies_root(&link).is_err());
    }

    #[test]
    fn parse_prepared_valida_commits_rutas_y_vacio() {
        let h40 = "a".repeat(40);
        let b40 = "0123456789abcdef0123456789abcdef01234567";
        let stdout = format!("{h40}\0{b40}\0src/con espacios.rs\0españa.txt\0");
        let parsed = parse_prepared(&stdout).unwrap();
        assert_eq!(
            parsed,
            Prepared {
                head: h40.clone(),
                base: b40.to_string(),
                changed: vec!["src/con espacios.rs".into(), "españa.txt".into()],
            }
        );
        assert!(!parsed.is_empty());

        let h64 = "f".repeat(64);
        let b64 = "0".repeat(64);
        let empty = parse_prepared(&format!("{h64}\0{b64}\0")).unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.head, h64);
        assert_eq!(empty.base, b64);

        assert_eq!(parse_prepared(""), None);
        assert_eq!(parse_prepared(&h40), None);
        assert_eq!(
            parse_prepared(&format!("{}\0{b40}\0", "a".repeat(39))),
            None
        );
        assert_eq!(
            parse_prepared(&format!("{}\0{b40}\0", "a".repeat(65))),
            None
        );
        assert_eq!(
            parse_prepared(&format!("{h40}\0{}g\0", "a".repeat(39))),
            None
        );
    }

    #[test]
    fn specs_tienen_programa_argumentos_entorno_y_timeout() {
        let src = Path::new("/tmp/src");
        let copy = Path::new("/tmp/copy");

        let prep = prepare_spec(
            src,
            copy,
            "origin/main",
            Some("deadbeef"),
            vec![("GIT_TERMINAL_PROMPT".into(), "0".into())],
        );
        assert_eq!(prep.program, "/bin/sh");
        assert_eq!(prep.cwd, None);
        assert_eq!(prep.timeout, Some(PREPARE_TIMEOUT));
        assert_eq!(
            prep.env,
            vec![
                ("GIT_TERMINAL_PROMPT".into(), "0".into()),
                ("GIT_LFS_SKIP_SMUDGE".into(), "1".into()),
            ]
        );
        assert_eq!(prep.args[0], "-c");
        assert_eq!(prep.args[2], "sh");
        assert_eq!(prep.args[3], "/tmp/src");
        assert_eq!(prep.args[4], "/tmp/copy");
        assert_eq!(prep.args[5], "origin/main");
        assert_eq!(prep.args[6], "deadbeef");

        let prep_no_head = prepare_spec(src, copy, "main", None, Vec::new());
        assert_eq!(prep_no_head.args[6], "");

        let rev = review_spec(
            "claude".into(),
            vec!["-p".into()],
            copy.to_path_buf(),
            vec![("A".into(), "1".into())],
        );
        assert_eq!(rev.program, "claude");
        assert_eq!(rev.args, vec!["-p"]);
        assert_eq!(rev.cwd, Some(copy.to_path_buf()));
        assert_eq!(rev.env, vec![("A".into(), "1".into())]);
        assert_eq!(rev.timeout, Some(REVIEW_TIMEOUT));

        let clean = cleanup_spec(&[PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]);
        assert_eq!(clean.program, "/bin/sh");
        assert_eq!(clean.cwd, None);
        assert!(clean.env.is_empty());
        assert_eq!(clean.timeout, Some(CLEANUP_TIMEOUT));
        assert_eq!(clean.args[0], "-c");
        assert_eq!(clean.args[2], "sh");
        assert_eq!(clean.args[3], "/tmp/a");
        assert_eq!(clean.args[4], "/tmp/b");
    }

    #[test]
    fn prepare_script_clona_commit_sin_remoto_espacios_enie_borrado_y_sin_hook() {
        let tmp = TempDir::new("prepare-ok");
        let (src, base_commit) = setup_repo_with_origin(tmp.path());

        let hooks_dir = tmp.path().join("hooks");
        std::fs::create_dir(&hooks_dir).unwrap();
        let marker = tmp.path().join("hook-ran");
        let hook = hooks_dir.join("post-checkout");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(
            &src,
            &["config", "core.hooksPath", hooks_dir.to_str().unwrap()],
        );

        std::fs::write(src.join("con espacios.txt"), "hola\n").unwrap();
        std::fs::write(src.join("españa.txt"), "ñ\n").unwrap();
        std::fs::remove_file(src.join("borrado.txt")).unwrap();
        git(&src, &["add", "-A"]);
        git(&src, &["commit", "-m", "cambios"]);
        let head_commit = git(&src, &["rev-parse", "HEAD"]).trim().to_string();

        let root = copies_root(tmp.path(), 1);
        create_copies_root(&root).unwrap();
        let copy = copy_path(&root, TaskId(5), 1);

        let out = run_spec(&prepare_spec(&src, &copy, "origin/main", None, Vec::new()));
        assert!(
            out.status.success(),
            "prepare falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let prepared = parse_prepared(&String::from_utf8(out.stdout).unwrap()).unwrap();
        assert_eq!(prepared.head, head_commit);
        assert_eq!(prepared.base, base_commit);
        assert!(!prepared.is_empty());
        assert_eq!(
            prepared.changed,
            vec!["borrado.txt", "con espacios.txt", "españa.txt"]
        );

        assert!(copy.is_dir());
        assert_eq!(git(&copy, &["rev-parse", "HEAD"]).trim(), head_commit);
        assert_eq!(git(&copy, &["remote"]).trim(), "");
        assert_eq!(git(&copy, &["status", "--porcelain"]).trim(), "");
        assert!(!marker.exists());

        assert_eq!(git(&src, &["rev-parse", "HEAD"]).trim(), head_commit);
        assert_eq!(git(&src, &["remote"]).trim(), "origin");
        assert_eq!(git(&src, &["status", "--porcelain"]).trim(), "");
    }

    #[test]
    fn prepare_script_funciona_con_default_remote_name_distinto() {
        let tmp = TempDir::new("prepare-remote-name");
        let (src, base_commit) = setup_repo_with_origin(tmp.path());

        std::fs::write(src.join("cambio.txt"), "hola\n").unwrap();
        git(&src, &["add", "cambio.txt"]);
        git(&src, &["commit", "-m", "cambio"]);
        let head_commit = git(&src, &["rev-parse", "HEAD"]).trim().to_string();

        let root = copies_root(tmp.path(), 1);
        create_copies_root(&root).unwrap();
        let copy = copy_path(&root, TaskId(5), 1);

        let env = vec![
            ("GIT_CONFIG_COUNT".into(), "1".into()),
            ("GIT_CONFIG_KEY_0".into(), "clone.defaultRemoteName".into()),
            ("GIT_CONFIG_VALUE_0".into(), "upstream".into()),
        ];
        let out = run_spec(&prepare_spec(&src, &copy, "origin/main", None, env));
        assert!(
            out.status.success(),
            "prepare falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let prepared = parse_prepared(&String::from_utf8(out.stdout).unwrap()).unwrap();
        assert_eq!(prepared.head, head_commit);
        assert_eq!(prepared.base, base_commit);
        assert_eq!(prepared.changed, vec!["cambio.txt"]);
        assert_eq!(git(&copy, &["rev-parse", "HEAD"]).trim(), head_commit);
        assert_eq!(git(&copy, &["remote"]).trim(), "");
    }

    #[test]
    fn prepare_script_falla_con_cambios_sin_commit_si_head_es_vacio() {
        let tmp = TempDir::new("prepare-dirty");
        let (src, _) = setup_repo_with_origin(tmp.path());
        std::fs::write(src.join("sin-commit.txt"), "sucio\n").unwrap();

        let copy = tmp.path().join("copia");
        let out = run_spec(&prepare_spec(&src, &copy, "origin/main", None, Vec::new()));
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("hay cambios sin commit"));
        assert!(!copy.exists());
    }

    #[test]
    fn prepare_script_sin_cambios_no_crea_la_copia() {
        let tmp = TempDir::new("prepare-empty");
        let (src, base_commit) = setup_repo_with_origin(tmp.path());

        let copy = tmp.path().join("copia");
        let out = run_spec(&prepare_spec(&src, &copy, "origin/main", None, Vec::new()));
        assert!(
            out.status.success(),
            "prepare falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let prepared = parse_prepared(&String::from_utf8(out.stdout).unwrap()).unwrap();
        assert_eq!(prepared.head, base_commit);
        assert_eq!(prepared.base, base_commit);
        assert!(prepared.is_empty());
        assert!(!copy.exists());
    }

    #[test]
    fn prepare_script_con_head_explicito_clona_ese_commit_sin_tocar_src() {
        let tmp = TempDir::new("prepare-head");
        let (src, base_commit) = setup_repo_with_origin(tmp.path());

        std::fs::write(src.join("nuevo.txt"), "v1\n").unwrap();
        git(&src, &["add", "nuevo.txt"]);
        git(&src, &["commit", "-m", "v1"]);
        let target_commit = git(&src, &["rev-parse", "HEAD"]).trim().to_string();

        std::fs::write(src.join("sin-commit.txt"), "pendiente\n").unwrap();

        let copy = tmp.path().join("copia");
        let out = run_spec(&prepare_spec(
            &src,
            &copy,
            "origin/main",
            Some(&target_commit),
            Vec::new(),
        ));
        assert!(
            out.status.success(),
            "prepare falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let prepared = parse_prepared(&String::from_utf8(out.stdout).unwrap()).unwrap();
        assert_eq!(prepared.head, target_commit);
        assert_eq!(prepared.base, base_commit);
        assert_eq!(prepared.changed, vec!["nuevo.txt"]);
        assert_eq!(git(&copy, &["rev-parse", "HEAD"]).trim(), target_commit);
        assert!(!copy.join("sin-commit.txt").exists());
        assert!(src.join("sin-commit.txt").exists());
    }

    #[test]
    fn cleanup_script_borra_rutas() {
        let tmp = TempDir::new("cleanup");
        let d1 = tmp.path().join("uno");
        let d2 = tmp.path().join("dos");
        std::fs::create_dir_all(d1.join("sub")).unwrap();
        std::fs::create_dir_all(&d2).unwrap();
        std::fs::write(d1.join("sub").join("a.txt"), "a").unwrap();
        std::fs::write(d2.join("b.txt"), "b").unwrap();

        let out = run_spec(&cleanup_spec(&[d1.clone(), d2.clone()]));
        assert!(out.status.success());
        assert!(!d1.exists());
        assert!(!d2.exists());
    }

    fn dead_pid() -> u32 {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let pid = child.id();
        let status = child.wait().unwrap();
        assert!(status.success());
        pid
    }

    #[test]
    fn sweep_spec_borra_pid_muerto_y_deja_vivo_archivo_enlace_y_sin_numero() {
        let tmp = TempDir::new("sweep");
        let spec = sweep_spec(tmp.path());
        assert_eq!(spec.program, "/bin/sh");
        assert_eq!(spec.cwd, None);
        assert!(spec.env.is_empty());
        assert_eq!(spec.timeout, Some(CLEANUP_TIMEOUT));
        assert_eq!(spec.args[0], "-c");
        assert_eq!(spec.args[2], "sh");
        assert_eq!(spec.args[3], tmp.path().to_string_lossy());

        let dead = dead_pid();
        let dead_for_link = dead_pid();
        let dead_for_file = dead_pid();

        let dead_dir = copies_root(tmp.path(), dead);
        std::fs::create_dir_all(dead_dir.join("1-1")).unwrap();
        std::fs::write(dead_dir.join("1-1").join("a.txt"), "x").unwrap();

        let alive_dir = copies_root(tmp.path(), std::process::id());
        std::fs::create_dir_all(&alive_dir).unwrap();

        let loose_file = copies_root(tmp.path(), dead_for_file);
        std::fs::write(&loose_file, "archivo").unwrap();

        let link_target = tmp.path().join("destino-real");
        std::fs::create_dir_all(&link_target).unwrap();
        let link_dir = copies_root(tmp.path(), dead_for_link);
        symlink(&link_target, &link_dir).unwrap();

        let no_number = tmp.path().join(format!("{COPY_PREFIX}sin-numero"));
        std::fs::create_dir_all(&no_number).unwrap();

        let empty_pid = tmp.path().join(COPY_PREFIX);
        std::fs::create_dir_all(&empty_pid).unwrap();

        let out = run_spec(&spec);
        assert!(
            out.status.success(),
            "sweep falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        assert!(!dead_dir.exists());
        assert!(alive_dir.is_dir());
        assert!(loose_file.is_file());
        assert!(
            std::fs::symlink_metadata(&link_dir)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(link_target.is_dir());
        assert!(no_number.is_dir());
        assert!(empty_pid.is_dir());
    }

    #[test]
    fn quote_at_lee_lineas_crlf_no_utf8_y_rechaza_rutas_invalidas() {
        let tmp = TempDir::new("quote");
        let copy = tmp.path().join("copia");
        let outside = tmp.path().join("afuera");
        std::fs::create_dir_all(copy.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        std::fs::write(
            copy.join("src").join("demo.txt"),
            "primera\r\nsegunda\ncon ñ\r\n",
        )
        .unwrap();
        std::fs::write(copy.join("binario.txt"), b"hola \xff mundo\r\n").unwrap();
        std::fs::write(
            copy.join("grande.txt"),
            vec![b'a'; (MAX_QUOTE_FILE_BYTES as usize) + 1],
        )
        .unwrap();
        std::fs::write(outside.join("secreto.txt"), "no leer\n").unwrap();

        symlink(copy.join("src").join("demo.txt"), copy.join("interno.txt")).unwrap();
        symlink(outside.join("secreto.txt"), copy.join("escape.txt")).unwrap();

        assert_eq!(quote_at(&copy, "src/demo.txt", 1), "primera");
        assert_eq!(quote_at(&copy, "src/demo.txt", 2), "segunda");
        assert_eq!(quote_at(&copy, "src/demo.txt", 3), "con ñ");
        assert_eq!(quote_at(&copy, "src/demo.txt", 0), "");
        assert_eq!(quote_at(&copy, "src/demo.txt", 4), "");
        assert_eq!(quote_at(&copy, "src/demo.txt", 99), "");
        assert_eq!(quote_at(&copy, "binario.txt", 1), "hola \u{FFFD} mundo");
        assert_eq!(quote_at(&copy, "interno.txt", 1), "primera");

        assert_eq!(quote_at(&copy, "grande.txt", 1), "");
        assert_eq!(quote_at(&copy, "escape.txt", 1), "");
        assert_eq!(quote_at(&copy, "../afuera/secreto.txt", 1), "");
        assert_eq!(quote_at(&copy, "src/../src/demo.txt", 1), "");
        assert_eq!(quote_at(&copy, "./src/demo.txt", 1), "");
        assert_eq!(
            quote_at(&copy, outside.join("secreto.txt").to_str().unwrap(), 1),
            ""
        );
        assert_eq!(
            quote_at(
                &copy,
                copy.join("src").join("demo.txt").to_str().unwrap(),
                1
            ),
            ""
        );
        assert_eq!(quote_at(&copy, "src", 1), "");
        assert_eq!(quote_at(&copy, "", 1), "");
        assert_eq!(quote_at(&copy, "no-existe.txt", 1), "");
    }

    #[test]
    fn failure_reason_cubre_timeout_programa_stderr_y_vacio() {
        let step = |code, stderr: &str, timed_out| StepResult {
            code,
            stdout: String::new(),
            stderr: stderr.to_string(),
            timed_out,
            cancelled: false,
        };

        assert_eq!(
            failure_reason(&step(None, "otro error", true)),
            "pasó de 15 minutos"
        );
        assert_eq!(
            failure_reason(&step(None, "No such file or directory (os error 2)", false)),
            "no se encontró el programa"
        );
        assert_eq!(
            failure_reason(&step(Some(1), "No such file or directory", false)),
            "No such file or directory"
        );
        assert_eq!(
            failure_reason(&step(
                Some(2),
                "\n  \n  falló el modelo  \nsegunda\n",
                false
            )),
            "falló el modelo"
        );

        let long_line = "ñ".repeat(250);
        assert_eq!(
            failure_reason(&step(Some(1), &format!("  {long_line}  \n"), false)),
            "ñ".repeat(200)
        );
        assert_eq!(
            failure_reason(&step(Some(1), "   \n\t\n", false)),
            "terminó con un error"
        );
        assert_eq!(
            prepare_failure(&step(None, "", true)),
            "la copia del proyecto tardó demasiado"
        );
        assert_eq!(
            prepare_failure(&step(Some(1), "hay cambios sin commit\n", false)),
            "hay cambios sin commit"
        );
    }

    #[test]
    fn reviewer_label_une_campos_no_vacios() {
        let profile = |agent: &str, model: &str, effort: &str| Profile {
            agent: agent.into(),
            model: model.into(),
            effort: effort.into(),
            args: String::new(),
        };

        assert_eq!(
            reviewer_label(&profile("claude", "opus", "high")),
            "Claude · opus · high"
        );
        assert_eq!(
            reviewer_label(&profile("claude", "sonnet", "")),
            "Claude · sonnet"
        );
        assert_eq!(
            reviewer_label(&profile("codex", "", "medium")),
            "Codex · medium"
        );
        assert_eq!(reviewer_label(&profile("opencode", "", "")), "OpenCode");
        assert_eq!(
            reviewer_label(&profile("  claude ", " opus ", "  low ")),
            "Claude · opus · low"
        );
        assert_eq!(reviewer_label(&profile("custom", "m1", "")), "Custom · m1");
        assert_eq!(reviewer_label(&profile("", "", "")), "");
    }

    #[test]
    fn decide_auto_tabla_de_casos() {
        use hw_core::AgentReview;

        struct Case {
            name: &'static str,
            worktree: bool,
            skip_review: bool,
            review_used: bool,
            review: Option<(ReviewOutcome, Option<&'static str>)>,
            reviewer: ReviewerProfile,
            same_model: bool,
            head: Option<&'static str>,
            expected: AutoReview,
        }

        let cases = [
            Case {
                name: "sin worktree propio",
                worktree: false,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "sin worktree gana a perfil faltante",
                worktree: false,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Missing("rev".into()),
                same_model: true,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "revisor apagado",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Off,
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "skip_review activo",
                worktree: true,
                skip_review: true,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Missing("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "review_used activo",
                worktree: true,
                skip_review: false,
                review_used: true,
                review: None,
                reviewer: ReviewerProfile::Unable("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "ya revisado mismo commit",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: Some((ReviewOutcome::Reviewed, Some("aaa"))),
                reviewer: ReviewerProfile::Missing("rev".into()),
                same_model: true,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "cancelado mismo commit",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: Some((ReviewOutcome::Cancelled, Some("aaa"))),
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Ready,
            },
            Case {
                name: "revisado otro commit vuelve a correr",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: Some((ReviewOutcome::Reviewed, Some("aaa"))),
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: Some("bbb"),
                expected: AutoReview::Start,
            },
            Case {
                name: "revisado pero sin head vuelve a correr",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: Some((ReviewOutcome::Reviewed, Some("aaa"))),
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: None,
                expected: AutoReview::Start,
            },
            Case {
                name: "fallido mismo commit vuelve a correr",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: Some((ReviewOutcome::Failed, Some("aaa"))),
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Start,
            },
            Case {
                name: "same_model previo mismo commit puede correr si cambio el perfil",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: Some((ReviewOutcome::SameModel, Some("aaa"))),
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Start,
            },
            Case {
                name: "perfil faltante gana a same_model",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Missing("fantasma".into()),
                same_model: true,
                head: Some("aaa"),
                expected: AutoReview::Unavailable("el perfil «fantasma» no existe".into()),
            },
            Case {
                name: "agente incapaz gana a same_model",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Unable("basico".into()),
                same_model: true,
                head: Some("aaa"),
                expected: AutoReview::Unavailable(
                    "el agente del perfil «basico» no puede revisar".into(),
                ),
            },
            Case {
                name: "mismo modelo",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: true,
                head: Some("aaa"),
                expected: AutoReview::SameModel,
            },
            Case {
                name: "listo para iniciar",
                worktree: true,
                skip_review: false,
                review_used: false,
                review: None,
                reviewer: ReviewerProfile::Ready("rev".into()),
                same_model: false,
                head: Some("aaa"),
                expected: AutoReview::Start,
            },
        ];

        for case in cases {
            let mut task = Task::new(TaskId(1), "Tarea".into(), String::new(), 0);
            task.worktree = case.worktree.then(|| PathBuf::from("/tmp/wt"));
            task.skip_review = case.skip_review;
            task.review_used = case.review_used;
            task.review = case.review.map(|(outcome, head)| AgentReview {
                outcome,
                head: head.map(str::to_string),
                finished: 1,
                reviewer: "Claude".into(),
                reason: String::new(),
                important: 0,
                minor: 0,
                criteria: Vec::new(),
            });
            assert_eq!(
                decide_auto(&task, &case.reviewer, case.same_model, case.head),
                case.expected,
                "caso: {}",
                case.name
            );
        }
    }

    #[test]
    fn reviewer_ops_consulta_trabajos_comandos_y_limpiezas() {
        let mut ops = ReviewerOps::default();
        assert!(!ops.is_active(TaskId(1)));
        assert_eq!(ops.head(TaskId(1)), None);
        assert!(!ops.has_command(10));
        assert_eq!(ops.find_by_command(10), None);

        let make_job = |command, head: Option<&str>| ReviewJob {
            automatic: true,
            stage: Stage::Preparing,
            command,
            copy: PathBuf::from("/tmp/copy"),
            head: head.map(str::to_string),
            reviewer: "Claude".into(),
            profile: Profile::default(),
            title: "T".into(),
            description: String::new(),
            criteria: Vec::new(),
            changed: Vec::new(),
            comments: Vec::new(),
            report: Vec::new(),
        };

        ops.jobs.insert(TaskId(1), make_job(Some(10), Some("aaa")));
        ops.jobs.insert(TaskId(2), make_job(None, None));
        ops.cleanups.insert(20);

        assert!(ops.is_active(TaskId(1)));
        assert!(ops.is_active(TaskId(2)));
        assert!(!ops.is_active(TaskId(3)));
        assert_eq!(ops.head(TaskId(1)), Some("aaa"));
        assert_eq!(ops.head(TaskId(2)), None);
        assert_eq!(ops.head(TaskId(3)), None);
        assert!(ops.has_command(10));
        assert!(ops.has_command(20));
        assert!(!ops.has_command(99));
        assert_eq!(ops.find_by_command(10), Some(TaskId(1)));
        assert_eq!(ops.find_by_command(20), None);

        ops.jobs.remove(&TaskId(1));
        ops.cleanups.remove(&20);

        assert!(!ops.is_active(TaskId(1)));
        assert!(ops.is_active(TaskId(2)));
        assert!(!ops.has_command(10));
        assert!(!ops.has_command(20));
        assert_eq!(ops.find_by_command(10), None);
    }

    #[test]
    fn resolve_review_end_tabla_completa() {
        struct Case {
            name: &'static str,
            end: ReviewEnd,
            automatic: bool,
            busy: bool,
            expected: ReviewResolution,
        }

        let cases = [
            Case {
                name: "reviewed auto libre",
                end: ReviewEnd::Reviewed,
                automatic: true,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: true,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "reviewed auto ocupado",
                end: ReviewEnd::Reviewed,
                automatic: true,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "reviewed manual libre",
                end: ReviewEnd::Reviewed,
                automatic: false,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "reviewed manual ocupado",
                end: ReviewEnd::Reviewed,
                automatic: false,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "failed auto libre",
                end: ReviewEnd::Failed("boom".into()),
                automatic: true,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::Failed("boom".into()),
                    toast: None,
                    ready: true,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "failed auto ocupado",
                end: ReviewEnd::Failed("boom".into()),
                automatic: true,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::Failed("boom".into()),
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "failed manual libre",
                end: ReviewEnd::Failed("boom".into()),
                automatic: false,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::FailedUnlessReviewed("boom".into()),
                    toast: Some("La revisión falló: boom".into()),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "failed manual ocupado",
                end: ReviewEnd::Failed("boom".into()),
                automatic: false,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::FailedUnlessReviewed("boom".into()),
                    toast: Some("La revisión falló: boom".into()),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "outdated auto libre",
                end: ReviewEnd::Outdated,
                automatic: true,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::Failed("hubo commits nuevos mientras se revisaba".into()),
                    toast: None,
                    ready: true,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "outdated auto ocupado",
                end: ReviewEnd::Outdated,
                automatic: true,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "outdated manual libre",
                end: ReviewEnd::Outdated,
                automatic: false,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: Some(
                        "La revisión se descartó: hubo commits nuevos mientras se hacía".into(),
                    ),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "outdated manual ocupado",
                end: ReviewEnd::Outdated,
                automatic: false,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: Some(
                        "La revisión se descartó: hubo commits nuevos mientras se hacía".into(),
                    ),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "nothing auto libre",
                end: ReviewEnd::Nothing,
                automatic: true,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: None,
                    ready: true,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "nothing auto ocupado",
                end: ReviewEnd::Nothing,
                automatic: true,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: None,
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "nothing manual libre",
                end: ReviewEnd::Nothing,
                automatic: false,
                busy: false,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: Some("No hay commits que revisar".into()),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "nothing manual ocupado",
                end: ReviewEnd::Nothing,
                automatic: false,
                busy: true,
                expected: ReviewResolution {
                    save: ReviewSave::None,
                    toast: Some("No hay commits que revisar".into()),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
        ];

        for case in cases {
            assert_eq!(
                resolve_review_end(case.end, case.automatic, case.busy, false, None),
                case.expected,
                "caso: {}",
                case.name
            );
        }
    }

    #[test]
    fn resolve_review_end_con_importantes_tabla_completa() {
        let pane = PaneId(4);
        let no_agent_toast = "El revisor dejó comentarios importantes, pero el agente no está abierto para recibirlos";

        struct Case {
            name: &'static str,
            automatic: bool,
            busy: bool,
            agent: Option<(PaneId, AgentState, bool)>,
            expected: ReviewResolution,
        }

        let cases = [
            Case {
                name: "auto libre agente reporta idle",
                automatic: true,
                busy: false,
                agent: Some((pane, AgentState::Idle, true)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: true,
                },
            },
            Case {
                name: "auto libre agente reporta working",
                automatic: true,
                busy: false,
                agent: Some((pane, AgentState::Working, true)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: true,
                },
            },
            Case {
                name: "manual libre agente reporta",
                automatic: false,
                busy: false,
                agent: Some((pane, AgentState::Idle, true)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: true,
                },
            },
            Case {
                name: "auto libre agente no reporta",
                automatic: true,
                busy: false,
                agent: Some((pane, AgentState::Idle, false)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: Some(no_agent_toast.into()),
                    ready: true,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "manual libre agente no reporta",
                automatic: false,
                busy: false,
                agent: Some((pane, AgentState::Idle, false)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: Some(no_agent_toast.into()),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "auto libre sin agente",
                automatic: true,
                busy: false,
                agent: None,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: Some(no_agent_toast.into()),
                    ready: true,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "manual libre sin agente",
                automatic: false,
                busy: false,
                agent: None,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: Some(no_agent_toast.into()),
                    ready: false,
                    hold: false,
                    deliver: false,
                },
            },
            Case {
                name: "auto busy agente reporta",
                automatic: true,
                busy: true,
                agent: Some((pane, AgentState::Idle, true)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: false,
                },
            },
            Case {
                name: "manual busy agente reporta",
                automatic: false,
                busy: true,
                agent: Some((pane, AgentState::Idle, true)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: false,
                },
            },
            Case {
                name: "auto busy agente no reporta",
                automatic: true,
                busy: true,
                agent: Some((pane, AgentState::Idle, false)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: false,
                },
            },
            Case {
                name: "manual busy agente no reporta",
                automatic: false,
                busy: true,
                agent: Some((pane, AgentState::Idle, false)),
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: false,
                },
            },
            Case {
                name: "auto busy sin agente",
                automatic: true,
                busy: true,
                agent: None,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: false,
                },
            },
            Case {
                name: "manual busy sin agente",
                automatic: false,
                busy: true,
                agent: None,
                expected: ReviewResolution {
                    save: ReviewSave::Reviewed,
                    toast: None,
                    ready: false,
                    hold: true,
                    deliver: false,
                },
            },
        ];

        for case in cases {
            assert_eq!(
                resolve_review_end(
                    ReviewEnd::Reviewed,
                    case.automatic,
                    case.busy,
                    true,
                    case.agent,
                ),
                case.expected,
                "caso: {}",
                case.name
            );
        }
    }

    #[test]
    fn take_task_review_comments_marca_importantes_y_conserva_menores() {
        let mut task = Task::new(TaskId(1), "Tarea".into(), String::new(), 0);
        task.review_pending = true;
        task.review = Some(AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("abcdef1234567890".into()),
            finished: 10,
            reviewer: "Claude".into(),
            reason: String::new(),
            important: 1,
            minor: 1,
            criteria: Vec::new(),
        });
        task.set_reviewer_notes(
            &[
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 12,
                    quote: "let x = 1;".into(),
                    importance: Importance::Important,
                    text: "Falta validar nulo".into(),
                },
                PlacedComment {
                    path: "src/b.rs".into(),
                    line: 3,
                    quote: "let y = 2;".into(),
                    importance: Importance::Minor,
                    text: "Renombrar variable".into(),
                },
            ],
            10,
        );

        let (ids, msg) = take_task_review_comments(&mut task, 50).unwrap();
        assert_eq!(ids.len(), 1);
        assert!(msg.contains("el commit abcdef1"));
        assert!(msg.contains("Falta validar nulo"));
        assert!(!msg.contains("Renombrar variable"));
        assert!(!task.review_pending);
        assert!(task.review_used);
        assert!(task.pending_important_notes().is_empty());
        assert_eq!(task.pending_notes().len(), 1);
        assert_eq!(task.pending_notes()[0].text, "Renombrar variable");
        assert_eq!(
            task.notes.iter().find(|n| n.id == ids[0]).unwrap().sent,
            Some(50)
        );

        assert_eq!(take_task_review_comments(&mut task, 60), None);
    }

    #[test]
    fn take_task_review_comments_sin_importantes_no_modifica_estado() {
        let mut task = Task::new(TaskId(1), "Tarea".into(), String::new(), 0);
        task.review_pending = true;
        task.set_reviewer_notes(
            &[PlacedComment {
                path: "src/b.rs".into(),
                line: 3,
                quote: String::new(),
                importance: Importance::Minor,
                text: "Solo menor".into(),
            }],
            10,
        );

        assert_eq!(take_task_review_comments(&mut task, 50), None);
        assert!(task.review_pending);
        assert!(!task.review_used);
        assert_eq!(task.pending_notes().len(), 1);
    }

    #[test]
    fn resolve_held_review_cubre_espera_sin_espera_y_comentarios_borrados() {
        let mut gate = Gate::default();
        let mut task = Task::new(TaskId(1), "Tarea".into(), String::new(), 0);
        task.review = Some(AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("1234567890abcdef".into()),
            finished: 10,
            reviewer: "Claude".into(),
            reason: String::new(),
            important: 1,
            minor: 0,
            criteria: Vec::new(),
        });
        task.set_reviewer_notes(
            &[PlacedComment {
                path: "src/a.rs".into(),
                line: 5,
                quote: "foo()".into(),
                importance: Importance::Important,
                text: "Corregir borde".into(),
            }],
            10,
        );

        assert_eq!(
            resolve_held_review(&mut gate, &mut task, true, 20),
            HeldReviewAction::Continue
        );
        assert!(!task.review_pending);
        assert!(!task.review_used);

        gate.hold(task.id, "fallo".into());
        assert_eq!(
            resolve_held_review(&mut gate, &mut task, true, 20),
            HeldReviewAction::Continue
        );
        assert!(gate.holds(task.id));

        gate.hold_review(task.id);
        assert_eq!(
            resolve_held_review(&mut gate, &mut task, false, 20),
            HeldReviewAction::Reviewing
        );
        assert!(gate.holds_review(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);
        assert_eq!(task.pending_important_notes().len(), 1);

        let action = resolve_held_review(&mut gate, &mut task, true, 30);
        match action {
            HeldReviewAction::Comments(msg) => {
                assert!(msg.contains("el commit 1234567"));
                assert!(msg.contains("Corregir borde"));
            }
            other => panic!("se esperaba Comments, llegó {other:?}"),
        }
        assert!(!gate.holds_review(task.id));
        assert!(!task.review_pending);
        assert!(task.review_used);
        assert!(task.pending_important_notes().is_empty());

        let mut empty_task = Task::new(TaskId(2), "Tarea".into(), String::new(), 0);
        empty_task.review_pending = true;
        gate.hold_review(empty_task.id);
        assert_eq!(
            resolve_held_review(&mut gate, &mut empty_task, true, 40),
            HeldReviewAction::Continue
        );
        assert!(!empty_task.review_pending);
        assert!(!gate.holds_review(empty_task.id));
        assert!(!empty_task.review_used);
    }

    #[test]
    fn settle_sent_review_cubre_sin_retenido_pendientes_y_enviado() {
        let mut gate = Gate::default();
        let mut task = Task::new(TaskId(1), "Tarea".into(), String::new(), 0);
        task.review_pending = true;
        task.set_reviewer_notes(
            &[
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 10,
                    quote: "foo()".into(),
                    importance: Importance::Important,
                    text: "Falta validar".into(),
                },
                PlacedComment {
                    path: "src/b.rs".into(),
                    line: 2,
                    quote: "bar()".into(),
                    importance: Importance::Minor,
                    text: "Detalle menor".into(),
                },
            ],
            10,
        );

        assert!(!settle_sent_review(&mut task, &mut gate));
        assert!(!gate.holds_review(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);
        assert!(!gate.is_written(task.id));

        gate.hold(task.id, "fallo".into());
        assert!(!settle_sent_review(&mut task, &mut gate));
        assert!(gate.holds_failure(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);
        assert!(!gate.is_written(task.id));

        gate.hold_review(task.id);
        assert!(!settle_sent_review(&mut task, &mut gate));
        assert!(gate.holds_review(task.id));
        assert!(task.review_pending);
        assert!(!task.review_used);
        assert!(!gate.is_written(task.id));

        let ids: Vec<u64> = task
            .pending_important_notes()
            .iter()
            .map(|n| n.id)
            .collect();
        task.mark_notes_sent(&ids, 20);

        assert!(settle_sent_review(&mut task, &mut gate));
        assert!(!gate.holds_review(task.id));
        assert!(!gate.holds(task.id));
        assert!(!task.review_pending);
        assert!(task.review_used);
        assert!(gate.is_written(task.id));
    }

    #[test]
    fn delivered_review_label_singular_y_plural() {
        assert_eq!(
            delivered_review_label(1),
            "El agente recibió 1 comentario importante del revisor"
        );
        assert_eq!(
            delivered_review_label(3),
            "El agente recibió 3 comentarios importantes del revisor"
        );
    }

    #[test]
    fn release_task_no_marca_lista_a_mitad_de_una_verificacion() {
        let nueva = |pending: bool| {
            let mut task = Task::new(TaskId(1), "Uno".into(), String::new(), 1);
            task.status = hw_core::TaskStatus::Active;
            task.review_pending = pending;
            task
        };

        let mut libre = nueva(true);
        release_task(&mut libre, false, 10);
        assert!(libre.ready.is_some());
        assert!(!libre.review_pending);

        let mut verificando = nueva(true);
        release_task(&mut verificando, true, 10);
        assert!(verificando.ready.is_none());
        assert!(!verificando.review_pending);

        let mut sin_revision = nueva(false);
        release_task(&mut sin_revision, false, 10);
        assert!(sin_revision.ready.is_none());

        let mut cerrada = nueva(true);
        cerrada.status = hw_core::TaskStatus::Closed;
        release_task(&mut cerrada, false, 10);
        assert!(cerrada.ready.is_none());
        assert!(!cerrada.review_pending);
    }

    #[test]
    fn decide_manual_cubre_perfiles_y_mismo_modelo() {
        assert_eq!(
            decide_manual(&ReviewerProfile::Off, false),
            Err("Elige el perfil del revisor en ⌘,".into())
        );
        assert_eq!(
            decide_manual(&ReviewerProfile::Missing("rev".into()), false),
            Err("No se pudo revisar: el perfil «rev» no existe".into())
        );
        assert_eq!(
            decide_manual(&ReviewerProfile::Unable("rev".into()), false),
            Err("No se pudo revisar: el agente del perfil «rev» no puede revisar".into())
        );
        assert_eq!(
            decide_manual(&ReviewerProfile::Ready("rev".into()), true),
            Err(
                "El revisor usa el mismo agente y modelo que programó: elige otro perfil en ⌘,"
                    .into()
            )
        );
        assert_eq!(
            decide_manual(&ReviewerProfile::Ready("rev".into()), false),
            Ok(())
        );
    }

    #[test]
    fn has_json_envelope_detecta_objetos_json() {
        assert!(has_json_envelope(r#"{"is_error":true,"result":"fallo"}"#));
        assert!(has_json_envelope("log previo\n{\"is_error\":true}\n"));
        assert!(!has_json_envelope("error plano sin json"));
        assert!(!has_json_envelope("[1, 2, 3]"));
        assert!(!has_json_envelope(""));
    }
}
