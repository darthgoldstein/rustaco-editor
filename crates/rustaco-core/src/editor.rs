//! Editor state: a text model plus its cursors, with the commands a code editor issues (typing,
//! deleting, cursor movement, undo/redo).

use crate::actions::{Contributions, Reason};
use crate::auto_indent::Doc;
use crate::clipboard::{self, CopyData};
use crate::column_select::{self, ColumnMove, ColumnSelectData, ColumnSelection};
use crate::cursor::{
    run_command, AutoClose, AutoCloseEdit, AutoSurround, CursorConfig, CursorState, Cursors,
};
use crate::cursor_move::{self, CursorMoveArgs};
use crate::decorations::{DecorationOptions, NewDecoration};
use crate::edit_ops::{self, After, CommandPlan};
use crate::grapheme::next_grapheme_length;
use crate::indent;
use crate::model::{units, ContentChange, Edit, EditError, Eol, HistoryResult, TextModel};
use crate::model_options::{ModelDefaults, ModelSettings};
use crate::monarch::bundled_registry;
use crate::paste;
use crate::position::{Position, Range, Selection};
use crate::shared_model::TrackedCursor;
use crate::tracking::{Stickiness, TrackedRange};
use crate::typing::{self, Composition, TypeOperation};
use crate::word::WordSegmenter;

pub use crate::cursor::Command;

/// Cursor movement commands. Same as `cursor::Command`, which covers every command ported so far.
pub type Movement = Command;

/// `AutoClosedAction`: the closing texts that one operation inserted, and the ranges from their opening texts to
/// their ends, as decorations that follow the edits.
#[derive(Debug, Clone)]
pub(crate) struct AutoClosed {
    characters: Vec<u64>,
    enclosing: Vec<u64>,
}

/// What `CommandExecutor.executeCommands` gave: the changes, and each auto-closed text with its enclosing range.
struct Executed {
    changes: Vec<ContentChange>,
    auto_closed: Vec<(Range, Range)>,
}

#[derive(Debug, Clone)]
pub struct Editor {
    pub(crate) model: TextModel,
    /// Never empty. Index 0 is the primary cursor.
    pub(crate) cursors: Cursors,
    pub(crate) config: CursorConfig,
    /// Whether this editor shows the model (Monaco's `setModel`).
    pub(crate) attached: bool,
    /// The URI the model was attached with, while attached.
    attached_uri: Option<String>,
    /// `onDidChangeModel` events since the last call, as (old URI, new URI).
    model_changes: Vec<(Option<String>, Option<String>)>,
    read_only: bool,
    /// Monaco's `_prevEditOperationType`: the kind of the last cursor operation, which decides undo stops.
    pub(crate) prev_op: edit_ops::OpType,
    /// Monaco's `_columnSelectData`: the rectangle the last column selection covers. Any change of the cursors
    /// clears it, but a whole-document replacement does not.
    pub(crate) column_select: Option<ColumnSelectData>,
    /// Monaco's `_autoClosedActions`: the closing characters that typing may skip and deleting may take along.
    pub(crate) auto_closed: Vec<AutoClosed>,
    /// The decorations over the selections of the cursors, in an editor that shares its model.
    pub(crate) tracked_cursors: Vec<TrackedCursor>,
    /// Monaco's editor id, which owns the decorations of the editor.
    pub(crate) owner_id: u32,
    /// Set while an input method composes text.
    composition: Option<Composition>,
    /// The state of Monaco's editor contributions.
    pub(crate) contrib: Contributions,
    /// What the model takes its options from.
    pub(crate) defaults: ModelDefaults,
}

/// The cursors and the version of the model before a cursor operation, as Monaco's `CursorModelState` keeps them.
pub(crate) struct Before {
    pub(crate) states: Vec<CursorState>,
    pub(crate) version: u64,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        Self::new_units(&units(text))
    }

    /// `new` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn new_units(text: &[u16]) -> Self {
        Self::with_settings(text, ModelSettings::default())
    }

    /// An editor with a plain text model, whose options come from the settings.
    pub fn with_settings(text: &[u16], settings: ModelSettings) -> Self {
        let mut defaults = ModelDefaults::new(settings);
        let options = defaults.creation_options("plaintext", "");
        let mut editor = Self {
            model: TextModel::with_creation_options(text, options),
            defaults,
            cursors: Cursors::default(),
            config: CursorConfig::default(),
            read_only: false,
            prev_op: edit_ops::OpType::Other,
            column_select: None,
            auto_closed: Vec::new(),
            tracked_cursors: Vec::new(),
            owner_id: 1,
            composition: None,
            contrib: Contributions::default(),
            attached: false,
            attached_uri: None,
            model_changes: Vec::new(),
        };
        editor.sync_model_options();
        editor
    }

    /// Monaco's `setModel(model)` for this editor: attaches the model unless it is already attached.
    pub fn attach_model(&mut self, uri: &str) {
        if !self.attached {
            self.attached = true;
            self.attached_uri = Some(uri.to_string());
            self.model_changes.push((None, Some(uri.to_string())));
            // Monaco builds a new view model, with a new cursor controller, each time a model is set.
            self.cursors = Cursors::default();
            self.prev_op = edit_ops::OpType::Other;
            self.column_select = None;
            self.dispose_auto_closed();
            self.contrib.model_changed();
            self.paste_listener_changed();
            self.model.on_before_attached();
        }
    }

    /// Monaco's `setModel(null)`: detaches the model unless it is already detached.
    pub fn detach_model(&mut self) {
        if self.attached {
            self.attached = false;
            self.model.on_before_detached();
            self.untrack_cursor_selections();
            self.dispose_auto_closed();
            self.contrib.model_changed();
            self.paste_listener_changed();
            self.model_changes.push((self.attached_uri.take(), None));
        }
    }

    /// Whether the editor shows the model.
    pub fn is_attached(&self) -> bool {
        self.attached
    }

    /// The `onDidChangeModel` events since the last call, as (old URI, new URI).
    pub fn take_model_changes(&mut self) -> Vec<(Option<String>, Option<String>)> {
        std::mem::take(&mut self.model_changes)
    }

    /// Monaco's `editor.dispose()` followed by `model.dispose()`: the model fires `WillDispose`.
    pub fn dispose_model(&mut self) {
        self.model.dispose();
    }

    /// Monaco's cursor configuration reads `tabSize`, `indentSize` and `insertSpaces` from the model's options.
    /// This copies them, so editing follows the model after its options change.
    pub fn sync_model_options(&mut self) {
        let o = self.model.options();
        self.config.tab_size = o.tab_size as usize;
        self.config.indent_size = o.indent_size as usize;
        self.config.insert_spaces = o.insert_spaces;
    }

    /// Monaco's `model.updateOptions`, followed by the cursor configuration update the editor makes.
    pub fn update_model_options(&mut self, update: crate::model_options::UpdateOptions) {
        self.model.update_options(update);
        self.sync_model_options();
    }

    /// The options of an editor have changed the settings of the model. `changed` names the settings that have a new
    /// value.
    pub fn configure_model(&mut self, settings: ModelSettings, changed: &[String]) {
        let model = std::iter::once(("", &mut self.model));
        self.defaults.configure(settings, changed, model);
        self.sync_model_options();
    }

    /// Monaco's `model.detectIndentation`, followed by the cursor configuration update.
    pub fn detect_model_indentation(&mut self, default_insert_spaces: bool, default_tab_size: i64) {
        self.model
            .detect_indentation(default_insert_spaces, default_tab_size);
        self.sync_model_options();
    }

    pub fn model_mut(&mut self) -> &mut TextModel {
        &mut self.model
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
        self.prev_op = edit_ops::OpType::Other;
        // The model drops every decoration, and with them the auto-closed characters.
        self.auto_closed.clear();
        let change = self.model.set_value_units(text);
        self.contrib.content_changed();
        // The cursor event of a new document has no old selections.
        self.selection_changed(Reason::Other);
        change
    }

    /// Sets selections, validating each one against the document.
    /// An empty list leaves a single caret at the start of the document.
    pub fn set_selections(&mut self, selections: &[Selection]) {
        if selections.is_empty() {
            self.set_cursor_states(&[CursorState::caret(Position::new(1, 1))], Reason::Other);
            return;
        }
        let states: Vec<CursorState> = selections
            .iter()
            .map(|s| CursorState::from_selection(*s))
            .collect();
        self.set_cursor_states(&states, Reason::Other);
    }

    fn before(&self) -> Before {
        Before {
            states: self.cursors.states().to_vec(),
            version: self.model.version_id(),
        }
    }

    /// The end of Monaco's `_executeEdit`: the auto-closed characters are looked at, and the content and cursor
    /// events go out.
    fn finish_edit(&mut self, before: Before) {
        self.validate_auto_closed();
        if before.version != self.model.version_id() {
            self.contrib.content_changed();
        }
        self.cursors_changed(before, Reason::Other);
    }

    /// Monaco's `_emitStateChangedIfNecessary`, with what the contributions do on its `CursorStateChangedEvent`.
    pub(crate) fn cursors_changed(&mut self, before: Before, reason: Reason) {
        let states = self.cursors.states();
        let same_states = before.states.len() == states.len()
            && before
                .states
                .iter()
                .zip(states)
                .all(|(a, b)| a.same_model_state(b));
        if same_states {
            return;
        }
        let old: Vec<Selection> = before.states.iter().map(CursorState::selection).collect();
        let same_version = before.version == self.model.version_id();
        if same_version && old == self.cursors.selections() {
            return;
        }
        if same_version {
            self.contrib.push_cursor_undo(old);
        }
        self.selection_changed(reason);
    }

    /// Types `text` at each cursor, as Monaco's `type` does for a non-keyboard source: the whole text is one
    /// `ReplaceCommand` on each selection, and it also deletes the selection when the text is empty.
    pub fn type_text(&mut self, text: &str) -> Result<Vec<ContentChange>, EditError> {
        self.type_units(&units(text))
    }

    /// `type_text` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn type_units(&mut self, text: &[u16]) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        // Monaco's `typeWithoutInterceptors`: one operation, typed as a whole.
        let operation =
            typing::type_without_interceptors(self.prev_op, &self.cursors.selections(), text);
        self.run_operation(operation)
    }

    /// Types `text` as a keyboard `type` does: one grapheme cluster at a time. Each one goes through Monaco's
    /// typing interceptors (`typing.rs`), so it may indent, close a bracket, surround a selection or skip a
    /// closing character.
    pub fn type_keyboard(&mut self, text: &str) -> Result<Vec<ContentChange>, EditError> {
        self.type_keyboard_units(&units(text))
    }

    /// `type_keyboard` for UTF-16 code units.
    pub fn type_keyboard_units(&mut self, text: &[u16]) -> Result<Vec<ContentChange>, EditError> {
        self.contributions_ready();
        self.ensure_writable()?;
        let mut changes = Vec::new();
        let before = self.before();
        let result = self.type_clusters(text, &mut changes);
        self.finish_edit(before);
        result.map(|()| changes)
    }

    fn type_clusters(
        &mut self,
        text: &[u16],
        changes: &mut Vec<ContentChange>,
    ) -> Result<(), EditError> {
        let registry = bundled_registry();
        let config = self.config.clone();
        // Monaco tokenizes in the background and does not catch up between the characters of one call, so with
        // several characters the tokens are made now. For a small document that is the whole document, as the
        // unmatched-bracket question the interceptors ask needs accurate tokens throughout. For a large one it
        // is only up to the lines the typing reaches, and only when the background tokenization is already
        // near them: forcing the rest of a large file on a keystroke is the cost this avoids, and that question
        // is then answered as Monaco answers it before its background tokenization gets there. A model whose
        // tokens are taken as complete still finishes them where a bracket query needs them.
        self.model.assume_background_complete();
        let first = next_grapheme_length(text, 0);
        if first < text.len() {
            let cursor_line = self
                .cursors
                .selections()
                .iter()
                .map(|s| s.range().end.line)
                .max()
                .unwrap_or(1);
            let typed_lines = text
                .iter()
                .filter(|&&unit| unit == u16::from(b'\n') || unit == u16::from(b'\r'))
                .count();
            let small = self.model.length() <= 16_384;
            let up_to = if small {
                self.model.line_count()
            } else {
                (cursor_line + typed_lines).min(self.model.line_count())
            };
            let gap = self
                .model
                .first_invalid_line()
                .map_or(0, |first| up_to.saturating_sub(first) + 1);
            if small || gap <= 1000 {
                self.model
                    .force_tokenization(&registry, up_to)
                    .map_err(|e| EditError::Language(e.to_string()))?;
            }
        }
        let mut offset = 0;
        while offset < text.len() {
            let len = next_grapheme_length(text, offset);
            let selections = self.cursors.selections();
            let auto_closed = self.auto_closed_characters();
            let operation = typing::type_with_interceptors(
                &mut Doc::new(&mut self.model, &registry),
                &config,
                self.prev_op,
                &selections,
                &auto_closed,
                self.composition.is_some(),
                &text[offset..offset + len],
            )
            .map_err(EditError::Language)?;
            self.execute_operation(operation, changes)?;
            offset += len;
        }
        Ok(())
    }

    /// Monaco's `compositionStart`: an input method starts to compose text.
    pub fn start_composition(&mut self) {
        self.contributions_ready();
        if !self.read_only {
            let selections = self.cursors.selections();
            self.composition = Some(Composition::start(&self.model, &selections));
        }
    }

    /// Monaco's `compositionType`: `text` replaces the `previous` characters before each caret and the `next` ones
    /// after it, and the caret goes to the end of the text, moved by `delta` columns.
    pub fn composition_type(
        &mut self,
        text: &[u16],
        previous: usize,
        next: usize,
        delta: i64,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        if text.is_empty() && previous == 0 && next == 0 {
            if delta != 0 {
                let moved: Vec<Selection> = self
                    .cursors
                    .selections()
                    .iter()
                    .map(|s| {
                        let column = (s.active.column as i64 + delta).max(1) as usize;
                        Selection::caret(Position::new(s.active.line, column))
                    })
                    .collect();
                self.set_selections(&moved);
            }
            return Ok(Vec::new());
        }
        let selections = self.cursors.selections();
        let counts = (previous, next);
        let operation =
            typing::composition_type(self.prev_op, &self.model, &selections, text, counts, delta);
        self.run_operation(operation)
    }

    /// Monaco's `compositionEnd`. After a `keyboard` composition of one character, that character may close a pair,
    /// surround what was selected, or skip a closing character.
    pub fn end_composition(&mut self, keyboard: bool) -> Result<Vec<ContentChange>, EditError> {
        self.contributions_ready();
        self.ensure_writable()?;
        let Some(composition) = self.composition.take().filter(|_| keyboard) else {
            return self.run_operation(None);
        };
        let auto_closed = self.auto_closed_characters();
        let operation = self.with_doc(|doc, cfg, selections| {
            typing::composition_end(doc, cfg, &composition, selections, &auto_closed)
        })?;
        self.run_operation(operation)
    }

    /// Monaco's `_executeEdit` around one operation, or none.
    fn run_operation(
        &mut self,
        operation: impl Into<Option<TypeOperation>>,
    ) -> Result<Vec<ContentChange>, EditError> {
        let mut changes = Vec::new();
        let before = self.before();
        let result = match operation.into() {
            Some(operation) => self.execute_operation(operation, &mut changes),
            None => Ok(()),
        };
        self.finish_edit(before);
        result.map(|()| changes)
    }

    /// Deletes the selected text, or the character before each caret, as Monaco's `deleteLeft` does.
    pub fn delete_left(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let registry = bundled_registry();
        let selections = self.cursors.selections();
        let auto_closed = self.auto_closed_characters();
        let doc = Doc::new(&mut self.model, &registry);
        if typing::is_auto_closing_pair_delete(&doc, &self.config, &selections, &auto_closed)
            .map_err(EditError::Language)?
        {
            let commands = typing::auto_closing_pair_delete(&selections);
            return self.execute_with_undo_stop(commands, edit_ops::OpType::DeletingLeft, true);
        }
        let commands = edit_ops::delete_left_commands(&self.model, &self.config, &selections);
        let push_before = self.prev_op != edit_ops::OpType::DeletingLeft || spans_lines(&commands);
        self.execute_with_undo_stop(commands, edit_ops::OpType::DeletingLeft, push_before)
    }

    /// Deletes the selected text, or the character after each caret, as Monaco's `deleteRight` does.
    pub fn delete_right(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let commands =
            edit_ops::delete_right_commands(&self.model, &self.config, &self.cursors.selections());
        let push_before = self.prev_op != edit_ops::OpType::DeletingRight || spans_lines(&commands);
        self.execute_with_undo_stop(commands, edit_ops::OpType::DeletingRight, push_before)
    }

    /// Runs one deleting operation: an undo stop goes first when `push_before`, and `op` is recorded for the next
    /// keystroke.
    fn execute_with_undo_stop(
        &mut self,
        commands: Vec<Option<Edit>>,
        op: edit_ops::OpType,
        push_before: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let operation = TypeOperation {
            plans: commands
                .into_iter()
                .map(|c| c.map(CommandPlan::replace))
                .collect(),
            op,
            push_before,
            push_after: false,
            follow_up: None,
        };
        self.run_operation(operation)
    }

    /// Monaco's `_executeEditOperation`. The kind of the operation is recorded only when its commands ran.
    fn execute_operation(
        &mut self,
        operation: TypeOperation,
        changes: &mut Vec<ContentChange>,
    ) -> Result<(), EditError> {
        if operation.push_before {
            self.model.push_stack_element();
        }
        let executed = self.run_commands(operation.plans, true)?;
        let ran = executed.is_some();
        if let Some(executed) = executed {
            changes.extend(executed.changes);
            self.push_auto_closed(&executed.auto_closed);
            self.prev_op = operation.op;
        }
        if operation.push_after {
            self.model.push_stack_element();
        }
        if let Some(follow_up) = operation.follow_up.filter(|_| ran) {
            let next = follow_up.operation(&self.model, &self.cursors.selections());
            if let Some(next) = next {
                self.execute_operation(next, changes)?;
            }
        }
        Ok(())
    }

    /// Monaco's `_pushAutoClosedAction`.
    fn push_auto_closed(&mut self, ranges: &[(Range, Range)]) {
        if ranges.is_empty() {
            return;
        }
        let options = |description: &str, class: Option<&str>| DecorationOptions {
            description: Some(description.to_string()),
            inline_class_name: class.map(str::to_string),
            stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
            ..DecorationOptions::default()
        };
        let mut add = |ranges: Vec<Range>, options: DecorationOptions| {
            let new: Vec<NewDecoration> = ranges
                .into_iter()
                .map(|range| NewDecoration {
                    range,
                    options: options.clone(),
                })
                .collect();
            self.model.delta_decorations(0, &[], &new)
        };
        let characters = add(
            ranges.iter().map(|r| r.0).collect(),
            options("auto-closed-character", Some("auto-closed-character")),
        );
        let enclosing = add(
            ranges.iter().map(|r| r.1).collect(),
            options("auto-closed-enclosing", None),
        );
        self.auto_closed.push(AutoClosed {
            characters,
            enclosing,
        });
    }

    /// Monaco's `getAutoClosedCharacters`.
    pub(crate) fn auto_closed_characters(&self) -> Vec<Range> {
        self.auto_closed
            .iter()
            .flat_map(|a| &a.characters)
            .filter_map(|id| self.model.decoration_range(*id))
            .collect()
    }

    /// Monaco's `_validateAutoClosedActions`: an action goes when a cursor leaves its enclosing range, or that range
    /// spans lines.
    pub(crate) fn validate_auto_closed(&mut self) {
        if self.auto_closed.is_empty() {
            return;
        }
        let mut selections: Vec<Range> = self
            .cursors
            .selections()
            .iter()
            .map(|s| s.range())
            .collect();
        selections.sort_by_key(|r| (r.start, r.end));
        let model = &self.model;
        let is_valid = |action: &AutoClosed| {
            let mut enclosing: Vec<Range> = action
                .enclosing
                .iter()
                .filter_map(|id| model.decoration_range(*id))
                .collect();
            enclosing.sort_by_key(|r| (r.start, r.end));
            enclosing.iter().all(|r| r.start.line == r.end.line)
                && selections.len() <= enclosing.len()
                && selections
                    .iter()
                    .zip(&enclosing)
                    .all(|(s, e)| e.start < s.start && s.end < e.end)
        };
        let (valid, invalid) = std::mem::take(&mut self.auto_closed)
            .into_iter()
            .partition(is_valid);
        self.auto_closed = valid;
        self.remove_auto_closed(invalid);
    }

    fn remove_auto_closed(&mut self, actions: Vec<AutoClosed>) {
        for action in actions {
            self.model.begin_decoration_changes();
            self.model.delta_decorations(0, &action.characters, &[]);
            self.model.delta_decorations(0, &action.enclosing, &[]);
            self.model.end_decoration_changes();
        }
    }

    fn dispose_auto_closed(&mut self) {
        let actions = std::mem::take(&mut self.auto_closed);
        self.remove_auto_closed(actions);
    }

    /// Sets the cursors. Any change of the cursors ends the column selection, as Monaco's `setStates` does.
    pub(crate) fn set_cursor_states(&mut self, states: &[CursorState], reason: Reason) {
        let before = self.before();
        self.column_select = None;
        self.cursors.set_states(&self.model, &self.config, states);
        self.validate_auto_closed();
        self.cursors_changed(before, reason);
    }

    /// Monaco's `ColumnSelectCommand`: a keyboard column move, which pushes an undo stop first.
    pub fn column_select_move(&mut self, kind: ColumnMove) {
        self.model.push_stack_element();
        let previous = self.current_column_data();
        let result = column_select::column_move(
            &self.model,
            &self.config,
            previous,
            kind,
            self.config.page_size,
        );
        self.apply_column_selection(result);
    }

    /// Monaco's mouse `ColumnSelect` command: the rectangle from the mouse's line and visual column, continued
    /// from the previous anchor when `do_column_select` is set.
    pub fn column_select_mouse(&mut self, line: usize, mouse_column: i64, do_column_select: bool) {
        self.model.push_stack_element();
        let previous = self.current_column_data();
        let result = column_select::mouse_column_select(
            &self.model,
            &self.config,
            previous,
            line,
            mouse_column,
            do_column_select,
        );
        self.apply_column_selection(result);
    }

    /// Monaco's `getCursorColumnSelectData`: the remembered rectangle, or one from the primary cursor.
    fn current_column_data(&self) -> ColumnSelectData {
        self.column_select.unwrap_or_else(|| {
            column_select::data_from_primary(
                &self.model,
                &self.config,
                self.cursors.primary().view_state().selection(),
            )
        })
    }

    fn apply_column_selection(&mut self, result: ColumnSelection) {
        let states: Vec<CursorState> = result
            .selections
            .iter()
            .map(|s| CursorState::from_selection(*s))
            .collect();
        self.set_cursor_states(&states, Reason::Explicit);
        self.column_select = Some(result.data);
    }

    /// Sets the layout that the page size comes from: the editor's height and line height.
    pub fn set_layout(&mut self, height: f64, line_height: f64) {
        self.config.set_layout(height, line_height);
    }

    /// Monaco's `stickyTabStops` option.
    pub fn set_sticky_tab_stops(&mut self, value: bool) {
        self.config.sticky_tab_stops = value;
    }

    /// Monaco's `TextModel.setEOL`. Returns the change, or `None` when the line ending is unchanged.
    pub fn set_eol(&mut self, eol: Eol) -> Option<ContentChange> {
        let change = self.model.set_eol(eol)?;
        self.prev_op = edit_ops::OpType::Other;
        self.contrib.content_changed();
        Some(change)
    }

    /// Monaco's `wordSeparators` option.
    pub fn set_word_separators(&mut self, value: &str) {
        self.config.word_separators = value.to_string();
    }

    /// Monaco's `wordSegmenterLocales` option: the host's `Intl.Segmenter` for the locales, or `None` without locales.
    pub fn set_word_segmenter(&mut self, segmenter: Option<WordSegmenter>) {
        self.config.word_segmenter = segmenter;
    }

    /// Monaco's `emptySelectionClipboard` option.
    pub fn set_empty_selection_clipboard(&mut self, value: bool) {
        self.config.empty_selection_clipboard = value;
    }

    /// Monaco's `multiCursorPaste` option: true for `spread`, false for `full`.
    pub fn set_multi_cursor_paste_spread(&mut self, value: bool) {
        self.config.multi_cursor_paste_spread = value;
    }

    /// Monaco's `trimWhitespaceOnDelete` option.
    pub fn set_trim_whitespace_on_delete(&mut self, value: bool) {
        self.config.trim_whitespace_on_delete = value;
    }

    /// Monaco's `autoIndent` option, as `EditorAutoIndentStrategy`: 0 none, 1 keep, 2 brackets, 3 advanced, 4 full.
    pub fn set_auto_indent(&mut self, level: u8) {
        self.config.auto_indent = level;
    }

    /// Monaco's `setModelLanguage` on the editor's model. Returns the previous language when it changed.
    pub fn set_language(&mut self, language_id: &str) -> Option<String> {
        let previous = self.model_mut().set_language_id(language_id);
        if let Some(old) = &previous {
            self.defaults.language_changed(&mut self.model, "", old);
            self.sync_model_options();
            self.paste_listener_changed();
        }
        previous
    }

    /// Monaco's `autoClosingBrackets` option.
    pub fn set_auto_closing_brackets(&mut self, value: AutoClose) {
        self.config.auto_closing_brackets = value;
    }

    /// Monaco's `autoClosingComments` option.
    pub fn set_auto_closing_comments(&mut self, value: AutoClose) {
        self.config.auto_closing_comments = value;
    }

    /// Monaco's `autoClosingQuotes` option.
    pub fn set_auto_closing_quotes(&mut self, value: AutoClose) {
        self.config.auto_closing_quotes = value;
    }

    /// Monaco's `autoClosingDelete` option.
    pub fn set_auto_closing_delete(&mut self, value: AutoCloseEdit) {
        self.config.auto_closing_delete = value;
    }

    /// Monaco's `autoClosingOvertype` option.
    pub fn set_auto_closing_overtype(&mut self, value: AutoCloseEdit) {
        self.config.auto_closing_overtype = value;
    }

    /// Monaco's `autoSurround` option.
    pub fn set_auto_surround(&mut self, value: AutoSurround) {
        self.config.auto_surround = value;
    }

    /// Monaco's `useTabStops` option.
    pub fn set_use_tab_stops(&mut self, value: bool) {
        self.config.use_tab_stops = value;
    }

    /// Runs commands outside of a typing operation, and answers their changes. This is Monaco's
    /// `executeCommands`, whose operation type is `Other`.
    pub(crate) fn execute_commands(
        &mut self,
        plans: Vec<Option<CommandPlan>>,
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let before = self.before();
        let executed = self.run_commands(plans, coalesce);
        if matches!(executed, Ok(Some(_))) {
            self.prev_op = edit_ops::OpType::Other;
        }
        self.finish_edit(before);
        Ok(executed?.map_or(Vec::new(), |e| e.changes))
    }

    /// Monaco's `CommandExecutor`. The operations of every command form one batch, and each command's cursor is
    /// its major identifier. Overlapping commands are resolved by the loser rule. A command then places its
    /// cursor at the end of its first inserted text, or where its selection, tracked through the batch, ends up.
    /// `None` when Monaco answers null: there is nothing to do, or the first cursor loses.
    fn run_commands(
        &mut self,
        plans: Vec<Option<CommandPlan>>,
        coalesce: bool,
    ) -> Result<Option<Executed>, EditError> {
        self.ensure_writable()?;
        let before = self.cursors.selections();
        // A batch with a tracked operation is not reduced, as `PieceTreeTextBuffer.applyEdits` checks `_isTracked`.
        let may_reduce = !plans.iter().flatten().any(|p| p.tracked_ops);
        let raw: Vec<(usize, Edit)> = plans
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|p| (i, p)))
            .flat_map(|(i, p)| {
                p.edits
                    .iter()
                    // Monaco skips an operation that is empty on both sides.
                    .filter(move |e| p.keep_empty || !(e.range.is_empty() && e.text.is_empty()))
                    .map(move |e| (i, e.clone()))
            })
            .collect();
        if raw.is_empty() {
            return Ok(None);
        }
        let keyed: Vec<(usize, Range)> = raw.iter().map(|(i, e)| (*i, e.range)).collect();
        let losers = edit_ops::loser_cursors(&keyed);
        // Monaco ignores every command when the first cursor would lose.
        if losers.contains(&0) {
            return Ok(None);
        }
        let kept: Vec<(usize, Edit)> = raw
            .into_iter()
            .filter(|(i, _)| !losers.contains(i))
            .collect();
        if kept.is_empty() {
            return Ok(None);
        }
        // `trackSelection` runs before the batch is applied, on the document as it is now.
        let mut tracked: Vec<Option<TrackedRange>> = vec![None; plans.len()];
        for (i, plan) in plans.iter().enumerate() {
            if let Some((selection, stickiness)) = plan.as_ref().and_then(|p| p.after.tracked()) {
                let range = selection.range();
                tracked[i] = Some(TrackedRange::new(
                    self.model.offset_at(range.start),
                    self.model.offset_at(range.end),
                    stickiness,
                ));
            }
        }
        let edits: Vec<Edit> = kept
            .iter()
            .map(|(cursor, e)| {
                let mut edit = e.clone();
                edit.force_move_markers |= plans[*cursor].as_ref().is_some_and(|p| p.force_move);
                edit
            })
            .collect();
        let (changes, inverse) = self
            .model
            .push_edits_with_ends(&edits, coalesce, &before, may_reduce)?;
        // Each applied change moves the tracked selections, in the order the buffer applied them.
        for (change, &force) in changes.iter().zip(self.model.applied_forces()) {
            for t in tracked.iter_mut().flatten() {
                t.accept_replace(
                    change.range_offset,
                    change.range_length,
                    change.text.len(),
                    force,
                );
            }
        }

        // The range of each inserted text, per command and in the order of its operations (`inverseEditOperations`).
        let mut inserted: Vec<Vec<Range>> = vec![Vec::new(); before.len()];
        for ((cursor, _), range) in kept.iter().zip(&inverse) {
            inserted[*cursor].extend(range);
        }
        let mut after = before.clone();
        let mut auto_closed = Vec::new();
        for (cursor, plan) in plans.iter().enumerate() {
            let (Some(plan), Some(&first), Some(&last)) =
                (plan, inserted[cursor].first(), inserted[cursor].last())
            else {
                continue;
            };
            let first_range = first;
            let (first, last) = (first.end, last.end);
            if let Some((open, close)) = plan.auto_closes {
                let from = |length: usize| Position::new(last.line, last.column - length);
                auto_closed.push((
                    Range::new(from(close), last),
                    Range::new(from(open + close), last),
                ));
            }
            after[cursor] = match plan.after {
                After::LastEdit => Selection::caret(first),
                After::LastOpEnd => Selection::caret(last),
                After::Offset {
                    line_delta,
                    column_delta,
                } => {
                    let line = (first.line as i64 + line_delta).max(1) as usize;
                    let column = (first.column as i64 + column_delta).max(1) as usize;
                    Selection::caret(self.model.validate_position(Position { line, column }))
                }
                After::Surround { close_len } => Selection {
                    anchor: first,
                    active: Position::new(last.line, last.column - close_len),
                },
                After::Tracked {
                    selection,
                    stays_put,
                    ..
                } => {
                    let t = tracked[cursor].expect("a tracked command has a tracked range");
                    let ltr = selection.anchor <= selection.active;
                    tracked_selection(&self.model, t, ltr, selection, stays_put)
                }
                After::SelectInsertedBefore { close_len } => Selection {
                    anchor: first_range.start,
                    active: Position::new(first.line, first.column - close_len),
                },
                After::SelectInserted => Selection {
                    anchor: first_range.start,
                    active: first_range.end,
                },
                After::InsertedStart => Selection::caret(first_range.start),
                After::Fixed(selection) => selection,
                After::Copied {
                    selection,
                    start_delta,
                    end_delta,
                    ltr,
                    ..
                } => {
                    let t = tracked[cursor].expect("a tracked command has a tracked range");
                    if start_delta == 0 && end_delta == 0 {
                        let ltr = selection.anchor <= selection.active;
                        tracked_selection(&self.model, t, ltr, selection, false)
                    } else {
                        let moved = |p: Position, delta: usize| match delta {
                            0 => p,
                            d => Position::new(p.line + d, 1),
                        };
                        Selection::directed(
                            moved(self.model.position_at(t.start), start_delta),
                            moved(self.model.position_at(t.end), end_delta),
                            ltr,
                        )
                    }
                }
                After::Moved {
                    selection,
                    end_down,
                    shrink,
                    ..
                } => {
                    let t = tracked[cursor].expect("a tracked command has a tracked range");
                    let ltr = selection.anchor <= selection.active;
                    let mut result = tracked_selection(&self.model, t, ltr, selection, false);
                    if end_down {
                        let line = result.range().end.line + 1;
                        result = result.with_end(Position::new(line, 1));
                    }
                    let range = result.range();
                    if shrink && range.start.line < range.end.line {
                        result = result.with_end(Position::new(range.end.line, 2));
                    }
                    result
                }
            };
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
        // `_interpretCommandResult`: the auto-closed characters are not looked at before the whole edit is done.
        self.column_select = None;
        self.cursors.set_states(&self.model, &self.config, &states);
        self.model.set_cursor_after(&self.cursors.selections());
        Ok(Some(Executed {
            changes,
            auto_closed,
        }))
    }

    /// Monaco's Tab command (`CoreEditingCommands.Tab`): a caret gets its indentation, and a selection is
    /// replaced or indented. Undo stops are pushed before and after, so the command is its own undo step.
    pub fn tab(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let plans = self.indent_plans(indent::tab_plans)?;
        self.execute_between_undo_stops(plans)
    }

    /// Monaco's Outdent command (`CoreEditingCommands.Outdent`), with the same undo stops as `tab`.
    pub fn outdent(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let plans = self.indent_plans(indent::outdent_plans)?;
        self.execute_between_undo_stops(plans)
    }

    pub(crate) fn indent_plans(
        &mut self,
        plans: impl FnOnce(&mut Doc, &CursorConfig, &[Selection]) -> indent::Plans,
    ) -> Result<Vec<Option<CommandPlan>>, EditError> {
        self.with_doc(plans)
    }

    /// Runs a computation on the model with its tokens and its languages.
    pub(crate) fn with_doc<T>(
        &mut self,
        compute: impl FnOnce(&mut Doc, &CursorConfig, &[Selection]) -> Result<T, String>,
    ) -> Result<T, EditError> {
        self.model.assume_background_complete();
        self.with_current_doc(compute)
    }

    /// `with_doc`, for what runs right after an edit: the changed lines have the tokens that the edit left them.
    pub(crate) fn with_current_doc<T>(
        &mut self,
        compute: impl FnOnce(&mut Doc, &CursorConfig, &[Selection]) -> Result<T, String>,
    ) -> Result<T, EditError> {
        let registry = bundled_registry();
        let selections = self.cursors.selections();
        let mut doc = Doc::new(&mut self.model, &registry);
        compute(&mut doc, &self.config, &selections).map_err(EditError::Language)
    }

    /// Monaco's `paste` (`Cursor.paste`): the text is pasted at each cursor, with undo stops before and after.
    /// `multicursor_text` is one text per cursor, as the clipboard may carry, and `is_block` marks a block copy.
    pub fn paste(
        &mut self,
        text: &[u16],
        paste_on_new_line: bool,
        multicursor_text: &[Vec<u16>],
        is_block: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        self.before_paste()?;
        let plans = paste::paste_plans(
            &self.model,
            &self.config,
            &self.cursors.selections(),
            text,
            paste_on_new_line,
            multicursor_text,
            is_block,
        );
        let changes = self.execute_between_undo_stops(plans)?;
        Ok(changes)
    }

    /// Monaco's `cut`: removes the selected text, or with `emptySelectionClipboard` the line of each caret.
    pub fn cut(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.contributions_ready();
        self.ensure_writable()?;
        let plans = clipboard::cut_plans(&self.model, &self.config, &self.cursors.selections());
        self.execute_between_undo_stops(plans)
    }

    /// The text that a copy or a cut puts on the clipboard. `force_crlf` gives it CRLF line breaks, as on Windows.
    pub fn copy_data(&self, force_crlf: bool) -> CopyData {
        clipboard::copy_data(
            &self.model,
            &self.config,
            &self.cursors.selections(),
            self.column_select.is_some(),
            force_crlf,
        )
    }

    /// Runs a command with an undo stop before and after it, as Monaco's `Tab` and `Outdent` do. The stops
    /// are explicit, so they hold even when the command changes nothing.
    pub(crate) fn execute_between_undo_stops(
        &mut self,
        plans: Vec<Option<CommandPlan>>,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.model.push_stack_element();
        let changes = self.execute_commands(plans, true);
        self.model.push_stack_element();
        changes
    }

    /// Applies explicit edits, as Monaco's `pushEditOperations` does. Selections are re-mapped through the
    /// edits unless `select_after` supplies new ones.
    ///
    /// The edits join the open undo element, as they do in Monaco, which only closes it with
    /// `pushStackElement`. `coalesce == false` closes the element first, so these edits start a new one.
    /// `coalesce == true` joins whatever is open, including the edits of earlier calls.
    pub fn execute_edits(
        &mut self,
        edits: &[Edit],
        select_after: Option<Vec<Selection>>,
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        if !coalesce {
            self.model.push_stack_element();
        }
        let before = self.cursors.selections();
        let markers = self.track_cursors();
        let version = self.model.version_id();
        let changes = self
            .model
            .push_edits_with_ends(edits, true, &before, true)?
            .0;
        let changed = version != self.model.version_id();
        if changed {
            self.contrib.content_changed();
        }
        match select_after {
            Some(sels) => {
                self.model.set_cursor_after(&sels);
                self.set_selections(&sels);
            }
            None => {
                self.model.clear_cursor_after();
                if changed {
                    self.prev_op = edit_ops::OpType::Other;
                    self.recover_from_markers(markers, &changes);
                }
            }
        }
        Ok(changes)
    }

    /// The tracked range that each Monaco cursor keeps over its selection (`_selTrackedRange`).
    fn track_cursors(&self) -> Vec<TrackedRange> {
        self.cursors
            .selections()
            .iter()
            .map(|s| {
                let range = s.range();
                TrackedRange::new(
                    self.model.offset_at(range.start),
                    self.model.offset_at(range.end),
                    Stickiness::AlwaysGrowsWhenTypingAtEdges,
                )
            })
            .collect()
    }

    /// Monaco's `readSelectionFromMarkers`, after an edit that did not say where the cursors go. A caret never turns
    /// into a selection: it goes to the end of its range.
    fn recover_from_markers(&mut self, mut markers: Vec<TrackedRange>, changes: &[ContentChange]) {
        for (change, &force) in changes.iter().zip(self.model.applied_forces()) {
            for marker in &mut markers {
                marker.accept_replace(
                    change.range_offset,
                    change.range_length,
                    change.text.len(),
                    force,
                );
            }
        }
        let selections: Vec<Selection> = self
            .cursors
            .selections()
            .iter()
            .zip(markers)
            .map(|(old, marker)| {
                let end = self.model.position_at(marker.end);
                if old.is_empty() {
                    return Selection::caret(end);
                }
                let start = self.model.position_at(marker.start);
                Selection::directed(start, end, old.anchor <= old.active)
            })
            .collect();
        self.set_selections(&selections);
    }

    /// Runs a cursor command on every cursor, as Monaco's core navigation commands do: an undo stop is
    /// pushed first, then the new states are set and normalized.
    pub fn run_cursor_command(&mut self, command: Command, select: bool) {
        // `InsertCursorAbove` and `InsertCursorBelow` do nothing in a read-only editor.
        if self.read_only && matches!(command, Command::AddCursorAbove | Command::AddCursorBelow) {
            return;
        }
        self.model.push_stack_element();
        let hidden = self.folding_hidden_ranges();
        let states = run_command(
            &self.model,
            &self.config,
            &self.cursors,
            command,
            select,
            &hidden,
        );
        self.set_cursor_states(&states, Reason::Explicit);
    }

    /// Monaco's `CursorMoveImpl._runCursorMove`: pushes an undo stop, then moves every cursor. Returns
    /// `None`, changing nothing, for the viewport directions, which need the scroll position.
    pub fn cursor_move(&mut self, args: CursorMoveArgs) -> Option<()> {
        let hidden = self.folding_hidden_ranges();
        let states = cursor_move::move_cursors(
            &self.model,
            &self.config,
            self.cursors.states(),
            args,
            &hidden,
        )?;
        self.model.push_stack_element();
        self.set_cursor_states(&states, Reason::Explicit);
        Some(())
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
            &[],
        );
        self.set_cursor_states(&states, Reason::Explicit);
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
        let markers = self.track_cursors();
        let HistoryResult {
            changes,
            selections,
        } = self.model.undo()?;
        self.history_applied(&changes, selections, markers);
        Some(changes)
    }

    pub fn redo(&mut self) -> Option<Vec<ContentChange>> {
        self.ensure_writable().ok()?;
        let markers = self.track_cursors();
        let HistoryResult {
            changes,
            selections,
        } = self.model.redo()?;
        self.history_applied(&changes, selections, markers);
        Some(changes)
    }

    /// Places the cursors after an undo or a redo. They stay when the undo entry changed nothing.
    fn history_applied(
        &mut self,
        changes: &[ContentChange],
        selections: Option<Vec<Selection>>,
        markers: Vec<TrackedRange>,
    ) {
        if changes.is_empty() {
            return;
        }
        self.contrib.content_changed();
        self.prev_op = edit_ops::OpType::Other;
        match selections.filter(|s| !s.is_empty()) {
            Some(selections) => self.set_selections(&selections),
            None => self.recover_from_markers(markers, changes),
        }
    }

    /// Does nothing in a read-only editor, as Monaco's `pushUndoStop`.
    pub fn push_undo_stop(&mut self) {
        if self.read_only {
            return;
        }
        self.model.push_stack_element();
    }

    pub(crate) fn ensure_writable(&self) -> Result<(), EditError> {
        if self.read_only {
            Err(EditError::ReadOnly)
        } else {
            Ok(())
        }
    }
}

/// Monaco's `getTrackedSelection`, and the start-column rule of `ShiftCommand.computeCursorState`. The tracked
/// range keeps the direction of the selection it came from. With `stays_put`, the start column of the original
/// selection is kept when the tracked start moved past it.
fn tracked_selection(
    model: &TextModel,
    tracked: TrackedRange,
    ltr: bool,
    original: Selection,
    stays_put: bool,
) -> Selection {
    let start = model.position_at(tracked.start);
    let end = model.position_at(tracked.end);
    let result = if ltr {
        Selection {
            anchor: start,
            active: end,
        }
    } else {
        Selection {
            anchor: end,
            active: start,
        }
    };
    if !stays_put {
        return result;
    }
    let initial_start_column = original.range().start.column;
    if start.column <= initial_start_column {
        return result;
    }
    if ltr {
        Selection {
            anchor: Position::new(start.line, initial_start_column),
            active: end,
        }
    } else {
        Selection {
            anchor: end,
            active: Position::new(start.line, initial_start_column),
        }
    }
}

/// Whether any command's range spans more than one line, which Monaco's delete operations treat as an undo stop.
fn spans_lines(commands: &[Option<Edit>]) -> bool {
    commands
        .iter()
        .flatten()
        .any(|e| e.range.start.line != e.range.end.line)
}
