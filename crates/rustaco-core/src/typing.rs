//! What a typed character does (`cursor/cursorTypeOperations.js`, `cursorTypeEditOperations.js`): Monaco asks each
//! interceptor in turn, and the first one that answers decides. They are Enter, auto indent, overtyping a closing
//! character, auto closing, surrounding a selection, and electric characters. A character that none of them takes
//! replaces each selection.
//!
//! Monaco's `overtype` input mode and its composition mode are not here: the editor has neither.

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
    ch: &[u16],
) -> Result<TypeOperation, String> {
    if ch == [u16::from(b'\n')] {
        return enter(doc, cfg, selections);
    }
    if let Some(op) = auto_indent_operation(doc, cfg, selections, ch)? {
        return Ok(op);
    }
    if is_auto_closing_overtype(doc, cfg, selections, auto_closed, ch)? {
        return Ok(overtype(prev, selections, ch));
    }
    if let Some(found) = auto_closing_pair(doc, cfg, selections, ch)? {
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
    let pair = auto_closing_pair(doc, cfg, selections, ch)?;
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

/// `getAutoClosingPair` for a character that is not typed yet.
fn auto_closing_pair(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    ch: &[u16],
) -> Result<Option<FoundPair>, String> {
    if selections.iter().any(|s| !s.is_empty()) {
        return Ok(None);
    }
    let support = doc.support(&doc.model_language())?;
    let pairs = &support.pairs;
    let positions: Vec<Position> = selections.iter().map(|s| s.active).collect();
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
    for position in positions {
        let line = doc.model_text(position.line);
        let (before, after) = line.split_at(position.column - 1);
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

/// `SurroundSelectionOperation`: the character and its closing text go around each selection.
fn surround(
    doc: &Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    ch: &[u16],
) -> Result<Option<TypeOperation>, String> {
    let quote = is_quote(ch);
    let enabled = match cfg.auto_surround {
        AutoSurround::LanguageDefined => true,
        AutoSurround::Quotes => quote,
        AutoSurround::Brackets => !quote,
        AutoSurround::Never => false,
    };
    let support = doc.support(&doc.model_language())?;
    let Some(close) = support.pairs.surrounding.get(ch).filter(|_| enabled) else {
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
