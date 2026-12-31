use hw_core::fuzzy::{FuzzyIndex, FuzzyQuery, match_positions};
use hw_core::{MainScreen, Session, TaskId, WorkspaceId};
use winit::event_loop::ActiveEventLoop;

use crate::keys::{Action, Chord, Keymap};
use crate::review::REVIEW_KEYS;
use crate::search::SEARCH_KEYS;
use crate::shortcuts::app_actions;
use crate::task_list::{TASK_DETAIL_KEYS, TASK_LIST_KEYS};
use crate::tree::TREE_KEYS;
use crate::{App, keys};

const LIST_COMMANDS: &[(&str, &str)] = &[
    ("↩", "enter"),
    ("l", "l"),
    ("r", "r"),
    ("v", "v"),
    ("o", "o"),
    ("M", "shift+m"),
    ("e", "e"),
    ("p", "p"),
    ("h", "h"),
    ("t", "t"),
    ("⌫  d", "backspace"),
    ("c", "c"),
    ("x", "x"),
];

const CARD_COMMANDS: &[(&str, &str)] = &[
    ("l", "l"),
    ("e", "e"),
    ("r", "r"),
    ("↩", "enter"),
    ("⌫  d", "backspace"),
    ("a", "a"),
    ("v", "v"),
    ("t", "t"),
    ("s", "s"),
    ("g", "g"),
    ("u", "u"),
    ("i", "i"),
    ("c", "c"),
    ("o", "o"),
    ("Esc", "escape"),
];

const REVIEW_COMMANDS: &[(&str, &str)] = &[
    ("m", "m"),
    ("e", "e"),
    ("↩  c", "c"),
    ("⌫  d", "backspace"),
    ("s", "s"),
    ("M", "shift+m"),
    ("r", "r"),
    ("b", "b"),
    ("Esc  q", "escape"),
];

const TREE_COMMANDS: &[(&str, &str)] = &[("↩  e", "enter"), ("r", "r"), ("Esc  q", "escape")];

const SEARCH_COMMANDS: &[(&str, &str)] = &[
    ("↩", "enter"),
    ("⌥⌘W", "cmd+alt+w"),
    ("⌥⌘R", "cmd+alt+r"),
    ("Esc", "escape"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    List,
    Card(TaskId),
    Review,
    Tree,
    Search,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaletteTarget {
    Action(Action),
    Screen(Screen, &'static str),
    Tab(usize),
    Task(TaskId),
    Project(WorkspaceId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaletteEntry {
    pub label: String,
    pub detail: String,
    pub keys: String,
    pub target: PaletteTarget,
}

pub(crate) fn screen_entries(screen: Screen) -> Vec<PaletteEntry> {
    let (table, commands, detail) = match screen {
        Screen::List => (TASK_LIST_KEYS, LIST_COMMANDS, "Lista de tareas"),
        Screen::Card(_) => (TASK_DETAIL_KEYS, CARD_COMMANDS, "Ficha de la tarea"),
        Screen::Review => (REVIEW_KEYS, REVIEW_COMMANDS, "Visor de cambios"),
        Screen::Tree => (TREE_KEYS, TREE_COMMANDS, "Árbol de archivos"),
        Screen::Search => (SEARCH_KEYS, SEARCH_COMMANDS, "Buscar en el código"),
    };
    commands
        .iter()
        .filter_map(|&(keys, chord)| {
            let &(_, label) = table.iter().find(|&&(k, _)| k == keys)?;
            Some(PaletteEntry {
                label: label.to_string(),
                detail: detail.to_string(),
                keys: keys.to_string(),
                target: PaletteTarget::Screen(screen, chord),
            })
        })
        .collect()
}

pub(crate) fn action_entries(keymap: &Keymap) -> Vec<PaletteEntry> {
    app_actions()
        .map(|(section, action)| {
            let raw_label = action.label();
            let label = raw_label
                .strip_suffix('…')
                .unwrap_or(&raw_label)
                .to_string();
            let keys = keymap
                .chord_for(action)
                .map(Chord::to_symbols)
                .unwrap_or_default();
            PaletteEntry {
                label,
                detail: section.to_string(),
                keys,
                target: PaletteTarget::Action(action),
            }
        })
        .collect()
}

pub(crate) fn task_entries(session: &Session) -> Vec<PaletteEntry> {
    session
        .workspaces
        .iter()
        .flat_map(|ws| {
            ws.tasks
                .iter()
                .filter(|task| !task.is_closed())
                .map(move |task| PaletteEntry {
                    label: task.title.clone(),
                    detail: format!("Tarea · {}", ws.name),
                    keys: String::new(),
                    target: PaletteTarget::Task(task.id),
                })
        })
        .collect()
}

pub(crate) fn project_entries(session: &Session, keymap: &Keymap) -> Vec<PaletteEntry> {
    session
        .workspaces
        .iter()
        .enumerate()
        .map(|(idx, ws)| {
            let number = idx + 1;
            let keys = u8::try_from(number)
                .ok()
                .filter(|&n| n <= 9)
                .and_then(|n| keymap.chord_for(Action::Project(n)))
                .map(Chord::to_symbols)
                .unwrap_or_default();
            PaletteEntry {
                label: ws.name.clone(),
                detail: format!("Proyecto {number}"),
                keys,
                target: PaletteTarget::Project(ws.id),
            }
        })
        .collect()
}

pub(crate) fn palette_index(entries: &[PaletteEntry]) -> FuzzyIndex {
    let bytes = entries
        .iter()
        .map(|entry| entry.label.len() + 1 + entry.detail.len())
        .sum();
    let mut index = FuzzyIndex::with_capacity(entries.len(), bytes);
    let mut text = String::new();
    for entry in entries {
        text.clear();
        text.push_str(&entry.label);
        text.push(' ');
        text.push_str(&entry.detail);
        index.push_label(&text);
    }
    index
}

pub(crate) fn entry_highlights(
    query: &FuzzyQuery,
    entry: &PaletteEntry,
) -> (Vec<usize>, Vec<usize>) {
    let text = format!("{} {}", entry.label, entry.detail);
    let label_len = entry.label.chars().count();
    let mut label_hits = Vec::new();
    let mut detail_hits = Vec::new();
    for pos in match_positions(query, &text, false) {
        if pos < label_len {
            label_hits.push(pos);
        } else if pos > label_len {
            detail_hits.push(pos - label_len - 1);
        }
    }
    (label_hits, detail_hits)
}

impl App {
    pub(crate) fn palette_entries(&self) -> Vec<PaletteEntry> {
        let mut entries = Vec::new();
        let screen = match self.session.screen {
            Some(MainScreen::Review(_)) => Some(Screen::Review),
            Some(MainScreen::Files(_)) => Some(Screen::Tree),
            Some(MainScreen::Search(_)) => Some(Screen::Search),
            None if self.in_task_list() => Some(Screen::List),
            None => self.empty_task_view().map(Screen::Card),
        };
        if let Some(screen) = screen {
            entries.extend(screen_entries(screen));
        }
        entries.extend(action_entries(&self.keymap));
        if !self.session.dashboard
            && self.session.screen.is_none()
            && let Some(ws) = self.session.active_workspace()
        {
            for (idx, tab) in ws.current_tabs().iter().enumerate() {
                let number = idx + 1;
                let keys = u8::try_from(number)
                    .ok()
                    .filter(|&n| n <= 8)
                    .and_then(|n| self.keymap.chord_for(Action::Tab(n)))
                    .map(Chord::to_symbols)
                    .unwrap_or_default();
                entries.push(PaletteEntry {
                    label: self.tab_label_for(tab, Some(&ws.name)),
                    detail: format!("Tab {number}"),
                    keys,
                    target: PaletteTarget::Tab(idx),
                });
            }
        }
        entries.extend(task_entries(&self.session));
        entries.extend(project_entries(&self.session, &self.keymap));
        entries
    }

    pub(crate) fn run_palette_target(&mut self, target: PaletteTarget, el: &ActiveEventLoop) {
        match target {
            PaletteTarget::Action(a) => self.action(a, el),
            PaletteTarget::Screen(screen, chord) => {
                let Some(c) = Chord::parse(chord) else {
                    return;
                };
                let text = keys::chord_text(&c);
                match screen {
                    Screen::List => self.task_list_input(c.mods, Some(&c.key), text.as_deref()),
                    Screen::Card(id) => {
                        self.task_detail_input(id, c.mods, Some(&c.key), text.as_deref())
                    }
                    Screen::Review => self.review_input(c.mods, Some(&c.key), text.as_deref()),
                    Screen::Tree => self.tree_input(c.mods, Some(&c.key), text.as_deref()),
                    Screen::Search => self.search_input(c.mods, Some(&c.key), text.as_deref()),
                }
            }
            PaletteTarget::Tab(i) => {
                if self
                    .session
                    .active_workspace_mut()
                    .is_some_and(|ws| ws.set_current_active(i))
                {
                    self.after_layout_change();
                }
            }
            PaletteTarget::Project(id) => {
                if let Some(i) = self.session.workspaces.iter().position(|ws| ws.id == id)
                    && self.session.activate_workspace(i)
                {
                    self.after_layout_change();
                }
            }
            PaletteTarget::Task(id) => self.open_task(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hw_core::{Task, TaskStatus};

    use super::*;

    #[test]
    fn acciones_cubren_app_actions_con_sus_atajos() {
        let keymap = Keymap::new(&BTreeMap::new());
        let entries = action_entries(&keymap);
        let expected: Vec<(&'static str, Action)> = app_actions().collect();

        assert_eq!(entries.len(), expected.len());
        for (entry, (section, action)) in entries.iter().zip(expected) {
            let expected_label = action.label();
            let expected_label = expected_label.strip_suffix('…').unwrap_or(&expected_label);
            let expected_keys = keymap
                .chord_for(action)
                .map(Chord::to_symbols)
                .unwrap_or_default();

            assert_eq!(entry.label, expected_label);
            assert!(!entry.label.ends_with('…'));
            assert_eq!(entry.detail, section);
            assert_eq!(entry.keys, expected_keys);
            assert_eq!(entry.target, PaletteTarget::Action(action));
        }

        let settings = entries
            .iter()
            .find(|e| e.target == PaletteTarget::Action(Action::Settings))
            .unwrap();
        assert_eq!(settings.label, "Configuración");
        assert_eq!(settings.keys, "⌘,");
    }

    #[test]
    fn atajo_cambiado_por_la_persona_se_refleja() {
        let mut overrides = BTreeMap::new();
        overrides.insert("cmd+p".to_string(), "none".to_string());
        overrides.insert("cmd+shift+p".to_string(), "palette".to_string());
        overrides.insert("cmd+,".to_string(), "none".to_string());

        let keymap = Keymap::new(&overrides);
        let entries = action_entries(&keymap);

        let palette = entries
            .iter()
            .find(|e| e.target == PaletteTarget::Action(Action::Palette))
            .unwrap();
        assert_eq!(palette.keys, "⌘⇧P");

        let settings = entries
            .iter()
            .find(|e| e.target == PaletteTarget::Action(Action::Settings))
            .unwrap();
        assert_eq!(settings.keys, "");
    }

    #[test]
    fn tareas_incluye_solo_las_abiertas() {
        let mut session = Session::new();
        session.add_workspace("/tmp/alfa".into());
        session.add_workspace("/tmp/beta".into());

        let mut pendiente = Task::new(TaskId(1), "Pendiente".into(), String::new(), 1);
        pendiente.status = TaskStatus::Pending;

        let mut cerrada = Task::new(TaskId(2), "Cerrada".into(), String::new(), 2);
        cerrada.status = TaskStatus::Closed;

        let mut activa = Task::new(TaskId(3), "Activa".into(), String::new(), 3);
        activa.status = TaskStatus::Active;

        let mut con_pr = Task::new(TaskId(4), "Con PR".into(), String::new(), 4);
        con_pr.status = TaskStatus::WithPr;

        session.workspaces[0].tasks = vec![pendiente, cerrada];
        session.workspaces[1].tasks = vec![activa, con_pr];

        let entries = task_entries(&session);
        assert_eq!(
            entries,
            vec![
                PaletteEntry {
                    label: "Pendiente".into(),
                    detail: "Tarea · alfa".into(),
                    keys: String::new(),
                    target: PaletteTarget::Task(TaskId(1)),
                },
                PaletteEntry {
                    label: "Activa".into(),
                    detail: "Tarea · beta".into(),
                    keys: String::new(),
                    target: PaletteTarget::Task(TaskId(3)),
                },
                PaletteEntry {
                    label: "Con PR".into(),
                    detail: "Tarea · beta".into(),
                    keys: String::new(),
                    target: PaletteTarget::Task(TaskId(4)),
                },
            ]
        );
    }

    #[test]
    fn proyectos_tienen_atajo_del_uno_al_nueve_y_el_decimo_vacio() {
        let mut session = Session::new();
        for i in 1..=10 {
            session.add_workspace(format!("/tmp/proyecto-{i}").into());
        }
        let keymap = Keymap::new(&BTreeMap::new());
        let entries = project_entries(&session, &keymap);

        assert_eq!(entries.len(), 10);
        for (idx, entry) in entries.iter().enumerate() {
            let number = idx + 1;
            let ws = &session.workspaces[idx];
            assert_eq!(entry.label, ws.name);
            assert_eq!(entry.detail, format!("Proyecto {number}"));
            assert_eq!(entry.target, PaletteTarget::Project(ws.id));
            if number <= 9 {
                assert_eq!(entry.keys, format!("⌘⌥{number}"));
            } else {
                assert_eq!(entry.keys, "");
            }
        }
    }

    #[test]
    fn entry_highlights_reparte_entre_etiqueta_y_detalle() {
        let entry = PaletteEntry {
            label: "Configuración".into(),
            detail: "Ventana y configuración".into(),
            keys: "⌘,".into(),
            target: PaletteTarget::Action(Action::Settings),
        };

        assert_eq!(
            entry_highlights(&FuzzyQuery::new("conf vent"), &entry),
            (vec![0, 1, 2, 3], vec![0, 1, 2, 3])
        );
        assert_eq!(
            entry_highlights(&FuzzyQuery::new("cion"), &entry),
            (vec![9, 10, 11, 12], vec![])
        );
        assert_eq!(
            entry_highlights(&FuzzyQuery::new("ventana"), &entry),
            (vec![], vec![0, 1, 2, 3, 4, 5, 6])
        );
        assert_eq!(
            entry_highlights(&FuzzyQuery::new("n v"), &entry),
            (vec![2], vec![0])
        );
        assert_eq!(
            entry_highlights(&FuzzyQuery::new(""), &entry),
            (vec![], vec![])
        );
    }

    #[test]
    fn buscar_acciones_devuelve_primero_lo_esperado() {
        let keymap = Keymap::new(&BTreeMap::new());
        let entries = action_entries(&keymap);
        let index = palette_index(&entries);

        let first = |query: &str| -> Action {
            let hits = index.search(&FuzzyQuery::new(query), None, 5);
            let idx = *hits.top.first().expect("debería haber resultados") as usize;
            match entries[idx].target {
                PaletteTarget::Action(action) => action,
                ref other => panic!("se esperaba una acción, llegó {other:?}"),
            }
        };

        assert_eq!(first("nueva tarea"), Action::NewTask);
        assert_eq!(first("tarea nueva"), Action::NewTask);
        assert_eq!(first("configuracion"), Action::Settings);
    }

    const OMITTED_LIST: &[&str] = &["↑↓  jk", "⌥↑  ⌥↓", "n"];
    const OMITTED_CARD: &[&str] = &["↑  ↓"];
    const OMITTED_REVIEW: &[&str] = &["↑↓  jk", "n  p", "←→", "Espacio  ⇧Espacio", "g  G"];
    const OMITTED_TREE: &[&str] = &["↑↓  jk", "→  l", "←  h", "Espacio  ⇧Espacio", "g  G"];
    const OMITTED_SEARCH: &[&str] = &["↑  ↓", "⌥↑  ⌥↓", "⇞  ⇟"];

    #[test]
    fn toda_accion_sale_primera_al_escribir_su_nombre() {
        let entries = action_entries(&Keymap::new(&BTreeMap::new()));
        let index = palette_index(&entries);
        for entry in &entries {
            let hits = index.search(&FuzzyQuery::new(&entry.label), None, 1);
            let first = &entries[hits.top[0] as usize];
            assert_eq!(first.label, entry.label);
        }
    }

    #[test]
    fn cada_fila_de_las_tablas_esta_en_comandos_u_omitidas() {
        let cases = [
            ("lista", TASK_LIST_KEYS, LIST_COMMANDS, OMITTED_LIST),
            ("ficha", TASK_DETAIL_KEYS, CARD_COMMANDS, OMITTED_CARD),
            ("visor", REVIEW_KEYS, REVIEW_COMMANDS, OMITTED_REVIEW),
            ("árbol", TREE_KEYS, TREE_COMMANDS, OMITTED_TREE),
            ("búsqueda", SEARCH_KEYS, SEARCH_COMMANDS, OMITTED_SEARCH),
        ];

        for (name, table, commands, omitted) in cases {
            for &(keys, _) in table {
                let in_commands = commands.iter().any(|&(k, _)| k == keys);
                let in_omitted = omitted.contains(&keys);
                assert!(
                    in_commands ^ in_omitted,
                    "en {name}, la fila {keys:?} debe estar exactamente en comandos u omitidas"
                );
            }
            for &(keys, _) in commands {
                assert!(
                    table.iter().any(|&(k, _)| k == keys),
                    "en {name}, el comando {keys:?} no existe en la tabla"
                );
            }
            for &keys in omitted {
                assert!(
                    table.iter().any(|&(k, _)| k == keys),
                    "en {name}, la omitida {keys:?} no existe en la tabla"
                );
            }
            assert_eq!(
                commands.len() + omitted.len(),
                table.len(),
                "en {name}, sobran o faltan entradas entre comandos y omitidas"
            );
        }
    }

    #[test]
    fn chord_parse_entiende_todos_los_acordes_de_pantalla() {
        for &(keys, chord) in LIST_COMMANDS
            .iter()
            .chain(CARD_COMMANDS)
            .chain(REVIEW_COMMANDS)
            .chain(TREE_COMMANDS)
            .chain(SEARCH_COMMANDS)
        {
            assert!(
                Chord::parse(chord).is_some(),
                "Chord::parse no entendió {chord:?} para {keys:?}"
            );
        }
    }

    #[test]
    fn screen_entries_toma_descripciones_y_detalle_de_su_tabla() {
        let cases = [
            (
                Screen::List,
                "Lista de tareas",
                TASK_LIST_KEYS,
                LIST_COMMANDS,
            ),
            (
                Screen::Card(TaskId(7)),
                "Ficha de la tarea",
                TASK_DETAIL_KEYS,
                CARD_COMMANDS,
            ),
            (
                Screen::Review,
                "Visor de cambios",
                REVIEW_KEYS,
                REVIEW_COMMANDS,
            ),
            (Screen::Tree, "Árbol de archivos", TREE_KEYS, TREE_COMMANDS),
            (
                Screen::Search,
                "Buscar en el código",
                SEARCH_KEYS,
                SEARCH_COMMANDS,
            ),
        ];

        for (screen, detail, table, commands) in cases {
            let entries = screen_entries(screen);
            assert_eq!(entries.len(), commands.len());
            for (entry, &(keys, chord)) in entries.iter().zip(commands) {
                let &(_, expected_label) = table
                    .iter()
                    .find(|&&(k, _)| k == keys)
                    .expect("la tecla debe existir en la tabla");
                assert_eq!(entry.label, expected_label);
                assert_eq!(entry.detail, detail);
                assert_eq!(entry.keys, keys);
                assert_eq!(entry.target, PaletteTarget::Screen(screen, chord));
            }
        }
    }
}
