//! Bracket pairs (`model/bracketPairsTextModelPart`): the brackets of a language, and the two questions typing asks the
//! tree of `bracket_tree.rs`, `hasUnmatchedClosingBracketAfter` and `findMatchingBracketUp`.

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use crate::auto_indent::Line;
use crate::bracket_tree::{add, length_at, range_between, Ids, Length, Node, NodeKind};
use crate::js_regex::Regex;
use crate::language_config::{escape_regexp, is_word_char};
use crate::language_support::{conf_brackets, lower, LanguageSupport, RichBracket};
use crate::model::TextModel;
use crate::monarch::Registry;
use crate::position::{Position, Range};
use crate::token_theme::STD_OTHER;

/// `canBuildAST`: a longer document has no tree.
pub(crate) const MAX_TREE_LENGTH: usize = 50_000 * 100;

/// The queries of the tree do not go deeper than this many pairs.
pub(crate) const MAX_LEVEL: i64 = 200;

/// A bracket text of a language, as a token of the parser.
#[derive(Debug)]
pub(crate) struct Kind {
    language: String,
    text: String,
    pub(crate) closing: bool,
    /// The dense key of an opening bracket, or of the first opening bracket that a closing one closes.
    pub(crate) id: u32,
    /// The keys of the opening brackets: its own, or those that a closing bracket closes.
    pub(crate) ids: Ids,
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

/// `LanguageBracketsConfiguration`, and the `BracketTokens` made from it.
pub(crate) struct TreeBrackets {
    opening: Vec<String>,
    /// Each closing text with the opening texts it closes.
    closing: Vec<(String, Vec<String>)>,
    pub(crate) regex: Option<Regex>,
    /// The brackets by their text, each with its node in the tree.
    pub(crate) tokens: HashMap<String, (Rc<Kind>, Rc<Node>)>,
    /// A direct scan for the brackets, when every bracket text is ASCII. It finds what `regex` finds, in the same
    /// order, without running the regex interpreter over every position of a large file.
    pub(crate) scan: Option<BracketScan>,
}

/// One bracket text of a `BracketScan`, lower-cased, with the word boundaries its regex piece carries and the token
/// a match of it resolves to. The token is `None` when the configuration has capital letters the lower-cased match
/// does not find, as in the regex path.
struct Alternative {
    text: Vec<u16>,
    lead_boundary: bool,
    trail_boundary: bool,
    token: Option<(Rc<Kind>, Rc<Node>)>,
}

/// The bracket texts of a language as a table by their first unit, for finding the next bracket in a text. The
/// alternatives of one first unit keep the order of the regex alternation, so at each position the same alternative
/// wins as in the regex: the first whose literal text matches case-insensitively and whose word boundaries hold.
/// That is exact for ASCII bracket texts: the regex is case-insensitive without the unicode flag, so a non-ASCII
/// unit of the text never matches an ASCII bracket text, and `\b` is the ASCII word characters.
pub(crate) struct BracketScan {
    /// The range of `alternatives` for each lower-cased ASCII first unit.
    buckets: [(u32, u32); 128],
    alternatives: Vec<Alternative>,
}

fn lower_ascii(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        unit
    }
}

fn is_word_unit(unit: u16) -> bool {
    unit < 128 && is_word_char(char::from(unit as u8))
}

impl BracketScan {
    /// The brackets of `texts`, in regex alternation order, or `None` when one of them is not ASCII.
    fn new(texts: &[&String], tokens: &HashMap<String, (Rc<Kind>, Rc<Node>)>) -> Option<BracketScan> {
        if texts.is_empty() || texts.iter().any(|t| !t.is_ascii()) {
            return None;
        }
        let mut by_first: Vec<Vec<Alternative>> = (0..128).map(|_| Vec::new()).collect();
        for text in texts {
            let word = |c: Option<char>| c.is_some_and(|c| is_word_char(c) || c == ' ');
            let alternative = Alternative {
                text: text.bytes().map(|b| u16::from(b.to_ascii_lowercase())).collect(),
                lead_boundary: word(text.chars().next()),
                trail_boundary: word(text.chars().last()),
                token: tokens.get(&text.to_lowercase()).cloned(),
            };
            by_first[alternative.text[0] as usize].push(alternative);
        }
        let mut buckets = [(0, 0); 128];
        let mut alternatives = Vec::new();
        for (unit, bucket) in by_first.into_iter().enumerate() {
            buckets[unit] = (alternatives.len() as u32, bucket.len() as u32);
            alternatives.extend(bucket);
        }
        Some(BracketScan {
            buckets,
            alternatives,
        })
    }

    /// The first bracket at or after `from`: its start and end in `text`, and the token it resolves to, which is
    /// `None` for a match the token lookup does not find. The word boundaries see only `text`, as the regex does.
    pub(crate) fn find(
        &self,
        text: &[u16],
        from: usize,
    ) -> Option<(usize, usize, Option<&(Rc<Kind>, Rc<Node>)>)> {
        for at in from..text.len() {
            let unit = text[at];
            if unit >= 128 {
                continue;
            }
            let (start, count) = self.buckets[lower_ascii(unit) as usize];
            if count == 0 {
                continue;
            }
            for alternative in &self.alternatives[start as usize..(start + count) as usize] {
                let end = at + alternative.text.len();
                if end > text.len() {
                    continue;
                }
                // The first unit already matches by the bucket; the rest compare lower-cased.
                let matches = alternative.text[1..]
                    .iter()
                    .zip(&text[at + 1..end])
                    .all(|(&want, &got)| lower_ascii(got) == want);
                if !matches {
                    continue;
                }
                if alternative.lead_boundary
                    && is_word_unit(text[at]) == (at > 0 && is_word_unit(text[at - 1]))
                {
                    continue;
                }
                if alternative.trail_boundary
                    && is_word_unit(text[end - 1])
                        == text.get(end).is_some_and(|&u| is_word_unit(u))
                {
                    continue;
                }
                return Some((at, end, alternative.token.as_ref()));
            }
        }
        None
    }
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
        let mut insert = |kind: Kind| {
            let kind = Rc::new(kind);
            tokens.insert(kind.text.clone(), (kind.clone(), Node::bracket(&kind)));
        };
        for text in &opening {
            let id = reg.bracket_key(language, text);
            insert(Kind {
                language: language.to_string(),
                text: text.clone(),
                closing: false,
                id,
                ids: Ids::new(&[id]),
                colorized: Vec::new(),
            });
        }
        for (text, opens) in &closing {
            let ids: Vec<u32> = opens.iter().map(|o| reg.bracket_key(language, o)).collect();
            insert(Kind {
                language: language.to_string(),
                text: text.clone(),
                closing: true,
                id: ids[0],
                ids: Ids::new(&ids),
                colorized: colorized
                    .iter()
                    .filter(|(_, close)| close == text)
                    .map(|(open, _)| open.clone())
                    .collect(),
            });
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
        let scan = BracketScan::new(&texts, &tokens);
        Ok(TreeBrackets {
            opening,
            closing,
            regex,
            tokens,
            scan,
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
    model.request_brackets();
    let last = model.line_count();
    if !model
        .has_accurate_tokens(reg, last)
        .map_err(|e| e.to_string())?
    {
        return Ok(false);
    }
    let token = support.tree.tokens.get(&opening.to_lowercase());
    let Some((token, _)) = token.filter(|(kind, _)| !kind.closing) else {
        return Ok(false);
    };
    let from = length_at(position.line, position.column);
    // This query reads the tree with tokens, so its queued edits are absorbed here even while the initial tree
    // is still the one shown. It is only reached with accurate tokens for the whole text.
    let Some(tree) = model.bracket_pairs_with_tokens(reg)? else {
        return Ok(false);
    };
    let mut nodes = vec![(tree.with_tokens().clone(), 0)];
    while let Some((node, start)) = nodes.pop() {
        if !node.missing.intersects(&token.ids) {
            continue;
        }
        if matches!(node.kind, NodeKind::Unexpected) {
            if start >= from {
                return Ok(true);
            }
            continue;
        }
        let mut start = start;
        for child in node.children() {
            let end = add(start, child.length);
            if end >= from {
                nodes.push((child.clone(), start));
            }
            start = end;
        }
    }
    Ok(false)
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
    model.request_brackets();
    let Some(tree) = model.bracket_pairs(reg)? else {
        return Ok(None);
    };
    let mut pairs = Vec::new();
    let root = tree.shown();
    let at = length_at(line, column);
    collect_pairs(root, 0, root.length, (at, at), 0, &mut pairs);
    let found = pairs
        .iter()
        .rev()
        .find(|(kind, _)| kind.language == language && opens.contains(&kind.text));
    Ok(found.map(|(_, range)| *range))
}

/// `collectBracketPairs`: the pairs that touch a range, with their opening brackets.
fn collect_pairs(
    node: &Node,
    start: Length,
    end: Length,
    range: (Length, Length),
    level: i64,
    found: &mut Vec<(Rc<Kind>, Range)>,
) {
    if level > MAX_LEVEL {
        return;
    }
    let is_pair = matches!(node.kind, NodeKind::Pair { .. });
    if let NodeKind::Pair { opening, .. } = &node.kind {
        let bracket = node.children().next().map_or(0, |b| b.length);
        found.push((opening.clone(), range_between(start, add(start, bracket))));
    } else if end < range.0 || start > range.1 {
        return;
    }
    let mut start = start;
    for child in node.children() {
        let end = add(start, child.length);
        if start <= range.1 && end >= range.0 {
            let is_inside = !matches!(child.kind, NodeKind::Bracket);
            if is_inside {
                collect_pairs(child, start, end, range, level + i64::from(is_pair), found);
            }
        }
        start = end;
    }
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

    /// The direct scan finds the brackets the regex finds, for every bundled language.
    #[test]
    fn the_scan_finds_what_the_regex_finds() {
        let reg = bundled_registry();
        let mut languages = reg.language_ids();
        languages.push("plaintext".to_string());
        for language in languages {
            let support = LanguageSupport::get(&reg, &language).unwrap();
            let (Some(scan), Some(regex)) = (&support.tree.scan, &support.tree.regex) else {
                continue;
            };
            let mut texts: Vec<&String> = support.tree.tokens.keys().collect();
            texts.sort();
            let mut samples = vec![
                "fn f(a) { return [a, {b: (1)}]; } // (x) <tag> <!-- --> {{ }} {% %} #} %}".to_string(),
                "ſ K K é (begin) END end_if xend endx For FOR for".to_string(),
            ];
            for text in &texts {
                samples.push(format!("{text} {text}"));
                samples.push(format!("x{text}y {text}z a{text}"));
                samples.push(format!(" {} ", text.to_uppercase()));
                samples.push(format!("({text})[{text}]"));
            }
            samples.push(texts.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(" "));
            samples.push(texts.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(""));
            for sample in &samples {
                let text = units(sample);
                let (mut at_scan, mut at_regex) = (0, 0);
                loop {
                    let scanned = scan
                        .find(&text, at_scan)
                        .map(|(s, e, t)| (s, e, t.map(|(kind, _)| kind.text.clone())));
                    let matched = regex.exec(&text, at_regex).map(|m| {
                        let found = String::from_utf16_lossy(&text[m.start..m.end]);
                        let token = support
                            .tree
                            .tokens
                            .get(&found.to_lowercase())
                            .map(|(kind, _)| kind.text.clone());
                        (m.start, m.end, token)
                    });
                    assert_eq!(scanned, matched, "{language} in {sample:?}");
                    match scanned {
                        Some((_, end, _)) => {
                            at_scan = end;
                            at_regex = end;
                        }
                        None => break,
                    }
                }
            }
        }
    }

    #[test]
    fn a_closer_ends_the_unclosed_pairs_inside() {
        // The `[` is never closed, so the `}` ends it and closes the `{`.
        assert_eq!(matching("javascript", "a {\n[\n}\n{\n", 5, 1), Some((4, 1)));
        assert_eq!(matching("javascript", "{ [ } ", 1, 7), None);
    }
}
