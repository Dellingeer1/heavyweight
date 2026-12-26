use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::reviewer::Importance;

pub const MAX_NOTE_CHARS: usize = 4000;
pub(crate) const MAX_QUOTE_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteSide {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewNote {
    pub id: u64,
    pub path: String,
    pub side: NoteSide,
    pub line: u32,
    #[serde(default)]
    pub quote: String,
    pub text: String,
    #[serde(default)]
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<Importance>,
}

fn sanitize_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\t' || c == '\n' {
            out.push(' ');
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn sanitize_quote(s: &str) -> String {
    let first = s.split('\n').next().unwrap_or("");
    let mut out = String::with_capacity(first.len());
    for c in first.chars() {
        if c == '\t' {
            out.push(' ');
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out.trim().to_string()
}

fn sanitize_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\n' {
            out.push('\n');
        } else if c == '\t' {
            out.push(' ');
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn append_numbered_notes(out: &mut String, notes: &[&ReviewNote]) {
    for (idx, note) in notes.iter().enumerate() {
        out.push_str("\n\n");
        let path = sanitize_path(&note.path);
        let side = match note.side {
            NoteSide::Old => " (versión anterior)",
            NoteSide::New => "",
        };
        let _ = write!(out, "{}. {}, línea {}{}:", idx + 1, path, note.line, side);

        let quote = sanitize_quote(&note.quote);
        if !quote.is_empty() {
            out.push_str("\n   > ");
            out.push_str(&quote);
        }

        let text = sanitize_text(&note.text);
        for line in text.lines() {
            out.push('\n');
            if !line.is_empty() {
                out.push_str("   ");
                out.push_str(line);
            }
        }
    }
}

pub fn notes_message(notes: &[&ReviewNote]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }

    let mut out = String::from(if notes.len() == 1 {
        "Revisé los cambios y dejé este comentario. Aplícalo si corresponde y, si no estás de acuerdo, dímelo antes de cambiarlo."
    } else {
        "Revisé los cambios y dejé estos comentarios. Aplica lo que corresponda y, si no estás de acuerdo con alguno, dímelo antes de cambiarlo."
    });

    append_numbered_notes(&mut out, notes);

    Some(out)
}

pub fn reviewer_message(notes: &[&ReviewNote], head: &str) -> Option<String> {
    if notes.is_empty() {
        return None;
    }

    let short: String = head.trim().chars().take(7).collect();
    let subject = if short.is_empty() {
        "el cambio".to_string()
    } else {
        format!("el commit {short}")
    };
    let mut out = if notes.len() == 1 {
        format!(
            "Otro agente revisó {subject} y dejó este comentario importante. Corrígelo o, si no estás de acuerdo, explica por qué."
        )
    } else {
        format!(
            "Otro agente revisó {subject} y dejó estos comentarios importantes. Corrige cada uno o, si no estás de acuerdo con alguno, explica por qué."
        )
    };

    append_numbered_notes(&mut out, notes);
    out.push_str(
        "\n\nAl terminar, repite los pasos de entrega de la tarea. Aunque no cambies nada, ejecuta hw task done.",
    );

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nota(id: u64, path: &str, side: NoteSide, line: u32, quote: &str, text: &str) -> ReviewNote {
        ReviewNote {
            id,
            path: path.into(),
            side,
            line,
            quote: quote.into(),
            text: text.into(),
            created: 0,
            sent: None,
            reviewer: None,
        }
    }

    #[test]
    fn sin_comentarios_devuelve_none() {
        assert_eq!(notes_message(&[]), None);
    }

    #[test]
    fn mensaje_exacto_para_dos_comentarios() {
        let a = nota(
            1,
            "src/a.rs",
            NoteSide::New,
            12,
            "let x = 1;",
            "Cambia el nombre.",
        );
        let b = nota(
            2,
            "src/b.rs",
            NoteSide::Old,
            3,
            "quita();",
            "¿Por qué se quitó?\nSegunda línea del comentario.",
        );
        let expected = "\
Revisé los cambios y dejé estos comentarios. Aplica lo que corresponda y, si no estás de acuerdo con alguno, dímelo antes de cambiarlo.

1. src/a.rs, línea 12:
   > let x = 1;
   Cambia el nombre.

2. src/b.rs, línea 3 (versión anterior):
   > quita();
   ¿Por qué se quitó?
   Segunda línea del comentario.";
        assert_eq!(notes_message(&[&a, &b]).as_deref(), Some(expected));
    }

    #[test]
    fn mensaje_exacto_para_un_solo_comentario() {
        let a = nota(
            1,
            "src/a.rs",
            NoteSide::New,
            5,
            "foo();",
            "Primer párrafo.\n\nSegundo párrafo.",
        );
        let expected = "\
Revisé los cambios y dejé este comentario. Aplícalo si corresponde y, si no estás de acuerdo, dímelo antes de cambiarlo.

1. src/a.rs, línea 5:
   > foo();
   Primer párrafo.

   Segundo párrafo.";
        assert_eq!(notes_message(&[&a]).as_deref(), Some(expected));
    }

    #[test]
    fn elimina_esc_y_otros_controles() {
        let a = nota(
            1,
            "src/\x1ba\t\nb\x07.rs",
            NoteSide::New,
            8,
            "\x1b\tlet\x00 x\r = 1;",
            "linea\t1\x1b\x07\r\nlinea\x7f 2",
        );
        let expected = "\
Revisé los cambios y dejé este comentario. Aplícalo si corresponde y, si no estás de acuerdo, dímelo antes de cambiarlo.

1. src/a  b.rs, línea 8:
   > let x = 1;
   linea 1
   linea 2";
        assert_eq!(notes_message(&[&a]).as_deref(), Some(expected));
    }

    #[test]
    fn cita_vacia_se_omite_y_cita_multilinea_usa_solo_primera_linea() {
        let sin_cita = nota(1, "src/a.rs", NoteSide::New, 1, "   \t\x1b  ", "Sin cita.");
        let multilinea = nota(
            2,
            "src/b.rs",
            NoteSide::New,
            2,
            "  primera línea \t \nsegunda línea\ntercera",
            "Con cita.",
        );
        let expected = "\
Revisé los cambios y dejé estos comentarios. Aplica lo que corresponda y, si no estás de acuerdo con alguno, dímelo antes de cambiarlo.

1. src/a.rs, línea 1:
   Sin cita.

2. src/b.rs, línea 2:
   > primera línea
   Con cita.";
        assert_eq!(
            notes_message(&[&sin_cita, &multilinea]).as_deref(),
            Some(expected)
        );
    }

    #[test]
    fn reviewer_message_sin_comentarios_devuelve_none() {
        assert_eq!(reviewer_message(&[], "abc1234567890"), None);
        assert_eq!(reviewer_message(&[], ""), None);
    }

    #[test]
    fn reviewer_message_exacto_para_un_comentario() {
        let mut a = nota(
            1,
            "src/a.rs",
            NoteSide::New,
            5,
            "foo();",
            "Falta validar el caso vacío.",
        );
        a.reviewer = Some(Importance::Important);
        let expected = "\
Otro agente revisó el commit abc1234 y dejó este comentario importante. Corrígelo o, si no estás de acuerdo, explica por qué.

1. src/a.rs, línea 5:
   > foo();
   Falta validar el caso vacío.

Al terminar, repite los pasos de entrega de la tarea. Aunque no cambies nada, ejecuta hw task done.";
        assert_eq!(
            reviewer_message(&[&a], "abc1234567890").as_deref(),
            Some(expected)
        );
    }

    #[test]
    fn reviewer_message_exacto_para_varios_comentarios() {
        let mut a = nota(
            1,
            "src/a.rs",
            NoteSide::New,
            12,
            "let x = 1;",
            "Posible desbordamiento.",
        );
        a.reviewer = Some(Importance::Important);
        let mut b = nota(
            2,
            "src/b.rs",
            NoteSide::New,
            3,
            "guardar();",
            "No maneja el error.\nPuede perder datos.",
        );
        b.reviewer = Some(Importance::Important);
        let expected = "\
Otro agente revisó el commit abc1234 y dejó estos comentarios importantes. Corrige cada uno o, si no estás de acuerdo con alguno, explica por qué.

1. src/a.rs, línea 12:
   > let x = 1;
   Posible desbordamiento.

2. src/b.rs, línea 3:
   > guardar();
   No maneja el error.
   Puede perder datos.

Al terminar, repite los pasos de entrega de la tarea. Aunque no cambies nada, ejecuta hw task done.";
        assert_eq!(
            reviewer_message(&[&a, &b], "abc1234def").as_deref(),
            Some(expected)
        );
    }

    #[test]
    fn reviewer_message_con_head_vacio() {
        let a = nota(1, "src/a.rs", NoteSide::New, 5, "foo();", "Un detalle.");
        let b = nota(2, "src/b.rs", NoteSide::New, 9, "", "Otro detalle.");

        let uno = "\
Otro agente revisó el cambio y dejó este comentario importante. Corrígelo o, si no estás de acuerdo, explica por qué.

1. src/a.rs, línea 5:
   > foo();
   Un detalle.

Al terminar, repite los pasos de entrega de la tarea. Aunque no cambies nada, ejecuta hw task done.";
        assert_eq!(reviewer_message(&[&a], "").as_deref(), Some(uno));
        assert_eq!(reviewer_message(&[&a], "   ").as_deref(), Some(uno));

        let varios = "\
Otro agente revisó el cambio y dejó estos comentarios importantes. Corrige cada uno o, si no estás de acuerdo con alguno, explica por qué.

1. src/a.rs, línea 5:
   > foo();
   Un detalle.

2. src/b.rs, línea 9:
   Otro detalle.

Al terminar, repite los pasos de entrega de la tarea. Aunque no cambies nada, ejecuta hw task done.";
        assert_eq!(reviewer_message(&[&a, &b], "").as_deref(), Some(varios));
    }

    #[test]
    fn review_note_serde_con_y_sin_reviewer() {
        let antigua: ReviewNote = serde_json::from_str(
            r#"{"id":1,"path":"src/a.rs","side":"new","line":4,"text":"hola"}"#,
        )
        .unwrap();
        assert_eq!(antigua.reviewer, None);
        assert!(
            !serde_json::to_string(&antigua)
                .unwrap()
                .contains("reviewer")
        );

        for importance in [Importance::Important, Importance::Minor] {
            let mut n = antigua.clone();
            n.reviewer = Some(importance);
            let json = serde_json::to_string(&n).unwrap();
            assert!(json.contains("\"reviewer\":"));
            assert_eq!(serde_json::from_str::<ReviewNote>(&json).unwrap(), n);
        }
    }
}
