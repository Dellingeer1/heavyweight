//! Títulos de tabs y agentes a partir del título de la terminal (OSC 0/2):
//! heurísticas puras, sin estado de la UI.

use std::path::Path;

use hw_core::agent::display_name;

/// Glifos de estado/spinner que anteponen los harnesses (Braille, asteriscos, puntos).
fn is_status_glyph(c: char) -> bool {
    matches!(
        c,
        '\u{2800}'
            ..='\u{28FF}'
                | '✳'
                | '✱'
                | '✽'
                | '✻'
                | '✶'
                | '✢'
                | '·'
                | '•'
                | '●'
                | '○'
                | '◉'
                | '◐'
                | '◓'
                | '◑'
                | '◒'
                | '✦'
                | '✧'
                | '★'
                | '☆'
                | '⏳'
                | '⌛'
                | '⚡'
                | '✨'
                | '▸'
                | '▶'
                | '❯'
                | '›'
                | '\u{FE0F}'
                | '\u{200D}'
    )
}

fn strip_leading_status(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || is_status_glyph(c))
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        if c.is_control() || c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_shell_or_path_title(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return true;
    }
    if t.starts_with('~') || t.starts_with('/') || t.starts_with("./") || t.starts_with("../") {
        return true;
    }
    if let Some((pre, _)) = t.split_once(':')
        && pre.contains('@')
        && !pre.contains(char::is_whitespace)
    {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "zsh" | "-zsh" | "bash" | "-bash" | "fish" | "-fish" | "sh" | "-sh" | "login" | "terminal"
    )
}

const HARNESS_PREFIXES: &[&str] = &[
    "claude code",
    "claude",
    "opencode",
    "open code",
    "oc",
    "antigravity cli",
    "antigravity",
    "agy",
    "openai codex",
    "codex cli",
    "codex",
    "cursor-agent",
    "cursor agent",
    "cursor",
    "github copilot",
    "copilot",
    "aider",
    "amp",
    "pi",
];

fn strip_harness_affixes(mut s: &str) -> &str {
    loop {
        let before = s;
        s = strip_leading_status(s).trim();
        let lower = s.to_ascii_lowercase();
        for &prefix in HARNESS_PREFIXES {
            if lower.starts_with(prefix) {
                let rest = &s[prefix.len()..];
                let rest_trimmed = rest.trim_start();
                for sep in ["|", "—", "–", "-", "·", ":"] {
                    if let Some(after) = rest_trimmed.strip_prefix(sep) {
                        // Evitar cortar palabras compuestas ("claude-code") o flags ("claude --resume").
                        let ok_sep = if sep == "-" {
                            rest.starts_with(char::is_whitespace)
                                && after.starts_with(char::is_whitespace)
                        } else {
                            sep == ":"
                                || sep == "|"
                                || rest.starts_with(char::is_whitespace)
                                || after.starts_with(char::is_whitespace)
                        };
                        if ok_sep {
                            s = strip_leading_status(after).trim();
                            break;
                        }
                    }
                }
            }
        }
        // También quitar sufijos tipo " — Claude Code" o " | OpenCode".
        let lower = s.to_ascii_lowercase();
        for &suffix in HARNESS_PREFIXES {
            if lower.ends_with(suffix) && s.len() > suffix.len() {
                let head = &s[..s.len() - suffix.len()];
                let head_trimmed = head.trim_end();
                for sep in ["|", "—", "–", "-", "·"] {
                    if let Some(before_sep) = head_trimmed.strip_suffix(sep) {
                        let ok_sep = sep == "|"
                            || head.ends_with(char::is_whitespace)
                            || before_sep.ends_with(char::is_whitespace);
                        if ok_sep {
                            s = before_sep.trim();
                            break;
                        }
                    }
                }
            }
        }
        if s == before {
            break;
        }
    }
    s
}

fn is_cli_invocation(cleaned: &str, agent_kind: &str) -> bool {
    let mut parts = cleaned.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(second) = parts.next() else {
        return false;
    };
    let f = first.to_ascii_lowercase();
    let is_agent_cmd = f == agent_kind.to_ascii_lowercase()
        || matches!(
            f.as_str(),
            "claude"
                | "agy"
                | "antigravity"
                | "opencode"
                | "codex"
                | "aider"
                | "amp"
                | "copilot"
                | "pi"
        );
    if is_agent_cmd && second.starts_with('-') {
        return true;
    }
    matches!(
        f.as_str(),
        "env" | "npx" | "bunx" | "node" | "python" | "python3"
    ) && cleaned
        .to_ascii_lowercase()
        .contains(&agent_kind.to_ascii_lowercase())
}

/// Extrae el título de chat útil emitido por un harness (vía OSC 0/2).
/// Devuelve `None` si el título es del shell, una ruta, un comando CLI, el
/// nombre genérico del harness o el nombre del directorio actual (para que la
/// pestaña muestre el nombre del harness como respaldo limpio).
pub fn agent_chat_title(
    agent_kind: &str,
    raw_title: &str,
    cwd: Option<&Path>,
    workspace_name: Option<&str>,
) -> Option<String> {
    let normalized = collapse_whitespace(raw_title);
    if is_shell_or_path_title(&normalized) || is_cli_invocation(&normalized, agent_kind) {
        return None;
    }
    let cleaned = strip_harness_affixes(&normalized);
    if cleaned.is_empty()
        || is_shell_or_path_title(cleaned)
        || is_cli_invocation(cleaned, agent_kind)
    {
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower == agent_kind.to_ascii_lowercase()
        || lower == display_name(agent_kind).to_ascii_lowercase()
        || HARNESS_PREFIXES.contains(&lower.as_str())
    {
        return None;
    }
    // Si solo muestra el nombre de la carpeta/proyecto (p. ej. Codex por defecto
    // o un título viejo de zsh), preferimos el nombre del harness.
    if let Some(dir) = cwd.and_then(|p| p.file_name()).and_then(|n| n.to_str())
        && lower == dir.to_ascii_lowercase()
    {
        return None;
    }
    if let Some(ws) = workspace_name
        && lower == ws.to_ascii_lowercase()
    {
        return None;
    }
    Some(cleaned.to_string())
}

/// Indica si `raw_title` parece provenir de un agente (y no del shell), para
/// limpiarlo cuando el agente sale y el shell no reescribe el título OSC.
pub fn is_agent_like_title(
    agent_kind: &str,
    raw_title: &str,
    cwd: Option<&Path>,
    workspace_name: Option<&str>,
) -> bool {
    let normalized = collapse_whitespace(raw_title);
    if is_shell_or_path_title(&normalized) {
        return false;
    }
    if let Some(dir) = cwd.and_then(|p| p.file_name()).and_then(|n| n.to_str())
        && normalized.eq_ignore_ascii_case(dir)
    {
        return false;
    }
    if let Some(ws) = workspace_name
        && normalized.eq_ignore_ascii_case(ws)
    {
        return false;
    }
    let _ = agent_kind;
    true
}

/// Limpia títulos típicos ("user@host:~/dir" → "dir", "✳ Claude Code" → "Claude Code").
pub fn clean_title(t: &str) -> String {
    let t = collapse_whitespace(t);
    let t = t.as_str();
    let t = strip_leading_status(t);
    let t = match t.rsplit_once(':') {
        Some((pre, path)) if pre.contains('@') && !pre.contains(char::is_whitespace) => path.trim(),
        _ => t,
    };
    let t = if t.starts_with('~') || t.starts_with('/') {
        t.trim_end_matches('/').rsplit('/').next().unwrap_or(t)
    } else {
        t
    };
    if t.is_empty() {
        "terminal".into()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(clean_title("dell@mac:~/Proyectos/finanzas"), "finanzas");
        assert_eq!(clean_title("✳ Claude Code"), "Claude Code");
        assert_eq!(clean_title("vim"), "vim");
        assert_eq!(clean_title("~"), "~");
        assert_eq!(
            clean_title("fix: user@email validation"),
            "fix: user@email validation"
        );
    }

    #[test]
    fn claude_chat_titles() {
        let cwd = Path::new("/Users/dev/Proyectos/vord");
        assert_eq!(
            agent_chat_title("claude", "✳ Claude Code", Some(cwd), Some("vord")),
            None
        );
        assert_eq!(
            agent_chat_title("claude", "✳ Refactor tab titles", Some(cwd), Some("vord")),
            Some("Refactor tab titles".into())
        );
        assert_eq!(
            agent_chat_title("claude", "⠂ Refactor tab titles", Some(cwd), Some("vord")),
            Some("Refactor tab titles".into())
        );
        assert_eq!(
            agent_chat_title("claude", "⠐ Refactor tab titles", Some(cwd), Some("vord")),
            Some("Refactor tab titles".into())
        );
        assert_eq!(
            agent_chat_title("claude", "claude --resume abc", Some(cwd), Some("vord")),
            None
        );
    }

    #[test]
    fn opencode_antigravity_and_codex_titles() {
        let cwd = Path::new("/Users/dev/Proyectos/vord");
        assert_eq!(
            agent_chat_title("opencode", "OpenCode", Some(cwd), Some("vord")),
            None
        );
        assert_eq!(
            agent_chat_title(
                "opencode",
                "OC | Fix auth race condition",
                Some(cwd),
                Some("vord")
            ),
            Some("Fix auth race condition".into())
        );
        assert_eq!(
            agent_chat_title(
                "antigravity",
                "Antigravity | Tab chat titles",
                Some(cwd),
                Some("vord")
            ),
            Some("Tab chat titles".into())
        );
        assert_eq!(
            agent_chat_title("antigravity", "agy", Some(cwd), Some("vord")),
            None
        );
        assert_eq!(
            agent_chat_title(
                "antigravity",
                "dell@mac:~/Proyectos/vord",
                Some(cwd),
                Some("vord")
            ),
            None
        );
        // Codex por defecto manda ["spinner", "project"] → igual al cwd/proyecto.
        assert_eq!(
            agent_chat_title("codex", "⠋ vord", Some(cwd), Some("vord")),
            None
        );
        // Codex con thread title configurado.
        assert_eq!(
            agent_chat_title("codex", "⠋ Add IPC rename command", Some(cwd), Some("vord")),
            Some("Add IPC rename command".into())
        );
        // Sufijo de harness se limpia también.
        assert_eq!(
            agent_chat_title(
                "claude",
                "Investigate Metal atlas — Claude Code",
                Some(cwd),
                Some("vord")
            ),
            Some("Investigate Metal atlas".into())
        );
    }

    #[test]
    fn agent_exit_title_detection() {
        let cwd = Path::new("/Users/dev/Proyectos/vord");
        assert!(is_agent_like_title(
            "claude",
            "✳ Refactor tab titles",
            Some(cwd),
            Some("vord")
        ));
        assert!(is_agent_like_title(
            "opencode",
            "OC | Fix login",
            Some(cwd),
            Some("vord")
        ));
        assert!(!is_agent_like_title(
            "claude",
            "dell@mac:~/Proyectos/vord",
            Some(cwd),
            Some("vord")
        ));
        assert!(!is_agent_like_title(
            "claude",
            "vord",
            Some(cwd),
            Some("vord")
        ));
    }
}
