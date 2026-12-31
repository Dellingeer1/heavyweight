use hw_core::git_status::GitStatus;
use hw_core::theme::{Color, Theme};
use hw_core::{PrChecks, PrPhase, PrStatus};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProjectGit {
    pub branch: String,
    pub counters: String,
    pub pr: Option<(String, Color)>,
    pub tooltip: String,
}

fn checks_mark(checks: PrChecks, theme: &Theme) -> (&'static str, Color) {
    match checks {
        PrChecks::Failed => (" ✗", theme.blocked),
        PrChecks::Pending => (" …", theme.text_dim),
        PrChecks::Passed => (" ✓", theme.done),
        PrChecks::None => ("", theme.text_dim),
    }
}

fn checks_severity(checks: PrChecks) -> u8 {
    match checks {
        PrChecks::None => 0,
        PrChecks::Passed => 1,
        PrChecks::Pending => 2,
        PrChecks::Failed => 3,
    }
}

pub(super) fn project_prs(
    prs: &[(u64, Option<&PrStatus>)],
    theme: &Theme,
) -> Option<(String, Color, String)> {
    let open: Vec<(u64, PrChecks)> = prs
        .iter()
        .filter(|(_, status)| status.is_none_or(|s| s.phase == PrPhase::Open))
        .map(|&(number, status)| (number, status.map_or(PrChecks::None, |s| s.checks)))
        .collect();
    if open.is_empty() {
        return None;
    }
    if open.len() == 1 {
        let (number, checks) = open[0];
        let (mark, color) = checks_mark(checks, theme);
        let label = format!("#{number}{mark}");
        let tooltip = match checks {
            PrChecks::Failed => format!("PR #{number} con checks fallidos"),
            PrChecks::Pending => format!("PR #{number} con checks en curso"),
            PrChecks::Passed => format!("PR #{number} con checks en verde"),
            PrChecks::None => format!("PR #{number}"),
        };
        return Some((label, color, tooltip));
    }
    let worst = open
        .iter()
        .map(|&(_, checks)| checks)
        .max_by_key(|&checks| checks_severity(checks))
        .unwrap_or(PrChecks::None);
    let (mark, color) = checks_mark(worst, theme);
    let label = format!("{} PR{mark}", open.len());
    let failed = open
        .iter()
        .filter(|&&(_, checks)| checks == PrChecks::Failed)
        .count();
    let pending = open
        .iter()
        .filter(|&&(_, checks)| checks == PrChecks::Pending)
        .count();
    let mut tooltip = format!("{} PR abiertos", open.len());
    if failed > 0 {
        tooltip.push_str(&format!(", {failed} con checks fallidos"));
    }
    if pending > 0 {
        tooltip.push_str(&format!(", {pending} con checks en curso"));
    }
    Some((label, color, tooltip))
}

pub(super) fn project_git(
    status: Option<&GitStatus>,
    prs: &[(u64, Option<&PrStatus>)],
    theme: &Theme,
) -> Option<ProjectGit> {
    let pr_info = project_prs(prs, theme);
    if status.is_none() && pr_info.is_none() {
        return None;
    }
    let branch = status
        .and_then(|s| {
            s.branch
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(str::to_string)
                .or_else(|| s.head.as_deref().map(|h| h.chars().take(7).collect()))
        })
        .unwrap_or_default();
    let counters = status.map_or_else(String::new, GitStatus::counters);
    let mut parts = Vec::new();
    if !branch.is_empty() {
        parts.push(branch.clone());
    }
    if let Some(status) = status {
        parts.extend(status.describe().into_iter().filter(|p| !p.is_empty()));
    }
    let pr = pr_info.map(|(label, color, tip)| {
        if !tip.is_empty() {
            parts.push(tip);
        }
        (label, color)
    });
    Some(ProjectGit {
        branch,
        counters,
        pr,
        tooltip: parts.join(" · "),
    })
}

pub(super) fn git_line_fit(
    branch_w: f32,
    counters_w: f32,
    pr_w: f32,
    gap: f32,
    min_branch: f32,
    avail: f32,
) -> (f32, bool, bool) {
    let has_branch = branch_w > 0.0;
    let has_counters = counters_w > 0.0;
    let has_pr = pr_w > 0.0;
    if has_counters && has_pr && counters_w + gap + pr_w > avail {
        return (0.0, true, false);
    }
    let right_w = match (has_counters, has_pr) {
        (true, true) => counters_w + gap + pr_w,
        (true, false) => counters_w,
        (false, true) => pr_w,
        (false, false) => 0.0,
    };
    if !has_branch {
        return (0.0, has_counters, has_pr);
    }
    let rem = if has_counters || has_pr {
        avail - right_w - gap
    } else {
        avail
    };
    let branch_fit = if rem <= 0.0 {
        0.0
    } else if branch_w <= rem {
        branch_w
    } else if rem < min_branch {
        0.0
    } else {
        rem
    };
    (branch_fit, has_counters, has_pr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr_status(phase: PrPhase, checks: PrChecks) -> PrStatus {
        PrStatus {
            phase,
            draft: false,
            checks,
            list: Vec::new(),
            changes_requested: false,
            approved: false,
            conflict: false,
            head: String::new(),
        }
    }

    #[test]
    fn project_prs_sin_pr() {
        let theme = Theme::one_dark();
        assert_eq!(project_prs(&[], &theme), None);
    }

    #[test]
    fn project_prs_uno_en_cada_estado() {
        let theme = Theme::one_dark();

        assert_eq!(
            project_prs(&[(9, None)], &theme),
            Some(("#9".into(), theme.text_dim, "PR #9".into()))
        );

        let sin_checks = pr_status(PrPhase::Open, PrChecks::None);
        assert_eq!(
            project_prs(&[(9, Some(&sin_checks))], &theme),
            Some(("#9".into(), theme.text_dim, "PR #9".into()))
        );

        let en_verde = pr_status(PrPhase::Open, PrChecks::Passed);
        assert_eq!(
            project_prs(&[(9, Some(&en_verde))], &theme),
            Some((
                "#9 ✓".into(),
                theme.done,
                "PR #9 con checks en verde".into()
            ))
        );

        let en_curso = pr_status(PrPhase::Open, PrChecks::Pending);
        assert_eq!(
            project_prs(&[(9, Some(&en_curso))], &theme),
            Some((
                "#9 …".into(),
                theme.text_dim,
                "PR #9 con checks en curso".into()
            ))
        );

        let fallidos = pr_status(PrPhase::Open, PrChecks::Failed);
        assert_eq!(
            project_prs(&[(9, Some(&fallidos))], &theme),
            Some((
                "#9 ✗".into(),
                theme.blocked,
                "PR #9 con checks fallidos".into()
            ))
        );
    }

    #[test]
    fn project_prs_varios_con_el_peor() {
        let theme = Theme::one_dark();
        let sin_checks = pr_status(PrPhase::Open, PrChecks::None);
        let en_verde = pr_status(PrPhase::Open, PrChecks::Passed);
        let en_curso = pr_status(PrPhase::Open, PrChecks::Pending);
        let fallidos = pr_status(PrPhase::Open, PrChecks::Failed);

        assert_eq!(
            project_prs(&[(1, None), (2, Some(&sin_checks))], &theme),
            Some(("2 PR".into(), theme.text_dim, "2 PR abiertos".into()))
        );

        assert_eq!(
            project_prs(&[(1, None), (2, Some(&en_verde))], &theme),
            Some(("2 PR ✓".into(), theme.done, "2 PR abiertos".into()))
        );

        assert_eq!(
            project_prs(
                &[(1, Some(&en_verde)), (2, Some(&en_curso)), (3, None)],
                &theme
            ),
            Some((
                "3 PR …".into(),
                theme.text_dim,
                "3 PR abiertos, 1 con checks en curso".into()
            ))
        );

        assert_eq!(
            project_prs(
                &[
                    (1, Some(&en_verde)),
                    (2, Some(&en_curso)),
                    (3, Some(&fallidos)),
                    (4, Some(&en_curso)),
                ],
                &theme
            ),
            Some((
                "4 PR ✗".into(),
                theme.blocked,
                "4 PR abiertos, 1 con checks fallidos, 2 con checks en curso".into()
            ))
        );
    }

    #[test]
    fn project_prs_mergeados_y_cerrados_descartados() {
        let theme = Theme::one_dark();
        let mergeado = pr_status(PrPhase::Merged, PrChecks::Passed);
        let cerrado = pr_status(PrPhase::Closed, PrChecks::Failed);
        let abierto = pr_status(PrPhase::Open, PrChecks::Passed);

        assert_eq!(
            project_prs(&[(1, Some(&mergeado)), (2, Some(&cerrado))], &theme),
            None
        );

        assert_eq!(
            project_prs(
                &[
                    (1, Some(&mergeado)),
                    (2, Some(&cerrado)),
                    (9, Some(&abierto)),
                ],
                &theme
            ),
            Some((
                "#9 ✓".into(),
                theme.done,
                "PR #9 con checks en verde".into()
            ))
        );
    }

    #[test]
    fn project_git_sin_repositorio() {
        let theme = Theme::one_dark();
        let cerrado = pr_status(PrPhase::Closed, PrChecks::None);

        assert_eq!(project_git(None, &[], &theme), None);
        assert_eq!(project_git(None, &[(4, Some(&cerrado))], &theme), None);
    }

    #[test]
    fn project_git_limpio() {
        let theme = Theme::one_dark();
        let status = GitStatus {
            branch: Some("main".into()),
            head: Some("1234567890abcdef".into()),
            ..GitStatus::default()
        };

        assert_eq!(
            project_git(Some(&status), &[], &theme),
            Some(ProjectGit {
                branch: "main".into(),
                counters: String::new(),
                pr: None,
                tooltip: "main".into(),
            })
        );
    }

    #[test]
    fn project_git_con_todo() {
        let theme = Theme::one_dark();
        let status = GitStatus {
            branch: Some("feat/git".into()),
            head: Some("1234567890abcdef".into()),
            upstream: Some("origin/feat/git".into()),
            ahead: Some(2),
            behind: Some(1),
            changed: 3,
        };
        let pr = pr_status(PrPhase::Open, PrChecks::Failed);

        assert_eq!(
            project_git(Some(&status), &[(9, Some(&pr))], &theme),
            Some(ProjectGit {
                branch: "feat/git".into(),
                counters: "±3 ↑2 ↓1".into(),
                pr: Some(("#9 ✗".into(), theme.blocked)),
                tooltip: "feat/git · 3 archivos sin commitear · 2 commits sin subir · 1 commit por bajar · PR #9 con checks fallidos".into(),
            })
        );
    }

    #[test]
    fn project_git_con_head_suelto() {
        let theme = Theme::one_dark();
        let status = GitStatus {
            branch: None,
            head: Some("8bd2ae3b21859009cc72088d7e4ed917ba127269".into()),
            ..GitStatus::default()
        };

        assert_eq!(
            project_git(Some(&status), &[], &theme),
            Some(ProjectGit {
                branch: "8bd2ae3".into(),
                counters: String::new(),
                pr: None,
                tooltip: "8bd2ae3".into(),
            })
        );
    }

    #[test]
    fn project_git_sin_repositorio_pero_con_pr() {
        let theme = Theme::one_dark();
        let pr = pr_status(PrPhase::Open, PrChecks::Pending);

        assert_eq!(
            project_git(None, &[(12, Some(&pr))], &theme),
            Some(ProjectGit {
                branch: String::new(),
                counters: String::new(),
                pr: Some(("#12 …".into(), theme.text_dim)),
                tooltip: "PR #12 con checks en curso".into(),
            })
        );
    }

    #[test]
    fn git_line_fit_con_espacio_de_sobra() {
        assert_eq!(
            git_line_fit(50.0, 30.0, 25.0, 6.0, 24.0, 160.0),
            (50.0, true, true)
        );
    }

    #[test]
    fn git_line_fit_con_la_rama_recortada() {
        assert_eq!(
            git_line_fit(100.0, 30.0, 25.0, 6.0, 24.0, 110.0),
            (43.0, true, true)
        );
    }

    #[test]
    fn git_line_fit_sin_lugar_para_la_rama() {
        assert_eq!(
            git_line_fit(100.0, 30.0, 25.0, 6.0, 24.0, 85.0),
            (0.0, true, true)
        );
        assert_eq!(
            git_line_fit(15.0, 30.0, 25.0, 6.0, 24.0, 85.0),
            (15.0, true, true)
        );
    }

    #[test]
    fn git_line_fit_sin_lugar_para_el_pr() {
        assert_eq!(
            git_line_fit(50.0, 40.0, 30.0, 6.0, 24.0, 70.0),
            (0.0, true, false)
        );
    }

    #[test]
    fn git_line_fit_sin_contadores_ni_pr() {
        assert_eq!(
            git_line_fit(50.0, 0.0, 0.0, 6.0, 24.0, 100.0),
            (50.0, false, false)
        );
        assert_eq!(
            git_line_fit(50.0, 0.0, 0.0, 6.0, 24.0, 30.0),
            (30.0, false, false)
        );
        assert_eq!(
            git_line_fit(50.0, 0.0, 0.0, 6.0, 24.0, 15.0),
            (0.0, false, false)
        );
    }
}
