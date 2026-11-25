//! Enlaces en la terminal: qué destinos se abren con `⌘clic` y dónde hay una
//! URL en una línea de texto.

/// Esquemas que se abren con `⌘clic`. En un hipervínculo OSC 8 el programa elige
/// el destino y el texto visible puede ser otro (`file://`, `x-apple-…` o el
/// esquema de cualquier app instalada), así que solo se abren los de la web y
/// el correo.
const OPENABLE: [&str; 3] = ["http", "https", "mailto"];

/// Largo máximo del destino que se muestra en el tooltip.
const MAX_TIP_CHARS: usize = 200;

/// Esquema de una URI en minúsculas, si tiene uno válido (RFC 3986: una letra
/// y luego letras, dígitos, `+`, `-` o `.`).
pub fn scheme(uri: &str) -> Option<String> {
    let (s, _) = uri.split_once(':')?;
    let mut chars = s.chars();
    if !chars.next()?.is_ascii_alphabetic() {
        return None;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return None;
    }
    Some(s.to_ascii_lowercase())
}

/// `true` si `⌘clic` puede abrir `uri`.
pub fn openable(uri: &str) -> bool {
    scheme(uri).is_some_and(|s| OPENABLE.contains(&s.as_str()))
}

/// Texto del tooltip de un hipervínculo: su destino real, recortado, y un aviso
/// si no se va a abrir.
pub fn tooltip(uri: &str) -> String {
    let mut tip: String = uri.chars().take(MAX_TIP_CHARS).collect();
    if uri.chars().count() > MAX_TIP_CHARS {
        tip.push('…');
    }
    if !openable(uri) {
        tip.push_str(" (no se abre)");
    }
    tip
}

/// URL `http(s)://` que contiene la columna `col` de `line`. `line` tiene un
/// carácter por columna, como la fila de la grilla.
pub fn url_at(line: &str, col: usize) -> Option<&str> {
    for start in ["https://", "http://"] {
        let mut from = 0;
        while let Some(i) = line[from..].find(start).map(|i| i + from) {
            let end = line[i..]
                .find(|c: char| c.is_whitespace() || "\"'<>`".contains(c))
                .map_or(line.len(), |e| e + i);
            let ci = line[..i].chars().count();
            let ce = line[..end].chars().count();
            if col >= ci && col < ce {
                return Some(line[i..end].trim_end_matches(['.', ',', ')', ']', ';', ':']));
            }
            from = end.max(i + 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_are_openable() {
        for ok in [
            "https://example.com",
            "HTTP://example.com",
            "mailto:yo@example.com",
        ] {
            assert!(openable(ok), "{ok}");
        }
        for bad in [
            "file:///etc/passwd",
            "x-apple.systempreferences:com.apple.preference.security",
            "vscode://file/tmp/x",
            "javascript:alert(1)",
            " https://example.com",
            "https//example.com",
            "/tmp/archivo",
            "",
        ] {
            assert!(!openable(bad), "{bad}");
        }
    }

    #[test]
    fn scheme_rules() {
        assert_eq!(scheme("Git+SSH://h/r").as_deref(), Some("git+ssh"));
        assert_eq!(scheme("1http://x"), None);
        assert_eq!(scheme("sin-esquema"), None);
    }

    #[test]
    fn tooltip_marks_blocked_and_truncates() {
        assert_eq!(tooltip("https://a.b/c"), "https://a.b/c");
        assert_eq!(tooltip("file:///tmp/x"), "file:///tmp/x (no se abre)");
        let long = format!("https://a.b/{}", "x".repeat(300));
        let tip = tooltip(&long);
        assert_eq!(tip.chars().count(), MAX_TIP_CHARS + 1);
        assert!(tip.ends_with('…'));
    }

    #[test]
    fn finds_url_under_column() {
        let line = "ver https://example.com/a?b=1. y (http://x.io) fin";
        assert_eq!(url_at(line, 4), Some("https://example.com/a?b=1"));
        assert_eq!(url_at(line, 20), Some("https://example.com/a?b=1"));
        assert_eq!(url_at(line, 3), None);
        assert_eq!(url_at(line, 36), Some("http://x.io"));
        assert_eq!(url_at(line, 47), None);
        // Columnas con caracteres de más de un byte antes de la URL.
        assert_eq!(url_at("ñandú https://a.b", 6), Some("https://a.b"));
    }
}
