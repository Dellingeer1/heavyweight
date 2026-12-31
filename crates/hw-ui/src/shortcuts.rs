use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::keys::{Action, AgentKeys, Chord, Keymap};
use crate::nav::{HINT_KEYS, NAV_KEYS, nav_token};
use crate::review::REVIEW_KEYS;
use crate::search::SEARCH_KEYS;
use crate::task_list::{TASK_DETAIL_KEYS, TASK_LIST_KEYS};
use crate::task_modal::TASK_MODAL_KEYS;
use crate::tree::TREE_KEYS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShortcutRow {
    pub keys: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShortcutSection {
    pub title: String,
    pub rows: Vec<ShortcutRow>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ShortcutsPanel {
    pub scroll: f32,
    pub max_scroll: f32,
}

enum Item {
    One(Action),
    Numbered(fn(u8) -> Action, &'static str),
}

const APP_SECTIONS: &[(&str, &[Item])] = &[
    (
        "Terminal y tabs",
        &[
            Item::One(Action::NewTab),
            Item::One(Action::RenameTab),
            Item::One(Action::Close),
            Item::One(Action::NextTab),
            Item::One(Action::PrevTab),
            Item::Numbered(Action::Tab, "Tab N (9 = último)"),
            Item::One(Action::Clear),
            Item::One(Action::ScrollPageUp),
            Item::One(Action::ScrollPageDown),
            Item::One(Action::ScrollTop),
            Item::One(Action::ScrollBottom),
        ],
    ),
    (
        "Splits",
        &[
            Item::One(Action::SplitRight),
            Item::One(Action::SplitDown),
            Item::One(Action::FocusLeft),
            Item::One(Action::FocusRight),
            Item::One(Action::FocusUp),
            Item::One(Action::FocusDown),
            Item::One(Action::Zoom),
        ],
    ),
    (
        "Proyectos y agentes",
        &[
            Item::One(Action::GoBack),
            Item::One(Action::GoForward),
            Item::One(Action::Dashboard),
            Item::One(Action::NewTask),
            Item::One(Action::TaskList),
            Item::One(Action::TaskCard),
            Item::One(Action::ReviewTask),
            Item::One(Action::ReviewProject),
            Item::One(Action::FinishTask),
            Item::One(Action::NewProject),
            Item::One(Action::CloseProject),
            Item::One(Action::NextProject),
            Item::One(Action::PrevProject),
            Item::Numbered(Action::Project, "Proyecto N"),
            Item::One(Action::NextAttention),
            Item::One(Action::ToggleSidebar),
        ],
    ),
    (
        "Búsqueda",
        &[
            Item::One(Action::OpenFile),
            Item::One(Action::FileTree),
            Item::One(Action::SearchCode),
            Item::One(Action::Find),
            Item::One(Action::FindNext),
            Item::One(Action::FindPrev),
        ],
    ),
    (
        "Texto y fuente",
        &[
            Item::One(Action::Copy),
            Item::One(Action::Paste),
            Item::One(Action::SelectAll),
            Item::One(Action::FontBigger),
            Item::One(Action::FontSmaller),
            Item::One(Action::FontReset),
        ],
    ),
    (
        "Ventana y configuración",
        &[
            Item::One(Action::Palette),
            Item::One(Action::NavMode),
            Item::One(Action::Shortcuts),
            Item::One(Action::Settings),
            Item::One(Action::OpenConfig),
            Item::One(Action::ReloadConfig),
            Item::One(Action::CheckUpdates),
            Item::One(Action::InstallUpdate),
            Item::One(Action::Quit),
        ],
    ),
];

pub(crate) fn app_actions() -> impl Iterator<Item = (&'static str, Action)> {
    APP_SECTIONS.iter().flat_map(|(title, items)| {
        items.iter().filter_map(move |item| match item {
            Item::One(action) => Some((*title, *action)),
            Item::Numbered(_, _) => None,
        })
    })
}

fn join(chords: &[&Chord]) -> String {
    chords
        .iter()
        .map(|c| c.to_symbols())
        .collect::<Vec<_>>()
        .join("  ")
}

fn numbered_rows(keymap: &Keymap, make: fn(u8) -> Action, label: &str) -> Vec<ShortcutRow> {
    let per: Vec<Vec<&Chord>> = (1..=9).map(|n| keymap.chords_for(make(n))).collect();
    let mods = per.first().and_then(|c| c.first()).map(|c| c.mods);
    let uniform = mods.is_some()
        && per.iter().enumerate().all(|(i, cs)| {
            cs.len() == 1 && Some(cs[0].mods) == mods && cs[0].key == (i + 1).to_string()
        });
    if uniform {
        let first = per[0][0].to_symbols();
        return vec![ShortcutRow {
            keys: format!("{first}…9"),
            label: label.to_string(),
        }];
    }
    (1..=9u8)
        .zip(per)
        .filter(|(_, cs)| !cs.is_empty())
        .map(|(n, cs)| ShortcutRow {
            keys: join(&cs),
            label: make(n).label(),
        })
        .collect()
}

pub(crate) fn sections(keymap: &Keymap) -> Vec<ShortcutSection> {
    let mut out = Vec::new();
    for (title, items) in APP_SECTIONS {
        let mut rows = Vec::new();
        for item in *items {
            match item {
                Item::One(a) => {
                    let chords = keymap.chords_for(*a);
                    if !chords.is_empty() {
                        rows.push(ShortcutRow {
                            keys: join(&chords),
                            label: a.label(),
                        });
                    }
                }
                Item::Numbered(make, label) => rows.extend(numbered_rows(keymap, *make, label)),
            }
        }
        if !rows.is_empty() {
            out.push(ShortcutSection {
                title: title.to_string(),
                rows,
            });
        }
    }
    let task_list_title = match keymap.chord_for(Action::TaskList) {
        Some(c) => format!("Lista de tareas {}", c.to_symbols()),
        None => "Lista de tareas".to_string(),
    };
    out.push(ShortcutSection {
        title: task_list_title,
        rows: TASK_LIST_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    out.push(ShortcutSection {
        title: "Nueva tarea o editarla".to_string(),
        rows: TASK_MODAL_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    out.push(ShortcutSection {
        title: "Tarea sin terminales".to_string(),
        rows: TASK_DETAIL_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    out.push(ShortcutSection {
        title: "Visor de cambios".to_string(),
        rows: REVIEW_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    out.push(ShortcutSection {
        title: "Árbol de archivos".to_string(),
        rows: TREE_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    out.push(ShortcutSection {
        title: "Buscar en el código".to_string(),
        rows: SEARCH_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    let nav_title = match keymap.chord_for(Action::NavMode) {
        Some(c) => format!("Modo navegación {}", c.to_symbols()),
        None => "Modo navegación".to_string(),
    };
    out.push(ShortcutSection {
        title: nav_title,
        rows: NAV_KEYS
            .iter()
            .map(|b| ShortcutRow {
                keys: b.display.to_string(),
                label: b.label.to_string(),
            })
            .collect(),
    });
    out.push(ShortcutSection {
        title: "Hints".to_string(),
        rows: HINT_KEYS
            .iter()
            .map(|(k, l)| ShortcutRow {
                keys: k.to_string(),
                label: l.to_string(),
            })
            .collect(),
    });
    out
}

pub(crate) fn agent_key_sections(agent_keys: &AgentKeys) -> Vec<ShortcutSection> {
    agent_keys
        .map
        .iter()
        .filter(|(_, binds)| !binds.is_empty())
        .map(|(agent, binds)| ShortcutSection {
            title: format!("Solo con {}", hw_core::agent::display_name(agent)),
            rows: binds
                .iter()
                .map(|(from, to)| ShortcutRow {
                    keys: format!("{} → {}", from.to_symbols(), to.to_symbols()),
                    label: "Se traduce al enviarlo".to_string(),
                })
                .collect(),
        })
        .collect()
}

pub(crate) const SCROLL_STEP_PT: f32 = 24.0;

impl App {
    pub(crate) fn open_shortcuts(&mut self) {
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        if let Some(n) = &mut self.nav {
            n.hints = None;
            n.pending_g = false;
        }
        self.shortcuts = Some(ShortcutsPanel::default());
        self.needs_redraw = true;
    }

    pub(crate) fn close_shortcuts(&mut self) {
        if self.shortcuts.take().is_some() {
            self.needs_redraw = true;
        }
    }

    pub(crate) fn scroll_shortcuts(&mut self, delta_pt: f32) {
        let scale = self.scale;
        if let Some(p) = &mut self.shortcuts {
            let next = (p.scroll + delta_pt * scale).clamp(0.0, p.max_scroll.max(0.0));
            if next != p.scroll {
                p.scroll = next;
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn shortcuts_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if let Some(token) = nav_token(mods, key, text) {
            match token.as_str() {
                "escape" | "?" | "q" => self.close_shortcuts(),
                "j" | "down" => self.scroll_shortcuts(SCROLL_STEP_PT),
                "k" | "up" => self.scroll_shortcuts(-SCROLL_STEP_PT),
                "pagedown" | "space" => self.scroll_shortcuts(SCROLL_STEP_PT * 10.0),
                "pageup" => self.scroll_shortcuts(-SCROLL_STEP_PT * 10.0),
                _ => {}
            }
            return;
        }
        let Some(k) = key else {
            return;
        };
        match self.keymap.lookup_with_text(mods, k, text) {
            Some(Action::Shortcuts) => self.close_shortcuts(),
            Some(a @ (Action::Quit | Action::Settings)) => self.action(a, el),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn find<'a>(s: &'a [ShortcutSection], label: &str) -> Option<&'a ShortcutRow> {
        s.iter().flat_map(|x| &x.rows).find(|r| r.label == label)
    }

    #[test]
    fn secciones_por_defecto() {
        let s = sections(&Keymap::new(&BTreeMap::new()));
        let titles: Vec<&str> = s.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Terminal y tabs",
                "Splits",
                "Proyectos y agentes",
                "Búsqueda",
                "Texto y fuente",
                "Ventana y configuración",
                "Lista de tareas ⌘L",
                "Nueva tarea o editarla",
                "Tarea sin terminales",
                "Visor de cambios",
                "Árbol de archivos",
                "Buscar en el código",
                "Modo navegación ⌘J",
                "Hints",
            ]
        );
        assert_eq!(find(&s, "Atajos de teclado").unwrap().keys, "⌘?");
        assert_eq!(s[3].rows[0].label, "Abrir archivo…");
        assert_eq!(s[3].rows[0].keys, "⌘O");
        assert_eq!(s[3].rows[1].label, "Árbol de archivos");
        assert_eq!(s[3].rows[1].keys, "⌘⇧O");
        assert_eq!(s[3].rows[2].label, "Buscar en el código…");
        assert_eq!(s[3].rows[2].keys, "⌘⇧F");
        assert_eq!(s[5].rows[0].label, "Paleta de comandos…");
        assert_eq!(s[5].rows[0].keys, "⌘P");
        assert_eq!(find(&s, "Atrás").unwrap().keys, "⌘←");
        assert_eq!(find(&s, "Adelante").unwrap().keys, "⌘→");
        assert_eq!(find(&s, "Todas las tareas").unwrap().keys, "⌘⇧L");
        assert_eq!(s[2].rows[0].label, "Atrás");
        assert_eq!(s[2].rows[1].label, "Adelante");
        assert_eq!(s[2].rows[2].label, "Todas las tareas");
        assert_eq!(s[2].rows[3].label, "Nueva tarea");
        assert_eq!(s[2].rows[4].label, "Lista de tareas");
        assert_eq!(s[2].rows[5].label, "Ficha de la tarea");
        assert_eq!(s[2].rows[6].label, "Ver cambios de la tarea");
        assert_eq!(s[2].rows[7].label, "Ver cambios del proyecto");
        assert_eq!(find(&s, "Nueva tarea").unwrap().keys, "⌘⇧N");
        assert_eq!(find(&s, "Lista de tareas").unwrap().keys, "⌘L");
        assert_eq!(find(&s, "Ficha de la tarea").unwrap().keys, "⌘I");
        assert_eq!(find(&s, "Ver cambios de la tarea").unwrap().keys, "⌘⇧V");
        assert_eq!(find(&s, "Ver cambios del proyecto").unwrap().keys, "⌘⌥V");
        assert_eq!(find(&s, "Modo navegación").unwrap().keys, "⌘J");
        assert_eq!(find(&s, "Tab N (9 = último)").unwrap().keys, "⌘1…9");
        assert_eq!(find(&s, "Proyecto N").unwrap().keys, "⌘⌥1…9");
        assert_eq!(find(&s, "Tab siguiente").unwrap().keys, "⌃⇥  ⌘⇧]");
        let tasks = &s[6];
        assert_eq!(tasks.rows.len(), TASK_LIST_KEYS.len());
        assert_eq!(tasks.rows[0].keys, TASK_LIST_KEYS[0].0);
        assert_eq!(tasks.rows[1].keys, TASK_LIST_KEYS[1].0);
        assert!(tasks.rows.iter().any(|r| {
            r.keys == "l" && r.label == "Lanzar la tarea con su descripción como prompt"
        }));
        let modal = &s[7];
        assert_eq!(modal.rows.len(), TASK_MODAL_KEYS.len());
        assert_eq!(modal.rows[0].keys, "Tab  ⇧Tab");
        assert!(modal.rows.iter().any(|r| r.keys == "⇧↩"));
        assert!(modal.rows.iter().any(|r| r.keys == "↩"));
        assert!(modal.rows.iter().any(|r| r.keys == "⌘↩"));
        assert_eq!(
            modal.rows.iter().filter(|r| r.keys == "↩  Espacio").count(),
            2
        );
        assert!(modal.rows.iter().any(|r| r.keys == "Esc"));
        let detail = &s[8];
        assert_eq!(detail.rows.len(), TASK_DETAIL_KEYS.len());
        assert_eq!(detail.rows[0].keys, "l");
        assert_eq!(
            detail.rows[0].label,
            "Lanzar la tarea pendiente con su descripción como prompt"
        );
        assert_eq!(detail.rows[1].keys, "e");
        assert_eq!(detail.rows[1].label, "Editar la tarea pendiente");
        assert_eq!(detail.rows[2].keys, "r");
        assert_eq!(
            detail.rows[2].label,
            "Refinar la pendiente o pedir la revisión de otro agente"
        );
        assert!(detail.rows.iter().any(|r| {
            r.keys == "u" && r.label == "Cancelar la revisión, u omitir o usar el revisor"
        }));
        assert!(
            detail
                .rows
                .iter()
                .any(|r| r.keys == "i" && r.label == "Enviar al agente el fallo del CI")
        );
        assert!(
            detail
                .rows
                .iter()
                .any(|r| r.keys == "a" && r.label == "Iniciar el agente sin prompt")
        );
        let review = &s[9];
        assert_eq!(review.title, "Visor de cambios");
        assert_eq!(review.rows.len(), REVIEW_KEYS.len());
        assert_eq!(review.rows[0].keys, REVIEW_KEYS[0].0);
        assert_eq!(review.rows[0].label, REVIEW_KEYS[0].1);
        let tree = &s[10];
        assert_eq!(tree.title, "Árbol de archivos");
        assert_eq!(tree.rows.len(), TREE_KEYS.len());
        assert_eq!(tree.rows[0].keys, TREE_KEYS[0].0);
        assert_eq!(tree.rows[0].label, TREE_KEYS[0].1);
        let search = &s[11];
        assert_eq!(search.title, "Buscar en el código");
        assert_eq!(search.rows.len(), SEARCH_KEYS.len());
        assert_eq!(search.rows[0].keys, SEARCH_KEYS[0].0);
        assert_eq!(search.rows[0].label, SEARCH_KEYS[0].1);
        let nav = &s[12];
        assert_eq!(nav.rows.len(), NAV_KEYS.len());
        assert_eq!(nav.rows[0].keys, "j");
        assert_eq!(s[13].rows.len(), HINT_KEYS.len());
    }

    #[test]
    fn el_panel_refleja_el_keymap_del_usuario() {
        let mut o = BTreeMap::new();
        o.insert("cmd+shift+n".to_string(), "nav_mode".to_string());
        o.insert("cmd+j".to_string(), "none".to_string());
        o.insert("cmd+shift+l".to_string(), "task_list".to_string());
        o.insert("cmd+l".to_string(), "none".to_string());
        o.insert("cmd+shift+k".to_string(), "find".to_string());
        o.insert("cmd+k".to_string(), "none".to_string());
        o.insert("cmd+3".to_string(), "none".to_string());
        o.insert("cmd+shift+u".to_string(), "check_updates".to_string());
        let s = sections(&Keymap::new(&o));
        assert_eq!(find(&s, "Lista de tareas").unwrap().keys, "⌘⇧L");
        assert!(s.iter().any(|x| x.title == "Lista de tareas ⌘⇧L"));
        assert_eq!(find(&s, "Modo navegación").unwrap().keys, "⌘⇧N");
        assert!(s.iter().any(|x| x.title == "Modo navegación ⌘⇧N"));
        assert_eq!(find(&s, "Buscar…").unwrap().keys, "⌘F  ⌘⇧K");
        assert_eq!(find(&s, "Buscar actualizaciones…").unwrap().keys, "⌘⇧U");
        assert!(find(&s, "Limpiar").is_none());
        assert!(find(&s, "Tab N (9 = último)").is_none());
        assert_eq!(find(&s, "Tab 1").unwrap().keys, "⌘1");
        assert!(find(&s, "Tab 3").is_none());
    }

    #[test]
    fn agent_key_sections_por_defecto_incluye_claude_con_ctrl_m() {
        let ak = AgentKeys::new(&hw_core::config::Config::default().agent_keys);
        let s = agent_key_sections(&ak);
        let claude = s
            .iter()
            .find(|sec| sec.title == "Solo con Claude")
            .expect("falta el grupo de Claude");
        let row = claude
            .rows
            .iter()
            .find(|r| r.keys.starts_with("⌃M → "))
            .expect("falta la traducción de ⌃M");
        assert_eq!(row.label, "Se traduce al enviarlo");
    }

    #[test]
    fn agent_key_sections_omite_none_y_ordena_estable() {
        let mut cfg = BTreeMap::new();
        cfg.insert(
            "codex".to_string(),
            BTreeMap::from([("ctrl+m".to_string(), "none".to_string())]),
        );
        cfg.insert(
            "opencode".to_string(),
            BTreeMap::from([
                ("ctrl+n".to_string(), "alt+n".to_string()),
                ("ctrl+a".to_string(), "alt+a".to_string()),
                ("ctrl+x".to_string(), "none".to_string()),
            ]),
        );
        cfg.insert(
            "claude".to_string(),
            BTreeMap::from([("ctrl+m".to_string(), "alt+p".to_string())]),
        );
        let s = agent_key_sections(&AgentKeys::new(&cfg));
        let titles: Vec<&str> = s.iter().map(|sec| sec.title.as_str()).collect();
        assert_eq!(titles, vec!["Solo con Claude", "Solo con OpenCode"]);
        assert_eq!(
            s[0].rows,
            vec![ShortcutRow {
                keys: "⌃M → ⌥P".to_string(),
                label: "Se traduce al enviarlo".to_string(),
            }]
        );
        assert_eq!(
            s[1].rows,
            vec![
                ShortcutRow {
                    keys: "⌃A → ⌥A".to_string(),
                    label: "Se traduce al enviarlo".to_string(),
                },
                ShortcutRow {
                    keys: "⌃N → ⌥N".to_string(),
                    label: "Se traduce al enviarlo".to_string(),
                },
            ]
        );
    }

    #[test]
    fn app_actions_contiene_palette_y_quit_sin_duplicados() {
        let items: Vec<(&'static str, Action)> = app_actions().collect();
        assert!(items.iter().any(|(_, a)| *a == Action::OpenFile));
        assert!(items.iter().any(|(_, a)| *a == Action::Palette));
        assert!(items.iter().any(|(_, a)| *a == Action::Quit));
        let mut seen = std::collections::HashSet::new();
        for (_, action) in items {
            assert!(seen.insert(action), "acción repetida: {action:?}");
        }
    }
}
