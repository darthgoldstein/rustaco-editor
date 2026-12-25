//! Monaco's editor actions by id, and the state its editor contributions keep, ported from Monaco 0.58.0:
//!
//! - `contrib/cursorUndo/browser/cursorUndo.js`
//! - `contrib/anchorSelect/browser/anchorSelect.js`
//! - `contrib/multicursor/browser/multicursor.js`
//! - the actions of `linesOperations`, `caretOperations`, `indentation`, `wordOperations`, `wordPartOperations` and
//!   `lineSelection`, whose edits are computed in `lines.rs`, `move_lines.rs` and `word.rs`
//!
//! Find and replace is in `find.rs`; its state lives here with the other contributions.

use crate::cursor::CursorState;
use crate::decorations::{DecorationOptions, MinimapOptions, NewDecoration, OverviewRulerOptions};
use crate::edit_ops::{After, CommandPlan};
use crate::editor::Editor;
use crate::find::{is_find_action, FindArgs, FindOptions, FindState};
use crate::folding::{FoldingOptions, FoldingState};
use crate::indent;
use crate::language_config::auto_indent;
use crate::lines::{self, at, edit, intersect, max_column, Case, Edits, Locale};
use crate::model::{ContentChange, Edit, EditError};
use crate::model_options::UpdateOptions;
use crate::move_lines;
use crate::position::{Position, Range, Selection};
use crate::text_search::{find_matches, find_next_match, find_previous_match, SearchParams};
use crate::tracking::Stickiness;
use crate::typing::is_auto_closing_pair_delete;
use crate::word::{delete_word_range, word_at_position, WordDelete, WordSeparators};
/// How many cursor positions `cursorUndo` keeps.
const CURSOR_UNDO_LIMIT: usize = 50;
/// `LIMIT_FIND_COUNT`, the matches that `findMatches` gives when no limit is set.
const HIGHLIGHT_LIMIT: usize = 999;
/// `Constants.MAX_SAFE_SMALL_INTEGER`, the limit of `selectHighlights`.
const SELECT_ALL_LIMIT: usize = 1 << 30;
/// The delay of the selection highlighter, in milliseconds.
const HIGHLIGHT_DELAY: u32 = 300;

/// Why the cursors changed: Monaco's `CursorChangeReason`, as far as the contributions tell reasons apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Explicit,
    Other,
}

/// The payload of an action.
#[derive(Debug, Clone, Default)]
pub struct ActionArgs {
    /// `reason === 'auto-save'` of `trimTrailingWhitespace`.
    pub auto_save: bool,
    /// `onlyWord` of `deleteInsideWord`.
    pub only_word: bool,
    /// Whether the text of the editor has the focus.
    pub text_focus: bool,
}

/// The `selectedTextMatchMode` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchMode {
    #[default]
    FindOptions,
    CaseSensitive,
    CaseInsensitive,
}

/// The editor options that only the contributions read.
#[derive(Debug, Clone)]
pub struct ContributionOptions {
    pub selected_text_match_mode: MatchMode,
    pub selection_highlight: bool,
    /// Whether `occurrencesHighlight` is not `off`. The selection highlights then stay out of the overview ruler.
    pub occurrences_highlight: bool,
    pub selection_highlight_multiline: bool,
    pub selection_highlight_max_length: usize,
    pub auto_indent_on_paste: bool,
    pub auto_indent_on_paste_within_string: bool,
    /// The `find` editor option.
    pub find: FindOptions,
    /// The folding options (`folding`, `foldingStrategy`, and the rest).
    pub folding: FoldingOptions,
}

impl Default for ContributionOptions {
    fn default() -> Self {
        Self {
            selected_text_match_mode: MatchMode::FindOptions,
            selection_highlight: true,
            occurrences_highlight: true,
            selection_highlight_multiline: false,
            selection_highlight_max_length: 200,
            auto_indent_on_paste: false,
            auto_indent_on_paste_within_string: true,
            find: FindOptions::default(),
            folding: FoldingOptions::default(),
        }
    }
}

/// `MultiCursorSession`: what repeated "add next occurrence" commands search for.
#[derive(Debug, Clone)]
struct Session {
    text: Vec<u16>,
    whole_word: bool,
    match_case: bool,
    /// `isDisconnectedFromFindController`: the session began at a caret, and sets its own search options.
    disconnected: bool,
    /// `usesFindOptions`: a change of the find toggles ends the session.
    uses_find_options: bool,
    /// The word at the caret, which is the first match.
    current_match: Option<Range>,
}

/// A step of `cursorUndo`: the selections, and the scroll position (top, left).
#[derive(Debug, Clone)]
struct CursorStep {
    selections: Vec<Selection>,
    scroll: (f64, f64),
}

/// The state of the contributions.
#[derive(Debug, Clone, Default)]
pub(crate) struct Contributions {
    pub(crate) options: ContributionOptions,
    cursor_undo: Vec<CursorStep>,
    cursor_redo: Vec<CursorStep>,
    /// Set while a cursor undo or redo places the cursors.
    in_cursor_undo: bool,
    /// The scroll position of the view, which the host reports.
    scroll: (f64, f64),
    /// The scroll position that the last action asks for.
    scroll_request: Option<(f64, f64)>,
    /// The decoration of the selection anchor, and the context key `selectionAnchorSet`.
    anchor: Option<u64>,
    anchor_set: bool,
    session: Option<Session>,
    /// Set while the session places the cursors itself.
    in_session: bool,
    /// The find widget's state (`FindReplaceState` and `FindDecorations`).
    pub(crate) find: FindState,
    /// The folding state (`FoldingModel` and `HiddenRangeModel`).
    pub(crate) folding: FoldingState,
    /// Whether the editor text has the focus, as the host reports it.
    pub(crate) text_focus: bool,
    highlights: Vec<u64>,
    /// Whether the selection highlighter has a state.
    highlighted: bool,
    /// Whether the host tells the selection highlighter of the new selections (`highlight_selection`), so that it hears
    /// of them at the same time as in Monaco.
    highlight_later: bool,
    /// The delay after which the host must call `update_selection_highlights`.
    highlight_timer: Option<u32>,
    /// Whether Monaco would have created `AutoIndentOnPaste`, which it does at the first idle time or interaction.
    paste_ready: bool,
    /// Whether `AutoIndentOnPaste` listens to pastes. It does not when it is created: it starts to at the next change
    /// of an option, the model or the language.
    paste_listening: bool,
}

impl Contributions {
    /// `AutoIndentOnPaste.update`.
    fn update_paste_listener(&mut self, auto_indent: u8, attached: bool) {
        if self.paste_ready {
            self.paste_listening =
                attached && self.options.auto_indent_on_paste && auto_indent >= auto_indent::FULL;
        }
    }

    pub(crate) fn content_changed(&mut self) {
        self.cursor_undo.clear();
        self.cursor_redo.clear();
        if self.options.selection_highlight {
            self.highlight_timer = Some(HIGHLIGHT_DELAY);
        }
    }

    pub(crate) fn model_changed(&mut self) {
        self.cursor_undo.clear();
        self.cursor_redo.clear();
        self.anchor_set = false;
        self.highlighted = false;
        self.highlights.clear();
        self.find.model_changed();
        self.folding.model_changed();
    }

    /// Records the selections before a change of the cursors.
    pub(crate) fn push_cursor_undo(&mut self, selections: Vec<Selection>) {
        if self.in_cursor_undo {
            return;
        }
        if self.cursor_undo.last().map(|s| &s.selections) == Some(&selections) {
            return;
        }
        let scroll = self.scroll;
        self.cursor_undo.push(CursorStep { selections, scroll });
        self.cursor_redo.clear();
        if self.cursor_undo.len() > CURSOR_UNDO_LIMIT {
            self.cursor_undo.remove(0);
        }
    }
}

/// `String.prototype.toLowerCase` and `toUpperCase` on UTF-16. Lone surrogates stay as they are.
pub(crate) fn change_case_units(text: &[u16], change: fn(&str) -> String) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut run = String::new();
    for unit in char::decode_utf16(text.iter().copied()) {
        match unit {
            Ok(c) => run.push(c),
            Err(lone) => {
                out.extend(change(&std::mem::take(&mut run)).encode_utf16());
                out.push(lone.unpaired_surrogate());
            }
        }
    }
    out.extend(change(&run).encode_utf16());
    out
}

fn selection_of(range: Range) -> Selection {
    Selection {
        anchor: range.start,
        active: range.end,
    }
}

type Changes = Vec<ContentChange>;

impl Editor {
    /// Runs an editor action by its Monaco id. `None` when the id is not one of the actions here. The actions that
    /// edit do nothing in a read-only editor.
    pub fn run_action(
        &mut self,
        id: &str,
        args: &ActionArgs,
        locale: &dyn Locale,
    ) -> Option<Result<Changes, EditError>> {
        if is_find_action(id) {
            let find_args = FindArgs {
                text_focus: args.text_focus,
                ..FindArgs::default()
            };
            return self
                .run_find_action(id, &find_args)
                .map(|r| r.map(|outcome| outcome.changes));
        }
        if let Some(changes) = self.run_selection_action(id, args) {
            return Some(Ok(changes));
        }
        let writable = self.ensure_writable().is_ok();
        let result = match id {
            // An unknown id is unknown in a read-only editor too.
            _ if !is_edit_action(id) => return None,
            _ if !writable => Ok(Vec::new()),
            _ => self.run_edit_action(id, args, locale),
        };
        Some(result)
    }

    fn run_edit_action(
        &mut self,
        id: &str,
        args: &ActionArgs,
        locale: &dyn Locale,
    ) -> Result<Changes, EditError> {
        let selections = self.cursors.selections();
        let left = |to_start, heuristics| WordDelete::Left {
            to_start,
            heuristics,
        };
        let right = |to_end, heuristics| WordDelete::Right { to_end, heuristics };
        let only_word = args.only_word;
        match id.strip_prefix("editor.action.").unwrap_or(id) {
            "copyLinesUpAction" => {
                self.run_commands_between_stops(lines::copy_lines(&self.model, &selections, false))
            }
            "copyLinesDownAction" => {
                self.run_commands_between_stops(lines::copy_lines(&self.model, &selections, true))
            }
            "duplicateSelection" => self
                .run_commands_between_stops(lines::duplicate_selection(&self.model, &selections)),
            "moveLinesUpAction" => self.run_move_lines(false),
            "moveLinesDownAction" => self.run_move_lines(true),
            "sortLinesAscending" => self.sort_lines(&selections, false, locale),
            "sortLinesDescending" => self.sort_lines(&selections, true, locale),
            "removeDuplicateLines" => {
                match lines::remove_duplicate_lines(&self.model, &selections) {
                    Some(edits) => self.run_edits_between_stops(edits),
                    None => Ok(Vec::new()),
                }
            }
            "reverseLines" => {
                let edits =
                    lines::reverse_lines(&self.model, &selections).map_err(EditError::Language)?;
                self.run_edits_between_stops(edits)
            }
            "trimTrailingWhitespace" => {
                let commands = self.indent_plans(|doc, _, selections| {
                    lines::trim_trailing_whitespace(doc, selections, args.auto_save)
                })?;
                self.run_commands_between_stops(commands)
            }
            "deleteLines" => match lines::delete_lines(&self.model, &selections) {
                Some(edits) => self.run_edits_between_stops(edits),
                None => Ok(Vec::new()),
            },
            "indentLines" => {
                let commands = self.indent_plans(|doc, cfg, selections| {
                    selections
                        .iter()
                        .map(|&s| indent::shift_command(doc, cfg, s, false).map(Some))
                        .collect()
                })?;
                self.run_commands_between_stops(commands)
            }
            "outdentLines" => self.outdent(),
            "insertLineBefore" => self.insert_line(true),
            "insertLineAfter" => self.insert_line(false),
            "deleteAllLeft" => {
                self.run_edits_between_stops(lines::delete_all_left(&self.model, &selections))
            }
            "deleteAllRight" => {
                self.run_edits_between_stops(lines::delete_all_right(&self.model, &selections))
            }
            "joinLines" => {
                self.run_edits_between_stops(lines::join_lines(&self.model, &selections))
            }
            "transpose" => {
                self.run_commands_between_stops(lines::transpose(&self.model, &selections))
            }
            "transposeLetters" => {
                let commands = lines::transpose_letters(&self.model, &selections);
                if commands.is_empty() {
                    return Ok(Vec::new());
                }
                self.run_commands_between_stops(commands)
            }
            "transformToUppercase" => self.change_case(Case::Upper, locale),
            "transformToLowercase" => self.change_case(Case::Lower, locale),
            "transformToTitlecase" => self.change_case(Case::Title, locale),
            "transformToSnakecase" => self.change_case(Case::Snake, locale),
            "transformToCamelcase" => self.change_case(Case::Camel, locale),
            "transformToPascalcase" => self.change_case(Case::Pascal, locale),
            "transformToKebabcase" => self.change_case(Case::Kebab, locale),
            "moveCarretLeftAction" => {
                self.run_commands_between_stops(lines::move_caret(&self.model, &selections, true))
            }
            "moveCarretRightAction" => {
                self.run_commands_between_stops(lines::move_caret(&self.model, &selections, false))
            }
            "indentationToSpaces" => self.convert_indentation(true),
            "indentationToTabs" => self.convert_indentation(false),
            "reindentlines" => {
                let last = self.model.line_count();
                self.reindent(|doc, cfg, _| move_lines::reindent(doc, cfg, 1, last))
            }
            "reindentselectedlines" => self.reindent(move_lines::reindent_selections),
            "deleteWordStartLeft" => self.delete_words(left(true, false)),
            "deleteWordEndLeft" => self.delete_words(left(false, false)),
            "deleteWordLeft" => self.delete_words(left(true, true)),
            "deleteWordStartRight" => self.delete_words(right(false, false)),
            "deleteWordEndRight" => self.delete_words(right(true, false)),
            "deleteWordRight" => self.delete_words(right(true, true)),
            "deleteWordPartLeft" => self.delete_words(WordDelete::PartLeft),
            "deleteWordPartRight" => self.delete_words(WordDelete::PartRight),
            "deleteInsideWord" => self.delete_words(WordDelete::Inside { only_word }),
            _ => unreachable!("{id} is in EDIT_ACTIONS"),
        }
    }

    /// The actions that only move the cursors, or change an option. They work in a read-only editor too, except for
    /// the ones that say otherwise.
    fn run_selection_action(&mut self, id: &str, args: &ActionArgs) -> Option<Changes> {
        let selections = self.cursors.selections();
        match id {
            "cursorUndo" => self.cursor_undo(true),
            "cursorRedo" => self.cursor_undo(false),
            "expandLineSelection" => self.expand_line_selection(&selections),
            "editor.action.setSelectionAnchor" => self.set_selection_anchor(selections[0].active),
            "editor.action.goToSelectionAnchor" => {
                if let Some(start) = self.selection_anchor() {
                    self.set_selections(&[Selection::caret(start)]);
                }
            }
            "editor.action.selectFromAnchorToCursor" => {
                if let Some(anchor) = self.selection_anchor() {
                    let active = selections[0].active;
                    self.set_selections(&[Selection { anchor, active }]);
                    self.cancel_selection_anchor();
                }
            }
            "editor.action.cancelSelectionAnchor" => {
                if self.contrib.anchor_set {
                    self.cancel_selection_anchor();
                }
            }
            "editor.action.insertCursorAtEndOfEachLineSelected" => {
                self.cursors_at_line_ends(&selections)
            }
            "editor.action.addCursorsToBottom" => {
                let first = selections[0].range().start.line;
                self.cursors_on_lines(selections[0], first..=self.model.line_count());
            }
            "editor.action.addCursorsToTop" => {
                let first = selections[0].range().start.line;
                self.cursors_on_lines(selections[0], (1..=first).rev());
            }
            "editor.action.focusNextCursor" => self.focus_cursor(true),
            "editor.action.focusPreviousCursor" => self.focus_cursor(false),
            "editor.action.addSelectionToNextFindMatch" => self.select_match(true, true, args.text_focus),
            "editor.action.addSelectionToPreviousFindMatch" => self.select_match(false, true, args.text_focus),
            "editor.action.moveSelectionToNextFindMatch" => self.select_match(true, false, args.text_focus),
            "editor.action.moveSelectionToPreviousFindMatch" => self.select_match(false, false, args.text_focus),
            "editor.action.selectHighlights" => self.select_all_matches(args.text_focus),
            "editor.action.changeAll" => {
                if args.text_focus && self.ensure_writable().is_ok() {
                    self.select_all_matches(args.text_focus);
                }
            }
            "editor.action.detectIndentation" => {
                let language = self.model.language_id().to_string();
                let options = self.defaults.creation_options(&language, "");
                self.detect_model_indentation(options.insert_spaces, options.tab_size);
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    fn run_commands_between_stops(
        &mut self,
        commands: lines::Commands,
    ) -> Result<Changes, EditError> {
        self.execute_between_undo_stops(commands)
    }

    /// `pushUndoStop`, `executeEdits` and `pushUndoStop`. When the edits are refused, the second stop is not reached.
    fn run_edits_between_stops(&mut self, edits: Edits) -> Result<Changes, EditError> {
        self.model.push_stack_element();
        let changes = self.execute_edits(&edits.edits, edits.cursors, true)?;
        self.model.push_stack_element();
        Ok(changes)
    }

    fn run_move_lines(&mut self, down: bool) -> Result<Changes, EditError> {
        let commands = self.indent_plans(|doc, cfg, selections| {
            move_lines::move_lines(doc, cfg, selections, down)
        })?;
        self.run_commands_between_stops(commands)
    }

    fn sort_lines(
        &mut self,
        selections: &[Selection],
        descending: bool,
        locale: &dyn Locale,
    ) -> Result<Changes, EditError> {
        match lines::sort_lines(&self.model, selections, descending, locale) {
            Some(commands) => self.run_commands_between_stops(commands),
            None => Ok(Vec::new()),
        }
    }

    fn change_case(&mut self, case: Case, locale: &dyn Locale) -> Result<Changes, EditError> {
        let edits = lines::change_case(
            &self.model,
            &self.word_separators(),
            &self.cursors.selections(),
            case,
            locale,
        );
        self.run_edits_between_stops(edits)
    }

    /// `insertLineBefore` and `insertLineAfter`: one undo stop, before the edit.
    fn insert_line(&mut self, before: bool) -> Result<Changes, EditError> {
        let commands = self.indent_plans(|doc, cfg, selections| {
            selections
                .iter()
                .map(|s| {
                    let line = s.active.line;
                    if before && line == 1 {
                        let start = at(1, 1);
                        let newline = edit(Range::new(start, start), vec![b'\n' as u16]);
                        return Ok(Some(CommandPlan {
                            after: After::InsertedStart,
                            ..CommandPlan::replace(newline)
                        }));
                    }
                    let line = line - usize::from(before);
                    let end = at(line, max_column(doc.model, line));
                    let plan = crate::auto_indent::enter_plan(doc, cfg, Range::new(end, end))?;
                    Ok(Some(CommandPlan {
                        after: plan.after,
                        ..CommandPlan::replace(plan.edit)
                    }))
                })
                .collect()
        })?;
        self.model.push_stack_element();
        self.execute_commands(commands, true)
    }

    fn convert_indentation(&mut self, to_spaces: bool) -> Result<Changes, EditError> {
        let primary = self.cursors.selections()[0];
        let commands =
            move_lines::convert_indentation(&self.model, &self.config, primary, to_spaces);
        let changes = self.run_commands_between_stops(commands)?;
        self.update_model_options(UpdateOptions {
            insert_spaces: Some(to_spaces),
            ..UpdateOptions::default()
        });
        Ok(changes)
    }

    fn reindent(
        &mut self,
        edits: impl FnOnce(
            &mut crate::auto_indent::Doc,
            &crate::cursor::CursorConfig,
            &[Selection],
        ) -> Result<Vec<Edit>, String>,
    ) -> Result<Changes, EditError> {
        let edits = self.with_doc(edits)?;
        if edits.is_empty() {
            return Ok(Vec::new());
        }
        self.run_edits_between_stops(Edits {
            edits,
            cursors: None,
        })
    }

    fn delete_words(&mut self, kind: WordDelete) -> Result<Changes, EditError> {
        let separators = self.word_separators();
        let closed = self.auto_closed_characters();
        let commands = self.indent_plans(|doc, cfg, selections| {
            selections
                .iter()
                .map(|&s| {
                    let to_left = matches!(kind, WordDelete::Left { .. } | WordDelete::PartLeft);
                    let pair = to_left && is_auto_closing_pair_delete(doc, cfg, &[s], &closed)?;
                    let range = delete_word_range(&separators, doc.model, s, kind, pair);
                    Ok(Some(CommandPlan::replace(edit(range, Vec::new()))))
                })
                .collect()
        })?;
        self.run_commands_between_stops(commands)
    }

    /// `insertFinalNewLine`: a line break at the end of the document. Monaco has no action for it: its hosts run it
    /// when they save.
    pub fn insert_final_new_line(&mut self) -> Result<Changes, EditError> {
        let primary = self.cursors.selections()[0];
        let commands = lines::insert_final_new_line(&self.model, primary);
        self.execute_commands(commands, true)
    }

    /// Tells the contributions that Monaco creates before the first interaction that they exist now. The host calls it
    /// at its first idle time, and before it handles a mouse or keyboard event.
    pub fn contributions_ready(&mut self) {
        self.contrib.paste_ready = true;
    }

    /// Monaco's `onDidChangeConfiguration`: the host calls it after an editor option has changed its value.
    pub fn configuration_changed(&mut self) {
        self.paste_listener_changed();
    }

    /// Called when the options, the model or the language have changed.
    pub(crate) fn paste_listener_changed(&mut self) {
        self.contrib
            .update_paste_listener(self.config.auto_indent, self.attached);
    }

    /// Computes the tokens that Monaco's background tokenization has by the time of a paste, which `indent_pasted` reads
    /// afterwards.
    pub(crate) fn before_paste(&mut self) -> Result<(), EditError> {
        if !self.contrib.paste_listening {
            return Ok(());
        }
        self.with_doc(|doc, _, selections| {
            let last = selections.iter().map(|s| s.range().end.line).max();
            last.map_or(Ok(()), |line| doc.force(line))
        })
    }

    /// `AutoIndentOnPaste`: gives pasted lines their indentation. The host calls it after a paste by the user, with
    /// the range the text went to.
    pub fn indent_pasted(&mut self, range: Range) -> Result<Changes, EditError> {
        self.contributions_ready();
        if !self.contrib.paste_listening || self.cursors.selections().len() > 1 {
            return Ok(Vec::new());
        }
        let within_string = self.contrib.options.auto_indent_on_paste_within_string;
        let command = self.with_current_doc(|doc, cfg, selections| {
            move_lines::indent_pasted(doc, cfg, selections[0], range, within_string)
        })?;
        match command {
            Some(command) => self.run_commands_between_stops(vec![Some(command)]),
            None => Ok(Vec::new()),
        }
    }

    fn word_separators(&self) -> WordSeparators {
        WordSeparators::new(&self.config.word_separators)
            .with_segmenter(self.config.word_segmenter.clone())
    }

    // --- cursor undo -------------------------------------------------------------------------------------------

    fn cursor_undo(&mut self, undo: bool) {
        let contrib = &mut self.contrib;
        let from = if undo {
            &mut contrib.cursor_undo
        } else {
            &mut contrib.cursor_redo
        };
        let Some(step) = from.pop() else {
            return;
        };
        let current = CursorStep {
            selections: self.cursors.selections(),
            scroll: contrib.scroll,
        };
        if undo {
            contrib.cursor_redo.push(current);
        } else {
            contrib.cursor_undo.push(current);
        }
        contrib.in_cursor_undo = true;
        self.set_selections(&step.selections);
        self.contrib.in_cursor_undo = false;
        self.contrib.scroll_request = Some(step.scroll);
    }

    /// Reports the scroll position of the view (top, left), which `cursorUndo` restores.
    pub fn set_scroll_position(&mut self, top: f64, left: f64) {
        self.contrib.scroll = (top, left);
    }

    /// The scroll position that the last action asks for, once.
    pub fn take_scroll_request(&mut self) -> Option<(f64, f64)> {
        self.contrib.scroll_request.take()
    }

    // --- line selection ----------------------------------------------------------------------------------------

    fn expand_line_selection(&mut self, selections: &[Selection]) {
        self.model.push_stack_element();
        let last = self.model.line_count();
        let states: Vec<CursorState> = selections
            .iter()
            .map(|s| {
                let Range { start, end } = s.range();
                let active = if end.line == last {
                    at(last, max_column(&self.model, last))
                } else {
                    at(end.line + 1, 1)
                };
                CursorState::from_selection(Selection {
                    anchor: at(start.line, 1),
                    active,
                })
            })
            .collect();
        self.set_cursor_states(&states, Reason::Explicit);
    }

    // --- selection anchor --------------------------------------------------------------------------------------

    fn set_selection_anchor(&mut self, position: Position) {
        let old: Vec<u64> = self.contrib.anchor.take().into_iter().collect();
        let decoration = NewDecoration {
            range: Range::new(position, position),
            options: DecorationOptions {
                stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
                class_name: Some("selection-anchor".to_owned()),
                hover_message: Some("Selection Anchor".to_owned()),
                ..DecorationOptions::default()
            },
        };
        let ids = self
            .model
            .delta_decorations(self.owner_id, &old, &[decoration]);
        self.contrib.anchor = ids.first().copied();
        self.contrib.anchor_set = true;
    }

    /// The position of the anchor, when it is set and the decoration still exists.
    fn selection_anchor(&self) -> Option<Position> {
        let id = self.contrib.anchor.filter(|_| self.contrib.anchor_set)?;
        Some(self.model.decoration_range(id)?.start)
    }

    fn cancel_selection_anchor(&mut self) {
        if let Some(id) = self.contrib.anchor.take() {
            self.model.delta_decorations(self.owner_id, &[id], &[]);
            self.contrib.anchor_set = false;
        }
    }

    /// The context key `selectionAnchorSet`.
    pub fn is_selection_anchor_set(&self) -> bool {
        self.contrib.anchor_set
    }

    // --- several cursors ---------------------------------------------------------------------------------------

    fn cursors_at_line_ends(&mut self, selections: &[Selection]) {
        let mut carets = Vec::new();
        for s in selections.iter().filter(|s| !s.is_empty()) {
            let Range { start, end } = s.range();
            for line in start.line..end.line {
                carets.push(Selection::caret(at(line, max_column(&self.model, line))));
            }
            if end.column > 1 {
                carets.push(Selection::caret(end));
            }
        }
        if !carets.is_empty() {
            self.set_selections(&carets);
        }
    }

    /// The columns of `selection` on each of the lines.
    fn cursors_on_lines(&mut self, selection: Selection, lines: impl Iterator<Item = usize>) {
        let Range { start, end } = selection.range();
        let selections: Vec<Selection> = lines
            .map(|line| Selection {
                anchor: at(line, start.column),
                active: at(line, end.column),
            })
            .collect();
        self.set_selections(&selections);
    }

    fn focus_cursor(&mut self, next: bool) {
        if self.ensure_writable().is_err() {
            return;
        }
        self.model.push_stack_element();
        let mut states = self.cursors.states().to_vec();
        if next {
            states.rotate_left(1);
        } else {
            states.rotate_right(1);
        }
        self.set_cursor_states(&states, Reason::Explicit);
    }

    /// The range of the word at a position, by the editor's word separators.
    pub(crate) fn word_range(&self, position: Position) -> Option<Range> {
        let (start, end) = word_at_position(&self.word_separators(), &self.model, position)?;
        Some(Range::new(at(position.line, start), at(position.line, end)))
    }

    /// `MultiCursorSession.create`. The find widget owns the search when
    /// the text does not have the focus and the widget is revealed with a
    /// search string (`isFindWidgetSearch`).
    fn create_session(&self, text_focus: bool) -> Option<Session> {
        if self.find_widget_search(text_focus) {
            let state = &self.contrib.find;
            return Some(Session {
                text: state.search.clone(),
                whole_word: state.eff_whole_word(),
                match_case: state.eff_match_case(),
                disconnected: false,
                uses_find_options: true,
                current_match: None,
            });
        }
        let selections = self.cursors.selections();
        let primary = selections[0];
        let disconnected = selections.len() == 1 && primary.is_empty();
        let mode = self.contrib.options.selected_text_match_mode;
        let (whole_word, match_case, uses_find_options) = if disconnected {
            (true, true, true)
        } else if mode == MatchMode::FindOptions {
            (
                self.contrib.find.eff_whole_word(),
                self.contrib.find.eff_match_case(),
                true,
            )
        } else {
            (false, mode == MatchMode::CaseSensitive, false)
        };
        let current_match = if primary.is_empty() {
            Some(self.word_range(primary.active)?)
        } else {
            None
        };
        let mut text = self
            .model
            .value_in_range_units(current_match.unwrap_or(primary.range()));
        // Only the line breaks of the document: a CR on its own is a break too.
        remove_cr_before_lf(&mut text);
        Some(Session {
            text,
            whole_word,
            match_case,
            disconnected,
            uses_find_options,
            current_match,
        })
    }

    fn begin_session(&mut self, text_focus: bool) {
        if self.contrib.session.is_some() {
            return;
        }
        let Some(session) = self.create_session(text_focus) else {
            return;
        };
        // The session writes its search text to the find state, with
        // overrides when it is disconnected; any other change of the state
        // clears the overrides (`FindReplaceState.change`).
        let state = &mut self.contrib.find;
        let changed = state.search != session.text || session.disconnected;
        state.search.clone_from(&session.text);
        state.is_regex_override = session.disconnected.then_some(false);
        state.whole_word_override = session.disconnected.then_some(true);
        state.match_case_override = session.disconnected.then_some(true);
        state.preserve_case_override = None;
        let research = state.model_active && changed;
        self.contrib.session = Some(session);
        if research {
            self.find_research_state();
        }
        if changed {
            self.update_selection_highlights();
        }
    }

    fn end_session(&mut self) {
        // The find widget's state gets its options back, and the highlighter listens to it.
        if self.contrib.session.take().is_some_and(|s| s.disconnected) {
            let state = &mut self.contrib.find;
            state.is_regex_override = None;
            state.whole_word_override = None;
            state.match_case_override = None;
            state.preserve_case_override = None;
            if state.model_active {
                self.find_research_state();
            }
            self.update_selection_highlights();
        }
    }

    /// A change of the find toggles ends a session that uses them
    /// (`MultiCursorSelectionController._beginSessionIfNeeded`).
    pub(crate) fn end_session_on_find_toggle(&mut self) {
        if self
            .contrib
            .session
            .as_ref()
            .is_some_and(|s| s.uses_find_options)
        {
            self.end_session();
        }
    }

    /// The text of the editor lost the focus.
    pub fn text_blurred(&mut self) {
        self.contrib.text_focus = false;
        self.end_session();
    }

    /// The text of the editor got the focus.
    pub fn text_focused(&mut self) {
        self.contrib.text_focus = true;
        if self.contrib.options.selected_text_match_mode != MatchMode::FindOptions {
            self.end_session();
        }
    }

    fn search_params(&self, session: &Session) -> SearchParams {
        SearchParams {
            search_string: session.text.clone(),
            is_regex: false,
            match_case: session.match_case,
            word_separators: session
                .whole_word
                .then(|| self.config.word_separators.clone()),
        }
    }

    /// Places the cursors for the session, which goes on.
    fn set_session_selections(&mut self, selections: &[Selection]) {
        self.contrib.in_session = true;
        self.set_selections(selections);
        self.contrib.in_session = false;
    }

    /// `addSelectionTo…FindMatch` with `add`, and `moveSelectionTo…FindMatch` without it.
    fn select_match(&mut self, next: bool, add: bool, text_focus: bool) {
        let mut selections = self.cursors.selections();
        if next && add && self.contrib.session.is_none() && selections.len() > 1 {
            let match_case = if self.find_widget_search(text_focus) {
                self.contrib.find.eff_match_case()
            } else if self.contrib.options.selected_text_match_mode == MatchMode::FindOptions {
                self.contrib.find.eff_match_case()
            } else {
                self.contrib.options.selected_text_match_mode == MatchMode::CaseSensitive
            };
            if !self.same_text(&selections, match_case) {
                // Every caret takes its word, and a later command goes on from there.
                for s in selections.iter_mut().filter(|s| s.is_empty()) {
                    if let Some(word) = self.word_range(s.active) {
                        *s = selection_of(word);
                    }
                }
                self.set_selections(&selections);
                return;
            }
        }
        self.begin_session(text_focus);
        let Some(session) = self.contrib.session.as_mut() else {
            return;
        };
        let found = match session.current_match.take() {
            Some(word) => Some(word),
            None => {
                let session = session.clone();
                let params = self.search_params(&session);
                let last = selections[selections.len() - 1].range();
                let found = if next {
                    find_next_match(&self.model, &params, last.end, false)
                } else {
                    find_previous_match(&self.model, &params, last.start, false)
                };
                found.map(|m| m.range)
            }
        };
        let Some(found) = found else {
            return;
        };
        if !add {
            selections.pop();
        }
        selections.push(selection_of(found));
        self.set_session_selections(&selections);
    }

    /// `selectAll` of `MultiCursorSelectionController`. The match at the primary cursor stays the primary one.
    fn select_all_matches(&mut self, text_focus: bool) {
        // A revealed regex search is selected as it is, scope included.
        let allow_regex = self.contrib.options.selected_text_match_mode
            == MatchMode::FindOptions
            || !text_focus;
        let state = &self.contrib.find;
        if allow_regex && state.revealed && !state.search.is_empty() && state.eff_is_regex() {
            let params = SearchParams {
                search_string: state.search.clone(),
                is_regex: true,
                match_case: state.eff_match_case(),
                word_separators: state
                    .eff_whole_word()
                    .then(|| self.config.word_separators.clone()),
            };
            let scope = state.search_scope.clone();
            let mut matches: Vec<Range> =
                find_matches(&self.model, &params, scope, false, SELECT_ALL_LIMIT)
                    .into_iter()
                    .map(|m| m.range)
                    .collect();
            if matches.is_empty() {
                return;
            }
            let primary = self.cursors.selections()[0].range();
            if let Some(i) = matches.iter().position(|&m| intersect(m, primary)) {
                matches.swap(0, i);
            }
            let selections: Vec<Selection> = matches.into_iter().map(selection_of).collect();
            self.set_selections(&selections);
            return;
        }
        self.begin_session(text_focus);
        let Some(session) = self.contrib.session.clone() else {
            return;
        };
        let params = self.search_params(&session);
        let scope = self.contrib.find.search_scope.clone();
        let mut matches: Vec<Range> =
            find_matches(&self.model, &params, scope, false, SELECT_ALL_LIMIT)
                .into_iter()
                .map(|m| m.range)
                .collect();
        if matches.is_empty() {
            return;
        }
        let primary = self.cursors.selections()[0].range();
        if let Some(i) = matches.iter().position(|&m| intersect(m, primary)) {
            matches.swap(0, i);
        }
        let selections: Vec<Selection> = matches.into_iter().map(selection_of).collect();
        self.set_session_selections(&selections);
    }

    /// `modelRangesContainSameText`.
    fn same_text(&self, selections: &[Selection], match_case: bool) -> bool {
        let text = |s: &Selection| {
            let text = self.model.value_in_range_units(s.range());
            if match_case {
                text
            } else {
                change_case_units(&text, str::to_lowercase)
            }
        };
        let first = text(&selections[0]);
        selections[1..]
            .iter()
            .all(|s| !s.is_empty() && text(s) == first)
    }

    // --- selection highlights ----------------------------------------------------------------------------------

    /// What the contributions do on `onDidChangeCursorSelection`, besides recording a cursor undo step.
    pub(crate) fn selection_changed(&mut self, reason: Reason) {
        if !self.contrib.highlight_later {
            self.highlight_selection(reason);
        }
        if !self.contrib.in_session {
            self.end_session();
        }
    }

    /// The host will call `highlight_selection` itself.
    pub fn highlight_later(&mut self) {
        self.contrib.highlight_later = true;
    }

    /// What the selection highlighter does on `onDidChangeCursorSelection`.
    pub fn highlight_selection(&mut self, reason: Reason) {
        if self.contrib.options.selection_highlight {
            if !self.cursors.selections()[0].is_empty() {
                self.update_selection_highlights();
            } else {
                if reason == Reason::Explicit {
                    self.contrib.highlight_timer = Some(HIGHLIGHT_DELAY);
                }
                self.clear_selection_highlights();
            }
        }
    }

    /// The options that the contributions read.
    pub fn contribution_options(&self) -> &ContributionOptions {
        &self.contrib.options
    }

    pub fn set_contribution_options(&mut self, options: ContributionOptions) {
        let old = std::mem::replace(&mut self.contrib.options, options);
        if old.selected_text_match_mode != self.contrib.options.selected_text_match_mode {
            self.contrib.highlight_timer = Some(0);
            self.end_session();
        }
    }

    /// The delay in milliseconds after which the host calls `update_selection_highlights`, once. A new delay replaces
    /// the one before.
    pub fn take_highlight_timer(&mut self) -> Option<u32> {
        self.contrib.highlight_timer.take()
    }

    fn clear_selection_highlights(&mut self) {
        self.contrib.highlighted = false;
        let old = std::mem::take(&mut self.contrib.highlights);
        if !old.is_empty() {
            self.model.delta_decorations(self.owner_id, &old, &[]);
        }
    }

    /// `SelectionHighlighter._createState`: the search that finds the other occurrences of the selected text.
    fn highlight_session(&self) -> Option<Session> {
        let options = &self.contrib.options;
        if !options.selection_highlight {
            return None;
        }
        let selections = self.cursors.selections();
        let primary = selections[0].range();
        if !options.selection_highlight_multiline && primary.start.line != primary.end.line {
            return None;
        }
        let session = match &self.contrib.session {
            Some(session) => session.clone(),
            None if selections.len() > 1 && !self.same_text(&selections, self.contrib.find.eff_match_case()) => return None,
            None => self.create_session(self.contrib.text_focus)?,
        };
        let max_length = options.selection_highlight_max_length;
        let blank = session
            .text
            .iter()
            .all(|&u| u == b' ' as u16 || u == b'\t' as u16);
        if session.current_match.is_some()
            || (blank && !session.text.is_empty())
            || (max_length > 0 && session.text.len() > max_length)
        {
            return None;
        }
        // The find widget already shows these matches.
        let state = &self.contrib.find;
        if state.revealed && !state.eff_is_regex() {
            let fold = |text: &[u16]| {
                if state.eff_match_case() {
                    text.to_vec()
                } else {
                    change_case_units(text, str::to_lowercase)
                }
            };
            if fold(&state.search) == fold(&session.text)
                && session.match_case == state.eff_match_case()
                && session.whole_word == state.eff_whole_word()
            {
                return None;
            }
        }
        Some(session)
    }

    /// `SelectionHighlighter._update`: marks the other occurrences of the selected text.
    pub fn update_selection_highlights(&mut self) {
        let Some(session) = self.highlight_session() else {
            self.clear_selection_highlights();
            return;
        };
        self.contrib.highlighted = true;
        if self.model.is_too_large_for_tokenization() {
            return;
        }
        let params = self.search_params(&session);
        let mut matches: Vec<Range> =
            find_matches(&self.model, &params, None, false, HIGHLIGHT_LIMIT)
                .into_iter()
                .map(|m| m.range)
                .collect();
        matches.sort_by_key(|r| (r.start, r.end));
        let mut selections: Vec<Range> = self
            .cursors
            .selections()
            .iter()
            .map(Selection::range)
            .collect();
        selections.sort_by_key(|r| (r.start, r.end));
        let mut rest = selections.into_iter().peekable();
        matches.retain(|found| {
            let key = |r: &Range| (r.start, r.end);
            while rest.next_if(|s| key(s) < key(found)).is_some() {}
            match rest.peek() {
                None => true,
                // The selection is this match.
                Some(s) if s == found => {
                    rest.next();
                    false
                }
                // `Range.areIntersecting`, for which touching ranges are apart.
                Some(s) => s.is_empty() || found.end <= s.start,
            }
        });
        let options = highlight_options(self.contrib.options.occurrences_highlight);
        let decorations: Vec<NewDecoration> = matches
            .into_iter()
            .map(|range| NewDecoration {
                range,
                options: options.clone(),
            })
            .collect();
        let old = std::mem::take(&mut self.contrib.highlights);
        if old.is_empty() && decorations.is_empty() {
            return;
        }
        self.contrib.highlights = self
            .model
            .delta_decorations(self.owner_id, &old, &decorations);
    }
}

/// `getSelectionHighlightDecorationOptions`. Monaco finds the occurrences of a word in every language, so its
/// `hasSemanticHighlights` only depends on the option.
fn highlight_options(has_semantic_highlights: bool) -> DecorationOptions {
    if has_semantic_highlights {
        return DecorationOptions {
            description: Some("selection-highlight".to_owned()),
            stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
            class_name: Some("selectionHighlight".to_owned()),
            ..DecorationOptions::default()
        };
    }
    let overview = "editorOverviewRuler.selectionHighlightForeground".to_owned();
    let minimap = "minimap.selectionOccurrenceHighlight".to_owned();
    DecorationOptions {
        description: Some("selection-highlight-overview".to_owned()),
        stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
        class_name: Some("selectionHighlight".to_owned()),
        overview_ruler: Some(OverviewRulerOptions {
            color: overview.clone(),
            dark_color: overview.clone(),
            position: 2,
        }),
        overview_ruler_color: Some(overview),
        minimap: Some(MinimapOptions {
            color: minimap.clone(),
            dark_color: minimap,
            position: Some(1),
            ..MinimapOptions::default()
        }),
        minimap_position: Some(1),
        ..DecorationOptions::default()
    }
}

/// `text.replace(/\r\n/g, '\n')`.
fn remove_cr_before_lf(text: &mut Vec<u16>) {
    let mut units = std::mem::take(text).into_iter().peekable();
    while let Some(unit) = units.next() {
        if unit != b'\r' as u16 || units.peek() != Some(&(b'\n' as u16)) {
            text.push(unit);
        }
    }
}

/// The ids of the actions that edit.
const EDIT_ACTIONS: &[&str] = &[
    "deleteAllLeft",
    "deleteAllRight",
    "deleteInsideWord",
    "deleteWordEndLeft",
    "deleteWordEndRight",
    "deleteWordLeft",
    "deleteWordPartLeft",
    "deleteWordPartRight",
    "deleteWordRight",
    "deleteWordStartLeft",
    "deleteWordStartRight",
    "editor.action.copyLinesDownAction",
    "editor.action.copyLinesUpAction",
    "editor.action.deleteLines",
    "editor.action.duplicateSelection",
    "editor.action.indentLines",
    "editor.action.indentationToSpaces",
    "editor.action.indentationToTabs",
    "editor.action.insertLineAfter",
    "editor.action.insertLineBefore",
    "editor.action.joinLines",
    "editor.action.moveCarretLeftAction",
    "editor.action.moveCarretRightAction",
    "editor.action.moveLinesDownAction",
    "editor.action.moveLinesUpAction",
    "editor.action.outdentLines",
    "editor.action.reindentlines",
    "editor.action.reindentselectedlines",
    "editor.action.removeDuplicateLines",
    "editor.action.reverseLines",
    "editor.action.sortLinesAscending",
    "editor.action.sortLinesDescending",
    "editor.action.transformToCamelcase",
    "editor.action.transformToKebabcase",
    "editor.action.transformToLowercase",
    "editor.action.transformToPascalcase",
    "editor.action.transformToSnakecase",
    "editor.action.transformToTitlecase",
    "editor.action.transformToUppercase",
    "editor.action.transpose",
    "editor.action.transposeLetters",
    "editor.action.trimTrailingWhitespace",
];

fn is_edit_action(id: &str) -> bool {
    EDIT_ACTIONS.contains(&id)
}
