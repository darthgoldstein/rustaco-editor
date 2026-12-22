//! What a typed character does (`cursor/cursorTypeOperations.js`, `cursorTypeEditOperations.js`): Monaco asks each
//! interceptor in turn, and the first one that answers decides. They are Enter, auto indent, overtyping a closing
//! character, auto closing, surrounding a selection, and electric characters. A character that none of them takes
//! replaces each selection.
//!
//! While an input method composes text, only overtyping and typing run, and the rest runs when the composition ends.
//!
//! Monaco's `overtype` input mode is not here: in Monaco 0.58 nothing can turn it on (`common/inputMode.js` has no
//! setter), so the commands that depend on it never run.

use crate::auto_indent::{self, is_blank, leading_whitespace, normalize, Doc};
use crate::brackets;
use crate::cursor::{AutoClose, AutoCloseEdit, AutoSurround, CursorConfig};
use crate::edit_ops::{self, should_push_between, typing_operation, After, CommandPlan, OpType};
use crate::language_config::auto_indent as level;
use crate::language_support::{lower, CharacterPairs, Pair};
use crate::model::{first_non_whitespace, units_to_string, Edit, TextModel};
use crate::position::{Position, Range, Selection};
use crate::word::WordSeparators;

/// `EditOperationResult`: commands, the kind of the operation, and the undo stops around it.
#[derive(Debug)]
pub(crate) struct TypeOperation {
    pub plans: Vec<Option<CommandPlan>>,
    pub op: OpType,
    pub push_before: bool,
    pub push_after: bool,
    pub follow_up: Option<FollowUp>,
}

/// `followUp` of `typeAndAutoCloseWithUndoStop`: the closing text goes in as a second operation, so that undo takes
/// it away and keeps the typed opening text.
#[derive(Debug)]
pub(crate) struct FollowUp {
    expected_version: u64,
    cursor_count: usize,
    ch: Vec<u16>,
    close: Vec<u16>,
}

impl FollowUp {
    /// The second operation, or `None` when the first one did not leave a caret after each typed character.
    pub fn operation(&self, model: &TextModel, selections: &[Selection]) -> Option<TypeOperation> {
        let typed = |s: &Selection| {
            let at = s.active;
            let line = model.line_content_units(at.line).unwrap_or_default();
            s.is_empty()
                && at.column > self.ch.len()
                && line.get(at.column - 1 - self.ch.len()..at.column - 1) == Some(&self.ch[..])
        };
        if model.version_id() != self.expected_version
            || selections.len() != self.cursor_count
            || !selections.iter().all(typed)
        {
            return None;
        }
        Some(TypeOperation {
            plans: selections
                .iter()
                .map(|s| Some(auto_closing_plan(s.range(), &self.ch, false, &self.close)))
                .collect(),
            op: OpType::TypingOther,
            push_before: false,
            push_after: false,
            follow_up: None,
        })
    }
}

/// `isQuote`.
fn is_quote(ch: &[u16]) -> bool {
    matches!(ch, [0x27] | [0x22] | [0x60])
}

fn edit(range: Range, text: Vec<u16>) -> Edit {
    Edit {
        range,
        text,
        auto_whitespace: false,
        force_move_markers: false,
    }
}

/// `String.prototype.substring`, which swaps its arguments when they are in the wrong order.
fn substring(text: &[u16], from: usize, to: usize) -> &[u16] {
    let (from, to) = (from.min(text.len()), to.min(text.len()));
    &text[from.min(to)..from.max(to)]
}

/// `getLineFirstNonWhitespaceColumn`: 0 for a line of spaces and tabs.
fn first_non_whitespace_column(line: &[u16]) -> usize {
    first_non_whitespace(line).map_or(0, |i| i + 1)
}

/// `TypeWithAutoClosingCommand`: the closing text after the caret, and with `insert_open` the typed character.
fn auto_closing_plan(range: Range, ch: &[u16], insert_open: bool, close: &[u16]) -> CommandPlan {
    let mut text = if insert_open { ch.to_vec() } else { Vec::new() };
    text.extend_from_slice(close);
    CommandPlan {
        after: After::Offset {
            line_delta: 0,
            column_delta: -(close.len() as i64),
        },
        auto_closes: Some((ch.len(), close.len())),
        keep_empty: false,
        ..CommandPlan::replace(edit(range, text))
    }
}

/// `TypeOperations.typeWithInterceptors` for one typed character.
pub(crate) fn type_with_interceptors(
    doc: &mut Doc,
    cfg: &CursorConfig,
    prev: OpType,
    selections: &[Selection],
    auto_closed: &[Range],
    composing: bool,
    ch: &[u16],
) -> Result<TypeOperation, String> {
    if composing {
        return Ok(
            if is_auto_closing_overtype(doc, cfg, selections, auto_closed, ch)? {
                overtype(prev, selections, ch)
            } else {
                type_without_interceptors(prev, selections, ch)
            },
        );
    }
    if ch == [u16::from(b'\n')] {
        return enter(doc, cfg, selections);
    }
    if let Some(op) = auto_indent_operation(doc, cfg, selections, ch)? {
        return Ok(op);
    }
    if is_auto_closing_overtype(doc, cfg, selections, auto_closed, ch)? {
        return Ok(overtype(prev, selections, ch));
    }
    if let Some(found) = auto_closing_pair(doc, cfg, selections, ch, false)? {
        return Ok(auto_closing(doc, selections, ch, &found));
    }
    if let Some(op) = surround(doc, cfg, selections, ch)? {
        return Ok(op);
    }
    if let Some(op) = electric(doc, cfg, prev, selections, ch)? {
        return Ok(op);
    }
    Ok(type_without_interceptors(prev, selections, ch))
}

/// `SimpleCharacterTypeOperation` and `TypeWithoutInterceptorsOperation`: the text replaces each selection.
pub(crate) fn type_without_interceptors(
    prev: OpType,
    selections: &[Selection],
    text: &[u16],
) -> TypeOperation {
    let op = typing_operation(&units_to_string(text), prev);
    TypeOperation {
        plans: edit_ops::replace_commands(selections, text)
            .into_iter()
            .map(|e| e.map(CommandPlan::replace))
            .collect(),
        op,
        push_before: should_push_between(prev, op),
        push_after: false,
        follow_up: None,
    }
}

fn typing(plans: Vec<CommandPlan>, push_before: bool) -> TypeOperation {
    TypeOperation {
        plans: plans.into_iter().map(Some).collect(),
        op: OpType::TypingOther,
        push_before,
        push_after: false,
        follow_up: None,
    }
}

/// `EnterOperation.getEdits`.
fn enter(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
) -> Result<TypeOperation, String> {
    let plans = selections
        .iter()
        .map(|s| {
            let plan = auto_indent::enter_plan(doc, cfg, s.range())?;
            Ok(CommandPlan {
                after: plan.after,
                ..CommandPlan::replace(plan.edit)
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(typing(plans, true))
}

/// `AutoIndentOperation`: the character changes the indentation of its line. Every cursor must get a new
/// indentation, or none does.
fn auto_indent_operation(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    ch: &[u16],
) -> Result<Option<TypeOperation>, String> {
    if cfg.auto_indent < level::FULL {
        return Ok(None);
    }
    for s in selections {
        if !doc.is_cheap(s.range().end.line)? {
            return Ok(None);
        }
    }
    let mut indentations = Vec::with_capacity(selections.len());
    for s in selections {
        let range = s.range();
        let Some(actual) = auto_indent::indent_action_for_type(doc, cfg, range, ch)? else {
            return Ok(None);
        };
        // `getIndentationAtPosition`.
        let mut current = leading_whitespace(&doc.model_text(range.start.line));
        current.truncate(range.start.column - 1);
        if actual == normalize(cfg, &current) {
            return Ok(None);
        }
        indentations.push(actual);
    }
    let pair = auto_closing_pair(doc, cfg, selections, ch, false)?;
    // A pair of one character closes in the same command. A longer one closes in a second operation.
    let (same_command, later) = match pair {
        Some(p) if p.open_len > ch.len() => (None, Some(p.close)),
        Some(p) => (Some(p.close), None),
        None => (None, None),
    };
    let mut plans = Vec::with_capacity(selections.len());
    for (s, indentation) in selections.iter().zip(&indentations) {
        let range = s.range();
        let line = doc.model_text(range.start.line);
        let mut text = normalize(cfg, indentation);
        let first = first_non_whitespace_column(&line);
        if first != 0 {
            text.extend_from_slice(substring(&line, first - 1, range.start.column - 1));
        }
        if same_command.is_none() {
            text.extend_from_slice(ch);
        }
        let from_line_start = Range::new(Position::new(range.start.line, 1), range.end);
        let mut plan = CommandPlan::replace(edit(from_line_start, text));
        if let Some(close) = &same_command {
            // `TypeWithIndentationAndAutoClosingCommand`: the caret is counted from the end of the indentation.
            plan.edits.push(edit(range, [ch, &close[..]].concat()));
            plan.after = After::Offset {
                line_delta: 0,
                column_delta: ch.len() as i64,
            };
            plan.auto_closes = Some((ch.len(), close.len()));
        }
        plans.push(plan);
    }
    Ok(Some(match later {
        Some(close) => close_with_undo_stop(doc, plans, ch, close),
        None => typing(plans, true),
    }))
}

/// `typeAndAutoCloseWithUndoStop`.
fn close_with_undo_stop(
    doc: &Doc,
    plans: Vec<CommandPlan>,
    ch: &[u16],
    close: Vec<u16>,
) -> TypeOperation {
    TypeOperation {
        push_after: true,
        follow_up: Some(FollowUp {
            expected_version: doc.model.version_id() + 1,
            cursor_count: plans.len(),
            ch: ch.to_vec(),
            close,
        }),
        ..typing(plans, true)
    }
}

/// Whether a position is where the editor inserted a closing character itself.
fn is_auto_closed(auto_closed: &[Range], position: Position) -> bool {
    auto_closed.iter().any(|r| r.start == position)
}

/// `isAutoClosingOvertype`.
fn is_auto_closing_overtype(
    doc: &Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    auto_closed: &[Range],
    ch: &[u16],
) -> Result<bool, String> {
    let support = doc.support(&doc.model_language())?;
    if cfg.auto_closing_overtype == AutoCloseEdit::Never || !support.pairs.closes_single_char(ch) {
        return Ok(false);
    }
    Ok(selections.iter().all(|s| {
        let at = s.active;
        let line = doc.model_text(at.line);
        let after_backslash = at.column > 2 && line.get(at.column - 2) == Some(&u16::from(b'\\'));
        s.is_empty()
            && line.get(at.column - 1) == ch.first()
            // A quote after a backslash is not the closing one.
            && !(after_backslash && is_quote(ch))
            && (cfg.auto_closing_overtype == AutoCloseEdit::Always
                || is_auto_closed(auto_closed, at))
    }))
}

/// `_runAutoClosingOvertype`: the closing character is replaced by itself, which moves the caret past it.
fn overtype(prev: OpType, selections: &[Selection], ch: &[u16]) -> TypeOperation {
    let plans = selections
        .iter()
        .map(|s| {
            let at = s.active;
            let next = Position::new(at.line, at.column + 1);
            CommandPlan::replace(edit(Range::new(at, next), ch.to_vec()))
        })
        .collect();
    typing(plans, should_push_between(prev, OpType::TypingOther))
}

/// The pair that a typed character opens, as `getAutoClosingPair` returns it.
struct FoundPair {
    open_len: usize,
    close: Vec<u16>,
}

/// `_runAutoClosingOpenCharType`.
fn auto_closing(
    doc: &Doc,
    selections: &[Selection],
    ch: &[u16],
    pair: &FoundPair,
) -> TypeOperation {
    if pair.open_len > ch.len() {
        let plans = selections
            .iter()
            .map(|s| CommandPlan::replace(edit(s.range(), ch.to_vec())))
            .collect();
        return close_with_undo_stop(doc, plans, ch, pair.close.clone());
    }
    let plans = selections
        .iter()
        .map(|s| auto_closing_plan(s.range(), ch, true, &pair.close))
        .collect();
    typing(plans, true)
}

fn contains(text: &[u16], part: &[u16]) -> bool {
    part.is_empty() || text.windows(part.len()).any(|w| w == part)
}

/// `getAutoClosingPair`. `typed` says that the character is already in the text, before each caret.
fn auto_closing_pair(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    ch: &[u16],
    typed: bool,
) -> Result<Option<FoundPair>, String> {
    if selections.iter().any(|s| !s.is_empty()) {
        return Ok(None);
    }
    let support = doc.support(&doc.model_language())?;
    let pairs = &support.pairs;
    let typed_len = if typed { ch.len() } else { 0 };
    // The positions before the character.
    let positions: Vec<Position> = selections
        .iter()
        .map(|s| {
            Position::new(
                s.active.line,
                s.active.column.saturating_sub(typed_len).max(1),
            )
        })
        .collect();
    let Some(pair) = opening_pair(doc, pairs, &positions, ch) else {
        return Ok(None);
    };
    let quote = is_quote(ch);
    let comment = pairs
        .block_comment_start
        .as_ref()
        .is_some_and(|start| !start.is_empty() && contains(&pair.open, start));
    let (setting, close_before) = if quote {
        (cfg.auto_closing_quotes, &pairs.close_before_quotes)
    } else if comment {
        (cfg.auto_closing_comments, &pairs.close_before_brackets)
    } else {
        (cfg.auto_closing_brackets, &pairs.close_before_brackets)
    };
    let closes_before = |c: u16| match setting {
        AutoClose::Always => true,
        AutoClose::LanguageDefined => close_before.contains(&c),
        AutoClose::BeforeWhitespace => c == u16::from(b' ') || c == u16::from(b'\t'),
        AutoClose::Never => false,
    };
    if setting == AutoClose::Never {
        return Ok(None);
    }
    // With the pairs `(` and `(*`, typing `(` leaves `(|)`, and typing `*` then leaves `(*|*)`.
    let contained: &[u16] = contained_pair(pairs, pair).map_or(&[], |p| &p.close);
    let mut contained_everywhere = true;
    let separators = WordSeparators::new(&cfg.word_separators);
    for (position, selection) in positions.into_iter().zip(selections) {
        let line = doc.model_text(position.line);
        let before = &line[..position.column - 1];
        let after = &line[selection.active.column - 1..];
        if !after.starts_with(contained) {
            contained_everywhere = false;
        }
        if let Some(&next) = after.first() {
            if !is_before_closing_brace(pairs, after) && !closes_before(next) {
                return Ok(None);
            }
        }
        if !quote
            && !comment
            && setting != AutoClose::Always
            && !typed
            && brackets::has_unmatched_closing_bracket_after(
                doc.model, doc.reg, position, &pair.open,
            )?
        {
            return Ok(None);
        }
        // `'` and `"` do not close after a word character.
        if pair.open.len() == 1
            && quote
            && ch != [u16::from(b'`')]
            && setting != AutoClose::Always
            && before.last().is_some_and(|&c| separators.is_regular(c))
        {
            return Ok(None);
        }
        if !doc.is_cheap(position.line)? {
            return Ok(None);
        }
        doc.force(position.line)?;
        // `shouldAutoClose` reads the token before the one the caret is behind.
        let tokens = doc.model_line(position.line)?;
        let std = tokens.toks[tokens.find_index(position.column as i64 - 2)].std();
        if !pair.is_ok(std) {
            return Ok(None);
        }
        // A quote may open a string or end one. Monaco tokenizes the line with a character typed that is neither,
        // and asks whether that one is in a string.
        if let Some(neutral) = pair.neutral_character() {
            if !pair.is_ok(token_type_if_inserting(doc, position, neutral)?) {
                return Ok(None);
            }
        }
    }
    let mut close = pair.close.clone();
    if contained_everywhere {
        close.truncate(close.len() - contained.len());
    }
    Ok(Some(FoundPair {
        open_len: pair.open.len(),
        close,
    }))
}

/// `getTokenTypeIfInsertingCharacter`.
fn token_type_if_inserting(doc: &mut Doc, position: Position, ch: u16) -> Result<u8, String> {
    let language = doc.model_language();
    let position = doc.model.validate_position(position);
    let tokens = doc
        .model
        .tokens_if_inserting(doc.reg, position, ch)
        .map_err(|e| e.to_string())?;
    Ok(tokens.map_or(0, |(text, list)| {
        let line = auto_indent::Line::from_tokens(text, Some(&list), &language);
        line.toks[line.find_index(position.column as i64 - 1)].std()
    }))
}

/// `_findAutoClosingPairOpen`: the longest pair whose opening text ends with the typed character at every position.
fn opening_pair<'p>(
    doc: &Doc,
    pairs: &'p CharacterPairs,
    positions: &[Position],
    ch: &'p [u16],
) -> Option<&'p Pair> {
    let mut result: Option<&Pair> = None;
    for candidate in pairs.open_by_end(ch) {
        if result.is_some_and(|r| candidate.open.len() <= r.open.len()) {
            continue;
        }
        let matches = positions.iter().all(|p| {
            let line = doc.model_text(p.line);
            let typed = [&line[..p.column - 1], ch].concat();
            typed.ends_with(&candidate.open) && candidate.allows_before(&typed)
        });
        if matches {
            result = Some(candidate);
        }
    }
    result
}

/// `_findContainedAutoClosingPair`: the longest other pair whose two texts are in the two texts of `pair`.
fn contained_pair<'p>(pairs: &'p CharacterPairs, pair: &Pair) -> Option<&'p Pair> {
    if pair.open.len() <= 1 {
        return None;
    }
    let mut result: Option<&Pair> = None;
    for candidate in &pairs.auto_closing {
        if candidate.close.last() == pair.close.last()
            && candidate.open != pair.open
            && contains(&pair.open, &candidate.open)
            && pair.close.ends_with(&candidate.close)
            && result.is_none_or(|r| candidate.open.len() > r.open.len())
        {
            result = Some(candidate);
        }
    }
    result
}

/// `_isBeforeClosingBrace`: the text starts with a closing text, and with no opening text.
fn is_before_closing_brace(pairs: &CharacterPairs, after: &[u16]) -> bool {
    let starts = |text: &[u16]| !text.is_empty() && after.starts_with(text);
    !pairs.auto_closing.iter().any(|p| starts(&p.open))
        && pairs.auto_closing.iter().any(|p| starts(&p.close))
}

/// The text that closes a character which surrounds selections: `shouldSurroundChar` and `surroundingPairs`.
fn surrounding_close(
    doc: &Doc,
    cfg: &CursorConfig,
    ch: &[u16],
) -> Result<Option<Vec<u16>>, String> {
    let enabled = match cfg.auto_surround {
        AutoSurround::LanguageDefined => true,
        AutoSurround::Quotes => is_quote(ch),
        AutoSurround::Brackets => !is_quote(ch),
        AutoSurround::Never => false,
    };
    let support = doc.support(&doc.model_language())?;
    Ok(support
        .pairs
        .surrounding
        .get(ch)
        .filter(|_| enabled)
        .cloned())
}

/// `SurroundSelectionOperation`: the character and its closing text go around each selection.
fn surround(
    doc: &Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    ch: &[u16],
) -> Result<Option<TypeOperation>, String> {
    let quote = is_quote(ch);
    let Some(close) = surrounding_close(doc, cfg, ch)? else {
        return Ok(None);
    };
    let surrounds = |s: &Selection| {
        let selected = doc.model.value_in_range_units(s.range());
        let blank = selected
            .iter()
            .all(|&u| matches!(u, 0x20 | 0x09 | 0x0A | 0x0D));
        !blank && !(quote && is_quote(&selected))
    };
    if !selections.iter().all(surrounds) {
        return Ok(None);
    }
    let plans = selections
        .iter()
        .map(|s| {
            let range = s.range();
            let open_edit = edit(Range::new(range.start, range.start), ch.to_vec());
            let mut plan = CommandPlan::replace(open_edit);
            plan.edits
                .push(edit(Range::new(range.end, range.end), close.clone()));
            plan.after = After::Surround {
                close_len: close.len(),
            };
            Some(plan)
        })
        .collect();
    Ok(Some(TypeOperation {
        plans,
        op: OpType::Other,
        push_before: true,
        push_after: true,
        follow_up: None,
    }))
}

/// `CompositionLineState` of `cursor.js`: a line with a selection, as it is when a composition starts or ends.
#[derive(Debug, Clone)]
struct CompositionLine {
    text: Vec<u16>,
    /// The offsets of the selection on the line.
    start: usize,
    end: usize,
}

/// `CompositionState`: the lines of the cursors when a composition starts. `None` when a selection spans lines.
#[derive(Debug, Clone)]
pub(crate) struct Composition(Option<Vec<CompositionLine>>);

/// `CompositionOutcome`: what a composition did to the line of one cursor.
struct Outcome {
    deleted: Vec<u16>,
    inserted: Vec<u16>,
    /// Whether the deleted text is what was selected.
    deleted_selection: bool,
}

impl Composition {
    pub fn start(model: &TextModel, selections: &[Selection]) -> Self {
        let lines = selections.iter().map(|s| {
            let Range { start, end } = s.range();
            (start.line == end.line).then(|| CompositionLine {
                text: model.line_content_units(start.line).unwrap_or_default(),
                start: start.column - 1,
                end: end.column - 1,
            })
        });
        Self(lines.collect())
    }

    /// `deduceOutcome`.
    fn outcomes(&self, model: &TextModel, selections: &[Selection]) -> Option<Vec<Outcome>> {
        let before = self.0.as_ref()?;
        let after = Self::start(model, selections).0?;
        if before.len() != after.len() {
            return None;
        }
        let outcome = |(old, new): (&CompositionLine, &CompositionLine)| {
            let same = |(a, b): &(&u16, &u16)| a == b;
            let pairs = old.text.iter().zip(&new.text);
            let prefix = pairs.take_while(same).count().min(old.start).min(new.start);
            let pairs = old.text.iter().rev().zip(new.text.iter().rev());
            let suffix = pairs
                .take_while(same)
                .count()
                .min(old.text.len() - old.end)
                .min(new.text.len() - new.end);
            let deleted = substring(&old.text, prefix, old.text.len() - suffix).to_vec();
            Outcome {
                deleted_selection: old.start == prefix && old.end - prefix == deleted.len(),
                inserted: substring(&new.text, prefix, new.text.len() - suffix).to_vec(),
                deleted,
            }
        };
        Some(before.iter().zip(&after).map(outcome).collect())
    }
}

/// `TypeOperations.compositionEndWithInterceptors`: the interceptors for a character that a composition has typed.
pub(crate) fn composition_end(
    doc: &mut Doc,
    cfg: &CursorConfig,
    composition: &Composition,
    selections: &[Selection],
    auto_closed: &[Range],
) -> Result<Option<TypeOperation>, String> {
    let Some(outcomes) = composition.outcomes(doc.model, selections) else {
        return Ok(None);
    };
    let ch = outcomes[0].inserted.clone();
    if ch.len() != 1 || outcomes.iter().any(|o| o.inserted != ch) {
        return Ok(None);
    }
    if outcomes.iter().any(|o| !o.deleted.is_empty()) {
        return composition_surround(doc, cfg, selections, &outcomes, &ch);
    }
    if is_auto_closing_overtype(doc, cfg, selections, auto_closed, &ch)? {
        // The closing character is there twice now.
        let plans = selections
            .iter()
            .map(|s| {
                let next = Position::new(s.active.line, s.active.column + 1);
                CommandPlan::replace(edit(Range::new(s.active, next), Vec::new()))
            })
            .collect();
        return Ok(Some(typing(plans, true)));
    }
    let pair = auto_closing_pair(doc, cfg, selections, &ch, true)?;
    Ok(pair.map(|pair| {
        let plans = selections
            .iter()
            .map(|s| auto_closing_plan(s.range(), &ch, false, &pair.close))
            .collect();
        typing(plans, true)
    }))
}

/// The composition replaced each selection by a character that surrounds: `CompositionSurroundSelectionCommand` brings
/// the selected text back.
fn composition_surround(
    doc: &Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    outcomes: &[Outcome],
    ch: &[u16],
) -> Result<Option<TypeOperation>, String> {
    let Some(close) = surrounding_close(doc, cfg, ch)? else {
        return Ok(None);
    };
    let surrounded = |o: &Outcome| {
        let blank = !o.deleted.is_empty() && o.deleted.iter().all(|&u| matches!(u, 0x20 | 0x09));
        o.deleted_selection && !blank && !(is_quote(ch) && is_quote(&o.deleted))
    };
    if !outcomes.iter().all(surrounded) || !selections.iter().all(Selection::is_empty) {
        return Ok(None);
    }
    let plans = selections
        .iter()
        .zip(outcomes)
        .map(|(s, outcome)| CommandPlan {
            after: After::SelectInsertedBefore {
                close_len: close.len(),
            },
            ..CommandPlan::replace(edit(s.range(), [&outcome.deleted[..], &close].concat()))
        })
        .collect();
    Ok(Some(typing(plans, true)))
}

/// `CompositionOperation`: the text replaces the characters around each caret. The caret then moves by `delta` from
/// the end of the text.
pub(crate) fn composition_type(
    prev: OpType,
    model: &TextModel,
    selections: &[Selection],
    text: &[u16],
    (previous, next): (usize, usize),
    delta: i64,
) -> TypeOperation {
    let plan = |s: &Selection| {
        // A selection here means that the cursors moved before the composition was cancelled.
        s.is_empty().then(|| {
            let Position { line, column } = s.active;
            let last = model.line_max_column(line).unwrap_or(1);
            let range = Range::new(
                Position::new(line, column.saturating_sub(previous).max(1)),
                Position::new(line, last.min(column.saturating_add(next))),
            );
            CommandPlan {
                after: After::Offset {
                    line_delta: 0,
                    column_delta: delta,
                },
                ..CommandPlan::replace(edit(range, text.to_vec()))
            }
        })
    };
    TypeOperation {
        plans: selections.iter().map(plan).collect(),
        ..typing(Vec::new(), should_push_between(prev, OpType::TypingOther))
    }
}

/// `InterceptorElectricCharOperation`: a closing bracket that is the first text of its line moves to the
/// indentation of the line with the opening bracket.
fn electric(
    doc: &mut Doc,
    cfg: &CursorConfig,
    prev: OpType,
    selections: &[Selection],
    ch: &[u16],
) -> Result<Option<TypeOperation>, String> {
    let [selection] = selections else {
        return Ok(None);
    };
    if !doc.is_cheap(selection.range().end.line)? || !selection.is_empty() {
        return Ok(None);
    }
    let model_support = doc.support(&doc.model_language())?;
    if !model_support
        .rich
        .as_ref()
        .is_some_and(|r| r.is_electric(ch))
    {
        return Ok(None);
    }
    let position = selection.active;
    doc.force(position.line)?;
    let line = doc.model_line(position.line)?;
    let Some(bracket) = electric_bracket(doc, &line, position.column, ch)? else {
        return Ok(None);
    };
    let typed = [&line.text[..], ch].concat();
    let column = typed
        .windows(bracket.len())
        .rposition(|w| w == bracket)
        .map_or(0, |i| i + 1);
    let found =
        brackets::find_matching_bracket_up(doc.model, doc.reg, &bracket, position.line, column)?;
    let Some(found) = found.filter(|r| r.start.line != position.line) else {
        return Ok(None);
    };
    let mut text = normalize(cfg, &leading_whitespace(&doc.model_text(found.start.line)));
    let first = match first_non_whitespace_column(&line.text) {
        0 => position.column,
        column => column,
    };
    text.extend_from_slice(substring(&line.text, first - 1, position.column - 1));
    text.extend_from_slice(ch);
    let op = typing_operation(&units_to_string(&text), prev);
    let range = Range::new(Position::new(position.line, 1), position);
    Ok(Some(TypeOperation {
        op,
        push_after: true,
        ..typing(vec![CommandPlan::replace(edit(range, text))], false)
    }))
}

/// `onElectricCharacter`: the closing bracket that the typed character ends, when only whitespace is before it.
fn electric_bracket(
    doc: &Doc,
    line: &auto_indent::Line,
    column: usize,
    ch: &[u16],
) -> Result<Option<Vec<u16>>, String> {
    let scoped = line.scoped(column as i64 - 1);
    let support = doc.support(&scoped.language)?;
    let Some(rich) = support.rich.as_ref().filter(|r| !r.groups.is_empty()) else {
        return Ok(None);
    };
    if line.toks[line.find_index(column as i64 - 1)].std() != 0 {
        return Ok(None);
    }
    let content = substring(&line.text, scoped.first_char, scoped.last_char);
    let text = [substring(content, 0, column - 1 - scoped.first_char), ch].concat();
    let Some((start, end)) = brackets::last_match(&rich.reversed, &text) else {
        return Ok(None);
    };
    let bracket = lower(&text[start..end]);
    if rich.is_open(&bracket) || !is_blank(substring(&line.text, 0, scoped.first_char + start)) {
        return Ok(None);
    }
    Ok(Some(bracket))
}

/// `isAutoClosingPairDelete`: whether deleting left takes the closing character with the opening one.
pub(crate) fn is_auto_closing_pair_delete(
    doc: &Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    auto_closed: &[Range],
) -> Result<bool, String> {
    if (cfg.auto_closing_brackets == AutoClose::Never
        && cfg.auto_closing_quotes == AutoClose::Never)
        || cfg.auto_closing_delete == AutoCloseEdit::Never
    {
        return Ok(false);
    }
    let support = doc.support(&doc.model_language())?;
    Ok(selections.iter().all(|s| {
        let at = s.active;
        let line = doc.model_text(at.line);
        if !s.is_empty() || at.column < 2 || at.column > line.len() {
            return false;
        }
        let before = &line[at.column - 2..at.column - 1];
        let after = &line[at.column - 1..at.column];
        let setting = if is_quote(before) {
            cfg.auto_closing_quotes
        } else {
            cfg.auto_closing_brackets
        };
        setting != AutoClose::Never
            && support
                .pairs
                .auto_closing
                .iter()
                .any(|p| p.open == before && p.close == after)
            && (cfg.auto_closing_delete == AutoCloseEdit::Always || is_auto_closed(auto_closed, at))
    }))
}

/// `_runAutoClosingPairDelete`: the characters on both sides of each caret.
pub(crate) fn auto_closing_pair_delete(selections: &[Selection]) -> Vec<Option<Edit>> {
    selections
        .iter()
        .map(|s| {
            let at = s.active;
            let range = Range::new(
                Position::new(at.line, at.column - 1),
                Position::new(at.line, at.column + 1),
            );
            Some(edit(range, Vec::new()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;

    #[test]
    fn a_composition_of_an_opening_bracket_closes_the_pair_when_it_ends() {
        let mut editor = Editor::new("");
        let text = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        editor.set_language("javascript");
        editor.start_composition();
        editor.composition_type(&text("´"), 0, 0, 0).unwrap();
        editor.composition_type(&text("("), 1, 0, 0).unwrap();
        assert_eq!(editor.model().value(), "(");
        editor.end_composition(true).unwrap();
        assert_eq!(editor.model().value(), "()");
    }
}
