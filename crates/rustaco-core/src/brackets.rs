//! Bracket pairs (`model/bracketPairsTextModelPart`): the bracket tokenizer, the parser of the bracket pair tree,
//! and the two questions typing asks it, `hasUnmatchedClosingBracketAfter` and `findMatchingBracketUp`.
//!
//! Monaco keeps the tree and repairs it after each edit. The port keeps the brackets of each line, and pairs them
//! again for each question. The pairs are the same, because Monaco reuses a part of the tree only where a parse of
//! the whole document gives the same part.

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use crate::auto_indent::Line;
use crate::js_regex::Regex;
use crate::language_config::{escape_regexp, is_word_char};
use crate::language_support::{conf_brackets, lower, LanguageSupport, RichBracket};
use crate::model::TextModel;
use crate::monarch::Registry;
use crate::position::{Position, Range};
use crate::token_theme::STD_OTHER;

/// `canBuildAST`: a longer document has no tree.
pub(crate) const MAX_TREE_LENGTH: usize = 50_000 * 100;

/// `parseChild`: an opening bracket below this many pairs is text (`level > 300`, two levels for each pair).
pub(crate) const MAX_DEPTH: usize = 150;

/// A bracket text of a language, as a token of the parser.
#[derive(Debug)]
pub(crate) struct Kind {
    language: String,
    text: String,
    pub(crate) closing: bool,
    /// The dense key of an opening bracket, or of the first opening bracket that a closing one closes.
    pub(crate) id: u32,
    /// The keys of the opening brackets: its own, or those that a closing bracket closes.
    pub(crate) ids: Vec<u32>,
    /// The opening texts that a closing bracket closes as a coloured pair.
    colorized: Vec<String>,
}

impl Kind {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// `closesColorized(openingBracket)`.
    pub(crate) fn closes_colorized(&self, opening: &Kind) -> bool {
        self.language == opening.language && self.colorized.contains(&opening.text)
    }
}

/// A bracket on a line, as 0-based columns.
#[derive(Clone, Debug)]
pub(crate) struct Hit {
    start: usize,
    end: usize,
    pub(crate) kind: Rc<Kind>,
}

impl Hit {
    /// The ends of the bracket on a 1-based line, as `offset` gives them.
    pub(crate) fn offsets(&self, line: usize) -> (i64, i64) {
        (
            offset(line - 1, self.start as i64),
            offset(line - 1, self.end as i64),
        )
    }
}

/// `LanguageBracketsConfiguration`, and the `BracketTokens` made from it.
pub(crate) struct TreeBrackets {
    opening: Vec<String>,
    /// Each closing text with the opening texts it closes.
    closing: Vec<(String, Vec<String>)>,
    regex: Option<Regex>,
    tokens: HashMap<String, Rc<Kind>>,
}

impl TreeBrackets {
    pub(crate) fn from_conf(
        reg: &Registry,
        language: &str,
        conf: &Value,
    ) -> Result<TreeBrackets, String> {
        let valid = |key: &str| {
            conf_brackets(conf, key).map(|mut list| {
                list.retain(|(o, c)| !o.is_empty() && !c.is_empty());
                list
            })
        };
        let brackets = valid("brackets").unwrap_or_default();
        // Without a setting, every bracket is coloured except `<` with `>`, which many languages also compare with.
        let colorized = valid("colorizedBracketPairs").unwrap_or_else(|| {
            let mut list = brackets.clone();
            list.retain(|(open, close)| !(open == "<" && close == ">"));
            list
        });
        let mut opening: Vec<String> = Vec::new();
        let mut closing: Vec<(String, Vec<String>)> = Vec::new();
        for (open, close) in brackets.iter().chain(&colorized) {
            if !opening.contains(open) {
                opening.push(open.clone());
            }
            let index = closing.iter().position(|(c, _)| c == close);
            let index = index.unwrap_or_else(|| {
                closing.push((close.clone(), Vec::new()));
                closing.len() - 1
            });
            if !closing[index].1.contains(open) {
                closing[index].1.push(open.clone());
            }
        }

        // A closing bracket replaces an opening one with the same text.
        let mut tokens = HashMap::new();
        for text in &opening {
            let id = reg.bracket_key(language, text);
            tokens.insert(
                text.clone(),
                Rc::new(Kind {
                    language: language.to_string(),
                    text: text.clone(),
                    closing: false,
                    id,
                    ids: vec![id],
                    colorized: Vec::new(),
                }),
            );
        }
        for (text, opens) in &closing {
            let ids: Vec<u32> = opens.iter().map(|o| reg.bracket_key(language, o)).collect();
            tokens.insert(
                text.clone(),
                Rc::new(Kind {
                    language: language.to_string(),
                    text: text.clone(),
                    closing: true,
                    id: ids[0],
                    ids,
                    colorized: colorized
                        .iter()
                        .filter(|(_, close)| close == text)
                        .map(|(open, _)| open.clone())
                        .collect(),
                }),
            );
        }
        let mut texts: Vec<&String> = tokens.keys().collect();
        texts.sort_by(|a, b| b.encode_utf16().cmp(a.encode_utf16()));
        let regex = if texts.is_empty() {
            None
        } else {
            let source = texts
                .iter()
                .map(|t| tree_piece(t))
                .collect::<Vec<_>>()
                .join("|");
            let source: Vec<u16> = source.encode_utf16().collect();
            Some(Regex::new(&source, "gi").map_err(|e| e.0)?)
        };
        Ok(TreeBrackets {
            opening,
            closing,
            regex,
            tokens,
        })
    }
}

/// `prepareBracketForRegExp` of the tree: a word boundary on each side that is a word character or a space.
fn tree_piece(text: &str) -> String {
    let word = |c: Option<char>| c.is_some_and(|c| is_word_char(c) || c == ' ');
    let mut piece = escape_regexp(text);
    if word(text.chars().next()) {
        piece.insert_str(0, "\\b");
    }
    if word(text.chars().last()) {
        piece.push_str("\\b");
    }
    piece
}

/// `NonPeekableTextBufferTokenizer` on one line: the brackets in the tokens that are not strings, comments or
/// regular expressions. The pattern runs on the rest of the token after each bracket, so a word boundary sees the
/// end of that bracket as the start of the text.
fn scan_line(reg: &Registry, line: &Line) -> Result<Vec<Hit>, String> {
    let mut hits = Vec::new();
    if !line.balanced {
        return Ok(hits);
    }
    for tok in line.toks.iter().filter(|t| t.std() == STD_OTHER) {
        let support = LanguageSupport::get(reg, &tok.language)?;
        let Some(regex) = &support.tree.regex else {
            continue;
        };
        let end = tok.end.min(line.text.len());
        let mut at = tok.start.min(end);
        while at < end {
            let Some(m) = regex.exec(&line.text[at..end], 0) else {
                break;
            };
            let text = String::from_utf16_lossy(&line.text[at + m.start..at + m.end]);
            // A bracket whose configuration has capital letters is not found, and ends the token.
            let Some(kind) = support.tree.tokens.get(&text.to_lowercase()) else {
                break;
            };
            hits.push(Hit {
                start: at + m.start,
                end: at + m.start + kind.text.encode_utf16().count(),
                kind: kind.clone(),
            });
            at += m.start + kind.text.encode_utf16().count();
        }
    }
    Ok(hits)
}

/// A position as Monaco's `Length` compares it: the line, then the column. The column may be -1.
pub(crate) fn offset(line: usize, column: i64) -> i64 {
    ((line as i64) << 26) + column
}

struct ParsedPair {
    opening: Hit,
    line: usize,
    start: i64,
    end: i64,
}

#[derive(Default)]
struct Parsed {
    /// In the order of their opening brackets.
    pairs: Vec<ParsedPair>,
    /// Closing brackets that close nothing.
    orphans: Vec<(i64, Rc<Kind>)>,
}

pub(crate) fn intersects(a: &[u32], b: &[u32]) -> bool {
    a.iter().any(|id| b.contains(id))
}

/// `parseDocument`, without the recursion: a closing bracket ends every open pair up to the one it closes. When it
/// closes none of the open pairs, it ends nothing.
fn parse(model: &mut TextModel, reg: &Registry) -> Result<Parsed, String> {
    struct Frame {
        pair: usize,
        opened: Vec<u32>,
    }
    let mut parsed = Parsed::default();
    let mut stack: Vec<Frame> = Vec::new();
    let line_count = model.line_count();
    for line in 1..=line_count {
        for hit in line_hits(model, reg, line)?.iter() {
            let (start, end) = hit.offsets(line);
            if !hit.kind.closing {
                if stack.len() >= MAX_DEPTH {
                    continue;
                }
                let mut opened = stack.last().map_or(Vec::new(), |f| f.opened.clone());
                if !opened.contains(&hit.kind.id) {
                    opened.push(hit.kind.id);
                }
                stack.push(Frame {
                    pair: parsed.pairs.len(),
                    opened,
                });
                parsed.pairs.push(ParsedPair {
                    opening: hit.clone(),
                    line,
                    start,
                    end: i64::MAX,
                });
                continue;
            }
            loop {
                let frame = stack.pop_if(|f| intersects(&hit.kind.ids, &f.opened));
                let Some(frame) = frame else {
                    parsed.orphans.push((start, hit.kind.clone()));
                    break;
                };
                let pair = &mut parsed.pairs[frame.pair];
                let kind = &pair.opening.kind;
                if hit.kind.id == kind.id || intersects(&hit.kind.ids, &kind.ids) {
                    pair.end = end;
                    break;
                }
                pair.end = start;
            }
        }
    }
    Ok(parsed)
}

pub(crate) fn line_hits(
    model: &mut TextModel,
    reg: &Registry,
    line: usize,
) -> Result<Rc<Vec<Hit>>, String> {
    if let Some(hits) = model.line_hits(line) {
        return Ok(hits);
    }
    let hits = scan_model_line(model, reg, line)?;
    model.store_line_hits(line, hits.clone());
    Ok(hits)
}

/// The brackets of a line with the tokens it has now.
pub(crate) fn scan_model_line(
    model: &mut TextModel,
    reg: &Registry,
    line: usize,
) -> Result<Rc<Vec<Hit>>, String> {
    let tokens = Line::of_model(model, reg, line)?;
    Ok(Rc::new(scan_line(reg, &tokens)?))
}

/// `getLanguageIdAtPosition` of a valid position.
fn language_at(model: &mut TextModel, reg: &Registry, at: Position) -> Result<String, String> {
    Ok(Line::of_model(model, reg, at.line)?.language_at(at.column as i64 - 1))
}

/// `hasUnmatchedClosingBracketAfter(position, openingBracket)`.
pub(crate) fn has_unmatched_closing_bracket_after(
    model: &mut TextModel,
    reg: &Registry,
    position: Position,
    opening: &[u16],
) -> Result<bool, String> {
    let position = model.validate_position(position);
    let language = language_at(model, reg, position)?;
    let support = LanguageSupport::get(reg, &language)?;
    let opening = String::from_utf16_lossy(opening);
    if !support.tree.opening.contains(&opening) || model.length() > MAX_TREE_LENGTH {
        return Ok(false);
    }
    let last = model.line_count();
    if !model
        .has_accurate_tokens(reg, last)
        .map_err(|e| e.to_string())?
    {
        return Ok(false);
    }
    let Some(token) = support.tree.tokens.get(&opening.to_lowercase()) else {
        return Ok(false);
    };
    if token.closing {
        return Ok(false);
    }
    let from = offset(position.line - 1, position.column as i64 - 1);
    Ok(parse(model, reg)?
        .orphans
        .iter()
        .any(|(at, kind)| *at >= from && kind.ids.contains(&token.id)))
}

/// `findMatchingBracketUp(bracket, position)`: the range of the opening bracket. `column` may be 0, the column of a
/// bracket that is not on the line as it was typed.
pub(crate) fn find_matching_bracket_up(
    model: &mut TextModel,
    reg: &Registry,
    bracket: &[u16],
    line: usize,
    column: usize,
) -> Result<Option<Range>, String> {
    let position = model.validate_position(Position::new(line, column.max(1)));
    let language = language_at(model, reg, position)?;
    let support = LanguageSupport::get(reg, &language)?;
    if model.length() > MAX_TREE_LENGTH {
        let bracket = lower(bracket);
        return match support.rich.as_ref().and_then(|r| r.group_of(&bracket)) {
            Some(group) => scan_up(model, reg, &language, group, position),
            None => Ok(None),
        };
    }
    let bracket = String::from_utf16_lossy(bracket);
    let Some((_, opens)) = support.tree.closing.iter().find(|(c, _)| *c == bracket) else {
        return Ok(None);
    };
    let at = offset(line - 1, column as i64 - 1);
    let parsed = parse(model, reg)?;
    let found = parsed.pairs.iter().rev().find(|p| {
        let kind = &p.opening.kind;
        p.start <= at && at <= p.end && kind.language == language && opens.contains(&kind.text)
    });
    Ok(found.map(|p| {
        Range::new(
            Position::new(p.line, p.opening.start + 1),
            Position::new(p.line, p.opening.end + 1),
        )
    }))
}

/// `_findMatchingBracketUp`, the search of a document too long for a tree: it counts the brackets of one group
/// upwards from the position. Monaco gives up after 500 ms, and the port does not.
fn scan_up(
    model: &mut TextModel,
    reg: &Registry,
    language: &str,
    group: &RichBracket,
    position: Position,
) -> Result<Option<Range>, String> {
    let mut count = -1i64;
    for number in (1..=position.line).rev() {
        let line = Line::of_model(model, reg, number)?;
        let (mut index, mut start, mut end) =
            (line.toks.len() - 1, line.text.len(), line.text.len());
        if number == position.line {
            index = line.find_index(position.column as i64 - 1);
            start = position.column - 1;
            end = start;
        }
        let mut previous_searched = true;
        for tok in line.toks[..=index].iter().rev() {
            let search = tok.language == language && tok.std() == STD_OTHER;
            if search {
                start = tok.start;
                if !previous_searched {
                    end = tok.end;
                }
            } else if previous_searched && start != end {
                if let Some(r) = scan_text_up(&line.text, group, number, start, end, &mut count) {
                    return Ok(Some(r));
                }
            }
            previous_searched = search;
        }
        if previous_searched && start != end {
            if let Some(r) = scan_text_up(&line.text, group, number, start, end, &mut count) {
                return Ok(Some(r));
            }
        }
    }
    Ok(None)
}

fn scan_text_up(
    text: &[u16],
    group: &RichBracket,
    line: usize,
    start: usize,
    mut end: usize,
    count: &mut i64,
) -> Option<Range> {
    while let Some((from, to)) = last_match(&group.reversed, &text[start..end]) {
        let found = lower(&text[start + from..start + to]);
        if group.open.contains(&found) {
            *count += 1;
        } else if group.close.contains(&found) {
            *count -= 1;
        }
        if *count == 0 {
            return Some(Range::new(
                Position::new(line, start + from + 1),
                Position::new(line, start + to + 1),
            ));
        }
        end = start + from;
    }
    None
}

/// `BracketsUtils.findPrevBracketInRange`: the last match in a text, found by a reversed pattern in the reversed
/// text. The offsets are those of the text.
pub(crate) fn last_match(reversed: &Regex, text: &[u16]) -> Option<(usize, usize)> {
    let backwards: Vec<u16> = text.iter().rev().copied().collect();
    let m = reversed.exec(&backwards, 0)?;
    Some((text.len() - m.end, text.len() - m.start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monarch::bundled_registry;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn unmatched(language: &str, text: &str, line: usize, column: usize, open: &str) -> bool {
        let reg = bundled_registry();
        let mut model = TextModel::new(text);
        model.set_language_id(language);
        model.assume_background_complete();
        let at = Position::new(line, column);
        has_unmatched_closing_bracket_after(&mut model, &reg, at, &units(open)).unwrap()
    }

    fn matching(language: &str, text: &str, line: usize, column: usize) -> Option<(usize, usize)> {
        let reg = bundled_registry();
        let mut model = TextModel::new(text);
        model.set_language_id(language);
        model.assume_background_complete();
        find_matching_bracket_up(&mut model, &reg, &units("}"), line, column)
            .unwrap()
            .map(|r| (r.start.line, r.start.column))
    }

    #[test]
    fn an_orphan_after_the_position_is_unmatched() {
        assert!(unmatched("javascript", "a )", 1, 1, "("));
        assert!(!unmatched("javascript", "a ()", 1, 1, "("));
        assert!(!unmatched("javascript", ") a", 1, 3, "("));
        assert!(!unmatched("javascript", "a // )", 1, 1, "("));
        assert!(!unmatched("javascript", "a ]", 1, 1, "("));
    }

    #[test]
    fn plain_text_has_brackets() {
        assert!(unmatched("plaintext", "x\n)", 1, 1, "("));
    }

    #[test]
    fn the_innermost_open_bracket_matches() {
        assert_eq!(matching("javascript", "a {\n  b {\n  ", 3, 3), Some((2, 5)));
        assert_eq!(
            matching("javascript", "a {\n  b {}\n  ", 3, 3),
            Some((1, 3))
        );
        assert_eq!(matching("javascript", "a (\n  ", 2, 3), None);
    }

    #[test]
    fn a_closer_ends_the_unclosed_pairs_inside() {
        // The `[` is never closed, so the `}` ends it and closes the `{`.
        assert_eq!(matching("javascript", "a {\n[\n}\n{\n", 5, 1), Some((4, 1)));
        assert_eq!(matching("javascript", "{ [ } ", 1, 7), None);
    }
}
