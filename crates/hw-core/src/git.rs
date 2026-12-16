use std::path::{Path, PathBuf};

const MAX_SLUG_LEN: usize = 48;

fn fold_diacritic(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'A',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'O',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'Ñ' => 'N',
        'Ç' => 'C',
        other => other,
    }
}

fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036f}')
}

pub fn branch_slug(title: &str) -> String {
    let mut slug = String::with_capacity(title.len().min(MAX_SLUG_LEN));
    let mut pending_dash = false;

    for raw in title.chars() {
        if is_combining_mark(raw) {
            continue;
        }
        for lower in raw.to_lowercase() {
            let folded = fold_diacritic(lower);
            if folded.is_ascii_lowercase() || folded.is_ascii_digit() {
                if pending_dash && !slug.is_empty() {
                    slug.push('-');
                }
                pending_dash = false;
                slug.push(folded);
            } else if !slug.is_empty() {
                pending_dash = true;
            }
        }
    }

    if slug.len() > MAX_SLUG_LEN {
        let cut = if slug.as_bytes()[MAX_SLUG_LEN] == b'-' {
            MAX_SLUG_LEN
        } else if let Some(pos) = slug[..MAX_SLUG_LEN].rfind('-')
            && pos >= MAX_SLUG_LEN / 2
        {
            pos
        } else {
            MAX_SLUG_LEN
        };
        slug.truncate(cut);
        while slug.ends_with('-') {
            slug.pop();
        }
    }

    if slug.is_empty() {
        "tarea".to_string()
    } else {
        slug
    }
}

pub fn branch_name(title: &str) -> String {
    format!("hw/{}", branch_slug(title))
}

pub fn unique_branch(candidate: &str, existing: &[String]) -> String {
    if !existing.iter().any(|b| b == candidate) {
        return candidate.to_string();
    }
    let mut n = 2u32;
    loop {
        let next = format!("{candidate}-{n}");
        if !existing.iter().any(|b| b == &next) {
            return next;
        }
        n += 1;
    }
}

fn sanitize_path_segment(s: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_sep = false;
    let mut chars = s.chars().peekable();

    while let Some(raw) = chars.next() {
        if is_combining_mark(raw) {
            continue;
        }
        let c = fold_diacritic(raw);
        if c == '.' {
            if chars.peek() == Some(&'.') {
                while chars.peek() == Some(&'.') {
                    chars.next();
                }
                if !out.is_empty() && !prev_sep {
                    out.push('-');
                    prev_sep = true;
                }
            } else if !out.is_empty() {
                out.push('.');
                prev_sep = false;
            }
        } else if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
            prev_sep = false;
        } else if !out.is_empty() && !prev_sep {
            out.push('-');
            prev_sep = true;
        }
    }

    let trimmed = out.trim_matches(|c| c == '-' || c == '.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn worktree_path(worktrees_dir: &Path, project_name: &str, slug: &str) -> PathBuf {
    let project = sanitize_path_segment(project_name, "proyecto");
    let clean_slug = sanitize_path_segment(slug, "tarea");
    worktrees_dir.join(project).join(clean_slug)
}

pub fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

pub fn task_prompt(title: &str, description: &str) -> String {
    let title = title.trim();
    let desc = description.trim();
    if desc.is_empty() {
        title.to_string()
    } else {
        format!("{title}\n\n{desc}")
    }
}

pub fn agent_command(agent: &str, extra_args: &str, prompt: Option<&str>) -> Option<String> {
    if agent != "claude" {
        return None;
    }
    let mut cmd = String::from("claude");
    let extra = extra_args.trim();
    if !extra.is_empty() {
        cmd.push(' ');
        cmd.push_str(extra);
    }
    if let Some(p) = prompt {
        cmd.push(' ');
        cmd.push_str(&shell_quote(p));
    }
    Some(cmd)
}

pub fn fetch_args(remote: &str, branch: &str) -> Vec<String> {
    vec!["fetch".into(), remote.into(), branch.into()]
}

pub fn branch_list_args() -> Vec<String> {
    vec![
        "branch".into(),
        "--list".into(),
        "--format=%(refname:short)".into(),
    ]
}

pub fn worktree_add_args(branch: &str, path: &Path, base: &str) -> Vec<String> {
    vec![
        "worktree".into(),
        "add".into(),
        "--no-track".into(),
        "-b".into(),
        branch.into(),
        path.to_string_lossy().into_owned(),
        base.into(),
    ]
}

pub fn worktree_add_existing_args(path: &Path, branch: &str) -> Vec<String> {
    vec![
        "worktree".into(),
        "add".into(),
        path.to_string_lossy().into_owned(),
        branch.into(),
    ]
}

pub fn worktree_remove_args(path: &Path, force: bool) -> Vec<String> {
    let mut args = vec!["worktree".into(), "remove".into()];
    if force {
        args.push("--force".into());
    }
    args.push(path.to_string_lossy().into_owned());
    args
}

pub fn worktree_prune_args() -> Vec<String> {
    vec!["worktree".into(), "prune".into()]
}

pub fn push_args(remote: &str, branch: &str) -> Vec<String> {
    vec!["push".into(), "-u".into(), remote.into(), branch.into()]
}

pub fn status_porcelain_args() -> Vec<String> {
    vec!["status".into(), "--porcelain".into()]
}

pub fn ahead_count_args(base: &str) -> Vec<String> {
    vec!["rev-list".into(), "--count".into(), format!("{base}..HEAD")]
}

pub fn default_branch_args() -> Vec<String> {
    vec![
        "symbolic-ref".into(),
        "--short".into(),
        "refs/remotes/origin/HEAD".into(),
    ]
}

pub fn remote_url_args(remote: &str) -> Vec<String> {
    vec!["remote".into(), "get-url".into(), remote.into()]
}

pub fn gh_pr_create_args(base: &str, head: &str, title: &str, body: &str) -> Vec<String> {
    vec![
        "pr".into(),
        "create".into(),
        "--base".into(),
        base.into(),
        "--head".into(),
        head.into(),
        "--title".into(),
        title.into(),
        "--body".into(),
        body.into(),
    ]
}

pub fn has_changes(porcelain: &str) -> bool {
    !porcelain.trim().is_empty()
}

pub fn parse_branch_list(out: &str) -> Vec<String> {
    out.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn parse_count(out: &str) -> Option<u32> {
    out.trim().parse::<u32>().ok()
}

pub fn parse_default_branch(out: &str) -> Option<String> {
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.strip_prefix("refs/remotes/").unwrap_or(trimmed);
    match normalized.split_once('/') {
        Some((remote, branch)) if !remote.is_empty() && !branch.is_empty() => {
            Some(branch.to_string())
        }
        Some(_) => None,
        None => Some(normalized.to_string()),
    }
}

pub fn github_repo(remote_url: &str) -> Option<(String, String)> {
    let url = remote_url.trim();
    let rest = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.strip_prefix("https://github.com/"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, repo) = rest.split_once('/')?;
    if owner.is_empty()
        || repo.is_empty()
        || repo.contains('/')
        || owner.chars().any(char::is_whitespace)
        || repo.chars().any(char::is_whitespace)
    {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

fn encode_branch_ref(branch: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(branch.len());
    for byte in branch.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

pub fn compare_url(owner: &str, repo: &str, base: &str, branch: &str) -> String {
    format!(
        "https://github.com/{owner}/{repo}/compare/{}...{}?expand=1",
        encode_branch_ref(base),
        encode_branch_ref(branch)
    )
}

fn parse_pr_url_token(token: &str) -> Option<(u64, String)> {
    const PREFIX: &str = "https://github.com/";
    let rest = token.strip_prefix(PREFIX)?;
    let rest = rest.trim_end_matches('/');
    let mut parts = rest.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    let pull = parts.next()?;
    let num_str = parts.next()?;
    if parts.next().is_some()
        || owner.is_empty()
        || repo.is_empty()
        || pull != "pull"
        || num_str.is_empty()
        || !num_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let num = num_str.parse::<u64>().ok()?;
    Some((num, format!("{PREFIX}{owner}/{repo}/pull/{num}")))
}

pub fn parse_pr_url(gh_stdout: &str) -> Option<(u64, String)> {
    for line in gh_stdout.lines().rev() {
        for token in line.split_whitespace().rev() {
            if let Some(parsed) = parse_pr_url_token(token) {
                return Some(parsed);
            }
        }
    }
    None
}

pub fn parse_existing_pr_url(gh_stderr: &str) -> Option<(u64, String)> {
    if !gh_stderr.to_ascii_lowercase().contains("already exists") {
        return None;
    }
    parse_pr_url(gh_stderr)
}

pub fn worktree_dirty_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("modified or untracked files")
        || lower.contains("untracked files")
        || lower.contains("uncommitted changes")
}

pub fn worktree_missing_error(stderr: &str) -> bool {
    stderr
        .to_ascii_lowercase()
        .contains("is not a working tree")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_slug_normaliza_tildes_enie_y_simbolos() {
        assert_eq!(
            branch_slug("Corregir autenticación y diseño de pingüinos"),
            "corregir-autenticacion-y-diseno-de-pinguinos"
        );
        assert_eq!(branch_slug("ÁÉÍÓÚÜ Ñandú"), "aeiouu-nandu");
        assert_eq!(
            branch_slug("Cancio\u{0301}n de nin\u{0303}o"),
            "cancion-de-nino"
        );
        assert_eq!(branch_slug("  --Hola___Mundo!!  "), "hola-mundo");
        assert_eq!(branch_slug("🚀 Arreglar 🐛 bug #42"), "arreglar-bug-42");
    }

    #[test]
    fn branch_slug_vacio_o_solo_simbolos_devuelve_tarea() {
        assert_eq!(branch_slug(""), "tarea");
        assert_eq!(branch_slug("   "), "tarea");
        assert_eq!(branch_slug("!!! --- ???"), "tarea");
        assert_eq!(branch_slug("🚀🔥✨"), "tarea");
    }

    #[test]
    fn branch_slug_trunca_a_maximo_48_sin_guion_final() {
        let largo =
            "implementar soporte completo para creacion automatica de worktrees y pull requests";
        let slug = branch_slug(largo);
        assert!(slug.len() <= 48, "longitud {} > 48: {slug}", slug.len());
        assert!(!slug.ends_with('-'));
        assert!(!slug.starts_with('-'));
        assert_eq!(slug, "implementar-soporte-completo-para-creacion");

        let palabra_larga = "a".repeat(60);
        let slug_largo = branch_slug(&palabra_larga);
        assert_eq!(slug_largo.len(), 48);
        assert_eq!(slug_largo, "a".repeat(48));

        let justo_con_guion = format!("{}-extra", "b".repeat(47));
        let slug_guion = branch_slug(&justo_con_guion);
        assert_eq!(slug_guion, "b".repeat(47));
        assert!(!slug_guion.ends_with('-'));

        let limite_exacto = format!("{}-extra", "c".repeat(48));
        assert_eq!(branch_slug(&limite_exacto), "c".repeat(48));
    }

    #[test]
    fn branch_name_y_unique_branch() {
        assert_eq!(branch_name("Arreglar menú"), "hw/arreglar-menu");
        assert_eq!(branch_name("???"), "hw/tarea");

        let existing: Vec<String> = vec!["hw/fix".into(), "hw/fix-2".into(), "hw/otro".into()];
        assert_eq!(unique_branch("hw/nueva", &existing), "hw/nueva");
        assert_eq!(unique_branch("hw/fix", &existing), "hw/fix-3");
        assert_eq!(unique_branch("hw/otro", &existing), "hw/otro-2");
    }

    #[test]
    fn worktree_path_limpia_proyecto_y_evita_rutas_peligrosas() {
        let base = Path::new("/Users/test/heavyweight-worktrees");
        assert_eq!(
            worktree_path(base, "heavyweight", "arreglar-bug"),
            PathBuf::from("/Users/test/heavyweight-worktrees/heavyweight/arreglar-bug")
        );
        assert_eq!(
            worktree_path(base, "mi_app.v2", "tarea-1"),
            PathBuf::from("/Users/test/heavyweight-worktrees/mi_app.v2/tarea-1")
        );
        assert_eq!(
            worktree_path(base, "../secreto/repo", "fix"),
            PathBuf::from("/Users/test/heavyweight-worktrees/secreto-repo/fix")
        );
        assert_eq!(
            worktree_path(base, "a/b..c", "slug"),
            PathBuf::from("/Users/test/heavyweight-worktrees/a-b-c/slug")
        );
        assert_eq!(
            worktree_path(base, "..", "slug"),
            PathBuf::from("/Users/test/heavyweight-worktrees/proyecto/slug")
        );
        assert_eq!(
            worktree_path(base, "/", "../escape"),
            PathBuf::from("/Users/test/heavyweight-worktrees/proyecto/escape")
        );
        assert_eq!(
            worktree_path(base, "", ".."),
            PathBuf::from("/Users/test/heavyweight-worktrees/proyecto/tarea")
        );
    }

    #[test]
    fn shell_quote_escapa_comillas_y_metacaracteres() {
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("hola mundo"), "'hola mundo'");
        assert_eq!(shell_quote("it's ok"), "'it'\\''s ok'");
        assert_eq!(shell_quote("'"), "''\\'''");
        assert_eq!(shell_quote("a; rm -rf /"), "'a; rm -rf /'");
        assert_eq!(
            shell_quote("$(whoami) `id` $HOME"),
            "'$(whoami) `id` $HOME'"
        );
        assert_eq!(shell_quote("linea 1\nlinea 2"), "'linea 1\nlinea 2'");
    }

    #[test]
    fn task_prompt_combina_titulo_y_descripcion() {
        assert_eq!(task_prompt("Arreglar login", ""), "Arreglar login");
        assert_eq!(task_prompt("Arreglar login", "   \n\t  "), "Arreglar login");
        assert_eq!(
            task_prompt(
                "  Arreglar login ",
                "  El token expira pronto.\n\nRevisar refresh.  "
            ),
            "Arreglar login\n\nEl token expira pronto.\n\nRevisar refresh."
        );
    }

    #[test]
    fn agent_command_soporta_claude_y_cita_prompt() {
        assert_eq!(
            agent_command("claude", "--model opus", Some("Arreglar bug")),
            Some("claude --model opus 'Arreglar bug'".into())
        );
        assert_eq!(
            agent_command("claude", "", Some("Arreglar bug")),
            Some("claude 'Arreglar bug'".into())
        );
        assert_eq!(
            agent_command("claude", "   ", Some("it's $(rm -rf /); echo ok\nlinea 2")),
            Some("claude 'it'\\''s $(rm -rf /); echo ok\nlinea 2'".into())
        );
        assert_eq!(
            agent_command("claude", "--model opus", None),
            Some("claude --model opus".into())
        );
        assert_eq!(agent_command("claude", "", None), Some("claude".into()));
        assert_eq!(agent_command("codex", "--model o3", Some("hola")), None);
        assert_eq!(agent_command("", "", None), None);
    }

    #[test]
    fn constructores_de_argumentos_git_y_gh() {
        assert_eq!(fetch_args("origin", "main"), ["fetch", "origin", "main"]);
        assert_eq!(
            branch_list_args(),
            ["branch", "--list", "--format=%(refname:short)"]
        );
        assert_eq!(
            worktree_add_args("hw/fix", Path::new("/tmp/wt/fix"), "origin/main"),
            [
                "worktree",
                "add",
                "--no-track",
                "-b",
                "hw/fix",
                "/tmp/wt/fix",
                "origin/main",
            ]
        );
        assert_eq!(
            worktree_add_existing_args(Path::new("/tmp/wt/fix"), "hw/fix"),
            ["worktree", "add", "/tmp/wt/fix", "hw/fix"]
        );
        assert_eq!(
            worktree_remove_args(Path::new("/tmp/wt/fix"), false),
            ["worktree", "remove", "/tmp/wt/fix"]
        );
        assert_eq!(
            worktree_remove_args(Path::new("/tmp/wt/fix"), true),
            ["worktree", "remove", "--force", "/tmp/wt/fix"]
        );
        assert_eq!(worktree_prune_args(), ["worktree", "prune"]);
        assert_eq!(
            push_args("origin", "hw/fix"),
            ["push", "-u", "origin", "hw/fix"]
        );
        assert_eq!(status_porcelain_args(), ["status", "--porcelain"]);
        assert_eq!(
            ahead_count_args("origin/main"),
            ["rev-list", "--count", "origin/main..HEAD"]
        );
        assert_eq!(
            default_branch_args(),
            ["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]
        );
        assert_eq!(remote_url_args("origin"), ["remote", "get-url", "origin"]);
        assert_eq!(
            gh_pr_create_args("main", "hw/fix", "Arreglar bug", "Detalle del cambio"),
            [
                "pr",
                "create",
                "--base",
                "main",
                "--head",
                "hw/fix",
                "--title",
                "Arreglar bug",
                "--body",
                "Detalle del cambio",
            ]
        );
    }

    #[test]
    fn lectores_de_estado_conteo_y_rama_por_defecto() {
        assert!(!has_changes(""));
        assert!(!has_changes("  \n\t\n"));
        assert!(has_changes(" M crates/hw-core/src/lib.rs\n"));
        assert!(has_changes("?? nuevo.rs\n"));

        assert_eq!(parse_count("0\n"), Some(0));
        assert_eq!(parse_count("  15 \n"), Some(15));
        assert_eq!(parse_count(""), None);
        assert_eq!(parse_count("-1"), None);
        assert_eq!(parse_count("abc"), None);

        assert_eq!(parse_default_branch("origin/main\n"), Some("main".into()));
        assert_eq!(
            parse_default_branch("upstream/release/v2\n"),
            Some("release/v2".into())
        );
        assert_eq!(
            parse_default_branch("refs/remotes/origin/develop\n"),
            Some("develop".into())
        );
        assert_eq!(parse_default_branch("main"), Some("main".into()));
        assert_eq!(parse_default_branch(""), None);
        assert_eq!(parse_default_branch("origin/"), None);
        assert_eq!(parse_default_branch("/main"), None);
    }

    #[test]
    fn parse_branch_list_devuelve_ramas_sin_vacias() {
        assert_eq!(parse_branch_list(""), Vec::<String>::new());
        assert_eq!(parse_branch_list("  \n\t\r\n  "), Vec::<String>::new());
        assert_eq!(
            parse_branch_list("main\nhw/arreglar-bug\n\n  hw/otra  \r\n"),
            vec!["main", "hw/arreglar-bug", "hw/otra"]
        );
    }

    #[test]
    fn github_repo_parsea_tres_formatos_y_rechaza_otros_hosts() {
        assert_eq!(
            github_repo("git@github.com:acme/heavyweight.git"),
            Some(("acme".into(), "heavyweight".into()))
        );
        assert_eq!(
            github_repo("git@github.com:acme/heavyweight\n"),
            Some(("acme".into(), "heavyweight".into()))
        );
        assert_eq!(
            github_repo("https://github.com/acme/heavyweight.git"),
            Some(("acme".into(), "heavyweight".into()))
        );
        assert_eq!(
            github_repo("https://github.com/acme/heavyweight"),
            Some(("acme".into(), "heavyweight".into()))
        );
        assert_eq!(
            github_repo("https://github.com/acme/heavyweight/"),
            Some(("acme".into(), "heavyweight".into()))
        );
        assert_eq!(
            github_repo("ssh://git@github.com/acme/heavyweight.git"),
            Some(("acme".into(), "heavyweight".into()))
        );

        assert_eq!(github_repo("git@gitlab.com:acme/heavyweight.git"), None);
        assert_eq!(github_repo("https://gitlab.com/acme/heavyweight.git"), None);
        assert_eq!(
            github_repo("ssh://git@bitbucket.org/acme/heavyweight.git"),
            None
        );
        assert_eq!(
            github_repo("https://github.com.evil.com/acme/heavyweight.git"),
            None
        );
        assert_eq!(github_repo("https://github.com/solo-owner"), None);
        assert_eq!(github_repo("https://github.com/acme/repo/extra"), None);
        assert_eq!(github_repo("https://github.com/acme/.git"), None);
    }

    #[test]
    fn compare_url_conserva_barras_y_codifica_caracteres_especiales() {
        assert_eq!(
            compare_url("acme", "heavyweight", "main", "hw/arreglar-bug"),
            "https://github.com/acme/heavyweight/compare/main...hw/arreglar-bug?expand=1"
        );
        assert_eq!(
            compare_url("acme", "heavyweight", "main", "hw/tema #42 con espacio"),
            "https://github.com/acme/heavyweight/compare/main...hw/tema%20%2342%20con%20espacio?expand=1"
        );
        assert_eq!(
            compare_url("acme", "heavyweight", "release/1.0", "hw/fix?a=1%2"),
            "https://github.com/acme/heavyweight/compare/release/1.0...hw/fix%3Fa%3D1%252?expand=1"
        );
    }

    #[test]
    fn parse_pr_url_encuentra_ultima_linea_con_url_de_pr() {
        let salida = "\
Creating pull request for hw/fix into main in acme/heavyweight\n\
Relacionado con https://github.com/acme/heavyweight/pull/12\n\
Advertencia: revisar checks\n\
https://github.com/acme/heavyweight/pull/42\n";
        assert_eq!(
            parse_pr_url(salida),
            Some((42, "https://github.com/acme/heavyweight/pull/42".into()))
        );

        assert_eq!(
            parse_pr_url("https://github.com/acme/heavyweight/pull/7/"),
            Some((7, "https://github.com/acme/heavyweight/pull/7".into()))
        );
        assert_eq!(
            parse_pr_url("Creado: https://github.com/acme/heavyweight/pull/99\r\n"),
            Some((99, "https://github.com/acme/heavyweight/pull/99".into()))
        );

        assert_eq!(parse_pr_url(""), None);
        assert_eq!(
            parse_pr_url("https://github.com/acme/heavyweight/issues/42"),
            None
        );
        assert_eq!(
            parse_pr_url("https://github.com/acme/heavyweight/pull/42/files"),
            None
        );
        assert_eq!(
            parse_pr_url("https://github.com/acme/heavyweight/pull/abc"),
            None
        );
    }

    #[test]
    fn parse_existing_pr_url_detecta_pr_duplicado_con_url() {
        let stderr = "a pull request for branch \"hw/fix\" into branch \"main\" already exists:\n\
                      https://github.com/acme/heavyweight/pull/51\n";
        assert_eq!(
            parse_existing_pr_url(stderr),
            Some((51, "https://github.com/acme/heavyweight/pull/51".into()))
        );

        let mayus = "Pull request ALREADY EXISTS: https://github.com/acme/heavyweight/pull/8";
        assert_eq!(
            parse_existing_pr_url(mayus),
            Some((8, "https://github.com/acme/heavyweight/pull/8".into()))
        );

        assert_eq!(
            parse_existing_pr_url("a pull request already exists without url"),
            None
        );
        assert_eq!(
            parse_existing_pr_url("error distinto https://github.com/acme/heavyweight/pull/51"),
            None
        );
    }

    #[test]
    fn worktree_errores_de_cambios_y_ausencia() {
        assert!(worktree_dirty_error(
            "fatal: '/tmp/wt' contains modified or untracked files, use --force to delete it\n"
        ));
        assert!(worktree_dirty_error(
            "fatal: worktree has uncommitted changes"
        ));
        assert!(!worktree_dirty_error("fatal: permission denied"));

        assert!(worktree_missing_error(
            "fatal: '/tmp/wt' is not a working tree\n"
        ));
        assert!(!worktree_missing_error("fatal: permission denied"));
    }
}
