//! Monaco's find and replace contribution (`editor/contrib/find/browser`):
//! `findState.js`, `findModel.js`, `findDecorations.js`, `findController.js`
//! and `replacePattern.js` / `replaceAllCommand.js`, ported to the core.
//! The widget DOM is in `crates/rustaco-wasm/src/find_widget.rs`; the shell
//! (`web/rustaco.js`) owns focus, timers, history and the persisted options,
//! as Monaco's services do.
//!
//! The state lives in `Contributions` (actions.rs), next to the multi-cursor
//! session and the selection highlighter that read it. Decorations are model
//! decorations with Monaco's descriptions, classes, overview-ruler and
//! minimap options, so they are observable through `getAllDecorations` and
//! drawn by the view like any other decoration.

use crate::decorations::{DecorationOptions, MinimapOptions, NewDecoration, OverviewRulerOptions};
use crate::edit_ops::CommandPlan;
use crate::editor::Editor;
use crate::indent::tracked_stickiness;
use crate::js_regex::Regex;
use crate::lines::at;
use crate::model::{ContentChange, Edit, EditError, Eol};
use crate::position::{Position, Range, Selection};
use crate::text_search::{find_matches, find_next_match, find_previous_match, SearchParams};
use crate::tracking::{Stickiness, TrackedRange};

/// `MATCHES_LIMIT` of `findModel.js`.
pub const MATCHES_LIMIT: usize = 19999;
/// `SEARCH_STRING_MAX_LENGTH` of `findController.js`.
const SEARCH_STRING_MAX_LENGTH: usize = 524288;
/// `Constants.MAX_SAFE_SMALL_INTEGER`.
const SELECT_ALL_LIMIT: usize = 1 << 30;

/// The `seedSearchStringFromSelection` find option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SeedMode {
    Never,
    #[default]
    Always,
    Selection,
}

/// The `autoFindInSelection` find option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoScope {
    #[default]
    Never,
    Always,
    Multiline,
}

/// The editor's `find` option (`EditorFind` in `editorOptions.js`), as far as
/// the contribution reads it. `globalFindClipboard` is macOS-only and needs
/// the clipboard service, so it is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindOptions {
    pub cursor_move_on_type: bool,
    pub find_on_type: bool,
    pub seed_search_string_from_selection: SeedMode,
    pub auto_find_in_selection: AutoScope,
    pub add_extra_space_on_top: bool,
    pub loop_: bool,
    pub close_on_result: bool,
    pub history: bool,
    pub replace_history: bool,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            cursor_move_on_type: true,
            find_on_type: true,
            seed_search_string_from_selection: SeedMode::Always,
            auto_find_in_selection: AutoScope::Never,
            add_extra_space_on_top: true,
            loop_: true,
            close_on_result: false,
            history: true,
            replace_history: true,
        }
    }
}

/// `FindReplaceState`: the search and replace strings, the toggles with their
/// overrides, the scope, and what the last research found. The decoration
/// ids are `FindDecorations`'.
#[derive(Debug, Clone)]
pub struct FindState {
    pub search: Vec<u16>,
    pub replace: Vec<u16>,
    pub revealed: bool,
    pub replace_revealed: bool,
    pub is_regex: bool,
    pub whole_word: bool,
    pub match_case: bool,
    pub preserve_case: bool,
    /// `FindOptionOverride`: set by a multi-cursor session that is
    /// disconnected from the find controller, cleared by any other change.
    pub is_regex_override: Option<bool>,
    pub whole_word_override: Option<bool>,
    pub match_case_override: Option<bool>,
    pub preserve_case_override: Option<bool>,
    pub search_scope: Option<Vec<Range>>,
    pub matches_position: usize,
    pub matches_count: usize,
    pub current_match: Option<Range>,
    pub loop_: bool,
    /// Whether a find model is bound to the editor model (the widget is
    /// revealed and a model is attached).
    pub model_active: bool,
    decorations: Vec<u64>,
    overview_decorations: Vec<u64>,
    scope_decorations: Vec<u64>,
    range_highlight: Option<u64>,
    highlighted: Option<u64>,
    start_position: Position,
    /// The editor height in pixels, for the overview-ruler approximation
    /// above 1000 matches. The host reports it.
    pub layout_height: f64,
}

impl Default for FindState {
    fn default() -> Self {
        Self {
            search: Vec::new(),
            replace: Vec::new(),
            revealed: false,
            replace_revealed: false,
            is_regex: false,
            whole_word: false,
            match_case: false,
            preserve_case: false,
            is_regex_override: None,
            whole_word_override: None,
            match_case_override: None,
            preserve_case_override: None,
            search_scope: None,
            matches_position: 0,
            matches_count: 0,
            current_match: None,
            loop_: true,
            model_active: false,
            decorations: Vec::new(),
            overview_decorations: Vec::new(),
            scope_decorations: Vec::new(),
            range_highlight: None,
            highlighted: None,
            start_position: Position::new(1, 1),
            layout_height: 0.0,
        }
    }
}

impl FindState {
    /// The effective toggles, with overrides applied.
    pub fn eff_is_regex(&self) -> bool {
        self.is_regex_override.unwrap_or(self.is_regex)
    }
    pub fn eff_whole_word(&self) -> bool {
        self.whole_word_override.unwrap_or(self.whole_word)
    }
    pub fn eff_match_case(&self) -> bool {
        self.match_case_override.unwrap_or(self.match_case)
    }
    pub fn eff_preserve_case(&self) -> bool {
        self.preserve_case_override.unwrap_or(self.preserve_case)
    }
    fn can_navigate_in_loop(&self) -> bool {
        self.loop_ || self.matches_count >= MATCHES_LIMIT
    }
    pub fn can_navigate_back(&self) -> bool {
        self.can_navigate_in_loop() || self.matches_position != 1
    }
    pub fn can_navigate_forward(&self) -> bool {
        self.can_navigate_in_loop() || self.matches_position < self.matches_count
    }
    /// The decoration ids are gone with the model they were in.
    pub(crate) fn model_changed(&mut self) {
        self.decorations.clear();
        self.overview_decorations.clear();
        self.scope_decorations.clear();
        self.range_highlight = None;
        self.highlighted = None;
        self.search_scope = None;
        self.model_active = false;
    }
}

/// What a find action asks the host to do besides changing the text and the
/// cursors: move the focus, reveal a range in the centre if it is outside
/// the viewport, flash the find options, or open the go-to-match input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FindFocus {
    #[default]
    None,
    FindInput,
    ReplaceInput,
    Editor,
}

#[derive(Debug, Clone, Default)]
pub struct FindOutcome {
    pub changes: Vec<ContentChange>,
    pub focus: FindFocus,
    pub reveal: Option<Range>,
    pub highlight_options: bool,
    /// `goToMatchFindAction` with matches: the host opens its input box.
    pub go_to_match: bool,
    /// `goToMatchFindAction` without matches: the host warns.
    pub no_matches_warning: bool,
    /// Replace one replaced the selection: the cursor state the replace
    /// command itself set (source `replace`), before research moved it.
    pub replace_selection: Option<Range>,
}

/// The payload of a find action: `findWithArgs`' argument object, the
/// go-to-match index, and what the host knows about the focus.
#[derive(Debug, Clone, Default)]
pub struct FindArgs {
    pub text_focus: bool,
    pub find_input_focused: bool,
    pub search_string: Option<Vec<u16>>,
    pub replace_string: Option<Vec<u16>>,
    pub is_regex: Option<bool>,
    pub match_whole_word: Option<bool>,
    pub is_case_sensitive: Option<bool>,
    pub preserve_case: Option<bool>,
    pub find_in_selection: bool,
    pub go_to_index: Option<i64>,
}

/// A change of the find state from the widget (`FindReplaceState.change`).
/// `None` leaves a field as it is.
#[derive(Debug, Clone, Default)]
pub struct FindChange {
    pub search: Option<Vec<u16>>,
    pub replace: Option<Vec<u16>>,
    pub is_regex: Option<bool>,
    pub whole_word: Option<bool>,
    pub match_case: Option<bool>,
    pub preserve_case: Option<bool>,
    /// `Some(None)` clears the scope.
    pub search_scope: Option<Option<Vec<Range>>>,
    pub replace_revealed: Option<bool>,
    pub move_cursor: bool,
}

fn selection_of(range: Range) -> Selection {
    Selection {
        anchor: range.start,
        active: range.end,
    }
}

/// `escapeRegExpCharacters`.
fn escape_regexp(s: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    for &c in s {
        if matches!(
            c,
            92 | 123 | 125 | 42 | 43 | 63 | 124 | 94 | 36 | 46 | 91 | 93 | 40 | 41
        ) {
            out.push(92);
        }
        out.push(c);
    }
    out
}

fn find_match_options(current: bool, overview: bool) -> DecorationOptions {
    let ruler = "editorOverviewRuler.findMatchForeground".to_owned();
    let minimap = "minimap.findMatchHighlight".to_owned();
    DecorationOptions {
        description: Some(
            if current {
                "current-find-match"
            } else if overview {
                "find-match"
            } else {
                "find-match-no-overview"
            }
            .to_owned(),
        ),
        stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
        z_index: if overview { if current { 13 } else { 10 } } else { 0 },
        class_name: Some(
            if current {
                "currentFindMatch"
            } else {
                "findMatch"
            }
            .to_owned(),
        ),
        inline_class_name: overview.then(|| {
            if current {
                "currentFindMatchInline"
            } else {
                "findMatchInline"
            }
            .to_owned()
        }),
        show_if_collapsed: true,
        overview_ruler: overview.then(|| OverviewRulerOptions {
            color: ruler.clone(),
            dark_color: ruler.clone(),
            position: 2,
        }),
        overview_ruler_color: overview.then_some(ruler),
        minimap: overview.then(|| MinimapOptions {
            color: minimap.clone(),
            dark_color: minimap,
            position: Some(1),
            ..MinimapOptions::default()
        }),
        minimap_position: overview.then_some(1),
        ..DecorationOptions::default()
    }
}

fn overview_only_options() -> DecorationOptions {
    let ruler = "editorOverviewRuler.findMatchForeground".to_owned();
    DecorationOptions {
        description: Some("find-match-only-overview".to_owned()),
        stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
        overview_ruler: Some(OverviewRulerOptions {
            color: ruler.clone(),
            dark_color: ruler.clone(),
            position: 2,
        }),
        overview_ruler_color: Some(ruler),
        ..DecorationOptions::default()
    }
}

fn range_highlight_options() -> DecorationOptions {
    DecorationOptions {
        description: Some("find-range-highlight".to_owned()),
        stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
        class_name: Some("rangeHighlight".to_owned()),
        is_whole_line: true,
        ..DecorationOptions::default()
    }
}

fn find_scope_options() -> DecorationOptions {
    DecorationOptions {
        description: Some("find-scope".to_owned()),
        class_name: Some("findScope".to_owned()),
        is_whole_line: true,
        ..DecorationOptions::default()
    }
}

impl Editor {
    pub fn find_state(&self) -> &FindState {
        &self.contrib.find
    }

    pub fn set_find_layout_height(&mut self, height: f64) {
        self.contrib.find.layout_height = height;
    }

    fn find_params(&self) -> SearchParams {
        let state = &self.contrib.find;
        SearchParams {
            search_string: state.search.clone(),
            is_regex: state.eff_is_regex(),
            match_case: state.eff_match_case(),
            word_separators: state
                .eff_whole_word()
                .then(|| self.config.word_separators.clone()),
        }
    }

    /// The scopes the decorations currently show, as ranges in the model
    /// (`FindDecorations.getFindScopes`).
    fn find_scopes(&self) -> Option<Vec<Range>> {
        let ids = &self.contrib.find.scope_decorations;
        if ids.is_empty() {
            return None;
        }
        let scopes: Vec<Range> = ids
            .iter()
            .filter_map(|&id| self.model.decoration_range(id))
            .collect();
        (!scopes.is_empty()).then_some(scopes)
    }

    fn find_scope(&self) -> Option<Range> {
        self.contrib
            .find
            .scope_decorations
            .first()
            .and_then(|&id| self.model.decoration_range(id))
    }

    /// `FindModelBoundToEditorModel._findMatches`.
    fn find_matches_scoped(
        &self,
        scopes: Option<Vec<Range>>,
        capture: bool,
        limit: usize,
    ) -> Vec<crate::text_search::FindMatch> {
        find_matches(&self.model, &self.find_params(), scopes, capture, limit)
    }

    /// `FindDecorations.set`: the match, overview, range-highlight and scope
    /// decorations of a research, in one deferred block.
    fn set_find_decorations(&mut self, matches: &[Range], scopes: Option<&[Range]>) {
        self.model.begin_decoration_changes();
        let approximate = matches.len() > 1000;
        let mut overview: Vec<NewDecoration> = Vec::new();
        if approximate {
            let line_count = self.model.line_count().max(1) as f64;
            let height = self.contrib.find.layout_height;
            let merge_delta = if height > 0.0 {
                (3.0 / (height / line_count)).ceil().max(2.0) as usize
            } else {
                usize::MAX
            };
            let mut prev_start = matches[0].start.line;
            let mut prev_end = matches[0].end.line;
            for range in &matches[1..] {
                if prev_end.saturating_add(merge_delta) >= range.start.line {
                    prev_end = prev_end.max(range.end.line);
                } else {
                    overview.push(NewDecoration {
                        range: Range::new(at(prev_start, 1), at(prev_end, 1)),
                        options: overview_only_options(),
                    });
                    prev_start = range.start.line;
                    prev_end = range.end.line;
                }
            }
            overview.push(NewDecoration {
                range: Range::new(at(prev_start, 1), at(prev_end, 1)),
                options: overview_only_options(),
            });
        }
        let options = find_match_options(false, !approximate);
        let decorations: Vec<NewDecoration> = matches
            .iter()
            .map(|&range| NewDecoration {
                range,
                options: options.clone(),
            })
            .collect();
        let old = std::mem::take(&mut self.contrib.find.decorations);
        self.contrib.find.decorations =
            self.model.delta_decorations(self.owner_id, &old, &decorations);
        let old = std::mem::take(&mut self.contrib.find.overview_decorations);
        self.contrib.find.overview_decorations =
            self.model.delta_decorations(self.owner_id, &old, &overview);
        if let Some(id) = self.contrib.find.range_highlight.take() {
            self.model.delta_decorations(self.owner_id, &[id], &[]);
        }
        self.contrib.find.highlighted = None;
        let old = std::mem::take(&mut self.contrib.find.scope_decorations);
        if !old.is_empty() {
            self.model.delta_decorations(self.owner_id, &old, &[]);
        }
        if let Some(scopes) = scopes {
            if !scopes.is_empty() {
                let decorations: Vec<NewDecoration> = scopes
                    .iter()
                    .map(|&range| NewDecoration {
                        range,
                        options: find_scope_options(),
                    })
                    .collect();
                self.contrib.find.scope_decorations =
                    self.model.delta_decorations(self.owner_id, &[], &decorations);
            }
        }
        self.model.end_decoration_changes();
    }

    /// `FindDecorations.setCurrentFindMatch`: marks one match current, with
    /// its whole-line range highlight, and answers its 1-based position.
    fn set_current_find_match(&mut self, next: Option<Range>) -> usize {
        let mut new_id = None;
        let mut position = 0;
        if let Some(next) = next {
            for (i, &id) in self.contrib.find.decorations.iter().enumerate() {
                if self.model.decoration_range(id) == Some(next) {
                    new_id = Some(id);
                    position = i + 1;
                    break;
                }
            }
        }
        if self.contrib.find.highlighted.is_some() || new_id.is_some() {
            self.model.begin_decoration_changes();
            if let Some(id) = self.contrib.find.highlighted.take() {
                self.model
                    .change_decoration_options(id, find_match_options(false, true));
            }
            if let Some(id) = new_id {
                self.contrib.find.highlighted = Some(id);
                self.model
                    .change_decoration_options(id, find_match_options(true, true));
            }
            if let Some(id) = self.contrib.find.range_highlight.take() {
                self.model.delta_decorations(self.owner_id, &[id], &[]);
            }
            if let Some(id) = new_id {
                if let Some(mut rng) = self.model.decoration_range(id) {
                    if rng.start.line != rng.end.line && rng.end.column == 1 {
                        let line = rng.end.line - 1;
                        rng.end = at(line, self.model.line_max_column(line).unwrap_or(1));
                    }
                    let ids = self.model.delta_decorations(
                        self.owner_id,
                        &[],
                        &[NewDecoration {
                            range: rng,
                            options: range_highlight_options(),
                        }],
                    );
                    self.contrib.find.range_highlight = ids.first().copied();
                }
            }
            self.model.end_decoration_changes();
        }
        position
    }

    /// `FindDecorations.getCurrentMatchesPosition`.
    fn current_matches_position(&mut self, desired: Range) -> usize {
        let candidates = self
            .model
            .decorations_in_range(desired, 0, false, false, false);
        for (id, _) in candidates {
            let description = self
                .model
                .decoration_options(id)
                .and_then(|o| o.description.as_deref());
            if matches!(
                description,
                Some("find-match" | "find-match-no-overview" | "current-find-match")
            ) {
                return self
                    .contrib
                    .find
                    .decorations
                    .iter()
                    .position(|&d| d == id)
                    .map_or(1, |i| i + 1);
            }
        }
        0
    }

    fn change_match_info(&mut self, position: usize, count: usize, current: Option<Option<Range>>) {
        let state = &mut self.contrib.find;
        let mut position = position;
        if count == 0 {
            position = 0;
        }
        if position > count {
            position = count;
        }
        state.matches_position = position;
        state.matches_count = count;
        if let Some(current) = current {
            state.current_match = current;
        }
    }

    /// `FindModelBoundToEditorModel.research`. `new_scope` is
    /// `Some(scope)` when the state change carried a scope (which may be
    /// `None` to clear it); without it the scope decorations decide.
    fn find_research(
        &mut self,
        move_cursor: bool,
        new_scope: Option<Option<Vec<Range>>>,
        outcome: &mut FindOutcome,
    ) {
        if !self.contrib.find.model_active {
            return;
        }
        let mut scopes = match new_scope {
            Some(scope) => scope,
            None => self.find_scopes(),
        };
        if let Some(list) = &mut scopes {
            for scope in list.iter_mut() {
                if scope.start.line != scope.end.line {
                    let mut end_line = scope.end.line;
                    if scope.end.column == 1 {
                        end_line -= 1;
                    }
                    *scope = Range::new(
                        at(scope.start.line, 1),
                        at(end_line, self.model.line_max_column(end_line).unwrap_or(1)),
                    );
                }
            }
        }
        let matches: Vec<Range> = self
            .find_matches_scoped(scopes.clone(), false, MATCHES_LIMIT)
            .into_iter()
            .map(|m| m.range)
            .collect();
        self.set_find_decorations(&matches, scopes.as_deref());
        let selection = self.cursors.selections()[0].range();
        let mut position = self.current_matches_position(selection);
        if position == 0 && !matches.is_empty() {
            // The nearest match at or after the selection, 1-based; the
            // match before it when the selection is past every match start
            // is not counted (Monaco's arithmetic gives 0 there only when
            // the first match starts after the selection).
            // `findFirstIdxMonotonousOrArrLen` over compareRangesUsingStarts:
            // the first match starting at or after the selection. Monaco's
            // arithmetic (`index > 0 ? index : 0`, the index 0-based and the
            // position 1-based) keeps 0 ('?') when the selection is before
            // the first match, and gives the count when it is past the last.
            let after = matches
                .iter()
                .position(|r| (r.start, r.end) >= (selection.start, selection.end))
                .unwrap_or(matches.len());
            position = after;
        }
        let count = self.contrib.find.decorations.len();
        self.change_match_info(position, count, None);
        if move_cursor && self.contrib.options.find.cursor_move_on_type {
            let start = self.contrib.find.start_position;
            self.move_to_next_match(start, outcome);
        }
    }

    /// `FindModelBoundToEditorModel._setCurrentFindMatch`.
    fn set_current_match(&mut self, range: Range, outcome: &mut FindOutcome) {
        let position = self.set_current_find_match(Some(range));
        let count = self.contrib.find.decorations.len();
        self.change_match_info(position, count, Some(Some(range)));
        self.set_selections(&[selection_of(range)]);
        outcome.reveal = Some(range);
    }

    fn match_before_position(&self, position: Position) -> Option<Range> {
        let ids = &self.contrib.find.decorations;
        if ids.is_empty() {
            return None;
        }
        for &id in ids.iter().rev() {
            let Some(r) = self.model.decoration_range(id) else {
                continue;
            };
            if r.end > position {
                continue;
            }
            return Some(r);
        }
        self.model.decoration_range(ids[ids.len() - 1])
    }

    fn match_after_position(&self, position: Position) -> Option<Range> {
        let ids = &self.contrib.find.decorations;
        if ids.is_empty() {
            return None;
        }
        for &id in ids {
            let Some(r) = self.model.decoration_range(id) else {
                continue;
            };
            if r.start < position {
                continue;
            }
            return Some(r);
        }
        self.model.decoration_range(ids[0])
    }

    fn prev_search_position(&self, before: Position) -> Position {
        let state = &self.contrib.find;
        let line_stops = state.eff_is_regex()
            && (state.search.contains(&(b'^' as u16)) || state.search.contains(&(b'$' as u16)));
        let (mut line, mut column) = (before.line, before.column);
        if line_stops || column == 1 {
            line = if line == 1 {
                self.model.line_count()
            } else {
                line - 1
            };
            column = self.model.line_max_column(line).unwrap_or(1);
        } else {
            column -= 1;
        }
        at(line, column)
    }

    fn next_search_position(&self, after: Position) -> Position {
        let state = &self.contrib.find;
        let line_stops = state.eff_is_regex()
            && (state.search.contains(&(b'^' as u16)) || state.search.contains(&(b'$' as u16)));
        let (mut line, mut column) = (after.line, after.column);
        if line_stops || column == self.model.line_max_column(line).unwrap_or(1) {
            line = if line == self.model.line_count() {
                1
            } else {
                line + 1
            };
            column = 1;
        } else {
            column += 1;
        }
        at(line, column)
    }

    fn cannot_find(&mut self, outcome: &mut FindOutcome) -> bool {
        if self.contrib.find.matches_count == 0 {
            if let Some(scope) = self.find_scope() {
                outcome.reveal = Some(scope);
            }
            return true;
        }
        false
    }

    /// `_moveToPrevMatch`.
    fn move_to_prev_match(&mut self, before: Position, outcome: &mut FindOutcome) {
        self.move_to_prev_match_inner(before, false, outcome);
    }

    fn move_to_prev_match_inner(
        &mut self,
        mut before: Position,
        recursed: bool,
        outcome: &mut FindOutcome,
    ) {
        if !self.contrib.find.can_navigate_back() {
            if let Some(range) = self.match_after_position(before) {
                self.set_current_match(range, outcome);
            }
            return;
        }
        if self.contrib.find.decorations.len() < MATCHES_LIMIT {
            let mut prev = self.match_before_position(before);
            if let Some(r) = prev {
                if r.is_empty() && r.start == before {
                    before = self.prev_search_position(before);
                    prev = self.match_before_position(before);
                }
            }
            if let Some(range) = prev {
                self.set_current_match(range, outcome);
            }
            return;
        }
        if self.cannot_find(outcome) {
            return;
        }
        let search_range = self.find_scope().unwrap_or_else(|| self.model.full_range());
        if search_range.end < before {
            before = search_range.end;
        }
        if before < search_range.start {
            before = search_range.end;
        }
        let params = self.find_params();
        let mut position = before;
        let mut prev = find_previous_match(&self.model, &params, position, false);
        if let Some(m) = &prev {
            if m.range.is_empty() && m.range.start == position {
                position = self.prev_search_position(position);
                prev = find_previous_match(&self.model, &params, position, false);
            }
        }
        let Some(prev) = prev else { return };
        if !recursed && !(search_range.start <= prev.range.start && prev.range.end <= search_range.end)
        {
            self.move_to_prev_match_inner(prev.range.start, true, outcome);
            return;
        }
        self.set_current_match(prev.range, outcome);
    }

    /// `_moveToNextMatch`.
    fn move_to_next_match(&mut self, after: Position, outcome: &mut FindOutcome) {
        if !self.contrib.find.can_navigate_forward() {
            if let Some(range) = self.match_before_position(after) {
                self.set_current_match(range, outcome);
            }
            return;
        }
        if self.contrib.find.decorations.len() < MATCHES_LIMIT {
            let mut after = after;
            let mut next = self.match_after_position(after);
            if let Some(r) = next {
                if r.is_empty() && r.start == after {
                    after = self.next_search_position(after);
                    next = self.match_after_position(after);
                }
            }
            if let Some(range) = next {
                self.set_current_match(range, outcome);
            }
            return;
        }
        if let Some(m) = self.get_next_match(after, false, true, outcome) {
            self.set_current_match(m.range, outcome);
        }
    }

    /// `_getNextMatch`.
    fn get_next_match(
        &mut self,
        after: Position,
        capture: bool,
        force_move: bool,
        outcome: &mut FindOutcome,
    ) -> Option<crate::text_search::FindMatch> {
        self.get_next_match_inner(after, capture, force_move, false, outcome)
    }

    fn get_next_match_inner(
        &mut self,
        mut after: Position,
        capture: bool,
        force_move: bool,
        recursed: bool,
        outcome: &mut FindOutcome,
    ) -> Option<crate::text_search::FindMatch> {
        if self.cannot_find(outcome) {
            return None;
        }
        let search_range = self.find_scope().unwrap_or_else(|| self.model.full_range());
        if search_range.end < after {
            after = search_range.start;
        }
        if after < search_range.start {
            after = search_range.start;
        }
        let params = self.find_params();
        let mut position = after;
        let mut next = find_next_match(&self.model, &params, position, capture);
        if force_move {
            if let Some(m) = &next {
                if m.range.is_empty() && m.range.start == position {
                    position = self.next_search_position(position);
                    next = find_next_match(&self.model, &params, position, capture);
                }
            }
        }
        let next = next?;
        if !recursed && !(search_range.start <= next.range.start && next.range.end <= search_range.end)
        {
            return self.get_next_match_inner(next.range.end, capture, force_move, true, outcome);
        }
        Some(next)
    }

    /// `FindModelBoundToEditorModel.replace`.
    fn find_replace_one(&mut self, outcome: &mut FindOutcome) -> Result<(), EditError> {
        if self.contrib.find.matches_count == 0 || self.ensure_writable().is_err() {
            return Ok(());
        }
        let pattern = replace_pattern(&self.contrib.find);
        let selection = self.cursors.selections()[0].range();
        let Some(next) = self.get_next_match(selection.start, true, false, outcome) else {
            return Ok(());
        };
        if selection == next.range {
            let text = pattern.build(next.matches.as_deref(), self.contrib.find.eff_preserve_case());
            let plan = CommandPlan::replace(Edit {
                range: selection,
                text: text.clone(),
                auto_whitespace: false,
                force_move_markers: false,
            });
            outcome.changes = self.execute_between_undo_stops(vec![Some(plan)])?;
            let mut end = selection.start;
            for unit in &text {
                if *unit == b'\n' as u16 {
                    end = at(end.line + 1, 1);
                } else {
                    end.column += 1;
                }
            }
            outcome.replace_selection = Some(Range::new(end, end));
            self.collapse_to_primary();
            self.contrib.find.start_position =
                at(selection.start.line, selection.start.column + text.len());
            self.set_current_find_match(None);
            self.find_research(true, None, outcome);
        } else {
            let position = self.cursors.selections()[0].active;
            self.contrib.find.start_position = position;
            self.set_current_find_match(None);
            self.set_current_match(next.range, outcome);
        }
        Ok(())
    }

    /// A command Monaco runs once (`executeCommand`) leaves one cursor: the
    /// first plan's. The undo stack records that cursor too.
    fn collapse_to_primary(&mut self) {
        let selections = self.cursors.selections();
        if selections.len() > 1 {
            self.model.set_cursor_after(&selections[..1]);
            self.set_selections(&selections[..1]);
        }
    }

    /// `FindModelBoundToEditorModel.replaceAll`.
    fn find_replace_all(&mut self, outcome: &mut FindOutcome) -> Result<(), EditError> {
        if self.contrib.find.matches_count == 0 || self.ensure_writable().is_err() {
            return Ok(());
        }
        let scopes = self.find_scopes();
        if scopes.is_none() && self.contrib.find.matches_count >= MATCHES_LIMIT {
            self.large_replace_all(outcome)?;
        } else {
            self.regular_replace_all(scopes, outcome)?;
        }
        self.find_research(false, None, outcome);
        Ok(())
    }

    fn regular_replace_all(
        &mut self,
        scopes: Option<Vec<Range>>,
        outcome: &mut FindOutcome,
    ) -> Result<(), EditError> {
        let pattern = replace_pattern(&self.contrib.find);
        let capture = pattern.has_patterns() || self.contrib.find.eff_preserve_case();
        let matches = self.find_matches_scoped(scopes, capture, SELECT_ALL_LIMIT);
        let preserve = self.contrib.find.eff_preserve_case();
        let mut ops: Vec<(Range, Vec<u16>)> = matches
            .iter()
            .map(|m| (m.range, pattern.build(m.matches.as_deref(), preserve)))
            .collect();
        ops.sort_by_key(|(r, _)| (r.start, r.end));
        // `ReplaceAllCommand`: touching operations merge.
        let mut merged: Vec<(Range, Vec<u16>)> = Vec::new();
        for (range, text) in ops {
            match merged.last_mut() {
                Some((prev_range, prev_text)) if prev_range.end == range.start => {
                    *prev_range = Range::new(prev_range.start, range.end);
                    prev_text.extend(text);
                }
                _ => merged.push((range, text)),
            }
        }
        let edits: Vec<Edit> = merged
            .into_iter()
            .map(|(range, text)| Edit {
                range,
                text,
                auto_whitespace: false,
                force_move_markers: false,
            })
            .collect();
        self.execute_tracked_selection(edits, outcome)
    }

    /// `_largeReplaceAll`: a regex replace over the whole text joined with
    /// LF. Whole-word is not part of the regex, as in Monaco.
    fn large_replace_all(&mut self, outcome: &mut FindOutcome) -> Result<(), EditError> {
        let state = &self.contrib.find;
        if state.search.is_empty() {
            return Ok(());
        }
        let source = if state.eff_is_regex() {
            state.search.clone()
        } else {
            escape_regexp(&state.search)
        };
        let mut flags = String::from("mu");
        if !state.eff_match_case() {
            flags.push('i');
        }
        let Ok(regex) = Regex::new(&source, &flags) else {
            return Ok(());
        };
        let pattern = replace_pattern(state);
        let preserve = state.eff_preserve_case();
        let full = self.model.full_range();
        let text = self.model.value_in_range_with_eol(full, Some(Eol::Lf));
        let mut result: Vec<u16> = Vec::with_capacity(text.len());
        let mut last = 0usize;
        let mut at = 0usize;
        while at <= text.len() {
            let Some(m) = regex.exec(&text, at) else {
                break;
            };
            result.extend_from_slice(&text[last..m.start]);
            let matches: Vec<Option<Vec<u16>>> = std::iter::once(Some(
                text[m.start..m.end].to_vec(),
            ))
            .chain(
                m.groups
                    .iter()
                    .map(|g| g.map(|(s, e)| text[s..e].to_vec())),
            )
            .collect();
            result.extend(pattern.build(Some(&matches), preserve));
            last = m.end;
            at = if m.end == m.start {
                // An empty match advances by one code point.
                let step = if m.end < text.len()
                    && (0xD800..0xDC00).contains(&text[m.end])
                    && m.end + 1 < text.len()
                    && (0xDC00..0xE000).contains(&text[m.end + 1])
                {
                    2
                } else {
                    1
                };
                m.end + step
            } else {
                m.end
            };
            if m.end == text.len() && m.start == m.end {
                break;
            }
        }
        result.extend_from_slice(&text[last..]);
        self.execute_tracked_selection(
            vec![Edit {
                range: full,
                text: result,
                auto_whitespace: false,
                force_move_markers: false,
            }],
            outcome,
        )
    }

    /// `pushUndoStop`, a command whose cursor is the tracked primary
    /// selection, `pushUndoStop` (`_executeEditorCommand`).
    fn execute_tracked_selection(
        &mut self,
        edits: Vec<Edit>,
        outcome: &mut FindOutcome,
    ) -> Result<(), EditError> {
        let selection = self.cursors.selections()[0];
        let range = selection.range();
        let mut tracked = TrackedRange::new(
            self.model.offset_at(range.start),
            self.model.offset_at(range.end),
            tracked_stickiness(&self.model, selection),
        );
        self.model.push_stack_element();
        let changes = self.execute_edits(&edits, None, true)?;
        self.model.push_stack_element();
        for (change, &force) in changes.iter().zip(self.model.applied_forces()) {
            tracked.accept_replace(
                change.range_offset,
                change.range_length,
                change.text.len(),
                force,
            );
        }
        let start = self.model.position_at(tracked.start);
        let end = self.model.position_at(tracked.end);
        let selection = Selection::directed(start, end, selection.is_ltr());
        self.model.set_cursor_after(&[selection]);
        self.set_selections(&[selection]);
        outcome.changes = changes;
        Ok(())
    }

    /// `FindModelBoundToEditorModel.selectAllMatches`.
    fn find_select_all_matches(&mut self, outcome: &mut FindOutcome) {
        if self.contrib.find.matches_count == 0 {
            return;
        }
        let scopes = self.find_scopes();
        let matches = self.find_matches_scoped(scopes, false, SELECT_ALL_LIMIT);
        let mut selections: Vec<Selection> =
            matches.into_iter().map(|m| selection_of(m.range)).collect();
        let primary = self.cursors.selections()[0].range();
        if let Some(i) = selections.iter().position(|s| s.range() == primary) {
            let primary = selections.remove(i);
            selections.insert(0, primary);
        }
        if !selections.is_empty() {
            self.set_selections(&selections);
        }
        outcome.focus = FindFocus::Editor;
    }

    /// `getSelectionSearchString`.
    fn selection_search_string(
        &self,
        multiple: bool,
        from_non_empty_only: bool,
    ) -> Option<Vec<u16>> {
        let selection = self.cursors.selections()[0].range();
        if (selection.start.line == selection.end.line) || multiple {
            if selection.is_empty() {
                if !from_non_empty_only {
                    let word = self.word_range(selection.start)?;
                    return Some(self.model.value_in_range_units(word));
                }
            } else if self.model.value_length_in_range(selection, None)
                < SEARCH_STRING_MAX_LENGTH
            {
                return Some(self.model.value_in_range_units(selection));
            }
        }
        None
    }

    /// `CommonFindController._start`, with the widget parts the host does.
    /// `seed` is `'single'`, `'multiple'` or `'none'`; `update_scope` is
    /// already resolved with `autoFindInSelection`.
    #[allow(clippy::too_many_arguments)]
    fn find_start(
        &mut self,
        force_replace: bool,
        seed: Option<bool>, // Some(multiple)
        seed_from_non_empty_only: bool,
        update_scope: bool,
        new_state: FindChange,
        outcome: &mut FindOutcome,
    ) {
        // `disposeModel` then a new model bound to the editor model.
        self.dispose_find_model();
        let mut change = new_state;
        if let Some(multiple) = seed {
            if let Some(text) = self.selection_search_string(multiple, seed_from_non_empty_only) {
                if !multiple && self.contrib.find.eff_is_regex() {
                    change.search = Some(escape_regexp(&text));
                } else {
                    change.search = Some(text);
                }
            }
        }
        if force_replace || change.replace_revealed == Some(true) {
            change.replace_revealed = Some(true);
        } else if !self.contrib.find.revealed {
            change.replace_revealed = Some(false);
        }
        if update_scope {
            let selections: Vec<Range> = self
                .cursors
                .selections()
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| s.range())
                .collect();
            if !selections.is_empty() {
                change.search_scope = Some(Some(selections));
            }
        }
        self.contrib.find.loop_ = self.contrib.options.find.loop_;
        self.contrib.find.revealed = true;
        self.contrib.find.model_active = true;
        self.contrib.find.start_position = self.cursors.selections()[0].active;
        self.apply_find_change(change, false, outcome);
        // The new find model researches on creation, with the state's scope.
        let scope = self.contrib.find.search_scope.clone();
        self.find_research(false, Some(scope), outcome);
    }

    fn dispose_find_model(&mut self) {
        if !self.contrib.find.model_active {
            return;
        }
        self.contrib.find.model_active = false;
        self.model.begin_decoration_changes();
        let mut ids = std::mem::take(&mut self.contrib.find.decorations);
        ids.extend(std::mem::take(&mut self.contrib.find.overview_decorations));
        ids.extend(std::mem::take(&mut self.contrib.find.scope_decorations));
        if let Some(id) = self.contrib.find.range_highlight.take() {
            ids.push(id);
        }
        self.contrib.find.highlighted = None;
        if !ids.is_empty() {
            self.model.delta_decorations(self.owner_id, &ids, &[]);
        }
        self.model.end_decoration_changes();
    }

    /// Applies a state change and researches when Monaco's find model would
    /// (`_onStateChanged`). Overrides are reset by any change that does not
    /// carry them, as `FindReplaceState.change` does.
    fn apply_find_change(
        &mut self,
        change: FindChange,
        research: bool,
        outcome: &mut FindOutcome,
    ) {
        let state = &mut self.contrib.find;
        let mut search_changed = false;
        if let Some(search) = &change.search {
            if state.search != *search {
                state.search = search.clone();
                search_changed = true;
            }
        }
        if let Some(replace) = &change.replace {
            state.replace = replace.clone();
        }
        if let Some(revealed) = change.replace_revealed {
            if state.replace_revealed != revealed {
                state.replace_revealed = revealed;
                search_changed = true;
            }
        }
        let old = (
            state.eff_is_regex(),
            state.eff_whole_word(),
            state.eff_match_case(),
        );
        if let Some(v) = change.is_regex {
            state.is_regex = v;
        }
        if let Some(v) = change.whole_word {
            state.whole_word = v;
        }
        if let Some(v) = change.match_case {
            state.match_case = v;
        }
        if let Some(v) = change.preserve_case {
            state.preserve_case = v;
        }
        state.is_regex_override = None;
        state.whole_word_override = None;
        state.match_case_override = None;
        state.preserve_case_override = None;
        let new = (
            state.eff_is_regex(),
            state.eff_whole_word(),
            state.eff_match_case(),
        );
        if old != new {
            search_changed = true;
        }
        let scope = change.search_scope.clone();
        if let Some(scope) = &change.search_scope {
            state.search_scope = scope.clone();
            search_changed = true;
        }
        if research && search_changed {
            self.find_research(change.move_cursor, scope, outcome);
        }
        if old.1 != new.1 || old.2 != new.2 {
            self.end_session_on_find_toggle();
        }
    }

    /// A change from the widget: typing, a toggle, the scope button, the
    /// replace toggle.
    pub fn find_change(&mut self, change: FindChange) -> FindOutcome {
        let mut outcome = FindOutcome::default();
        self.apply_find_change(change, true, &mut outcome);
        outcome
    }

    /// The persisted toggles, loaded when the controller is created and
    /// when the model changes (`loadQueryState` / `onDidChangeModel`).
    pub fn find_load_query_state(
        &mut self,
        match_case: bool,
        whole_word: bool,
        is_regex: bool,
        preserve_case: bool,
    ) {
        let state = &mut self.contrib.find;
        state.match_case = match_case;
        state.whole_word = whole_word;
        state.is_regex = is_regex;
        state.preserve_case = preserve_case;
        state.is_regex_override = None;
        state.whole_word_override = None;
        state.match_case_override = None;
        state.preserve_case_override = None;
    }

    /// The model changed: the scope clears, the toggles reload, and a
    /// revealed widget researches against the new model.
    pub fn find_model_changed(
        &mut self,
        match_case: bool,
        whole_word: bool,
        is_regex: bool,
        preserve_case: bool,
    ) -> FindOutcome {
        let mut outcome = FindOutcome::default();
        self.contrib.find.search_scope = None;
        self.find_load_query_state(match_case, whole_word, is_regex, preserve_case);
        if self.contrib.find.revealed && self.attached {
            self.contrib.find.model_active = true;
            self.contrib.find.start_position = self.cursors.selections()[0].active;
            self.find_research(false, Some(None), &mut outcome);
        }
        outcome
    }

    /// The content changed under a revealed widget: Monaco researches after
    /// 100ms (`_updateDecorationsScheduler`); the host owns the timer and
    /// calls this. A flush resets the decorations first.
    pub fn find_content_changed(&mut self, flush: bool) -> FindOutcome {
        let mut outcome = FindOutcome::default();
        if !self.contrib.find.model_active {
            return outcome;
        }
        if flush {
            self.contrib.find.decorations.clear();
            self.contrib.find.overview_decorations.clear();
            self.contrib.find.scope_decorations.clear();
            self.contrib.find.range_highlight = None;
            self.contrib.find.highlighted = None;
        }
        self.contrib.find.start_position = self.cursors.selections()[0].active;
        self.set_current_find_match(None);
        self.find_research(false, None, &mut outcome);
        outcome
    }

    /// An explicit cursor move (or undo/redo) sets the start position.
    pub fn find_cursor_moved(&mut self) {
        if self.contrib.find.model_active {
            self.contrib.find.start_position = self.cursors.selections()[0].active;
            self.set_current_find_match(None);
        }
    }

    /// Researches after a state change from a session, discarding the
    /// outcome (no cursor move, no reveal).
    pub(crate) fn find_research_state(&mut self) {
        let mut outcome = FindOutcome::default();
        self.find_research(false, None, &mut outcome);
    }

    /// Whether the find widget is revealed (the `findWidgetVisible`
    /// context key).
    pub fn find_revealed(&self) -> bool {
        self.contrib.find.revealed
    }

    fn auto_update_scope(&self, requested: bool) -> bool {
        let selection = self.cursors.selections()[0].range();
        let auto = match self.contrib.options.find.auto_find_in_selection {
            AutoScope::Always => true,
            AutoScope::Never => false,
            AutoScope::Multiline => selection.start.line != selection.end.line,
        };
        requested || auto
    }

    fn close_find_widget(&mut self, outcome: &mut FindOutcome) {
        self.contrib.find.revealed = false;
        self.contrib.find.search_scope = None;
        self.dispose_find_model();
        outcome.focus = FindFocus::Editor;
    }

    fn toggle_find_option(&mut self, which: u8, outcome: &mut FindOutcome) {
        let state = &mut self.contrib.find;
        match which {
            0 => state.match_case = !state.eff_match_case(),
            1 => state.whole_word = !state.eff_whole_word(),
            2 => state.is_regex = !state.eff_is_regex(),
            _ => state.preserve_case = !state.eff_preserve_case(),
        }
        state.is_regex_override = None;
        state.whole_word_override = None;
        state.match_case_override = None;
        state.preserve_case_override = None;
        if state.model_active {
            self.find_research(false, None, outcome);
        }
        if !self.contrib.find.revealed {
            outcome.highlight_options = true;
        }
        self.end_session_on_find_toggle();
    }

    fn toggle_search_scope(&mut self, outcome: &mut FindOutcome) {
        if self.contrib.find.search_scope.is_some() {
            self.contrib.find.search_scope = None;
            self.find_research(true, Some(None), outcome);
        } else {
            let selections: Vec<Range> = self
                .cursors
                .selections()
                .iter()
                .filter_map(|s| {
                    let mut range = s.range();
                    if range.end.column == 1 && range.end.line > range.start.line {
                        let line = range.end.line - 1;
                        range.end = at(line, self.model.line_max_column(line).unwrap_or(1));
                    }
                    (!range.is_empty()).then_some(range)
                })
                .collect();
            if !selections.is_empty() {
                self.contrib.find.search_scope = Some(selections.clone());
                self.find_research(true, Some(Some(selections)), outcome);
            }
        }
    }

    /// `matchFindAction`: next/previous, starting the widget when there is
    /// no find model or the move landed nowhere.
    fn match_find_action(&mut self, next: bool, args: &FindArgs, outcome: &mut FindOutcome) {
        let was_visible = self.contrib.find.revealed;
        let run = |editor: &mut Editor, outcome: &mut FindOutcome| -> bool {
            if !editor.contrib.find.model_active {
                return false;
            }
            let before = editor.cursors.selections()[0];
            if next {
                let after = before.range().end;
                editor.move_to_next_match(after, outcome);
            } else {
                let before_pos = before.range().start;
                editor.move_to_prev_match(before_pos, outcome);
            }
            let landed = editor.cursors.selections()[0] != before;
            if landed {
                editor.model.push_stack_element();
                if editor.contrib.options.find.close_on_result
                    && was_visible
                    && args.find_input_focused
                {
                    editor.close_find_widget(outcome);
                }
            }
            landed
        };
        if !run(self, outcome) {
            let seed = self.contrib.find.search.is_empty()
                && self.contrib.options.find.seed_search_string_from_selection != SeedMode::Never;
            let update_scope = self.auto_update_scope(false);
            self.find_start(
                false,
                seed.then_some(false),
                self.contrib.options.find.seed_search_string_from_selection
                    == SeedMode::Selection,
                update_scope,
                FindChange::default(),
                outcome,
            );
            run(self, outcome);
        }
    }

    /// Runs a find action or command by id. `None` when the id is not one
    /// of the find contribution's.
    pub fn run_find_action(
        &mut self,
        id: &str,
        args: &FindArgs,
    ) -> Option<Result<FindOutcome, EditError>> {
        let mut outcome = FindOutcome::default();
        let options = self.contrib.options.find;
        let result = (|| -> Result<(), EditError> {
            match id {
                "actions.find" => {
                    let update_scope = self.auto_update_scope(false);
                    self.find_start(
                        false,
                        (options.seed_search_string_from_selection != SeedMode::Never)
                            .then_some(false),
                        options.seed_search_string_from_selection == SeedMode::Selection,
                        update_scope,
                        FindChange::default(),
                        &mut outcome,
                    );
                    outcome.focus = FindFocus::FindInput;
                }
                "editor.actions.findWithArgs" => {
                    let change = FindChange {
                        search: args.search_string.clone(),
                        replace: args.replace_string.clone(),
                        replace_revealed: Some(args.replace_string.is_some()),
                        is_regex: args.is_regex,
                        whole_word: args.match_whole_word,
                        match_case: args.is_case_sensitive,
                        preserve_case: args.preserve_case,
                        ..FindChange::default()
                    };
                    let seed = args.search_string.is_none()
                        && self.contrib.find.search.is_empty()
                        && options.seed_search_string_from_selection != SeedMode::Never;
                    let update_scope = self.auto_update_scope(args.find_in_selection);
                    self.find_start(
                        false,
                        seed.then_some(false),
                        options.seed_search_string_from_selection == SeedMode::Selection,
                        update_scope,
                        change,
                        &mut outcome,
                    );
                    outcome.focus = FindFocus::FindInput;
                }
                "actions.findWithSelection" => {
                    let update_scope = self.auto_update_scope(false);
                    self.find_start(
                        false,
                        Some(true),
                        false,
                        update_scope,
                        FindChange::default(),
                        &mut outcome,
                    );
                }
                "editor.action.startFindReplaceAction" => {
                    if self.ensure_writable().is_err() {
                        return Ok(());
                    }
                    let selection = self.cursors.selections()[0].range();
                    let seed = !selection.is_empty()
                        && selection.start.line == selection.end.line
                        && options.seed_search_string_from_selection != SeedMode::Never
                        && !args.find_input_focused;
                    outcome.focus = if args.find_input_focused || seed {
                        FindFocus::ReplaceInput
                    } else {
                        FindFocus::FindInput
                    };
                    let update_scope = self.auto_update_scope(false);
                    self.find_start(
                        true,
                        seed.then_some(false),
                        options.seed_search_string_from_selection == SeedMode::Selection,
                        update_scope,
                        FindChange::default(),
                        &mut outcome,
                    );
                }
                "editor.action.nextMatchFindAction" => {
                    self.match_find_action(true, args, &mut outcome)
                }
                "editor.action.previousMatchFindAction" => {
                    self.match_find_action(false, args, &mut outcome)
                }
                "editor.action.nextSelectionMatchFindAction"
                | "editor.action.previousSelectionMatchFindAction" => {
                    let next = id == "editor.action.nextSelectionMatchFindAction";
                    if let Some(text) = self.selection_search_string(false, false) {
                        let text = if self.contrib.find.eff_is_regex() {
                            escape_regexp(&text)
                        } else {
                            text
                        };
                        self.apply_find_change(
                            FindChange {
                                search: Some(text),
                                ..FindChange::default()
                            },
                            true,
                            &mut outcome,
                        );
                    }
                    let moved = if self.contrib.find.model_active {
                        let before = self.cursors.selections()[0];
                        if next {
                            let after = before.range().end;
                            self.move_to_next_match(after, &mut outcome);
                        } else {
                            let before_pos = before.range().start;
                            self.move_to_prev_match(before_pos, &mut outcome);
                        }
                        true
                    } else {
                        false
                    };
                    if !moved {
                        let update_scope = self.auto_update_scope(false);
                        self.find_start(
                            false,
                            None,
                            false,
                            update_scope,
                            FindChange::default(),
                            &mut outcome,
                        );
                        let selection = self.cursors.selections()[0].range();
                        if next {
                            self.move_to_next_match(selection.end, &mut outcome);
                        } else {
                            self.move_to_prev_match(selection.start, &mut outcome);
                        }
                    }
                }
                "editor.action.goToMatchFindAction" => {
                    if !self.contrib.find.revealed {
                        return Ok(());
                    }
                    if let Some(index) = args.go_to_index {
                        let count = self.contrib.find.matches_count as i64;
                        let index = if index > 0 && index <= count {
                            Some((index - 1) as usize)
                        } else if index < 0 && index >= -count {
                            Some((count + index) as usize)
                        } else {
                            None
                        };
                        if let Some(index) = index {
                            if let Some(&id) =
                                self.contrib.find.decorations.get(index)
                            {
                                if let Some(range) = self.model.decoration_range(id) {
                                    self.set_current_match(range, &mut outcome);
                                }
                            }
                        }
                    } else if self.contrib.find.matches_count < 1 {
                        outcome.no_matches_warning = true;
                    } else {
                        outcome.go_to_match = true;
                    }
                }
                "closeFindWidget" => {
                    if self.contrib.find.revealed {
                        self.close_find_widget(&mut outcome);
                    }
                }
                "toggleFindCaseSensitive" => self.toggle_find_option(0, &mut outcome),
                "toggleFindWholeWord" => self.toggle_find_option(1, &mut outcome),
                "toggleFindRegex" => self.toggle_find_option(2, &mut outcome),
                "togglePreserveCase" => self.toggle_find_option(3, &mut outcome),
                "toggleFindInSelection" => self.toggle_search_scope(&mut outcome),
                "editor.action.replaceOne" => {
                    if self.contrib.find.revealed {
                        self.find_replace_one(&mut outcome)?;
                    }
                }
                "editor.action.replaceAll" => {
                    if self.contrib.find.revealed {
                        self.find_replace_all(&mut outcome)?;
                    }
                }
                "editor.action.selectAllMatches" => {
                    if self.contrib.find.revealed {
                        self.find_select_all_matches(&mut outcome);
                    }
                }
                _ => return Ok(()),
            }
            Ok(())
        })();
        if !is_find_action(id) {
            return None;
        }
        Some(result.map(|()| outcome))
    }

    /// The multi-cursor session's view of the find state, for actions.rs:
    /// whether the widget owns the search, and its options.
    pub(crate) fn find_widget_search(&self, text_focus: bool) -> bool {
        !text_focus && self.contrib.find.revealed && !self.contrib.find.search.is_empty()
    }
}

pub fn is_find_action(id: &str) -> bool {
    matches!(
        id,
        "actions.find"
            | "editor.actions.findWithArgs"
            | "actions.findWithSelection"
            | "editor.action.startFindReplaceAction"
            | "editor.action.nextMatchFindAction"
            | "editor.action.previousMatchFindAction"
            | "editor.action.nextSelectionMatchFindAction"
            | "editor.action.previousSelectionMatchFindAction"
            | "editor.action.goToMatchFindAction"
            | "closeFindWidget"
            | "toggleFindCaseSensitive"
            | "toggleFindWholeWord"
            | "toggleFindRegex"
            | "togglePreserveCase"
            | "toggleFindInSelection"
            | "editor.action.replaceOne"
            | "editor.action.replaceAll"
            | "editor.action.selectAllMatches"
    )
}

// --- replacePattern.js -------------------------------------------------------

enum Piece {
    Static(Vec<u16>),
    Match { index: usize, case_ops: Vec<u16> },
}

/// `ReplacePattern`.
struct ReplacePattern {
    pieces: Vec<Piece>,
    static_value: Option<Vec<u16>>,
}

fn replace_pattern(state: &FindState) -> ReplacePattern {
    if state.eff_is_regex() {
        parse_replace_string(&state.replace)
    } else {
        ReplacePattern {
            pieces: Vec::new(),
            static_value: Some(state.replace.clone()),
        }
    }
}

impl ReplacePattern {
    fn has_patterns(&self) -> bool {
        self.static_value.is_none()
    }

    fn build(&self, matches: Option<&[Option<Vec<u16>>]>, preserve_case: bool) -> Vec<u16> {
        if let Some(value) = &self.static_value {
            if preserve_case {
                return build_with_case_preserved(matches, value);
            }
            return value.clone();
        }
        let mut result = Vec::new();
        for piece in &self.pieces {
            match piece {
                Piece::Static(text) => result.extend_from_slice(text),
                Piece::Match { index, case_ops } => {
                    let mut matched = substitute(*index, matches);
                    if !case_ops.is_empty() {
                        matched = apply_case_ops(&matched, case_ops);
                    }
                    result.extend(matched);
                }
            }
        }
        result
    }
}

fn substitute(mut index: usize, matches: Option<&[Option<Vec<u16>>]>) -> Vec<u16> {
    let Some(matches) = matches else {
        return Vec::new();
    };
    if index == 0 {
        return matches.first().cloned().flatten().unwrap_or_default();
    }
    let mut remainder: Vec<u16> = Vec::new();
    while index > 0 {
        if index < matches.len() {
            let mut out = matches[index].clone().unwrap_or_default();
            out.extend(remainder);
            return out;
        }
        remainder.insert(0, b'0' as u16 + (index % 10) as u16);
        index /= 10;
    }
    let mut out = vec![b'$' as u16];
    out.extend(remainder);
    out
}

/// The `\u`/`\U`/`\l`/`\L` case operations over a match, by code unit as in
/// Monaco (`match[idx].toUpperCase()`).
fn apply_case_ops(matched: &[u16], case_ops: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(matched.len());
    let mut op = 0;
    for (idx, &unit) in matched.iter().enumerate() {
        if op >= case_ops.len() {
            out.extend_from_slice(&matched[idx..]);
            break;
        }
        let ch = char::from_u32(unit as u32);
        match case_ops[op] as u8 {
            b'U' => out.extend(ch.map_or(vec![unit], |c| {
                c.to_uppercase().collect::<String>().encode_utf16().collect()
            })),
            b'u' => {
                out.extend(ch.map_or(vec![unit], |c| {
                    c.to_uppercase().collect::<String>().encode_utf16().collect()
                }));
                op += 1;
            }
            b'L' => out.extend(ch.map_or(vec![unit], |c| {
                c.to_lowercase().collect::<String>().encode_utf16().collect()
            })),
            b'l' => {
                out.extend(ch.map_or(vec![unit], |c| {
                    c.to_lowercase().collect::<String>().encode_utf16().collect()
                }));
                op += 1;
            }
            _ => out.push(unit),
        }
    }
    out
}

/// `parseReplaceString`.
fn parse_replace_string(source: &[u16]) -> ReplacePattern {
    if source.is_empty() {
        return ReplacePattern {
            pieces: Vec::new(),
            static_value: Some(Vec::new()),
        };
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    let mut case_ops: Vec<u16> = Vec::new();
    let mut last = 0usize;
    let mut i = 0usize;
    let emit_unchanged = |current: &mut Vec<u16>, last: &mut usize, to: usize| {
        current.extend_from_slice(&source[*last..to]);
        *last = to;
    };
    while i < source.len() {
        let ch = source[i];
        if ch == 92 {
            i += 1;
            if i >= source.len() {
                break;
            }
            match source[i] as u8 {
                b'\\' | b'n' | b't' => {
                    emit_unchanged(&mut current, &mut last, i - 1);
                    current.push(match source[i] as u8 {
                        b'\\' => 92,
                        b'n' => 10,
                        _ => 9,
                    });
                    last = i + 1;
                }
                b'u' | b'U' | b'l' | b'L' => {
                    emit_unchanged(&mut current, &mut last, i - 1);
                    last = i + 1;
                    case_ops.push(source[i]);
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        if ch == 36 {
            i += 1;
            if i >= source.len() {
                break;
            }
            let next = source[i];
            if next == 36 {
                emit_unchanged(&mut current, &mut last, i - 1);
                current.push(36);
                last = i + 1;
                i += 1;
                continue;
            }
            if next == b'0' as u16 || next == b'&' as u16 {
                emit_unchanged(&mut current, &mut last, i - 1);
                if !current.is_empty() {
                    pieces.push(Piece::Static(std::mem::take(&mut current)));
                }
                pieces.push(Piece::Match {
                    index: 0,
                    case_ops: std::mem::take(&mut case_ops),
                });
                last = i + 1;
                i += 1;
                continue;
            }
            if (b'1' as u16..=b'9' as u16).contains(&next) {
                let mut index = (next - b'0' as u16) as usize;
                if i + 1 < source.len()
                    && (b'0' as u16..=b'9' as u16).contains(&source[i + 1])
                {
                    i += 1;
                    index = index * 10 + (source[i] - b'0' as u16) as usize;
                    emit_unchanged(&mut current, &mut last, i - 2);
                } else {
                    emit_unchanged(&mut current, &mut last, i - 1);
                }
                if !current.is_empty() {
                    pieces.push(Piece::Static(std::mem::take(&mut current)));
                }
                pieces.push(Piece::Match {
                    index,
                    case_ops: std::mem::take(&mut case_ops),
                });
                last = i + 1;
                i += 1;
                continue;
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    current.extend_from_slice(&source[last..]);
    if !current.is_empty() {
        pieces.push(Piece::Static(current));
    }
    if pieces.len() == 1 {
        if let Piece::Static(value) = &pieces[0] {
            return ReplacePattern {
                static_value: Some(value.clone()),
                pieces: Vec::new(),
            };
        }
    }
    if pieces.is_empty() {
        return ReplacePattern {
            pieces,
            static_value: Some(Vec::new()),
        };
    }
    ReplacePattern {
        pieces,
        static_value: None,
    }
}

/// `buildReplaceStringWithCasePreserved` (`base/common/search.js`), on
/// UTF-16 units. Case changes go through `String::to_uppercase` /
/// `to_lowercase` on the decoded text, as `change_case_units` does.
fn build_with_case_preserved(
    matches: Option<&[Option<Vec<u16>>]>,
    pattern: &[u16],
) -> Vec<u16> {
    let matched = matches
        .and_then(|m| m.first())
        .cloned()
        .flatten()
        .unwrap_or_default();
    if matched.is_empty() {
        return pattern.to_vec();
    }
    for special in [b'-' as u16, b'_' as u16] {
        let other = if special == b'-' as u16 {
            b'_' as u16
        } else {
            b'-' as u16
        };
        let valid = |c: u16| {
            matched.contains(&c)
                && pattern.contains(&c)
                && matched.iter().filter(|&&u| u == c).count()
                    == pattern.iter().filter(|&&u| u == c).count()
        };
        if valid(special) && !valid(other) {
            let mut out = Vec::new();
            let matched_parts: Vec<&[u16]> = matched.split(|&u| u == special).collect();
            let pattern_parts: Vec<&[u16]> = pattern.split(|&u| u == special).collect();
            for (i, part) in pattern_parts.iter().enumerate() {
                if i > 0 {
                    out.push(special);
                }
                let sub = vec![Some(matched_parts[i].to_vec())];
                out.extend(build_with_case_preserved(Some(&sub), part));
            }
            return out;
        }
    }
    let upper = crate::actions::change_case_units(&matched, str::to_uppercase);
    if upper == matched {
        return crate::actions::change_case_units(pattern, str::to_uppercase);
    }
    let lower = crate::actions::change_case_units(&matched, str::to_lowercase);
    if lower == matched {
        return crate::actions::change_case_units(pattern, str::to_lowercase);
    }
    if !pattern.is_empty() {
        let first = matched[0];
        let first_upper = crate::actions::change_case_units(&[first], str::to_uppercase);
        let first_lower = crate::actions::change_case_units(&[first], str::to_lowercase);
        // `containsUppercaseCharacter(matches[0][0])`: an uppercase letter
        // that is not a lowercase one. Monaco checks `toUpperCase` first
        // for the whole match above; here the first character decides.
        if first_upper == [first] && first_lower != [first] {
            let mut out = crate::actions::change_case_units(&pattern[..1], str::to_uppercase);
            out.extend_from_slice(&pattern[1..]);
            return out;
        }
        if first_upper != [first] {
            let mut out = crate::actions::change_case_units(&pattern[..1], str::to_lowercase);
            out.extend_from_slice(&pattern[1..]);
            return out;
        }
    }
    pattern.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }
    fn text(v: &[u16]) -> String {
        String::from_utf16(v).unwrap()
    }
    fn build(pattern: &str, matches: &[Option<&str>], preserve_case: bool) -> String {
        let owned: Vec<Option<Vec<u16>>> =
            matches.iter().map(|m| m.map(units)).collect();
        text(&parse_replace_string(&units(pattern)).build(Some(&owned), preserve_case))
    }

    #[test]
    fn replace_pattern_substitutions() {
        let matches = [Some("foo bar"), Some("foo"), Some("bar")];
        assert_eq!(build("$2 $1", &matches, false), "bar foo");
        assert_eq!(build("$$ $& $0", &matches, false), "$ foo bar foo bar");
        assert_eq!(build("$12", &matches, false), "foo2");
        assert_eq!(build("$9", &matches, false), "$9");
        assert_eq!(build("a\\nb\\tc\\\\d", &matches, false), "a\nb\tc\\d");
        assert_eq!(build("$1", &[Some("foo"), None], false), "");
    }

    #[test]
    fn replace_pattern_case_ops() {
        let matches = [Some("foo bar"), Some("foo"), Some("bar")];
        assert_eq!(build("\\U$1", &matches, false), "FOO");
        assert_eq!(build("\\u$1-$2", &matches, false), "Foo-bar");
        assert_eq!(build("\\L$0", &[Some("FOO BAR")], false), "foo bar");
    }

    #[test]
    fn preserve_case_static() {
        let pattern = ReplacePattern {
            pieces: Vec::new(),
            static_value: Some(units("qux-quux")),
        };
        let build = |matched: &str| {
            text(&pattern.build(Some(&[Some(units(matched))]), true))
        };
        assert_eq!(build("foo-bar"), "qux-quux");
        assert_eq!(build("FOO-BAR"), "QUX-QUUX");
        assert_eq!(build("Foo-Bar"), "Qux-Quux");
        assert_eq!(build("foo_bar"), "qux-quux");
    }
}
