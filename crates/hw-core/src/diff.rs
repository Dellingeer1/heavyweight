#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
    pub no_newline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub section: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub hunks: Vec<Hunk>,
    pub binary: bool,
    pub truncated: bool,
}

pub fn parse_file_diff(out: &str, truncated: bool) -> FileDiff {
    let mut diff = FileDiff {
        hunks: Vec::new(),
        binary: false,
        truncated,
    };

    let mut lines = out.split('\n');
    if out.ends_with('\n') || truncated {
        lines.next_back();
    }

    let mut old_left: u32 = 0;
    let mut new_left: u32 = 0;
    let mut cur_old: u32 = 0;
    let mut cur_new: u32 = 0;

    for raw in lines {
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if old_left > 0 || new_left > 0 {
            if line.is_empty() {
                if let Some(hunk) = diff.hunks.last_mut() {
                    hunk.lines.push(DiffLine {
                        kind: LineKind::Context,
                        old_line: Some(cur_old),
                        new_line: Some(cur_new),
                        text: String::new(),
                        no_newline: false,
                    });
                }
                cur_old = cur_old.saturating_add(1);
                cur_new = cur_new.saturating_add(1);
                old_left = old_left.saturating_sub(1);
                new_left = new_left.saturating_sub(1);
                continue;
            }

            if let Some(rest) = line.strip_prefix(' ') {
                if let Some(hunk) = diff.hunks.last_mut() {
                    hunk.lines.push(DiffLine {
                        kind: LineKind::Context,
                        old_line: Some(cur_old),
                        new_line: Some(cur_new),
                        text: rest.to_string(),
                        no_newline: false,
                    });
                }
                cur_old = cur_old.saturating_add(1);
                cur_new = cur_new.saturating_add(1);
                old_left = old_left.saturating_sub(1);
                new_left = new_left.saturating_sub(1);
                continue;
            }

            if let Some(rest) = line.strip_prefix('-') {
                if let Some(hunk) = diff.hunks.last_mut() {
                    hunk.lines.push(DiffLine {
                        kind: LineKind::Removed,
                        old_line: Some(cur_old),
                        new_line: None,
                        text: rest.to_string(),
                        no_newline: false,
                    });
                }
                cur_old = cur_old.saturating_add(1);
                old_left = old_left.saturating_sub(1);
                continue;
            }

            if let Some(rest) = line.strip_prefix('+') {
                if let Some(hunk) = diff.hunks.last_mut() {
                    hunk.lines.push(DiffLine {
                        kind: LineKind::Added,
                        old_line: None,
                        new_line: Some(cur_new),
                        text: rest.to_string(),
                        no_newline: false,
                    });
                }
                cur_new = cur_new.saturating_add(1);
                new_left = new_left.saturating_sub(1);
                continue;
            }

            if line.starts_with('\\') {
                mark_no_newline(&mut diff);
                continue;
            }

            old_left = 0;
            new_left = 0;
        }

        if line.starts_with("@@ ") {
            if let Some(hunk) = parse_hunk_header(line) {
                old_left = hunk.old_count;
                new_left = hunk.new_count;
                cur_old = hunk.old_start;
                cur_new = hunk.new_start;
                diff.hunks.push(hunk);
            }
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            diff.binary = true;
        } else if line.starts_with('\\') {
            mark_no_newline(&mut diff);
        }
    }

    diff
}

fn mark_no_newline(diff: &mut FileDiff) {
    if let Some(last_line) = diff.hunks.last_mut().and_then(|h| h.lines.last_mut()) {
        last_line.no_newline = true;
    }
}

fn parse_hunk_header(line: &str) -> Option<Hunk> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, tail) = rest.split_once(" @@")?;
    if !tail.is_empty() && !tail.starts_with(' ') {
        return None;
    }
    let (old_part, new_part) = ranges.split_once(' ')?;
    let (old_start, old_count) = parse_range(old_part.strip_prefix('-')?)?;
    let (new_start, new_count) = parse_range(new_part.strip_prefix('+')?)?;
    Some(Hunk {
        old_start,
        old_count,
        new_start,
        new_count,
        section: tail.trim().to_string(),
        lines: Vec::new(),
    })
}

fn parse_range(s: &str) -> Option<(u32, u32)> {
    match s.split_once(',') {
        Some((start, count)) => Some((parse_u32(start)?, parse_u32(count)?)),
        None => Some((parse_u32(s)?, 1)),
    }
}

fn parse_u32(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(
        kind: LineKind,
        old_line: Option<u32>,
        new_line: Option<u32>,
        text: &str,
        no_newline: bool,
    ) -> DiffLine {
        DiffLine {
            kind,
            old_line,
            new_line,
            text: text.to_string(),
            no_newline,
        }
    }

    #[test]
    fn modificado_con_dos_fragmentos_y_numeros_de_linea() {
        let raw = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -12,3 +12,4 @@ fn primero()
 contexto
-vieja
+nueva
+extra
 fin
@@ -40 +41,2 @@   fn segundo()  
-\tantes
+\tdespues
+otra
";

        let diff = parse_file_diff(raw, false);
        assert!(!diff.binary);
        assert!(!diff.truncated);
        assert_eq!(diff.hunks.len(), 2);

        assert_eq!(
            diff.hunks[0],
            Hunk {
                old_start: 12,
                old_count: 3,
                new_start: 12,
                new_count: 4,
                section: "fn primero()".to_string(),
                lines: vec![
                    line(LineKind::Context, Some(12), Some(12), "contexto", false),
                    line(LineKind::Removed, Some(13), None, "vieja", false),
                    line(LineKind::Added, None, Some(13), "nueva", false),
                    line(LineKind::Added, None, Some(14), "extra", false),
                    line(LineKind::Context, Some(14), Some(15), "fin", false),
                ],
            }
        );

        assert_eq!(
            diff.hunks[1],
            Hunk {
                old_start: 40,
                old_count: 1,
                new_start: 41,
                new_count: 2,
                section: "fn segundo()".to_string(),
                lines: vec![
                    line(LineKind::Removed, Some(40), None, "\tantes", false),
                    line(LineKind::Added, None, Some(41), "\tdespues", false),
                    line(LineKind::Added, None, Some(42), "otra", false),
                ],
            }
        );
    }

    #[test]
    fn archivo_nuevo() {
        let raw = "\
diff --git a/nuevo.txt b/nuevo.txt
new file mode 100644
index 0000000..abcdef0
--- /dev/null
+++ b/nuevo.txt
@@ -0,0 +1,2 @@
+primera
+segunda
";

        let diff = parse_file_diff(raw, false);
        assert!(!diff.binary);
        assert!(!diff.truncated);
        assert_eq!(
            diff.hunks,
            vec![Hunk {
                old_start: 0,
                old_count: 0,
                new_start: 1,
                new_count: 2,
                section: String::new(),
                lines: vec![
                    line(LineKind::Added, None, Some(1), "primera", false),
                    line(LineKind::Added, None, Some(2), "segunda", false),
                ],
            }]
        );
    }

    #[test]
    fn renombre_sin_cambios() {
        let raw = "\
diff --git a/antes.rs b/despues.rs
similarity index 100%
rename from antes.rs
rename to despues.rs
";

        let diff = parse_file_diff(raw, false);
        assert_eq!(diff, FileDiff::default());
    }

    #[test]
    fn sin_salto_final_en_ambos_lados() {
        let raw = "\
@@ -1,2 +1,2 @@
 igual
-vieja
\\ No newline at end of file
+nueva
\\ No newline at end of file
";

        let diff = parse_file_diff(raw, false);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(
            diff.hunks[0].lines,
            vec![
                line(LineKind::Context, Some(1), Some(1), "igual", false),
                line(LineKind::Removed, Some(2), None, "vieja", true),
                line(LineKind::Added, None, Some(2), "nueva", true),
            ]
        );
    }

    #[test]
    fn lineas_con_doble_guion_y_doble_mas() {
        let raw = "\
--- a/doc.md
+++ b/doc.md
@@ -1,1 +1,1 @@
--- quitar
+++ agregar
";

        let diff = parse_file_diff(raw, false);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(
            diff.hunks[0].lines,
            vec![
                line(LineKind::Removed, Some(1), None, "-- quitar", false),
                line(LineKind::Added, None, Some(1), "++ agregar", false),
            ]
        );
    }

    #[test]
    fn crlf() {
        let raw = "@@ -1,3 +1,3 @@ titulo\r\n contexto\r\n\r\n-vieja\r\n+nueva\r\n";

        let diff = parse_file_diff(raw, false);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.hunks[0].section, "titulo");
        assert_eq!(
            diff.hunks[0].lines,
            vec![
                line(LineKind::Context, Some(1), Some(1), "contexto", false),
                line(LineKind::Context, Some(2), Some(2), "", false),
                line(LineKind::Removed, Some(3), None, "vieja", false),
                line(LineKind::Added, None, Some(3), "nueva", false),
            ]
        );
    }

    #[test]
    fn binario() {
        let diff_files = parse_file_diff(
            "diff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\n",
            false,
        );
        assert!(diff_files.binary);
        assert!(diff_files.hunks.is_empty());

        let diff_patch = parse_file_diff(
            "diff --git a/img.png b/img.png\nGIT binary patch\nliteral 0\n",
            false,
        );
        assert!(diff_patch.binary);
        assert!(diff_patch.hunks.is_empty());
    }

    #[test]
    fn salida_cortada_a_mitad_de_linea() {
        let raw = "@@ -1,3 +1,3 @@\n uno\n-dos\n+tres_cort";

        let diff = parse_file_diff(raw, true);
        assert!(diff.truncated);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(
            diff.hunks[0].lines,
            vec![
                line(LineKind::Context, Some(1), Some(1), "uno", false),
                line(LineKind::Removed, Some(2), None, "dos", false),
            ]
        );
    }

    #[test]
    fn encabezado_ilegible() {
        let raw = "\
@@ -abc,2 +1,2 @@ roto
-no_debe_entrar
@@ -1,2 +1,2
-tampoco
@@ -1,1 +1,1 @@ valido
-si
+tambien
";

        let diff = parse_file_diff(raw, false);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.hunks[0].section, "valido");
        assert_eq!(
            diff.hunks[0].lines,
            vec![
                line(LineKind::Removed, Some(1), None, "si", false),
                line(LineKind::Added, None, Some(1), "tambien", false),
            ]
        );
    }
}
