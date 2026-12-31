use std::cell::RefCell;

use hw_core::diff::{DiffLine, LineKind};
use hw_core::note::MAX_NOTE_CHARS;
use hw_core::{NoteSide, TaskId};
use hw_render::FontStyle;
use winit::event_loop::ActiveEventLoop;

use crate::keys::{Action, MOD_CMD, MOD_SHIFT};
use crate::task_modal::unix_now;
use crate::text_area::{AreaKey, AreaOutcome, TextArea};
use crate::{App, macos};

pub(crate) const DEFAULT_NOTE_WIDTH: f32 = 440.0;
pub(crate) const EMPTY_NOTE_TOAST: &str = "Escribe el comentario";
pub(crate) const NO_LINE_TOAST: &str = "Elige una línea para comentar";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoteOutcome {
    Changed,
    Moved,
    Unchanged,
    Submit(String),
    Empty,
    Cancel,
    Cut(String),
}

pub(crate) struct NoteEditor {
    pub task: TaskId,
    pub path: String,
    pub side: NoteSide,
    pub line: u32,
    pub quote: String,
    pub area: TextArea,
    pub width: f32,
    pub scroll: usize,
}

impl NoteEditor {
    pub(crate) fn insert(&mut self, text: &str) -> bool {
        self.area.insert(text)
    }

    pub(crate) fn select_all(&mut self) -> bool {
        if self.area.text().is_empty() {
            return false;
        }
        self.area.select_all();
        true
    }

    pub(crate) fn copy_text(&self) -> Option<&str> {
        (self.area.is_all_selected() && !self.area.text().is_empty()).then_some(self.area.text())
    }

    pub(crate) fn try_submit(&self) -> NoteOutcome {
        let text = self.area.text().trim();
        if text.is_empty() {
            return NoteOutcome::Empty;
        }
        NoteOutcome::Submit(text.to_string())
    }

    pub(crate) fn handle_key(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        measure: impl Fn(&str) -> f32,
    ) -> NoteOutcome {
        if mods == 0 && key == Some("escape") {
            return NoteOutcome::Cancel;
        }
        if (mods == 0 || mods == MOD_CMD) && key == Some("enter") {
            return self.try_submit();
        }
        if key == Some("enter") && mods != MOD_SHIFT {
            return NoteOutcome::Unchanged;
        }
        let effective_text = text.or(if key == Some("space") {
            Some(" ")
        } else {
            None
        });
        let Some(area_key) = AreaKey::from_parts(mods, key, effective_text) else {
            return NoteOutcome::Unchanged;
        };
        match self.area.apply(&area_key, self.width, measure) {
            AreaOutcome::Submit => self.try_submit(),
            AreaOutcome::Cancel => NoteOutcome::Cancel,
            AreaOutcome::Cut(cut) => NoteOutcome::Cut(cut),
            AreaOutcome::Changed => NoteOutcome::Changed,
            AreaOutcome::Moved => NoteOutcome::Moved,
            AreaOutcome::Unchanged => NoteOutcome::Unchanged,
        }
    }
}

pub(crate) fn note_anchor(line: &DiffLine) -> Option<(NoteSide, u32)> {
    match line.kind {
        LineKind::Removed => line.old_line.map(|n| (NoteSide::Old, n)),
        LineKind::Added | LineKind::Context => line.new_line.map(|n| (NoteSide::New, n)),
    }
}

fn fallback_measure(s: &str, scale: f32) -> f32 {
    s.chars().count() as f32 * 8.0 * scale.max(1.0)
}

impl App {
    pub(crate) fn open_note_editor(&mut self) {
        let Some(review) = self.review.as_ref() else {
            return;
        };
        let Some(task_id) = review.target.task() else {
            return;
        };
        let anchor = review
            .current()
            .zip(review.cursor_line())
            .and_then(|(file, line)| {
                note_anchor(line)
                    .map(|(side, num)| (task_id, file.path.clone(), side, num, line.text.clone()))
            });
        let Some((task, path, side, line, quote)) = anchor else {
            self.toast(NO_LINE_TOAST);
            return;
        };
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = None;
        self.shortcuts = None;
        self.note_editor = Some(NoteEditor {
            task,
            path,
            side,
            line,
            quote,
            area: TextArea::new("", MAX_NOTE_CHARS),
            width: DEFAULT_NOTE_WIDTH,
            scroll: 0,
        });
        self.needs_redraw = true;
    }

    pub(crate) fn submit_note_editor(&mut self) {
        let Some(outcome) = self.note_editor.as_ref().map(NoteEditor::try_submit) else {
            return;
        };
        self.apply_note_editor_outcome(outcome);
    }

    pub(crate) fn note_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if let Some(k) = key
            && let Some(a) = self.keymap.lookup_with_text(mods, k, text)
        {
            match a {
                Action::Quit => {
                    self.action(Action::Quit, el);
                    return;
                }
                Action::Copy | Action::Paste | Action::SelectAll => {
                    self.text_field_action(a);
                    return;
                }
                _ => {}
            }
        }
        let is_cut = mods == MOD_CMD && key == Some("x");
        if self.preedit.is_some() && !is_cut {
            return;
        }
        let scale = self.scale;
        let outcome = {
            let Some(editor) = &mut self.note_editor else {
                return;
            };
            if let Some(r) = self.renderer.as_mut() {
                let ts = RefCell::new(&mut r.text);
                editor.handle_key(mods, key, text, |s| {
                    ts.borrow_mut().measure(s, FontStyle::Ui)
                })
            } else {
                editor.handle_key(mods, key, text, |s| fallback_measure(s, scale))
            }
        };
        self.apply_note_editor_outcome(outcome);
    }

    fn apply_note_editor_outcome(&mut self, outcome: NoteOutcome) {
        match outcome {
            NoteOutcome::Submit(text) => {
                self.preedit = None;
                let Some(editor) = self.note_editor.take() else {
                    return;
                };
                if let Some(task) = self.session.task_mut(editor.task)
                    && task
                        .add_note(
                            editor.path,
                            editor.side,
                            editor.line,
                            editor.quote,
                            text,
                            unix_now(),
                        )
                        .is_some()
                {
                    self.sync_review_notes();
                    self.schedule_save();
                }
                self.needs_redraw = true;
            }
            NoteOutcome::Empty => {
                self.preedit = None;
                self.toast(EMPTY_NOTE_TOAST);
            }
            NoteOutcome::Cancel => {
                self.preedit = None;
                self.note_editor = None;
                self.needs_redraw = true;
            }
            NoteOutcome::Cut(text) => {
                macos::clipboard_set(&text);
                self.needs_redraw = true;
            }
            NoteOutcome::Changed | NoteOutcome::Moved => {
                self.needs_redraw = true;
            }
            NoteOutcome::Unchanged => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff_line(kind: LineKind, old_line: Option<u32>, new_line: Option<u32>) -> DiffLine {
        DiffLine {
            kind,
            old_line,
            new_line,
            text: "contenido".to_string(),
            no_newline: false,
        }
    }

    fn mono(s: &str) -> f32 {
        s.chars().count() as f32
    }

    fn make_editor() -> NoteEditor {
        NoteEditor {
            task: TaskId(1),
            path: "src/lib.rs".to_string(),
            side: NoteSide::New,
            line: 10,
            quote: "let x = 1;".to_string(),
            area: TextArea::new("", MAX_NOTE_CHARS),
            width: DEFAULT_NOTE_WIDTH,
            scroll: 0,
        }
    }

    #[test]
    fn ancla_para_quitada_agregada_y_contexto() {
        let quitada = diff_line(LineKind::Removed, Some(12), None);
        assert_eq!(note_anchor(&quitada), Some((NoteSide::Old, 12)));

        let quitada_sin_numero = diff_line(LineKind::Removed, None, Some(12));
        assert_eq!(note_anchor(&quitada_sin_numero), None);

        let agregada = diff_line(LineKind::Added, None, Some(25));
        assert_eq!(note_anchor(&agregada), Some((NoteSide::New, 25)));

        let agregada_sin_numero = diff_line(LineKind::Added, Some(25), None);
        assert_eq!(note_anchor(&agregada_sin_numero), None);

        let contexto = diff_line(LineKind::Context, Some(8), Some(9));
        assert_eq!(note_anchor(&contexto), Some((NoteSide::New, 9)));

        let contexto_sin_numero = diff_line(LineKind::Context, Some(8), None);
        assert_eq!(note_anchor(&contexto_sin_numero), None);
    }

    #[test]
    fn teclado_del_editor_guarda_salta_cancela_y_corta() {
        let mut ed = make_editor();
        assert_eq!(
            ed.handle_key(0, Some("enter"), None, mono),
            NoteOutcome::Empty
        );

        assert!(ed.insert("  primera"));
        assert_eq!(
            ed.handle_key(MOD_SHIFT, Some("enter"), None, mono),
            NoteOutcome::Changed
        );
        assert!(ed.insert("segunda  "));
        assert_eq!(ed.area.text(), "  primera\nsegunda  ");

        assert_eq!(
            ed.handle_key(0, Some("enter"), None, mono),
            NoteOutcome::Submit("primera\nsegunda".to_string())
        );
        assert_eq!(
            ed.handle_key(MOD_CMD, Some("enter"), None, mono),
            NoteOutcome::Submit("primera\nsegunda".to_string())
        );
        assert_eq!(
            ed.handle_key(0, Some("escape"), None, mono),
            NoteOutcome::Cancel
        );

        assert!(ed.select_all());
        assert_eq!(ed.copy_text(), Some("  primera\nsegunda  "));
        assert_eq!(
            ed.handle_key(MOD_CMD, Some("x"), None, mono),
            NoteOutcome::Cut("  primera\nsegunda  ".to_string())
        );
        assert_eq!(ed.area.text(), "");
        assert!(!ed.select_all());
        assert_eq!(ed.copy_text(), None);
    }
}
