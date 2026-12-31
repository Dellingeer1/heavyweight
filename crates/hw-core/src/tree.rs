use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::git::ChangeKind;

pub const MAX_ENTRIES: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    File,
    FolderLink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub cut: bool,
}

fn entry_group(kind: EntryKind) -> u8 {
    match kind {
        EntryKind::Folder | EntryKind::FolderLink => 0,
        EntryKind::File => 1,
    }
}

fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|entry| {
        (
            entry_group(entry.kind),
            entry.name.to_lowercase(),
            entry.name.clone(),
        )
    });
}

pub fn read_folder(dir: &Path) -> std::io::Result<Listing> {
    let mut entries = Vec::new();
    let mut cut = false;

    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if name == ".git" {
            continue;
        }
        if entries.len() == MAX_ENTRIES {
            cut = true;
            break;
        }
        let file_type = item.file_type()?;
        let kind = if file_type.is_dir() {
            EntryKind::Folder
        } else if file_type.is_symlink() {
            match std::fs::metadata(item.path()) {
                Ok(meta) if meta.is_dir() => EntryKind::FolderLink,
                _ => EntryKind::File,
            }
        } else {
            EntryKind::File
        };
        entries.push(Entry { name, kind });
    }

    sort_entries(&mut entries);
    Ok(Listing { entries, cut })
}

pub fn ignored_args(listing: &Listing) -> Vec<String> {
    let mut args = Vec::with_capacity(listing.entries.len() + 4);
    args.push("-c".into());
    args.push("core.quotePath=false".into());
    args.push("check-ignore".into());
    args.push("--".into());
    for entry in &listing.entries {
        args.push(format!("./{}", entry.name));
    }
    args
}

fn unquote_git_path(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    if bytes.first() != Some(&b'"') {
        return Some(line.to_string());
    }
    let mut buf = Vec::with_capacity(bytes.len());
    let mut i = 1;
    let mut closed = false;

    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                if i + 1 != bytes.len() {
                    return None;
                }
                closed = true;
                break;
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    return None;
                }
                match bytes[i] {
                    b'"' => {
                        buf.push(b'"');
                        i += 1;
                    }
                    b'\\' => {
                        buf.push(b'\\');
                        i += 1;
                    }
                    b'n' => {
                        buf.push(b'\n');
                        i += 1;
                    }
                    b't' => {
                        buf.push(b'\t');
                        i += 1;
                    }
                    b'r' => {
                        buf.push(b'\r');
                        i += 1;
                    }
                    b'a' => {
                        buf.push(0x07);
                        i += 1;
                    }
                    b'b' => {
                        buf.push(0x08);
                        i += 1;
                    }
                    b'f' => {
                        buf.push(0x0c);
                        i += 1;
                    }
                    b'v' => {
                        buf.push(0x0b);
                        i += 1;
                    }
                    b'0'..=b'3'
                        if i + 2 < bytes.len()
                            && (b'0'..=b'7').contains(&bytes[i + 1])
                            && (b'0'..=b'7').contains(&bytes[i + 2]) =>
                    {
                        let byte = ((bytes[i] - b'0') << 6)
                            | ((bytes[i + 1] - b'0') << 3)
                            | (bytes[i + 2] - b'0');
                        buf.push(byte);
                        i += 3;
                    }
                    _ => return None,
                }
            }
            other => {
                buf.push(other);
                i += 1;
            }
        }
    }

    if !closed {
        return None;
    }
    String::from_utf8(buf).ok()
}

pub fn parse_ignored(out: &str) -> HashSet<String> {
    let mut ignored = HashSet::new();
    for line in out.lines() {
        if line.is_empty() {
            continue;
        }
        let Some(unquoted) = unquote_git_path(line) else {
            continue;
        };
        let name = unquoted.strip_prefix("./").unwrap_or(&unquoted);
        if !name.is_empty() {
            ignored.insert(name.to_string());
        }
    }
    ignored
}

impl Listing {
    pub fn remove_ignored(&mut self, ignored: &HashSet<String>) {
        self.entries.retain(|entry| !ignored.contains(&entry.name));
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeMarks {
    files: HashMap<String, ChangeKind>,
    folders: HashSet<String>,
}

impl ChangeMarks {
    pub fn new<'a>(changes: impl Iterator<Item = (&'a str, ChangeKind)>) -> Self {
        let mut files = HashMap::new();
        let mut folders = HashSet::new();
        for (path, kind) in changes {
            if path.is_empty() {
                continue;
            }
            files.insert(path.to_string(), kind);
            folders.insert(String::new());
            let mut current = path;
            while let Some((parent, _)) = current.rsplit_once('/') {
                if !folders.insert(parent.to_string()) {
                    break;
                }
                current = parent;
            }
        }
        Self { files, folders }
    }

    pub fn file(&self, path: &str) -> Option<ChangeKind> {
        self.files.get(path).copied()
    }

    pub fn folder(&self, path: &str) -> bool {
        self.folders.contains(path)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

pub fn in_git_repo(dir: &Path) -> bool {
    dir.ancestors()
        .any(|ancestor| ancestor.join(".git").exists())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Folder { open: bool },
    File,
    FolderLink,
    Loading,
    Empty,
    Failed,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub depth: usize,
    pub kind: RowKind,
}

impl TreeRow {
    pub fn name(&self) -> &str {
        self.path
            .rsplit_once('/')
            .map_or(self.path.as_str(), |(_, name)| name)
    }

    pub fn selectable(&self) -> bool {
        matches!(
            self.kind,
            RowKind::Folder { .. } | RowKind::File | RowKind::FolderLink
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeStep {
    None,
    Changed,
    Read(String),
}

#[derive(Debug)]
enum FolderState {
    Listed(Listing),
    Failed,
}

#[derive(Debug)]
pub struct FileTree {
    open: BTreeSet<String>,
    folders: HashMap<String, FolderState>,
    rows: Vec<TreeRow>,
    selected: Option<usize>,
    wanted: Option<String>,
}

fn is_inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

impl FileTree {
    pub fn new(mut open: BTreeSet<String>, wanted: Option<String>) -> Self {
        open.remove("");
        let mut tree = Self {
            open,
            folders: HashMap::new(),
            rows: Vec::new(),
            selected: None,
            wanted,
        };
        tree.rebuild();
        tree
    }

    pub fn rows(&self) -> &[TreeRow] {
        &self.rows
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_row(&self) -> Option<&TreeRow> {
        self.rows.get(self.selected?)
    }

    pub fn open_folders(&self) -> &BTreeSet<String> {
        &self.open
    }

    pub fn to_read(&self) -> Vec<String> {
        let reachable = self.open.iter().filter(|path| {
            path.match_indices('/')
                .all(|(at, _)| self.open.contains(&path[..at]))
        });
        std::iter::once(String::new())
            .chain(reachable.cloned())
            .collect()
    }

    pub fn set_folder(&mut self, path: &str, listing: Listing) {
        self.store(path, FolderState::Listed(listing));
    }

    pub fn set_failed(&mut self, path: &str) {
        self.store(path, FolderState::Failed);
    }

    pub fn remove_folder(&mut self, path: &str) {
        if path.is_empty() {
            self.open.clear();
            self.folders.clear();
            self.folders.insert(String::new(), FolderState::Failed);
        } else {
            self.close(path);
        }
        self.rebuild();
    }

    pub fn move_by(&mut self, delta: isize) -> bool {
        let Some(from) = self.selected else {
            return false;
        };
        let steps = delta.unsigned_abs();
        let target = if delta < 0 {
            (0..from)
                .rev()
                .filter(|&row| self.rows[row].selectable())
                .take(steps)
                .last()
        } else {
            (from + 1..self.rows.len())
                .filter(|&row| self.rows[row].selectable())
                .take(steps)
                .last()
        };
        self.select(target.unwrap_or(from))
    }

    pub fn to_edge(&mut self, last: bool) -> bool {
        let target = if last {
            self.rows.iter().rposition(TreeRow::selectable)
        } else {
            self.rows.iter().position(TreeRow::selectable)
        };
        target.is_some_and(|row| self.select(row))
    }

    pub fn select(&mut self, row: usize) -> bool {
        if !self.rows.get(row).is_some_and(TreeRow::selectable) {
            return false;
        }
        self.wanted = None;
        let changed = self.selected != Some(row);
        self.selected = Some(row);
        changed
    }

    pub fn expand(&mut self) -> TreeStep {
        let Some((at, path, kind)) = self.take_selected() else {
            return TreeStep::None;
        };
        match kind {
            RowKind::Folder { open: false } => self.open_folder(path),
            RowKind::Folder { open: true } if self.select(at + 1) => TreeStep::Changed,
            _ => TreeStep::None,
        }
    }

    pub fn collapse(&mut self) -> TreeStep {
        let Some((_, path, kind)) = self.take_selected() else {
            return TreeStep::None;
        };
        if kind == (RowKind::Folder { open: true }) {
            return self.close_folder(&path);
        }
        let parent = path.rsplit_once('/').and_then(|(parent, _)| {
            self.rows
                .iter()
                .position(|row| row.selectable() && row.path == parent)
        });
        match parent {
            Some(row) if self.select(row) => TreeStep::Changed,
            _ => TreeStep::None,
        }
    }

    pub fn toggle(&mut self) -> TreeStep {
        let Some((_, path, kind)) = self.take_selected() else {
            return TreeStep::None;
        };
        match kind {
            RowKind::Folder { open: false } => self.open_folder(path),
            RowKind::Folder { open: true } => self.close_folder(&path),
            _ => TreeStep::None,
        }
    }

    fn take_selected(&mut self) -> Option<(usize, String, RowKind)> {
        let at = self.selected?;
        self.wanted = None;
        let row = &self.rows[at];
        Some((at, row.path.clone(), row.kind))
    }

    fn open_folder(&mut self, path: String) -> TreeStep {
        self.open.insert(path.clone());
        self.rebuild();
        TreeStep::Read(path)
    }

    fn close_folder(&mut self, path: &str) -> TreeStep {
        self.close(path);
        self.rebuild();
        TreeStep::Changed
    }

    fn close(&mut self, path: &str) {
        self.open
            .retain(|other| other != path && !is_inside(other, path));
        self.folders
            .retain(|other, _| other != path && !is_inside(other, path));
    }

    fn store(&mut self, path: &str, state: FolderState) {
        if !path.is_empty() && !self.open.contains(path) {
            return;
        }
        self.folders.insert(path.to_string(), state);
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::with_capacity(self.rows.len());
        self.push_rows("", 0, &mut rows);
        let before = self
            .selected
            .map(|at| (at, std::mem::take(&mut self.rows[at].path)));
        self.rows = rows;

        let find = |path: &str| {
            self.rows
                .iter()
                .position(|row| row.selectable() && row.path == path)
        };
        if let Some(row) = self.wanted.as_deref().and_then(find) {
            self.selected = Some(row);
            self.wanted = None;
            return;
        }
        let (at, same) = match &before {
            Some((at, path)) => (*at, find(path)),
            None => (0, None),
        };
        self.selected = same.or_else(|| {
            (0..self.rows.len())
                .filter(|&row| self.rows[row].selectable())
                .min_by_key(|row| row.abs_diff(at))
        });
    }

    fn push_rows(&self, folder: &str, depth: usize, rows: &mut Vec<TreeRow>) {
        let note = |kind| TreeRow {
            path: folder.to_string(),
            depth,
            kind,
        };
        let listing = match self.folders.get(folder) {
            None => return rows.push(note(RowKind::Loading)),
            Some(FolderState::Failed) => return rows.push(note(RowKind::Failed)),
            Some(FolderState::Listed(listing)) => listing,
        };
        for entry in &listing.entries {
            let path = if folder.is_empty() {
                entry.name.clone()
            } else {
                format!("{folder}/{}", entry.name)
            };
            let open = entry.kind == EntryKind::Folder && self.open.contains(&path);
            rows.push(TreeRow {
                path: path.clone(),
                depth,
                kind: match entry.kind {
                    EntryKind::Folder => RowKind::Folder { open },
                    EntryKind::File => RowKind::File,
                    EntryKind::FolderLink => RowKind::FolderLink,
                },
            });
            if open {
                self.push_rows(&path, depth + 1, rows);
            }
        }
        if listing.cut {
            rows.push(note(RowKind::Cut));
        } else if listing.entries.is_empty() {
            rows.push(note(RowKind::Empty));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("hw-tree-{tag}-{}-{seq}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn read_folder_ordena_tipos_mayusculas_tildes_y_enlaces() {
        let dir = TempDir::new("orden");
        let destino_externo = TempDir::new("destino");

        std::fs::create_dir(dir.0.join("Beta")).unwrap();
        std::fs::create_dir(dir.0.join("alpha")).unwrap();
        std::fs::create_dir(dir.0.join("Árbol")).unwrap();
        std::fs::write(dir.0.join("Zebra.txt"), "").unwrap();
        std::fs::write(dir.0.join("archivo.txt"), "").unwrap();
        std::fs::write(dir.0.join("Bote.txt"), "").unwrap();
        std::fs::write(dir.0.join("Ñandú.txt"), "").unwrap();

        let archivo_externo = destino_externo.0.join("externo.txt");
        std::fs::write(&archivo_externo, "hola").unwrap();

        symlink(&destino_externo.0, dir.0.join("enlace-carpeta")).unwrap();
        symlink(&archivo_externo, dir.0.join("enlace-archivo")).unwrap();
        symlink(
            destino_externo.0.join("inexistente"),
            dir.0.join("enlace-roto"),
        )
        .unwrap();

        let listing = read_folder(&dir.0).unwrap();
        assert!(!listing.cut);
        assert_eq!(
            listing.entries,
            vec![
                Entry {
                    name: "alpha".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "Beta".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "enlace-carpeta".into(),
                    kind: EntryKind::FolderLink,
                },
                Entry {
                    name: "Árbol".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "archivo.txt".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "Bote.txt".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "enlace-archivo".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "enlace-roto".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "Zebra.txt".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "Ñandú.txt".into(),
                    kind: EntryKind::File,
                },
            ]
        );
    }

    #[test]
    fn sort_entries_desempata_por_nombre_exacto() {
        let mut entries = vec![
            Entry {
                name: "alpha".into(),
                kind: EntryKind::File,
            },
            Entry {
                name: "Alpha".into(),
                kind: EntryKind::File,
            },
            Entry {
                name: "carpeta".into(),
                kind: EntryKind::FolderLink,
            },
            Entry {
                name: "Carpeta".into(),
                kind: EntryKind::Folder,
            },
        ];
        sort_entries(&mut entries);
        assert_eq!(
            entries,
            vec![
                Entry {
                    name: "Carpeta".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "carpeta".into(),
                    kind: EntryKind::FolderLink,
                },
                Entry {
                    name: "Alpha".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "alpha".into(),
                    kind: EntryKind::File,
                },
            ]
        );
    }

    #[test]
    fn read_folder_omite_git_y_no_baja_a_subcarpetas() {
        let dir = TempDir::new("omit-git");
        std::fs::create_dir(dir.0.join(".git")).unwrap();
        std::fs::write(dir.0.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("sub/interno.txt"), "").unwrap();
        std::fs::write(dir.0.join("raiz.txt"), "").unwrap();

        let listing = read_folder(&dir.0).unwrap();
        assert!(!listing.cut);
        assert_eq!(
            listing.entries,
            vec![
                Entry {
                    name: "sub".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "raiz.txt".into(),
                    kind: EntryKind::File,
                },
            ]
        );
    }

    #[test]
    fn read_folder_corta_al_superar_max_entries() {
        let dir = TempDir::new("max-entries");
        for i in 0..MAX_ENTRIES {
            std::fs::File::create(dir.0.join(format!("f{i:05}"))).unwrap();
        }

        let exact = read_folder(&dir.0).unwrap();
        assert_eq!(exact.entries.len(), MAX_ENTRIES);
        assert!(!exact.cut);

        std::fs::File::create(dir.0.join(format!("f{MAX_ENTRIES:05}"))).unwrap();

        let over = read_folder(&dir.0).unwrap();
        assert_eq!(over.entries.len(), MAX_ENTRIES);
        assert!(over.cut);
    }

    #[test]
    fn parse_ignored_decodifica_normales_espacios_tildes_comillas_octales_y_descarta_rotas() {
        let raw = concat!(
            "./normal.txt\n",
            "./con espacios.txt\n",
            "./canción.txt\n",
            "\"./con \\\"comillas\\\".txt\"\n",
            "\"./caf\\303\\251.txt\"\n",
            "\"./escapes\\\\\\n\\t\\r\\a\\b\\f\\v.txt\"\n",
            "\n",
            "\"./mal cerrada.txt\n",
            "\"./escapada al final\\\"\n",
            "\"./basura\"extra\n",
            "\"./escape-invalido\\x.txt\"\n",
        );

        let parsed = parse_ignored(raw);
        let expected: HashSet<String> = [
            "normal.txt",
            "con espacios.txt",
            "canción.txt",
            "con \"comillas\".txt",
            "café.txt",
            "escapes\\\n\t\r\x07\x08\x0c\x0b.txt",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        assert_eq!(parsed, expected);
    }

    #[test]
    fn remove_ignored_conserva_orden_y_cut() {
        let mut listing = Listing {
            entries: vec![
                Entry {
                    name: "src".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "target".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "Cargo.toml".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "debug.log".into(),
                    kind: EntryKind::File,
                },
            ],
            cut: true,
        };
        let ignored: HashSet<String> = ["target".into(), "debug.log".into()].into_iter().collect();

        listing.remove_ignored(&ignored);

        assert!(listing.cut);
        assert_eq!(
            listing.entries,
            vec![
                Entry {
                    name: "src".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: "Cargo.toml".into(),
                    kind: EntryKind::File,
                },
            ]
        );
    }

    #[test]
    fn change_marks_marca_archivos_carpetas_raiz_y_ultima_gana() {
        let empty = ChangeMarks::new(std::iter::empty());
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert!(!empty.folder(""));

        let marks = ChangeMarks::new(
            [
                ("a/b/c.rs", ChangeKind::Added),
                ("a/b/c.rs", ChangeKind::Modified),
                ("README.md", ChangeKind::Untracked),
            ]
            .into_iter(),
        );

        assert!(!marks.is_empty());
        assert_eq!(marks.len(), 2);
        assert_eq!(marks.file("a/b/c.rs"), Some(ChangeKind::Modified));
        assert_eq!(marks.file("README.md"), Some(ChangeKind::Untracked));
        assert_eq!(marks.file("otro.rs"), None);
        assert!(marks.folder("a/b"));
        assert!(marks.folder("a"));
        assert!(marks.folder(""));
        assert!(!marks.folder("a/b/c.rs"));
        assert!(!marks.folder("otra"));
    }

    #[test]
    fn in_git_repo_detecta_git_como_carpeta_y_como_archivo() {
        let fuera = TempDir::new("sin-git");
        assert!(!in_git_repo(&fuera.0));

        let repo_dir = TempDir::new("git-dir");
        std::fs::create_dir(repo_dir.0.join(".git")).unwrap();
        let sub_dir = repo_dir.0.join("src/nested");
        std::fs::create_dir_all(&sub_dir).unwrap();
        assert!(in_git_repo(&repo_dir.0));
        assert!(in_git_repo(&sub_dir));

        let repo_file = TempDir::new("git-file");
        std::fs::write(repo_file.0.join(".git"), "gitdir: /tmp/otro\n").unwrap();
        let sub_file = repo_file.0.join("crates/core");
        std::fs::create_dir_all(&sub_file).unwrap();
        assert!(in_git_repo(&repo_file.0));
        assert!(in_git_repo(&sub_file));
    }

    #[test]
    fn git_check_ignore_real_con_ignored_args() {
        let dir = TempDir::new("git-ignore");
        let init = std::process::Command::new("git")
            .current_dir(&dir.0)
            .args(["init", "-b", "main"])
            .output()
            .unwrap();
        assert!(
            init.status.success(),
            "git init falló: {}",
            String::from_utf8_lossy(&init.stderr)
        );

        std::fs::write(
            dir.0.join(".gitignore"),
            "*.log\nbuild/\ncon espacios.tmp\ncanción.tmp\ncon \"comillas\".tmp\n:x\na\\*b\n\\[z]\n",
        )
        .unwrap();
        std::fs::create_dir(dir.0.join("build")).unwrap();
        std::fs::create_dir(dir.0.join("src")).unwrap();
        std::fs::write(dir.0.join("app.log"), "").unwrap();
        std::fs::write(dir.0.join("con espacios.tmp"), "").unwrap();
        std::fs::write(dir.0.join("canción.tmp"), "").unwrap();
        std::fs::write(dir.0.join("con \"comillas\".tmp"), "").unwrap();
        for name in [":x", "a*b", "[z]", "acb", "z"] {
            std::fs::write(dir.0.join(name), "").unwrap();
        }
        std::fs::write(dir.0.join("keep.rs"), "").unwrap();

        let mut listing = read_folder(&dir.0).unwrap();
        let out = std::process::Command::new("git")
            .current_dir(&dir.0)
            .args(ignored_args(&listing))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git check-ignore falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let stdout = String::from_utf8(out.stdout).unwrap();
        let ignored = parse_ignored(&stdout);
        listing.remove_ignored(&ignored);

        assert_eq!(
            listing.entries,
            vec![
                Entry {
                    name: "src".into(),
                    kind: EntryKind::Folder,
                },
                Entry {
                    name: ".gitignore".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "acb".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "keep.rs".into(),
                    kind: EntryKind::File,
                },
                Entry {
                    name: "z".into(),
                    kind: EntryKind::File,
                },
            ]
        );
    }

    fn listing(names: &[&str]) -> Listing {
        let entry = |name: &str, kind| Entry {
            name: name.into(),
            kind,
        };
        Listing {
            entries: names
                .iter()
                .map(|name| {
                    if let Some(folder) = name.strip_suffix('/') {
                        entry(folder, EntryKind::Folder)
                    } else if let Some(link) = name.strip_suffix('@') {
                        entry(link, EntryKind::FolderLink)
                    } else {
                        entry(name, EntryKind::File)
                    }
                })
                .collect(),
            cut: false,
        }
    }

    fn open_set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    fn shown(tree: &FileTree) -> Vec<String> {
        tree.rows()
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let mark = if tree.selected() == Some(at) { ">" } else { "" };
                let indent = "  ".repeat(row.depth);
                let text = match row.kind {
                    RowKind::Folder { open: true } => format!("{}/ -", row.path),
                    RowKind::Folder { open: false } => format!("{}/ +", row.path),
                    RowKind::File => row.path.clone(),
                    RowKind::FolderLink => format!("{}@", row.path),
                    other => format!("{other:?}({})", row.path),
                };
                format!("{mark}{indent}{text}")
            })
            .collect()
    }

    fn selected_path(tree: &FileTree) -> &str {
        &tree.selected_row().unwrap().path
    }

    fn select_path(tree: &mut FileTree, path: &str) {
        let row = tree
            .rows()
            .iter()
            .position(|row| row.selectable() && row.path == path)
            .unwrap();
        tree.select(row);
    }

    fn three_levels() -> FileTree {
        let mut tree = FileTree::new(open_set(&["src", "src/ui"]), None);
        tree.set_folder("", listing(&["docs/", "src/", "src-viejo/", "README.md"]));
        tree.set_folder("src", listing(&["ui/", "enlace@", "main.rs"]));
        tree.set_folder("src/ui", listing(&["app.rs", "árbol.rs"]));
        tree
    }

    #[test]
    fn file_tree_muestra_tres_niveles_en_orden() {
        let tree = three_levels();
        assert_eq!(
            shown(&tree),
            [
                ">docs/ +",
                "src/ -",
                "  src/ui/ -",
                "    src/ui/app.rs",
                "    src/ui/árbol.rs",
                "  src/enlace@",
                "  src/main.rs",
                "src-viejo/ +",
                "README.md",
            ]
        );
        assert_eq!(tree.rows()[4].name(), "árbol.rs");
        assert_eq!(tree.rows()[8].name(), "README.md");
        assert_eq!(tree.open_folders(), &open_set(&["src", "src/ui"]));
    }

    #[test]
    fn file_tree_muestra_cargando_vacia_fallida_y_cortada() {
        let mut tree = FileTree::new(open_set(&["", "a", "b", "b/c", "d", "e"]), None);
        assert_eq!(shown(&tree), ["Loading()"]);
        assert_eq!(tree.selected(), None);
        assert_eq!(tree.selected_row(), None);
        assert!(!tree.open_folders().contains(""));

        tree.set_folder("", listing(&["a/", "b/", "d/", "e/"]));
        tree.set_folder("b", listing(&["c/"]));
        tree.set_folder("b/c", listing(&[]));
        tree.set_failed("d");
        let mut cut = listing(&["uno.rs"]);
        cut.cut = true;
        tree.set_folder("e", cut);
        assert_eq!(
            shown(&tree),
            [
                ">a/ -",
                "  Loading(a)",
                "b/ -",
                "  b/c/ -",
                "    Empty(b/c)",
                "d/ -",
                "  Failed(d)",
                "e/ -",
                "  e/uno.rs",
                "  Cut(e)",
            ]
        );
        let selectable: Vec<bool> = tree.rows().iter().map(TreeRow::selectable).collect();
        assert_eq!(
            selectable,
            [
                true, false, true, true, false, true, false, true, true, false
            ]
        );
    }

    #[test]
    fn file_tree_muestra_los_avisos_de_la_raiz() {
        let mut tree = FileTree::new(BTreeSet::new(), None);
        tree.set_folder("", listing(&[]));
        assert_eq!(shown(&tree), ["Empty()"]);
        tree.set_failed("");
        assert_eq!(shown(&tree), ["Failed()"]);
        let mut cut = listing(&["a"]);
        cut.cut = true;
        tree.set_folder("", cut);
        assert_eq!(shown(&tree), [">a", "Cut()"]);
    }

    #[test]
    fn file_tree_to_read_lista_padres_antes_y_omite_las_de_padre_cerrado() {
        let tree = FileTree::new(
            open_set(&["src/ui", "src", "src/ui/x", "docs/a", "src-viejo"]),
            None,
        );
        assert_eq!(
            tree.to_read(),
            ["", "src", "src-viejo", "src/ui", "src/ui/x"]
        );
        assert_eq!(FileTree::new(BTreeSet::new(), None).to_read(), [""]);
    }

    #[test]
    fn file_tree_ignora_lecturas_de_carpetas_cerradas() {
        let mut tree = three_levels();
        let before = shown(&tree);
        tree.set_folder("docs", listing(&["a.md"]));
        tree.set_failed("src-viejo");
        assert_eq!(shown(&tree), before);

        assert_eq!(tree.expand(), TreeStep::Read("docs".into()));
        assert_eq!(shown(&tree)[..2], [">docs/ -", "  Loading(docs)"]);
    }

    #[test]
    fn file_tree_expand_abre_y_despues_entra_al_primer_elemento() {
        let mut tree = three_levels();
        assert_eq!(tree.expand(), TreeStep::Read("docs".into()));
        assert_eq!(tree.expand(), TreeStep::None);
        tree.set_folder("docs", listing(&[]));
        assert_eq!(tree.expand(), TreeStep::None);
        tree.set_folder("docs", listing(&["a.md"]));
        assert_eq!(tree.expand(), TreeStep::Changed);
        assert_eq!(selected_path(&tree), "docs/a.md");
        assert_eq!(tree.expand(), TreeStep::None);
        select_path(&mut tree, "src/enlace");
        assert_eq!(tree.expand(), TreeStep::None);
    }

    #[test]
    fn file_tree_collapse_cierra_olvida_lo_de_dentro_y_respeta_prefijos() {
        let mut tree = three_levels();
        select_path(&mut tree, "src-viejo");
        assert_eq!(tree.expand(), TreeStep::Read("src-viejo".into()));
        tree.set_folder("src-viejo", listing(&["viejo.rs"]));
        select_path(&mut tree, "src");
        assert_eq!(tree.collapse(), TreeStep::Changed);
        assert_eq!(
            shown(&tree),
            [
                "docs/ +",
                ">src/ +",
                "src-viejo/ -",
                "  src-viejo/viejo.rs",
                "README.md",
            ]
        );
        assert_eq!(tree.open_folders(), &open_set(&["src-viejo"]));

        assert_eq!(tree.expand(), TreeStep::Read("src".into()));
        assert_eq!(shown(&tree)[2], "  Loading(src)");
        tree.set_folder("src", listing(&["ui/"]));
        assert_eq!(shown(&tree)[2], "  src/ui/ +");
    }

    #[test]
    fn file_tree_collapse_sube_a_la_carpeta_que_contiene_la_fila() {
        let mut tree = three_levels();
        select_path(&mut tree, "src/ui/app.rs");
        assert_eq!(tree.collapse(), TreeStep::Changed);
        assert_eq!(selected_path(&tree), "src/ui");
        assert_eq!(tree.collapse(), TreeStep::Changed);
        assert_eq!(selected_path(&tree), "src/ui");
        assert_eq!(tree.collapse(), TreeStep::Changed);
        assert_eq!(selected_path(&tree), "src");
        assert_eq!(tree.collapse(), TreeStep::Changed);
        assert_eq!(tree.collapse(), TreeStep::None);
        select_path(&mut tree, "README.md");
        assert_eq!(tree.collapse(), TreeStep::None);
        assert_eq!(selected_path(&tree), "README.md");
    }

    #[test]
    fn file_tree_toggle_abre_y_cierra_solo_carpetas() {
        let mut tree = three_levels();
        assert_eq!(tree.toggle(), TreeStep::Read("docs".into()));
        tree.set_folder("docs", listing(&["a.md"]));
        assert_eq!(tree.toggle(), TreeStep::Changed);
        assert_eq!(tree.rows()[0].kind, RowKind::Folder { open: false });
        assert_eq!(tree.toggle(), TreeStep::Read("docs".into()));
        select_path(&mut tree, "README.md");
        assert_eq!(tree.toggle(), TreeStep::None);
        select_path(&mut tree, "src/enlace");
        assert_eq!(tree.toggle(), TreeStep::None);
    }

    #[test]
    fn file_tree_remove_folder_cierra_la_carpeta_y_sus_subcarpetas() {
        let mut tree = three_levels();
        select_path(&mut tree, "src-viejo");
        tree.expand();
        tree.remove_folder("src");
        assert_eq!(tree.open_folders(), &open_set(&["src-viejo"]));
        assert_eq!(tree.to_read(), ["", "src-viejo"]);
        assert_eq!(selected_path(&tree), "src-viejo");
        assert_eq!(tree.rows()[1].kind, RowKind::Folder { open: false });

        tree.remove_folder("");
        assert_eq!(shown(&tree), ["Failed()"]);
        assert!(tree.open_folders().is_empty());
        assert_eq!(tree.selected(), None);
    }

    #[test]
    fn file_tree_move_by_y_to_edge_saltan_avisos_y_paran_en_los_extremos() {
        let mut tree = FileTree::new(open_set(&["a", "b"]), None);
        assert!(!tree.move_by(1));
        assert!(!tree.to_edge(true));
        tree.set_folder("", listing(&["a/", "b/"]));
        assert_eq!(
            shown(&tree),
            [">a/ -", "  Loading(a)", "b/ -", "  Loading(b)"]
        );
        assert!(!tree.move_by(0));
        assert!(!tree.move_by(-1));
        assert!(tree.move_by(1));
        assert_eq!(selected_path(&tree), "b");
        assert!(!tree.move_by(5));
        assert!(tree.move_by(isize::MIN));
        assert_eq!(selected_path(&tree), "a");
        assert!(tree.to_edge(true));
        assert_eq!(selected_path(&tree), "b");
        assert!(!tree.to_edge(true));
        assert!(tree.to_edge(false));
        assert_eq!(selected_path(&tree), "a");
    }

    #[test]
    fn file_tree_select_rechaza_avisos_y_filas_fuera_de_rango() {
        let mut tree = FileTree::new(open_set(&["a"]), None);
        assert!(!tree.select(0));
        tree.set_folder("", listing(&["a/", "b"]));
        assert!(!tree.select(1));
        assert!(!tree.select(3));
        assert!(!tree.select(0));
        assert!(tree.select(2));
        assert_eq!(tree.selected(), Some(2));
    }

    #[test]
    fn file_tree_wanted_se_elige_al_leer_su_carpeta_y_una_sola_vez() {
        let mut tree = FileTree::new(open_set(&["src", "src/ui"]), Some("src/ui/app.rs".into()));
        tree.set_folder("", listing(&["docs/", "src/"]));
        assert_eq!(selected_path(&tree), "docs");
        tree.set_folder("src", listing(&["ui/"]));
        assert_eq!(selected_path(&tree), "docs");
        tree.set_folder("src/ui", listing(&["app.rs"]));
        assert_eq!(selected_path(&tree), "src/ui/app.rs");

        tree.move_by(-1);
        tree.set_folder("src/ui", listing(&["app.rs", "b.rs"]));
        assert_eq!(selected_path(&tree), "src/ui");
    }

    #[test]
    fn file_tree_wanted_no_se_confunde_con_el_aviso_de_su_carpeta() {
        let mut tree = FileTree::new(open_set(&["src"]), Some("src".into()));
        tree.set_folder("", listing(&["docs/", "src/"]));
        assert_eq!(shown(&tree), ["docs/ +", ">src/ -", "  Loading(src)"]);
    }

    #[test]
    fn file_tree_wanted_se_descarta_si_antes_se_uso_la_seleccion() {
        let actions: [fn(&mut FileTree); 6] = [
            |tree| {
                tree.move_by(1);
            },
            |tree| {
                tree.to_edge(true);
            },
            |tree| {
                tree.select(1);
            },
            |tree| {
                tree.expand();
            },
            |tree| {
                tree.collapse();
            },
            |tree| {
                tree.toggle();
            },
        ];
        for action in actions {
            let mut tree = FileTree::new(open_set(&["src"]), Some("src/main.rs".into()));
            tree.set_folder("", listing(&["docs/", "lib/", "src/"]));
            action(&mut tree);
            let chosen = selected_path(&tree).to_string();
            tree.set_folder("src", listing(&["main.rs"]));
            assert_eq!(selected_path(&tree), chosen);
        }

        let mut tree = FileTree::new(BTreeSet::new(), Some("b".into()));
        tree.move_by(1);
        tree.set_folder("", listing(&["a", "b"]));
        assert_eq!(selected_path(&tree), "b");
    }

    #[test]
    fn file_tree_conserva_la_ruta_elegida_o_pasa_a_la_mas_cercana() {
        let mut tree = three_levels();
        select_path(&mut tree, "src");
        tree.set_folder("", listing(&["a/", "docs/", "src/", "README.md"]));
        assert_eq!(selected_path(&tree), "src");
        assert_eq!(tree.selected(), Some(2));

        tree.set_folder("", listing(&["a/", "docs/", "README.md"]));
        assert_eq!(selected_path(&tree), "README.md");
        tree.set_folder("", listing(&["a/", "docs/"]));
        assert_eq!(selected_path(&tree), "docs");
        tree.set_folder("", listing(&[]));
        assert_eq!(tree.selected(), None);
        tree.set_folder("", listing(&["x", "y"]));
        assert_eq!(selected_path(&tree), "x");
    }
}
