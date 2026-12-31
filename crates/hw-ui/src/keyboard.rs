//! Teclado: atajos, campos de texto, envío de teclas al pane, entrada
//! simulada por IPC y reporte de foco.

use alacritty_terminal::term::TermMode;
use hw_core::config::OptionAsAlt;
use hw_core::{MainScreen, TaskId};
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;

use crate::find_bar::is_regex_toggle;
use crate::keys::{Action, Chord, EncodeOpts, Keymap};
use crate::line_edit::EditKey;
use crate::search::{is_search_toggle, search_key};
use crate::{App, keys, macos};

/// Entrada simulada por el IPC (`vord key`, `vord type`), en orden. Se procesa
/// en el hilo de la UI tras atender el socket, por el mismo camino que el
/// teclado real salvo que nunca llega al pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingInput {
    /// Acorde: al campo de texto si hay uno y es una tecla de edición (o ⌥⌘R
    /// con la barra de búsqueda); si no, al keymap. Sin campo ni atajo, se
    /// ignora.
    Chord(Chord),
    /// Texto para el campo de texto activo; sin campo, se ignora.
    Text(String),
}

impl App {
    /// Hay un campo de texto con el foco del teclado: el renombre de un tab o
    /// la barra de búsqueda (si están los dos, manda el renombre). Mientras
    /// tanto ninguna tecla llega al pane.
    pub(crate) fn text_field_active(&self) -> bool {
        self.settings.as_ref().is_some_and(|m| m.edit.is_some())
            || self.task_modal.is_some()
            || self.note_editor.is_some()
            || self.picker.is_some()
            || self.tab_edit.is_some()
            || self.find.is_some()
            || self.search.is_some()
    }

    /// Tecla de edición para el campo de texto activo.
    pub(crate) fn text_field_key(&mut self, key: &EditKey) {
        if self.tab_edit.is_some() {
            self.tab_edit_key(key);
        } else if self.find.is_some() {
            self.find_key(key);
        }
    }

    /// Texto (IME, pegado o `vord type`) para el campo de texto activo.
    pub(crate) fn text_field_insert(&mut self, text: &str) {
        if let Some(modal) = &mut self.settings {
            if let Some(edit) = &mut modal.edit
                && edit.line.insert(text)
            {
                edit.error = None;
                self.needs_redraw = true;
            }
            return;
        }
        if let Some(modal) = &mut self.task_modal {
            if modal.insert(text) {
                self.needs_redraw = true;
            }
        } else if let Some(editor) = &mut self.note_editor {
            if editor.insert(text) {
                self.needs_redraw = true;
            }
        } else if self.picker.is_some() {
            self.picker_insert(text);
        } else if let Some(edit) = &mut self.tab_edit {
            if edit.line.insert(text) {
                self.needs_redraw = true;
            }
        } else if self.find.is_some() {
            self.find_insert(text);
        } else if self.search.is_some() {
            self.search_insert(text);
        }
    }

    /// Copiar, pegar y seleccionar todo con un campo de texto activo: van al
    /// campo y no al pane. Devuelve `false` si la acción no es para el campo.
    /// Con la barra de búsqueda, ⌘C sin todo seleccionado copia la selección
    /// del pane.
    pub(crate) fn text_field_action(&mut self, a: Action) -> bool {
        if let Some(edit) = self.settings.as_mut().and_then(|m| m.edit.as_mut()) {
            match a {
                Action::SelectAll => {
                    edit.line.select_all();
                    self.needs_redraw = true;
                    return true;
                }
                Action::Copy => {
                    if edit.line.is_all_selected() {
                        macos::clipboard_set(edit.line.text());
                    }
                    return true;
                }
                Action::Paste => {
                    if let Some(clip) = macos::clipboard_get() {
                        self.text_field_insert(&clip);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        if let Some(modal) = &mut self.task_modal {
            match a {
                Action::SelectAll => {
                    if modal.select_all() {
                        self.needs_redraw = true;
                    }
                    return true;
                }
                Action::Copy => {
                    if let Some(text) = modal.copy_text() {
                        macos::clipboard_set(text);
                    }
                    return true;
                }
                Action::Paste => {
                    if let Some(clip) = macos::clipboard_get() {
                        self.text_field_insert(&clip);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        if let Some(editor) = &mut self.note_editor {
            match a {
                Action::SelectAll => {
                    if editor.select_all() {
                        self.needs_redraw = true;
                    }
                    return true;
                }
                Action::Copy => {
                    if let Some(text) = editor.copy_text() {
                        macos::clipboard_set(text);
                    }
                    return true;
                }
                Action::Paste => {
                    if let Some(clip) = macos::clipboard_get() {
                        self.text_field_insert(&clip);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        if let Some(picker) = &mut self.picker {
            match a {
                Action::SelectAll => {
                    picker.list.line.select_all();
                    self.needs_redraw = true;
                    return true;
                }
                Action::Copy => {
                    if picker.list.line.is_all_selected() {
                        macos::clipboard_set(picker.list.line.text());
                    }
                    return true;
                }
                Action::Paste => {
                    if let Some(clip) = macos::clipboard_get() {
                        self.text_field_insert(&clip);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        let line = if let Some(edit) = &mut self.tab_edit {
            &mut edit.line
        } else if let Some(bar) = &mut self.find {
            if a == Action::Copy && (!bar.line.is_all_selected() || bar.line.text().is_empty()) {
                return false;
            }
            &mut bar.line
        } else if let Some(search) = &mut self.search {
            &mut search.line
        } else {
            return false;
        };
        match a {
            Action::SelectAll => {
                line.select_all();
                self.needs_redraw = true;
            }
            // Sin selección parcial: ⌘C copia solo con todo seleccionado.
            Action::Copy => {
                if line.is_all_selected() {
                    macos::clipboard_set(line.text());
                }
            }
            // En el renombre, varias líneas se unen con espacios, como al
            // escribirlas; en la barra de búsqueda se usa la primera.
            Action::Paste => {
                if let Some(clip) = macos::clipboard_get() {
                    self.text_field_insert(&clip);
                }
            }
            _ => return false,
        }
        true
    }

    /// Procesa la entrada simulada encolada por el IPC.
    pub(crate) fn run_pending_input(&mut self, el: &ActiveEventLoop) {
        for input in std::mem::take(&mut self.pending_input) {
            if self.settings.is_some() {
                match input {
                    PendingInput::Chord(c) => {
                        let text = keys::chord_text(&c);
                        self.settings_input(c.mods, Some(&c.key), text.as_deref(), el);
                    }
                    PendingInput::Text(t) => self.text_field_insert(&t),
                }
                continue;
            }
            if self.task_modal.is_some() {
                match input {
                    PendingInput::Chord(c) => {
                        let text = keys::chord_text(&c);
                        self.task_modal_input(c.mods, Some(&c.key), text.as_deref(), el);
                    }
                    PendingInput::Text(t) => self.text_field_insert(&t),
                }
                continue;
            }
            if self.note_editor.is_some() {
                match input {
                    PendingInput::Chord(c) => {
                        let text = keys::chord_text(&c);
                        self.note_input(c.mods, Some(&c.key), text.as_deref(), el);
                    }
                    PendingInput::Text(t) => self.text_field_insert(&t),
                }
                continue;
            }
            if self.picker.is_some() {
                match input {
                    PendingInput::Chord(c) => {
                        let text = keys::chord_text(&c);
                        self.picker_input(c.mods, Some(&c.key), text.as_deref(), el);
                    }
                    PendingInput::Text(t) => self.text_field_insert(&t),
                }
                continue;
            }
            if self.keyboard_captured() {
                if let PendingInput::Chord(c) = input {
                    let text = keys::chord_text(&c);
                    self.captured_input(c.mods, Some(&c.key), text.as_deref(), el);
                }
                continue;
            }
            match input {
                PendingInput::Chord(c) => {
                    if self.tab_edit.is_none() && self.find.is_some() {
                        let edit = EditKey::from_chord(&c);
                        self.find_chord(c.mods, Some(c.key), edit, el);
                    } else if self.search_has_keyboard() {
                        let text = match c.key.as_str() {
                            "space" => Some(" ".to_string()),
                            _ => keys::chord_text(&c),
                        };
                        self.search_chord(c.mods, Some(&c.key), text.as_deref(), el);
                    } else {
                        match route_pending_chord(
                            &c,
                            &self.keymap,
                            self.text_field_active(),
                            self.session.screen,
                            self.in_task_list(),
                            self.empty_task_view(),
                        ) {
                            PendingChordRoute::TextField(k) => self.text_field_key(&k),
                            PendingChordRoute::Action(a) => self.action(a, el),
                            PendingChordRoute::Review => {
                                let text = keys::chord_text(&c);
                                self.review_input(c.mods, Some(&c.key), text.as_deref());
                            }
                            PendingChordRoute::Tree => {
                                let text = keys::chord_text(&c);
                                self.tree_input(c.mods, Some(&c.key), text.as_deref());
                            }
                            PendingChordRoute::TaskList => {
                                let text = keys::chord_text(&c);
                                self.task_list_input(c.mods, Some(&c.key), text.as_deref());
                            }
                            PendingChordRoute::TaskDetail(id) => {
                                let text = keys::chord_text(&c);
                                self.task_detail_input(id, c.mods, Some(&c.key), text.as_deref());
                            }
                            PendingChordRoute::Ignore => {}
                        }
                    }
                }
                PendingInput::Text(t) => self.text_field_insert(&t),
            }
        }
    }

    /// Tecla con la barra de búsqueda abierta, del teclado o del IPC: ⌥⌘R
    /// alterna el modo regex; los atajos con ⌘ o ⌃ del keymap van primero
    /// (⌘End baja al final del pane y no mueve el caret); después, la edición;
    /// por último, el resto del keymap (p. ej. ⇧RePág desplaza el pane).
    fn find_chord(
        &mut self,
        mods: u8,
        key: Option<String>,
        edit: Option<EditKey>,
        el: &ActiveEventLoop,
    ) {
        match decide_find_chord(mods, key.as_deref(), edit, &self.keymap) {
            FindChordDecision::RegexToggle => self.toggle_find_regex(),
            FindChordDecision::Action(a) => self.action(a, el),
            FindChordDecision::Edit(e) => self.find_key(&e),
            FindChordDecision::Ignore => {}
        }
    }

    fn search_has_keyboard(&self) -> bool {
        self.search.is_some() && self.tab_edit.is_none() && self.find.is_none()
    }

    fn search_chord(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        match decide_search_chord(mods, key, text, &self.keymap) {
            SearchChordDecision::Input => self.search_input(mods, key, text),
            SearchChordDecision::Action(a) => self.action(a, el),
            SearchChordDecision::Ignore => {}
        }
    }

    pub(crate) fn key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
        // Con el modal de configuración abierto, es el único destino del teclado.
        if self.settings.is_some() {
            if event.state == ElementState::Pressed {
                self.settings_input(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    event.text.as_deref(),
                    el,
                );
            }
            return;
        }
        if self.task_modal.is_some() {
            if event.state == ElementState::Pressed {
                self.task_modal_input(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    event.text.as_deref(),
                    el,
                );
            }
            return;
        }
        if self.note_editor.is_some() {
            if event.state == ElementState::Pressed {
                self.note_input(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    event.text.as_deref(),
                    el,
                );
            }
            return;
        }
        if self.picker.is_some() {
            if event.state == ElementState::Pressed {
                self.picker_input(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    event.text.as_deref(),
                    el,
                );
            }
            return;
        }
        if self.keyboard_captured() {
            if event.state == ElementState::Pressed {
                let text = keys::produced_text(&event);
                self.captured_input(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    text.as_deref(),
                    el,
                );
            }
            return;
        }
        // Con la barra de búsqueda abierta nada llega al pane.
        if self.tab_edit.is_none() && self.find.is_some() {
            if event.state == ElementState::Pressed {
                let mods = keys::mods_bits(self.modifiers);
                let edit = EditKey::from_key(&event, self.modifiers);
                self.find_chord(mods, keys::chord_key(&event), edit, el);
            }
            return;
        }
        if self.search_has_keyboard() {
            if event.state == ElementState::Pressed {
                self.search_chord(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    event.text.as_deref(),
                    el,
                );
            }
            return;
        }
        if self.text_field_active() {
            if event.state == ElementState::Pressed
                && let Some(k) = EditKey::from_key(&event, self.modifiers)
            {
                self.text_field_key(&k);
            }
            return;
        }
        if event.state == ElementState::Pressed {
            let mods = keys::mods_bits(self.modifiers);
            if let Some(k) = keys::chord_key(&event)
                && let Some(a) =
                    self.keymap
                        .lookup_with_text(mods, &k, keys::produced_text(&event).as_deref())
            {
                self.action(a, el);
                return;
            }
            if let Some(screen) = self.session.screen {
                let key = keys::chord_key(&event);
                let text = keys::produced_text(&event);
                match screen {
                    MainScreen::Review(_) => {
                        self.review_input(mods, key.as_deref(), text.as_deref());
                    }
                    MainScreen::Files(_) => {
                        self.tree_input(mods, key.as_deref(), text.as_deref());
                    }
                    MainScreen::Search(_) => {}
                }
                return;
            }
            if self.in_task_list() {
                let text = keys::produced_text(&event);
                self.task_list_input(mods, keys::chord_key(&event).as_deref(), text.as_deref());
                return;
            }
            if let Some(id) = self.empty_task_view() {
                let text = keys::produced_text(&event);
                self.task_detail_input(
                    id,
                    mods,
                    keys::chord_key(&event).as_deref(),
                    text.as_deref(),
                );
                return;
            }
            // Atajos traducidos según el agente del pane enfocado (p. ej. Ctrl+M en Claude).
            if let Some(k) = keys::chord_key(&event)
                && let Some(p) = self.session.focused_pane()
                && let Some(pu) = self.panes.get(&p)
                && let Some(agent) = pu.agent.as_ref().map(|a| a.kind.clone())
                && let Some(target) = self.agent_keys.lookup(&agent, mods, &k).cloned()
            {
                let mode = *pu.handle.term.lock().mode();
                if let Some(bytes) = keys::encode_chord(&target, mode) {
                    self.scroll_to_bottom(p);
                    self.write_input(p, bytes);
                }
                return;
            }
        }
        if self.session.screen.is_some() || self.in_task_list() || self.empty_task_view().is_some()
        {
            return;
        }
        if self.preedit.is_some() {
            return;
        }
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let mode = *pu.handle.term.lock().mode();
        // Cmd+tecla sin atajo de Heavyweight: solo llega a la terminal si el programa
        // activó el protocolo kitty (que puede reportar Super); si no, se descarta.
        if self.modifiers.super_key() && !mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) {
            return;
        }
        let opts = EncodeOpts {
            // winit ya decide qué Option es Alt (izquierda/derecha); si la tecla
            // llegó con Alt y la config lo permite, se trata como Meta.
            option_as_alt: self.config.option_as_alt != OptionAsAlt::None,
        };
        if let Some(bytes) = keys::encode(&event, self.modifiers, mode, opts) {
            if event.state == ElementState::Pressed {
                self.scroll_to_bottom(p);
                if let Some(pu) = self.panes.get_mut(&p) {
                    let mut t = pu.handle.term.lock();
                    if t.selection.is_some() {
                        t.selection = None;
                        drop(t);
                        pu.dirty = true;
                        self.needs_redraw = true;
                    }
                }
            }
            self.write_input(p, bytes);
        }
    }

    fn captured_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if self.shortcuts.is_some() {
            self.shortcuts_input(mods, key, text, el);
        } else if self.nav.is_some() {
            self.nav_input(mods, key, text, el);
        }
    }

    pub(crate) fn send_focus_report(&mut self, focused: bool) {
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        if pu
            .handle
            .term
            .lock()
            .mode()
            .contains(TermMode::FOCUS_IN_OUT)
        {
            self.reactor.write(
                p,
                if focused {
                    b"\x1b[I".to_vec()
                } else {
                    b"\x1b[O".to_vec()
                },
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FindChordDecision {
    RegexToggle,
    Action(Action),
    Edit(EditKey),
    Ignore,
}

fn decide_find_chord(
    mods: u8,
    key: Option<&str>,
    edit: Option<EditKey>,
    keymap: &Keymap,
) -> FindChordDecision {
    if is_regex_toggle(mods, key) {
        return FindChordDecision::RegexToggle;
    }
    let action = key.and_then(|k| keymap.lookup(mods, k));
    let shortcut = mods & (keys::MOD_CMD | keys::MOD_CTRL) != 0;
    match (action, edit) {
        (Some(a), _) if shortcut && !matches!(a, Action::GoBack | Action::GoForward) => {
            FindChordDecision::Action(a)
        }
        (_, Some(e)) => FindChordDecision::Edit(e),
        (Some(a), None) => FindChordDecision::Action(a),
        (None, None) => FindChordDecision::Ignore,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SearchChordDecision {
    Input,
    Action(Action),
    Ignore,
}

fn decide_search_chord(
    mods: u8,
    key: Option<&str>,
    text: Option<&str>,
    keymap: &Keymap,
) -> SearchChordDecision {
    if is_search_toggle(mods, key) {
        return SearchChordDecision::Input;
    }
    let action = key.and_then(|k| keymap.lookup_with_text(mods, k, text));
    let shortcut = mods & (keys::MOD_CMD | keys::MOD_CTRL) != 0;
    match action {
        Some(a) if shortcut => SearchChordDecision::Action(a),
        _ if search_key(mods, key, text).is_some() => SearchChordDecision::Input,
        Some(a) => SearchChordDecision::Action(a),
        None => SearchChordDecision::Ignore,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PendingChordRoute {
    TextField(EditKey),
    Action(Action),
    Review,
    Tree,
    TaskList,
    TaskDetail(TaskId),
    Ignore,
}

fn route_pending_chord(
    chord: &Chord,
    keymap: &Keymap,
    text_field_active: bool,
    screen: Option<MainScreen>,
    in_task_list: bool,
    empty_task_view: Option<TaskId>,
) -> PendingChordRoute {
    if text_field_active && let Some(k) = EditKey::from_chord(chord) {
        return PendingChordRoute::TextField(k);
    }
    if let Some(a) =
        keymap.lookup_with_text(chord.mods, &chord.key, keys::chord_text(chord).as_deref())
    {
        return PendingChordRoute::Action(a);
    }
    if text_field_active {
        return PendingChordRoute::Ignore;
    }
    match screen {
        Some(MainScreen::Review(_)) => return PendingChordRoute::Review,
        Some(MainScreen::Files(_)) => return PendingChordRoute::Tree,
        Some(MainScreen::Search(_)) => return PendingChordRoute::Ignore,
        None => {}
    }
    if in_task_list {
        return PendingChordRoute::TaskList;
    }
    if let Some(id) = empty_task_view {
        return PendingChordRoute::TaskDetail(id);
    }
    PendingChordRoute::Ignore
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hw_core::{MainScreen, ReviewTarget, TaskId};

    use super::{
        FindChordDecision, PendingChordRoute, SearchChordDecision, decide_find_chord,
        decide_search_chord, route_pending_chord,
    };
    use crate::keys::{Action, Chord, Keymap, MOD_ALT, MOD_CMD, chord_text};
    use crate::line_edit::EditKey;

    const REVIEW: Option<MainScreen> = Some(MainScreen::Review(ReviewTarget::Task(TaskId(1))));
    const FILES: Option<MainScreen> = Some(MainScreen::Files(ReviewTarget::Task(TaskId(1))));
    const SEARCH: Option<MainScreen> = Some(MainScreen::Search(ReviewTarget::Task(TaskId(1))));

    #[test]
    fn campo_activo_enruta_edicion_o_keymap_sin_caer_a_tareas() {
        let keymap = Keymap::new(&BTreeMap::new());
        let paste = Chord::parse("cmd+v").unwrap();
        let copy = Chord::parse("cmd+c").unwrap();
        let select_all = Chord::parse("cmd+a").unwrap();
        let enter = Chord::parse("enter").unwrap();
        let up = Chord::parse("up").unwrap();

        assert_eq!(
            route_pending_chord(&paste, &keymap, true, None, true, Some(TaskId(1))),
            PendingChordRoute::Action(Action::Paste)
        );
        assert_eq!(
            route_pending_chord(&copy, &keymap, true, None, true, Some(TaskId(1))),
            PendingChordRoute::Action(Action::Copy)
        );
        assert_eq!(
            route_pending_chord(&select_all, &keymap, true, None, true, Some(TaskId(1))),
            PendingChordRoute::Action(Action::SelectAll)
        );
        assert_eq!(
            route_pending_chord(&enter, &keymap, true, None, true, Some(TaskId(1))),
            PendingChordRoute::TextField(EditKey::Submit { shift: false })
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, true, None, true, None),
            PendingChordRoute::Ignore
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, true, None, false, Some(TaskId(1))),
            PendingChordRoute::Ignore
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, false, None, true, None),
            PendingChordRoute::TaskList
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, false, None, false, Some(TaskId(1))),
            PendingChordRoute::TaskDetail(TaskId(1))
        );
    }

    #[test]
    fn visor_de_diffs_tiene_prioridad_sobre_lista_y_detalle() {
        let keymap = Keymap::new(&BTreeMap::new());
        let up = Chord::parse("up").unwrap();
        let copy = Chord::parse("cmd+c").unwrap();
        let enter = Chord::parse("enter").unwrap();

        assert_eq!(
            route_pending_chord(&up, &keymap, false, REVIEW, true, Some(TaskId(1))),
            PendingChordRoute::Review
        );
        assert_eq!(
            route_pending_chord(&copy, &keymap, false, REVIEW, true, Some(TaskId(1))),
            PendingChordRoute::Action(Action::Copy)
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, true, REVIEW, true, Some(TaskId(1))),
            PendingChordRoute::Ignore
        );
        assert_eq!(
            route_pending_chord(&enter, &keymap, true, REVIEW, true, Some(TaskId(1))),
            PendingChordRoute::TextField(EditKey::Submit { shift: false })
        );
    }

    #[test]
    fn arbol_de_archivos_recibe_las_teclas_y_la_busqueda_las_ignora() {
        let keymap = Keymap::new(&BTreeMap::new());
        let up = Chord::parse("up").unwrap();
        let tree = Chord::parse("cmd+shift+o").unwrap();

        assert_eq!(
            route_pending_chord(&up, &keymap, false, FILES, true, Some(TaskId(1))),
            PendingChordRoute::Tree
        );
        assert_eq!(
            route_pending_chord(&tree, &keymap, false, FILES, true, Some(TaskId(1))),
            PendingChordRoute::Action(Action::FileTree)
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, true, FILES, true, None),
            PendingChordRoute::Ignore
        );
        assert_eq!(
            route_pending_chord(&up, &keymap, false, SEARCH, true, Some(TaskId(1))),
            PendingChordRoute::Ignore
        );
    }

    #[test]
    fn busqueda_en_el_codigo_atiende_atajos_y_despues_el_campo() {
        let overrides = BTreeMap::from([
            ("cmd+alt+w".to_string(), "new_tab".to_string()),
            ("up".to_string(), "new_tab".to_string()),
            ("f5".to_string(), "file_tree".to_string()),
        ]);
        let keymap = Keymap::new(&overrides);
        let decide = |chord: &str| {
            let chord = Chord::parse(chord).unwrap();
            let text = chord_text(&chord);
            decide_search_chord(chord.mods, Some(&chord.key), text.as_deref(), &keymap)
        };

        for chord in [
            "cmd+alt+w",
            "cmd+alt+r",
            "up",
            "alt+down",
            "pagedown",
            "enter",
            "escape",
            "left",
            "alt+left",
            "cmd+backspace",
            "cmd+x",
            "a",
            "shift+a",
            "backspace",
        ] {
            assert_eq!(decide(chord), SearchChordDecision::Input, "{chord}");
        }
        for (chord, action) in [
            ("cmd+left", Action::GoBack),
            ("cmd+right", Action::GoForward),
            ("cmd+c", Action::Copy),
            ("cmd+v", Action::Paste),
            ("cmd+a", Action::SelectAll),
            ("cmd+f", Action::Find),
            ("cmd+shift+f", Action::SearchCode),
            ("cmd+shift+o", Action::FileTree),
            ("cmd+j", Action::NavMode),
            ("ctrl+tab", Action::NextTab),
            ("f5", Action::FileTree),
        ] {
            assert_eq!(
                decide(chord),
                SearchChordDecision::Action(action),
                "{chord}"
            );
        }
        for chord in ["tab", "f7", "shift+up"] {
            assert_eq!(decide(chord), SearchChordDecision::Ignore, "{chord}");
        }
    }

    #[test]
    fn cmd_flechas_editan_con_campo_activo_y_navegan_sin_el() {
        let keymap = Keymap::new(&BTreeMap::new());
        let cmd_left = Chord::parse("cmd+left").unwrap();
        let cmd_right = Chord::parse("cmd+right").unwrap();

        assert_eq!(
            route_pending_chord(&cmd_left, &keymap, true, None, true, None),
            PendingChordRoute::TextField(EditKey::Left { to_start: true })
        );
        assert_eq!(
            route_pending_chord(&cmd_right, &keymap, true, None, true, None),
            PendingChordRoute::TextField(EditKey::Right { to_end: true })
        );
        assert_eq!(
            route_pending_chord(&cmd_left, &keymap, false, None, true, None),
            PendingChordRoute::Action(Action::GoBack)
        );
        assert_eq!(
            route_pending_chord(&cmd_right, &keymap, false, None, false, None),
            PendingChordRoute::Action(Action::GoForward)
        );
    }

    #[test]
    fn find_chord_prioriza_edicion_para_atras_y_adelante() {
        let keymap = Keymap::new(&BTreeMap::new());

        assert_eq!(
            decide_find_chord(
                MOD_CMD,
                Some("left"),
                Some(EditKey::Left { to_start: true }),
                &keymap,
            ),
            FindChordDecision::Edit(EditKey::Left { to_start: true })
        );
        assert_eq!(
            decide_find_chord(
                MOD_CMD,
                Some("right"),
                Some(EditKey::Right { to_end: true }),
                &keymap,
            ),
            FindChordDecision::Edit(EditKey::Right { to_end: true })
        );
        assert_eq!(
            decide_find_chord(
                MOD_CMD,
                Some("end"),
                Some(EditKey::Right { to_end: true }),
                &keymap,
            ),
            FindChordDecision::Action(Action::ScrollBottom)
        );
        assert_eq!(
            decide_find_chord(MOD_CMD | MOD_ALT, Some("r"), None, &keymap),
            FindChordDecision::RegexToggle
        );

        let mut custom = BTreeMap::new();
        custom.insert("cmd+[".to_string(), "go_back".to_string());
        let custom_km = Keymap::new(&custom);
        assert_eq!(
            decide_find_chord(MOD_CMD, Some("["), None, &custom_km),
            FindChordDecision::Action(Action::GoBack)
        );
    }
}
