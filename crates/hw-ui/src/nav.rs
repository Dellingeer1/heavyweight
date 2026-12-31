use hw_core::PaneId;
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::keys::{self, Action};
use crate::task_close::REPEAT_CLICK;
use crate::view::{Hit, HitBox};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavCmd {
    Run(Action),
    ProjectDigit,
    FirstProject,
    LastProject,
    NextAgent,
    PrevAgent,
    Hints,
    Exit,
}

pub(crate) struct NavBinding {
    pub keys: &'static [&'static str],
    pub display: &'static str,
    pub label: &'static str,
    pub cmd: NavCmd,
}

pub(crate) const NAV_KEYS: &[NavBinding] = &[
    NavBinding {
        keys: &["j"],
        display: "j",
        label: "Proyecto siguiente",
        cmd: NavCmd::Run(Action::NextProject),
    },
    NavBinding {
        keys: &["k"],
        display: "k",
        label: "Proyecto anterior",
        cmd: NavCmd::Run(Action::PrevProject),
    },
    NavBinding {
        keys: &["h"],
        display: "h",
        label: "Tab anterior",
        cmd: NavCmd::Run(Action::PrevTab),
    },
    NavBinding {
        keys: &["l"],
        display: "l",
        label: "Tab siguiente",
        cmd: NavCmd::Run(Action::NextTab),
    },
    NavBinding {
        keys: &["H"],
        display: "H",
        label: "Foco a la izquierda o tab anterior",
        cmd: NavCmd::Run(Action::FocusLeft),
    },
    NavBinding {
        keys: &["J"],
        display: "J",
        label: "Foco al split de abajo",
        cmd: NavCmd::Run(Action::FocusDown),
    },
    NavBinding {
        keys: &["K"],
        display: "K",
        label: "Foco al split de arriba",
        cmd: NavCmd::Run(Action::FocusUp),
    },
    NavBinding {
        keys: &["L"],
        display: "L",
        label: "Foco a la derecha o tab siguiente",
        cmd: NavCmd::Run(Action::FocusRight),
    },
    NavBinding {
        keys: &["gg"],
        display: "gg",
        label: "Primer proyecto",
        cmd: NavCmd::FirstProject,
    },
    NavBinding {
        keys: &["G"],
        display: "G",
        label: "Último proyecto",
        cmd: NavCmd::LastProject,
    },
    NavBinding {
        keys: &["1", "2", "3", "4", "5", "6", "7", "8", "9"],
        display: "1…9",
        label: "Proyecto N",
        cmd: NavCmd::ProjectDigit,
    },
    NavBinding {
        keys: &["n"],
        display: "n",
        label: "Agente siguiente",
        cmd: NavCmd::NextAgent,
    },
    NavBinding {
        keys: &["N"],
        display: "N",
        label: "Agente anterior",
        cmd: NavCmd::PrevAgent,
    },
    NavBinding {
        keys: &["a"],
        display: "a",
        label: "Agente que necesita atención",
        cmd: NavCmd::Run(Action::NextAttention),
    },
    NavBinding {
        keys: &["f"],
        display: "f",
        label: "Hints para saltar",
        cmd: NavCmd::Hints,
    },
    NavBinding {
        keys: &["b"],
        display: "b",
        label: "Mostrar/ocultar panel lateral",
        cmd: NavCmd::Run(Action::ToggleSidebar),
    },
    NavBinding {
        keys: &["z"],
        display: "z",
        label: "Zoom del pane",
        cmd: NavCmd::Run(Action::Zoom),
    },
    NavBinding {
        keys: &["t"],
        display: "t",
        label: "Nueva terminal",
        cmd: NavCmd::Run(Action::NewTab),
    },
    NavBinding {
        keys: &["s"],
        display: "s",
        label: "Dividir hacia abajo",
        cmd: NavCmd::Run(Action::SplitDown),
    },
    NavBinding {
        keys: &["v"],
        display: "v",
        label: "Dividir a la derecha",
        cmd: NavCmd::Run(Action::SplitRight),
    },
    NavBinding {
        keys: &["/"],
        display: "/",
        label: "Buscar en el scrollback",
        cmd: NavCmd::Run(Action::Find),
    },
    NavBinding {
        keys: &["?"],
        display: "?",
        label: "Atajos de teclado",
        cmd: NavCmd::Run(Action::Shortcuts),
    },
    NavBinding {
        keys: &["escape", "i", "enter"],
        display: "Esc  i  ↩",
        label: "Volver a la terminal",
        cmd: NavCmd::Exit,
    },
];

pub(crate) const HINT_KEYS: &[(&str, &str)] = &[
    ("f", "Mostrar etiquetas"),
    ("a s d…", "Escribir la etiqueta para saltar"),
    ("⌫", "Borrar la última letra"),
    ("Esc", "Volver al modo navegación"),
];

pub(crate) const HINT_ALPHABET: &str = "asdfghjklqweruiop";

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct NavMode {
    pub pending_g: bool,
    pub hints: Option<Hints>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hints {
    pub targets: Vec<(String, Hit)>,
    pub typed: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HintStep {
    Ignored,
    Partial,
    Complete(Hit),
}

impl Hints {
    pub(crate) fn new(targets: Vec<Hit>) -> Self {
        let labels = hint_labels(targets.len());
        Self {
            targets: labels.into_iter().zip(targets).collect(),
            typed: String::new(),
        }
    }

    pub(crate) fn push(&mut self, letter: char) -> HintStep {
        let mut next = self.typed.clone();
        next.push(letter.to_ascii_lowercase());
        if let Some((_, hit)) = self.targets.iter().find(|(l, _)| *l == next) {
            return HintStep::Complete(hit.clone());
        }
        if self.targets.iter().any(|(l, _)| l.starts_with(&next)) {
            self.typed = next;
            return HintStep::Partial;
        }
        HintStep::Ignored
    }

    pub(crate) fn pop(&mut self) -> bool {
        self.typed.pop().is_some()
    }
}

pub(crate) fn hint_labels(n: usize) -> Vec<String> {
    let alphabet: Vec<char> = HINT_ALPHABET.chars().collect();
    let len = alphabet.len();
    if n <= len {
        return alphabet.iter().take(n).map(|c| c.to_string()).collect();
    }
    let n = n.min(len * len);
    let prefixes = (1..=len).find(|p| (len - p) + p * len >= n).unwrap_or(len);
    let singles = len - prefixes;
    let mut labels: Vec<String> = alphabet[..singles].iter().map(|c| c.to_string()).collect();
    'outer: for first in &alphabet[singles..] {
        for second in &alphabet {
            if labels.len() == n {
                break 'outer;
            }
            labels.push(format!("{first}{second}"));
        }
    }
    labels
}

pub(crate) fn nav_step(pending_g: bool, token: &str) -> (Option<NavCmd>, bool) {
    if pending_g && token == "g" {
        return (Some(NavCmd::FirstProject), false);
    }
    if token == "g" {
        return (None, true);
    }
    let cmd = NAV_KEYS
        .iter()
        .find(|b| b.keys.contains(&token))
        .map(|b| b.cmd);
    (cmd, false)
}

pub(crate) fn nav_token(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<String> {
    if mods & (keys::MOD_CMD | keys::MOD_CTRL) != 0 {
        return None;
    }
    match key {
        Some(
            k @ ("escape" | "enter" | "backspace" | "up" | "down" | "pageup" | "pagedown" | "space"
            | "tab"),
        ) => Some(k.to_string()),
        _ => text.map(str::to_string),
    }
}

pub(crate) fn collect_hint_targets(hits: &[HitBox]) -> Vec<Hit> {
    let mut targets = Vec::new();
    for want in 0..14 {
        for h in hits {
            let ok = matches!(
                (&h.hit, want),
                (Hit::Dashboard, 0)
                    | (Hit::Workspace(_) | Hit::ProjectGit(_), 1)
                    | (Hit::Agent(_), 2)
                    | (Hit::TaskCard(_) | Hit::Tab(_), 3)
                    | (Hit::DashboardProject(_), 4)
                    | (Hit::TaskRow(_), 5)
                    | (Hit::TaskNew, 6)
                    | (Hit::TaskPrincipal, 7)
                    | (
                        Hit::TaskLaunch { .. }
                            | Hit::TaskEdit(_)
                            | Hit::TaskRefine(_)
                            | Hit::TaskProposalAccept(_)
                            | Hit::TaskProposalDiscard(_)
                            | Hit::TaskRestoreOriginal(_)
                            | Hit::TaskRelaunch(_)
                            | Hit::TaskOpenAgent(_)
                            | Hit::TaskConversation { .. }
                            | Hit::TaskReview(_)
                            | Hit::TaskVerify(_)
                            | Hit::TaskVerifySkip(_)
                            | Hit::TaskVerifyLog(_)
                            | Hit::TaskVerifyConfigure(_)
                            | Hit::TaskReviewerRun(_)
                            | Hit::TaskReviewerStop(_)
                            | Hit::TaskReviewerSkip(_)
                            | Hit::TaskCiSend(_)
                            | Hit::TaskMerge(_)
                            | Hit::TaskOpenPr(_)
                            | Hit::TaskCheck { .. }
                            | Hit::TaskOpenLink(_),
                        8,
                    )
                    | (Hit::BackToList, 9)
                    | (Hit::TaskFinish(_), 10)
                    | (
                        Hit::TaskListMode | Hit::TaskKindFilter | Hit::ProjectChecks,
                        11,
                    )
                    | (Hit::ReviewFile(_) | Hit::TreeRow(_) | Hit::SearchRow(_), 12,)
                    | (
                        Hit::ReviewSend
                            | Hit::ReviewEdit
                            | Hit::ReviewClose
                            | Hit::SearchWord
                            | Hit::SearchRegex,
                        13,
                    )
            );
            if ok && !targets.contains(&h.hit) {
                targets.push(h.hit.clone());
            }
        }
    }
    let panes: Vec<Hit> = hits
        .iter()
        .filter(|h| matches!(h.hit, Hit::Pane(_)))
        .map(|h| h.hit.clone())
        .collect();
    if panes.len() > 1 {
        targets.extend(panes);
    }
    targets
}

pub(crate) fn adjacent<T: PartialEq + Copy>(
    items: &[T],
    current: Option<T>,
    forward: bool,
) -> Option<T> {
    if items.is_empty() {
        return None;
    }
    let n = items.len();
    let i = match current.and_then(|c| items.iter().position(|x| *x == c)) {
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if forward => 0,
        None => n - 1,
    };
    Some(items[i])
}

impl App {
    pub(crate) fn keyboard_captured(&self) -> bool {
        self.nav.is_some() || self.shortcuts.is_some()
    }

    pub(crate) fn enter_nav(&mut self) {
        if self.find.is_some() {
            self.close_find();
        }
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = Some(NavMode::default());
        self.needs_redraw = true;
    }

    pub(crate) fn exit_nav(&mut self) {
        if self.nav.take().is_some() {
            self.needs_redraw = true;
        }
    }

    pub(crate) fn toggle_nav(&mut self) {
        if self.nav.is_some() {
            self.exit_nav();
        } else {
            self.enter_nav();
        }
    }

    pub(crate) fn nav_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if self.nav.as_ref().is_some_and(|n| n.hints.is_some()) {
            self.hints_input(mods, key, text, el);
            return;
        }
        let pending = self.nav.as_ref().is_some_and(|n| n.pending_g);
        if let Some(n) = &mut self.nav {
            n.pending_g = false;
        }
        if pending {
            self.needs_redraw = true;
        }
        let Some(token) = nav_token(mods, key, text) else {
            if let Some(k) = key
                && let Some(a) = self.keymap.lookup_with_text(mods, k, text)
            {
                self.action(a, el);
            }
            return;
        };
        let (cmd, pending_g) = nav_step(pending, &token);
        if pending_g {
            if let Some(n) = &mut self.nav {
                n.pending_g = true;
            }
            self.needs_redraw = true;
            return;
        }
        match cmd {
            Some(cmd) => self.nav_run(cmd, &token, el),
            None => {
                if let Some(k) = key
                    && let Some(a) = self.keymap.lookup_with_text(mods, k, text)
                {
                    self.action(a, el);
                }
            }
        }
    }

    fn nav_run(&mut self, cmd: NavCmd, token: &str, el: &ActiveEventLoop) {
        match cmd {
            NavCmd::Run(a) => self.action(a, el),
            NavCmd::ProjectDigit => {
                if let Ok(n) = token.parse::<u8>() {
                    self.action(Action::Project(n), el);
                }
            }
            NavCmd::FirstProject => self.goto_project(0),
            NavCmd::LastProject => {
                let last = self.session.workspaces.len().saturating_sub(1);
                self.goto_project(last);
            }
            NavCmd::NextAgent | NavCmd::PrevAgent => {
                let rows: Vec<PaneId> = self.agent_rows().into_iter().map(|r| r.pane).collect();
                let current = self.session.focused_pane();
                match adjacent(&rows, current, cmd == NavCmd::NextAgent) {
                    Some(p) => {
                        if self.session.focus_pane(p) {
                            self.after_layout_change();
                        }
                    }
                    None => self.toast("Sin agentes activos"),
                }
            }
            NavCmd::Hints => self.start_hints(),
            NavCmd::Exit => self.exit_nav(),
        }
    }

    fn goto_project(&mut self, i: usize) {
        if self.session.activate_workspace(i) {
            self.after_layout_change();
        }
    }

    fn hint_targets(&self) -> Vec<Hit> {
        collect_hint_targets(&self.hits)
    }

    fn start_hints(&mut self) {
        if self.renderer.is_some() {
            let _ = self.build_scene();
        }
        let targets = self.hint_targets();
        if targets.is_empty() {
            return;
        }
        if let Some(n) = &mut self.nav {
            n.hints = Some(Hints::new(targets));
            self.needs_redraw = true;
        }
    }

    fn hints_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        let Some(token) = nav_token(mods, key, text) else {
            if let Some(k) = key
                && let Some(a) = self.keymap.lookup_with_text(mods, k, text)
            {
                self.action(a, el);
            }
            return;
        };
        let Some(hints) = self.nav.as_mut().and_then(|n| n.hints.as_mut()) else {
            return;
        };
        match token.as_str() {
            "escape" => {
                if let Some(n) = &mut self.nav {
                    n.hints = None;
                }
                self.needs_redraw = true;
            }
            "backspace" => {
                if hints.pop() {
                    self.needs_redraw = true;
                }
            }
            t => {
                let mut chars = t.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else {
                    return;
                };
                if !c.is_alphabetic() {
                    return;
                }
                match hints.push(c) {
                    HintStep::Ignored => {}
                    HintStep::Partial => self.needs_redraw = true,
                    HintStep::Complete(hit) => {
                        self.exit_nav();
                        self.activate_hint(hit);
                    }
                }
            }
        }
    }

    fn activate_hint(&mut self, hit: Hit) {
        match hit {
            Hit::Dashboard => self.open_dashboard(),
            Hit::DashboardProject(i) => self.open_dashboard_project(i),
            Hit::Workspace(i) => {
                if self.session.activate_workspace(i) {
                    self.after_layout_change();
                }
            }
            Hit::ProjectGit(i) => self.open_project_review(i),
            Hit::Agent(p) | Hit::Pane(p) => {
                if self.session.focus_pane(p) {
                    self.after_layout_change();
                }
            }
            Hit::TaskCard(_) => {
                self.open_task_card();
            }
            Hit::Tab(i) => {
                if let Some(ws) = self.session.active_workspace_mut()
                    && ws.set_current_active(i)
                {
                    self.after_layout_change();
                }
            }
            Hit::TaskRow(id) => self.open_task(id),
            Hit::TaskNew => self.open_task_modal(),
            Hit::TaskPrincipal => self.open_principal(),
            Hit::TaskLaunch { id, prompt } => {
                self.launch_task(id, prompt);
            }
            Hit::TaskEdit(id) => self.open_edit_modal(id),
            Hit::TaskRefine(id) => self.refine_task(id),
            Hit::TaskProposalAccept(id) => self.accept_proposal(id),
            Hit::TaskProposalDiscard(id) => {
                self.request_discard_proposal(id, REPEAT_CLICK);
            }
            Hit::TaskRestoreOriginal(id) => {
                self.request_restore_original(id, REPEAT_CLICK);
            }
            Hit::TaskRelaunch(id) => {
                self.relaunch_task(id);
            }
            Hit::TaskOpenAgent(id) => {
                self.open_task_agent(id);
            }
            Hit::TaskConversation { id, index } => {
                self.open_conversation(id, index);
            }
            Hit::TaskFinish(id) => self.request_finish_task(id, REPEAT_CLICK),
            Hit::TaskOpenPr(id) => self.open_task_pr(id),
            Hit::TaskCheck { id, index } => self.open_task_check(id, index),
            Hit::TaskOpenLink(id) => self.open_task_link(id),
            Hit::TaskMerge(id) => self.request_merge(id, REPEAT_CLICK),
            Hit::TaskReview(id) => self.open_review(id),
            Hit::TaskVerify(id) => self.rerun_verification(id),
            Hit::TaskVerifySkip(id) => self.skip_verification(id),
            Hit::TaskVerifyLog(id) => self.open_verification_log(id, None),
            Hit::TaskVerifyConfigure(id) => {
                if let Some(root) = self.task_project_root(id) {
                    self.open_project_settings(root);
                }
            }
            Hit::TaskReviewerRun(id) => self.request_review(id),
            Hit::TaskReviewerStop(id) => self.stop_review(id),
            Hit::TaskReviewerSkip(id) => self.toggle_skip_review(id),
            Hit::TaskCiSend(id) => self.request_ci_send(id),
            Hit::TaskListMode => self.toggle_finished_tasks(),
            Hit::TaskKindFilter => self.cycle_task_kind_filter(),
            Hit::ProjectChecks => self.open_active_project_settings(),
            Hit::BackToList => self.toggle_task_list(),
            Hit::ReviewFile(i) => self.review_select(i),
            Hit::TreeRow(i) => self.tree_click(i),
            Hit::SearchRow(i) => self.search_click(i),
            Hit::SearchWord => self.toggle_search_word(),
            Hit::SearchRegex => self.toggle_search_regex(),
            Hit::ReviewSend => {
                if let Some(id) = self.session.review_task() {
                    self.request_send_notes(id);
                }
            }
            Hit::ReviewEdit => self.open_review_file(),
            Hit::ReviewClose => self.close_screen(),
            _ => {}
        }
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gg_queda_pendiente_sin_timer_y_se_completa() {
        assert_eq!(nav_step(false, "g"), (None, true));
        assert_eq!(nav_step(true, "g"), (Some(NavCmd::FirstProject), false));
    }

    #[test]
    fn otra_tecla_cancela_la_g_pendiente_y_se_procesa() {
        assert_eq!(
            nav_step(true, "j"),
            (Some(NavCmd::Run(Action::NextProject)), false)
        );
        assert_eq!(nav_step(true, "x"), (None, false));
        assert_eq!(nav_step(true, "escape"), (Some(NavCmd::Exit), false));
    }

    #[test]
    fn teclas_del_modo() {
        let cmd = |t: &str| nav_step(false, t).0;
        assert_eq!(cmd("k"), Some(NavCmd::Run(Action::PrevProject)));
        assert_eq!(cmd("h"), Some(NavCmd::Run(Action::PrevTab)));
        assert_eq!(cmd("l"), Some(NavCmd::Run(Action::NextTab)));
        assert_eq!(cmd("H"), Some(NavCmd::Run(Action::FocusLeft)));
        assert_eq!(cmd("J"), Some(NavCmd::Run(Action::FocusDown)));
        assert_eq!(cmd("K"), Some(NavCmd::Run(Action::FocusUp)));
        assert_eq!(cmd("L"), Some(NavCmd::Run(Action::FocusRight)));
        assert_eq!(cmd("G"), Some(NavCmd::LastProject));
        assert_eq!(cmd("5"), Some(NavCmd::ProjectDigit));
        assert_eq!(cmd("0"), None);
        assert_eq!(cmd("n"), Some(NavCmd::NextAgent));
        assert_eq!(cmd("N"), Some(NavCmd::PrevAgent));
        assert_eq!(cmd("f"), Some(NavCmd::Hints));
        assert_eq!(cmd("s"), Some(NavCmd::Run(Action::SplitDown)));
        assert_eq!(cmd("v"), Some(NavCmd::Run(Action::SplitRight)));
        assert_eq!(cmd("/"), Some(NavCmd::Run(Action::Find)));
        assert_eq!(cmd("?"), Some(NavCmd::Run(Action::Shortcuts)));
        assert_eq!(cmd("i"), Some(NavCmd::Exit));
        assert_eq!(cmd("enter"), Some(NavCmd::Exit));
    }

    #[test]
    fn la_tabla_no_repite_teclas() {
        let mut all: Vec<&str> = NAV_KEYS
            .iter()
            .flat_map(|b| b.keys.iter().copied())
            .collect();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
    }

    #[test]
    fn token_por_caracter_producido() {
        assert_eq!(nav_token(0, Some("j"), Some("j")).as_deref(), Some("j"));
        assert_eq!(
            nav_token(keys::MOD_SHIFT, Some("'"), Some("?")).as_deref(),
            Some("?")
        );
        assert_eq!(
            nav_token(keys::MOD_SHIFT, Some("g"), Some("G")).as_deref(),
            Some("G")
        );
        assert_eq!(
            nav_token(0, Some("escape"), None).as_deref(),
            Some("escape")
        );
        assert_eq!(nav_token(keys::MOD_CMD, Some("j"), Some("j")), None);
        assert_eq!(nav_token(keys::MOD_CTRL, Some("c"), Some("c")), None);
    }

    #[test]
    fn etiquetas_de_una_letra_con_pocos_objetivos() {
        let l = hint_labels(5);
        assert_eq!(l, vec!["a", "s", "d", "f", "g"]);
        assert!(hint_labels(0).is_empty());
        let all = hint_labels(HINT_ALPHABET.len());
        assert!(all.iter().all(|x| x.len() == 1));
    }

    #[test]
    fn etiquetas_unicas_y_sin_prefijos() {
        for n in [1, 2, 9, 17, 18, 30, 60, 200, 289, 400] {
            let l = hint_labels(n);
            let max = HINT_ALPHABET.len() * HINT_ALPHABET.len();
            assert_eq!(l.len(), n.min(max), "n={n}");
            assert!(l.iter().all(|x| (1..=2).contains(&x.len())), "n={n}");
            for (i, a) in l.iter().enumerate() {
                for (j, b) in l.iter().enumerate() {
                    if i != j {
                        assert!(!b.starts_with(a.as_str()), "n={n}: {a} es prefijo de {b}");
                    }
                }
            }
        }
        let l = hint_labels(18);
        assert!(l.iter().filter(|x| x.len() == 1).count() >= 15);
    }

    #[test]
    fn escribir_una_etiqueta() {
        let targets: Vec<Hit> = (0..20).map(Hit::Workspace).collect();
        let mut h = Hints::new(targets);
        let (label, hit) = h
            .targets
            .iter()
            .find(|(l, _)| l.len() == 2)
            .cloned()
            .unwrap();
        let mut chars = label.chars();
        let first = chars.next().unwrap();
        let second = chars.next().unwrap();
        assert_eq!(h.push('z'), HintStep::Ignored);
        assert_eq!(h.typed, "");
        assert_eq!(h.push(first), HintStep::Partial);
        assert!(h.pop());
        assert_eq!(h.typed, "");
        assert!(!h.pop());
        assert_eq!(h.push(first.to_ascii_uppercase()), HintStep::Partial);
        assert_eq!(h.push(second), HintStep::Complete(hit));
        let mut h = Hints::new(vec![Hit::Tab(0), Hit::Tab(1)]);
        assert_eq!(h.push('s'), HintStep::Complete(Hit::Tab(1)));
    }

    #[test]
    fn agente_siguiente_y_anterior_dan_la_vuelta() {
        let rows = [PaneId(1), PaneId(2), PaneId(3)];
        assert_eq!(adjacent(&rows, Some(PaneId(3)), true), Some(PaneId(1)));
        assert_eq!(adjacent(&rows, Some(PaneId(1)), false), Some(PaneId(3)));
        assert_eq!(adjacent(&rows, Some(PaneId(9)), true), Some(PaneId(1)));
        assert_eq!(adjacent(&rows, None, false), Some(PaneId(3)));
        assert_eq!(adjacent::<PaneId>(&[], None, true), None);
    }

    #[test]
    fn collect_hint_targets_respeta_el_orden_y_deduplica() {
        use hw_core::{Rect, TaskId};

        let hb = |hit: Hit| HitBox {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            hit,
            tooltip: None,
        };
        let hits = vec![
            hb(Hit::Titlebar),
            hb(Hit::BackToList),
            hb(Hit::Pane(PaneId(1))),
            hb(Hit::TaskLaunch {
                id: TaskId(2),
                prompt: true,
            }),
            hb(Hit::TaskPrincipal),
            hb(Hit::TaskNew),
            hb(Hit::TaskRow(TaskId(2))),
            hb(Hit::DashboardProject(1)),
            hb(Hit::Tab(1)),
            hb(Hit::Agent(PaneId(9))),
            hb(Hit::Workspace(0)),
            hb(Hit::Dashboard),
            hb(Hit::Dashboard),
            hb(Hit::DashboardProject(0)),
            hb(Hit::DashboardProject(1)),
            hb(Hit::TaskRow(TaskId(5))),
            hb(Hit::TaskRow(TaskId(2))),
            hb(Hit::TaskLaunch {
                id: TaskId(2),
                prompt: false,
            }),
            hb(Hit::TaskLaunch {
                id: TaskId(2),
                prompt: true,
            }),
            hb(Hit::TaskEdit(TaskId(2))),
            hb(Hit::TaskEdit(TaskId(2))),
            hb(Hit::TaskRelaunch(TaskId(2))),
            hb(Hit::TaskRelaunch(TaskId(2))),
            hb(Hit::TaskOpenAgent(TaskId(2))),
            hb(Hit::TaskOpenAgent(TaskId(2))),
            hb(Hit::TaskConversation {
                id: TaskId(2),
                index: 0,
            }),
            hb(Hit::TaskConversation {
                id: TaskId(2),
                index: 0,
            }),
            hb(Hit::TaskReview(TaskId(2))),
            hb(Hit::TaskReview(TaskId(2))),
            hb(Hit::TaskMerge(TaskId(2))),
            hb(Hit::TaskMerge(TaskId(2))),
            hb(Hit::NewTab),
            hb(Hit::Pane(PaneId(2))),
        ];
        assert_eq!(
            collect_hint_targets(&hits),
            vec![
                Hit::Dashboard,
                Hit::Workspace(0),
                Hit::Agent(PaneId(9)),
                Hit::Tab(1),
                Hit::DashboardProject(1),
                Hit::DashboardProject(0),
                Hit::TaskRow(TaskId(2)),
                Hit::TaskRow(TaskId(5)),
                Hit::TaskNew,
                Hit::TaskPrincipal,
                Hit::TaskLaunch {
                    id: TaskId(2),
                    prompt: true,
                },
                Hit::TaskLaunch {
                    id: TaskId(2),
                    prompt: false,
                },
                Hit::TaskEdit(TaskId(2)),
                Hit::TaskRelaunch(TaskId(2)),
                Hit::TaskOpenAgent(TaskId(2)),
                Hit::TaskConversation {
                    id: TaskId(2),
                    index: 0,
                },
                Hit::TaskReview(TaskId(2)),
                Hit::TaskMerge(TaskId(2)),
                Hit::BackToList,
                Hit::Pane(PaneId(1)),
                Hit::Pane(PaneId(2)),
            ]
        );

        let single_pane = vec![hb(Hit::Pane(PaneId(1))), hb(Hit::TaskNew)];
        assert_eq!(collect_hint_targets(&single_pane), vec![Hit::TaskNew]);

        let list_header = vec![
            hb(Hit::TaskNew),
            hb(Hit::TaskListMode),
            hb(Hit::TaskKindFilter),
            hb(Hit::ProjectChecks),
        ];
        assert!(Hit::ProjectChecks.is_button());
        assert_eq!(
            collect_hint_targets(&list_header),
            vec![
                Hit::TaskNew,
                Hit::TaskListMode,
                Hit::TaskKindFilter,
                Hit::ProjectChecks,
            ]
        );
    }

    #[test]
    fn los_botones_del_refinador_tienen_hint_en_el_orden_de_la_ficha() {
        use hw_core::{Rect, TaskId};

        let id = TaskId(2);
        let buttons = [
            Hit::TaskProposalAccept(id),
            Hit::TaskEdit(id),
            Hit::TaskProposalDiscard(id),
            Hit::TaskRefine(id),
            Hit::TaskRestoreOriginal(id),
            Hit::TaskFinish(id),
        ];
        let hits: Vec<HitBox> = buttons
            .iter()
            .map(|hit| HitBox {
                rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                hit: hit.clone(),
                tooltip: None,
            })
            .collect();
        assert!(buttons.iter().all(Hit::is_button));
        assert_eq!(collect_hint_targets(&hits), buttons);
    }

    #[test]
    fn los_botones_de_verificacion_tienen_hint_despues_de_ver_cambios() {
        use hw_core::{Rect, TaskId};

        let id = TaskId(3);
        let buttons = [
            Hit::TaskReview(id),
            Hit::TaskVerify(id),
            Hit::TaskVerifySkip(id),
            Hit::TaskVerifyLog(id),
            Hit::TaskVerifyConfigure(id),
            Hit::TaskReviewerRun(id),
            Hit::TaskReviewerStop(id),
            Hit::TaskReviewerSkip(id),
            Hit::TaskCiSend(id),
            Hit::TaskMerge(id),
            Hit::TaskFinish(id),
        ];
        let hits: Vec<HitBox> = buttons
            .iter()
            .map(|hit| HitBox {
                rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                hit: hit.clone(),
                tooltip: None,
            })
            .collect();
        assert!(buttons.iter().all(Hit::is_button));
        assert_eq!(collect_hint_targets(&hits), buttons);
    }

    #[test]
    fn collect_hint_targets_con_visor_de_cambios_abierto() {
        use hw_core::Rect;

        let hb = |hit: Hit| HitBox {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            hit,
            tooltip: None,
        };
        let hits = vec![
            hb(Hit::ReviewDiff),
            hb(Hit::ReviewSend),
            hb(Hit::ReviewEdit),
            hb(Hit::ReviewClose),
            hb(Hit::ReviewFile(1)),
            hb(Hit::ReviewList),
            hb(Hit::Pane(PaneId(1))),
            hb(Hit::Workspace(0)),
            hb(Hit::ReviewFile(0)),
            hb(Hit::ReviewFile(1)),
            hb(Hit::ReviewSend),
            hb(Hit::ReviewEdit),
            hb(Hit::ReviewClose),
            hb(Hit::Pane(PaneId(2))),
        ];
        assert!(Hit::ReviewEdit.is_button());
        assert_eq!(
            collect_hint_targets(&hits),
            vec![
                Hit::Workspace(0),
                Hit::ReviewFile(1),
                Hit::ReviewFile(0),
                Hit::ReviewSend,
                Hit::ReviewEdit,
                Hit::ReviewClose,
                Hit::Pane(PaneId(1)),
                Hit::Pane(PaneId(2)),
            ]
        );
    }

    #[test]
    fn collect_hint_targets_con_arbol_de_archivos_abierto() {
        use hw_core::Rect;

        let hb = |hit: Hit| HitBox {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            hit,
            tooltip: None,
        };
        let hits = vec![
            hb(Hit::TreePanel),
            hb(Hit::TreeRow(3)),
            hb(Hit::TreeRow(4)),
            hb(Hit::Workspace(0)),
        ];
        assert!(Hit::TreeRow(3).is_button());
        assert!(!Hit::TreePanel.is_button());
        assert_eq!(
            collect_hint_targets(&hits),
            vec![Hit::Workspace(0), Hit::TreeRow(3), Hit::TreeRow(4)]
        );
    }

    #[test]
    fn collect_hint_targets_con_la_busqueda_en_el_codigo_abierta() {
        use hw_core::Rect;

        let hb = |hit: Hit| HitBox {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            hit,
            tooltip: None,
        };
        let hits = vec![
            hb(Hit::SearchPanel),
            hb(Hit::SearchRegex),
            hb(Hit::SearchWord),
            hb(Hit::SearchRow(1)),
            hb(Hit::SearchRow(2)),
            hb(Hit::Workspace(0)),
        ];
        assert!(Hit::SearchRow(1).is_button());
        assert!(!Hit::SearchPanel.is_button());
        assert_eq!(
            collect_hint_targets(&hits),
            vec![
                Hit::Workspace(0),
                Hit::SearchRow(1),
                Hit::SearchRow(2),
                Hit::SearchRegex,
                Hit::SearchWord,
            ]
        );
    }

    #[test]
    fn collect_hint_targets_incluye_ficha_en_el_grupo_de_tabs() {
        use hw_core::{Rect, TaskId};

        let hb = |hit: Hit| HitBox {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            hit,
            tooltip: None,
        };
        let hits = vec![
            hb(Hit::BackToList),
            hb(Hit::DashboardProject(0)),
            hb(Hit::TaskCard(TaskId(7))),
            hb(Hit::Tab(0)),
            hb(Hit::Tab(1)),
            hb(Hit::TaskCard(TaskId(7))),
            hb(Hit::Agent(PaneId(3))),
        ];
        assert_eq!(
            collect_hint_targets(&hits),
            vec![
                Hit::Agent(PaneId(3)),
                Hit::TaskCard(TaskId(7)),
                Hit::Tab(0),
                Hit::Tab(1),
                Hit::DashboardProject(0),
                Hit::BackToList,
            ]
        );
    }

    #[test]
    fn collect_hint_targets_incluye_fila_y_linea_de_git_del_proyecto() {
        use hw_core::Rect;

        let hits = vec![
            HitBox {
                rect: Rect::new(6.0, 50.0, 180.0, 44.0),
                hit: Hit::Workspace(0),
                tooltip: None,
            },
            HitBox {
                rect: Rect::new(46.0, 72.0, 140.0, 18.0),
                hit: Hit::ProjectGit(0),
                tooltip: None,
            },
            HitBox {
                rect: Rect::new(6.0, 98.0, 180.0, 44.0),
                hit: Hit::Workspace(1),
                tooltip: None,
            },
        ];
        assert_eq!(
            collect_hint_targets(&hits),
            vec![Hit::Workspace(0), Hit::ProjectGit(0), Hit::Workspace(1)]
        );
    }
}
