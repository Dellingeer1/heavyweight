use std::io::Read;
use std::time::Duration;

use hw_core::ipc::{Request, Response};

pub(crate) const HELP: &str = "\
hw task — tareas para los agentes

USO:
  hw task pr [--title TÍTULO] [--body TEXTO | --body-file ARCHIVO] [--pane N]
      Sube la rama y abre el PR en borrador, o solo sube los commits nuevos si la tarea ya tiene uno.
  hw task done [--summary TEXTO] [--pane N]
      Corre las verificaciones aprobadas del proyecto y marca la tarea «para revisar» si pasan.
      Espera hasta 90 s; si siguen en marcha, repite el comando para esperar el resultado.
  hw task propose --what TEXTO [--how TEXTO] [--criterion TEXTO]… [--pane N]
      Entrega la propuesta del refinador. Solo sirve para el refinador de una tarea pendiente y no cambia la descripción hasta que la persona la acepte.
  hw task new --title TÍTULO [--description TEXTO | --description-file ARCHIVO] [--launch] [--worktree | --no-worktree] [--type idea|feature|fix] [--link URL] [--profile NOMBRE] [--pane N] [--json]
      Crea una tarea en el proyecto del pane (y con --launch la lanza).
  hw task list [--all] [--pane N] [--json]
      Lista las tareas abiertas del proyecto del pane (o todas con --all o sin pane).
  hw task show ID [--json]
      Muestra la ficha completa de una tarea.
  hw task wait ID [--timeout SEG] [--json]
      Responde cuando la tarea queda para revisar, necesita input, queda en reposo o termina.

OPCIONES:
  --title TÍTULO         Título del PR o de la tarea
  --body TEXTO           Descripción del PR (solo en pr)
  --body-file ARCHIVO    Lee la descripción desde ARCHIVO, o desde la entrada estándar con - (solo en pr)
  --summary TEXTO        Resumen opcional al marcar la tarea para revisar (solo en done)
  --what TEXTO           Qué hacer (solo en propose)
  --how TEXTO            Cómo hacerlo (solo en propose)
  --criterion TEXTO      Criterio de aceptación; se puede repetir (solo en propose)
  --description TEXTO    Descripción de la tarea (solo en new)
  --description-file F   Lee la descripción desde F, o desde stdin con - (solo en new)
  --launch               Lanza el agente al crear la tarea (solo en new)
  --worktree             Crea un worktree para la tarea (solo en new)
  --no-worktree          No crea worktree (solo en new)
  --type TIPO            Tipo de la tarea: idea, feature o fix; si se omite, idea (solo en new)
  --link URL             Enlace asociado a la tarea (solo en new)
  --profile NOMBRE       Perfil de agente de la tarea (solo en new)
  --all                  Lista tareas de todos los proyectos (solo en list)
  --timeout SEG          Tiempo máximo de espera en segundos (solo en wait)
  --json                 Salida en JSON en una línea (new, list, show, wait)
  --pane N               Pane de la tarea (dentro de un pane de Heavyweight se deduce de HEAVYWEIGHT_PANE_ID)
  -h, --help             Muestra esta ayuda

CÓDIGOS DE SALIDA:
  0  listo
  1  error
  2  uso incorrecto
  3  tiempo agotado";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TaskCmd {
    Help,
    Pr {
        title: Option<String>,
        body: Option<String>,
        body_file: Option<String>,
        pane: Option<u64>,
    },
    Done {
        summary: Option<String>,
        pane: Option<u64>,
    },
    Propose {
        what: String,
        how: String,
        criteria: Vec<String>,
        pane: Option<u64>,
    },
}

pub(crate) fn parse(args: &[String]) -> Result<TaskCmd, String> {
    match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => Ok(TaskCmd::Help),
        Some("pr") => parse_pr(&args[1..]),
        Some("done") => parse_done(&args[1..]),
        Some("propose") => parse_propose(&args[1..]),
        Some(other) => Err(format!("subcomando desconocido: {other}")),
    }
}

pub(crate) fn parse_pane(raw: &str) -> Result<u64, String> {
    raw.trim()
        .parse::<u64>()
        .map_err(|_| "--pane debe ser un número".to_string())
}

pub(crate) fn next_value<'a>(
    args: &'a [String],
    index: &mut usize,
    opt: &str,
    inline: Option<&'a str>,
) -> Result<&'a str, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| format!("falta el valor de {opt}"))
}

fn parse_pr(args: &[String]) -> Result<TaskCmd, String> {
    let mut title = None;
    let mut body = None;
    let mut body_file = None;
    let mut pane = None;
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];
        if arg == "--help" || arg == "-h" {
            return Ok(TaskCmd::Help);
        }
        if arg.starts_with('-') && arg.len() > 1 {
            let (opt, inline) = match arg.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (arg.as_str(), None),
            };
            match opt {
                "--title" => {
                    title = Some(next_value(args, &mut i, opt, inline)?.to_string());
                }
                "--body" => {
                    body = Some(next_value(args, &mut i, opt, inline)?.to_string());
                }
                "--body-file" => {
                    body_file = Some(next_value(args, &mut i, opt, inline)?.to_string());
                }
                "--pane" => {
                    pane = Some(parse_pane(next_value(args, &mut i, opt, inline)?)?);
                }
                _ => return Err(format!("opción desconocida: {opt}")),
            }
        } else {
            return Err(format!("argumento inesperado: {arg}"));
        }
        i += 1;
    }

    if body.is_some() && body_file.is_some() {
        return Err("usa --body o --body-file, no ambos".to_string());
    }

    Ok(TaskCmd::Pr {
        title,
        body,
        body_file,
        pane,
    })
}

fn parse_done(args: &[String]) -> Result<TaskCmd, String> {
    let mut summary = None;
    let mut pane = None;
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];
        if arg == "--help" || arg == "-h" {
            return Ok(TaskCmd::Help);
        }
        if arg.starts_with('-') && arg.len() > 1 {
            let (opt, inline) = match arg.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (arg.as_str(), None),
            };
            match opt {
                "--summary" => {
                    summary = Some(next_value(args, &mut i, opt, inline)?.to_string());
                }
                "--pane" => {
                    pane = Some(parse_pane(next_value(args, &mut i, opt, inline)?)?);
                }
                _ => return Err(format!("opción desconocida: {opt}")),
            }
        } else {
            return Err(format!("argumento inesperado: {arg}"));
        }
        i += 1;
    }

    Ok(TaskCmd::Done { summary, pane })
}

fn parse_propose(args: &[String]) -> Result<TaskCmd, String> {
    let mut what = String::new();
    let mut how = String::new();
    let mut criteria = Vec::new();
    let mut pane = None;
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];
        if arg == "--help" || arg == "-h" {
            return Ok(TaskCmd::Help);
        }
        if arg.starts_with('-') && arg.len() > 1 {
            let (opt, inline) = match arg.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (arg.as_str(), None),
            };
            match opt {
                "--what" => what = next_value(args, &mut i, opt, inline)?.to_string(),
                "--how" => how = next_value(args, &mut i, opt, inline)?.to_string(),
                "--criterion" => {
                    criteria.push(next_value(args, &mut i, opt, inline)?.to_string());
                }
                "--pane" => {
                    pane = Some(parse_pane(next_value(args, &mut i, opt, inline)?)?);
                }
                _ => return Err(format!("opción desconocida: {opt}")),
            }
        } else {
            return Err(format!("argumento inesperado: {arg}"));
        }
        i += 1;
    }

    if what.trim().is_empty() {
        return Err("falta --what".to_string());
    }

    Ok(TaskCmd::Propose {
        what,
        how,
        criteria,
        pane,
    })
}

pub(crate) fn resolve_pane(pane: Option<u64>) -> Option<u64> {
    pane.or_else(|| hw_core::env::var("PANE_ID").and_then(|v| v.trim().parse::<u64>().ok()))
}

pub(crate) fn read_body_file(path: &str) -> std::io::Result<String> {
    if path == "-" {
        let mut content = String::new();
        std::io::stdin().read_to_string(&mut content)?;
        Ok(content)
    } else {
        std::fs::read_to_string(path)
    }
}

pub(crate) fn run(args: &[String]) -> i32 {
    if matches!(
        args.first().map(String::as_str),
        Some("new" | "list" | "show" | "wait")
    ) {
        if args[1..].iter().any(|a| a == "--help" || a == "-h") {
            println!("{HELP}");
            return 0;
        }
        return crate::task_delegate::run(args);
    }

    let cmd = match parse(args) {
        Ok(cmd) => cmd,
        Err(e) => {
            eprintln!("hw: {e}\n\n{HELP}");
            return 2;
        }
    };

    match cmd {
        TaskCmd::Help => {
            println!("{HELP}");
            0
        }
        TaskCmd::Pr {
            title,
            body,
            body_file,
            pane,
        } => {
            let Some(pane) = resolve_pane(pane) else {
                return crate::missing_pane();
            };
            let body = match body_file {
                Some(path) => match read_body_file(&path) {
                    Ok(content) => Some(content),
                    Err(e) => {
                        eprintln!("hw: no se pudo leer {path}: {e}");
                        return 1;
                    }
                },
                None => body,
            };
            let req = Request::TaskPr { pane, title, body };
            match crate::request(&req, Duration::from_secs(300)) {
                Ok(Response::Pr {
                    number,
                    url,
                    updated,
                    ..
                }) => {
                    if updated {
                        println!("PR #{number} actualizado con los commits nuevos: {url}");
                    } else {
                        println!("PR #{number} en borrador: {url}");
                    }
                    0
                }
                Ok(Response::Error { error, .. }) => {
                    eprintln!("hw: {error}");
                    1
                }
                Ok(_) => {
                    eprintln!("hw: respuesta inesperada");
                    1
                }
                Err(e) => {
                    eprintln!("hw: {e}");
                    1
                }
            }
        }
        TaskCmd::Done { summary, pane } => {
            let Some(pane) = resolve_pane(pane) else {
                return crate::missing_pane();
            };
            let req = Request::TaskDone { pane, summary };
            send(
                &req,
                Duration::from_secs(100),
                "Tarea entregada para revisar",
            )
        }
        TaskCmd::Propose {
            what,
            how,
            criteria,
            pane,
        } => {
            let Some(pane) = resolve_pane(pane) else {
                return crate::missing_pane();
            };
            let req = Request::TaskPropose {
                pane,
                what,
                how,
                criteria,
            };
            send(
                &req,
                Duration::from_secs(5),
                "Propuesta entregada: la persona la verá en la ficha de la tarea",
            )
        }
    }
}

fn success_message<'a>(message: Option<&'a str>, fallback: &'a str) -> &'a str {
    message
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(fallback)
}

fn send(req: &Request, timeout: Duration, success: &str) -> i32 {
    match crate::request(req, timeout) {
        Ok(Response::Ok { message, .. }) => {
            println!("{}", success_message(message.as_deref(), success));
            0
        }
        Ok(Response::Error { error, .. }) => {
            eprintln!("hw: {error}");
            1
        }
        Ok(_) => {
            eprintln!("hw: respuesta inesperada");
            1
        }
        Err(e) => {
            eprintln!("hw: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn ayuda_en_todas_sus_variantes() {
        for caso in [
            s(&[]),
            s(&["help"]),
            s(&["--help"]),
            s(&["-h"]),
            s(&["pr", "--help"]),
            s(&["pr", "-h"]),
            s(&["done", "--help"]),
            s(&["done", "-h"]),
            s(&["propose", "--help"]),
            s(&["propose", "-h"]),
        ] {
            assert_eq!(parse(&caso), Ok(TaskCmd::Help));
        }
        assert!(HELP.contains("HEAVYWEIGHT_PANE_ID"));
        assert!(HELP.contains("--body-file"));
        assert!(HELP.contains("para revisar"));
        assert!(HELP.contains("hw task propose --what"));
    }

    #[test]
    fn ayuda_de_done_explica_verificacion() {
        assert!(HELP.contains("verificaciones aprobadas"));
        assert!(HELP.contains("90 s"));
        assert!(HELP.contains("repite el comando"));
    }

    #[test]
    fn pr_sin_opciones() {
        assert_eq!(
            parse(&s(&["pr"])),
            Ok(TaskCmd::Pr {
                title: None,
                body: None,
                body_file: None,
                pane: None,
            })
        );
    }

    #[test]
    fn pr_con_todas_las_opciones_y_body() {
        assert_eq!(
            parse(&s(&[
                "pr",
                "--title",
                "Arregla foco",
                "--body",
                "Detalles del cambio",
                "--pane",
                "12",
            ])),
            Ok(TaskCmd::Pr {
                title: Some("Arregla foco".into()),
                body: Some("Detalles del cambio".into()),
                body_file: None,
                pane: Some(12),
            })
        );
    }

    #[test]
    fn pr_con_body_file_y_stdin() {
        assert_eq!(
            parse(&s(&["pr", "--body-file", "/tmp/pr.md", "--pane", "3"])),
            Ok(TaskCmd::Pr {
                title: None,
                body: None,
                body_file: Some("/tmp/pr.md".into()),
                pane: Some(3),
            })
        );
        assert_eq!(
            parse(&s(&["pr", "--body-file", "-"])),
            Ok(TaskCmd::Pr {
                title: None,
                body: None,
                body_file: Some("-".into()),
                pane: None,
            })
        );
    }

    #[test]
    fn done_sin_y_con_opciones() {
        assert_eq!(
            parse(&s(&["done"])),
            Ok(TaskCmd::Done {
                summary: None,
                pane: None,
            })
        );
        assert_eq!(
            parse(&s(&[
                "done",
                "--summary",
                "Listo para revisar",
                "--pane",
                "9"
            ])),
            Ok(TaskCmd::Done {
                summary: Some("Listo para revisar".into()),
                pane: Some(9),
            })
        );
    }

    #[test]
    fn opciones_con_signo_igual() {
        assert_eq!(
            parse(&s(&[
                "pr",
                "--title=Título=con igual",
                "--body=Cuerpo",
                "--pane=42",
            ])),
            Ok(TaskCmd::Pr {
                title: Some("Título=con igual".into()),
                body: Some("Cuerpo".into()),
                body_file: None,
                pane: Some(42),
            })
        );
        assert_eq!(
            parse(&s(&["pr", "--body-file=-"])),
            Ok(TaskCmd::Pr {
                title: None,
                body: None,
                body_file: Some("-".into()),
                pane: None,
            })
        );
        assert_eq!(
            parse(&s(&["done", "--summary=Hecho", "--pane=7"])),
            Ok(TaskCmd::Done {
                summary: Some("Hecho".into()),
                pane: Some(7),
            })
        );
    }

    #[test]
    fn valor_que_empieza_con_doble_guion_se_acepta_tras_la_opcion() {
        assert_eq!(
            parse(&s(&["pr", "--title", "--help", "--body", "--pane"])),
            Ok(TaskCmd::Pr {
                title: Some("--help".into()),
                body: Some("--pane".into()),
                body_file: None,
                pane: None,
            })
        );
        assert_eq!(
            parse(&s(&["done", "--summary", "--done"])),
            Ok(TaskCmd::Done {
                summary: Some("--done".into()),
                pane: None,
            })
        );
    }

    #[test]
    fn valores_con_saltos_de_linea_y_comillas() {
        let cuerpo = "Primera línea\n\"cita doble\" y 'cita simple'\n- ítem final";
        assert_eq!(
            parse(&s(&["pr", "--title", "PR \"borrador\"", "--body", cuerpo])),
            Ok(TaskCmd::Pr {
                title: Some("PR \"borrador\"".into()),
                body: Some(cuerpo.into()),
                body_file: None,
                pane: None,
            })
        );
        let resumen = "Resumen:\n\"todo verde\"\n'sin pendientes'";
        assert_eq!(
            parse(&s(&["done", "--summary", resumen])),
            Ok(TaskCmd::Done {
                summary: Some(resumen.into()),
                pane: None,
            })
        );
    }

    #[test]
    fn errores_de_subcomando_opcion_y_argumento() {
        assert_eq!(
            parse(&s(&["crear"])),
            Err("subcomando desconocido: crear".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--desconocida"])),
            Err("opción desconocida: --desconocida".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--summary", "x"])),
            Err("opción desconocida: --summary".into())
        );
        assert_eq!(
            parse(&s(&["done", "--title=x"])),
            Err("opción desconocida: --title".into())
        );
        assert_eq!(
            parse(&s(&["pr", "suelto"])),
            Err("argumento inesperado: suelto".into())
        );
        assert_eq!(
            parse(&s(&["done", "extra"])),
            Err("argumento inesperado: extra".into())
        );
    }

    #[test]
    fn errores_de_valor_faltante_pane_y_conflicto_de_body() {
        assert_eq!(
            parse(&s(&["pr", "--title"])),
            Err("falta el valor de --title".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--body"])),
            Err("falta el valor de --body".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--body-file"])),
            Err("falta el valor de --body-file".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--pane"])),
            Err("falta el valor de --pane".into())
        );
        assert_eq!(
            parse(&s(&["done", "--summary"])),
            Err("falta el valor de --summary".into())
        );
        assert_eq!(
            parse(&s(&["done", "--pane"])),
            Err("falta el valor de --pane".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--pane", "abc"])),
            Err("--pane debe ser un número".into())
        );
        assert_eq!(
            parse(&s(&["done", "--pane=-1"])),
            Err("--pane debe ser un número".into())
        );
        assert_eq!(
            parse(&s(&["pr", "--body", "texto", "--body-file", "archivo.md"])),
            Err("usa --body o --body-file, no ambos".into())
        );
    }

    #[test]
    fn propose_con_una_o_todas_las_opciones() {
        assert_eq!(
            parse(&s(&["propose", "--what", "Agregar X"])),
            Ok(TaskCmd::Propose {
                what: "Agregar X".into(),
                how: String::new(),
                criteria: Vec::new(),
                pane: None,
            })
        );
        assert_eq!(
            parse(&s(&[
                "propose",
                "--criterion",
                "- uno",
                "--what=--que=x",
                "--criterion=dos",
                "--how",
                "- en a.rs\n- en b.rs",
                "--criterion",
                "--tres",
                "--pane=4",
            ])),
            Ok(TaskCmd::Propose {
                what: "--que=x".into(),
                how: "- en a.rs\n- en b.rs".into(),
                criteria: vec!["- uno".into(), "dos".into(), "--tres".into()],
                pane: Some(4),
            })
        );
    }

    #[test]
    fn errores_de_propose() {
        for (args, error) in [
            (vec!["propose"], "falta --what"),
            (vec!["propose", "--how", "x"], "falta --what"),
            (vec!["propose", "--what", " \n "], "falta --what"),
            (vec!["propose", "--what"], "falta el valor de --what"),
            (
                vec!["propose", "--what", "x", "--criterion"],
                "falta el valor de --criterion",
            ),
            (
                vec!["propose", "--what", "x", "--summary", "y"],
                "opción desconocida: --summary",
            ),
            (
                vec!["propose", "--what", "x", "suelto"],
                "argumento inesperado: suelto",
            ),
            (
                vec!["propose", "--what", "x", "--pane", "abc"],
                "--pane debe ser un número",
            ),
        ] {
            assert_eq!(parse(&s(&args)), Err(error.into()), "{args:?}");
        }
    }

    #[test]
    fn texto_de_exito_prefiere_message_no_vacio() {
        let fallback = "Tarea entregada para revisar";
        assert_eq!(success_message(None, fallback), fallback);
        assert_eq!(success_message(Some(""), fallback), fallback);
        assert_eq!(success_message(Some("  \t\n "), fallback), fallback);
        assert_eq!(
            success_message(Some("El cambio quedó en revisión"), fallback),
            "El cambio quedó en revisión"
        );
        assert_eq!(
            success_message(Some("  El cambio quedó en revisión\n"), fallback),
            "El cambio quedó en revisión"
        );
    }
}
