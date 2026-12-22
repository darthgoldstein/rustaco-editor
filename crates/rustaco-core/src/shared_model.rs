//! Several editors on one model. The host keeps the model, and lends it to an editor for each call (`swap_model`).
//!
//! An editor that shows a shared model keeps a decoration over the selection of each of its cursors, as Monaco's
//! `Cursor` does (`_selTrackedRange`). When the text changes by other means than the editor, its cursors follow those.

use crate::actions::Reason;
use crate::cursor::{CursorState, Cursors};
use crate::edit_ops::OpType;
use crate::editor::{Before, Editor};
use crate::model::{ContentEvent, TextModel};
use crate::position::{Range, Selection};
use crate::tracking::Stickiness;

/// The decoration of a cursor, with the selection and the version of the model that it was set for.
#[derive(Clone, Debug)]
pub(crate) struct TrackedCursor {
    id: u64,
    selection: Range,
    version: u64,
}

impl Editor {
    /// Sets the id that owns the decorations of the editor. Each of the editors on a model needs its own.
    pub fn set_owner_id(&mut self, id: u32) {
        self.owner_id = id;
    }

    /// Exchanges the model of the editor with another one. The cursors stay.
    pub fn swap_model(&mut self, model: &mut TextModel) {
        std::mem::swap(&mut self.model, model);
    }

    /// Gives each cursor its decoration, as `Cursor._updateTrackedRange` does each time a cursor is set.
    pub fn track_cursor_selections(&mut self) {
        if !self.is_attached() || self.model.is_disposed() {
            return;
        }
        let selections = self.cursors.selections();
        while self.tracked_cursors.len() > selections.len() {
            let cursor = self.tracked_cursors.pop().expect("there is one more");
            self.untrack(cursor);
        }
        let version = self.model.version_id();
        for (i, selection) in selections.iter().enumerate() {
            let range = selection.range();
            let old = self.tracked_cursors.get(i);
            if old.is_some_and(|c| c.selection == range && c.version == version) {
                continue;
            }
            let id = self.model.set_tracked_range(
                old.map(|c| c.id),
                Some(range),
                Stickiness::AlwaysGrowsWhenTypingAtEdges,
            );
            let cursor = TrackedCursor {
                id: id.expect("a range gives a decoration"),
                selection: range,
                version,
            };
            match self.tracked_cursors.get_mut(i) {
                Some(slot) => *slot = cursor,
                None => self.tracked_cursors.push(cursor),
            }
        }
    }

    fn untrack(&mut self, cursor: TrackedCursor) {
        self.model.set_tracked_range(
            Some(cursor.id),
            None,
            Stickiness::AlwaysGrowsWhenTypingAtEdges,
        );
    }

    /// Takes the decorations of the cursors out of the model, before the editor leaves it.
    pub(crate) fn untrack_cursor_selections(&mut self) {
        for cursor in std::mem::take(&mut self.tracked_cursors) {
            self.untrack(cursor);
        }
    }

    /// `CursorsController.onModelContentChanged` for a change that the editor did not make. `focused` says whether the
    /// editor has the focus: an undo or a redo only gives its cursors to such an editor.
    pub fn model_content_changed(&mut self, event: &ContentEvent, focused: bool) {
        self.prev_op = OpType::Other;
        self.contrib.content_changed();
        if event.is_flush {
            // The decorations went with the old text.
            self.tracked_cursors.clear();
            self.cursors = Cursors::default();
            self.auto_closed.clear();
            self.selection_changed(Reason::Other);
            return;
        }
        let given = event.resulting_selection.as_ref();
        let selections = match given.filter(|s| focused && !s.is_empty()) {
            Some(selections) => selections.clone(),
            None => self.tracked_selections(),
        };
        let states: Vec<CursorState> = selections
            .into_iter()
            .map(CursorState::from_selection)
            .collect();
        let before = Before {
            states: self.cursors.states().to_vec(),
            // Any version but the current one: the text has changed.
            version: 0,
        };
        self.column_select = None;
        self.cursors.set_states(&self.model, &self.config, &states);
        self.validate_auto_closed();
        self.cursors_changed(before, Reason::Other);
    }

    /// `readSelectionFromMarkers`. A caret never turns into a selection: it goes to the end of its range.
    fn tracked_selections(&self) -> Vec<Selection> {
        let current = self.cursors.selections();
        current
            .iter()
            .enumerate()
            .map(|(i, old)| {
                let cursor = self.tracked_cursors.get(i);
                match cursor.and_then(|c| self.model.decoration_range(c.id)) {
                    None => *old,
                    Some(range) if old.is_empty() => Selection::caret(range.end),
                    Some(range) => {
                        Selection::directed(range.start, range.end, old.anchor <= old.active)
                    }
                }
            })
            .collect()
    }

    /// The language of the shared model has changed.
    pub fn model_language_changed(&mut self) {
        self.sync_model_options();
        self.paste_listener_changed();
    }
}

/// `SingleModelEditStackElement.heapSize`: what an entry counts for beside its serialized data.
const ENTRY_BYTES: usize = 168;
/// The bytes of a serialized text change beside its texts.
const CHANGE_BYTES: usize = 16;
const SELECTION_BYTES: usize = 16;

/// `ModelService.MAX_MEMORY_FOR_CLOSED_FILES_UNDO_STACK`.
pub const MAX_CLOSED_HISTORY_BYTES: usize = 20 * 1024 * 1024;

/// `DefaultModelSHA1Computer.MAX_MODEL_SIZE`: the history of a longer model goes with it.
pub const MAX_CLOSED_MODEL_LENGTH: usize = 10 * 1024 * 1024;

impl TextModel {
    /// The size that Monaco gives the undo entries when it decides how many closed models can keep theirs, or `None`
    /// without entries.
    pub fn history_bytes(&self) -> Option<usize> {
        let entries = self.undo_stack.iter().chain(&self.redo_stack);
        let bytes = entries.map(|entry| {
            let selections = |s: &Option<Vec<Selection>>| {
                4 + SELECTION_BYTES * s.as_ref().map_or(0, |s| s.len())
            };
            let changes: usize = entry
                .changes
                .iter()
                .map(|c| CHANGE_BYTES + 2 * (c.old_text.len() + c.new_text.len()))
                .sum();
            // Two version ids, two line endings, and the number of changes.
            let fixed = 4 + 4 + 1 + 1 + 4;
            fixed
                + selections(&entry.cursor_before)
                + selections(&entry.cursor_after)
                + changes
                + ENTRY_BYTES
        });
        bytes.reduce(|a, b| a + b)
    }

    /// Takes over the undo history and the version ids of a closed model with the same URI, when the text is still the
    /// same. Returns whether it is.
    pub fn restore_history(&mut self, closed: &mut TextModel) -> bool {
        // Monaco compares hashes of the text as it is stored, with its line endings.
        if self.value_units() != closed.value_units() {
            return false;
        }
        self.undo_stack = std::mem::take(&mut closed.undo_stack);
        self.redo_stack = std::mem::take(&mut closed.redo_stack);
        self.overwrite_version_ids(closed.version_id(), closed.alternative_version_id());
        true
    }

    /// Forgets what could be undone or redone.
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}
