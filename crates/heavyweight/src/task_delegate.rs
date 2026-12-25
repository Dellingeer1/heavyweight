use std::time::{Duration, Instant};

use hw_core::TaskKind;
use hw_core::ipc::{Request, Response, TaskEntry};

use crate::task_cli::{HELP, next_value, parse_pane, read_body_file, resolve_pane};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_WAIT_SECS: u64 = 86_400;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DelegateCmd {
    New {
        title: String,
        description: Option<String>,
        description_file: Option<String>,
        launch: bool,
        worktree: Option<bool>,
        link: Option<String>,
        profile: Option<String>,
        kind: Option<TaskKind>,
        pane: Option<u64>,
        json: bool,
    },
    List {
        all: bool,
        pane: Option<u64>,
        json: bool,
    },
    Show {
        id: u64,
        json: bool,
    },
    Wait {
        id: u64,
        timeout: Option<u64>,
        json: bool,
    },
}

pub(crate) fn parse(args: &[String]) -> Result<DelegateCmd, String> {
    match args.first().map(String::as_str) {
        Some("new") => parse_new(&args[1..]),
        Some("list") => parse_list(&args[1..]),
        Some("show") => parse_id_cmd(&args[1..], false),
        Some("wait") => parse_id_cmd(&args[1..], true),
        Some(other) => Err(format!("subcomando desconocido: {other}")),
        None => Err("subcomando desconocido: ".to_string()),
    }
}

fn walk_args(
    args: &[String],
    mut on_opt: impl FnMut(&str, Option<&str>, &mut usize) -> Result<(), String>,
    mut on_pos: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg.starts_with('-') && arg.len() > 1 {
            let (opt, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
            on_opt(opt, inline, &mut i)?;
        } else {
            on_pos(arg)?;
        }
        i += 1;
    }
    Ok(())
}

fn parse_new(args: &[String]) -> Result<DelegateCmd, String> {
    let (
        mut title,
        mut description,
        mut description_file,
        mut link,
        mut profile,
        mut kind,
        mut pane,
    ) = (None, None, None, None, None, None, None);
    let (mut launch, mut wt, mut no_wt, mut json) = (false, false, false, false);
    walk_args(
        args,
        |opt, inline, i| {
            let v = |i: &mut usize| next_value(args, i, opt, inline).map(str::to_string);
            match opt {
                "--title" => title = Some(v(i)?),
                "--description" => description = Some(v(i)?),
                "--description-file" => description_file = Some(v(i)?),
                "--link" => link = Some(v(i)?),
                "--profile" => {
                    let val = next_value(args, i, opt, inline)?.trim();
                    if val.is_empty() {
                        return Err("--profile necesita un nombre".to_string());
                    }
                    profile = Some(val.to_string());
                }
                "--type" => {
                    let val = next_value(args, i, opt, inline)?;
                    kind = Some(TaskKind::parse(val).ok_or("--type debe ser idea, feature o fix")?);
                }
                "--pane" => pane = Some(parse_pane(next_value(args, i, opt, inline)?)?),
                "--launch" if inline.is_none() => launch = true,
                "--worktree" if inline.is_none() => wt = true,
                "--no-worktree" if inline.is_none() => no_wt = true,
                "--json" if inline.is_none() => json = true,
                _ => return Err(format!("opción desconocida: {opt}")),
            }
            Ok(())
        },
        |arg| Err(format!("argumento inesperado: {arg}")),
    )?;
    if description.is_some() && description_file.is_some() {
        return Err("usa --description o --description-file, no ambos".to_string());
    }
    let worktree = match (wt, no_wt) {
        (true, true) => return Err("usa --worktree o --no-worktree, no ambos".to_string()),
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    };
    let Some(title) = title.filter(|t| !t.trim().is_empty()) else {
        return Err("falta --title".to_string());
    };
    Ok(DelegateCmd::New {
        title,
        description,
        description_file,
        launch,
        worktree,
        link,
        profile,
        kind,
        pane,
        json,
    })
}

fn parse_list(args: &[String]) -> Result<DelegateCmd, String> {
    let (mut all, mut pane, mut json) = (false, None, false);
    walk_args(
        args,
        |opt, inline, i| {
            match opt {
                "--pane" => pane = Some(parse_pane(next_value(args, i, opt, inline)?)?),
                "--all" if inline.is_none() => all = true,
                "--json" if inline.is_none() => json = true,
                _ => return Err(format!("opción desconocida: {opt}")),
            }
            Ok(())
        },
        |arg| Err(format!("argumento inesperado: {arg}")),
    )?;
    Ok(DelegateCmd::List { all, pane, json })
}

fn parse_id_cmd(args: &[String], allow_timeout: bool) -> Result<DelegateCmd, String> {
    let (mut id, mut timeout, mut json) = (None, None, false);
    walk_args(
        args,
        |opt, inline, i| {
            match opt {
                "--timeout" if allow_timeout => {
                    let raw = next_value(args, i, opt, inline)?;
                    let secs = raw
                        .trim()
                        .parse::<u64>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or("--timeout debe ser un número de segundos mayor que 0")?;
                    timeout = Some(secs);
                }
                "--json" if inline.is_none() => json = true,
                _ => return Err(format!("opción desconocida: {opt}")),
            }
            Ok(())
        },
        |arg| {
            if id.is_some() {
                return Err(format!("argumento inesperado: {arg}"));
            }
            let s = arg.trim();
            let parsed = s
                .strip_prefix('#')
                .unwrap_or(s)
                .parse::<u64>()
                .map_err(|_| "el id debe ser un número".to_string())?;
            id = Some(parsed);
            Ok(())
        },
    )?;
    let Some(id) = id else {
        return Err("falta el id de la tarea".to_string());
    };
    Ok(if allow_timeout {
        DelegateCmd::Wait { id, timeout, json }
    } else {
        DelegateCmd::Show { id, json }
    })
}

fn new_text(task: &TaskEntry, launched: bool) -> String {
    let extra = if launched { " y lanzada" } else { "" };
    format!("Tarea {} creada{extra}: {}", task.id, task.title)
}

fn list_text(tasks: &[TaskEntry]) -> String {
    if tasks.is_empty() {
        return "Sin tareas abiertas".to_string();
    }
    tasks
        .iter()
        .map(|t| {
            let pr = t.pr.map(|n| format!("#{n}")).unwrap_or_default();
            let kind = t.kind.map(TaskKind::id).unwrap_or_default();
            format!(
                "{:>4}  {:<16} {:<8} {:<6} {} · {}",
                t.id, t.state, kind, pr, t.project, t.title
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn entry_text(task: &TaskEntry, with_description: bool) -> String {
    let mut lines = vec![format!("Tarea {} · {}", task.id, task.state)];
    let mut add = |label: &str, val: Option<&str>| {
        if let Some(v) = val.filter(|s| !s.is_empty()) {
            lines.push(format!("{label}: {v}"));
        }
    };
    add("Título", Some(&task.title));
    add("Proyecto", Some(&task.project));
    add("Tipo", task.kind.map(TaskKind::id));
    add("Perfil", task.profile.as_deref());
    add("Rama", task.branch.as_deref());
    add("Carpeta", task.worktree.as_deref());
    match (task.pr, task.pr_url.as_deref().filter(|s| !s.is_empty())) {
        (Some(n), Some(url)) => add("PR", Some(&format!("#{n} {url}"))),
        (Some(n), None) => add("PR", Some(&format!("#{n}"))),
        (None, Some(url)) => add("PR", Some(url)),
        (None, None) => {}
    }
    add("Enlace", task.link.as_deref());
    add("Resumen", task.summary.as_deref());
    if with_description {
        add("Descripción", Some(&task.description));
    }
    lines.join("\n")
}

fn err_line(msg: &str) -> i32 {
    eprintln!("hw: {msg}");
    1
}

fn emit_response(
    res: Result<Response, String>,
    json: bool,
    fmt: impl FnOnce(&TaskEntry) -> String,
) -> i32 {
    let text = match res {
        Ok(Response::Task { task, .. }) if json => serde_json::to_string(&task).unwrap_or_default(),
        Ok(Response::Task { task, .. }) => fmt(&task),
        Ok(Response::Tasks { tasks, .. }) if json => {
            serde_json::to_string(&tasks).unwrap_or_default()
        }
        Ok(Response::Tasks { tasks, .. }) => list_text(&tasks),
        Ok(Response::Error { error, .. }) => return err_line(&error),
        Ok(_) => return err_line("respuesta inesperada"),
        Err(e) => return err_line(&e),
    };
    println!("{text}");
    0
}

pub(crate) fn run(args: &[String]) -> i32 {
    let cmd = match parse(args) {
        Ok(cmd) => cmd,
        Err(e) => {
            eprintln!("hw: {e}\n\n{HELP}");
            return 2;
        }
    };
    match cmd {
        DelegateCmd::New {
            title,
            description,
            description_file,
            launch,
            worktree,
            link,
            profile,
            kind,
            pane,
            json,
        } => {
            let Some(pane) = resolve_pane(pane) else {
                return crate::missing_pane();
            };
            let description = match description_file {
                Some(path) => match read_body_file(&path) {
                    Ok(content) => content,
                    Err(e) => return err_line(&format!("no se pudo leer {path}: {e}")),
                },
                None => description.unwrap_or_default(),
            };
            let req = Request::TaskNew {
                pane,
                title,
                description,
                launch,
                worktree,
                link,
                profile,
                kind,
            };
            emit_response(crate::request(&req, DEFAULT_TIMEOUT), json, |t| {
                new_text(t, launch)
            })
        }
        DelegateCmd::List { all, pane, json } => {
            let pane = resolve_pane(pane);
            let req = Request::TaskList {
                pane,
                all: all || pane.is_none(),
            };
            emit_response(crate::request(&req, DEFAULT_TIMEOUT), json, |_| {
                String::new()
            })
        }
        DelegateCmd::Show { id, json } => emit_response(
            crate::request(&Request::TaskShow { id }, DEFAULT_TIMEOUT),
            json,
            |t| entry_text(t, true),
        ),
        DelegateCmd::Wait { id, timeout, json } => {
            let secs = timeout.unwrap_or(DEFAULT_WAIT_SECS);
            let limit = Duration::from_secs(secs);
            let start = Instant::now();
            match crate::request(&Request::TaskWait { id }, limit) {
                Err(_) if start.elapsed() >= limit => {
                    eprintln!("hw: la tarea {id} sigue en curso tras {secs} s");
                    3
                }
                res => emit_response(res, json, |t| entry_text(t, false)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DelegateCmd::*;
    use super::*;

    fn s(cmd: &str) -> Vec<String> {
        cmd.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn formas_validas() {
        let new = |t: &str,
                   d: Option<&str>,
                   f: Option<&str>,
                   l,
                   w,
                   k: Option<&str>,
                   pr: Option<&str>,
                   p,
                   j| {
            New {
                title: t.into(),
                description: d.map(str::to_string),
                description_file: f.map(str::to_string),
                launch: l,
                worktree: w,
                link: k.map(str::to_string),
                profile: pr.map(str::to_string),
                kind: None,
                pane: p,
                json: j,
            }
        };
        let list = |all, pane, json| List { all, pane, json };
        let show = |id, json| Show { id, json };
        let wait = |id, timeout, json| Wait { id, timeout, json };
        let full = new(
            "A=B",
            Some("T"),
            None,
            true,
            Some(true),
            Some("u"),
            Some("rapido"),
            Some(7),
            true,
        );
        let casos = [
            (
                "new --title A",
                new("A", None, None, false, None, None, None, None, false),
            ),
            (
                "new --title=A=B --description=T --launch --worktree --link=u --profile=rapido --pane=7 --json",
                full,
            ),
            (
                "new --title T --profile rapido",
                new(
                    "T",
                    None,
                    None,
                    false,
                    None,
                    None,
                    Some("rapido"),
                    None,
                    false,
                ),
            ),
            (
                "new --title T --description-file=- --no-worktree",
                new(
                    "T",
                    None,
                    Some("-"),
                    false,
                    Some(false),
                    None,
                    None,
                    None,
                    false,
                ),
            ),
            ("list", list(false, None, false)),
            ("list --all --pane 3 --json", list(true, Some(3), true)),
            ("show 12", show(12, false)),
            ("show #12 --json", show(12, true)),
            ("wait 12", wait(12, None, false)),
            ("wait #12 --timeout=30 --json", wait(12, Some(30), true)),
        ];
        for (cmd, esperado) in casos {
            assert_eq!(parse(&s(cmd)), Ok(esperado), "{cmd}");
        }
    }

    #[test]
    fn tipo_de_la_tarea() {
        for (cmd, esperado) in [
            ("new --title T", None),
            ("new --title T --type idea", Some(TaskKind::Idea)),
            ("new --title T --type feature", Some(TaskKind::Feature)),
            ("new --title T --type=fix", Some(TaskKind::Fix)),
            ("new --title T --type FEATURE", Some(TaskKind::Feature)),
        ] {
            let Ok(New { kind, .. }) = parse(&s(cmd)) else {
                panic!("{cmd}");
            };
            assert_eq!(kind, esperado, "{cmd}");
        }
    }

    #[test]
    fn errores_de_parse() {
        let casos = [
            ("new", "falta --title"),
            (
                "new --title T --description a --description-file b",
                "usa --description o --description-file, no ambos",
            ),
            (
                "new --title T --worktree --no-worktree",
                "usa --worktree o --no-worktree, no ambos",
            ),
            ("show", "falta el id de la tarea"),
            ("wait --timeout 10", "falta el id de la tarea"),
            ("show abc", "el id debe ser un número"),
            ("wait #xyz", "el id debe ser un número"),
            (
                "wait 12 --timeout 0",
                "--timeout debe ser un número de segundos mayor que 0",
            ),
            ("list --pane abc", "--pane debe ser un número"),
            ("list --extra", "opción desconocida: --extra"),
            ("show 12 --json=1", "opción desconocida: --json"),
            ("show 12 13", "argumento inesperado: 13"),
            ("new --title", "falta el valor de --title"),
            ("new --title T --profile", "falta el valor de --profile"),
            ("new --title T --profile=", "--profile necesita un nombre"),
            ("list --profile rapido", "opción desconocida: --profile"),
            (
                "new --title T --type chore",
                "--type debe ser idea, feature o fix",
            ),
            (
                "new --title T --type=",
                "--type debe ser idea, feature o fix",
            ),
            ("new --title T --type", "falta el valor de --type"),
            ("list --type fix", "opción desconocida: --type"),
        ];
        for (cmd, error) in casos {
            assert_eq!(parse(&s(cmd)), Err(error.to_string()), "{cmd}");
        }
        let espacios: Vec<String> = ["new", "--title", "T", "--profile", "   "]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(
            parse(&espacios),
            Err("--profile necesita un nombre".to_string())
        );
    }

    #[test]
    fn salidas_de_texto() {
        let parse_entry = |j| serde_json::from_str::<TaskEntry>(j).unwrap();
        let completa = parse_entry(
            r#"{"id":12,"project":"heavyweight","title":"Delegar tareas","state":"para revisar","description":"Detalle completo","branch":"feat/delegate","worktree":"/tmp/wt/12","pr":45,"pr_url":"https://example.invalid/pr/45","summary":"Pruebas en verde","link":"https://example.invalid/issues/12","by_agent":true}"#,
        );
        let con_perfil = parse_entry(
            r#"{"id":12,"project":"heavyweight","title":"Delegar tareas","state":"para revisar","branch":"feat/delegate","profile":"rapido","kind":"feature"}"#,
        );
        let simple = parse_entry(r#"{"id":3,"project":"hw","title":"Otra","state":"en curso"}"#);
        let casos = [
            (
                new_text(&completa, false),
                "Tarea 12 creada: Delegar tareas",
            ),
            (
                new_text(&completa, true),
                "Tarea 12 creada y lanzada: Delegar tareas",
            ),
            (list_text(&[]), "Sin tareas abiertas"),
            (
                list_text(&[completa.clone(), simple.clone()]),
                "  12  para revisar              #45    heavyweight · Delegar tareas\n   3  en curso                         hw · Otra",
            ),
            (
                list_text(std::slice::from_ref(&con_perfil)),
                "  12  para revisar     feature         heavyweight · Delegar tareas",
            ),
            (
                entry_text(&completa, true),
                "Tarea 12 · para revisar\nTítulo: Delegar tareas\nProyecto: heavyweight\nRama: feat/delegate\nCarpeta: /tmp/wt/12\nPR: #45 https://example.invalid/pr/45\nEnlace: https://example.invalid/issues/12\nResumen: Pruebas en verde\nDescripción: Detalle completo",
            ),
            (
                entry_text(&con_perfil, true),
                "Tarea 12 · para revisar\nTítulo: Delegar tareas\nProyecto: heavyweight\nTipo: feature\nPerfil: rapido\nRama: feat/delegate",
            ),
            (
                entry_text(&simple, true),
                "Tarea 3 · en curso\nTítulo: Otra\nProyecto: hw",
            ),
        ];
        for (got, want) in casos {
            assert_eq!(got, want);
        }
        assert!(!entry_text(&completa, false).contains("Descripción:"));
    }
}
