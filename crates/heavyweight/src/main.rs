//! Binario de Heavyweight: sin argumentos abre la app; con subcomandos actúa como
//! CLI del socket IPC (lo usan los hooks de los agentes).

mod task_cli;
mod task_delegate;
mod update;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::config::Config;
use hw_core::ipc::{Request, Response};
use hw_core::{AgentState, paths, persist};

const HELP: &str = "\
Heavyweight — terminal nativa para programar con agentes

USO:
  hw [CARPETA]                   Abre la app (y el proyecto CARPETA)
  hw open CARPETA                Abre CARPETA como proyecto en la instancia actual
  hw agents [--json]             Lista agentes y su estado
  hw panes [--json]              Lista panes (* enfocado, v visible, - sin lanzar)
  hw report --state S [--agent A] [--pane N] [--summary T]
                                    Reporta el estado de un agente (working|blocked|idle)
  hw clear [--pane N]            Vuelve a la detección por pantalla
  hw send --pane N TEXTO         Escribe TEXTO en un pane
  hw new-tab [--cwd DIR] [--command CMD]
  hw rename-tab [--pane N] [NOMBRE]
                                    Renombra el tab (sin NOMBRE vuelve al automático)
  hw focus --pane N
  hw task pr|done|new|list|show|wait
                                    Tareas para los agentes (ver hw task help)
  hw hook EVENTO [--agent A] [--json]
                                    Para hooks de agentes (lee JSON de stdin)
  hw integration install|uninstall claude|agy
  hw update [--check] [--json] [--notify]
                                    Comprueba si hay una versión nueva
  hw stats [--reset]             (diagnóstico) contadores en JSON; --reset pone
                                    en cero los máximos después de mostrarlos
  hw snapshot ARCHIVO.png        (depuración) PNG de la ventana
  hw key 'cmd+t cmd+d'           (automatización) teclas: atajos de la app o, con
                                    un campo de texto abierto, edición (enter, escape…)
  hw type TEXTO                  (pruebas) escribe TEXTO en el campo de texto
                                    abierto (renombre de un tab); sin campo, nada
  hw mouse X Y [--cmd]           (automatización) mueve el puntero (puntos);
                                    --cmd: como si se mantuviera ⌘
  hw --version | --help

Dentro de un pane, HEAVYWEIGHT_PANE_ID y HEAVYWEIGHT_SOCKET ya están definidos
(y, durante la 1.1, VORD_PANE_ID y VORD_SOCKET). `vord` sigue como alias de `hw`.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // macOS agrega -psn_* al abrir desde Finder en versiones antiguas.
    let args: Vec<String> = args
        .into_iter()
        .filter(|a| !a.starts_with("-psn_"))
        .collect();
    let code = match args.first().map(String::as_str) {
        None => run_app(None),
        Some("-h" | "--help" | "help") => {
            println!("{HELP}");
            0
        }
        Some("-V" | "--version") => {
            println!("heavyweight {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some("panes") if args.iter().any(|a| a == "--json") => cli_json(Request::ListPanes),
        Some("agents") if args.iter().any(|a| a == "--json") => cli_json(Request::ListAgents),
        Some("agents") => cli(Request::ListAgents, true),
        Some("panes") => cli(Request::ListPanes, true),
        Some("ping") => cli(Request::Ping, true),
        Some("stats") => cli(
            Request::Stats {
                reset: args.iter().any(|a| a == "--reset"),
            },
            true,
        ),
        Some("raise") => cli(Request::Raise, false),
        Some("open") => match args.get(1).map(String::as_str) {
            Some(path) if !path.is_empty() => {
                let p = PathBuf::from(path);
                let p = std::fs::canonicalize(&p)
                    .or_else(|_| std::path::absolute(&p))
                    .unwrap_or(p);
                cli(
                    Request::OpenProject {
                        path: p.display().to_string(),
                    },
                    false,
                )
            }
            _ => {
                eprintln!("uso: hw open CARPETA");
                2
            }
        },
        Some("report") => report(&args[1..]),
        Some("clear") => match pane_arg(&args[1..]) {
            Some(pane) => cli(Request::Clear { pane }, false),
            None => missing_pane(),
        },
        Some("send") => {
            let pane = pane_arg(&args[1..]);
            let text = positional(&args[1..]).join(" ");
            match pane {
                Some(pane) => cli(Request::SendText { pane, text }, false),
                None => missing_pane(),
            }
        }
        Some("new-tab") => cli(
            Request::NewTab {
                cwd: flag(&args[1..], "--cwd"),
                command: flag(&args[1..], "--command"),
            },
            true,
        ),
        Some("rename-tab") => {
            let pane = flag(&args[1..], "--pane")
                .or_else(|| hw_core::env::var("PANE_ID"))
                .and_then(|p| p.trim().parse().ok());
            let name = positional(&args[1..]).join(" ");
            let name = name.trim().to_string();
            cli(
                Request::RenameTab {
                    pane,
                    name: (!name.is_empty()).then_some(name),
                },
                false,
            )
        }
        Some("focus") => match pane_arg(&args[1..]) {
            Some(pane) => cli(Request::Focus { pane }, false),
            None => missing_pane(),
        },
        Some("task") => task_cli::run(&args[1..]),
        Some("snapshot") => match args.get(1) {
            Some(path) => {
                let p = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
                cli(
                    Request::Snapshot {
                        path: p.display().to_string(),
                    },
                    false,
                )
            }
            None => {
                eprintln!("uso: hw snapshot ARCHIVO.png");
                2
            }
        },
        Some("key") => cli(
            Request::Key {
                keys: args[1..].join(" "),
            },
            false,
        ),
        Some("type") => cli(
            Request::Type {
                text: args[1..].join(" "),
            },
            false,
        ),
        Some("mouse") => {
            let x = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(-1.0);
            let y = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(-1.0);
            let cmd_held = args.iter().any(|a| a == "--cmd");
            cli(Request::Mouse { x, y, cmd_held }, false)
        }
        Some("hook") => hook(
            args.get(1).map(String::as_str).unwrap_or(""),
            args.get(2..).unwrap_or(&[]),
        ),
        Some("integration") => integration(&args[1..]),
        Some("update") => update::run(&args[1..]),
        Some(path) if !path.starts_with('-') => {
            let p = PathBuf::from(path);
            let p = std::fs::canonicalize(&p).unwrap_or(p);
            if p.is_dir() {
                run_app(Some(p))
            } else {
                eprintln!("hw: comando o carpeta desconocida: {path}\n\n{HELP}");
                2
            }
        }
        Some(other) => {
            eprintln!("hw: opción desconocida: {other}\n\n{HELP}");
            2
        }
    };
    std::process::exit(code);
}

// ------------------------------------------------------------------ app

fn run_app(open: Option<PathBuf>) -> i32 {
    clean_env();
    let migration = paths::migrate_legacy_config();
    init_logger();
    install_panic_hook(paths::log_file());
    log::info!("Heavyweight {} iniciando", env!("CARGO_PKG_VERSION"));
    let notice = migration.and_then(|m| migration_notice(&m));
    let cfg_path = paths::config_file();
    if !cfg_path.exists() {
        let _ = std::fs::create_dir_all(paths::config_dir());
        let _ = std::fs::write(&cfg_path, Config::TEMPLATE);
    }
    let config = match Config::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            log::error!("config inválida ({e}); se usan valores por defecto");
            Config::default()
        }
    };
    let mut session = persist::load(&paths::session_file()).unwrap_or_default();
    if let Some(tasks) = persist::load_tasks(&paths::tasks_file()) {
        session.attach_tasks(tasks);
    }
    match hw_ui::run(config, session, open, notice) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("{e}");
            eprintln!("hw: {e}");
            1
        }
    }
}

/// Registra la copia de la configuración de la versión anterior. Si esa
/// versión sigue abierta (su socket acepta conexiones), la sesión copiada es
/// una foto de este momento: se devuelve un aviso para mostrarlo en la app.
fn migration_notice(m: &paths::Migration) -> Option<String> {
    let from = paths::tildify(&m.from);
    log::info!("configuración copiada de {from}");
    if std::os::unix::net::UnixStream::connect(&m.old_socket).is_err() {
        return None;
    }
    log::warn!(
        "la versión anterior sigue abierta ({}): la sesión copiada es la de este momento",
        m.old_socket.display()
    );
    Some("Vord sigue abierto: la sesión copiada es la de este momento".into())
}

/// Quita variables heredadas que no deben pasar a los shells de Heavyweight
/// (p. ej. al lanzarlo desde otra terminal o desde una sesión de un agente).
/// `VORD_SOCKET` se quita para que, lanzada desde un pane de Vord 1.0, la app
/// no tome el socket de esa instancia; `HEAVYWEIGHT_SOCKET` se conserva
/// porque es la forma explícita de elegir el socket (la usa el arnés).
fn clean_env() {
    let drop: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| {
            k == "CLAUDECODE"
                || k.starts_with("CLAUDE_CODE_")
                || k == "TERM_SESSION_ID"
                || k == "ITERM_SESSION_ID"
                || k == "GHOSTTY_RESOURCES_DIR"
                || k == "VORD_PANE_ID"
                || k == "VORD_SOCKET"
                || k == "HEAVYWEIGHT_PANE_ID"
                || k == "HERDR_PANE_ID"
                || k == "TMUX"
                || k == "TMUX_PANE"
        })
        .collect();
    for k in drop {
        // SAFETY: se llama al inicio, antes de crear otros hilos.
        unsafe { std::env::remove_var(k) };
    }
}

/// Si el target de un registro es de nuestros crates (`hw_core`, `hw_ui`,
/// …, o el binario). Los de dependencias solo pasan desde WARN. Si esto deja
/// de reconocerlos, nuestros INFO desaparecen del log sin aviso.
fn is_own_target(target: &str) -> bool {
    // El target del binario es el nombre del ejecutable: `heavyweight`.
    target.starts_with("hw_")
        || target
            .strip_prefix("heavyweight")
            .is_some_and(|r| r.is_empty() || r.starts_with("::"))
}

struct FileLogger {
    file: std::sync::Mutex<std::fs::File>,
    level: log::LevelFilter,
}

impl log::Log for FileLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.level && (is_own_target(m.target()) || m.level() <= log::Level::Warn)
    }

    fn log(&self, r: &log::Record) {
        // El DFA de la búsqueda se rinde con una regex patológica y lo avisa
        // con un WARN por línea revisada: se cuenta (la barra ⌘F muestra
        // "Regex muy compleja") y no se escribe, para no inundar el log.
        if is_regex_too_complex(r) {
            hw_ui::REGEX_TOO_COMPLEX.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        if !self.enabled(r.metadata()) {
            return;
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(
                f,
                "{}.{:03} {:5} {}: {}",
                ts.as_secs(),
                ts.subsec_millis(),
                r.level(),
                r.target(),
                r.args()
            );
        }
    }

    fn flush(&self) {}
}

/// WARN "Regex exceeded complexity limit" de `alacritty_terminal::term::search`.
fn is_regex_too_complex(r: &log::Record) -> bool {
    r.level() == log::Level::Warn
        && r.target() == "alacritty_terminal::term::search"
        && r.args().as_str() == Some("Regex exceeded complexity limit")
}

fn init_logger() {
    let path = paths::log_file();
    let _ = std::fs::create_dir_all(paths::config_dir());
    // Rotación simple: si pasa de 1 MB se renombra.
    if std::fs::metadata(&path)
        .map(|m| m.len() > 1 << 20)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let level = match hw_core::env::var("LOG").as_deref() {
        Some("debug") => log::LevelFilter::Debug,
        Some("trace") => log::LevelFilter::Trace,
        Some("warn") => log::LevelFilter::Warn,
        Some("error") => log::LevelFilter::Error,
        _ => log::LevelFilter::Info,
    };
    let logger = Box::leak(Box::new(FileLogger {
        file: std::sync::Mutex::new(file),
        level,
    }));
    if log::set_logger(logger).is_ok() {
        // Al menos WARN, para que llegue el aviso de la regex patológica
        // aunque `VORD_LOG=error`; `enabled` filtra lo demás.
        log::set_max_level(level.max(log::LevelFilter::Warn));
    }
}

/// Registra en `path` cualquier panic, de cualquier hilo, antes de abortar. Con
/// `panic = "abort"` el proceso muere sin desenrollar y, abierto desde el Dock,
/// lo que el hook por defecto escribe en stderr no queda en ningún lado.
fn install_panic_hook(path: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let thread = std::thread::current();
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let line = panic_record(ts, thread.name(), loc.as_deref(), info.payload_as_str());
        // Directo al archivo y no con `log`: el panic pudo ocurrir con el lock
        // del logger tomado. `append` hace que la línea no se mezcle con otras.
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = f.write_all(line.as_bytes());
        }
        prev(info);
    }));
}

/// Línea de `heavyweight.log` para un panic, con el mismo formato que el logger.
fn panic_record(
    ts: Duration,
    thread: Option<&str>,
    location: Option<&str>,
    msg: Option<&str>,
) -> String {
    format!(
        "{}.{:03} ERROR panic: hilo {} en {}: {}\n",
        ts.as_secs(),
        ts.subsec_millis(),
        thread.unwrap_or("sin nombre"),
        location.unwrap_or("ubicación desconocida"),
        msg.unwrap_or("(sin mensaje)"),
    )
}

// ------------------------------------------------------------------ CLI

fn flag(args: &[String], name: &str) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix(&format!("{name}=")) {
            return Some(v.to_string());
        }
    }
    None
}

fn positional(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if a.starts_with("--") {
            skip = !a.contains('=');
            continue;
        }
        out.push(a.clone());
    }
    out
}

fn pane_arg(args: &[String]) -> Option<u64> {
    flag(args, "--pane")
        .or_else(|| hw_core::env::var("PANE_ID"))
        .and_then(|p| p.trim().parse().ok())
}

pub(crate) fn missing_pane() -> i32 {
    eprintln!("hw: falta --pane (o HEAVYWEIGHT_PANE_ID)");
    2
}

pub(crate) fn request(req: &Request, timeout: Duration) -> Result<Response, String> {
    let sock = paths::socket_path();
    let mut s = UnixStream::connect(&sock)
        .map_err(|e| format!("Heavyweight no está corriendo ({}): {e}", sock.display()))?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    let mut line = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    line.push(b'\n');
    s.write_all(&line).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(s);
    let mut resp = String::new();
    reader.read_line(&mut resp).map_err(|e| e.to_string())?;
    serde_json::from_str(resp.trim()).map_err(|e| format!("respuesta inválida: {e}"))
}

fn cli(req: Request, print: bool) -> i32 {
    match request(&req, Duration::from_secs(3)) {
        Ok(Response::Error { error, .. }) => {
            eprintln!("hw: {error}");
            1
        }
        Ok(Response::Agents { agents }) => {
            if agents.is_empty() {
                println!("Sin agentes activos");
            }
            for a in agents {
                if let Some(title) = &a.title {
                    println!(
                        "{:>4}  {:<10} {:<8} {} · tab {}  {title}",
                        a.pane,
                        a.agent,
                        a.status.label(),
                        a.workspace,
                        a.tab
                    );
                } else {
                    println!(
                        "{:>4}  {:<10} {:<8} {} · tab {}",
                        a.pane,
                        a.agent,
                        a.status.label(),
                        a.workspace,
                        a.tab
                    );
                }
            }
            0
        }
        Ok(Response::Panes { panes }) => {
            for p in panes {
                // Marcas: * enfocado, v visible, - sin lanzar todavía.
                let flags = format!(
                    "{}{}{}",
                    if p.focused { "*" } else { "" },
                    if p.visible { "v" } else { "" },
                    if p.spawned { "" } else { "-" }
                );
                println!(
                    "{:>4}  {:<16} tab {:<2} {:<3} {:<10} {}",
                    p.pane,
                    p.workspace,
                    p.tab,
                    if flags.is_empty() { "." } else { &flags },
                    p.agent.unwrap_or_else(|| ".".into()),
                    p.cwd
                );
            }
            0
        }
        Ok(Response::Stats { stats, .. }) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&stats).unwrap_or_default()
            );
            0
        }
        Ok(r) => {
            if print {
                println!("{}", serde_json::to_string(&r).unwrap_or_default());
            }
            0
        }
        Err(e) => {
            eprintln!("hw: {e}");
            1
        }
    }
}

/// Respuesta en JSON tal cual (para scripts y pruebas automatizadas).
fn cli_json(req: Request) -> i32 {
    match request(&req, Duration::from_secs(3)) {
        Ok(r) => {
            println!("{}", serde_json::to_string(&r).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("hw: {e}");
            1
        }
    }
}

fn report(args: &[String]) -> i32 {
    let Some(state) = flag(args, "--state").and_then(|s| AgentState::parse(&s)) else {
        eprintln!("hw: --state debe ser working, blocked o idle");
        return 2;
    };
    let Some(pane) = pane_arg(args) else {
        return missing_pane();
    };
    cli(
        Request::Report {
            pane,
            state,
            agent: flag(args, "--agent"),
            summary: flag(args, "--summary"),
            session: None,
            cwd: None,
        },
        false,
    )
}

fn has_running_subagents(json: &serde_json::Value) -> bool {
    json.get("background_tasks")
        .and_then(|v| v.as_array())
        .is_some_and(|tasks| {
            tasks.iter().any(|t| {
                t.get("type").and_then(|v| v.as_str()) == Some("subagent")
                    && t.get("status").and_then(|v| v.as_str()) == Some("running")
            })
        })
}

/// Construye la petición IPC para un evento de hook, o `None` si no corresponde
/// enviar nada (p. ej. `SessionStart` con `source != "resume"` o evento desconocido).
fn hook_request(event: &str, pane: u64, agent: &str, json: &serde_json::Value) -> Option<Request> {
    let str_field = |key: &str| {
        json.get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let session = str_field("session_id");
    let conversation = str_field("conversationId");
    let root_conversation = str_field("rootConversationId");
    let is_subagent = matches!(
        (&conversation, &root_conversation),
        (Some(conv), Some(root)) if root != conv
    );
    let cwd = str_field("cwd");
    let conv_session = if is_subagent { None } else { conversation };
    let conv_cwd = conv_session.as_ref().and_then(|_| cwd.clone());
    let report = |state| Request::Report {
        pane,
        state,
        agent: Some(agent.to_string()),
        summary: None,
        session: None,
        cwd: None,
    };
    let report_conv = |state| Request::Report {
        pane,
        state,
        agent: Some(agent.to_string()),
        summary: None,
        session: conv_session.clone(),
        cwd: conv_cwd.clone(),
    };
    let req = match event {
        "prompt" => Request::Report {
            pane,
            state: AgentState::Working,
            agent: Some(agent.to_string()),
            summary: None,
            session,
            cwd,
        },
        "working" | "post-tool" => report_conv(AgentState::Working),
        "stop" => {
            if is_subagent {
                return None;
            }
            report_conv(if has_running_subagents(json) {
                AgentState::Working
            } else {
                AgentState::Idle
            })
        }
        "idle" => {
            if is_subagent {
                return None;
            }
            report_conv(AgentState::Idle)
        }
        "subagent-start" | "subagent-stop" => Request::Subagent {
            pane,
            id: str_field("agent_id")?,
            active: event == "subagent-start",
        },
        "blocked" => report(AgentState::Blocked),
        "start" | "session-start" => {
            if json.get("source").and_then(|v| v.as_str()) == Some("resume") {
                Request::Report {
                    pane,
                    state: AgentState::Idle,
                    agent: Some(agent.to_string()),
                    summary: None,
                    session,
                    cwd,
                }
            } else {
                return None;
            }
        }
        "notification" => {
            let kind = json
                .get("notification_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let msg = json.get("message").and_then(|v| v.as_str()).unwrap_or("");
            let idle =
                kind == "idle_prompt" || msg.to_lowercase().contains("waiting for your input");
            let state = if idle {
                AgentState::Idle
            } else {
                AgentState::Blocked
            };
            Request::Report {
                pane,
                state,
                agent: Some(agent.to_string()),
                summary: (!msg.is_empty()).then(|| msg.to_string()),
                session: None,
                cwd: None,
            }
        }
        "end" | "session-end" => Request::Clear { pane },
        _ => return None,
    };
    Some(req)
}

/// Hooks de agentes: nunca fallan ni bloquean al agente.
fn hook(event: &str, args: &[String]) -> i32 {
    let json_out = args.iter().any(|a| a == "--json");
    let emit = || {
        if json_out {
            if event == "stop" {
                println!(r#"{{"decision":"allow"}}"#);
            } else {
                println!("{{}}");
            }
        }
    };
    let Some(pane) = hw_core::env::var("PANE_ID").and_then(|p| p.parse::<u64>().ok()) else {
        emit();
        return 0; // Fuera de Heavyweight: no hacer nada (pero respetar el contrato JSON).
    };
    let mut input = String::new();
    let _ = std::io::stdin().take(64 * 1024).read_to_string(&mut input);
    let json: serde_json::Value = serde_json::from_str(&input).unwrap_or(serde_json::Value::Null);
    let agent = flag(args, "--agent")
        .or_else(|| hw_core::env::var("HOOK_AGENT"))
        .unwrap_or_else(|| "claude".into());
    if let Some(req) = hook_request(event, pane, &agent, &json) {
        let _ = request(&req, Duration::from_millis(300));
    }
    emit();
    0
}

// ------------------------------------------------------------ integración

fn integration(args: &[String]) -> i32 {
    match (
        args.first().map(String::as_str),
        args.get(1).map(String::as_str),
    ) {
        (Some("install"), Some("claude")) => match claude_hooks(true) {
            Ok(p) => {
                println!("Hooks de Heavyweight agregados a {}", p.display());
                println!("Claude Code reportará working / blocked / idle con precisión.");
                0
            }
            Err(e) => {
                eprintln!("hw: {e}");
                1
            }
        },
        (Some("uninstall"), Some("claude")) => match claude_hooks(false) {
            Ok(p) => {
                println!("Hooks de Heavyweight quitados de {}", p.display());
                0
            }
            Err(e) => {
                eprintln!("hw: {e}");
                1
            }
        },
        (Some("install"), Some("agy" | "antigravity")) => match agy_hooks(true) {
            Ok(p) => {
                println!("Hooks de Heavyweight agregados a {}", p.display());
                println!("Antigravity CLI (agy) reportará working / idle con precisión.");
                0
            }
            Err(e) => {
                eprintln!("hw: {e}");
                1
            }
        },
        (Some("uninstall"), Some("agy" | "antigravity")) => match agy_hooks(false) {
            Ok(p) => {
                println!("Hooks de Heavyweight quitados de {}", p.display());
                0
            }
            Err(e) => {
                eprintln!("hw: {e}");
                1
            }
        },
        _ => {
            eprintln!("uso: hw integration install|uninstall claude|agy");
            2
        }
    }
}

/// Ejecutables que instalaron hooks propios: el actual, su alias y los
/// nombres anteriores (Vord y, antes, GerTerm). Al instalar se reemplazan.
const OWN_EXES: [&str; 4] = ["heavyweight", "hw", "vord", "gerterm"];

/// Si `cmd` es un hook nuestro: el primer token (con comillas si la ruta
/// tiene espacios) es uno de [`OWN_EXES`] y le sigue ` hook `. Se mira el
/// nombre del ejecutable y no una subcadena, para no quitar hooks ajenos
/// que contengan "hw" o "vord" en otra parte.
fn shell_quote_exe(exe: &str) -> String {
    if !exe.is_empty()
        && exe
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'))
    {
        exe.to_string()
    } else {
        format!("'{}'", exe.replace('\'', "'\\''"))
    }
}

fn parse_first_token(cmd: &str) -> Option<(String, &str)> {
    let cmd = cmd.trim_start();
    match cmd.as_bytes().first()? {
        b'"' => {
            let end = cmd[1..].find('"')?;
            Some((cmd[1..=end].to_string(), &cmd[end + 2..]))
        }
        b'\'' => {
            let mut out = String::new();
            let mut rest = cmd;
            while let Some(after_open) = rest.strip_prefix('\'') {
                let close = after_open.find('\'')?;
                out.push_str(&after_open[..close]);
                rest = &after_open[close + 1..];
                if let Some(after_escaped) = rest.strip_prefix("\\'") {
                    out.push('\'');
                    rest = after_escaped;
                } else {
                    break;
                }
            }
            Some((out, rest))
        }
        _ => {
            let end = cmd.find(char::is_whitespace).unwrap_or(cmd.len());
            Some((cmd[..end].to_string(), &cmd[end..]))
        }
    }
}

fn is_own_hook(cmd: &str) -> bool {
    let Some((exe, rest)) = parse_first_token(cmd) else {
        return false;
    };
    let name = exe.rsplit('/').next().unwrap_or(&exe);
    OWN_EXES.contains(&name) && rest.starts_with(" hook ")
}

fn read_json_or_empty(path: &Path) -> Result<serde_json::Value, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".into(),
        Err(e) => return Err(format!("no se pudo leer {}: {e}", path.display())),
    };
    serde_json::from_str(&text).map_err(|e| format!("{} no es JSON válido: {e}", path.display()))
}

fn write_json_atomic(path: &Path, root: &serde_json::Value) -> Result<(), String> {
    if path.exists() {
        let _ = std::fs::copy(path, path.with_extension("json.heavyweight-backup"));
    }
    let out = serde_json::to_string_pretty(root).map_err(|e| e.to_string())?;
    hw_core::config::write_atomic(path, &(out + "\n"))
        .map_err(|e| format!("no se pudo escribir {}: {e}", path.display()))
}

fn claude_hooks(install: bool) -> Result<PathBuf, String> {
    let path = paths::home().join(".claude").join("settings.json");
    let mut root = read_json_or_empty(&path)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    apply_claude_hooks(&mut root, &exe, install)?;
    write_json_atomic(&path, &root)?;
    Ok(path)
}

fn apply_claude_hooks(
    root: &mut serde_json::Value,
    exe: &Path,
    install: bool,
) -> Result<(), String> {
    use serde_json::{Value, json};
    let obj = root
        .as_object_mut()
        .ok_or("settings.json debe ser un objeto")?;
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks
        .as_object_mut()
        .ok_or("\"hooks\" debe ser un objeto")?;

    // Quitar entradas previas propias o de Vord (idempotente).
    for (_, groups) in hooks.iter_mut() {
        if let Some(arr) = groups.as_array_mut() {
            for g in arr.iter_mut() {
                if let Some(inner) = g.get_mut("hooks").and_then(Value::as_array_mut) {
                    inner.retain(|h| {
                        !h.get("command")
                            .and_then(Value::as_str)
                            .is_some_and(is_own_hook)
                    });
                }
            }
            arr.retain(|g| {
                g.get("hooks")
                    .and_then(Value::as_array)
                    .is_none_or(|h| !h.is_empty())
            });
        }
    }
    hooks.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));

    if install {
        let exe = exe.display().to_string();
        let quoted = shell_quote_exe(&exe);
        let entries = [
            ("SessionStart", None, "start"),
            ("UserPromptSubmit", None, "prompt"),
            ("PostToolUse", Some("*"), "post-tool"),
            ("Notification", None, "notification"),
            ("Stop", None, "stop"),
            ("SubagentStart", None, "subagent-start"),
            ("SubagentStop", None, "subagent-stop"),
            ("SessionEnd", None, "end"),
        ];
        for (event, matcher, arg) in entries {
            let mut group = json!({ "hooks": [{ "type": "command", "command": format!("{quoted} hook {arg}"), "timeout": 5 }] });
            if let Some(m) = matcher {
                group["matcher"] = json!(m);
            }
            hooks
                .entry(event)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or("hook inválido")?
                .push(group);
        }
    }
    if hooks.is_empty() {
        obj.remove("hooks");
    }
    Ok(())
}

fn agy_hooks(install: bool) -> Result<PathBuf, String> {
    let path = paths::home()
        .join(".gemini")
        .join("config")
        .join("hooks.json");
    let mut root = read_json_or_empty(&path)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    apply_agy_hooks(&mut root, &exe, install)?;
    write_json_atomic(&path, &root)?;
    Ok(path)
}

fn apply_agy_hooks(root: &mut serde_json::Value, exe: &Path, install: bool) -> Result<(), String> {
    use serde_json::json;
    let obj = root
        .as_object_mut()
        .ok_or("hooks.json debe ser un objeto")?;
    // Clave propia; "vord" es la que instalaba Vord.
    obj.remove("vord");
    obj.remove("heavyweight");
    if install {
        let exe = exe.display().to_string();
        let quoted = shell_quote_exe(&exe);
        let cmd = |ev: &str| {
            json!({
                "type": "command",
                "command": format!("{quoted} hook {ev} --agent antigravity --json"),
                "timeout": 5
            })
        };
        obj.insert(
            "heavyweight".into(),
            json!({
                "SessionStart": [cmd("idle")],
                "PreInvocation": [cmd("working")],
                "PostToolUse": [{ "matcher": "*", "hooks": [cmd("working")] }],
                "Stop": [cmd("stop")],
            }),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_complexity_warn_is_detected() {
        let check = |level, target: &str, msg: std::fmt::Arguments| {
            is_regex_too_complex(
                &log::Record::builder()
                    .level(level)
                    .target(target)
                    .args(msg)
                    .build(),
            )
        };
        let t = "alacritty_terminal::term::search";
        assert!(check(
            log::Level::Warn,
            t,
            format_args!("Regex exceeded complexity limit")
        ));
        assert!(!check(
            log::Level::Debug,
            t,
            format_args!("Regex exceeded complexity limit")
        ));
        assert!(!check(log::Level::Warn, t, format_args!("otro aviso")));
        assert!(!check(
            log::Level::Warn,
            "alacritty_terminal::term",
            format_args!("Regex exceeded complexity limit")
        ));
    }

    #[test]
    fn hooks_merge_and_remove() {
        let mut v: serde_json::Value = serde_json::from_str(
            r#"{"model":"opus","hooks":{
                "Stop":[{"hooks":[{"type":"command","command":"say done"}]}],
                "SessionStart":[{"hooks":[{"type":"command","command":"~/.claude/hooks/guard.sh"}]}]
            }}"#,
        )
        .unwrap();
        let exe = Path::new("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        apply_claude_hooks(&mut v, exe, true).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert_eq!(
            v["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "~/.claude/hooks/guard.sh"
        );
        assert!(
            v["hooks"]["SessionStart"][1]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("hook start")
        );
        assert!(
            v["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("hook prompt")
        );
        assert!(
            v["hooks"]["SubagentStart"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("hook subagent-start")
        );
        assert!(
            v["hooks"]["SubagentStop"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("hook subagent-stop")
        );
        // Idempotente.
        apply_claude_hooks(&mut v, exe, true).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["SubagentStart"].as_array().unwrap().len(), 1);
        assert_eq!(v["hooks"]["SubagentStop"].as_array().unwrap().len(), 1);
        // Desinstalar conserva lo del usuario.
        apply_claude_hooks(&mut v, exe, false).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(
            v["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "~/.claude/hooks/guard.sh"
        );
        assert!(v["hooks"].get("UserPromptSubmit").is_none());
        assert!(v["hooks"].get("SubagentStart").is_none());
        assert!(v["hooks"].get("SubagentStop").is_none());
        assert_eq!(v["model"], "opus");
    }

    #[test]
    fn hook_request_pasa_session_solo_en_prompt_y_resume() {
        let payload = serde_json::json!({
            "session_id": "550e8400-e29b-41d4-a716-446655440000",
            "cwd": "/tmp/proyecto",
        });
        assert_eq!(
            hook_request("prompt", 7, "claude", &payload),
            Some(Request::Report {
                pane: 7,
                state: AgentState::Working,
                agent: Some("claude".into()),
                summary: None,
                session: Some("550e8400-e29b-41d4-a716-446655440000".into()),
                cwd: Some("/tmp/proyecto".into()),
            })
        );
        // Otros eventos no registran session ni cwd.
        for ev in [
            "working",
            "post-tool",
            "stop",
            "idle",
            "blocked",
            "notification",
        ] {
            let Some(Request::Report { session, cwd, .. }) =
                hook_request(ev, 7, "claude", &payload)
            else {
                panic!("se esperaba Report para {ev}");
            };
            assert!(session.is_none(), "{ev} no debe llevar session");
            assert!(cwd.is_none(), "{ev} no debe llevar cwd");
        }
        // SessionStart: solo con source == "resume" reporta Idle + session + cwd.
        let resume_payload = serde_json::json!({
            "source": "resume",
            "session_id": "550e8400-e29b-41d4-a716-446655440000",
            "cwd": "/tmp/proyecto",
        });
        for ev in ["start", "session-start"] {
            assert_eq!(
                hook_request(ev, 7, "claude", &resume_payload),
                Some(Request::Report {
                    pane: 7,
                    state: AgentState::Idle,
                    agent: Some("claude".into()),
                    summary: None,
                    session: Some("550e8400-e29b-41d4-a716-446655440000".into()),
                    cwd: Some("/tmp/proyecto".into()),
                })
            );
            for src in ["startup", "clear", "compact"] {
                let p = serde_json::json!({
                    "source": src,
                    "session_id": "550e8400-e29b-41d4-a716-446655440000",
                    "cwd": "/tmp/proyecto",
                });
                assert_eq!(hook_request(ev, 7, "claude", &p), None);
            }
            assert_eq!(hook_request(ev, 7, "claude", &payload), None);
        }
        // Strings vacíos en session_id / cwd se ignoran.
        let empty = serde_json::json!({ "session_id": "", "cwd": "" });
        assert_eq!(
            hook_request("prompt", 7, "claude", &empty),
            Some(Request::Report {
                pane: 7,
                state: AgentState::Working,
                agent: Some("claude".into()),
                summary: None,
                session: None,
                cwd: None,
            })
        );
    }

    #[test]
    fn has_running_subagents_detecta_solo_subagentes_activos() {
        assert!(!has_running_subagents(&serde_json::json!({})));
        assert!(!has_running_subagents(
            &serde_json::json!({ "background_tasks": null })
        ));
        assert!(!has_running_subagents(
            &serde_json::json!({ "background_tasks": [] })
        ));
        assert!(!has_running_subagents(&serde_json::json!({
            "background_tasks": [
                { "id": "a1", "type": "subagent", "status": "completed" }
            ]
        })));
        assert!(!has_running_subagents(&serde_json::json!({
            "background_tasks": [
                { "id": "s1", "type": "shell", "status": "running" }
            ]
        })));
        assert!(has_running_subagents(&serde_json::json!({
            "background_tasks": [
                { "id": "s1", "type": "shell", "status": "running" },
                { "id": "a1", "type": "subagent", "status": "completed" },
                { "id": "a4f4", "type": "subagent", "status": "running", "description": "buscar", "agent_type": "general-purpose" }
            ]
        })));
    }

    #[test]
    fn hook_request_maneja_subagentes_y_stop_con_background_tasks() {
        let with_id = serde_json::json!({ "agent_id": "a4f4" });
        assert_eq!(
            hook_request("subagent-start", 7, "claude", &with_id),
            Some(Request::Subagent {
                pane: 7,
                id: "a4f4".into(),
                active: true,
            })
        );
        assert_eq!(
            hook_request("subagent-stop", 7, "claude", &with_id),
            Some(Request::Subagent {
                pane: 7,
                id: "a4f4".into(),
                active: false,
            })
        );
        for ev in ["subagent-start", "subagent-stop"] {
            assert_eq!(hook_request(ev, 7, "claude", &serde_json::json!({})), None);
            assert_eq!(
                hook_request(ev, 7, "claude", &serde_json::json!({ "agent_id": "" })),
                None
            );
            assert_eq!(
                hook_request(ev, 7, "claude", &serde_json::json!({ "agent_id": 123 })),
                None
            );
        }

        let stop_running = serde_json::json!({
            "background_tasks": [
                { "id": "a4f4", "type": "subagent", "status": "running" }
            ]
        });
        assert_eq!(
            hook_request("stop", 7, "claude", &stop_running),
            Some(Request::Report {
                pane: 7,
                state: AgentState::Working,
                agent: Some("claude".into()),
                summary: None,
                session: None,
                cwd: None,
            })
        );
        assert_eq!(
            hook_request("idle", 7, "claude", &stop_running),
            Some(Request::Report {
                pane: 7,
                state: AgentState::Idle,
                agent: Some("claude".into()),
                summary: None,
                session: None,
                cwd: None,
            })
        );

        let stop_shell = serde_json::json!({
            "background_tasks": [
                { "id": "s1", "type": "shell", "status": "running" }
            ]
        });
        assert_eq!(
            hook_request("stop", 7, "claude", &stop_shell),
            Some(Request::Report {
                pane: 7,
                state: AgentState::Idle,
                agent: Some("claude".into()),
                summary: None,
                session: None,
                cwd: None,
            })
        );
    }

    #[test]
    fn hook_request_aprende_conversation_id_de_antigravity_y_filtra_subagentes() {
        let conv = "c23832c3-2909-4a7b-b0c6-6f903f5d3494";
        let principal = serde_json::json!({
            "conversationId": conv,
            "rootConversationId": conv,
            "cwd": "/ruta/proyecto",
            "hookEventName": "PreInvocation",
            "invocationNum": 0,
        });
        for (ev, esperado) in [
            ("working", AgentState::Working),
            ("post-tool", AgentState::Working),
            ("idle", AgentState::Idle),
            ("stop", AgentState::Idle),
        ] {
            assert_eq!(
                hook_request(ev, 9, "antigravity", &principal),
                Some(Request::Report {
                    pane: 9,
                    state: esperado,
                    agent: Some("antigravity".into()),
                    summary: None,
                    session: Some(conv.into()),
                    cwd: Some("/ruta/proyecto".into()),
                })
            );
        }

        let sin_root = serde_json::json!({
            "conversationId": conv,
            "cwd": "/ruta/proyecto",
        });
        assert_eq!(
            hook_request("working", 9, "antigravity", &sin_root),
            Some(Request::Report {
                pane: 9,
                state: AgentState::Working,
                agent: Some("antigravity".into()),
                summary: None,
                session: Some(conv.into()),
                cwd: Some("/ruta/proyecto".into()),
            })
        );

        let subagente = serde_json::json!({
            "conversationId": "sub-1111",
            "rootConversationId": conv,
            "cwd": "/ruta/proyecto",
        });
        for ev in ["working", "post-tool"] {
            assert_eq!(
                hook_request(ev, 9, "antigravity", &subagente),
                Some(Request::Report {
                    pane: 9,
                    state: AgentState::Working,
                    agent: Some("antigravity".into()),
                    summary: None,
                    session: None,
                    cwd: None,
                })
            );
        }
        for ev in ["stop", "idle"] {
            assert_eq!(hook_request(ev, 9, "antigravity", &subagente), None);
        }
    }

    #[test]
    fn agy_hooks_merge_and_remove() {
        let mut v: serde_json::Value = serde_json::from_str(
            r#"{"mi-hook":{"Stop":[{"type":"command","command":"echo ok"}]}}"#,
        )
        .unwrap();
        let exe = Path::new("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        apply_agy_hooks(&mut v, exe, true).unwrap();
        assert!(v.get("mi-hook").is_some());
        assert!(
            v["heavyweight"]["PreInvocation"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("hook working --agent antigravity --json")
        );
        assert_eq!(v["heavyweight"]["PostToolUse"][0]["matcher"], "*");
        // Idempotente.
        apply_agy_hooks(&mut v, exe, true).unwrap();
        assert_eq!(v["heavyweight"]["Stop"].as_array().unwrap().len(), 1);
        // Desinstalar conserva lo del usuario.
        apply_agy_hooks(&mut v, exe, false).unwrap();
        assert!(v.get("heavyweight").is_none());
        assert!(v.get("mi-hook").is_some());
    }

    #[test]
    fn agy_replaces_vord_key() {
        let mut v: serde_json::Value = serde_json::from_str(
            r#"{"vord":{"Stop":[{"type":"command","command":"/Applications/Vord.app/Contents/MacOS/vord hook stop --agent antigravity --json"}]},"mi-hook":{}}"#,
        )
        .unwrap();
        let exe = Path::new("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        apply_agy_hooks(&mut v, exe, true).unwrap();
        assert!(v.get("vord").is_none());
        assert!(v.get("mi-hook").is_some());
        assert!(
            v["heavyweight"]["Stop"][0]["command"]
                .as_str()
                .unwrap()
                .starts_with("/Applications/Heavyweight.app/")
        );
        // Desinstalar también quita una clave de Vord que haya quedado.
        v["vord"] = serde_json::json!({});
        apply_agy_hooks(&mut v, exe, false).unwrap();
        assert!(v.get("vord").is_none() && v.get("heavyweight").is_none());
    }

    #[test]
    fn shell_quote_exe_special_chars() {
        assert_eq!(
            shell_quote_exe("/Applications/Heavyweight.app/Contents/MacOS/heavyweight"),
            "/Applications/Heavyweight.app/Contents/MacOS/heavyweight"
        );
        assert_eq!(
            shell_quote_exe("/Users/a b/bin/heavyweight"),
            "'/Users/a b/bin/heavyweight'"
        );
        assert_eq!(
            shell_quote_exe("/Users/o'hara/bin/heavyweight"),
            "'/Users/o'\\''hara/bin/heavyweight'"
        );
        assert_eq!(
            shell_quote_exe("/Users/$USER/bin/heavyweight"),
            "'/Users/$USER/bin/heavyweight'"
        );
        assert_eq!(
            shell_quote_exe("/Users/a\"b/bin/heavyweight"),
            "'/Users/a\"b/bin/heavyweight'"
        );
        assert_eq!(
            shell_quote_exe("/Users/a;b/bin/heavyweight"),
            "'/Users/a;b/bin/heavyweight'"
        );
    }

    #[test]
    fn own_hook_detection() {
        for cmd in [
            "/Applications/Vord.app/Contents/MacOS/vord hook stop",
            "/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook prompt",
            "\"/Users/a b/bin/hw\" hook post-tool",
            "'/Users/a b/bin/vord' hook end",
            "'/Users/o'\\''hara/bin/heavyweight' hook stop",
            "'/Users/$USER/bin/heavyweight' hook prompt",
            "'/Users/a\"b/bin/hw' hook post-tool",
            "'/Users/a;b/bin/heavyweight' hook start",
            "/usr/local/bin/gerterm hook notification",
            "hw hook stop",
            "  vord hook working --agent antigravity --json",
        ] {
            assert!(is_own_hook(cmd), "{cmd}");
        }
        for cmd in [
            "say done",
            "~/bin/hw-notify hook stop",
            "/opt/hwtools/run hook stop",
            "/usr/bin/afplay /Users/x/vord/hook done.aiff",
            "python3 ~/hooks/hw.py hook stop",
            "notify --app vord hook stop",
            "\"/Users/a b/bin/hw hook stop",
            "'/Users/o'\\''hara/bin/hw hook stop",
            "/bin/hw stats",
            "/bin/hw",
        ] {
            assert!(!is_own_hook(cmd), "{cmd}");
        }
    }

    #[test]
    fn hooks_with_special_exe_paths_roundtrip() {
        for raw in [
            "/Users/a b/bin/heavyweight",
            "/Users/o'hara/bin/heavyweight",
            "/Users/$USER/bin/heavyweight",
            "/Users/a\"b/bin/heavyweight",
            "/Users/a;b/bin/heavyweight",
        ] {
            let exe = Path::new(raw);
            let expected_prefix = format!("{} hook ", shell_quote_exe(raw));

            let mut claude = serde_json::json!({"model": "opus"});
            apply_claude_hooks(&mut claude, exe, true).unwrap();
            let stop_cmd = claude["hooks"]["Stop"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert!(stop_cmd.starts_with(&expected_prefix), "{stop_cmd}");
            assert!(is_own_hook(stop_cmd), "{stop_cmd}");
            apply_claude_hooks(&mut claude, exe, false).unwrap();
            assert!(claude.get("hooks").is_none());
            assert_eq!(claude["model"], "opus");

            let mut agy = serde_json::json!({"otro": {}});
            apply_agy_hooks(&mut agy, exe, true).unwrap();
            let agy_cmd = agy["heavyweight"]["Stop"][0]["command"].as_str().unwrap();
            assert!(agy_cmd.starts_with(&expected_prefix), "{agy_cmd}");
            assert!(is_own_hook(agy_cmd), "{agy_cmd}");
            apply_agy_hooks(&mut agy, exe, false).unwrap();
            assert!(agy.get("heavyweight").is_none());
            assert!(agy.get("otro").is_some());
        }
    }

    #[test]
    fn read_json_or_empty_handles_missing_invalid_and_dir() {
        let dir = std::env::temp_dir().join(format!("hw-hooks-json-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing.json");
        assert_eq!(read_json_or_empty(&missing).unwrap(), serde_json::json!({}));

        let invalid = dir.join("invalid.json");
        std::fs::write(&invalid, "{ roto").unwrap();
        assert!(read_json_or_empty(&invalid).is_err());

        assert!(read_json_or_empty(&dir).is_err());

        let target = dir.join("nested/settings.json");
        let value = serde_json::json!({"model": "opus"});
        write_json_atomic(&target, &value).unwrap();
        assert_eq!(read_json_or_empty(&target).unwrap(), value);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_replaces_vord_hooks_and_keeps_foreign() {
        let mut v: serde_json::Value = serde_json::from_str(
            r#"{"hooks":{
                "Stop":[
                    {"hooks":[{"type":"command","command":"/Applications/Vord.app/Contents/MacOS/vord hook stop","timeout":5}]},
                    {"hooks":[{"type":"command","command":"~/bin/hw-notify hook stop"}]}
                ],
                "PostToolUse":[{"matcher":"*","hooks":[
                    {"type":"command","command":"/Applications/Vord.app/Contents/MacOS/vord hook post-tool"},
                    {"type":"command","command":"python3 ~/hooks/hw.py hook post"}
                ]}]
            }}"#,
        )
        .unwrap();
        let exe = Path::new("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        apply_claude_hooks(&mut v, exe, true).unwrap();
        fn cmds(v: &serde_json::Value, ev: &str) -> Vec<String> {
            v["hooks"][ev]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["hooks"].as_array().unwrap().iter())
                .map(|h| h["command"].as_str().unwrap().to_string())
                .collect()
        }
        assert_eq!(
            cmds(&v, "Stop"),
            [
                "~/bin/hw-notify hook stop",
                "/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook stop"
            ]
        );
        assert_eq!(
            cmds(&v, "PostToolUse"),
            [
                "python3 ~/hooks/hw.py hook post",
                "/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook post-tool"
            ]
        );
        assert!(!v.to_string().contains("Vord.app"));
        // Desinstalar deja solo lo ajeno.
        apply_claude_hooks(&mut v, exe, false).unwrap();
        assert_eq!(cmds(&v, "Stop"), ["~/bin/hw-notify hook stop"]);
        assert_eq!(cmds(&v, "PostToolUse"), ["python3 ~/hooks/hw.py hook post"]);
        assert!(v["hooks"].get("UserPromptSubmit").is_none());
    }

    #[test]
    fn own_log_targets() {
        for t in [
            "hw_core::paths",
            "hw_term::reactor",
            "hw_render",
            "hw_ui::app",
            "heavyweight",
            "heavyweight::cli",
        ] {
            assert!(is_own_target(t), "{t}");
        }
        for t in [
            "winit::platform",
            "alacritty_terminal::term",
            "vord",
            "vordx",
            "heavyweightx",
            "hwx",
            "polling",
        ] {
            assert!(!is_own_target(t), "{t}");
        }
    }

    #[test]
    fn panic_record_format() {
        let ts = Duration::from_millis(1_700_000_000_042);
        assert_eq!(
            panic_record(
                ts,
                Some("hw-reactor"),
                Some("crates/x.rs:3:7"),
                Some("boom")
            ),
            "1700000000.042 ERROR panic: hilo hw-reactor en crates/x.rs:3:7: boom\n"
        );
        assert_eq!(
            panic_record(ts, None, None, None),
            "1700000000.042 ERROR panic: hilo sin nombre en ubicación desconocida: (sin mensaje)\n"
        );
    }

    #[test]
    fn arg_helpers() {
        let a: Vec<String> = ["--pane", "4", "hola", "mundo", "--x=1"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(flag(&a, "--pane").as_deref(), Some("4"));
        assert_eq!(positional(&a), vec!["hola", "mundo"]);
    }
}
