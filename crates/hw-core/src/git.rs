use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::task::TaskKind;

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

pub fn branch_name(kind: Option<TaskKind>, title: &str) -> String {
    let prefix = kind.and_then(TaskKind::commit_type).unwrap_or("hw");
    format!("{prefix}/{}", branch_slug(title))
}

pub fn worktree_slug(branch: &str) -> String {
    branch
        .strip_prefix("hw/")
        .unwrap_or(branch)
        .replace('/', "-")
}

pub fn choose_branch(
    kind: Option<TaskKind>,
    title: &str,
    existing: &[String],
    folder_taken: impl Fn(&str) -> bool,
) -> String {
    let existing: Vec<String> = existing.iter().map(|b| b.to_lowercase()).collect();
    let prefix_is_branch = kind
        .and_then(TaskKind::commit_type)
        .is_some_and(|prefix| existing.iter().any(|b| b == prefix));
    let candidate = branch_name(kind.filter(|_| !prefix_is_branch), title);

    let is_free = |branch: &str| {
        let folder = worktree_slug(branch);
        let nested = format!("{branch}/");
        !existing
            .iter()
            .any(|b| b == branch || b.starts_with(&nested) || worktree_slug(b) == folder)
            && !folder_taken(&folder)
    };
    if is_free(&candidate) {
        return candidate;
    }
    let mut n = 2u32;
    loop {
        let next = format!("{candidate}-{n}");
        if is_free(&next) {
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

const TASK_INSTRUCTIONS_OWN_BRANCH: &str = concat!(
    "Trabajas en una tarea de Heavyweight, la app desde la que la persona lanza agentes y revisa su trabajo. Tienes un worktree y una rama propios. Al lanzar la tarea, la persona te autoriza a hacer commits en esta rama y a abrir su PR en borrador.\n\n",
    "Cuando el trabajo esté terminado y verificado, en este orden:\n",
    "1. Haz commit de todo, sin dejar cambios sueltos.\n",
    "2. Ejecuta `hw task pr --title '<título>' --body '<qué cambia, por qué y cómo lo verificaste>'`. Sube la rama y abre el PR en borrador; si ya existe, solo sube los commits nuevos. Si falla por algo que puedes corregir, corrígelo y repítelo; si no puedes (por ejemplo, el remoto no es de GitHub), sigue con el paso 3 y di el motivo en el resumen.\n",
    "3. Ejecuta `hw task done --summary '<resumen de una a tres frases>'`. Si el proyecto tiene verificaciones, este comando las corre y espera el resultado: si avisa que siguen en marcha, repítelo; si fallan, corrige lo que indique y vuelve a entregar.\n\n",
    "Si después te piden cambios, repite los tres pasos al terminar. Si el trabajo en sí quedó incompleto o necesitas una decisión, pregunta en lugar de usar `hw task done`. No quites el borrador, no mergees el PR y no borres la rama ni el worktree: eso lo hace la persona.",
);

const TASK_INSTRUCTIONS_NO_BRANCH: &str = concat!(
    "Trabajas en una tarea de Heavyweight, la app desde la que la persona lanza agentes y revisa su trabajo. Trabajas en la carpeta del proyecto, sin rama propia, así que `hw task pr` no está disponible.\n\n",
    "Cuando el trabajo esté terminado y verificado, ejecuta `hw task done --summary '<resumen de una a tres frases>'`. Si el proyecto tiene verificaciones, este comando las corre y espera el resultado: si avisa que siguen en marcha, repítelo; si fallan, corrige lo que indique y vuelve a entregar. Si después te piden cambios, vuelve a ejecutarlo al terminar. Si quedó algo sin resolver o necesitas una decisión, pregunta en lugar de usarlo.",
);

pub fn task_instructions(own_branch: bool, kind: Option<TaskKind>) -> String {
    let base = if own_branch {
        TASK_INSTRUCTIONS_OWN_BRANCH
    } else {
        TASK_INSTRUCTIONS_NO_BRANCH
    };
    let Some((id, commit)) = kind.and_then(|k| Some((k.id(), k.commit_type()?))) else {
        return base.to_string();
    };
    let usage = if own_branch {
        "en los commits y en el título del PR"
    } else {
        "si haces commits"
    };
    format!(
        "{base}\n\nEsta tarea es de tipo {id}: usa el tipo `{commit}` {usage}, salvo que el proyecto pida otro formato."
    )
}

pub fn fetch_args(remote: &str, branch: &str) -> Vec<String> {
    vec!["fetch".into(), remote.into(), branch.into()]
}

pub fn branch_list_args() -> Vec<String> {
    vec![
        "branch".into(),
        "--list".into(),
        "--all".into(),
        "--format=%(refname)".into(),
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

pub fn delete_branch_args(branch: &str, head: &str) -> Vec<String> {
    vec![
        "update-ref".into(),
        "-d".into(),
        format!("refs/heads/{branch}"),
        head.into(),
    ]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub binary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffTarget<'a> {
    MergeBase(&'a str),
    Head,
}

pub fn changed_files_args(target: DiffTarget<'_>) -> Vec<String> {
    let mut args = vec![
        "diff".into(),
        "--raw".into(),
        "--numstat".into(),
        "-z".into(),
        "--no-ext-diff".into(),
        "--no-textconv".into(),
        "-M".into(),
    ];
    match target {
        DiffTarget::MergeBase(base) => {
            args.push("--merge-base".into());
            args.push(base.into());
        }
        DiffTarget::Head => {
            args.push("HEAD".into());
        }
    }
    args
}

pub fn untracked_files_args() -> Vec<String> {
    vec![
        "ls-files".into(),
        "--others".into(),
        "--exclude-standard".into(),
        "-z".into(),
    ]
}

const DIFF_ATTRIBUTES: &[(&str, &str)] = &[
    ("rs", "rust"),
    ("py", "python"),
    ("pyi", "python"),
    ("go", "golang"),
    ("java", "java"),
    ("kt", "kotlin"),
    ("kts", "kotlin"),
    ("rb", "ruby"),
    ("php", "php"),
    ("c", "cpp"),
    ("h", "cpp"),
    ("cc", "cpp"),
    ("cpp", "cpp"),
    ("cxx", "cpp"),
    ("hh", "cpp"),
    ("hpp", "cpp"),
    ("hxx", "cpp"),
    ("mm", "cpp"),
    ("m", "objc"),
    ("cs", "csharp"),
    ("swift", "swift"),
    ("ex", "elixir"),
    ("exs", "elixir"),
    ("pl", "perl"),
    ("pm", "perl"),
    ("sh", "bash"),
    ("bash", "bash"),
    ("zsh", "bash"),
    ("css", "css"),
    ("scss", "css"),
    ("less", "css"),
    ("html", "html"),
    ("htm", "html"),
    ("md", "markdown"),
    ("markdown", "markdown"),
    ("tex", "tex"),
    ("scm", "scheme"),
    ("js", "heavyweight-js"),
    ("jsx", "heavyweight-js"),
    ("mjs", "heavyweight-js"),
    ("cjs", "heavyweight-js"),
    ("ts", "heavyweight-js"),
    ("tsx", "heavyweight-js"),
    ("mts", "heavyweight-js"),
    ("cts", "heavyweight-js"),
];

pub fn diff_attributes(user: &str) -> String {
    let mut out = String::with_capacity(DIFF_ATTRIBUTES.len() * 24 + user.len() + 1);
    for (ext, lang) in DIFF_ATTRIBUTES {
        out.push_str("*.");
        out.push_str(ext);
        out.push_str(" diff=");
        out.push_str(lang);
        out.push('\n');
    }
    if !user.is_empty() {
        out.push_str(user);
        if !user.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

const JS_XFUNCNAME: &str = concat!(
    "!^[ \t]*(if|for|while|switch|catch|return|else|do|await|throw|new|typeof|with)([^A-Za-z0-9_$]|$)\n",
    "^[ \t]*(((export|default|declare|abstract|async)[ \t]+)*(function|class|interface|enum|namespace)[^A-Za-z0-9_$].*)$\n",
    "^[ \t]*(((export|declare)[ \t]+)*(const|let|var)[ \t]+[A-Za-z0-9_$]+.*(=>|[^A-Za-z0-9_$]function[^A-Za-z0-9_$]).*)$\n",
    "^[ \t]*(((public|private|protected|static|async|override|readonly|get|set)[ \t]+)*[*#]?[A-Za-z0-9_$]+(<[^>]*>)?[(].*[{][ \t]*)$",
);

pub fn function_name_args(attributes_file: &str) -> Vec<String> {
    vec![
        "-c".into(),
        format!("core.attributesFile={attributes_file}"),
        "-c".into(),
        format!("diff.heavyweight-js.xfuncname={JS_XFUNCNAME}"),
    ]
}

pub fn file_diff_args(target: DiffTarget<'_>, file: &ChangedFile) -> Vec<String> {
    if file.kind == ChangeKind::Untracked {
        return vec![
            "diff".into(),
            "--no-color".into(),
            "--no-ext-diff".into(),
            "--no-textconv".into(),
            "--no-index".into(),
            "--".into(),
            "/dev/null".into(),
            file.path.clone(),
        ];
    }
    let mut args = vec![
        "--literal-pathspecs".into(),
        "diff".into(),
        "--no-color".into(),
        "--no-ext-diff".into(),
        "--no-textconv".into(),
        "-M".into(),
    ];
    match target {
        DiffTarget::MergeBase(base) => {
            args.push("--merge-base".into());
            args.push(base.into());
        }
        DiffTarget::Head => {
            args.push("HEAD".into());
        }
    }
    args.push("--".into());
    if let Some(old_path) = &file.old_path {
        args.push(old_path.clone());
    }
    args.push(file.path.clone());
    args
}

fn change_kind_from_raw(field: &str) -> ChangeKind {
    match field
        .split_whitespace()
        .last()
        .and_then(|s| s.bytes().next())
    {
        Some(b'A') => ChangeKind::Added,
        Some(b'D') => ChangeKind::Deleted,
        Some(b'R') => ChangeKind::Renamed,
        Some(b'C') => ChangeKind::Copied,
        Some(b'T') => ChangeKind::TypeChanged,
        Some(b'U') => ChangeKind::Unmerged,
        _ => ChangeKind::Modified,
    }
}

pub fn parse_changed_files(out: &str) -> Vec<ChangedFile> {
    let Some(last_nul) = out.rfind('\0') else {
        return Vec::new();
    };
    let mut files: Vec<ChangedFile> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut fields = out[..last_nul].split('\0');

    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        if field.starts_with(':') {
            let kind = change_kind_from_raw(field);
            let (old_path, path) = if matches!(kind, ChangeKind::Renamed | ChangeKind::Copied) {
                let (Some(old), Some(new)) = (fields.next(), fields.next()) else {
                    break;
                };
                (Some(old), new)
            } else {
                let Some(path) = fields.next() else {
                    break;
                };
                (None, path)
            };
            if let Some(&pos) = index.get(path) {
                if kind == ChangeKind::Unmerged {
                    files[pos].kind = ChangeKind::Unmerged;
                }
            } else {
                let pos = files.len();
                files.push(ChangedFile {
                    path: path.to_string(),
                    old_path: old_path.map(str::to_string),
                    kind,
                    added: None,
                    removed: None,
                    binary: false,
                });
                index.insert(path, pos);
            }
            continue;
        }

        let mut parts = field.splitn(3, '\t');
        let (Some(added_str), Some(removed_str), Some(path_part)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = if path_part.is_empty() {
            let (Some(_old), Some(new)) = (fields.next(), fields.next()) else {
                break;
            };
            new
        } else {
            path_part
        };
        let Some(&pos) = index.get(path) else {
            continue;
        };
        if added_str == "-" && removed_str == "-" {
            files[pos].binary = true;
            files[pos].added = None;
            files[pos].removed = None;
        } else if let (Ok(added), Ok(removed)) =
            (added_str.parse::<u32>(), removed_str.parse::<u32>())
        {
            files[pos].binary = false;
            files[pos].added = Some(added);
            files[pos].removed = Some(removed);
        }
    }

    files
}

pub fn parse_untracked_files(out: &str) -> Vec<ChangedFile> {
    let Some(last_nul) = out.rfind('\0') else {
        return Vec::new();
    };
    out[..last_nul]
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| ChangedFile {
            path: path.to_string(),
            old_path: None,
            kind: ChangeKind::Untracked,
            added: None,
            removed: None,
            binary: false,
        })
        .collect()
}

pub fn gh_pr_create_args(
    base: &str,
    head: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Vec<String> {
    let mut args = vec![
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
    ];
    if draft {
        args.push("--draft".into());
    }
    args
}

pub fn has_changes(porcelain: &str) -> bool {
    !porcelain.trim().is_empty()
}

pub fn parse_branch_list(out: &str) -> Vec<String> {
    let mut branches: Vec<String> = Vec::new();
    for line in out.lines().map(str::trim) {
        let name = line.strip_prefix("refs/heads/").or_else(|| {
            let (_, branch) = line.strip_prefix("refs/remotes/")?.split_once('/')?;
            Some(branch)
        });
        if let Some(name) = name
            && !name.is_empty()
            && name != "HEAD"
            && !branches.iter().any(|b| b == name)
        {
            branches.push(name.to_string());
        }
    }
    branches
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
    fn branch_name_segun_el_tipo() {
        assert_eq!(branch_name(None, "Arreglar menú"), "hw/arreglar-menu");
        assert_eq!(
            branch_name(Some(TaskKind::Idea), "Arreglar menú"),
            "hw/arreglar-menu"
        );
        assert_eq!(
            branch_name(Some(TaskKind::Feature), "Arreglar menú"),
            "feat/arreglar-menu"
        );
        assert_eq!(
            branch_name(Some(TaskKind::Fix), "Arreglar menú"),
            "fix/arreglar-menu"
        );
        assert_eq!(branch_name(None, "???"), "hw/tarea");
        assert_eq!(branch_name(Some(TaskKind::Feature), ""), "feat/tarea");
        assert_eq!(branch_name(Some(TaskKind::Feature), "???"), "feat/tarea");
    }

    #[test]
    fn worktree_slug_quita_hw_y_cambia_las_barras() {
        assert_eq!(worktree_slug("hw/arreglar-bug"), "arreglar-bug");
        assert_eq!(worktree_slug("hw/sub/rama"), "sub-rama");
        assert_eq!(worktree_slug("feat/menu"), "feat-menu");
        assert_eq!(worktree_slug("main"), "main");
        assert_eq!(worktree_slug("otro/hw/rama"), "otro-hw-rama");
    }

    fn choose(kind: Option<TaskKind>, title: &str, existing: &[&str]) -> String {
        let existing: Vec<String> = existing.iter().map(|b| b.to_string()).collect();
        choose_branch(kind, title, &existing, |_| false)
    }

    #[test]
    fn choose_branch_libre_o_con_el_siguiente_numero() {
        let existing = ["hw/fix", "hw/fix-2", "hw/otro"];
        assert_eq!(choose(None, "nueva", &existing), "hw/nueva");
        assert_eq!(choose(None, "fix", &existing), "hw/fix-3");
        assert_eq!(choose(None, "otro", &existing), "hw/otro-2");

        let feature = Some(TaskKind::Feature);
        assert_eq!(choose(feature, "menu", &["main"]), "feat/menu");
        assert_eq!(
            choose(feature, "menu", &["feat/menu", "feat/menu-2"]),
            "feat/menu-3"
        );
        assert_eq!(choose(feature, "menu", &["fix/menu"]), "feat/menu");
    }

    #[test]
    fn choose_branch_evita_una_rama_que_solo_esta_en_el_remoto() {
        let existing = parse_branch_list("refs/heads/main\nrefs/remotes/origin/fix/menu\n");
        assert_eq!(
            choose_branch(Some(TaskKind::Fix), "menu", &existing, |_| false),
            "fix/menu-2"
        );
    }

    #[test]
    fn choose_branch_no_distingue_mayusculas() {
        let feature = Some(TaskKind::Feature);
        assert_eq!(choose(feature, "menu", &["Feat/Menu"]), "feat/menu-2");
        assert_eq!(choose(feature, "menu", &["FEAT"]), "hw/menu");
    }

    #[test]
    fn choose_branch_usa_hw_si_el_prefijo_ya_es_una_rama() {
        assert_eq!(
            choose(Some(TaskKind::Feature), "menu", &["feat"]),
            "hw/menu"
        );
        assert_eq!(
            choose(Some(TaskKind::Fix), "menu", &["fix", "hw/menu"]),
            "hw/menu-2"
        );
        assert_eq!(choose(Some(TaskKind::Fix), "menu", &["feat"]), "fix/menu");
    }

    #[test]
    fn choose_branch_evita_una_rama_con_ramas_dentro() {
        assert_eq!(
            choose(Some(TaskKind::Feature), "menu", &["feat/menu/algo"]),
            "feat/menu-2"
        );
    }

    #[test]
    fn choose_branch_evita_carpetas_ocupadas() {
        let feature = Some(TaskKind::Feature);
        assert_eq!(
            choose_branch(feature, "menu", &[], |slug| slug == "feat-menu"),
            "feat/menu-2"
        );
        assert_eq!(choose(feature, "menu", &["hw/feat-menu"]), "feat/menu-2");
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
    fn task_instructions_incluye_comandos_segun_rama_propia() {
        let con_rama = task_instructions(true, None);
        assert!(con_rama.contains("hw task pr"));
        assert!(con_rama.contains("hw task done"));
        assert!(con_rama.contains("di el motivo en el resumen"));
        assert!(con_rama.contains("Si el proyecto tiene verificaciones, este comando las corre"));

        let sin_rama = task_instructions(false, None);
        assert!(sin_rama.contains("hw task done"));
        assert!(sin_rama.contains("Si el proyecto tiene verificaciones, este comando las corre"));
    }

    #[test]
    fn task_instructions_agrega_el_tipo_de_commit() {
        for (own_branch, base) in [
            (true, TASK_INSTRUCTIONS_OWN_BRANCH),
            (false, TASK_INSTRUCTIONS_NO_BRANCH),
        ] {
            assert_eq!(task_instructions(own_branch, None), base);
            assert_eq!(task_instructions(own_branch, Some(TaskKind::Idea)), base);
        }
        assert_eq!(
            task_instructions(true, Some(TaskKind::Feature)),
            format!(
                "{TASK_INSTRUCTIONS_OWN_BRANCH}\n\nEsta tarea es de tipo feature: usa el tipo `feat` en los commits y en el título del PR, salvo que el proyecto pida otro formato."
            )
        );
        assert_eq!(
            task_instructions(false, Some(TaskKind::Fix)),
            format!(
                "{TASK_INSTRUCTIONS_NO_BRANCH}\n\nEsta tarea es de tipo fix: usa el tipo `fix` si haces commits, salvo que el proyecto pida otro formato."
            )
        );
    }

    #[test]
    fn constructores_de_argumentos_git_y_gh() {
        assert_eq!(fetch_args("origin", "main"), ["fetch", "origin", "main"]);
        assert_eq!(
            branch_list_args(),
            ["branch", "--list", "--all", "--format=%(refname)"]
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
            gh_pr_create_args(
                "main",
                "hw/fix",
                "Arreglar bug",
                "Detalle del cambio",
                false
            ),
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
        assert_eq!(
            gh_pr_create_args("main", "hw/fix", "Arreglar bug", "Detalle del cambio", true),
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
                "--draft",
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
    fn parse_branch_list_devuelve_nombres_cortos_sin_repetir() {
        assert_eq!(parse_branch_list(""), Vec::<String>::new());
        assert_eq!(parse_branch_list("  \n\t\r\n  "), Vec::<String>::new());
        assert_eq!(
            parse_branch_list(
                "refs/heads/main\nrefs/heads/hw/arreglar-bug\n\n  refs/heads/hw/otra  \r\n"
            ),
            vec!["main", "hw/arreglar-bug", "hw/otra"]
        );
        assert_eq!(
            parse_branch_list(concat!(
                "(HEAD detached at 1a2b3c4)\n",
                "refs/heads/main\n",
                "refs/heads/feat/menu\n",
                "refs/remotes/origin/HEAD\n",
                "refs/remotes/origin/main\n",
                "refs/remotes/origin/fix/solo-remota\n",
                "refs/remotes/otro/fix/solo-remota\n",
                "HEAD\n",
                "suelta\n",
            )),
            vec!["main", "feat/menu", "fix/solo-remota"]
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

    #[test]
    fn changed_files_args_con_merge_base() {
        assert_eq!(
            changed_files_args(DiffTarget::MergeBase("origin/main")),
            [
                "diff",
                "--raw",
                "--numstat",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--merge-base",
                "origin/main",
            ]
        );
    }

    #[test]
    fn changed_files_args_con_head() {
        assert_eq!(
            changed_files_args(DiffTarget::Head),
            [
                "diff",
                "--raw",
                "--numstat",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "HEAD",
            ]
        );
    }

    #[test]
    fn untracked_files_args_devuelve_ls_files() {
        assert_eq!(
            untracked_files_args(),
            ["ls-files", "--others", "--exclude-standard", "-z"]
        );
    }

    #[test]
    fn file_diff_args_con_merge_base() {
        let file = ChangedFile {
            path: "a.rs".into(),
            old_path: None,
            kind: ChangeKind::Modified,
            added: Some(3),
            removed: Some(1),
            binary: false,
        };
        assert_eq!(
            file_diff_args(DiffTarget::MergeBase("origin/main"), &file),
            [
                "--literal-pathspecs",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--merge-base",
                "origin/main",
                "--",
                "a.rs",
            ]
        );
    }

    #[test]
    fn file_diff_args_con_head() {
        let file = ChangedFile {
            path: "a.rs".into(),
            old_path: None,
            kind: ChangeKind::Modified,
            added: Some(3),
            removed: Some(1),
            binary: false,
        };
        assert_eq!(
            file_diff_args(DiffTarget::Head, &file),
            [
                "--literal-pathspecs",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "HEAD",
                "--",
                "a.rs",
            ]
        );
    }

    #[test]
    fn file_diff_args_con_ruta_anterior_incluye_old_path_antes() {
        let file = ChangedFile {
            path: "a.rs".into(),
            old_path: Some("viejo.rs".into()),
            kind: ChangeKind::Renamed,
            added: Some(0),
            removed: Some(0),
            binary: false,
        };
        assert_eq!(
            file_diff_args(DiffTarget::MergeBase("origin/main"), &file),
            [
                "--literal-pathspecs",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--merge-base",
                "origin/main",
                "--",
                "viejo.rs",
                "a.rs",
            ]
        );
    }

    #[test]
    fn file_diff_args_sin_seguimiento_usa_no_index_para_cualquier_target() {
        let file = ChangedFile {
            path: "a.rs".into(),
            old_path: None,
            kind: ChangeKind::Untracked,
            added: None,
            removed: None,
            binary: false,
        };
        let esperado = [
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-index",
            "--",
            "/dev/null",
            "a.rs",
        ];
        assert_eq!(
            file_diff_args(DiffTarget::MergeBase("origin/main"), &file),
            esperado
        );
        assert_eq!(file_diff_args(DiffTarget::Head, &file), esperado);
    }

    #[test]
    fn parse_changed_files_ejemplo_real_completo() {
        let salida = ":100644 100644 a470291 a470291 R100\0viejo.txt\0con espacio.txt\0:100644 100644 de98044 0000000 M\0uno.txt\u{0}0\t0\t\0viejo.txt\0con espacio.txt\u{0}2\t2\tuno.txt\0";
        assert_eq!(
            parse_changed_files(salida),
            vec![
                ChangedFile {
                    path: "con espacio.txt".into(),
                    old_path: Some("viejo.txt".into()),
                    kind: ChangeKind::Renamed,
                    added: Some(0),
                    removed: Some(0),
                    binary: false,
                },
                ChangedFile {
                    path: "uno.txt".into(),
                    old_path: None,
                    kind: ChangeKind::Modified,
                    added: Some(2),
                    removed: Some(2),
                    binary: false,
                },
            ]
        );
    }

    #[test]
    fn parse_changed_files_agregado_borrado_y_cambio_de_tipo() {
        let salida = concat!(
            ":000000 100644 0000000 1111111 A\0nuevo.rs\0",
            ":100644 000000 2222222 0000000 D\0viejo.rs\0",
            ":100644 120000 3333333 4444444 T\0enlace.txt\0",
            ":100644 100644 5555555 6666666 C095\0orig.rs\0copia.rs\0",
            "10\t0\tnuevo.rs\0",
            "0\t5\tviejo.rs\0",
            "1\t1\tenlace.txt\0",
            "3\t1\t\0orig.rs\0copia.rs\0",
        );
        assert_eq!(
            parse_changed_files(salida),
            vec![
                ChangedFile {
                    path: "nuevo.rs".into(),
                    old_path: None,
                    kind: ChangeKind::Added,
                    added: Some(10),
                    removed: Some(0),
                    binary: false,
                },
                ChangedFile {
                    path: "viejo.rs".into(),
                    old_path: None,
                    kind: ChangeKind::Deleted,
                    added: Some(0),
                    removed: Some(5),
                    binary: false,
                },
                ChangedFile {
                    path: "enlace.txt".into(),
                    old_path: None,
                    kind: ChangeKind::TypeChanged,
                    added: Some(1),
                    removed: Some(1),
                    binary: false,
                },
                ChangedFile {
                    path: "copia.rs".into(),
                    old_path: Some("orig.rs".into()),
                    kind: ChangeKind::Copied,
                    added: Some(3),
                    removed: Some(1),
                    binary: false,
                },
            ]
        );
    }

    #[test]
    fn parse_changed_files_binario() {
        let salida = ":000000 100644 0000000 1111111 A\0imagen.png\0-\t-\timagen.png\0";
        assert_eq!(
            parse_changed_files(salida),
            vec![ChangedFile {
                path: "imagen.png".into(),
                old_path: None,
                kind: ChangeKind::Added,
                added: None,
                removed: None,
                binary: true,
            }]
        );
    }

    #[test]
    fn parse_changed_files_conflicto_u_y_m_de_la_misma_ruta() {
        let u_primero = concat!(
            ":000000 100644 0000000 0000000 U\0conflicto.rs\0",
            ":100644 100644 1111111 0000000 M\0conflicto.rs\0",
            "4\t2\tconflicto.rs\0",
        );
        let esperado = vec![ChangedFile {
            path: "conflicto.rs".into(),
            old_path: None,
            kind: ChangeKind::Unmerged,
            added: Some(4),
            removed: Some(2),
            binary: false,
        }];
        assert_eq!(parse_changed_files(u_primero), esperado);

        let m_primero = concat!(
            ":100644 100644 1111111 0000000 M\0conflicto.rs\0",
            ":000000 100644 0000000 0000000 U\0conflicto.rs\0",
            "4\t2\tconflicto.rs\0",
        );
        assert_eq!(parse_changed_files(m_primero), esperado);
    }

    #[test]
    fn parse_changed_files_ruta_con_tab_y_ruta_que_empieza_con_dos_puntos() {
        let salida = concat!(
            ":100644 100644 1111111 2222222 M\0con\ttab.txt\0",
            ":100644 100644 3333333 4444444 M\0:dos_puntos.txt\0",
            "7\t3\tcon\ttab.txt\0",
            "1\t0\t:dos_puntos.txt\0",
        );
        assert_eq!(
            parse_changed_files(salida),
            vec![
                ChangedFile {
                    path: "con\ttab.txt".into(),
                    old_path: None,
                    kind: ChangeKind::Modified,
                    added: Some(7),
                    removed: Some(3),
                    binary: false,
                },
                ChangedFile {
                    path: ":dos_puntos.txt".into(),
                    old_path: None,
                    kind: ChangeKind::Modified,
                    added: Some(1),
                    removed: Some(0),
                    binary: false,
                },
            ]
        );
    }

    #[test]
    fn parse_changed_files_salida_vacia() {
        assert_eq!(parse_changed_files(""), Vec::<ChangedFile>::new());
        assert_eq!(parse_changed_files("\0"), Vec::<ChangedFile>::new());
        assert_eq!(
            parse_changed_files(":100644 100644 111 222 M"),
            Vec::<ChangedFile>::new()
        );
    }

    #[test]
    fn parse_changed_files_todos_los_prefijos_sin_panico() {
        let ejemplo = ":100644 100644 a470291 a470291 R100\0viejo.txt\0con espacio.txt\0:100644 100644 de98044 0000000 M\0uno.txt\u{0}0\t0\t\0viejo.txt\0con espacio.txt\u{0}2\t2\tuno.txt\0";
        for i in 0..=ejemplo.len() {
            if ejemplo.is_char_boundary(i) {
                let _ = parse_changed_files(&ejemplo[..i]);
            }
        }
    }

    #[test]
    fn parse_untracked_files_con_espacios_y_tildes() {
        let salida = "archivo con espacio.txt\0\0diseño/canción ñandú.md\0cortado_sin_nul";
        assert_eq!(
            parse_untracked_files(salida),
            vec![
                ChangedFile {
                    path: "archivo con espacio.txt".into(),
                    old_path: None,
                    kind: ChangeKind::Untracked,
                    added: None,
                    removed: None,
                    binary: false,
                },
                ChangedFile {
                    path: "diseño/canción ñandú.md".into(),
                    old_path: None,
                    kind: ChangeKind::Untracked,
                    added: None,
                    removed: None,
                    binary: false,
                },
            ]
        );
        assert_eq!(parse_untracked_files(""), Vec::<ChangedFile>::new());
        assert_eq!(
            parse_untracked_files("sin_terminador"),
            Vec::<ChangedFile>::new()
        );
    }

    #[test]
    fn delete_branch_args_incluye_ref_completa_y_head_esperado() {
        assert_eq!(
            delete_branch_args("hw/arreglar-bug", "deadbeef"),
            vec!["update-ref", "-d", "refs/heads/hw/arreglar-bug", "deadbeef",]
        );
    }

    #[test]
    fn diff_attributes_sin_reglas_propias() {
        let out = diff_attributes("");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 45);
        assert!(out.ends_with('\n'));
        assert_eq!(lines.first(), Some(&"*.rs diff=rust"));
        assert!(lines.contains(&"*.pyi diff=python"));
        assert!(lines.contains(&"*.go diff=golang"));
        assert!(lines.contains(&"*.mm diff=cpp"));
        assert!(lines.contains(&"*.m diff=objc"));
        assert!(lines.contains(&"*.zsh diff=bash"));
        assert!(lines.contains(&"*.scm diff=scheme"));
        assert!(lines.contains(&"*.tsx diff=heavyweight-js"));
        assert_eq!(lines.last(), Some(&"*.cts diff=heavyweight-js"));
    }

    #[test]
    fn diff_attributes_con_reglas_propias_al_final() {
        let base = diff_attributes("");
        let con_salto = diff_attributes("*.rs diff=custom\n*.foo diff=bar\n");
        assert_eq!(
            con_salto,
            format!("{base}*.rs diff=custom\n*.foo diff=bar\n")
        );

        let sin_salto = diff_attributes("*.rs diff=custom");
        assert_eq!(sin_salto, format!("{base}*.rs diff=custom\n"));
    }

    #[test]
    fn function_name_args_configura_atributos_y_regla_js() {
        let args = function_name_args("/tmp/diff-attributes");
        assert_eq!(args.len(), 4);
        assert_eq!(args[0], "-c");
        assert_eq!(args[1], "core.attributesFile=/tmp/diff-attributes");
        assert_eq!(args[2], "-c");
        let rule = args[3]
            .strip_prefix("diff.heavyweight-js.xfuncname=")
            .unwrap();
        let lines: Vec<&str> = rule.split('\n').collect();
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().all(|l| l.contains('\t')));
        assert!(lines[0].starts_with("!^[ \t]*(if|for|while|"));
        assert!(lines[3].ends_with("[(].*[{][ \t]*)$"));
    }

    #[test]
    fn function_name_args_detecta_metodos_en_rust_y_typescript() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir =
            TempDir(std::env::temp_dir().join(format!("hw-git-funcname-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).unwrap();

        let run_git = |args: &[String]| -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir.0)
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
        };

        let s = |a: &[&str]| a.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        run_git(&s(&["init", "-b", "main"]));

        let rs_base = "struct App;\nimpl App {\n    fn render(&self) {\n        let a = 1;\n        let b = 2;\n        let c = 3;\n        let d = 4;\n        let _ = a + b + c + d;\n    }\n}\n";
        let ts_base = "export class Vista {\n    async cargar(id: string) {\n        const a = 1;\n        const b = 2;\n        if (id) {\n            const c = 3;\n            return a + b + c;\n        }\n        return 0;\n    }\n}\n";
        std::fs::write(dir.0.join("app.rs"), rs_base).unwrap();
        std::fs::write(dir.0.join("vista.ts"), ts_base).unwrap();
        run_git(&s(&["add", "."]));
        run_git(&s(&["commit", "-m", "base"]));

        std::fs::write(
            dir.0.join("app.rs"),
            rs_base.replace("let d = 4;", "let d = 5;"),
        )
        .unwrap();
        std::fs::write(
            dir.0.join("vista.ts"),
            ts_base.replace("return a + b + c;", "return a + b + c + 1;"),
        )
        .unwrap();

        let attrs = dir.0.join("diff-attributes");
        std::fs::write(&attrs, diff_attributes("")).unwrap();
        let prefix = function_name_args(attrs.to_str().unwrap());

        let diff_de = |ruta: &str| {
            let file = ChangedFile {
                path: ruta.into(),
                old_path: None,
                kind: ChangeKind::Modified,
                added: None,
                removed: None,
                binary: false,
            };
            let mut args = prefix.clone();
            args.extend(file_diff_args(DiffTarget::Head, &file));
            crate::diff::parse_file_diff(&run_git(&args), false)
        };

        assert_eq!(diff_de("app.rs").hunks[0].section, "fn render(&self) {");
        assert_eq!(
            diff_de("vista.ts").hunks[0].section,
            "async cargar(id: string) {"
        );
    }
}
