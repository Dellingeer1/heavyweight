//! Editor de una línea de texto, común a los campos de la UI (hoy, el
//! renombre de un tab). La lógica es pura: el caller decide qué hacer con
//! ↩, Esc y ⌘X (`EditOutcome`) y se encarga del portapapeles.
//!
//! Las teclas llegan como `EditKey`, que se construye desde una tecla real de
//! winit (`from_key`) o desde un acorde del IPC (`from_chord`), así `vord key`
//! edita igual que el teclado.

use winit::event::KeyEvent;
use winit::keyboard::ModifiersState;

use crate::keys::{self, Chord, MOD_ALT, MOD_CMD, MOD_CTRL, MOD_SHIFT};

/// Tecla de edición, ya interpretada con sus modificadores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditKey {
    /// ↩ (con ⇧ si `shift`).
    Submit { shift: bool },
    /// Esc.
    Cancel,
    /// ⌫: un carácter, una palabra (⌥) o hasta el inicio (⌘).
    Backspace { word: bool, to_start: bool },
    /// ⌦.
    Delete,
    /// ←, o hasta el inicio con ⌘ o Inicio.
    Left { to_start: bool },
    /// →, o hasta el final con ⌘ o Fin.
    Right { to_end: bool },
    /// ⌘X: corta todo el texto.
    Cut,
    /// Texto a insertar.
    Text(String),
}

impl EditKey {
    /// Tecla real de winit. `None` si no edita (p. ej. ⌘K o ↑): el caller
    /// decide si la descarta.
    pub fn from_key(event: &KeyEvent, mods: ModifiersState) -> Option<Self> {
        Self::from_parts(
            keys::mods_bits(mods),
            keys::chord_key(event).as_deref(),
            event.text.as_deref(),
        )
    }

    /// Acorde del IPC (`vord key enter`). Las teclas de un carácter y `space`
    /// sin ⌘ ni ⌃ insertan su texto (con ⇧, en mayúscula).
    pub fn from_chord(chord: &Chord) -> Option<Self> {
        let key = chord.key.as_str();
        let text = match key {
            "space" => Some(" ".to_string()),
            "tab" => Some("\t".to_string()),
            k if k.chars().count() == 1 => Some(if chord.mods & MOD_SHIFT != 0 {
                k.to_uppercase()
            } else {
                k.to_string()
            }),
            _ => None,
        };
        Self::from_parts(chord.mods, Some(key), text.as_deref())
    }

    pub(crate) fn from_parts(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<Self> {
        let cmd = mods & MOD_CMD != 0;
        let ctrl = mods & MOD_CTRL != 0;
        let alt = mods & MOD_ALT != 0;
        if cmd && !ctrl && !alt && key == Some("x") {
            return Some(Self::Cut);
        }
        Some(match key {
            Some("enter") => Self::Submit {
                shift: mods & MOD_SHIFT != 0,
            },
            Some("escape") => Self::Cancel,
            Some("backspace") => Self::Backspace {
                word: alt,
                to_start: cmd,
            },
            Some("delete") => Self::Delete,
            Some("left") => Self::Left { to_start: cmd },
            Some("right") => Self::Right { to_end: cmd },
            Some("home") => Self::Left { to_start: true },
            Some("end") => Self::Right { to_end: true },
            _ => match text {
                Some(t) if !cmd && !ctrl && !t.is_empty() => Self::Text(t.to_string()),
                _ => return None,
            },
        })
    }
}

/// Resultado de aplicar una `EditKey`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOutcome {
    /// Cambió el texto.
    Changed,
    /// Solo se movió el cursor o cambió la selección.
    Moved,
    /// No pasó nada (p. ej. ⌫ al inicio).
    Unchanged,
    /// ↩: el caller confirma (o navega, con ⇧).
    Submit { shift: bool },
    /// Esc: el caller cancela.
    Cancel,
    /// ⌘X: se vació el campo; el caller copia este texto al portapapeles.
    Cut(String),
}

/// Texto de una línea con cursor y "todo seleccionado" (la única selección
/// posible: al abrir el campo o con ⌘A; escribir la reemplaza).
#[derive(Debug, Clone)]
pub struct LineEdit {
    text: String,
    /// Posición del cursor en bytes (siempre en frontera UTF-8).
    cursor: usize,
    selected_all: bool,
    max_chars: usize,
}

impl LineEdit {
    /// Campo con `initial`, todo seleccionado y el cursor al final. `initial`
    /// no se recorta: `max_chars` limita solo lo que se escribe o pega.
    pub fn new(initial: &str, max_chars: usize) -> Self {
        Self {
            cursor: initial.len(),
            text: initial.to_string(),
            selected_all: true,
            max_chars,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Posición del cursor en bytes.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_all_selected(&self) -> bool {
        self.selected_all
    }

    /// ⌘A: selecciona todo y lleva el cursor al final.
    pub fn select_all(&mut self) {
        self.selected_all = true;
        self.cursor = self.text.len();
    }

    /// Quita la selección sin mover el cursor (p. ej. al hacer clic en el campo).
    pub fn deselect(&mut self) {
        self.selected_all = false;
    }

    pub fn apply(&mut self, key: &EditKey) -> EditOutcome {
        let before = (self.text.len(), self.cursor, self.selected_all);
        match key {
            EditKey::Submit { shift } => return EditOutcome::Submit { shift: *shift },
            EditKey::Cancel => return EditOutcome::Cancel,
            EditKey::Cut => {
                self.selected_all = false;
                self.cursor = 0;
                return EditOutcome::Cut(std::mem::take(&mut self.text));
            }
            EditKey::Text(t) => {
                return if self.insert(t) {
                    EditOutcome::Changed
                } else {
                    EditOutcome::Unchanged
                };
            }
            EditKey::Backspace { word, to_start } => self.backspace(*word, *to_start),
            EditKey::Delete => self.delete_forward(),
            EditKey::Left { to_start } => self.move_left(*to_start),
            EditKey::Right { to_end } => self.move_right(*to_end),
        }
        if self.text.len() != before.0 {
            EditOutcome::Changed
        } else if (self.cursor, self.selected_all) != (before.1, before.2) {
            EditOutcome::Moved
        } else {
            EditOutcome::Unchanged
        }
    }

    /// Inserta texto en el cursor (o reemplaza todo si está seleccionado).
    /// Los saltos de línea y tabs se aplanan a espacios (pegar varias líneas
    /// las une en una), se quitan los demás caracteres de control y se respeta
    /// `max_chars`. Devuelve si cambió el texto.
    pub fn insert(&mut self, s: &str) -> bool {
        let clean: String = s
            .chars()
            .map(|c| {
                if matches!(c, '\n' | '\r' | '\t') {
                    ' '
                } else {
                    c
                }
            })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return false;
        }
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
        }
        let avail = self.max_chars.saturating_sub(self.text.chars().count());
        if avail == 0 {
            return false;
        }
        let to_add: String = clean.chars().take(avail).collect();
        self.text.insert_str(self.cursor, &to_add);
        self.cursor += to_add.len();
        true
    }

    fn backspace(&mut self, word: bool, to_start: bool) {
        if self.selected_all {
            self.clear();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let target = if to_start {
            0
        } else if word {
            let is_space = |s: &str| s.chars().all(char::is_whitespace);
            let mut i = self.cursor;
            while i > 0 && is_space(&self.text[prev_boundary(&self.text, i)..i]) {
                i = prev_boundary(&self.text, i);
            }
            while i > 0 && !is_space(&self.text[prev_boundary(&self.text, i)..i]) {
                i = prev_boundary(&self.text, i);
            }
            i
        } else {
            prev_boundary(&self.text, self.cursor)
        };
        self.text.drain(target..self.cursor);
        self.cursor = target;
    }

    fn delete_forward(&mut self) {
        if self.selected_all {
            self.clear();
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
    }

    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.selected_all = false;
    }

    fn move_left(&mut self, to_start: bool) {
        self.selected_all = false;
        self.cursor = if to_start {
            0
        } else {
            prev_boundary(&self.text, self.cursor)
        };
    }

    fn move_right(&mut self, to_end: bool) {
        self.selected_all = false;
        self.cursor = if to_end {
            self.text.len()
        } else {
            next_boundary(&self.text, self.cursor)
        };
    }
}

fn prev_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn next_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx >= s.len() {
        return s.len();
    }
    idx += 1;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> EditKey {
        EditKey::from_chord(&Chord::parse(s).unwrap()).unwrap()
    }

    fn text(s: &str) -> EditKey {
        EditKey::Text(s.into())
    }

    #[test]
    fn utf8_and_selection() {
        let mut e = LineEdit::new("Claude", 120);
        assert!(e.is_all_selected());
        // Escribir con todo seleccionado reemplaza el contenido.
        assert_eq!(e.apply(&text("Diseño UI")), EditOutcome::Changed);
        assert_eq!(e.text(), "Diseño UI");
        assert!(!e.is_all_selected());
        // Mover a la izquierda por caracteres multibyte ("ñ").
        for _ in 0..3 {
            assert_eq!(e.apply(&key("left")), EditOutcome::Moved);
        }
        e.apply(&key("backspace")); // borra 'o'
        e.apply(&text("ó"));
        assert_eq!(e.text(), "Diseñó UI");
        // ⌥⌫ borra una palabra.
        e.apply(&key("cmd+right"));
        e.apply(&key("alt+backspace"));
        assert_eq!(e.text(), "Diseñó ");
        // Los saltos de línea pegados se aplanan a espacio.
        e.insert("v2\nfinal");
        assert_eq!(e.text(), "Diseñó v2 final");
    }

    #[test]
    fn word_and_line_backspace() {
        let mut e = LineEdit::new("uno dos  tres", 120);
        e.apply(&key("end"));
        // ⌥⌫ salta los espacios y luego la palabra.
        e.apply(&key("alt+backspace"));
        assert_eq!(e.text(), "uno dos  ");
        e.apply(&key("alt+backspace"));
        assert_eq!(e.text(), "uno ");
        e.apply(&text("x"));
        e.apply(&key("left"));
        // ⌘⌫ borra hasta el inicio y deja lo que está a la derecha.
        e.apply(&key("cmd+backspace"));
        assert_eq!(e.text(), "x");
        assert_eq!(e.cursor(), 0);
        assert_eq!(e.apply(&key("backspace")), EditOutcome::Unchanged);
    }

    #[test]
    fn delete_forward() {
        let mut e = LineEdit::new("añb", 120);
        e.apply(&key("home"));
        e.apply(&key("right"));
        assert_eq!(e.apply(&key("delete")), EditOutcome::Changed);
        assert_eq!(e.text(), "ab");
        e.apply(&key("end"));
        assert_eq!(e.apply(&key("delete")), EditOutcome::Unchanged);
        // Con todo seleccionado, ⌦ vacía el campo.
        e.select_all();
        e.apply(&key("delete"));
        assert_eq!(e.text(), "");
    }

    #[test]
    fn max_chars() {
        let mut e = LineEdit::new("abcd", 4);
        e.deselect();
        assert!(!e.insert("x"));
        e.apply(&key("backspace"));
        assert!(e.insert("ñxyz"));
        assert_eq!(e.text(), "abcñ");
        assert_eq!(e.text().chars().count(), 4);
    }

    #[test]
    fn multiline_paste_flattens() {
        let mut e = LineEdit::new("", 120);
        e.insert("línea 1\r\nlínea\t2\n\x1b[31m");
        assert_eq!(e.text(), "línea 1  línea 2 [31m");
        // Solo controles: no cambia nada (ni la selección).
        e.select_all();
        assert!(!e.insert("\x07"));
        assert!(e.is_all_selected());
    }

    #[test]
    fn select_all_then_type() {
        let mut e = LineEdit::new("viejo", 120);
        e.apply(&key("left"));
        assert!(!e.is_all_selected());
        e.select_all();
        assert_eq!(e.cursor(), "viejo".len());
        e.apply(&key("shift+n"));
        e.apply(&key("u"));
        assert_eq!(e.text(), "Nu");
        // Con todo seleccionado, ⌫ vacía y ← solo quita la selección.
        e.select_all();
        assert_eq!(e.apply(&key("left")), EditOutcome::Moved);
        assert_eq!(e.text(), "Nu");
        e.select_all();
        e.apply(&key("backspace"));
        assert_eq!(e.text(), "");
    }

    #[test]
    fn submit_cancel_cut() {
        let mut e = LineEdit::new("abc", 120);
        assert_eq!(e.apply(&key("enter")), EditOutcome::Submit { shift: false });
        assert_eq!(
            e.apply(&key("shift+enter")),
            EditOutcome::Submit { shift: true }
        );
        assert_eq!(e.apply(&key("esc")), EditOutcome::Cancel);
        assert_eq!(e.text(), "abc");
        assert_eq!(e.apply(&key("cmd+x")), EditOutcome::Cut("abc".into()));
        assert_eq!(e.text(), "");
        assert_eq!(e.cursor(), 0);
    }

    #[test]
    fn chord_to_edit_key() {
        let k = |s: &str| EditKey::from_chord(&Chord::parse(s).unwrap());
        assert_eq!(k("enter"), Some(EditKey::Submit { shift: false }));
        assert_eq!(k("return"), Some(EditKey::Submit { shift: false }));
        assert_eq!(k("escape"), Some(EditKey::Cancel));
        assert_eq!(
            k("alt+backspace"),
            Some(EditKey::Backspace {
                word: true,
                to_start: false
            })
        );
        assert_eq!(
            k("cmd+backspace"),
            Some(EditKey::Backspace {
                word: false,
                to_start: true
            })
        );
        assert_eq!(k("delete"), Some(EditKey::Delete));
        assert_eq!(k("cmd+left"), Some(EditKey::Left { to_start: true }));
        assert_eq!(k("right"), Some(EditKey::Right { to_end: false }));
        assert_eq!(k("home"), Some(EditKey::Left { to_start: true }));
        assert_eq!(k("end"), Some(EditKey::Right { to_end: true }));
        assert_eq!(k("cmd+x"), Some(EditKey::Cut));
        assert_eq!(k("a"), Some(EditKey::Text("a".into())));
        assert_eq!(k("shift+a"), Some(EditKey::Text("A".into())));
        assert_eq!(k("space"), Some(EditKey::Text(" ".into())));
        // Con ⌘ o ⌃ no es texto: queda para el keymap (⌘A, ⌘V, ⌘⇧E…).
        assert_eq!(k("cmd+a"), None);
        assert_eq!(k("cmd+v"), None);
        assert_eq!(k("cmd+shift+e"), None);
        assert_eq!(k("ctrl+c"), None);
        assert_eq!(k("up"), None);
        assert_eq!(k("pageup"), None);
    }
}
