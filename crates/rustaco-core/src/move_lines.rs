//! The commands that place lines by the language's indentation rules, ported from Monaco 0.58.0:
//!
//! - `contrib/linesOperations/browser/moveLinesCommand.js`
//! - `contrib/indentation/browser/indentation.js` and `contrib/indentation/common/`
//! - `getGoodIndentForLine` of `common/languages/autoIndent.js`

use crate::auto_indent::{
    enter_action, inherit_indent_for_line, is_blank, leading_whitespace, normalize,
    processed_line_text, rules_of, shift, unshift, Doc, EnterResult, Virtual,
};
use crate::cursor::{first_non_whitespace_column, CursorConfig};
use crate::edit_ops::{After, CommandPlan};
use crate::indent::tracked_stickiness;
use crate::language_config::{auto_indent, indent_mask, IndentAction};
use crate::lines::{at, edit, last_non_whitespace, max_column, text};
use crate::model::{is_js_whitespace, Edit, TextModel};
use crate::position::{Position, Range, Selection};
use crate::tracking::Stickiness;

const NEWLINE: u16 = b'\n' as u16;
const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;
/// `StandardTokenType.String`.
const STRING: u8 = 2;

/// `getSpaceCnt`: the width of an indentation, with every tab counted as a full tab size.
fn space_count(indentation: &[u16], cfg: &CursorConfig) -> i64 {
    let width = |&u: &u16| if u == TAB { cfg.tab_size as i64 } else { 1 };
    indentation.iter().map(width).sum()
}

/// `generateIndent`.
fn generate_indent(spaces: i64, cfg: &CursorConfig) -> Vec<u16> {
    let mut spaces = spaces.max(0) as usize;
    let mut indent = Vec::new();
    if !cfg.insert_spaces {
        indent.resize(spaces / cfg.tab_size, TAB);
        spaces %= cfg.tab_size;
    }
    indent.resize(indent.len() + spaces, SPACE);
    indent
}

/// `str.replace(/^\s+/, '')`.
fn trim_start(text: &[u16]) -> &[u16] {
    let start = text.iter().position(|&u| !is_js_whitespace(u));
    &text[start.unwrap_or(text.len())..]
}

/// `getGoodIndentForLine`: the indentation that `line` should have by the lines above it.
fn good_indent(
    doc: &mut Doc,
    cfg: &CursorConfig,
    language: &str,
    line: usize,
) -> Result<Option<Vec<u16>>, String> {
    if cfg.auto_indent < auto_indent::FULL {
        return Ok(None);
    }
    let support = doc.support(language)?;
    if support.indent.is_none() {
        return Ok(None);
    }
    let rules = rules_of(&support)?;
    let Some(inherit) = inherit_indent_for_line(doc, cfg.auto_indent, line, true)? else {
        return Ok(None);
    };
    let decrease =
        |doc: &mut Doc| Ok::<_, String>(rules.should_decrease(&processed_line_text(doc, line)?));
    if let Some(from) = inherit.line {
        // The enter rule applies while there are only blank lines in between.
        let near = (from..line.saturating_sub(1)).all(|between| is_blank(&doc.text(between)));
        let source = doc.text(from);
        let action = support
            .enter
            .as_ref()
            .filter(|_| near)
            .and_then(|enter| enter.on_enter(cfg.auto_indent, &[], &source, &[]));
        if let Some(action) = action {
            let mut indentation = leading_whitespace(&source);
            let removed = action.remove_text.unwrap_or(0);
            indentation.truncate(indentation.len().saturating_sub(removed));
            indentation = match action.indent_action {
                IndentAction::Indent | IndentAction::IndentOutdent => shift(cfg, &indentation),
                IndentAction::Outdent => unshift(cfg, &indentation),
                IndentAction::None => indentation,
            };
            if decrease(doc)? {
                indentation = unshift(cfg, &indentation);
            }
            indentation.extend(action.append_text.iter().flat_map(|t| t.encode_utf16()));
            return Ok(Some(leading_whitespace(&indentation)));
        }
    }
    Ok(Some(match (decrease(doc)?, inherit.indent) {
        (true, false) => unshift(cfg, &inherit.indentation),
        (false, true) => shift(cfg, &inherit.indentation),
        _ => inherit.indentation,
    }))
}

/// `good_indent` on a virtual model.
fn good_indent_in(
    doc: &mut Doc,
    cfg: &CursorConfig,
    language: &str,
    line: usize,
    model: Virtual,
) -> Result<Option<Vec<u16>>, String> {
    doc.virt = Some(model);
    let indent = good_indent(doc, cfg, language, line);
    doc.virt = None;
    indent
}

/// `getIndentMetadata`: how the raw text of a line matches the rules of the model's language.
fn indent_metadata(doc: &Doc, line: usize) -> Result<Option<u8>, String> {
    let support = doc.support(&doc.model_language())?;
    Ok(support
        .indent
        .as_ref()
        .filter(|_| line >= 1 && line <= doc.model.line_count())
        .map(|rules| rules.indent_metadata(&doc.model_text(line))))
}

/// `shouldAutoIndent`.
fn should_auto_indent(doc: &mut Doc, cfg: &CursorConfig, s: Range) -> Result<bool, String> {
    if cfg.auto_indent < auto_indent::FULL || !doc.is_cheap(s.start.line)? {
        return Ok(false);
    }
    let language = doc.language_at(s.start.line, 1)?;
    if language != doc.language_at(s.end.line, 1)? {
        return Ok(false);
    }
    Ok(doc.support(&language)?.indent.is_some())
}

/// `parseEnterResult`: how far `line` moves when the enter rule above it applies.
fn enter_offset(
    doc: &Doc,
    cfg: &CursorConfig,
    line: usize,
    enter: Option<EnterResult>,
) -> Result<Option<i64>, String> {
    let Some(enter) = enter else {
        return Ok(None);
    };
    let mut prefix = enter.indentation;
    if enter.indent_action == IndentAction::Outdent {
        prefix = unshift(cfg, &prefix);
    }
    if enter.indent_action != IndentAction::IndentOutdent {
        prefix.extend(enter.append_text);
    }
    let content = doc.model_text(line);
    let wanted = trim_start(&prefix);
    let found = wanted.is_empty()
        || trim_start(&content)
            .windows(wanted.len())
            .any(|w| w == wanted);
    if !found {
        return Ok(None);
    }
    let mut indentation = leading_whitespace(&prefix);
    if indent_metadata(doc, line)?.is_some_and(|m| m & indent_mask::DECREASE != 0) {
        indentation = unshift(cfg, &indentation);
    }
    let old = space_count(&leading_whitespace(&content), cfg);
    Ok(Some(space_count(&indentation, cfg) - old))
}

/// `matchEnterRule`: the enter rule of the nearest line with text, from `above` up, applied to `line`.
fn match_enter_rule(
    doc: &mut Doc,
    cfg: &CursorConfig,
    line: usize,
    above: usize,
) -> Result<Option<i64>, String> {
    let source = (1..=above)
        .rev()
        .find(|&l| last_non_whitespace(&doc.model_text(l)).is_some());
    match source {
        Some(source) if line <= doc.model.line_count() => enter_rule_at(doc, cfg, line, source),
        _ => Ok(None),
    }
}

/// The enter rule at the end of `source`, applied to `line`.
fn enter_rule_at(
    doc: &mut Doc,
    cfg: &CursorConfig,
    line: usize,
    source: usize,
) -> Result<Option<i64>, String> {
    let end = at(source, max_column(doc.model, source));
    let enter = enter_action(doc, cfg.auto_indent, Range::new(end, end))?;
    enter_offset(doc, cfg, line, enter)
}

/// The edits that move the indentation of the lines `first..=last` by `offset` columns. There are none for 0, although
/// the indentation may not be written as `generate_indent` writes it.
fn offset_lines(
    model: &TextModel,
    cfg: &CursorConfig,
    first: usize,
    last: usize,
    offset: i64,
) -> Vec<Edit> {
    if offset == 0 {
        return Vec::new();
    }
    (first..=last)
        .filter_map(|line| {
            let old = leading_whitespace(&text(model, line));
            let new = generate_indent(space_count(&old, cfg) + offset, cfg);
            (new != old).then(|| edit(indentation_range(line, &old), new))
        })
        .collect()
}

fn indentation_range(line: usize, indentation: &[u16]) -> Range {
    Range::new(at(line, 1), at(line, indentation.len() + 1))
}

/// `MoveLinesCommand` for each selection.
pub(crate) fn move_lines(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
    down: bool,
) -> Result<Vec<Option<CommandPlan>>, String> {
    selections
        .iter()
        .map(|&s| move_lines_command(doc, cfg, s, down).map(Some))
        .collect()
}

fn move_lines_command(
    doc: &mut Doc,
    cfg: &CursorConfig,
    original: Selection,
    down: bool,
) -> Result<CommandPlan, String> {
    let range = original.range();
    let at_edge = if down {
        range.end.line == doc.model.line_count()
    } else {
        range.start.line == 1
    };
    if at_edge {
        return Ok(CommandPlan::tracking(doc.model, Vec::new(), original));
    }
    let mut s = original;
    let end_down = range.start.line < range.end.line && range.end.column == 1;
    if end_down {
        let line = range.end.line - 1;
        s = s.with_end(at(line, max_column(doc.model, line)));
    }
    let (first, last) = (s.range().start.line, s.range().end.line);
    let mut keep_empty = false;
    let mut shrink = false;
    let edits = if first == last && max_column(doc.model, first) == 1 {
        let other = if down { first + 1 } else { first - 1 };
        let end = at(other, max_column(doc.model, other));
        s = Selection::caret(at(other, 1));
        if end.column == 1 {
            keep_empty = true;
            vec![edit(Range::new(at(1, 1), at(1, 1)), Vec::new())]
        } else {
            vec![
                edit(
                    Range::new(at(first, 1), at(first, 1)),
                    text(doc.model, other),
                ),
                edit(Range::new(at(other, 1), end), Vec::new()),
            ]
        }
    } else {
        let auto = should_auto_indent(doc, cfg, s.range())?;
        let (mut edits, offset) = if down {
            move_down(doc, cfg, first, last, auto)?
        } else {
            move_up(doc, cfg, first, last, auto)?
        };
        let block = offset_lines(doc.model, cfg, first, last, offset);
        // The selection ends in the indentation of the last line, which goes away.
        shrink = block.last().is_some_and(|e| {
            e.range.end.line == last
                && e.text.is_empty()
                && s.range().end.column <= e.range.end.column
        });
        edits.extend(block);
        edits
    };
    Ok(CommandPlan {
        keep_empty,
        ..CommandPlan::untracked(
            edits,
            After::Moved {
                selection: s,
                stickiness: tracked_stickiness(doc.model, s),
                end_down,
                shrink,
            },
        )
    })
}

/// The line below the block goes above it. Returns the edits, and how far the block's indentation moves.
fn move_down(
    doc: &mut Doc,
    cfg: &CursorConfig,
    first: usize,
    last: usize,
    auto: bool,
) -> Result<(Vec<Edit>, i64), String> {
    let moving = last + 1;
    let moving_text = doc.model_text(moving);
    let mut inserted = moving_text.clone();
    let mut offset = 0;
    if auto {
        let old = space_count(&leading_whitespace(&moving_text), cfg);
        let language = doc.language_at(moving, 1)?;
        let new = match match_enter_rule(doc, cfg, moving, first - 1)? {
            Some(moved) => Some(old + moved),
            None => {
                let model = Virtual {
                    line_of: Box::new(move |l| if l == first { moving } else { l }),
                    text: None,
                };
                good_indent_in(doc, cfg, &language, first, model)?
                    .map(|indent| space_count(&indent, cfg))
                    .filter(|&new| new != old)
            }
        };
        if let Some(new) = new {
            inserted = generate_indent(new, cfg);
            inserted.extend_from_slice(trim_start(&moving_text));
        }
        // `matchEnterRuleMovingDown`: the moved line is the one above the block now.
        let matched = if last_non_whitespace(&inserted).is_some() {
            enter_rule_at(doc, cfg, first, moving)?
        } else {
            match_enter_rule(doc, cfg, first, first - 1)?
        };
        offset = match matched {
            Some(offset) => offset,
            None => {
                let model = Virtual {
                    line_of: Box::new(move |l| {
                        if l == first {
                            moving
                        } else if l > first && l <= moving {
                            l - 1
                        } else {
                            l
                        }
                    }),
                    text: Some((first, inserted.clone())),
                };
                let good = good_indent_in(doc, cfg, &language, first + 1, model)?;
                offset_to(doc, cfg, first, good)
            }
        };
    }
    inserted.push(NEWLINE);
    let edits = vec![
        edit(
            Range::new(
                at(last, max_column(doc.model, last)),
                at(moving, moving_text.len() + 1),
            ),
            Vec::new(),
        ),
        edit(Range::new(at(first, 1), at(first, 1)), inserted),
    ];
    Ok((edits, offset))
}

/// The line above the block goes below it. Returns the edits, and how far the block's indentation moves.
fn move_up(
    doc: &mut Doc,
    cfg: &CursorConfig,
    first: usize,
    last: usize,
    auto: bool,
) -> Result<(Vec<Edit>, i64), String> {
    let moving = first - 1;
    let end = at(last, max_column(doc.model, last));
    let mut inserted = vec![NEWLINE];
    inserted.extend(doc.model_text(moving));
    let edits = vec![
        edit(Range::new(at(moving, 1), at(first, 1)), Vec::new()),
        edit(Range::new(end, end), inserted),
    ];
    if !auto {
        return Ok((edits, 0));
    }
    let offset = match match_enter_rule(doc, cfg, first, first.saturating_sub(2))? {
        Some(offset) => offset,
        None => {
            let model = Virtual {
                line_of: Box::new(move |l| if l == moving { first } else { l }),
                text: None,
            };
            let language = doc.language_at(first, 1)?;
            let good = good_indent_in(doc, cfg, &language, moving, model)?;
            offset_to(doc, cfg, first, good)
        }
    };
    Ok((edits, offset))
}

/// How far a line is from the indentation it should have.
fn offset_to(doc: &Doc, cfg: &CursorConfig, line: usize, good: Option<Vec<u16>>) -> i64 {
    let old = leading_whitespace(&doc.model_text(line));
    good.map_or(0, |good| space_count(&good, cfg) - space_count(&old, cfg))
}

/// `editor.action.indentationToSpaces` and `editor.action.indentationToTabs`, up to the change of the options.
pub(crate) fn convert_indentation(
    model: &TextModel,
    cfg: &CursorConfig,
    primary: Selection,
    to_spaces: bool,
) -> Vec<Option<CommandPlan>> {
    let mut edits = Vec::new();
    for line in 1..=model.line_count() {
        let content = text(model, line);
        let length = match first_non_whitespace_column(model, line) {
            0 => content.len(),
            column => column - 1,
        };
        if length == 0 {
            continue;
        }
        let old = &content[..length];
        let mut new = Vec::new();
        let mut i = 0;
        while i < length {
            let run = &old[i..(i + cfg.tab_size).min(length)];
            if to_spaces && old[i] == TAB {
                new.resize(new.len() + cfg.tab_size, SPACE);
            } else if !to_spaces && run.len() == cfg.tab_size && run.iter().all(|&u| u == SPACE) {
                new.push(TAB);
                i += cfg.tab_size;
                continue;
            } else {
                new.push(old[i]);
            }
            i += 1;
        }
        edits.push(edit(indentation_range(line, old), new));
    }
    vec![Some(CommandPlan::tracking(model, edits, primary))]
}

/// `getReindentEditOperations`: every line after the first gets the indentation that the lines above it ask for.
pub(crate) fn reindent(
    doc: &mut Doc,
    cfg: &CursorConfig,
    first: usize,
    last: usize,
) -> Result<Vec<Edit>, String> {
    if doc.model.line_count() == 1 && max_column(doc.model, 1) == 1 {
        return Ok(Vec::new());
    }
    let support = doc.support(&doc.model_language())?;
    let Some(rules) = support.indent.as_ref() else {
        return Ok(Vec::new());
    };
    let last = last.min(doc.model.line_count());
    let mut line = first;
    while line <= last && rules.should_ignore(&processed_line_text(doc, line)?) {
        line += 1;
    }
    if line + 1 > last {
        return Ok(Vec::new());
    }

    // The indentation of the block, and the one of the next line. A line that only indents the next line makes them
    // differ.
    let mut block = leading_whitespace(&doc.model_text(line));
    let mut next = block.clone();
    let processed = processed_line_text(doc, line)?;
    if rules.should_increase(&processed) {
        block = shift(cfg, &block);
        next = block.clone();
    } else if rules.should_indent_next_line(&processed) {
        next = shift(cfg, &next);
    }

    let mut edits = Vec::new();
    for line in line + 1..=last {
        // `doesLineStartWithString`
        if doc.is_cheap(line)? && doc.model_line(line)?.toks[0].std() == STRING {
            continue;
        }
        let old = leading_whitespace(&doc.model_text(line));
        let processed = processed_line_text(doc, line)?;
        // The line as it reads with the indentation it was going to get.
        let mut indented = next.clone();
        indented.extend_from_slice(&processed[leading_whitespace(&processed).len()..]);
        if rules.should_decrease(&indented) {
            next = unshift(cfg, &next);
            block = unshift(cfg, &block);
        }
        if old != next {
            edits.push(Edit {
                force_move_markers: true,
                ..edit(indentation_range(line, &old), normalize(cfg, &next))
            });
        }
        if rules.should_ignore(&processed) {
            continue;
        }
        if rules.should_increase(&indented) {
            block = shift(cfg, &block);
            next = block.clone();
        } else if rules.should_indent_next_line(&indented) {
            next = shift(cfg, &next);
        } else {
            next = block.clone();
        }
    }
    Ok(edits)
}

/// `editor.action.reindentselectedlines`.
pub(crate) fn reindent_selections(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selections: &[Selection],
) -> Result<Vec<Edit>, String> {
    let mut edits = Vec::new();
    for s in selections {
        let Range { start, end } = s.range();
        let last = end.line - usize::from(start.line != end.line && end.column == 1);
        if start.line == 1 && last == 1 {
            continue;
        }
        edits.extend(reindent(doc, cfg, (start.line - 1).max(1), last)?);
    }
    Ok(edits)
}

/// `AutoIndentOnPaste.trigger`: the command that indents pasted lines, or `None` when they stay as they are.
pub(crate) fn indent_pasted(
    doc: &mut Doc,
    cfg: &CursorConfig,
    selection: Selection,
    range: Range,
    within_string: bool,
) -> Result<Option<CommandPlan>, String> {
    if pasted_only_whitespace(doc.model, range)
        || (!within_string && (in_string(doc, range.start)? || in_string(doc, range.end)?))
        || !doc.is_cheap(range.start.line)?
    {
        return Ok(None);
    }
    let language = doc.model_language();
    let first = range.start.line;
    let mut first_text = doc.model_text(first);
    let mut edits = Vec::new();
    let before = &first_text[..(range.start.column - 1).min(first_text.len())];
    if is_blank(before) {
        if let Some(indent) = good_indent(doc, cfg, &language, first)? {
            let old = leading_whitespace(&first_text);
            let new = space_count(&indent, cfg);
            if new != space_count(&old, cfg) {
                let new = generate_indent(new, cfg);
                first_text.splice(..old.len(), new.iter().copied());
                edits.push(edit(indentation_range(first, &old), new));
            } else if matches!(
                indent_metadata(doc, first)?,
                Some(0 | indent_mask::UNINDENT)
            ) {
                return Ok(None);
            }
        }
    }
    let mut line = first;
    while line < range.end.line && is_blank(&doc.model_text(line + 1)) {
        line += 1;
    }
    if line != range.end.line {
        let model = Virtual {
            line_of: Box::new(|l| l),
            text: Some((first, first_text)),
        };
        let good = good_indent_in(doc, cfg, &language, line + 1, model)?;
        let offset = offset_to(doc, cfg, line + 1, good);
        edits.extend(offset_lines(
            doc.model,
            cfg,
            line + 1,
            range.end.line,
            offset,
        ));
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let caret = selection.active;
    let stickiness = match edits.as_slice() {
        [only] if selection.is_empty() && only.range.start == caret => {
            Stickiness::GrowsOnlyWhenTypingBefore
        }
        [only] if selection.is_empty() && only.range.end == caret => {
            Stickiness::GrowsOnlyWhenTypingAfter
        }
        _ => tracked_stickiness(doc.model, selection),
    };
    Ok(Some(CommandPlan::untracked(
        edits,
        After::Tracked {
            selection,
            stickiness,
            stays_put: false,
        },
    )))
}

/// `rangeContainsOnlyWhitespaceCharacters`. The first and the last line are trimmed as JavaScript trims, and the lines
/// between them may hold only spaces and tabs.
fn pasted_only_whitespace(model: &TextModel, range: Range) -> bool {
    let Range { start, end } = range;
    let covered = model.value_in_range_units(range);
    covered.iter().all(|&u| is_js_whitespace(u))
        && (start.line + 1..end.line).all(|line| first_non_whitespace_column(model, line) == 0)
}

/// Whether the token at a position is a string.
fn in_string(doc: &mut Doc, position: Position) -> Result<bool, String> {
    if !doc.is_cheap(position.line)? {
        return Ok(false);
    }
    doc.force(position.line)?;
    let line = doc.model_line(position.line)?;
    Ok(line.toks[line.find_index(position.column as i64 - 1)].std() == STRING)
}
