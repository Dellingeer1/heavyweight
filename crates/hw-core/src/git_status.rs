const MAX_COUNTER: u32 = 999;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitStatus {
    pub branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub changed: u32,
}

pub fn status_args() -> Vec<String> {
    vec![
        "status".into(),
        "--porcelain=v2".into(),
        "--branch".into(),
        "--untracked-files=all".into(),
    ]
}

pub fn unpushed_args(base: &str) -> Vec<String> {
    vec![
        "rev-list".into(),
        "--count".into(),
        "HEAD".into(),
        "--not".into(),
        base.into(),
        "--remotes".into(),
    ]
}

fn parse_unsigned(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

fn parse_ab(value: &str) -> Option<(u32, u32)> {
    let mut parts = value.split_whitespace();
    let ahead_str = parts.next()?.strip_prefix('+')?;
    let behind_str = parts.next()?.strip_prefix('-')?;
    if parts.next().is_some() {
        return None;
    }
    Some((parse_unsigned(ahead_str)?, parse_unsigned(behind_str)?))
}

pub fn parse_status(out: &str) -> Option<GitStatus> {
    let mut status = GitStatus::default();
    let mut has_branch_head = false;

    for line in out.lines() {
        if let Some(value) = line.strip_prefix("# branch.head ") {
            has_branch_head = true;
            status.branch = if value.is_empty() || value == "(detached)" {
                None
            } else {
                Some(value.to_string())
            };
        } else if let Some(value) = line.strip_prefix("# branch.oid ") {
            status.head = if value.is_empty() || value == "(initial)" {
                None
            } else {
                Some(value.to_string())
            };
        } else if let Some(value) = line.strip_prefix("# branch.upstream ") {
            status.upstream = if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            };
        } else if let Some(value) = line.strip_prefix("# branch.ab ") {
            if let Some((ahead, behind)) = parse_ab(value) {
                status.ahead = Some(ahead);
                status.behind = Some(behind);
            } else {
                status.ahead = None;
                status.behind = None;
            }
        } else if line.starts_with("1 ")
            || line.starts_with("2 ")
            || line.starts_with("u ")
            || line.starts_with("? ")
        {
            status.changed = status.changed.saturating_add(1);
        }
    }

    if !has_branch_head {
        return None;
    }
    Some(status)
}

fn format_capped(n: u32) -> String {
    if n > MAX_COUNTER {
        format!("{MAX_COUNTER}+")
    } else {
        n.to_string()
    }
}

impl GitStatus {
    pub fn needs_unpushed_count(&self) -> bool {
        self.head.is_some() && self.upstream.is_none() && self.ahead.is_none()
    }

    pub fn is_clean(&self) -> bool {
        self.changed == 0 && self.ahead.unwrap_or(0) == 0 && self.behind.unwrap_or(0) == 0
    }

    pub fn counters(&self) -> String {
        let mut parts = Vec::with_capacity(3);
        if self.changed > 0 {
            parts.push(format!("±{}", format_capped(self.changed)));
        }
        if let Some(ahead) = self.ahead
            && ahead > 0
        {
            parts.push(format!("↑{}", format_capped(ahead)));
        }
        if let Some(behind) = self.behind
            && behind > 0
        {
            parts.push(format!("↓{}", format_capped(behind)));
        }
        parts.join(" ")
    }

    pub fn describe(&self) -> Vec<String> {
        let mut parts = Vec::with_capacity(3);
        if self.changed == 1 {
            parts.push("1 archivo sin commitear".to_string());
        } else if self.changed > 1 {
            parts.push(format!("{} archivos sin commitear", self.changed));
        }
        if let Some(ahead) = self.ahead {
            if ahead == 1 {
                parts.push("1 commit sin subir".to_string());
            } else if ahead > 1 {
                parts.push(format!("{ahead} commits sin subir"));
            }
        }
        if let Some(behind) = self.behind {
            if behind == 1 {
                parts.push("1 commit por bajar".to_string());
            } else if behind > 1 {
                parts.push(format!("{behind} commits por bajar"));
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructores_de_argumentos() {
        assert_eq!(
            status_args(),
            [
                "status",
                "--porcelain=v2",
                "--branch",
                "--untracked-files=all",
            ]
        );
        assert_eq!(
            unpushed_args("origin/main"),
            [
                "rev-list",
                "--count",
                "HEAD",
                "--not",
                "origin/main",
                "--remotes",
            ]
        );
    }

    #[test]
    fn parse_status_salida_vacia_o_sin_branch_head() {
        assert_eq!(parse_status(""), None);
        assert_eq!(parse_status("   \n\n"), None);
        assert_eq!(
            parse_status("# branch.oid 8bd2ae3b21859009cc72088d7e4ed917ba127269\n"),
            None
        );
        assert_eq!(parse_status("? archivo.txt\n"), None);
    }

    #[test]
    fn parse_status_ejemplo_completo_con_renombrado_y_conflicto() {
        let salida = concat!(
            "# branch.oid 8bd2ae3b21859009cc72088d7e4ed917ba127269\n",
            "# branch.head main\n",
            "# branch.upstream origin/main\n",
            "# branch.ab +2 -1\n",
            "2 R. N... 100644 100644 100644 f0cb f0cb R100 src/b.txt\tsrc/a.txt\n",
            "1 .M N... 100644 100644 100644 3e27 3e27 src/c.txt\n",
            "u UU N... 100644 100644 100644 100644 aa bb cc src/d.txt\n",
            "? nuevo/a/1\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(
            status,
            GitStatus {
                branch: Some("main".into()),
                head: Some("8bd2ae3b21859009cc72088d7e4ed917ba127269".into()),
                upstream: Some("origin/main".into()),
                ahead: Some(2),
                behind: Some(1),
                changed: 4,
            }
        );
        assert!(!status.needs_unpushed_count());
        assert!(!status.is_clean());
        assert_eq!(status.counters(), "±4 ↑2 ↓1");
        assert_eq!(
            status.describe(),
            vec![
                "4 archivos sin commitear",
                "2 commits sin subir",
                "1 commit por bajar",
            ]
        );
    }

    #[test]
    fn parse_status_repo_sin_commits() {
        let salida = concat!(
            "# branch.oid (initial)\n",
            "# branch.head main\n",
            "? README.md\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(
            status,
            GitStatus {
                branch: Some("main".into()),
                head: None,
                upstream: None,
                ahead: None,
                behind: None,
                changed: 1,
            }
        );
        assert!(!status.needs_unpushed_count());
        assert!(!status.is_clean());
    }

    #[test]
    fn parse_status_head_suelto() {
        let salida = concat!(
            "# branch.oid 1234567890abcdef1234567890abcdef12345678\n",
            "# branch.head (detached)\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(
            status,
            GitStatus {
                branch: None,
                head: Some("1234567890abcdef1234567890abcdef12345678".into()),
                upstream: None,
                ahead: None,
                behind: None,
                changed: 0,
            }
        );
        assert!(status.needs_unpushed_count());
        assert!(status.is_clean());
        assert_eq!(status.counters(), "");
        assert!(status.describe().is_empty());
    }

    #[test]
    fn parse_status_sin_upstream() {
        let salida = concat!(
            "# branch.oid abcdef1234567890abcdef1234567890abcdef12\n",
            "# branch.head feat/nueva\n",
        );
        let mut status = parse_status(salida).unwrap();
        assert_eq!(status.branch.as_deref(), Some("feat/nueva"));
        assert_eq!(status.upstream, None);
        assert_eq!(status.ahead, None);
        assert_eq!(status.behind, None);
        assert!(status.needs_unpushed_count());
        assert!(status.is_clean());

        status.ahead = Some(3);
        assert!(!status.needs_unpushed_count());
        assert!(!status.is_clean());
    }

    #[test]
    fn parse_status_upstream_borrado_en_el_remoto() {
        let salida = concat!(
            "# branch.oid abcdef1234567890abcdef1234567890abcdef12\n",
            "# branch.head feat/vieja\n",
            "# branch.upstream origin/feat/vieja\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(status.upstream.as_deref(), Some("origin/feat/vieja"));
        assert_eq!(status.ahead, None);
        assert_eq!(status.behind, None);
        assert!(!status.needs_unpushed_count());
        assert!(status.is_clean());
    }

    #[test]
    fn parse_status_branch_ab_mal_formado() {
        let casos = [
            "# branch.ab +2\n",
            "# branch.ab 2 1\n",
            "# branch.ab -2 +1\n",
            "# branch.ab +dos -1\n",
            "# branch.ab +2 -uno\n",
            "# branch.ab ++2 -1\n",
            "# branch.ab +2 --1\n",
            "# branch.ab +2 -1 extra\n",
            "# branch.ab \n",
        ];
        for linea_ab in casos {
            let salida = format!(
                "# branch.oid deadbeef\n# branch.head main\n# branch.upstream origin/main\n{linea_ab}"
            );
            let status = parse_status(&salida).unwrap();
            assert_eq!(status.ahead, None, "falló con {linea_ab:?}");
            assert_eq!(status.behind, None, "falló con {linea_ab:?}");
        }
    }

    #[test]
    fn parse_status_renombrado_cuenta_uno() {
        let salida = concat!(
            "# branch.oid deadbeef\n",
            "# branch.head main\n",
            "2 R. N... 100644 100644 100644 f0cb f0cb R100 nuevo.txt\tviejo.txt\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(status.changed, 1);
    }

    #[test]
    fn parse_status_conflicto_cuenta_como_cambio() {
        let salida = concat!(
            "# branch.oid deadbeef\n",
            "# branch.head main\n",
            "u UU N... 100644 100644 100644 100644 aa bb cc conflicto.rs\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(status.changed, 1);
    }

    #[test]
    fn parse_status_ignorados_y_otras_lineas_no_cuentan() {
        let salida = concat!(
            "# branch.oid deadbeef\n",
            "# branch.head main\n",
            "# branch.ab +0 -0\n",
            "# stash 2\n",
            "! target/debug/app\n",
            "! .DS_Store\n",
            "linea cualquiera\n",
            "1.sin_espacio\n",
            "? sin_seguimiento.txt\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(status.changed, 1);
        assert_eq!(status.ahead, Some(0));
        assert_eq!(status.behind, Some(0));
        assert!(!status.is_clean());
        assert_eq!(status.counters(), "±1");
    }

    #[test]
    fn parse_status_rama_con_barra_y_tildes() {
        let salida = concat!(
            "# branch.oid deadbeef\n",
            "# branch.head feat/diseño/canción-ñandú\n",
            "# branch.upstream origin/feat/diseño/canción-ñandú\n",
            "# branch.ab +0 -0\n",
        );
        let status = parse_status(salida).unwrap();
        assert_eq!(status.branch.as_deref(), Some("feat/diseño/canción-ñandú"));
        assert_eq!(
            status.upstream.as_deref(),
            Some("origin/feat/diseño/canción-ñandú")
        );
        assert!(status.is_clean());
        assert_eq!(status.counters(), "");
        assert!(status.describe().is_empty());
    }

    #[test]
    fn describe_y_counters_singular_y_plural() {
        let singular = GitStatus {
            branch: Some("main".into()),
            head: Some("deadbeef".into()),
            upstream: Some("origin/main".into()),
            ahead: Some(1),
            behind: Some(1),
            changed: 1,
        };
        assert_eq!(singular.counters(), "±1 ↑1 ↓1");
        assert_eq!(
            singular.describe(),
            vec![
                "1 archivo sin commitear",
                "1 commit sin subir",
                "1 commit por bajar",
            ]
        );

        let plural = GitStatus {
            branch: Some("main".into()),
            head: Some("deadbeef".into()),
            upstream: Some("origin/main".into()),
            ahead: Some(2),
            behind: Some(4),
            changed: 3,
        };
        assert_eq!(plural.counters(), "±3 ↑2 ↓4");
        assert_eq!(
            plural.describe(),
            vec![
                "3 archivos sin commitear",
                "2 commits sin subir",
                "4 commits por bajar",
            ]
        );

        let solo_subir = GitStatus {
            ahead: Some(5),
            behind: Some(0),
            changed: 0,
            ..GitStatus::default()
        };
        assert!(!solo_subir.is_clean());
        assert_eq!(solo_subir.counters(), "↑5");
        assert_eq!(solo_subir.describe(), vec!["5 commits sin subir"]);
    }

    #[test]
    fn counters_tope_de_999_y_describe_sin_tope() {
        let en_limite = GitStatus {
            changed: 999,
            ahead: Some(999),
            behind: Some(999),
            ..GitStatus::default()
        };
        assert_eq!(en_limite.counters(), "±999 ↑999 ↓999");
        assert_eq!(
            en_limite.describe(),
            vec![
                "999 archivos sin commitear",
                "999 commits sin subir",
                "999 commits por bajar",
            ]
        );

        let sobre_limite = GitStatus {
            changed: 1000,
            ahead: Some(1250),
            behind: Some(10000),
            ..GitStatus::default()
        };
        assert_eq!(sobre_limite.counters(), "±999+ ↑999+ ↓999+");
        assert_eq!(
            sobre_limite.describe(),
            vec![
                "1000 archivos sin commitear",
                "1250 commits sin subir",
                "10000 commits por bajar",
            ]
        );
    }
}
