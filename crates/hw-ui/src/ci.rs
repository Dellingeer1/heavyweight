use std::collections::HashMap;
use std::time::{Duration, Instant};

use hw_core::{PrPhase, PrStatus, TaskId, TaskStatus};
use hw_term::CommandSpec;

use crate::App;
use crate::pr_status::PR_REFRESH_MIN;
use crate::task_launch::git_env;

const SHORT_WAIT: Duration = Duration::from_secs(10);
const MAX_SHORT_WAITS: u32 = 3;

const WAIT_SCRIPT: &str = r#"url=$1 plazo=$2 reciente=$3 modo=$4
pendientes() {
  gh pr checks "$url" --json bucket --jq 'map(select(.bucket == "pending")) | length' 2>/dev/null
}
terminados() {
  [ "$(pendientes)" = 0 ] || return 1
  [ -n "$reciente" ] || return 0
  reciente=
  sleep 10
  [ "$(pendientes)" = 0 ]
}
escuchar() {
  {
    sh -c 'echo "$$"; exec gh event listen --resource "$1" --event "$2" --timeout "$3" 2>&1 >/dev/null' sh "$url" \
      com.github.pull_request.check_suite.status.changed.v1,com.github.pull_request.state.changed.v1 "$plazo"
    echo "fin $?"
  } | {
    read -r oyente
    while read -r linea; do
      case $linea in
        'fin 0' | 'fin 8') exit 0 ;;
        'fin '*) exit 1 ;;
        'Changes made'*) continue ;;
      esac
      kill -0 "$oyente" 2>/dev/null || continue
      if terminados; then
        kill "$oyente" 2>/dev/null
        exit 0
      fi
    done
    exit 1
  }
}
[ "$modo" = consulta ] || { escuchar && exit 0; }
if [ -n "$reciente" ]; then
  for _ in 1 2 3 4 5 6; do
    [ -z "$(pendientes)" ] || break
    sleep 20
  done
  terminados && exit 0
fi
gh pr checks "$url" --watch --interval 30 >/dev/null 2>&1
exit 0"#;

pub(crate) fn wait_spec(
    url: &str,
    fresh: bool,
    poll: bool,
    mut env: Vec<(String, String)>,
) -> CommandSpec {
    env.push(("GH_PROMPT_DISABLED".to_string(), "1".to_string()));
    env.push(("GH_NO_UPDATE_NOTIFIER".to_string(), "1".to_string()));
    CommandSpec {
        program: "/bin/sh".to_string(),
        args: vec![
            "-c".to_string(),
            WAIT_SCRIPT.to_string(),
            "sh".to_string(),
            url.to_string(),
            if fresh { "2m" } else { "1h" }.to_string(),
            if fresh { "1" } else { "" }.to_string(),
            if poll { "consulta" } else { "eventos" }.to_string(),
        ],
        cwd: None,
        env,
        timeout: None,
    }
}

#[derive(Default)]
pub(crate) struct CiOps {
    waiting: HashMap<TaskId, (u64, Instant)>,
    short_waits: HashMap<TaskId, (u32, Instant)>,
}

impl CiOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.waiting.values().any(|&(cmd_id, _)| cmd_id == id)
    }

    pub(crate) fn is_waiting(&self, task: TaskId) -> bool {
        self.waiting.contains_key(&task)
    }

    pub(crate) fn begin(&mut self, task: TaskId, command: u64, now: Instant) {
        self.waiting.insert(task, (command, now));
    }

    pub(crate) fn end(&mut self, command: u64, now: Instant) -> Option<TaskId> {
        let task = self
            .waiting
            .iter()
            .find_map(|(&task, &(cmd_id, _))| (cmd_id == command).then_some(task))?;
        let (_, started) = self.waiting.remove(&task)?;
        if now.saturating_duration_since(started) < SHORT_WAIT {
            let count = self
                .short_waits
                .get(&task)
                .map_or(0, |&(n, _)| n)
                .saturating_add(1);
            self.short_waits.insert(task, (count, now));
        } else {
            self.short_waits.remove(&task);
        }
        Some(task)
    }

    pub(crate) fn can_wait(&self, task: TaskId, now: Instant) -> bool {
        if self.is_waiting(task) {
            return false;
        }
        if let Some(&(count, last)) = self.short_waits.get(&task)
            && count >= MAX_SHORT_WAITS
            && now.saturating_duration_since(last) < PR_REFRESH_MIN
        {
            return false;
        }
        true
    }

    pub(crate) fn take(&mut self, task: TaskId) -> Option<u64> {
        self.short_waits.remove(&task);
        self.waiting.remove(&task).map(|(id, _)| id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CiStep {
    Stop,
    Wait { poll: bool },
    Settled,
    Ignore,
}

pub(crate) fn ci_step(status: &PrStatus, watching: bool, settles: bool) -> CiStep {
    if status.phase != PrPhase::Open {
        return CiStep::Stop;
    }
    if !settles {
        return CiStep::Ignore;
    }
    if status.is_running() {
        return CiStep::Wait {
            poll: status.waits_on_external(),
        };
    }
    if watching {
        CiStep::Settled
    } else {
        CiStep::Ignore
    }
}

impl App {
    pub(crate) fn watch_new_ci(&mut self, id: TaskId) {
        if self.session.task(id).and_then(|t| t.pr.as_ref()).is_none() {
            return;
        }
        if let Some(cmd) = self.ci.take(id) {
            self.reactor.cancel_command(cmd);
        }
        if let Some(task) = self.session.task_mut(id) {
            task.ci_watching = true;
        }
        self.schedule_save();
        self.start_ci_wait(id, true, false);
    }

    fn start_ci_wait(&mut self, id: TaskId, fresh: bool, poll: bool) {
        let now = Instant::now();
        if !self.ci.can_wait(id, now) {
            return;
        }
        let Some(url) = self
            .session
            .task(id)
            .and_then(|t| t.pr.as_ref())
            .map(|pr| pr.url.clone())
        else {
            return;
        };
        let cmd_id = self.next_command_id();
        self.ci.begin(id, cmd_id, now);
        let env = git_env(&self.launches.effective_path());
        self.reactor
            .run_command(cmd_id, wait_spec(&url, fresh, poll, env));
    }

    pub(crate) fn ci_wait_done(&mut self, command: u64) {
        if let Some(id) = self.ci.end(command, Instant::now()) {
            self.recheck_pr(id);
        }
    }

    pub(crate) fn ci_status_read(&mut self, id: TaskId, settles: bool) {
        let Some(status) = self.pr_states.get(id) else {
            return;
        };
        let watching = self.session.task(id).is_some_and(|t| t.ci_watching);
        match ci_step(status, watching, settles) {
            CiStep::Stop => self.stop_ci(id),
            CiStep::Wait { poll } => {
                if let Some(task) = self.session.task_mut(id)
                    && !task.ci_watching
                {
                    task.ci_watching = true;
                    self.schedule_save();
                }
                self.start_ci_wait(id, false, poll);
            }
            CiStep::Settled => {
                if let Some(task) = self.session.task_mut(id)
                    && task.ci_watching
                {
                    task.ci_watching = false;
                    self.schedule_save();
                }
            }
            CiStep::Ignore => {}
        }
    }

    pub(crate) fn stop_ci(&mut self, id: TaskId) {
        if let Some(cmd) = self.ci.take(id) {
            self.reactor.cancel_command(cmd);
        }
        if let Some(task) = self.session.task_mut(id)
            && task.ci_watching
        {
            task.ci_watching = false;
            self.schedule_save();
        }
    }

    pub(crate) fn open_task_check(&self, id: TaskId, index: usize) {
        if let Some(url) = self
            .pr_states
            .get(id)
            .and_then(|status| status.list.get(index))
            .map(|check| check.url.as_str())
            .filter(|url| !url.is_empty())
        {
            crate::macos::open_url(url);
        }
    }

    pub(crate) fn resume_ci(&mut self) {
        let ids: Vec<TaskId> = self
            .session
            .workspaces
            .iter()
            .flat_map(|ws| ws.tasks.iter())
            .filter(|t| t.status == TaskStatus::WithPr && t.pr.is_some() && t.ci_watching)
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.recheck_pr(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use std::sync::atomic::{AtomicU64, Ordering};

    use hw_core::PrChecks;
    use hw_core::pr::{CheckState, PrCheck};

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("hw-ci-test-{label}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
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

    fn status_with(phase: PrPhase, list: Vec<PrCheck>) -> PrStatus {
        PrStatus {
            phase,
            draft: false,
            checks: PrChecks::None,
            list,
            changes_requested: false,
            approved: false,
            conflict: false,
            head: "abc".to_string(),
        }
    }

    fn check(state: CheckState, external: bool) -> PrCheck {
        PrCheck {
            name: "ci".to_string(),
            workflow: String::new(),
            state,
            url: String::new(),
            external,
        }
    }

    #[test]
    fn ci_step_cubre_todos_los_casos() {
        let running_internal = status_with(PrPhase::Open, vec![check(CheckState::Running, false)]);
        let running_external = status_with(
            PrPhase::Open,
            vec![
                check(CheckState::Running, false),
                check(CheckState::Running, true),
            ],
        );
        let passed = status_with(PrPhase::Open, vec![check(CheckState::Passed, false)]);
        let closed = status_with(PrPhase::Closed, vec![check(CheckState::Running, false)]);
        let merged = status_with(PrPhase::Merged, vec![check(CheckState::Passed, false)]);

        assert_eq!(ci_step(&closed, true, true), CiStep::Stop);
        assert_eq!(ci_step(&closed, false, false), CiStep::Stop);
        assert_eq!(ci_step(&merged, true, true), CiStep::Stop);
        assert_eq!(ci_step(&merged, false, false), CiStep::Stop);

        assert_eq!(ci_step(&running_internal, true, false), CiStep::Ignore);
        assert_eq!(ci_step(&running_external, false, false), CiStep::Ignore);
        assert_eq!(ci_step(&passed, true, false), CiStep::Ignore);

        assert_eq!(
            ci_step(&running_internal, false, true),
            CiStep::Wait { poll: false }
        );
        assert_eq!(
            ci_step(&running_internal, true, true),
            CiStep::Wait { poll: false }
        );
        assert_eq!(
            ci_step(&running_external, false, true),
            CiStep::Wait { poll: true }
        );

        assert_eq!(ci_step(&passed, true, true), CiStep::Settled);
        assert_eq!(ci_step(&passed, false, true), CiStep::Ignore);
    }

    #[test]
    fn ci_ops_empieza_termina_frena_reinicia_vence_y_olvida() {
        let mut ops = CiOps::default();
        let t1 = TaskId(1);
        let t2 = TaskId(2);
        let t0 = Instant::now();

        assert!(ops.can_wait(t1, t0));
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(10));
        assert_eq!(ops.end(10, t0), None);
        assert_eq!(ops.take(t1), None);

        ops.begin(t1, 10, t0);
        assert!(ops.is_waiting(t1));
        assert!(ops.has_command(10));
        assert!(!ops.has_command(11));
        assert!(!ops.can_wait(t1, t0));
        assert!(ops.can_wait(t2, t0));

        assert_eq!(ops.end(10, t0 + Duration::from_secs(2)), Some(t1));
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(10));
        assert!(ops.can_wait(t1, t0 + Duration::from_secs(2)));

        let t_a = t0 + Duration::from_secs(3);
        ops.begin(t1, 11, t_a);
        assert_eq!(ops.end(11, t_a + Duration::from_secs(5)), Some(t1));
        assert!(ops.can_wait(t1, t_a + Duration::from_secs(5)));

        let t_b = t_a + Duration::from_secs(6);
        ops.begin(t1, 12, t_b);
        let t_third_end = t_b + Duration::from_secs(9);
        assert_eq!(ops.end(12, t_third_end), Some(t1));
        assert!(!ops.can_wait(t1, t_third_end));
        assert!(!ops.can_wait(t1, t_third_end + PR_REFRESH_MIN - Duration::from_secs(1)));
        assert!(ops.can_wait(t1, t_third_end + PR_REFRESH_MIN));

        let t_after = t_third_end + PR_REFRESH_MIN;
        ops.begin(t1, 13, t_after);
        assert_eq!(ops.end(13, t_after + SHORT_WAIT), Some(t1));
        assert!(ops.can_wait(t1, t_after + SHORT_WAIT));

        let t_c = t_after + SHORT_WAIT + Duration::from_secs(1);
        ops.begin(t1, 14, t_c);
        assert_eq!(ops.end(14, t_c + Duration::from_secs(1)), Some(t1));
        ops.begin(t1, 15, t_c + Duration::from_secs(2));
        assert_eq!(ops.end(15, t_c + Duration::from_secs(3)), Some(t1));
        assert!(ops.can_wait(t1, t_c + Duration::from_secs(3)));

        ops.begin(t1, 16, t_c + Duration::from_secs(4));
        let t_blocked = t_c + Duration::from_secs(5);
        assert_eq!(ops.end(16, t_blocked), Some(t1));
        assert!(!ops.can_wait(t1, t_blocked));

        assert_eq!(ops.take(t1), None);
        assert!(ops.can_wait(t1, t_blocked));

        ops.begin(t1, 17, t_blocked);
        assert_eq!(ops.take(t1), Some(17));
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(17));
        assert!(ops.can_wait(t1, t_blocked));
    }

    #[test]
    fn wait_spec_arma_argumentos_y_entorno() {
        let url = "https://github.com/org/repo/pull/42";
        let fresh_events = wait_spec(url, true, false, vec![("PATH".into(), "/usr/bin".into())]);
        assert_eq!(fresh_events.program, "/bin/sh");
        assert_eq!(fresh_events.cwd, None);
        assert_eq!(fresh_events.timeout, None);
        assert_eq!(
            fresh_events.args,
            vec!["-c", WAIT_SCRIPT, "sh", url, "2m", "1", "eventos"]
        );
        assert_eq!(
            fresh_events.env,
            vec![
                ("PATH".into(), "/usr/bin".into()),
                ("GH_PROMPT_DISABLED".into(), "1".into()),
                ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
            ]
        );

        let steady_poll = wait_spec(url, false, true, Vec::new());
        assert_eq!(
            steady_poll.args,
            vec!["-c", WAIT_SCRIPT, "sh", url, "1h", "", "consulta"]
        );
        assert_eq!(
            steady_poll.env,
            vec![
                ("GH_PROMPT_DISABLED".into(), "1".into()),
                ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
            ]
        );
    }

    #[test]
    fn wait_script_termina_enseguida_y_mata_al_oyente_cuando_no_hay_pendientes() {
        let tmp = TempDir::new("wait-script");
        let pid_file = tmp.path().join("oyente.pid");
        let fake_gh = tmp.path().join("gh");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = event ] && [ \"$2\" = listen ]; then\n  printf '%s\\n' \"$$\" > '{}'\n  printf 'Listening for events.\\n' >&2\n  exec sleep 30\nfi\nif [ \"$1\" = pr ] && [ \"$2\" = checks ]; then\n  printf '0\\n'\n  exit 0\nfi\nexit 1\n",
            pid_file.display()
        );
        std::fs::write(&fake_gh, script).unwrap();
        std::fs::set_permissions(&fake_gh, std::fs::Permissions::from_mode(0o755)).unwrap();

        let base_path = std::env::var("PATH").unwrap_or_default();
        let path_env = format!("{}:{base_path}", tmp.path().display());
        let spec = wait_spec(
            "https://github.com/org/repo/pull/1",
            false,
            false,
            vec![("PATH".into(), path_env)],
        );

        let start = Instant::now();
        let out = run_spec(&spec);
        let elapsed = start.elapsed();

        assert!(
            out.status.success(),
            "wait_script falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "wait_script tardó demasiado: {elapsed:?}"
        );

        let pid_text = std::fs::read_to_string(&pid_file).unwrap();
        let pid = pid_text.trim();
        assert!(!pid.is_empty());

        let mut alive = true;
        for _ in 0..20 {
            let status = Command::new("/bin/kill")
                .args(["-0", pid])
                .status()
                .unwrap();
            if !status.success() {
                alive = false;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!alive, "el proceso oyente {pid} quedó vivo");
    }
}
