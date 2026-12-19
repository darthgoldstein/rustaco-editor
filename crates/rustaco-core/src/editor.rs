//! Editor state: a text model plus its cursors, with the commands a code editor issues (typing,
//! deleting, cursor movement, undo/redo).

use crate::cursor::{run_command, CursorConfig, CursorState, Cursors};
use crate::edit_ops;
use crate::model::{
    map_through, units, units_to_string, ContentChange, Edit, EditError, HistoryResult, TextModel,
};
use crate::position::{Range, Selection};

pub use crate::cursor::Command;

/// Cursor movement commands. Same as `cursor::Command`, which covers every command ported so far.
pub type Movement = Command;

#[derive(Debug, Clone)]
pub struct Editor {
    model: TextModel,
    /// Never empty. Index 0 is the primary cursor.
    cursors: Cursors,
    config: CursorConfig,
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
            cursors: Cursors::default(),
            config: CursorConfig::default(),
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

    /// One selection per cursor, in cursor order. Index 0 is the primary cursor.
    pub fn selections(&self) -> Vec<Selection> {
        self.cursors.selections()
    }

    pub fn primary_selection(&self) -> Selection {
        self.cursors.primary().selection()
    }

    /// The full cursor states, including the leftover visible columns that vertical moves use.
    pub fn cursor_states(&self) -> &[CursorState] {
        self.cursors.states()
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
        self.cursors = Cursors::default();
        self.model.set_value_units(text)
    }

    /// Sets selections, validating each one against the document.
    /// An empty list leaves a single caret at the start of the document.
    pub fn set_selections(&mut self, selections: &[Selection]) {
        if selections.is_empty() {
            self.cursors = Cursors::default();
            return;
        }
        let states: Vec<CursorState> = selections
            .iter()
            .map(|s| CursorState::from_selection(*s))
            .collect();
        self.cursors.set_states(&self.model, &self.config, &states);
    }

    /// Types `text` at each cursor, as Monaco's `type` does for a non-keyboard source: the whole text is one
    /// `ReplaceCommand` on each selection, and it also deletes the selection when the text is empty.
    pub fn type_text(&mut self, text: &str) -> Result<Vec<ContentChange>, EditError> {
        self.type_units(&units(text))
    }

    /// `type_text` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn type_units(&mut self, text: &[u16]) -> Result<Vec<ContentChange>, EditError> {
        // Plain text coalesces into the current undo step, and whitespace starts a new one.
        let coalesce = !units_to_string(text).contains(char::is_whitespace);
        let commands = edit_ops::replace_commands(&self.cursors.selections(), text);
        self.execute_replace_commands(commands, coalesce)
    }

    /// Types `text` as a keyboard `type` does: one code point at a time, so each character is its own edit,
    /// and a line break is Monaco's Enter. A plain character coalesces into the current undo step, and
    /// whitespace starts a new one. Monaco's typing interceptors are not ported; their settings are fixed to
    /// switch them off.
    pub fn type_keyboard(&mut self, text: &str) -> Result<Vec<ContentChange>, EditError> {
        self.type_keyboard_units(&units(text))
    }

    /// `type_keyboard` for UTF-16 code units.
    pub fn type_keyboard_units(&mut self, text: &[u16]) -> Result<Vec<ContentChange>, EditError> {
        let mut changes = Vec::new();
        let mut offset = 0;
        while offset < text.len() {
            let len = if (0xD800..=0xDBFF).contains(&text[offset])
                && offset + 1 < text.len()
                && (0xDC00..=0xDFFF).contains(&text[offset + 1])
            {
                2
            } else {
                1
            };
            let ch = &text[offset..offset + len];
            // Whitespace is ASCII or a non-ASCII space; a lone surrogate is never whitespace, so the lossy
            // form gives the same answer.
            let coalesce = !units_to_string(ch).contains(char::is_whitespace);
            let commands = edit_ops::replace_commands(&self.cursors.selections(), ch);
            changes.extend(self.execute_replace_commands(commands, coalesce)?);
            offset += len;
        }
        Ok(changes)
    }

    /// Deletes the selected text, or the character before each caret, as Monaco's `deleteLeft` does.
    pub fn delete_left(&mut self) -> Result<Vec<ContentChange>, EditError> {
        let commands =
            edit_ops::delete_left_commands(&self.model, &self.config, &self.cursors.selections());
        self.execute_replace_commands(commands, false)
    }

    /// Deletes the selected text, or the character after each caret, as Monaco's `deleteRight` does.
    pub fn delete_right(&mut self) -> Result<Vec<ContentChange>, EditError> {
        let commands =
            edit_ops::delete_right_commands(&self.model, &self.config, &self.cursors.selections());
        self.execute_replace_commands(commands, false)
    }

    /// Runs one `ReplaceCommand` per cursor (`None` for a cursor with nothing to do), as Monaco's
    /// `CommandExecutor` does. Overlapping commands are resolved by the loser rule. Each surviving cursor
    /// moves to the end of its own inserted text, and cursors that lost are removed.
    fn execute_replace_commands(
        &mut self,
        commands: Vec<Option<Edit>>,
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let before = self.cursors.selections();
        // Operations keep the order of their cursor, as Monaco's `identifier.major`.
        let raw: Vec<(usize, Edit)> = commands
            .into_iter()
            .enumerate()
            .filter_map(|(i, c)| c.map(|e| (i, e)))
            // Monaco skips an operation that is empty on both sides.
            .filter(|(_, e)| !(e.range.is_empty() && e.text.is_empty()))
            .collect();
        if raw.is_empty() {
            return Ok(Vec::new());
        }
        let keyed: Vec<(usize, Range)> = raw.iter().map(|(i, e)| (*i, e.range)).collect();
        let losers = edit_ops::loser_cursors(&keyed);
        // Monaco ignores every command when the first cursor would lose.
        if losers.contains(&0) {
            return Ok(Vec::new());
        }
        let kept: Vec<(usize, Edit)> = raw
            .into_iter()
            .filter(|(i, _)| !losers.contains(i))
            .collect();
        if kept.is_empty() {
            return Ok(Vec::new());
        }
        let edits: Vec<Edit> = kept.iter().map(|(_, e)| e.clone()).collect();
        let (changes, ends) = self.model.push_edits_with_ends(&edits, coalesce, &before)?;

        let mut after = before.clone();
        for (k, (cursor, edit)) in kept.iter().enumerate() {
            // The first operation of a cursor decides its state, as `inverseEditOperations[0]` does.
            if kept[..k].iter().any(|(c, _)| c == cursor) {
                continue;
            }
            let end = ends[k].unwrap_or_else(|| map_through(edit.range.end, &changes));
            after[*cursor] = Selection::caret(end);
        }
        let mut survivors: Vec<Selection> = Vec::with_capacity(after.len());
        for (i, sel) in after.into_iter().enumerate() {
            if !losers.contains(&i) {
                survivors.push(sel);
            }
        }
        let states: Vec<CursorState> = survivors
            .into_iter()
            .map(CursorState::from_selection)
            .collect();
        self.cursors.set_states(&self.model, &self.config, &states);
        self.model.set_cursor_after(&self.cursors.selections());
        Ok(changes)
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
        let before = self.cursors.selections();
        let changes = self.model.push_edits_with_ends(edits, coalesce, &before)?.0;
        match select_after {
            Some(sels) => self.set_selections(&sels),
            None => {
                let mapped: Vec<Selection> = before
                    .iter()
                    .map(|s| Selection {
                        anchor: map_through(s.anchor, &changes),
                        active: map_through(s.active, &changes),
                    })
                    .collect();
                self.set_selections(&mapped);
            }
        }
        self.model.set_cursor_after(&self.cursors.selections());
        Ok(changes)
    }

    /// Runs a cursor command on every cursor, as Monaco's core navigation commands do: an undo stop is
    /// pushed first, then the new states are set and normalized.
    pub fn run_cursor_command(&mut self, command: Command, select: bool) {
        self.model.push_stack_element();
        let states = run_command(&self.model, &self.config, &self.cursors, command, select);
        self.cursors.set_states(&self.model, &self.config, &states);
    }

    /// Moves every cursor. With `select`, the anchor stays put and the active end moves.
    pub fn move_cursor(&mut self, movement: Movement, select: bool) {
        self.run_cursor_command(movement, select);
    }

    /// `editor.action.selectAll`: one cursor covering the whole document.
    pub fn select_all(&mut self) {
        let states = run_command(
            &self.model,
            &self.config,
            &self.cursors,
            Command::SelectAll,
            false,
        );
        self.cursors.set_states(&self.model, &self.config, &states);
    }

    /// `cancelSelection`: collapses the primary cursor's selection, and keeps only the primary cursor.
    pub fn cancel_selection(&mut self) {
        self.run_cursor_command(Command::CancelSelection, false);
    }

    /// `removeSecondaryCursors`.
    pub fn remove_secondary_cursors(&mut self) {
        self.run_cursor_command(Command::RemoveSecondaryCursors, false);
    }

    /// `editor.action.insertCursorAbove`, using logical lines.
    pub fn add_cursor_above(&mut self) {
        self.run_cursor_command(Command::AddCursorAbove, false);
    }

    /// `editor.action.insertCursorBelow`, using logical lines.
    pub fn add_cursor_below(&mut self) {
        self.run_cursor_command(Command::AddCursorBelow, false);
    }

    pub fn undo(&mut self) -> Option<Vec<ContentChange>> {
        self.ensure_writable().ok()?;
        let HistoryResult {
            changes,
            selections,
        } = self.model.undo()?;
        self.set_selections(&selections);
        Some(changes)
    }

    pub fn redo(&mut self) -> Option<Vec<ContentChange>> {
        self.ensure_writable().ok()?;
        let HistoryResult {
            changes,
            selections,
        } = self.model.redo()?;
        self.set_selections(&selections);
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
}
