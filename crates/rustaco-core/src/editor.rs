//! Editor state: a text model plus its selections, with the commands a
//! code editor issues (typing, deleting, cursor movement, undo/redo).

use crate::model::{
    map_through, units, units_to_string, ContentChange, Edit, EditError, HistoryResult, TextModel,
};
use crate::position::{Position, Range, Selection};

/// Cursor movement commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
}

#[derive(Debug, Clone)]
pub struct Editor {
    model: TextModel,
    /// Never empty. Index 0 is the primary selection.
    selections: Vec<Selection>,
    read_only: bool,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        Self::new_units(&units(text))
    }

    /// `new` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn new_units(text: &[u16]) -> Self {
        Self {
            model: TextModel::new_units(text),
            selections: vec![Selection::caret(Position::new(1, 1))],
            read_only: false,
        }
    }

    pub fn model(&self) -> &TextModel {
        &self.model
    }

    pub fn value(&self) -> String {
        self.model.value()
    }

    /// The document as UTF-16 code units.
    pub fn value_units(&self) -> Vec<u16> {
        self.model.value_units()
    }

    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }

    pub fn primary_selection(&self) -> Selection {
        self.selections[0]
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Replaces the document and resets the cursor to the start.
    /// Undo history is cleared, as in Monaco's `setValue`.
    pub fn set_value(&mut self, text: &str) -> ContentChange {
        self.set_value_units(&units(text))
    }

    /// `set_value` for UTF-16 code units.
    pub fn set_value_units(&mut self, text: &[u16]) -> ContentChange {
        self.selections = vec![Selection::caret(Position::new(1, 1))];
        self.model.set_value_units(text)
    }

    /// Sets selections, validating each one against the document.
    /// An empty list leaves a single caret at the start of the document.
    pub fn set_selections(&mut self, selections: &[Selection]) {
        let validated: Vec<Selection> = selections
            .iter()
            .map(|s| Selection {
                anchor: self.model.validate_position(s.anchor),
                active: self.model.validate_position(s.active),
            })
            .collect();
        self.selections = normalize_selections(validated);
    }

    /// Replaces the text at each selection with `text`. Multi-cursor aware.
    /// Plain word characters coalesce into a single undo step, while
    /// whitespace and newlines start a new one.
    pub fn type_text(&mut self, text: &str) -> Result<Vec<ContentChange>, EditError> {
        self.type_units(&units(text))
    }

    /// `type_text` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn type_units(&mut self, text: &[u16]) -> Result<Vec<ContentChange>, EditError> {
        let edits: Vec<Edit> = self
            .selections
            .iter()
            .map(|s| Edit {
                range: s.range(),
                text: text.to_vec(),
            })
            .collect();
        // Whitespace is ASCII or a non-ASCII space; a lone surrogate is never whitespace, so the lossy
        // form gives the same answer.
        let coalesce = !units_to_string(text).contains(char::is_whitespace);
        self.apply_and_collapse(&edits, coalesce)
    }

    /// Deletes the selected text, or the character before each caret.
    pub fn delete_left(&mut self) -> Result<Vec<ContentChange>, EditError> {
        let edits: Vec<Edit> = self
            .selections
            .iter()
            .filter_map(|s| {
                let range = if s.is_empty() {
                    let caret = self.model.validate_position(s.active);
                    Range::new(self.model.position_left(caret), caret)
                } else {
                    s.range()
                };
                (!range.is_empty()).then(|| Edit {
                    range,
                    text: Vec::new(),
                })
            })
            .collect();
        self.apply_and_collapse(&edits, false)
    }

    /// Deletes the selected text, or the character after each caret.
    pub fn delete_right(&mut self) -> Result<Vec<ContentChange>, EditError> {
        let edits: Vec<Edit> = self
            .selections
            .iter()
            .filter_map(|s| {
                let range = if s.is_empty() {
                    let caret = self.model.validate_position(s.active);
                    Range::new(caret, self.model.position_right(caret))
                } else {
                    s.range()
                };
                (!range.is_empty()).then(|| Edit {
                    range,
                    text: Vec::new(),
                })
            })
            .collect();
        self.apply_and_collapse(&edits, false)
    }

    /// Applies explicit edits. Selections are re-mapped through the edits unless
    /// `select_after` supplies new ones.
    pub fn execute_edits(
        &mut self,
        edits: &[Edit],
        select_after: Option<Vec<Selection>>,
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let before = self.selections.clone();
        let changes = self.model.apply_edits(edits, coalesce, &before)?;
        let next = match select_after {
            Some(sels) => {
                let validated = sels
                    .iter()
                    .map(|s| Selection {
                        anchor: self.model.validate_position(s.anchor),
                        active: self.model.validate_position(s.active),
                    })
                    .collect();
                normalize_selections(validated)
            }
            None => normalize_selections(
                before
                    .iter()
                    .map(|s| Selection {
                        anchor: map_through(s.anchor, &changes),
                        active: map_through(s.active, &changes),
                    })
                    .collect(),
            ),
        };
        self.selections = next;
        self.model.set_cursor_after(&self.selections);
        Ok(changes)
    }

    /// Moves every cursor. With `select`, the anchor stays put and the active end moves.
    pub fn move_cursor(&mut self, movement: Movement, select: bool) {
        let model = &self.model;
        let next: Vec<Selection> = self
            .selections
            .iter()
            .map(|s| {
                let s = Selection {
                    anchor: model.validate_position(s.anchor),
                    active: model.validate_position(s.active),
                };
                let target = match movement {
                    Movement::Left if !select && !s.is_empty() => s.range().start,
                    Movement::Right if !select && !s.is_empty() => s.range().end,
                    Movement::Left => model.position_left(s.active),
                    Movement::Right => model.position_right(s.active),
                    Movement::Up => {
                        if s.active.line > 1 {
                            let line = s.active.line - 1;
                            let max = model.line_max_column(line).unwrap();
                            Position::new(line, s.active.column.min(max))
                        } else {
                            Position::new(1, 1)
                        }
                    }
                    Movement::Down => {
                        if s.active.line < model.line_count() {
                            let line = s.active.line + 1;
                            let max = model.line_max_column(line).unwrap();
                            Position::new(line, s.active.column.min(max))
                        } else {
                            model.end_position()
                        }
                    }
                    Movement::LineStart => Position::new(s.active.line, 1),
                    Movement::LineEnd => {
                        Position::new(s.active.line, model.line_max_column(s.active.line).unwrap())
                    }
                    Movement::DocumentStart => Position::new(1, 1),
                    Movement::DocumentEnd => model.end_position(),
                };
                if select {
                    Selection {
                        anchor: s.anchor,
                        active: target,
                    }
                } else {
                    Selection::caret(target)
                }
            })
            .collect();
        self.selections = normalize_selections(next);
    }

    pub fn select_all(&mut self) {
        self.selections = vec![Selection {
            anchor: Position::new(1, 1),
            active: self.model.end_position(),
        }];
    }

    pub fn undo(&mut self) -> Option<Vec<ContentChange>> {
        self.ensure_writable().ok()?;
        let HistoryResult {
            changes,
            selections,
        } = self.model.undo()?;
        self.selections = normalize_selections(selections);
        Some(changes)
    }

    pub fn redo(&mut self) -> Option<Vec<ContentChange>> {
        self.ensure_writable().ok()?;
        let HistoryResult {
            changes,
            selections,
        } = self.model.redo()?;
        self.selections = normalize_selections(selections);
        Some(changes)
    }

    pub fn push_undo_stop(&mut self) {
        self.model.push_stack_element();
    }

    fn ensure_writable(&self) -> Result<(), EditError> {
        if self.read_only {
            Err(EditError::ReadOnly)
        } else {
            Ok(())
        }
    }

    /// Applies edits, then moves every cursor to the end of its own edit.
    fn apply_and_collapse(
        &mut self,
        edits: &[Edit],
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let before = self.selections.clone();
        let changes = self.model.apply_edits(edits, coalesce, &before)?;
        let carets = before
            .iter()
            .map(|s| Selection::caret(map_through(s.range().end, &changes)))
            .collect();
        self.selections = normalize_selections(carets);
        self.model.set_cursor_after(&self.selections);
        Ok(changes)
    }
}

/// Drops duplicate selections, keeping the first occurrence so the primary stays primary.
fn normalize_selections(selections: Vec<Selection>) -> Vec<Selection> {
    let mut out: Vec<Selection> = Vec::with_capacity(selections.len());
    for s in selections {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    if out.is_empty() {
        out.push(Selection::caret(Position::new(1, 1)));
    }
    out
}
