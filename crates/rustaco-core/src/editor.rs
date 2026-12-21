//! Editor state: a text model plus its cursors, with the commands a code editor issues (typing,
//! deleting, cursor movement, undo/redo).

use crate::auto_indent;
use crate::column_select::{self, ColumnMove, ColumnSelectData, ColumnSelection};
use crate::cursor::{run_command, CursorConfig, CursorState, Cursors};
use crate::cursor_move::{self, CursorMoveArgs};
use crate::edit_ops::{self, After, CommandPlan};
use crate::indent;
use crate::model::{
    map_through, units, units_to_string, ContentChange, Edit, EditError, Eol, HistoryResult,
    TextModel,
};
use crate::paste;
use crate::position::{Position, Range, Selection};
use crate::tracking::TrackedRange;

pub use crate::cursor::Command;

/// Cursor movement commands. Same as `cursor::Command`, which covers every command ported so far.
pub type Movement = Command;

#[derive(Debug, Clone)]
pub struct Editor {
    model: TextModel,
    /// Never empty. Index 0 is the primary cursor.
    cursors: Cursors,
    config: CursorConfig,
    /// Whether this editor shows the model (Monaco's `setModel`).
    attached: bool,
    /// The URI the model was attached with, while attached.
    attached_uri: Option<String>,
    /// `onDidChangeModel` events since the last call, as (old URI, new URI).
    model_changes: Vec<(Option<String>, Option<String>)>,
    read_only: bool,
    /// Monaco's `_prevEditOperationType`: the kind of the last cursor operation, which decides undo stops.
    prev_op: edit_ops::OpType,
    /// Monaco's `_columnSelectData`: the rectangle the last column selection covers. Any change of the cursors
    /// clears it, but a whole-document replacement does not.
    column_select: Option<ColumnSelectData>,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        Self::new_units(&units(text))
    }

    /// `new` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn new_units(text: &[u16]) -> Self {
        let mut editor = Self {
            model: TextModel::new_units(text),
            cursors: Cursors::default(),
            config: CursorConfig::default(),
            read_only: false,
            prev_op: edit_ops::OpType::Other,
            column_select: None,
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
            self.model.on_before_attached();
        }
    }

    /// Monaco's `setModel(null)`: detaches the model unless it is already detached.
    pub fn detach_model(&mut self) {
        if self.attached {
            self.attached = false;
            self.model_changes.push((self.attached_uri.take(), None));
            self.model.on_before_detached();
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
        self.set_cursor_states(&states);
    }

    /// Types `text` at each cursor, as Monaco's `type` does for a non-keyboard source: the whole text is one
    /// `ReplaceCommand` on each selection, and it also deletes the selection when the text is empty.
    pub fn type_text(&mut self, text: &str) -> Result<Vec<ContentChange>, EditError> {
        self.type_units(&units(text))
    }

    /// `type_text` for UTF-16 code units, which keeps lone surrogates intact.
    pub fn type_units(&mut self, text: &[u16]) -> Result<Vec<ContentChange>, EditError> {
        // Monaco's `typeWithoutInterceptors`: one operation, typed as a whole.
        let commands = edit_ops::replace_commands(&self.cursors.selections(), text);
        let op = edit_ops::typing_operation(&units_to_string(text), self.prev_op);
        let push_before = edit_ops::should_push_between(self.prev_op, op);
        self.execute_with_undo_stop(commands, op, push_before)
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
            // A line break is Monaco's `EnterOperation`, which always starts an undo stop.
            if ch == [0x000A] {
                let plans = self.enter_plans()?;
                self.ensure_writable()?;
                self.model.push_stack_element();
                changes.extend(self.execute_commands(plans, true)?);
                self.prev_op = edit_ops::OpType::TypingOther;
            } else {
                let commands = edit_ops::replace_commands(&self.cursors.selections(), ch);
                let op = edit_ops::typing_operation(&units_to_string(ch), self.prev_op);
                let push_before = edit_ops::should_push_between(self.prev_op, op);
                changes.extend(self.execute_with_undo_stop(commands, op, push_before)?);
            }
            offset += len;
        }
        Ok(changes)
    }

    /// Deletes the selected text, or the character before each caret, as Monaco's `deleteLeft` does.
    pub fn delete_left(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let commands =
            edit_ops::delete_left_commands(&self.model, &self.config, &self.cursors.selections());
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

    /// Runs one typing or deleting operation as Monaco's `_executeEditOperation` does: an undo stop goes first
    /// when `push_before`, the edit merges into the open undo step, and `op` is recorded for the next keystroke.
    fn execute_with_undo_stop(
        &mut self,
        commands: Vec<Option<Edit>>,
        op: edit_ops::OpType,
        push_before: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        if push_before {
            self.model.push_stack_element();
        }
        let changes = self.execute_replace_commands(commands, true)?;
        self.prev_op = op;
        Ok(changes)
    }

    /// Sets the cursors. Any change of the cursors ends the column selection, as Monaco's `setStates` does.
    fn set_cursor_states(&mut self, states: &[CursorState]) {
        self.column_select = None;
        self.cursors.set_states(&self.model, &self.config, states);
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
        self.set_cursor_states(&states);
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
        self.model.set_eol(eol)
    }

    /// Monaco's `wordSeparators` option.
    pub fn set_word_separators(&mut self, value: &str) {
        self.config.word_separators = value.to_string();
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
        self.model_mut().set_language_id(language_id)
    }

    /// Monaco's `EnterOperation.getEdits` for a line break: `_enter` for each cursor, with the bundled language
    /// configurations and the editor's `autoIndent`.
    fn enter_plans(&mut self) -> Result<Vec<Option<CommandPlan>>, EditError> {
        let registry = auto_indent::bundled_registry();
        let config = self.config.clone();
        let selections = self.cursors.selections();
        let mut doc = auto_indent::Doc::new(&mut self.model, &registry);
        let mut plans = Vec::with_capacity(selections.len());
        for selection in selections {
            let plan = auto_indent::enter_plan(&mut doc, &config, selection.range())
                .map_err(EditError::Language)?;
            plans.push(Some(CommandPlan {
                edits: vec![plan.edit],
                after: plan.after,
                tracked_ops: true,
                force_move: false,
            }));
        }
        Ok(plans)
    }

    /// Runs one `ReplaceCommand` per cursor (`None` for a cursor with nothing to do), as `execute_commands`.
    fn execute_replace_commands(
        &mut self,
        commands: Vec<Option<Edit>>,
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        let plans = commands
            .into_iter()
            .map(|c| c.map(CommandPlan::replace))
            .collect();
        self.execute_commands(plans, coalesce)
    }

    /// Monaco's `CommandExecutor`. The operations of every command form one batch, and each command's cursor is
    /// its major identifier. Overlapping commands are resolved by the loser rule. A command then places its
    /// cursor at the end of its first inserted text, or where its selection, tracked through the batch, ends up.
    fn execute_commands(
        &mut self,
        plans: Vec<Option<CommandPlan>>,
        coalesce: bool,
    ) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let before = self.cursors.selections();
        // A batch with a tracked operation is not reduced, as `PieceTreeTextBuffer.applyEdits` checks `_isTracked`.
        let may_reduce = !plans.iter().flatten().any(|p| p.tracked_ops);
        let raw: Vec<(usize, Edit)> = plans
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|p| (i, p)))
            .flat_map(|(i, p)| p.edits.iter().map(move |e| (i, e.clone())))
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
        // `trackSelection` runs before the batch is applied, on the document as it is now.
        let mut tracked: Vec<Option<TrackedRange>> = vec![None; plans.len()];
        for (i, plan) in plans.iter().enumerate() {
            if let Some(CommandPlan {
                after:
                    After::Tracked {
                        selection,
                        stickiness,
                        ..
                    },
                ..
            }) = plan
            {
                let range = selection.range();
                tracked[i] = Some(TrackedRange::new(
                    self.model.offset_at(range.start),
                    self.model.offset_at(range.end),
                    *stickiness,
                ));
            }
        }
        let edits: Vec<Edit> = kept
            .iter()
            .map(|(cursor, e)| {
                let mut edit = e.clone();
                edit.force_move_markers = plans[*cursor].as_ref().is_some_and(|p| p.force_move);
                edit
            })
            .collect();
        let (changes, ends) = self
            .model
            .push_edits_with_ends(&edits, coalesce, &before, may_reduce)?;
        // Each applied change moves the tracked selections, in the order the buffer applied them.
        // Each change carries the `forceMoveMarkers` flag of the edit it came from. Edits added by the trim
        // step have no flag.
        let force_moves: Vec<bool> = kept
            .iter()
            .map(|(cursor, _)| plans[*cursor].as_ref().is_some_and(|p| p.force_move))
            .collect();
        let sources = self.model.applied_sources().to_vec();
        debug_assert_eq!(sources.len(), changes.len());
        for (change, source) in changes.iter().zip(sources) {
            let force = force_moves.get(source).copied().unwrap_or(false);
            for t in tracked.iter_mut().flatten() {
                t.accept_replace(
                    change.range_offset,
                    change.range_length,
                    change.text.len(),
                    force,
                );
            }
        }

        let mut after = before.clone();
        let mut placed = vec![false; before.len()];
        for (k, (cursor, edit)) in kept.iter().enumerate() {
            let plan = plans[*cursor]
                .as_ref()
                .expect("a kept operation belongs to a command");
            // The first operation of a cursor decides its state, as `inverseEditOperations[0]` does. The last
            // one decides it for `LastOpEnd`, so that case keeps overwriting.
            let last_op = matches!(plan.after, After::LastOpEnd);
            if placed[*cursor] && !last_op {
                continue;
            }
            placed[*cursor] = true;
            after[*cursor] = match plan.after {
                After::LastEdit | After::LastOpEnd => {
                    let end = ends[k].unwrap_or_else(|| map_through(edit.range.end, &changes));
                    Selection::caret(end)
                }
                After::Offset {
                    line_delta,
                    column_delta,
                } => {
                    let end = ends[k].unwrap_or_else(|| map_through(edit.range.end, &changes));
                    let line = (end.line as i64 + line_delta).max(1) as usize;
                    let column = (end.column as i64 + column_delta).max(1) as usize;
                    Selection::caret(self.model.validate_position(Position { line, column }))
                }
                After::Tracked {
                    selection,
                    stays_put,
                    ..
                } => {
                    let t = tracked[*cursor].expect("a tracked command has a tracked range");
                    let ltr = selection.anchor <= selection.active;
                    tracked_selection(&self.model, t, ltr, selection, stays_put)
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
        self.set_cursor_states(&states);
        self.model.set_cursor_after(&self.cursors.selections());
        Ok(changes)
    }

    /// Monaco's Tab command (`CoreEditingCommands.Tab`): a caret gets its indentation, and a selection is
    /// replaced or indented. Undo stops are pushed before and after, so the command is its own undo step.
    pub fn tab(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let plans = indent::tab_plans(&self.model, &self.config, &self.cursors.selections());
        self.execute_between_undo_stops(plans)
    }

    /// Monaco's Outdent command (`CoreEditingCommands.Outdent`), with the same undo stops as `tab`.
    pub fn outdent(&mut self) -> Result<Vec<ContentChange>, EditError> {
        self.ensure_writable()?;
        let plans = indent::outdent_plans(&self.model, &self.config, &self.cursors.selections());
        self.execute_between_undo_stops(plans)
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
        // The paste's operation type is `Other`, which Monaco records for the next keystroke.
        self.prev_op = edit_ops::OpType::Other;
        Ok(changes)
    }

    /// Runs a command with an undo stop before and after it, as Monaco's `Tab` and `Outdent` do. The stops
    /// are explicit, so they hold even when the command changes nothing.
    fn execute_between_undo_stops(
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
        let changes = self
            .model
            .push_edits_with_ends(edits, true, &before, true)?
            .0;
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
        self.set_cursor_states(&states);
    }

    /// Monaco's `CursorMoveImpl._runCursorMove`: pushes an undo stop, then moves every cursor. Returns
    /// `None`, changing nothing, for the viewport directions, which need the scroll position.
    pub fn cursor_move(&mut self, args: CursorMoveArgs) -> Option<()> {
        let states =
            cursor_move::move_cursors(&self.model, &self.config, self.cursors.states(), args)?;
        self.model.push_stack_element();
        self.set_cursor_states(&states);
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
        );
        self.set_cursor_states(&states);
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
        self.prev_op = edit_ops::OpType::Other;
        self.set_selections(&selections);
        Some(changes)
    }

    pub fn redo(&mut self) -> Option<Vec<ContentChange>> {
        self.ensure_writable().ok()?;
        let HistoryResult {
            changes,
            selections,
        } = self.model.redo()?;
        self.prev_op = edit_ops::OpType::Other;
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
