//! Reactor de E/S: UN hilo con kqueue para todos los PTY, la salida de
//! procesos, el socket IPC y la detección de agentes.
//!
//! El hilo principal nunca toca un PTY: envía [`Command`]s y recibe
//! [`ReactorEvent`]s más el conjunto de panes con salida nueva (`dirty`).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config as TermConfig, Osc52, Term};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor};
use hw_core::ipc::{Request, Response};
use hw_core::{AgentState, PaneId};
use polling::os::kqueue::{PollerKqueueExt, Process, ProcessOps};
use polling::{Event, Events, PollMode, Poller};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::agents::Registry;
use crate::palette::Palette;
use crate::proc;
use crate::pty::Pty;

/// Tamaño de lectura por llamada.
const READ_CHUNK: usize = 64 * 1024;
/// Máximo leído por pane en cada vuelta (equidad entre agentes ruidosos).
const MAX_READ_PER_TURN: usize = 1024 * 1024;
/// Frecuencia máxima de evaluación de agentes mientras hay salida.
const AGENT_CHECK_DELAY: Duration = Duration::from_millis(250);
/// Tiempo de gracia tras SIGHUP antes de SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(3);
const MAX_COMMAND_OUTPUT: usize = 1024 * 1024;

const KIND_SHIFT: u32 = 3;
const KIND_MASK: usize = 0b111;
const KIND_PTY: usize = 0;
const KIND_PROC: usize = 1;
const KIND_CLIENT: usize = 2;
const KIND_SPECIAL: usize = 3;
const KIND_CMD_STDOUT: usize = 4;
const KIND_CMD_STDERR: usize = 5;
const KIND_CMD_PROC: usize = 6;
const KEY_LISTENER: usize = (1 << KIND_SHIFT) | KIND_SPECIAL;

fn key(id: u64, kind: usize) -> usize {
    ((id as usize) << KIND_SHIFT) | kind
}

pub type SharedTerm = Arc<FairMutex<Term<Listener>>>;

/// Recibe los eventos que emite `Term` durante el parseo (título, campana,
/// respuestas al PTY…). Se procesan en el reactor tras cada lectura.
#[derive(Clone)]
pub struct Listener {
    pane: PaneId,
    queue: Arc<Mutex<Vec<(PaneId, TermEvent)>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::Wakeup | TermEvent::MouseCursorDirty | TermEvent::CursorBlinkingChange => {}
            e => self.queue.lock().unwrap().push((self.pane, e)),
        }
    }
}

/// Lo que la UI conserva de un pane.
pub struct PaneHandle {
    pub id: PaneId,
    pub term: SharedTerm,
    /// PID del shell (o comando) del pane.
    pub pid: i32,
    master: Arc<File>,
    alive: Arc<AtomicBool>,
}

impl PaneHandle {
    /// Grupo de procesos en primer plano del PTY (si sigue vivo).
    pub fn foreground_pgid(&self) -> Option<i32> {
        if !self.alive.load(Ordering::Acquire) {
            return None;
        }
        proc::foreground_pgid(self.master.as_raw_fd())
    }

    /// cwd actual del proceso en primer plano (o del shell).
    pub fn cwd(&self) -> Option<PathBuf> {
        if !self.alive.load(Ordering::Acquire) {
            return None;
        }
        proc::foreground_pgid(self.master.as_raw_fd())
            .and_then(proc::cwd)
            .or_else(|| proc::cwd(self.pid))
    }

    /// Devuelve `true` si hay un proceso en primer plano distinto del shell
    /// interactivo en reposo.
    pub fn has_foreground_process(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        let Some(pgid) = proc::foreground_pgid(self.master.as_raw_fd()) else {
            return false;
        };
        if pgid != self.pid {
            return true;
        }
        // El shell pudo hacer `exec` de un comando (mismo PID, distinto ejecutable).
        proc::exe_path(pgid).is_some_and(|e| !is_shell_exe(proc::basename(&e)))
    }
}

fn is_shell_exe(base: &str) -> bool {
    matches!(
        base,
        "zsh"
            | "bash"
            | "fish"
            | "sh"
            | "dash"
            | "ksh"
            | "tcsh"
            | "csh"
            | "nu"
            | "elvish"
            | "xonsh"
            | "pwsh"
    )
}

#[derive(Debug, Clone)]
pub struct SpawnOptions {
    pub cwd: PathBuf,
    /// Comando a ejecutar dentro de un shell de login; `None` = shell interactivo.
    pub command: Option<String>,
    /// Comando que corre el shell interactivo al arrancar; al terminar, el pane
    /// queda en un shell de login. Se ignora si hay `command`.
    pub first_command: Option<String>,
    /// Shell a usar; `None` = `$SHELL`.
    pub shell: Option<String>,
    pub scrollback: usize,
    pub size: WindowSize,
    pub socket: PathBuf,
}

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub timeout: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentSession {
    pub kind: String,
    pub id: String,
    pub cwd: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentSnapshot {
    pub kind: String,
    pub state: AgentState,
    pub summary: Option<String>,
    /// El estado viene de hooks/autorreporte (no de heurística).
    pub reported: bool,
}

#[derive(Debug, Clone)]
pub enum ReactorEvent {
    Exited {
        pane: PaneId,
        code: Option<i32>,
    },
    Title {
        pane: PaneId,
        title: Option<String>,
    },
    Bell {
        pane: PaneId,
    },
    ClipboardStore {
        text: String,
    },
    Agent {
        pane: PaneId,
        agent: Option<AgentSnapshot>,
    },
    /// `Some` cuando el agente reportó su conversación; `None` cuando terminó.
    AgentSession {
        pane: PaneId,
        session: Option<AgentSession>,
    },
    Ipc {
        client: u64,
        request: Request,
    },
    ClientGone {
        client: u64,
    },
    CommandDone {
        id: u64,
        code: Option<i32>,
        stdout: String,
        stderr: String,
        truncated: bool,
        timed_out: bool,
        cancelled: bool,
    },
    /// El reactor se detuvo por un error irrecuperable: ya no lee los PTY ni el
    /// socket. Es su último evento.
    Fatal {
        error: String,
    },
}

#[derive(Default)]
pub struct Outbox {
    pub dirty: Vec<PaneId>,
    pub events: Vec<ReactorEvent>,
    notified: bool,
}

pub enum Command {
    Attach {
        pane: PaneId,
        pty: Box<Pty>,
        term: SharedTerm,
        size: WindowSize,
        alive: Arc<AtomicBool>,
    },
    Write {
        pane: PaneId,
        bytes: Vec<u8>,
    },
    Resize {
        pane: PaneId,
        size: WindowSize,
    },
    Kill {
        pane: PaneId,
    },
    IpcReply {
        client: u64,
        response: Response,
    },
    RunCommand {
        id: u64,
        spec: Box<CommandSpec>,
        tail: bool,
        max_output: usize,
        stop_at_limit: bool,
    },
    CancelCommand {
        id: u64,
    },
    SetPalette(Box<Palette>),
    Shutdown,
    /// Solo en tests: simula el error irrecuperable del poller.
    #[cfg(test)]
    Fail,
}

/// Contadores de diagnóstico (lectura barata con `Reactor::stats`).
#[derive(Default)]
struct Counters {
    poll_wakeups: AtomicU64,
    bytes_read: AtomicU64,
    read_calls: AtomicU64,
    ui_wakes: AtomicU64,
    agent_checks: AtomicU64,
    ipc_requests: AtomicU64,
    /// Máximos (µs) desde el arranque o el último `reset_maxima`.
    turn_us_max: AtomicU64,
    agent_check_us_max: AtomicU64,
}

struct Shared {
    counters: Counters,
    commands: Mutex<Vec<Command>>,
    outbox: Mutex<Outbox>,
    term_events: Arc<Mutex<Vec<(PaneId, TermEvent)>>>,
    waker: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn emit(&self, f: impl FnOnce(&mut Outbox)) {
        let mut ob = self.outbox.lock().unwrap();
        f(&mut ob);
        if !ob.notified {
            ob.notified = true;
            drop(ob);
            self.counters.ui_wakes.fetch_add(1, Ordering::Relaxed);
            (self.waker)();
        }
    }
}

/// Manejador que usa la UI. Barato de clonar.
#[derive(Clone)]
pub struct Reactor {
    poller: Arc<Poller>,
    shared: Arc<Shared>,
    finished: Arc<Mutex<Receiver<()>>>,
}

impl Reactor {
    /// Arranca el hilo del reactor. `waker` se llama (a lo sumo una vez por
    /// lote) cuando hay algo nuevo en el outbox.
    pub fn start(
        waker: Box<dyn Fn() + Send + Sync>,
        registry: Registry,
        palette: Palette,
        socket: &Path,
    ) -> io::Result<Self> {
        let poller = Arc::new(Poller::new()?);
        let shared = Arc::new(Shared {
            counters: Counters::default(),
            commands: Mutex::new(Vec::new()),
            outbox: Mutex::new(Outbox::default()),
            term_events: Arc::new(Mutex::new(Vec::new())),
            waker,
        });
        let listener = bind_socket(socket);
        if let Some(l) = &listener {
            unsafe { poller.add(l, Event::readable(KEY_LISTENER))? };
        }
        let mut inner = Inner {
            poller: poller.clone(),
            shared: shared.clone(),
            panes: FxHashMap::default(),
            clients: FxHashMap::default(),
            next_client: 1,
            bg_cmds: FxHashMap::default(),
            next_cmd_slot: 1,
            uid: current_uid(),
            client_limit_warn: WarnThrottle::new(CLIENT_LIMIT_WARN_INTERVAL),
            listener,
            socket: socket.to_path_buf(),
            registry,
            palette,
            buf: vec![0u8; READ_CHUNK].into_boxed_slice(),
            reap: Vec::new(),
        };
        let (running, finished) = channel::<()>();
        std::thread::Builder::new()
            .name("hw-reactor".into())
            .spawn(move || {
                let _running = running;
                inner.run();
            })?;
        Ok(Self {
            poller,
            shared,
            finished: Arc::new(Mutex::new(finished)),
        })
    }

    fn send(&self, cmd: Command) {
        self.shared.commands.lock().unwrap().push(cmd);
        let _ = self.poller.notify();
    }

    /// Crea el PTY y el `Term` y los entrega al reactor.
    pub fn spawn(&self, pane: PaneId, opts: &SpawnOptions) -> io::Result<PaneHandle> {
        let pty = Pty::spawn(pane, opts)?;
        let pid = pty.pid();
        let master = pty.master_handle();
        let alive = Arc::new(AtomicBool::new(true));
        let config = TermConfig {
            scrolling_history: opts.scrollback,
            kitty_keyboard: true,
            osc52: Osc52::OnlyCopy,
            default_cursor_style: CursorStyle {
                shape: CursorShape::Block,
                blinking: false,
            },
            ..TermConfig::default()
        };
        let dims = TermSize::new(opts.size.num_cols as usize, opts.size.num_lines as usize);
        let listener = Listener {
            pane,
            queue: self.shared.term_events.clone(),
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &dims, listener)));
        self.send(Command::Attach {
            pane,
            pty: Box::new(pty),
            term: term.clone(),
            size: opts.size,
            alive: alive.clone(),
        });
        Ok(PaneHandle {
            id: pane,
            term,
            pid,
            master,
            alive,
        })
    }

    pub fn write(&self, pane: PaneId, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.send(Command::Write { pane, bytes });
        }
    }

    pub fn resize(&self, pane: PaneId, size: WindowSize) {
        self.send(Command::Resize { pane, size });
    }

    pub fn kill(&self, pane: PaneId) {
        self.send(Command::Kill { pane });
    }

    pub fn ipc_reply(&self, client: u64, response: Response) {
        self.send(Command::IpcReply { client, response });
    }

    pub fn run_command(&self, id: u64, spec: CommandSpec) {
        self.send(Command::RunCommand {
            id,
            spec: Box::new(spec),
            tail: false,
            max_output: MAX_COMMAND_OUTPUT,
            stop_at_limit: false,
        });
    }

    pub fn run_command_with_limit(&self, id: u64, spec: CommandSpec, max_output: usize) {
        self.send(Command::RunCommand {
            id,
            spec: Box::new(spec),
            tail: false,
            max_output,
            stop_at_limit: false,
        });
    }

    pub fn run_command_until(&self, id: u64, spec: CommandSpec, max_output: usize) {
        self.send(Command::RunCommand {
            id,
            spec: Box::new(spec),
            tail: false,
            max_output,
            stop_at_limit: true,
        });
    }

    pub fn run_command_tail(&self, id: u64, spec: CommandSpec) {
        self.send(Command::RunCommand {
            id,
            spec: Box::new(spec),
            tail: true,
            max_output: MAX_COMMAND_OUTPUT,
            stop_at_limit: false,
        });
    }

    pub fn cancel_command(&self, id: u64) {
        self.send(Command::CancelCommand { id });
    }

    pub fn set_palette(&self, palette: Palette) {
        self.send(Command::SetPalette(Box::new(palette)));
    }

    pub fn shutdown(&self) {
        self.send(Command::Shutdown);
    }

    pub fn shutdown_and_wait(&self, limit: Duration) -> bool {
        self.shutdown();
        self.finished.lock().unwrap().recv_timeout(limit) == Err(RecvTimeoutError::Disconnected)
    }

    /// Contadores acumulados desde el arranque (para `vord stats`).
    pub fn stats(&self) -> Vec<(&'static str, u64)> {
        let c = &self.shared.counters;
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        vec![
            ("reactor_poll_wakeups", g(&c.poll_wakeups)),
            ("reactor_bytes_read", g(&c.bytes_read)),
            ("reactor_read_calls", g(&c.read_calls)),
            ("reactor_ui_wakes", g(&c.ui_wakes)),
            ("reactor_agent_checks", g(&c.agent_checks)),
            ("reactor_ipc_requests", g(&c.ipc_requests)),
            ("reactor_turn_us_max", g(&c.turn_us_max)),
            ("reactor_agent_check_us_max", g(&c.agent_check_us_max)),
        ]
    }

    /// Pone en cero los máximos (para medir un intervalo con `vord stats --reset`).
    pub fn reset_maxima(&self) {
        let c = &self.shared.counters;
        c.turn_us_max.store(0, Ordering::Relaxed);
        c.agent_check_us_max.store(0, Ordering::Relaxed);
    }

    /// Toma todo lo pendiente. La UI lo llama al recibir el wakeup.
    pub fn take(&self) -> Outbox {
        let mut ob = self.shared.outbox.lock().unwrap();
        let out = Outbox {
            dirty: std::mem::take(&mut ob.dirty),
            events: std::mem::take(&mut ob.events),
            notified: false,
        };
        ob.notified = false;
        out
    }
}

static UMASK_LOCK: Mutex<()> = Mutex::new(());

struct UmaskGuard {
    prev: libc::mode_t,
    _lock: MutexGuard<'static, ()>,
}

impl UmaskGuard {
    fn enter(mask: libc::mode_t) -> Self {
        let lock = UMASK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = unsafe { libc::umask(mask) };
        Self { prev, _lock: lock }
    }
}

impl Drop for UmaskGuard {
    fn drop(&mut self) {
        unsafe {
            libc::umask(self.prev);
        }
    }
}

struct WarnThrottle {
    interval: Duration,
    last: Option<Instant>,
    suppressed: u64,
}

impl WarnThrottle {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
            suppressed: 0,
        }
    }

    fn record(&mut self, now: Instant) -> Option<u64> {
        match self.last {
            Some(prev) if now.saturating_duration_since(prev) < self.interval => {
                self.suppressed += 1;
                None
            }
            _ => {
                self.last = Some(now);
                let suppressed = std::mem::take(&mut self.suppressed);
                Some(suppressed)
            }
        }
    }
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut euid: libc::uid_t = 0;
    let mut egid: libc::gid_t = 0;
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid, &mut egid) };
    if rc == 0 {
        Ok(euid)
    } else {
        Err(io::Error::last_os_error())
    }
}

fn uid_matches(peer: u32, expected: u32) -> bool {
    peer == expected
}

fn dir_owner_ok(uid: u32, mode: u32, expected_uid: u32) -> bool {
    uid_matches(uid, expected_uid) || (uid == 0 && mode & 0o1000 != 0)
}

fn can_accept_client(active_clients: usize, max_clients: usize) -> bool {
    active_clients < max_clients
}

fn ensure_socket_dir(dir: &Path, expected_uid: u32) -> io::Result<()> {
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    match std::fs::metadata(dir) {
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(io::Error::new(
                    ErrorKind::AlreadyExists,
                    "la ruta del directorio de socket no es un directorio",
                ));
            }
            if !dir_owner_ok(meta.uid(), meta.mode(), expected_uid) {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "el directorio pertenece al UID {} y no al proceso ({expected_uid})",
                        meta.uid()
                    ),
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            let meta = std::fs::metadata(dir)?;
            if !meta.is_dir() {
                return Err(io::Error::new(
                    ErrorKind::AlreadyExists,
                    "la ruta del directorio de socket no es un directorio",
                ));
            }
            if !uid_matches(meta.uid(), expected_uid) {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "el directorio pertenece al UID {} y no al proceso ({expected_uid})",
                        meta.uid()
                    ),
                ));
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn bind_socket(path: &Path) -> Option<UnixListener> {
    if let Some(dir) = path.parent()
        && let Err(e) = ensure_socket_dir(dir, current_uid())
    {
        log::error!(
            "no se puede usar el directorio del socket {}: {e}",
            dir.display()
        );
        return None;
    }
    if std::fs::symlink_metadata(path).is_ok() {
        if UnixStream::connect(path).is_ok() {
            log::warn!(
                "ya hay una instancia de Heavyweight usando {}; IPC desactivado",
                path.display()
            );
            return None;
        }
        if let Err(e) = std::fs::remove_file(path) {
            log::error!(
                "no se pudo eliminar el socket anterior {}: {e}",
                path.display()
            );
            return None;
        }
    }
    let bound = {
        let _umask = UmaskGuard::enter(0o077);
        UnixListener::bind(path)
    };
    match bound {
        Ok(l) => {
            if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
                log::error!(
                    "no se pudieron fijar permisos 0600 en el socket {}: {e}",
                    path.display()
                );
                drop(l);
                let _ = std::fs::remove_file(path);
                return None;
            }
            let _ = l.set_nonblocking(true);
            Some(l)
        }
        Err(e) => {
            log::error!("no se pudo abrir el socket {}: {e}", path.display());
            None
        }
    }
}

#[derive(Default)]
struct AgentTrack {
    /// pgid evaluado la última vez, pid donde se detectó el agente (puede ser un
    /// hijo dentro de un wrapper), firma del grupo y manifest asociado.
    pid: i32,
    detected_pid: i32,
    group_sig: u64,
    exe: String,
    manifest: Option<String>,
    snapshot: Option<AgentSnapshot>,
    /// Último id de conversación emitido para el pane.
    session: Option<String>,
    prompt_blocked: bool,
}

fn pgrp_sig(pids: &[i32]) -> u64 {
    let mut h = pids.len() as u64;
    for &p in pids {
        h = h.wrapping_add((p as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    }
    h
}

struct RPane {
    pty: Box<Pty>,
    term: SharedTerm,
    parser: Processor,
    size: WindowSize,
    write_q: VecDeque<u8>,
    want_write: bool,
    eof: bool,
    alive: Arc<AtomicBool>,
    agent: AgentTrack,
    check_at: Option<Instant>,
}

struct Client {
    stream: UnixStream,
    buf: Vec<u8>,
    /// Respuestas pendientes de escribir (el socket nunca se escribe bloqueando).
    out: VecDeque<u8>,
    /// El cliente cerró su extremo de escritura (half-close); esperar respuestas pendientes.
    read_closed: bool,
    gone_emitted: bool,
    /// Peticiones reenviadas a la UI pendientes de `Command::IpcReply`.
    pending_replies: usize,
    /// Se dejó de atender por la contrapresión (`saturated`): no se lee el
    /// socket ni se procesan las líneas de `buf` hasta que haya cupo.
    paused: bool,
}

impl Client {
    /// Contrapresión: con demasiadas peticiones en vuelo o respuestas sin
    /// escribir, el cliente espera. Las líneas ya leídas quedan en `buf` y lo
    /// demás en el buffer del kernel (el `write` del cliente se bloquea), así
    /// que la memoria por cliente queda acotada aunque nunca lea.
    fn saturated(&self) -> bool {
        self.pending_replies >= MAX_IN_FLIGHT || self.out.len() >= OUT_HIGH_WATER
    }
}

/// Peticiones de un cliente reenviadas a la UI sin respuesta, como máximo.
/// Los hooks y el CLI mandan una sola; el tope solo frena a quien encadena
/// muchas sin leer. 32 deja `out` por debajo de `MAX_CLIENT_OUT` incluso con
/// respuestas grandes (ver allí) y no limita el ritmo: cada vuelta de la UI
/// responde las 32 de una vez. Con 64 y 200 panes, el peor caso pasaría los
/// 4 MiB.
const MAX_IN_FLIGHT: usize = 32;

/// Con esto pendiente de escribir en `out` se deja de procesar peticiones del
/// cliente hasta que el socket acepte más. Es alto a propósito: un cliente que
/// escribe todas sus peticiones antes de leer (como E6.4b, 2000 `list_panes`,
/// ~450 KB de respuestas) no lee hasta terminar su `write`, y si el reactor
/// se frenara antes ambos esperarían para siempre. Con 1 MiB ese patrón
/// funciona hasta ~1 MiB de respuestas y un cliente que nunca lee retiene a
/// lo sumo eso (más las `MAX_IN_FLIGHT` en vuelo).
const OUT_HIGH_WATER: usize = 1024 * 1024;

/// Un cliente que acumula más que esto sin leer se desconecta. Con la
/// contrapresión, `out` no pasa de `OUT_HIGH_WATER` más las `MAX_IN_FLIGHT`
/// respuestas en vuelo: `list_panes` con 200 panes y textos largos pesa
/// ~66 KB, así que el peor caso legítimo es ~3,1 MB. Bajarlo cortaría a ese
/// cliente sin ahorrar memoria (la contrapresión ya la acota); queda como red
/// de seguridad.
const MAX_CLIENT_OUT: usize = 4 * 1024 * 1024;

/// Una línea sin salto más larga que esto corta al cliente.
const MAX_CLIENT_LINE: usize = 1 << 20;
const MAX_CLIENTS: usize = 64;
const CLIENT_LIMIT_WARN_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Copy, Clone)]
enum CmdStream {
    Stdout,
    Stderr,
}

struct BgCommand {
    id: u64,
    child: Child,
    pid: i32,
    tail: bool,
    max_output: usize,
    stop_at_limit: bool,
    stopped: bool,
    stdout_pipe: Option<ChildStdout>,
    stderr_pipe: Option<ChildStderr>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
    timed_out: bool,
    cancelled: bool,
    exited: bool,
    exit_code: Option<i32>,
    deadline: Option<Instant>,
}

impl Drop for BgCommand {
    fn drop(&mut self) {
        if !self.exited {
            kill_process_tree(self.pid);
            let _ = self.child.try_wait();
        }
    }
}

struct Inner {
    poller: Arc<Poller>,
    shared: Arc<Shared>,
    panes: FxHashMap<PaneId, RPane>,
    clients: FxHashMap<u64, Client>,
    next_client: u64,
    bg_cmds: FxHashMap<u64, BgCommand>,
    next_cmd_slot: u64,
    uid: u32,
    client_limit_warn: WarnThrottle,
    listener: Option<UnixListener>,
    socket: PathBuf,
    registry: Registry,
    palette: Palette,
    buf: Box<[u8]>,
    /// Grupos de procesos de panes cerrados, pendientes de SIGKILL. Vive fuera
    /// del pane: el hijo directo (el shell) suele salir con el SIGHUP antes
    /// que lo que corría dentro, y el pane se elimina con él.
    reap: Vec<(Instant, Vec<i32>)>,
}

impl Inner {
    fn run(&mut self) {
        let mut events = Events::new();
        loop {
            let timeout = self
                .next_deadline()
                .map(|d| d.saturating_duration_since(Instant::now()));
            events.clear();
            if let Err(e) = self.poller.wait(&mut events, timeout)
                && e.kind() != ErrorKind::Interrupted
            {
                self.fatal(format!("poll: {e}"));
                return;
            }
            self.shared
                .counters
                .poll_wakeups
                .fetch_add(1, Ordering::Relaxed);
            let turn_start = Instant::now();

            let cmds = std::mem::take(&mut *self.shared.commands.lock().unwrap());
            for cmd in cmds {
                if matches!(cmd, Command::Shutdown) {
                    self.shutdown();
                    return;
                }
                #[cfg(test)]
                if matches!(cmd, Command::Fail) {
                    self.fatal("falla simulada".into());
                    return;
                }
                self.command(cmd);
            }

            for ev in events.iter() {
                let id = (ev.key >> KIND_SHIFT) as u64;
                match ev.key & KIND_MASK {
                    KIND_PTY => {
                        let pane = PaneId(id);
                        if ev.readable {
                            self.read_pane(pane);
                        }
                        if ev.writable {
                            self.flush_writes(pane);
                        }
                    }
                    KIND_PROC => self.child_exited(PaneId(id)),
                    KIND_CLIENT => {
                        if ev.writable {
                            self.flush_client(id);
                        }
                        if ev.readable {
                            self.read_client(id);
                        } else {
                            // Vaciar `out` pudo devolverle cupo.
                            self.resume_client(id);
                        }
                    }
                    KIND_CMD_STDOUT => {
                        if ev.readable {
                            self.read_cmd_pipe(id, CmdStream::Stdout);
                        }
                    }
                    KIND_CMD_STDERR => {
                        if ev.readable {
                            self.read_cmd_pipe(id, CmdStream::Stderr);
                        }
                    }
                    KIND_CMD_PROC => self.cmd_exited(id),
                    _ if ev.key == KEY_LISTENER => self.accept(),
                    _ => {}
                }
            }

            self.process_term_events();
            self.timers();
            self.shared
                .counters
                .turn_us_max
                .fetch_max(turn_start.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }

    /// Avisa a la UI que el reactor se detiene, para que guarde la sesión y
    /// cierre. Los PTY quedan abiertos: se cierran al salir el proceso y los
    /// hijos reciben SIGHUP.
    fn fatal(&mut self, error: String) {
        log::error!("el reactor se detiene: {error}");
        self.shared
            .emit(|ob| ob.events.push(ReactorEvent::Fatal { error }));
    }

    fn shutdown(&mut self) {
        for (_, mut p) in self.panes.drain() {
            p.alive.store(false, Ordering::Release);
            // No esperar a los hijos: envía SIGHUP y suelta el master sin bloquear.
            p.pty.detach_on_shutdown();
        }
        for (_, mut cmd) in self.bg_cmds.drain() {
            if let Some(p) = cmd.stdout_pipe.take() {
                let _ = self.poller.delete(&p);
            }
            if let Some(p) = cmd.stderr_pipe.take() {
                let _ = self.poller.delete(&p);
            }
            if !cmd.exited {
                kill_process_tree(cmd.pid);
                let _ = cmd.child.try_wait();
                cmd.exited = true;
            } else if cmd.pid > 0 {
                unsafe { libc::kill(-cmd.pid, libc::SIGKILL) };
            }
        }
        if self.listener.is_some() {
            let _ = std::fs::remove_file(&self.socket);
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let mut best: Option<Instant> = None;
        let mut consider = |t: Option<Instant>| {
            if let Some(t) = t {
                best = Some(best.map_or(t, |b| b.min(t)));
            }
        };
        for (t, _) in &self.reap {
            consider(Some(*t));
        }
        for p in self.panes.values() {
            consider(p.check_at);
            consider(p.parser.sync_timeout().sync_timeout());
        }
        for cmd in self.bg_cmds.values() {
            consider(cmd.deadline);
        }
        best
    }

    fn command(&mut self, cmd: Command) {
        match cmd {
            Command::Attach {
                pane,
                pty,
                term,
                size,
                alive,
            } => {
                let fd_key = key(pane.0, KIND_PTY);
                let mut eof = false;
                if let Err(e) = unsafe {
                    self.poller
                        .add_with_mode(pty.file(), Event::readable(fd_key), PollMode::Level)
                } {
                    log::error!("registrar pty {pane:?}: {e}");
                    eof = true;
                }
                let pid = pty.pid();
                let proc_ok = if let Some(nz) = std::num::NonZeroI32::new(pid) {
                    let filter = unsafe { Process::from_pid(nz, ProcessOps::Exit) };
                    match self
                        .poller
                        .add_filter(filter, key(pane.0, KIND_PROC), PollMode::Oneshot)
                    {
                        Ok(()) => true,
                        Err(e) => {
                            log::debug!("vigilar salida de {pane:?} (pid {pid}): {e}");
                            false
                        }
                    }
                } else {
                    false
                };
                self.panes.insert(
                    pane,
                    RPane {
                        pty,
                        term,
                        parser: Processor::new(),
                        size,
                        write_q: VecDeque::new(),
                        want_write: false,
                        eof,
                        alive,
                        agent: AgentTrack::default(),
                        check_at: None,
                    },
                );
                // Si el hijo ya había terminado antes de Attach, cerrar el pane de inmediato
                // para evitar que el fd en modo Level gire al 100% de CPU.
                if !proc_ok || child_already_exited(pid) {
                    self.child_exited(pane);
                }
            }
            Command::Write { pane, bytes } => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.write_q.extend(bytes);
                    self.flush_writes(pane);
                }
            }
            Command::Resize { pane, size } => {
                if let Some(p) = self.panes.get_mut(&pane)
                    && (p.size.num_cols != size.num_cols
                        || p.size.num_lines != size.num_lines
                        || p.size.cell_width != size.cell_width
                        || p.size.cell_height != size.cell_height)
                {
                    p.size = size;
                    if let Err(e) = p.pty.resize(size) {
                        log::debug!("resize {pane:?}: {e}");
                    }
                }
            }
            Command::Kill { pane } => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    // Grupos a terminar: el de la sesión del pane (pgid = pid del
                    // hijo, por setsid) y el que está en primer plano (lo que el
                    // usuario corría, p. ej. un agente o un `sleep` con trap HUP).
                    let pid = p.pty.pid();
                    let mut groups = vec![pid];
                    if let Some(fg) = proc::foreground_pgid(p.pty.file().as_raw_fd())
                        && fg != pid
                    {
                        groups.push(fg);
                    }
                    for g in &groups {
                        unsafe { libc::kill(-*g, libc::SIGHUP) };
                    }
                    unsafe { libc::kill(pid, libc::SIGHUP) };
                    self.reap.push((Instant::now() + KILL_GRACE, groups));
                }
            }
            Command::IpcReply { client, response } => {
                if let Some(c) = self.clients.get_mut(&client) {
                    c.pending_replies = c.pending_replies.saturating_sub(1);
                }
                self.reply(client, &response);
                self.resume_client(client);
            }
            Command::RunCommand {
                id,
                spec,
                tail,
                max_output,
                stop_at_limit,
            } => self.spawn_bg_command(id, *spec, tail, max_output, stop_at_limit),
            Command::CancelCommand { id } => self.cancel_bg_command(id),
            Command::SetPalette(p) => self.palette = *p,
            Command::Shutdown => {}
            #[cfg(test)]
            Command::Fail => {}
        }
    }

    fn drain_pane_read(&mut self, pane: PaneId) -> bool {
        let Some(p) = self.panes.get_mut(&pane) else {
            return false;
        };
        let mut total = 0usize;
        let mut hit_eof = false;
        loop {
            match p.pty.file().read(&mut self.buf) {
                Ok(0) => {
                    hit_eof = true;
                    break;
                }
                Ok(n) => {
                    total += n;
                    self.shared
                        .counters
                        .read_calls
                        .fetch_add(1, Ordering::Relaxed);
                    let mut term = p.term.lock_unfair();
                    p.parser.advance(&mut *term, &self.buf[..n]);
                    drop(term);
                    if total >= MAX_READ_PER_TURN {
                        break;
                    }
                }
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted =>
                {
                    break;
                }
                Err(_) => {
                    // EIO u otro error fatal en el master: el esclavo cerró.
                    hit_eof = true;
                    break;
                }
            }
        }
        if total > 0 {
            self.shared
                .counters
                .bytes_read
                .fetch_add(total as u64, Ordering::Relaxed);
            if p.check_at.is_none() {
                p.check_at = Some(Instant::now() + AGENT_CHECK_DELAY);
            }
            // Si todo quedó dentro de un bloque sincronizado (DEC 2026), aún no hay nada que dibujar.
            if p.parser.sync_bytes_count() < total {
                self.shared.emit(|ob| {
                    if !ob.dirty.contains(&pane) {
                        ob.dirty.push(pane);
                    }
                });
            }
        }
        if hit_eof && !p.eof {
            // Quitar del poller en modo Level para no girar al 100% de CPU mientras
            // llega EVFILT_PROC (o si el hijo ya salió).
            let _ = self.poller.delete(p.pty.file());
            p.eof = true;
            p.want_write = false;
        }
        hit_eof
    }

    fn read_pane(&mut self, pane: PaneId) {
        let hit_eof = self.drain_pane_read(pane);
        if hit_eof {
            let exited = self
                .panes
                .get(&pane)
                .is_some_and(|p| child_already_exited(p.pty.pid()));
            if exited {
                self.child_exited(pane);
            }
        }
    }

    fn flush_writes(&mut self, pane: PaneId) {
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        if p.eof {
            p.write_q.clear();
            return;
        }
        while !p.write_q.is_empty() {
            let (a, _) = p.write_q.as_slices();
            match p.pty.file().write(a) {
                Ok(0) => break,
                Ok(n) => {
                    p.write_q.drain(..n);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => {
                    log::debug!("escritura en {pane:?}: {e}");
                    p.write_q.clear();
                    break;
                }
            }
        }
        let want = !p.write_q.is_empty();
        if want != p.want_write {
            p.want_write = want;
            let k = key(pane.0, KIND_PTY);
            let interest = if want {
                Event::all(k)
            } else {
                Event::readable(k)
            };
            let _ = self
                .poller
                .modify_with_mode(p.pty.file(), interest, PollMode::Level);
        }
    }

    fn child_exited(&mut self, pane: PaneId) {
        // Leer lo que quede antes de cerrar.
        if self.panes.get(&pane).is_some_and(|p| !p.eof) {
            self.drain_pane_read(pane);
        }
        let Some(mut p) = self.panes.remove(&pane) else {
            return;
        };
        // Marcar como muerto ANTES de recolectar el PID para evitar consultas sobre
        // un PID reutilizado desde PaneHandle::cwd().
        p.alive.store(false, Ordering::Release);
        if !p.eof {
            let _ = self.poller.delete(p.pty.file());
        }
        let code = p.pty.try_wait().ok().flatten().flatten();
        drop(p);
        self.shared
            .emit(|ob| ob.events.push(ReactorEvent::Exited { pane, code }));
    }

    fn process_term_events(&mut self) {
        let evs = std::mem::take(&mut *self.shared.term_events.lock().unwrap());
        for (pane, ev) in evs {
            match ev {
                TermEvent::PtyWrite(text) => {
                    if let Some(p) = self.panes.get_mut(&pane) {
                        p.write_q.extend(text.into_bytes());
                        self.flush_writes(pane);
                    }
                }
                TermEvent::ColorRequest(idx, fmt) => {
                    let color = self
                        .panes
                        .get(&pane)
                        .and_then(|p| p.term.lock().colors()[idx])
                        .unwrap_or_else(|| self.palette.get(idx));
                    let reply = fmt(color);
                    if let Some(p) = self.panes.get_mut(&pane) {
                        p.write_q.extend(reply.into_bytes());
                        self.flush_writes(pane);
                    }
                }
                TermEvent::TextAreaSizeRequest(fmt) => {
                    if let Some(p) = self.panes.get_mut(&pane) {
                        let reply = fmt(p.size);
                        p.write_q.extend(reply.into_bytes());
                        self.flush_writes(pane);
                    }
                }
                TermEvent::Title(t) => self.shared.emit(|ob| {
                    ob.events.push(ReactorEvent::Title {
                        pane,
                        title: Some(t),
                    })
                }),
                TermEvent::ResetTitle => self
                    .shared
                    .emit(|ob| ob.events.push(ReactorEvent::Title { pane, title: None })),
                TermEvent::Bell => self
                    .shared
                    .emit(|ob| ob.events.push(ReactorEvent::Bell { pane })),
                TermEvent::ClipboardStore(_, text) => self
                    .shared
                    .emit(|ob| ob.events.push(ReactorEvent::ClipboardStore { text })),
                _ => {}
            }
        }
    }

    fn timers(&mut self) {
        let now = Instant::now();
        let mut to_check = Vec::new();
        let mut sync_done = Vec::new();
        for (id, p) in &mut self.panes {
            if p.check_at.is_some_and(|t| t <= now) {
                p.check_at = None;
                to_check.push(*id);
            }
            if p.parser
                .sync_timeout()
                .sync_timeout()
                .is_some_and(|t| t <= now)
            {
                p.parser.stop_sync(&mut *p.term.lock());
                sync_done.push(*id);
            }
        }
        // Escalada: lo que siga vivo en esos grupos tras la gracia recibe SIGKILL.
        self.reap.retain(|(deadline, groups)| {
            if *deadline > now {
                return true;
            }
            for g in groups {
                unsafe {
                    if libc::kill(-*g, 0) == 0 {
                        log::debug!("SIGKILL al grupo {g} (ignoró SIGHUP)");
                        libc::kill(-*g, libc::SIGKILL);
                    }
                }
            }
            false
        });
        for cmd in self.bg_cmds.values_mut() {
            if cmd.deadline.is_some_and(|t| t <= now) {
                cmd.deadline = None;
                if !cmd.cancelled && !cmd.timed_out {
                    cmd.timed_out = true;
                    if cmd.exited {
                        if cmd.pid > 0 {
                            unsafe { libc::kill(-cmd.pid, libc::SIGKILL) };
                        }
                    } else {
                        kill_process_tree(cmd.pid);
                    }
                }
            }
        }
        if !sync_done.is_empty() {
            self.shared.emit(|ob| {
                for p in sync_done {
                    if !ob.dirty.contains(&p) {
                        ob.dirty.push(p);
                    }
                }
            });
        }
        for pane in to_check {
            let t = Instant::now();
            self.check_agent(pane);
            self.shared
                .counters
                .agent_check_us_max
                .fetch_max(t.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }

    /// Identifica el agente en primer plano y evalúa su estado.
    fn check_agent(&mut self, pane: PaneId) {
        self.shared
            .counters
            .agent_checks
            .fetch_add(1, Ordering::Relaxed);
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        let shell_pid = p.pty.pid();
        let pgid = proc::foreground_pgid(p.pty.file().as_raw_fd()).unwrap_or(shell_pid);

        // El shell puede hacer `exec` del agente (mismo pid), así que se
        // identifica por (pid, ejecutable). Si hay un wrapper en primer plano
        // (`pgid != shell_pid`), también se inspeccionan los procesos del grupo.
        let exe = proc::exe_path(pgid).unwrap_or_default();
        let child_died = p.agent.detected_pid != 0
            && p.agent.detected_pid != pgid
            && unsafe { libc::kill(p.agent.detected_pid, 0) != 0 };
        let base_changed = pgid != p.agent.pid || exe != p.agent.exe || child_died;
        let pgrp = if pgid != shell_pid && (base_changed || p.agent.manifest.is_none()) {
            proc::pgrp_pids(pgid)
        } else {
            Vec::new()
        };
        let sig = pgrp_sig(&pgrp);
        if base_changed
            || (pgid != shell_pid && p.agent.manifest.is_none() && sig != p.agent.group_sig)
        {
            p.agent.pid = pgid;
            p.agent.exe = exe;
            p.agent.group_sig = sig;
            match self
                .registry
                .identify_group(pgid, shell_pid, &p.agent.exe, &pgrp)
            {
                Some((m, dpid)) => {
                    p.agent.manifest = Some(m.name.clone());
                    p.agent.detected_pid = dpid;
                }
                None => {
                    p.agent.manifest = None;
                    p.agent.detected_pid = 0;
                }
            }
        }

        let next = match &p.agent.manifest {
            None => {
                // Un agente con hooks puede correr bajo un wrapper no reconocido:
                // mientras no vuelva el shell al primer plano, se mantiene.
                match &p.agent.snapshot {
                    Some(s) if s.reported && pgid != shell_pid => Some(s.clone()),
                    _ => None,
                }
            }
            Some(name) => {
                let prev = p.agent.snapshot.clone();
                match prev {
                    Some(mut s) if s.reported => {
                        if let Some(m) = self.registry.by_name(name)
                            && (m.has_prompts() || m.has_interrupted())
                            && (s.state == AgentState::Working
                                || (s.state == AgentState::Blocked && p.agent.prompt_blocked))
                        {
                            let screen = screen_tail(&p.term, m.lines);
                            if m.shows_prompt(&screen) {
                                p.agent.prompt_blocked = true;
                                s.state = AgentState::Blocked;
                            } else {
                                p.agent.prompt_blocked = false;
                                s.state = if m.was_interrupted(&screen) {
                                    AgentState::Idle
                                } else {
                                    AgentState::Working
                                };
                            }
                        }
                        Some(s)
                    }
                    _ => {
                        let m = self.registry.by_name(name);
                        let state = m.map_or(AgentState::Idle, |m| {
                            m.classify(&screen_tail(&p.term, m.lines))
                        });
                        Some(AgentSnapshot {
                            kind: name.clone(),
                            state,
                            summary: None,
                            reported: false,
                        })
                    }
                }
            }
        };

        if next.is_none() {
            p.agent.session = None;
            p.agent.prompt_blocked = false;
        }
        if next != p.agent.snapshot {
            p.agent.snapshot = next.clone();
            self.shared
                .emit(|ob| ob.events.push(ReactorEvent::Agent { pane, agent: next }));
        }
    }

    fn accept(&mut self) {
        let Some(l) = &self.listener else { return };
        loop {
            match l.accept() {
                Ok((stream, _)) => {
                    if !can_accept_client(self.clients.len(), MAX_CLIENTS) {
                        if let Some(suppressed) = self.client_limit_warn.record(Instant::now()) {
                            if suppressed == 0 {
                                log::warn!(
                                    "límite de clientes IPC alcanzado ({MAX_CLIENTS}); conexión rechazada"
                                );
                            } else {
                                log::warn!(
                                    "límite de clientes IPC alcanzado ({MAX_CLIENTS}); conexión rechazada ({suppressed} adicionales omitidos)"
                                );
                            }
                        }
                        continue;
                    }
                    match peer_uid(&stream) {
                        Ok(uid) if uid_matches(uid, self.uid) => {}
                        Ok(uid) => {
                            log::warn!(
                                "conexión IPC rechazada: UID del cliente ({uid}) distinto del proceso ({})",
                                self.uid
                            );
                            continue;
                        }
                        Err(e) => {
                            log::warn!(
                                "conexión IPC rechazada: no se pudo obtener UID del cliente: {e}"
                            );
                            continue;
                        }
                    }
                    let _ = stream.set_nonblocking(true);
                    let id = self.next_client;
                    self.next_client += 1;
                    if unsafe {
                        self.poller
                            .add(&stream, Event::readable(key(id, KIND_CLIENT)))
                    }
                    .is_ok()
                    {
                        self.clients.insert(
                            id,
                            Client {
                                stream,
                                buf: Vec::new(),
                                out: VecDeque::new(),
                                read_closed: false,
                                gone_emitted: false,
                                pending_replies: 0,
                                paused: false,
                            },
                        );
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => {
                    log::warn!("accept: {e}");
                    break;
                }
            }
        }
        if let Some(l) = &self.listener {
            let _ = self.poller.modify(l, Event::readable(KEY_LISTENER));
        }
    }

    /// Atiende al cliente: procesa las líneas completas de `buf` y lee más del
    /// socket, mientras la contrapresión lo permita (`Client::saturated`). Se
    /// llama con el evento de lectura y al recuperar cupo (`resume_client`).
    fn read_client(&mut self, id: u64) {
        let mut tmp = [0u8; 4096];
        loop {
            loop {
                let Some(c) = self.clients.get_mut(&id) else {
                    return;
                };
                if c.saturated() {
                    c.paused = true;
                    return self.rearm_client(id);
                }
                let Some(pos) = c.buf.iter().position(|&b| b == b'\n') else {
                    break;
                };
                let line: Vec<u8> = c.buf.drain(..=pos).collect();
                self.client_line(id, &line);
            }
            let Some(c) = self.clients.get_mut(&id) else {
                return;
            };
            c.paused = false;
            // Leer hasta tener al menos una línea completa nueva.
            loop {
                match c.stream.read(&mut tmp) {
                    Ok(0) => {
                        c.read_closed = true;
                        let emit = c.pending_replies > 0 && !c.gone_emitted;
                        if emit {
                            c.gone_emitted = true;
                        }
                        if emit {
                            self.shared
                                .emit(|ob| ob.events.push(ReactorEvent::ClientGone { client: id }));
                        }
                        return self.rearm_client(id);
                    }
                    Ok(n) => {
                        c.buf.extend_from_slice(&tmp[..n]);
                        if c.buf.len() > MAX_CLIENT_LINE {
                            return self.drop_client(id);
                        }
                        if tmp[..n].contains(&b'\n') {
                            break;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        return self.rearm_client(id);
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return self.drop_client(id),
                }
            }
        }
    }

    /// Retoma un cliente frenado por la contrapresión si ya tiene cupo.
    fn resume_client(&mut self, id: u64) {
        if self
            .clients
            .get(&id)
            .is_some_and(|c| c.paused && !c.saturated())
        {
            self.read_client(id);
        }
    }

    fn client_line(&mut self, id: u64, line: &[u8]) {
        let text = String::from_utf8_lossy(line);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        match serde_json::from_str::<Request>(text) {
            Ok(req) => self.request(id, req),
            Err(e) => self.reply(id, &Response::error(format!("petición inválida: {e}"))),
        }
    }

    fn request(&mut self, client: u64, req: Request) {
        self.shared
            .counters
            .ipc_requests
            .fetch_add(1, Ordering::Relaxed);
        match req {
            Request::Ping => self.reply(client, &Response::ok()),
            Request::Report {
                pane,
                state,
                agent,
                summary,
                session,
                cwd,
            } => {
                let pane = PaneId(pane);
                let Some(p) = self.panes.get_mut(&pane) else {
                    return self.reply(client, &Response::error("pane inexistente"));
                };
                p.agent.prompt_blocked = false;
                let kind = agent
                    .or_else(|| p.agent.manifest.clone())
                    .or_else(|| p.agent.snapshot.as_ref().map(|s| s.kind.clone()))
                    .unwrap_or_else(|| "agent".into());
                let snap = AgentSnapshot {
                    kind: kind.clone(),
                    state,
                    summary,
                    reported: true,
                };
                if p.agent.snapshot.as_ref() != Some(&snap) {
                    p.agent.snapshot = Some(snap.clone());
                    self.shared.emit(|ob| {
                        ob.events.push(ReactorEvent::Agent {
                            pane,
                            agent: Some(snap),
                        })
                    });
                }
                if let Some(id) = session.filter(|s| !s.is_empty())
                    && p.agent.session.as_deref() != Some(id.as_str())
                {
                    p.agent.session = Some(id.clone());
                    let session = AgentSession {
                        kind,
                        id,
                        cwd: cwd.map(PathBuf::from),
                    };
                    self.shared.emit(|ob| {
                        ob.events.push(ReactorEvent::AgentSession {
                            pane,
                            session: Some(session),
                        })
                    });
                }
                self.reply(client, &Response::ok());
            }
            Request::Clear { pane } => {
                let pane = PaneId(pane);
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.agent.prompt_blocked = false;
                    if let Some(s) = &mut p.agent.snapshot {
                        s.reported = false;
                    }
                    if p.agent.session.take().is_some() {
                        self.shared.emit(|ob| {
                            ob.events.push(ReactorEvent::AgentSession {
                                pane,
                                session: None,
                            })
                        });
                    }
                    p.agent.pid = 0;
                    p.check_at = Some(Instant::now());
                }
                self.reply(client, &Response::ok());
            }
            other => {
                if let Some(c) = self.clients.get_mut(&client) {
                    c.pending_replies += 1;
                }
                self.shared.emit(|ob| {
                    ob.events.push(ReactorEvent::Ipc {
                        client,
                        request: other,
                    })
                });
            }
        }
    }

    /// Encola una respuesta y escribe lo que el socket acepte sin bloquear.
    fn reply(&mut self, client: u64, resp: &Response) {
        let Some(c) = self.clients.get_mut(&client) else {
            return;
        };
        let mut line = serde_json::to_vec(resp).unwrap_or_default();
        line.push(b'\n');
        if c.out.len() + line.len() > MAX_CLIENT_OUT {
            log::warn!("cliente IPC {client} no lee sus respuestas; se desconecta");
            self.drop_client(client);
            return;
        }
        c.out.extend(line);
        self.flush_client(client);
    }

    fn flush_client(&mut self, id: u64) {
        let mut broken = false;
        if let Some(c) = self.clients.get_mut(&id) {
            while !c.out.is_empty() {
                let (a, _) = c.out.as_slices();
                match c.stream.write(a) {
                    Ok(0) => {
                        broken = true;
                        break;
                    }
                    Ok(n) => {
                        c.out.drain(..n);
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => {
                        broken = true;
                        break;
                    }
                }
            }
        }
        if broken {
            self.drop_client(id);
        } else {
            self.rearm_client(id);
        }
    }

    /// Vuelve a pedir eventos del cliente (los registros son de un solo disparo):
    /// lectura si no hizo half-close ni está frenado por la contrapresión, y
    /// escritura solo si hay respuestas pendientes.
    fn rearm_client(&mut self, id: u64) {
        let Some(c) = self.clients.get(&id) else {
            return;
        };
        let read = !c.read_closed && !c.saturated();
        let write = !c.out.is_empty();
        if c.read_closed && c.pending_replies == 0 && !write {
            // Half-close y todo respondido: cerrar.
            return self.drop_client(id);
        }
        // Sin lectura ni escritura (half-close o contrapresión con respuestas
        // aún en la UI) no se arma nada: `IpcReply` lo retoma.
        let k = key(id, KIND_CLIENT);
        let interest = match (read, write) {
            (true, true) => Event::all(k),
            (true, false) => Event::readable(k),
            (false, true) => Event::writable(k),
            (false, false) => Event::none(k),
        };
        let _ = self.poller.modify(&c.stream, interest);
    }

    fn drop_client(&mut self, id: u64) {
        if let Some(c) = self.clients.remove(&id) {
            let _ = self.poller.delete(&c.stream);
            if c.pending_replies > 0 && !c.gone_emitted {
                self.shared
                    .emit(|ob| ob.events.push(ReactorEvent::ClientGone { client: id }));
            }
        }
    }

    fn spawn_bg_command(
        &mut self,
        id: u64,
        spec: CommandSpec,
        tail: bool,
        max_output: usize,
        stop_at_limit: bool,
    ) {
        let mut proc_cmd = std::process::Command::new(&spec.program);
        proc_cmd
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(cwd) = &spec.cwd {
            proc_cmd.current_dir(cwd);
        }
        for name in app_env_names(std::env::vars_os().map(|(k, _)| k)) {
            proc_cmd.env_remove(name);
        }
        for (k, v) in &spec.env {
            proc_cmd.env(k, v);
        }

        let mut child = match proc_cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.shared.emit(|ob| {
                    ob.events.push(ReactorEvent::CommandDone {
                        id,
                        code: None,
                        stdout: String::new(),
                        stderr: e.to_string(),
                        truncated: false,
                        timed_out: false,
                        cancelled: false,
                    });
                });
                return;
            }
        };

        let pid = child.id() as i32;
        let slot = self.next_cmd_slot;
        self.next_cmd_slot += 1;

        let mut stdout_pipe = child.stdout.take();
        if let Some(pipe) = &stdout_pipe {
            let ok = set_fd_nonblocking(pipe.as_raw_fd()).is_ok()
                && unsafe {
                    self.poller.add_with_mode(
                        pipe,
                        Event::readable(key(slot, KIND_CMD_STDOUT)),
                        PollMode::Level,
                    )
                }
                .is_ok();
            if !ok {
                log::error!("registrar stdout de comando {id}");
                stdout_pipe = None;
            }
        }

        let mut stderr_pipe = child.stderr.take();
        if let Some(pipe) = &stderr_pipe {
            let ok = set_fd_nonblocking(pipe.as_raw_fd()).is_ok()
                && unsafe {
                    self.poller.add_with_mode(
                        pipe,
                        Event::readable(key(slot, KIND_CMD_STDERR)),
                        PollMode::Level,
                    )
                }
                .is_ok();
            if !ok {
                log::error!("registrar stderr de comando {id}");
                stderr_pipe = None;
            }
        }

        let proc_err_esrch = if let Some(nz) = std::num::NonZeroI32::new(pid) {
            let filter = unsafe { Process::from_pid(nz, ProcessOps::Exit) };
            match self
                .poller
                .add_filter(filter, key(slot, KIND_CMD_PROC), PollMode::Oneshot)
            {
                Ok(()) => None,
                Err(e) => {
                    log::debug!("vigilar salida de comando {id} (pid {pid}): {e}");
                    Some(e.raw_os_error() == Some(libc::ESRCH))
                }
            }
        } else {
            Some(true)
        };

        let deadline = spec.timeout.map(|d| Instant::now() + d);
        self.bg_cmds.insert(
            slot,
            BgCommand {
                id,
                child,
                pid,
                tail,
                max_output,
                stop_at_limit,
                stopped: false,
                stdout_pipe,
                stderr_pipe,
                stdout: Vec::new(),
                stderr: Vec::new(),
                truncated: false,
                timed_out: false,
                cancelled: false,
                exited: false,
                exit_code: None,
                deadline,
            },
        );

        if let Some(esrch) = proc_err_esrch {
            self.reap_bg_command(slot, esrch);
            self.drain_cmd_pipe(slot, CmdStream::Stdout);
            self.drain_cmd_pipe(slot, CmdStream::Stderr);
            self.maybe_finish_command(slot);
        } else if child_already_exited(pid) {
            self.reap_bg_command(slot, false);
            self.drain_cmd_pipe(slot, CmdStream::Stdout);
            self.drain_cmd_pipe(slot, CmdStream::Stderr);
            self.maybe_finish_command(slot);
        }
    }

    fn cancel_bg_command(&mut self, id: u64) {
        let slots: Vec<u64> = self
            .bg_cmds
            .iter()
            .filter_map(|(&slot, cmd)| (cmd.id == id).then_some(slot))
            .collect();
        for slot in slots {
            if let Some(cmd) = self.bg_cmds.get_mut(&slot) {
                if cmd.timed_out || cmd.cancelled || cmd.stopped {
                    continue;
                }
                cmd.cancelled = true;
                cmd.deadline = None;
                if cmd.exited {
                    if cmd.pid > 0 {
                        unsafe { libc::kill(-cmd.pid, libc::SIGKILL) };
                    }
                } else {
                    kill_process_tree(cmd.pid);
                }
            }
        }
    }

    fn drain_cmd_pipe(&mut self, slot: u64, stream: CmdStream) -> bool {
        let Some(cmd) = self.bg_cmds.get_mut(&slot) else {
            return false;
        };
        let mut total = 0usize;
        let mut hit_eof = false;
        loop {
            let read_res = match stream {
                CmdStream::Stdout => match cmd.stdout_pipe.as_mut() {
                    Some(p) => p.read(&mut self.buf),
                    None => return false,
                },
                CmdStream::Stderr => match cmd.stderr_pipe.as_mut() {
                    Some(p) => p.read(&mut self.buf),
                    None => return false,
                },
            };
            match read_res {
                Ok(0) => {
                    hit_eof = true;
                    break;
                }
                Ok(n) => {
                    total += n;
                    let out = match stream {
                        CmdStream::Stdout => &mut cmd.stdout,
                        CmdStream::Stderr => &mut cmd.stderr,
                    };
                    if cmd.tail {
                        out.extend_from_slice(&self.buf[..n]);
                        if out.len() >= cmd.max_output.saturating_mul(2) {
                            let drop_len = out.len() - cmd.max_output;
                            out.drain(..drop_len);
                            cmd.truncated = true;
                        }
                    } else {
                        let remaining = cmd.max_output.saturating_sub(out.len());
                        if remaining > 0 {
                            let take = n.min(remaining);
                            out.extend_from_slice(&self.buf[..take]);
                        }
                        if n > remaining {
                            cmd.truncated = true;
                            if cmd.stop_at_limit
                                && matches!(stream, CmdStream::Stdout)
                                && !cmd.stopped
                                && !cmd.timed_out
                                && !cmd.cancelled
                            {
                                cmd.stopped = true;
                                cmd.deadline = None;
                                if cmd.exited {
                                    if cmd.pid > 0 {
                                        unsafe { libc::kill(-cmd.pid, libc::SIGKILL) };
                                    }
                                } else {
                                    kill_process_tree(cmd.pid);
                                }
                            }
                        }
                    }
                    if total >= MAX_READ_PER_TURN {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    hit_eof = true;
                    break;
                }
            }
        }
        if hit_eof {
            match stream {
                CmdStream::Stdout => {
                    if let Some(p) = cmd.stdout_pipe.take() {
                        let _ = self.poller.delete(&p);
                    }
                }
                CmdStream::Stderr => {
                    if let Some(p) = cmd.stderr_pipe.take() {
                        let _ = self.poller.delete(&p);
                    }
                }
            }
        }
        hit_eof
    }

    fn read_cmd_pipe(&mut self, slot: u64, stream: CmdStream) {
        let hit_eof = self.drain_cmd_pipe(slot, stream);
        if hit_eof {
            if self
                .bg_cmds
                .get(&slot)
                .is_some_and(|c| !c.exited && child_already_exited(c.pid))
            {
                self.reap_bg_command(slot, false);
            }
            self.maybe_finish_command(slot);
        }
    }

    fn cmd_exited(&mut self, slot: u64) {
        if !self.bg_cmds.contains_key(&slot) {
            return;
        }
        self.reap_bg_command(slot, true);
        self.drain_cmd_pipe(slot, CmdStream::Stdout);
        self.drain_cmd_pipe(slot, CmdStream::Stderr);
        self.maybe_finish_command(slot);
    }

    fn reap_bg_command(&mut self, slot: u64, wait_if_needed: bool) {
        let Some(cmd) = self.bg_cmds.get_mut(&slot) else {
            return;
        };
        if cmd.exited {
            return;
        }
        match cmd.child.try_wait() {
            Ok(Some(status)) => {
                cmd.exited = true;
                cmd.exit_code = status.code();
            }
            Ok(None) if wait_if_needed => {
                if let Ok(status) = cmd.child.wait() {
                    cmd.exited = true;
                    cmd.exit_code = status.code();
                }
            }
            Ok(None) => {}
            Err(_) => {
                cmd.exited = true;
            }
        }
    }

    fn maybe_finish_command(&mut self, slot: u64) {
        let should_close_tail = self.bg_cmds.get(&slot).is_some_and(|c| c.tail && c.exited);
        if should_close_tail {
            self.drain_cmd_pipe(slot, CmdStream::Stdout);
            self.drain_cmd_pipe(slot, CmdStream::Stderr);
            if let Some(cmd) = self.bg_cmds.get_mut(&slot) {
                if let Some(p) = cmd.stdout_pipe.take() {
                    let _ = self.poller.delete(&p);
                }
                if let Some(p) = cmd.stderr_pipe.take() {
                    let _ = self.poller.delete(&p);
                }
                if cmd.pid > 0 && !cmd.timed_out && !cmd.cancelled {
                    unsafe { libc::kill(-cmd.pid, libc::SIGTERM) };
                }
            }
        }
        let ready = self
            .bg_cmds
            .get(&slot)
            .is_some_and(|c| c.exited && c.stdout_pipe.is_none() && c.stderr_pipe.is_none());
        if !ready {
            return;
        }
        if let Some(mut cmd) = self.bg_cmds.remove(&slot) {
            let stdout = if cmd.tail && cmd.stdout.len() > cmd.max_output {
                cmd.truncated = true;
                String::from_utf8_lossy(&cmd.stdout[cmd.stdout.len() - cmd.max_output..])
                    .into_owned()
            } else {
                bytes_to_string(std::mem::take(&mut cmd.stdout))
            };
            let stderr = if cmd.tail && cmd.stderr.len() > cmd.max_output {
                cmd.truncated = true;
                String::from_utf8_lossy(&cmd.stderr[cmd.stderr.len() - cmd.max_output..])
                    .into_owned()
            } else {
                bytes_to_string(std::mem::take(&mut cmd.stderr))
            };
            self.shared.emit(|ob| {
                ob.events.push(ReactorEvent::CommandDone {
                    id: cmd.id,
                    code: cmd.exit_code,
                    stdout,
                    stderr,
                    truncated: cmd.truncated,
                    timed_out: cmd.timed_out,
                    cancelled: cmd.cancelled,
                });
            });
        }
    }
}

fn bytes_to_string(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn set_fd_nonblocking(fd: libc::c_int) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn app_env_names(names: impl Iterator<Item = OsString>) -> Vec<OsString> {
    names
        .filter(|name| {
            let bytes = name.as_encoded_bytes();
            bytes.starts_with(hw_core::env::PREFIX.as_bytes())
                || bytes.starts_with(hw_core::env::LEGACY_PREFIX.as_bytes())
        })
        .collect()
}

fn kill_process_tree(pid: i32) {
    if pid <= 1 {
        return;
    }
    unsafe {
        libc::kill(pid, libc::SIGSTOP);
    }
    let mut tree = vec![pid];
    let mut seen = FxHashSet::default();
    seen.insert(pid);
    let mut idx = 0;
    while idx < tree.len() {
        let parent = tree[idx];
        idx += 1;
        for child in proc::child_pids(parent) {
            if child > 1 && seen.insert(child) {
                unsafe {
                    libc::kill(child, libc::SIGSTOP);
                }
                tree.push(child);
            }
        }
    }
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
        for p in tree {
            libc::kill(p, libc::SIGKILL);
        }
    }
}

/// Comprueba si el proceso hijo ya terminó sin recolectarlo (preserva el zombie
/// hasta que `child_exited` marque `alive = false` y llame a `try_wait`).
fn child_already_exited(pid: i32) -> bool {
    if pid <= 0 {
        return true;
    }
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if r == 0 {
        info.si_pid != 0
    } else {
        io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }
}

/// Texto de las últimas `n` líneas de la pantalla (sin scrollback).
pub fn screen_tail(term: &SharedTerm, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    let term = term.lock();
    let grid = term.grid();
    let lines = grid.screen_lines();
    let cols = grid.columns();
    let last_non_empty = (0..lines).rev().find(|&l| {
        let row = &grid[Line(l as i32)];
        (0..cols).any(|c| {
            let cell = &row[Column(c)];
            !cell.flags.contains(Flags::WIDE_CHAR_SPACER) && !cell.c.is_whitespace()
        })
    });
    let Some(last) = last_non_empty else {
        return String::new();
    };
    let end = last + 1;
    let start = end.saturating_sub(n);
    let mut out = String::with_capacity((end - start) * (cols + 1));
    for l in start..end {
        let row = &grid[Line(l as i32)];
        let line_start = out.len();
        for c in 0..cols {
            let cell = &row[Column(c)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            out.push(cell.c);
        }
        let trimmed = out[line_start..].trim_end().len();
        out.truncate(line_start + trimmed);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn size() -> WindowSize {
        WindowSize {
            num_lines: 24,
            num_cols: 80,
            cell_width: 8,
            cell_height: 16,
        }
    }

    #[test]
    fn shutdown_and_wait_corta_los_comandos_antes_de_volver() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-fin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &dir.join("f.sock"),
        )
        .unwrap();
        let pid_file = dir.join("pid");
        reactor.run_command(
            1,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    format!("echo $$ > '{}'; exec sleep 1000", pid_file.display()),
                ],
                cwd: Some(dir.clone()),
                env: Vec::new(),
                timeout: None,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut pid = None;
        while pid.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            pid = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok());
        }
        let pid = pid.expect("el comando no arrancó");

        assert!(reactor.shutdown_and_wait(Duration::from_secs(5)));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut alive = true;
        while alive && Instant::now() < deadline {
            let mut status = 0;
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            alive = unsafe { libc::kill(pid, 0) } == 0;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!alive, "el comando siguió vivo tras cerrar el reactor");
        assert!(reactor.shutdown_and_wait(Duration::from_secs(1)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kill_escalates_to_sigkill_for_hup_ignoring_process() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-kill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("k.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: None,
            first_command: None,
            shell: Some("/bin/sh".into()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let pane = reactor.spawn(PaneId(9), &opts).unwrap();
        // Un proceso en primer plano que ignora SIGHUP (como un agente mal portado).
        reactor.write(PaneId(9), b"trap '' HUP; exec sleep 1000\n".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut victim = None;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            if let Some(pg) = pane.foreground_pgid()
                && proc::exe_path(pg).is_some_and(|e| e.ends_with("/sleep"))
            {
                victim = Some(pg);
                break;
            }
        }
        let victim = victim.expect("sleep debía quedar en primer plano");
        reactor.kill(PaneId(9));
        std::thread::sleep(KILL_GRACE + Duration::from_millis(1500));
        let alive = unsafe { libc::kill(victim, 0) } == 0;
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            !alive,
            "el proceso que ignora SIGHUP debía recibir SIGKILL tras la gracia"
        );
    }

    #[test]
    fn fatal_error_notifies_ui() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-fatal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let reactor = Reactor::start(
            Box::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &dir.join("t.sock"),
        )
        .unwrap();
        reactor.send(Command::Fail);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut error = None;
        while Instant::now() < deadline && error.is_none() {
            std::thread::sleep(Duration::from_millis(10));
            for ev in reactor.take().events {
                if let ReactorEvent::Fatal { error: e } = ev {
                    error = Some(e);
                }
            }
        }
        assert_eq!(error.as_deref(), Some("falla simulada"));
        assert!(wakes.load(Ordering::SeqCst) >= 1, "la UI debía despertar");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_echo_and_exit() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("t.sock");
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let reactor = Reactor::start(
            Box::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: None,
            first_command: None,
            shell: Some("/bin/sh".into()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let pane = reactor
            .spawn(
                PaneId(7),
                &SpawnOptions {
                    command: None,
                    ..opts
                },
            )
            .unwrap();
        reactor.write(PaneId(7), b"printf 'hola-%s\\n' vord; exit 3\n".to_vec());

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut exited = None;
        while Instant::now() < deadline && exited.is_none() {
            std::thread::sleep(Duration::from_millis(20));
            for ev in reactor.take().events {
                if let ReactorEvent::Exited { pane, code } = ev {
                    exited = Some((pane, code));
                }
            }
        }
        let (p, code) = exited.expect("el proceso debía terminar");
        assert_eq!(p, PaneId(7));
        assert_eq!(code, Some(3));
        let text = screen_tail(&pane.term, 24);
        assert!(text.contains("hola-vord"), "pantalla: {text}");
        assert!(wakes.load(Ordering::SeqCst) >= 1);

        // IPC: ping y reporte sobre pane inexistente.
        let mut s = UnixStream::connect(&sock).unwrap();
        s.write_all(b"{\"cmd\":\"ping\"}\n").unwrap();
        let mut buf = [0u8; 256];
        let n = s.read(&mut buf).unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains("\"ok\":true"));
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn immediate_exit_does_not_spin_and_disables_cwd() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-fast-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("f.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: Some("exit 7".into()),
            first_command: None,
            shell: Some("/bin/sh".into()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let pane = reactor.spawn(PaneId(11), &opts).unwrap();
        // Redimensionar un pane que está saliendo nunca debe abortar el proceso.
        reactor.resize(
            PaneId(11),
            WindowSize {
                num_lines: 30,
                num_cols: 90,
                cell_width: 8,
                cell_height: 16,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut exited = None;
        while Instant::now() < deadline && exited.is_none() {
            std::thread::sleep(Duration::from_millis(20));
            for ev in reactor.take().events {
                if let ReactorEvent::Exited { pane, code } = ev {
                    exited = Some((pane, code));
                }
            }
        }
        assert_eq!(exited, Some((PaneId(11), Some(7))));
        assert!(pane.cwd().is_none(), "cwd() debe devolver None tras salir");
        let wakeups_before = reactor
            .stats()
            .into_iter()
            .find(|(k, _)| *k == "reactor_poll_wakeups")
            .unwrap()
            .1;
        std::thread::sleep(Duration::from_millis(120));
        let wakeups_after = reactor
            .stats()
            .into_iter()
            .find(|(k, _)| *k == "reactor_poll_wakeups")
            .unwrap()
            .1;
        assert!(
            wakeups_after - wakeups_before < 5,
            "bucle activo detectado: wakeups pasaron de {wakeups_before} a {wakeups_after}"
        );
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_half_close_receives_ui_reply() {
        use std::net::Shutdown;
        let dir = std::env::temp_dir().join(format!("hw-reactor-hc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("hc.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let mut s = UnixStream::connect(&sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(b"{\"cmd\":\"list_panes\"}\n").unwrap();
        s.shutdown(Shutdown::Write).unwrap();

        // Simular la UI respondiendo tras recibir ReactorEvent::Ipc.
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut replied = false;
        while Instant::now() < deadline && !replied {
            std::thread::sleep(Duration::from_millis(10));
            for ev in reactor.take().events {
                if let ReactorEvent::Ipc { client, .. } = ev {
                    reactor.ipc_reply(client, Response::Panes { panes: Vec::new() });
                    replied = true;
                }
            }
        }
        assert!(replied, "el reactor debía reenviar la petición IPC a la UI");
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(
            resp.contains("\"panes\":[]"),
            "respuesta inesperada tras half-close: {resp:?}"
        );
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_client_gone_se_emite_una_vez_con_peticion_pendiente() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("gone.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let mut s = UnixStream::connect(&sock).unwrap();
        s.write_all(b"{\"cmd\":\"list_panes\"}\n").unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut client_id = None;
        while Instant::now() < deadline && client_id.is_none() {
            std::thread::sleep(Duration::from_millis(10));
            for ev in reactor.take().events {
                if let ReactorEvent::Ipc { client, .. } = ev {
                    client_id = Some(client);
                }
            }
        }
        let client_id = client_id.expect("el reactor debía reenviar la petición IPC");
        drop(s);

        let mut gone = 0;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && gone == 0 {
            std::thread::sleep(Duration::from_millis(10));
            for ev in reactor.take().events {
                if let ReactorEvent::ClientGone { client } = ev
                    && client == client_id
                {
                    gone += 1;
                }
            }
        }
        assert_eq!(gone, 1);

        reactor.ipc_reply(client_id, Response::Panes { panes: Vec::new() });
        std::thread::sleep(Duration::from_millis(100));
        for ev in reactor.take().events {
            if let ReactorEvent::ClientGone { client } = ev
                && client == client_id
            {
                gone += 1;
            }
        }
        assert_eq!(gone, 1);

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_client_gone_no_se_emite_si_ya_se_respondio() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-replied-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("replied.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let mut s = UnixStream::connect(&sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(b"{\"cmd\":\"list_panes\"}\n").unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut client_id = None;
        while Instant::now() < deadline && client_id.is_none() {
            std::thread::sleep(Duration::from_millis(10));
            for ev in reactor.take().events {
                if let ReactorEvent::Ipc { client, .. } = ev {
                    reactor.ipc_reply(client, Response::Panes { panes: Vec::new() });
                    client_id = Some(client);
                }
            }
        }
        let client_id = client_id.expect("el reactor debía reenviar la petición IPC");

        let mut buf = [0u8; 256];
        let n = s.read(&mut buf).unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains("\"panes\":[]"));
        drop(s);

        std::thread::sleep(Duration::from_millis(100));
        let saw_gone = reactor
            .take()
            .events
            .into_iter()
            .any(|ev| matches!(ev, ReactorEvent::ClientGone { client } if client == client_id));
        assert!(!saw_gone);

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_half_close_emite_client_gone_y_recibe_respuesta() {
        use std::net::Shutdown;
        let dir = std::env::temp_dir().join(format!("hw-reactor-hc-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("hc-gone.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let mut s = UnixStream::connect(&sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(b"{\"cmd\":\"list_panes\"}\n").unwrap();
        s.shutdown(Shutdown::Write).unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut client_id = None;
        let mut gone = 0;
        while Instant::now() < deadline && (client_id.is_none() || gone == 0) {
            std::thread::sleep(Duration::from_millis(10));
            for ev in reactor.take().events {
                match ev {
                    ReactorEvent::Ipc { client, .. } => client_id = Some(client),
                    ReactorEvent::ClientGone { client } if Some(client) == client_id => gone += 1,
                    _ => {}
                }
            }
        }
        let client_id = client_id.expect("el reactor debía reenviar la petición IPC");
        assert_eq!(gone, 1);

        reactor.ipc_reply(client_id, Response::Panes { panes: Vec::new() });
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("\"panes\":[]"));

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_backpressure_bounds_requests_in_flight() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-bp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("bp.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        const N: usize = MAX_IN_FLIGHT * 10;
        let s = UnixStream::connect(&sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        // El reactor deja de leer al llegar al tope: escribir desde otro hilo
        // para que un `write_all` bloqueado no frene el test.
        let mut w = s.try_clone().unwrap();
        let writer = std::thread::spawn(move || {
            w.write_all(&b"{\"cmd\":\"list_panes\"}\n".repeat(N))
                .unwrap()
        });
        let take_ipc = |pending: &mut Vec<u64>| {
            for ev in reactor.take().events {
                if let ReactorEvent::Ipc { client, .. } = ev {
                    pending.push(client);
                }
            }
        };

        // Sin respuestas de la "UI", nunca hay más de MAX_IN_FLIGHT en vuelo.
        let mut pending = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && pending.len() < MAX_IN_FLIGHT {
            std::thread::sleep(Duration::from_millis(10));
            take_ipc(&mut pending);
        }
        std::thread::sleep(Duration::from_millis(200));
        take_ipc(&mut pending);
        assert_eq!(pending.len(), MAX_IN_FLIGHT, "peticiones en vuelo");

        // El cliente frenado no frena al reactor: otro cliente recibe su ping.
        let mut p = UnixStream::connect(&sock).unwrap();
        p.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        p.write_all(b"{\"cmd\":\"ping\"}\n").unwrap();
        let mut buf = [0u8; 64];
        let n = p.read(&mut buf).unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains("\"ok\":true"));

        // Al responder avanzan las siguientes; cada respuesta lleva su número
        // de orden para comprobar que el cliente las recibe en orden.
        let reader = std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(s);
            let mut seen = Vec::new();
            let mut line = String::new();
            while seen.len() < N {
                line.clear();
                if std::io::BufRead::read_line(&mut r, &mut line).unwrap_or(0) == 0 {
                    break;
                }
                let resp: Response = serde_json::from_str(line.trim()).unwrap();
                if let Response::Pane { pane, .. } = resp {
                    seen.push(pane);
                }
            }
            seen
        });
        let mut answered = 0u64;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && (answered as usize) < N {
            for client in pending.drain(..) {
                reactor.ipc_reply(
                    client,
                    Response::Pane {
                        ok: true,
                        pane: answered,
                    },
                );
                answered += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
            take_ipc(&mut pending);
            assert!(
                pending.len() <= MAX_IN_FLIGHT,
                "en vuelo: {}",
                pending.len()
            );
        }
        writer.join().unwrap();
        let seen = reader.join().unwrap();
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen, (0..N as u64).collect::<Vec<_>>());
    }

    #[test]
    fn ipc_pipelined_client_reading_after_write_gets_all() {
        // Patrón de E6.4b: escribe todas las peticiones y recién después lee.
        // La contrapresión no debe dejarlo esperando para siempre.
        let dir = std::env::temp_dir().join(format!("hw-reactor-pl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("pl.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        const N: usize = 2000;
        let entry = hw_core::ipc::PaneEntry {
            pane: 1,
            workspace: "proyecto".into(),
            task: None,
            tab: 1,
            cwd: "/Users/usuario/Proyectos/proyecto/crates/modulo".into(),
            title: "zsh — ~/Proyectos/proyecto".into(),
            tab_label: Some("proyecto · zsh".into()),
            agent: None,
            focused: true,
            visible: true,
            spawned: true,
            content: Some([0.0, 0.0, 800.0, 600.0]),
        };
        let s = UnixStream::connect(&sock).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut w = s.try_clone().unwrap();
        let writer =
            std::thread::spawn(move || w.write_all(&b"{\"cmd\":\"list_panes\"}\n".repeat(N)));
        let mut answered = 0;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && answered < N {
            std::thread::sleep(Duration::from_millis(2));
            for ev in reactor.take().events {
                if let ReactorEvent::Ipc { client, .. } = ev {
                    reactor.ipc_reply(
                        client,
                        Response::Panes {
                            panes: vec![entry.clone()],
                        },
                    );
                    answered += 1;
                }
            }
        }
        let wrote = writer.join().unwrap();
        let mut r = std::io::BufReader::new(s);
        let mut lines = 0;
        let mut line = String::new();
        while lines < N {
            line.clear();
            if std::io::BufRead::read_line(&mut r, &mut line).unwrap_or(0) == 0 {
                break;
            }
            assert!(line.contains("\"panes\""), "respuesta: {line:?}");
            lines += 1;
        }
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(wrote.is_ok(), "el write del cliente quedó bloqueado");
        assert_eq!((answered, lines), (N, N));
    }

    #[test]
    fn foreground_process_detection() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-fg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("fg.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: None,
            first_command: None,
            shell: Some("/bin/sh".into()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let pane = reactor.spawn(PaneId(15), &opts).unwrap();
        // Esperar a que el shell esté listo en primer plano.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && pane.foreground_pgid() != Some(pane.pid) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !pane.has_foreground_process(),
            "shell en reposo no debe reportar proceso en primer plano"
        );

        // Lanzar un comando en primer plano (`sleep 30`).
        reactor.write(PaneId(15), b"sleep 30\n".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !pane.has_foreground_process() {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            pane.has_foreground_process(),
            "sleep en primer plano debía detectarse"
        );

        // Interrumpir `sleep` con Ctrl+C: el shell vuelve a estar en reposo.
        reactor.write(PaneId(15), b"\x03".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && pane.has_foreground_process() {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            !pane.has_foreground_process(),
            "tras Ctrl+C el shell debía volver a reposo"
        );

        // `exec sleep 30` reemplaza al shell (mismo PID, distinto ejecutable).
        reactor.write(PaneId(15), b"exec sleep 30\n".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !pane.has_foreground_process() {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            pane.has_foreground_process(),
            "exec sleep debía detectarse aunque conserve el PID del shell"
        );

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_session_y_clear_emiten_agent_session() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-sess-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("s.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        // Script silencioso como "shell": no lee perfiles ni imprime prompt,
        // así no produce salida ni dispara `check_agent` durante el test.
        let silent = dir.join("silent.sh");
        std::fs::write(&silent, "#!/bin/sh\nexec sleep 30\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&silent, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: None,
            first_command: None,
            shell: Some(silent.display().to_string()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let _pane = reactor.spawn(PaneId(21), &opts).unwrap();

        let send_ipc = |req: &Request| {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut line = serde_json::to_vec(req).unwrap();
            line.push(b'\n');
            s.write_all(&line).unwrap();
            let mut resp = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(s), &mut resp).unwrap();
            assert!(resp.contains("\"ok\":true"), "respuesta: {resp:?}");
        };

        // Esperar a que el pane quede adjunto al reactor.
        let id1 = "550e8400-e29b-41d4-a716-446655440000";
        let id2 = "660e8400-e29b-41d4-a716-446655440000";
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let req = Request::Report {
                pane: 21,
                state: AgentState::Working,
                agent: Some("claude".into()),
                summary: None,
                session: Some(id1.into()),
                cwd: Some("/tmp/proy".into()),
            };
            let mut line = serde_json::to_vec(&req).unwrap();
            line.push(b'\n');
            s.write_all(&line).unwrap();
            let mut resp = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(s), &mut resp).unwrap();
            if resp.contains("\"ok\":true") {
                break;
            }
            assert!(Instant::now() < deadline, "el pane no se adjuntó a tiempo");
            std::thread::sleep(Duration::from_millis(10));
        }

        // Repetir el mismo id no debe emitir otro AgentSession.
        send_ipc(&Request::Report {
            pane: 21,
            state: AgentState::Idle,
            agent: Some("claude".into()),
            summary: None,
            session: Some(id1.into()),
            cwd: Some("/tmp/proy".into()),
        });
        // Cambiar de id sí emite otro AgentSession.
        send_ipc(&Request::Report {
            pane: 21,
            state: AgentState::Working,
            agent: Some("claude".into()),
            summary: None,
            session: Some(id2.into()),
            cwd: Some("/tmp/otro".into()),
        });
        // Clear emite session: None una sola vez.
        send_ipc(&Request::Clear { pane: 21 });
        send_ipc(&Request::Clear { pane: 21 });

        let sessions: Vec<Option<AgentSession>> = reactor
            .take()
            .events
            .into_iter()
            .filter_map(|ev| match ev {
                ReactorEvent::AgentSession {
                    pane: PaneId(21),
                    session,
                } => Some(session),
                _ => None,
            })
            .collect();
        assert_eq!(
            sessions,
            vec![
                Some(AgentSession {
                    kind: "claude".into(),
                    id: id1.into(),
                    cwd: Some(PathBuf::from("/tmp/proy")),
                }),
                Some(AgentSession {
                    kind: "claude".into(),
                    id: id2.into(),
                    cwd: Some(PathBuf::from("/tmp/otro")),
                }),
                None,
            ]
        );

        let bytes_read = reactor
            .stats()
            .into_iter()
            .find(|(k, _)| *k == "reactor_bytes_read")
            .unwrap()
            .1;
        assert_eq!(bytes_read, 0, "el pane silencioso no debe producir salida");

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uid_matches_checks_exact_owner() {
        assert!(uid_matches(501, 501));
        assert!(!uid_matches(502, 501));
        assert!(!uid_matches(0, 501));
    }

    #[test]
    fn can_accept_client_enforces_limit() {
        assert!(can_accept_client(0, MAX_CLIENTS));
        assert!(can_accept_client(MAX_CLIENTS - 1, MAX_CLIENTS));
        assert!(!can_accept_client(MAX_CLIENTS, MAX_CLIENTS));
        assert!(!can_accept_client(MAX_CLIENTS + 5, MAX_CLIENTS));
    }

    #[test]
    fn warn_throttle_rate_limits_and_counts_suppressed() {
        let interval = Duration::from_secs(10);
        let mut throttle = WarnThrottle::new(interval);
        let t0 = Instant::now();
        assert_eq!(throttle.record(t0), Some(0));
        assert_eq!(throttle.record(t0 + Duration::from_secs(1)), None);
        assert_eq!(throttle.record(t0 + Duration::from_secs(9)), None);
        assert_eq!(throttle.record(t0 + Duration::from_secs(10)), Some(2));
        assert_eq!(throttle.record(t0 + Duration::from_secs(20)), Some(0));
    }

    #[test]
    fn dir_owner_ok_checks_owner_and_root_sticky() {
        assert!(dir_owner_ok(501, 0o700, 501));
        assert!(dir_owner_ok(501, 0o755, 501));
        assert!(dir_owner_ok(0, 0o1777, 501));
        assert!(!dir_owner_ok(0, 0o777, 501));
        assert!(!dir_owner_ok(0, 0o755, 501));
        assert!(!dir_owner_ok(502, 0o1777, 501));
    }

    #[test]
    fn ensure_socket_dir_creates_0700_and_checks_owner() {
        let base = std::env::temp_dir().join(format!("hw-sockdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let my_uid = current_uid();

        let created = base.join("nuevo");
        ensure_socket_dir(&created, my_uid).unwrap();
        let created_mode = std::fs::metadata(&created).unwrap().permissions().mode() & 0o777;
        assert_eq!(created_mode, 0o700);

        let existing = base.join("existente");
        std::fs::create_dir_all(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_socket_dir(&existing, my_uid).unwrap();
        let existing_mode = std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777;
        assert_eq!(existing_mode, 0o755);

        let err = ensure_socket_dir(&existing, my_uid.wrapping_add(1)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ipc_socket_permissions_and_client_limit() {
        let base = std::env::temp_dir().join(format!("hw-reactor-h1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sock_dir = base.join("priv");
        let sock = sock_dir.join("h1.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();

        let dir_mode = std::fs::metadata(&sock_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let sock_mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(sock_mode, 0o600);

        let mut clients = Vec::with_capacity(MAX_CLIENTS);
        for _ in 0..MAX_CLIENTS {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            s.write_all(b"{\"cmd\":\"ping\"}\n").unwrap();
            let mut buf = [0u8; 64];
            let n = s.read(&mut buf).unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).contains("\"ok\":true"));
            clients.push(s);
        }

        let mut extra = UnixStream::connect(&sock).unwrap();
        extra
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let _ = extra.write_all(b"{\"cmd\":\"ping\"}\n");
        let mut buf = [0u8; 64];
        let rejected = match extra.read(&mut buf) {
            Ok(0) => true,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof
                ) =>
            {
                true
            }
            _ => false,
        };
        assert!(rejected);

        clients.pop();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reconnected = false;
        while Instant::now() < deadline && !reconnected {
            if let Ok(mut s) = UnixStream::connect(&sock) {
                s.set_read_timeout(Some(Duration::from_millis(200)))
                    .unwrap();
                if s.write_all(b"{\"cmd\":\"ping\"}\n").is_ok() {
                    let mut b = [0u8; 64];
                    if let Ok(n) = s.read(&mut b)
                        && String::from_utf8_lossy(&b[..n]).contains("\"ok\":true")
                    {
                        reconnected = true;
                    }
                }
            }
            if !reconnected {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(reconnected);

        drop(clients);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&base);
    }

    struct CmdResult {
        code: Option<i32>,
        stdout: String,
        stderr: String,
        truncated: bool,
        timed_out: bool,
        cancelled: bool,
    }

    fn start_test_reactor(tag: &str) -> (PathBuf, Reactor, Arc<AtomicUsize>) {
        let dir = std::env::temp_dir().join(format!("hw-reactor-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("t.sock");
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let reactor = Reactor::start(
            Box::new(move || {
                w.fetch_add(1, Ordering::SeqCst);
            }),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        (dir, reactor, wakes)
    }

    fn wait_command_done(reactor: &Reactor, target_id: u64, timeout: Duration) -> CmdResult {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            for ev in reactor.take().events {
                if let ReactorEvent::CommandDone {
                    id,
                    code,
                    stdout,
                    stderr,
                    truncated,
                    timed_out,
                    cancelled,
                } = ev
                    && id == target_id
                {
                    return CmdResult {
                        code,
                        stdout,
                        stderr,
                        truncated,
                        timed_out,
                        cancelled,
                    };
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout esperando CommandDone para id {target_id}");
    }

    #[test]
    fn bg_command_echo_stdout() {
        let (dir, reactor, wakes) = start_test_reactor("cmd-echo");
        reactor.run_command(
            1,
            CommandSpec {
                program: "/bin/echo".into(),
                args: vec!["hola".into()],
                cwd: None,
                env: Vec::new(),
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 1, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert_eq!(res.stdout, "hola\n");
        assert!(res.stderr.is_empty());
        assert!(!res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_stderr_and_exit_code() {
        let (dir, reactor, _) = start_test_reactor("cmd-stderr");
        reactor.run_command(
            2,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo err >&2; exit 3".into()],
                cwd: None,
                env: Vec::new(),
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 2, Duration::from_secs(5));
        assert_eq!(res.code, Some(3));
        assert!(res.stdout.is_empty());
        assert_eq!(res.stderr, "err\n");
        assert!(!res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_respects_cwd() {
        let (dir, reactor, _) = start_test_reactor("cmd-cwd");
        let workdir = dir.join("sub");
        std::fs::create_dir_all(&workdir).unwrap();
        let expected = std::fs::canonicalize(&workdir).unwrap();
        reactor.run_command(
            3,
            CommandSpec {
                program: "/bin/pwd".into(),
                args: Vec::new(),
                cwd: Some(workdir),
                env: Vec::new(),
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 3, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert_eq!(PathBuf::from(res.stdout.trim()), expected);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_passes_extra_env() {
        let (dir, reactor, _) = start_test_reactor("cmd-env");
        reactor.run_command(
            4,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "printf '%s' \"$HW_TEST_EXTRA_VAR\"".into()],
                cwd: None,
                env: vec![("HW_TEST_EXTRA_VAR".into(), "valor-ok".into())],
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 4, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert_eq!(res.stdout, "valor-ok");
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_truncates_large_output() {
        let (dir, reactor, _) = start_test_reactor("cmd-trunc");
        reactor.run_command(
            5,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "dd if=/dev/zero bs=65536 count=20 2>/dev/null".into(),
                ],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(5)),
            },
        );
        let res = wait_command_done(&reactor, 5, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert!(res.truncated);
        assert_eq!(res.stdout.len(), MAX_COMMAND_OUTPUT);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_timeout_kills_process_group() {
        let (dir, reactor, _) = start_test_reactor("cmd-timeout");
        let start = Instant::now();
        reactor.run_command(
            6,
            CommandSpec {
                program: "/bin/sleep".into(),
                args: vec!["5".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_millis(150)),
            },
        );
        let res = wait_command_done(&reactor, 6, Duration::from_secs(3));
        let elapsed = start.elapsed();
        assert!(res.timed_out);
        assert!(!res.cancelled);
        assert_eq!(res.code, None);
        assert!(elapsed < Duration::from_secs(2), "tardó {elapsed:?}");
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_cancel_kills_process_group_and_ignores_unknown() {
        let (dir, reactor, _) = start_test_reactor("cmd-cancel");
        reactor.cancel_command(999_999);
        let start = Instant::now();
        reactor.run_command(
            7,
            CommandSpec {
                program: "/bin/sleep".into(),
                args: vec!["5".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(10)),
            },
        );
        std::thread::sleep(Duration::from_millis(100));
        reactor.cancel_command(7);
        let res = wait_command_done(&reactor, 7, Duration::from_secs(3));
        let elapsed = start.elapsed();
        assert!(res.cancelled);
        assert!(!res.timed_out);
        assert_eq!(res.code, None);
        assert!(elapsed < Duration::from_secs(2), "tardó {elapsed:?}");
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_nonexistent_program_emits_error() {
        let (dir, reactor, _) = start_test_reactor("cmd-missing");
        reactor.run_command(
            8,
            CommandSpec {
                program: "/nonexistent/hw-programa-inexistente".into(),
                args: Vec::new(),
                cwd: None,
                env: Vec::new(),
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 8, Duration::from_secs(5));
        assert_eq!(res.code, None);
        assert!(res.stdout.is_empty());
        assert!(!res.stderr.is_empty());
        assert!(!res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_reaps_child_without_zombies() {
        let (dir, reactor, _) = start_test_reactor("cmd-reap");
        reactor.run_command(
            9,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo $$".into()],
                cwd: None,
                env: Vec::new(),
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 9, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        let pid: i32 = res.stdout.trim().parse().unwrap();
        let mut status: libc::c_int = 0;
        let rc = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        assert_eq!(rc, -1);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_timeout_kills_grandchild_and_leaves_no_idle_timer() {
        let (dir, reactor, _) = start_test_reactor("cmd-pgrp");
        let pid_file = dir.join("grandchild.pid");
        let script = format!("sleep 30 & echo $! > '{}' ; wait", pid_file.display());
        reactor.run_command(
            10,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_millis(200)),
            },
        );
        let res = wait_command_done(&reactor, 10, Duration::from_secs(3));
        assert!(res.timed_out);
        assert_eq!(res.code, None);
        if let Ok(raw) = std::fs::read_to_string(&pid_file)
            && let Ok(gpid) = raw.trim().parse::<i32>()
        {
            assert_ne!(unsafe { libc::kill(gpid, 0) }, 0);
        }

        let wakeups_before = reactor
            .stats()
            .into_iter()
            .find(|(k, _)| *k == "reactor_poll_wakeups")
            .unwrap()
            .1;
        std::thread::sleep(Duration::from_millis(120));
        let wakeups_after = reactor
            .stats()
            .into_iter()
            .find(|(k, _)| *k == "reactor_poll_wakeups")
            .unwrap()
            .1;
        assert!(
            wakeups_after - wakeups_before < 5,
            "wakeups inesperados en reposo: {wakeups_before} -> {wakeups_after}"
        );
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_tail_keeps_end_of_large_output() {
        let (dir, reactor, _) = start_test_reactor("cmd-tail-large");
        reactor.run_command_tail(
            11,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "printf 'INICIO\\n'; dd if=/dev/zero bs=65536 count=36 2>/dev/null; printf 'FINAL\\n'".into(),
                ],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(5)),
            },
        );
        let res = wait_command_done(&reactor, 11, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert!(res.truncated);
        assert_eq!(res.stdout.len(), MAX_COMMAND_OUTPUT);
        assert!(res.stdout.ends_with("FINAL\n"));
        assert!(!res.stdout.contains("INICIO"));
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_tail_finishes_with_background_descendant_holding_pipes() {
        let (dir, reactor, _) = start_test_reactor("cmd-tail-bg");
        let pid_file = dir.join("sleep.pid");
        let script = format!("sleep 30 & echo $! > '{}'; echo listo", pid_file.display());
        let start = Instant::now();
        reactor.run_command_tail(
            12,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(15)),
            },
        );
        let res = wait_command_done(&reactor, 12, Duration::from_secs(5));
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_secs(5), "tardó {elapsed:?}");
        assert_eq!(res.code, Some(0));
        assert_eq!(res.stdout, "listo\n");
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        let gpid: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && unsafe { libc::kill(gpid, 0) } == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(unsafe { libc::kill(gpid, 0) }, 0);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_tail_preserves_nonzero_exit_code() {
        let (dir, reactor, _) = start_test_reactor("cmd-tail-nonzero");
        reactor.run_command_tail(
            13,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo fallo >&2; exit 42".into()],
                cwd: None,
                env: Vec::new(),
                timeout: None,
            },
        );
        let res = wait_command_done(&reactor, 13, Duration::from_secs(5));
        assert_eq!(res.code, Some(42));
        assert_eq!(res.stderr, "fallo\n");
        assert!(!res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_tail_timeout_marks_timed_out() {
        let (dir, reactor, _) = start_test_reactor("cmd-tail-timeout");
        let start = Instant::now();
        reactor.run_command_tail(
            14,
            CommandSpec {
                program: "/bin/sleep".into(),
                args: vec!["5".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_millis(150)),
            },
        );
        let res = wait_command_done(&reactor, 14, Duration::from_secs(3));
        let elapsed = start.elapsed();
        assert!(res.timed_out);
        assert!(!res.cancelled);
        assert_eq!(res.code, None);
        assert!(elapsed < Duration::from_secs(2), "tardó {elapsed:?}");
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_keeps_start_of_large_output() {
        let (dir, reactor, _) = start_test_reactor("cmd-head-large");
        reactor.run_command(
            15,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "printf 'INICIO\\n'; dd if=/dev/zero bs=65536 count=36 2>/dev/null; printf 'FINAL\\n'".into(),
                ],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(5)),
            },
        );
        let res = wait_command_done(&reactor, 15, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert!(res.truncated);
        assert_eq!(res.stdout.len(), MAX_COMMAND_OUTPUT);
        assert!(res.stdout.starts_with("INICIO\n"));
        assert!(!res.stdout.contains("FINAL"));
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_with_limit_keeps_output_within_custom_limit() {
        let (dir, reactor, _) = start_test_reactor("cmd-limit-full");
        let output_bytes = 3 * 1024 * 1024;
        let limit = 4 * 1024 * 1024;
        reactor.run_command_with_limit(
            18,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "dd if=/dev/zero bs=65536 count=48 2>/dev/null".into(),
                ],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(5)),
            },
            limit,
        );
        let res = wait_command_done(&reactor, 18, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert!(!res.truncated);
        assert_eq!(res.stdout.len(), output_bytes);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_with_limit_truncates_at_custom_limit() {
        let (dir, reactor, _) = start_test_reactor("cmd-limit-trunc");
        let limit = 2 * 1024 * 1024;
        reactor.run_command_with_limit(
            19,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "dd if=/dev/zero bs=65536 count=48 2>/dev/null".into(),
                ],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(5)),
            },
            limit,
        );
        let res = wait_command_done(&reactor, 19, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert!(res.truncated);
        assert_eq!(res.stdout.len(), limit);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn process_gone(pid: i32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        unsafe { libc::kill(pid, libc::SIGKILL) };
        false
    }

    #[test]
    fn run_command_until_corta_el_proceso_al_llegar_al_tope() {
        let (dir, reactor, _) = start_test_reactor("cmd-until-corta");
        reactor.run_command_until(
            40,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo $$; exec yes".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(20)),
            },
            64 * 1024,
        );
        let res = wait_command_done(&reactor, 40, Duration::from_secs(5));
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(res.code, None);
        assert!(res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        assert_eq!(res.stdout.len(), 64 * 1024);
        let pid: i32 = res.stdout.lines().next().unwrap().parse().unwrap();
        assert!(process_gone(pid));
    }

    #[test]
    fn run_command_until_mata_tambien_a_los_hijos() {
        let (dir, reactor, _) = start_test_reactor("cmd-until-hijos");
        reactor.run_command_until(
            41,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "(sleep 0.2; exec yes) & echo $!; wait".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(20)),
            },
            64 * 1024,
        );
        let res = wait_command_done(&reactor, 41, Duration::from_secs(5));
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(res.code, None);
        assert!(res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        assert_eq!(res.stdout.len(), 64 * 1024);
        let pid: i32 = res.stdout.lines().next().unwrap().parse().unwrap();
        assert!(process_gone(pid));
    }

    #[test]
    fn run_command_until_ignora_una_cancelacion_despues_del_corte() {
        let (dir, reactor, _) = start_test_reactor("cmd-until-cancela");
        let main_file = dir.join("principal.pid");
        let holder_file = dir.join("retiene.pid");
        let script = format!(
            "echo $$ > '{}'; (set -m; sleep 1 & echo $! > '{}'); exec yes",
            main_file.display(),
            holder_file.display()
        );
        reactor.run_command_until(
            43,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(20)),
            },
            64 * 1024,
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        let main_pid: i32 = loop {
            if let Ok(raw) = std::fs::read_to_string(&main_file)
                && let Ok(pid) = raw.trim().parse()
            {
                break pid;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(process_gone(main_pid));
        assert!(reactor.take().events.is_empty());
        reactor.cancel_command(43);
        let res = wait_command_done(&reactor, 43, Duration::from_secs(5));
        let holder_pid: i32 = std::fs::read_to_string(&holder_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(res.code, None);
        assert!(res.truncated);
        assert!(!res.cancelled);
        assert!(!res.timed_out);
        assert_eq!(res.stdout.len(), 64 * 1024);
        assert!(process_gone(holder_pid));
    }

    #[test]
    fn run_command_until_termina_normal_por_debajo_del_tope() {
        let (dir, reactor, _) = start_test_reactor("cmd-until-normal");
        reactor.run_command_until(
            42,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo hola; exit 3".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(20)),
            },
            64 * 1024,
        );
        let res = wait_command_done(&reactor, 42, Duration::from_secs(5));
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(res.code, Some(3));
        assert_eq!(res.stdout, "hola\n");
        assert!(!res.truncated);
        assert!(!res.timed_out);
        assert!(!res.cancelled);
    }

    #[test]
    fn bg_command_invalid_utf8_uses_replacement_char() {
        let (dir, reactor, _) = start_test_reactor("cmd-invalid-utf8");
        reactor.run_command_with_limit(
            20,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "printf 'hola\\377mundo'".into()],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(5)),
            },
            4 * 1024 * 1024,
        );
        let res = wait_command_done(&reactor, 20, Duration::from_secs(5));
        assert_eq!(res.code, Some(0));
        assert!(!res.truncated);
        assert_eq!(res.stdout, "hola\u{FFFD}mundo");
        assert!(!res.timed_out);
        assert!(!res.cancelled);
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bg_command_timeout_kills_grandchild_in_other_pgrp() {
        let (dir, reactor, _) = start_test_reactor("cmd-tree-timeout");
        let pid_file = dir.join("grandchild.pid");
        let script = format!(
            "set -m; sleep 30 & echo $! > '{}'; wait",
            pid_file.display()
        );
        reactor.run_command(
            16,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_millis(400)),
            },
        );
        let res = wait_command_done(&reactor, 16, Duration::from_secs(3));
        assert!(res.timed_out);
        assert!(!res.cancelled);
        assert_eq!(res.code, None);
        let gpid: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && unsafe { libc::kill(gpid, 0) } == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        let still_alive = unsafe { libc::kill(gpid, 0) } == 0;
        if still_alive {
            unsafe {
                libc::kill(gpid, libc::SIGKILL);
            }
        }
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!still_alive);
    }

    #[test]
    fn bg_command_cancel_kills_grandchild_in_other_pgrp() {
        let (dir, reactor, _) = start_test_reactor("cmd-tree-cancel");
        let pid_file = dir.join("grandchild.pid");
        let script = format!(
            "set -m; sleep 30 & echo $! > '{}'; wait",
            pid_file.display()
        );
        reactor.run_command(
            17,
            CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script],
                cwd: None,
                env: Vec::new(),
                timeout: Some(Duration::from_secs(10)),
            },
        );
        let wait_deadline = Instant::now() + Duration::from_secs(2);
        let gpid = loop {
            if let Ok(raw) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = raw.trim().parse::<i32>()
            {
                break pid;
            }
            assert!(Instant::now() < wait_deadline);
            std::thread::sleep(Duration::from_millis(20));
        };
        reactor.cancel_command(17);
        let res = wait_command_done(&reactor, 17, Duration::from_secs(3));
        assert!(res.cancelled);
        assert!(!res.timed_out);
        assert_eq!(res.code, None);
        let kill_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < kill_deadline && unsafe { libc::kill(gpid, 0) } == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        let still_alive = unsafe { libc::kill(gpid, 0) } == 0;
        if still_alive {
            unsafe {
                libc::kill(gpid, libc::SIGKILL);
            }
        }
        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!still_alive);
    }

    #[test]
    fn app_env_names_filters_only_app_prefixes() {
        let input = [
            "HEAVYWEIGHT_SOCKET",
            "VORD_PANE_ID",
            "PATH",
            "HOME",
            "MI_HEAVYWEIGHT_X",
        ]
        .into_iter()
        .map(OsString::from);
        let selected = app_env_names(input);
        assert_eq!(
            selected,
            vec![
                OsString::from("HEAVYWEIGHT_SOCKET"),
                OsString::from("VORD_PANE_ID"),
            ]
        );
    }

    #[test]
    fn report_working_pasa_a_blocked_con_cuadro_de_permiso_y_vuelve_al_limpiar() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-prompt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("p.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let script = dir.join("agy");
        std::fs::write(
            &script,
            "#!/bin/sh\necho listo\nread _\nprintf 'Requesting permission for:\\n   hw task list --json; touch marca-cadena\\n\\nRun this command?\\n> 1. Yes, run command\\n  4. No, cancel\\n'\nread _\nprintf '\\033[2J\\033[Htrabajando\\n'\nread _\nprintf 'sigue\\n'\nread _\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: None,
            first_command: None,
            shell: Some("/bin/sh".into()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let pane = reactor.spawn(PaneId(31), &opts).unwrap();

        let send_ipc = |req: &Request| {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut line = serde_json::to_vec(req).unwrap();
            line.push(b'\n');
            s.write_all(&line).unwrap();
            let mut resp = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(s), &mut resp).unwrap();
            assert!(resp.contains("\"ok\":true"), "respuesta: {resp:?}");
        };

        let wait_agent = |target: AgentState| -> AgentSnapshot {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                for ev in reactor.take().events {
                    if let ReactorEvent::Agent {
                        pane: PaneId(31),
                        agent: Some(snap),
                    } = ev
                        && snap.state == target
                    {
                        return snap;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("timeout esperando estado {target:?}");
        };

        reactor.write(PaneId(31), format!("'{}'\n", script.display()).into_bytes());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !screen_tail(&pane.term, 24).contains("listo") {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(screen_tail(&pane.term, 24).contains("listo"));

        send_ipc(&Request::Report {
            pane: 31,
            state: AgentState::Working,
            agent: Some("antigravity".into()),
            summary: Some("ejecutando".into()),
            session: None,
            cwd: None,
        });
        let working = wait_agent(AgentState::Working);
        assert!(working.reported);
        assert_eq!(working.summary.as_deref(), Some("ejecutando"));

        reactor.write(PaneId(31), b"\n".to_vec());
        let blocked = wait_agent(AgentState::Blocked);
        assert!(blocked.reported);
        assert_eq!(blocked.summary.as_deref(), Some("ejecutando"));

        reactor.write(PaneId(31), b"\n".to_vec());
        let resumed = wait_agent(AgentState::Working);
        assert!(resumed.reported);
        assert_eq!(resumed.summary.as_deref(), Some("ejecutando"));

        send_ipc(&Request::Report {
            pane: 31,
            state: AgentState::Blocked,
            agent: Some("antigravity".into()),
            summary: Some("bloqueado por hook".into()),
            session: None,
            cwd: None,
        });
        let hook_blocked = wait_agent(AgentState::Blocked);
        assert_eq!(hook_blocked.summary.as_deref(), Some("bloqueado por hook"));

        reactor.write(PaneId(31), b"\n".to_vec());
        std::thread::sleep(AGENT_CHECK_DELAY + Duration::from_millis(200));
        let changed_to_working = reactor.take().events.into_iter().any(|ev| {
            matches!(
                ev,
                ReactorEvent::Agent {
                    pane: PaneId(31),
                    agent: Some(AgentSnapshot {
                        state: AgentState::Working,
                        ..
                    }),
                }
            )
        });
        assert!(!changed_to_working);

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn screen_tail_cuenta_desde_la_ultima_linea_con_texto() {
        let listener = Listener {
            pane: PaneId(40),
            queue: Arc::new(Mutex::new(Vec::new())),
        };
        let dims = TermSize::new(80, 60);
        let term = Arc::new(FairMutex::new(Term::new(
            TermConfig::default(),
            &dims,
            listener,
        )));

        assert_eq!(screen_tail(&term, 30), "");

        let mut parser: Processor = Processor::new();
        {
            let mut guard = term.lock();
            parser.advance(
                &mut *guard,
                b"linea-1\r\nlinea-2\r\nlinea-3\r\nlinea-4\r\nlinea-5",
            );
        }
        assert_eq!(
            screen_tail(&term, 30),
            "linea-1\nlinea-2\nlinea-3\nlinea-4\nlinea-5\n"
        );
        assert_eq!(screen_tail(&term, 2), "linea-4\nlinea-5\n");
    }

    #[test]
    fn report_working_pasa_a_idle_al_interrumpir_y_vuelve_con_nuevo_report() {
        let dir = std::env::temp_dir().join(format!("hw-reactor-intr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("i.sock");
        let reactor = Reactor::start(
            Box::new(|| {}),
            Registry::bundled(),
            Palette::from_theme(&hw_core::theme::Theme::one_dark()),
            &sock,
        )
        .unwrap();
        let script = dir.join("agy");
        std::fs::write(
            &script,
            "#!/bin/sh\necho listo\nread _\nprintf '  > Ejecuta el comando\\n\\n  ● Ran (hw task list)\\n\\n    ⎿  Interrupted · What should Antigravity CLI do instead?\\n  ──────────────────────────────\\n  >\\n  ──────────────────────────────\\n'\nread _\nprintf '\\033[2J\\033[H    ⎿  Interrupted · What should Antigravity CLI do instead?\\n  ──────────────\\n  > otra pregunta\\n\\n    Respuesta del agente\\n'\nread _\nprintf 'mas salida\\n'\nread _\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let opts = SpawnOptions {
            cwd: dir.clone(),
            command: None,
            first_command: None,
            shell: Some("/bin/sh".into()),
            scrollback: 100,
            size: size(),
            socket: sock.clone(),
        };
        let pane = reactor.spawn(PaneId(32), &opts).unwrap();

        let send_ipc = |req: &Request| {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut line = serde_json::to_vec(req).unwrap();
            line.push(b'\n');
            s.write_all(&line).unwrap();
            let mut resp = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(s), &mut resp).unwrap();
            assert!(resp.contains("\"ok\":true"), "respuesta: {resp:?}");
        };

        let wait_agent = |target: AgentState| -> AgentSnapshot {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                for ev in reactor.take().events {
                    if let ReactorEvent::Agent {
                        pane: PaneId(32),
                        agent: Some(snap),
                    } = ev
                        && snap.state == target
                    {
                        return snap;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("timeout esperando estado {target:?}");
        };

        reactor.write(PaneId(32), format!("'{}'\n", script.display()).into_bytes());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !screen_tail(&pane.term, 24).contains("listo") {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(screen_tail(&pane.term, 24).contains("listo"));

        send_ipc(&Request::Report {
            pane: 32,
            state: AgentState::Working,
            agent: Some("antigravity".into()),
            summary: Some("en curso".into()),
            session: None,
            cwd: None,
        });
        let working = wait_agent(AgentState::Working);
        assert!(working.reported);

        reactor.write(PaneId(32), b"\n".to_vec());
        let idle = wait_agent(AgentState::Idle);
        assert!(idle.reported);
        assert_eq!(idle.summary.as_deref(), Some("en curso"));

        reactor.write(PaneId(32), b"\n".to_vec());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !screen_tail(&pane.term, 24).contains("Respuesta del agente")
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(screen_tail(&pane.term, 24).contains("Respuesta del agente"));

        send_ipc(&Request::Report {
            pane: 32,
            state: AgentState::Working,
            agent: Some("antigravity".into()),
            summary: Some("nuevo turno".into()),
            session: None,
            cwd: None,
        });
        let working_again = wait_agent(AgentState::Working);
        assert!(working_again.reported);
        assert_eq!(working_again.summary.as_deref(), Some("nuevo turno"));

        reactor.write(PaneId(32), b"\n".to_vec());
        std::thread::sleep(AGENT_CHECK_DELAY + Duration::from_millis(200));
        let reverted_to_idle = reactor.take().events.into_iter().any(|ev| {
            matches!(
                ev,
                ReactorEvent::Agent {
                    pane: PaneId(32),
                    agent: Some(AgentSnapshot {
                        state: AgentState::Idle,
                        ..
                    }),
                }
            )
        });
        assert!(!reverted_to_idle);

        reactor.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
