//! What the editor reads from one language configuration (`ResolvedLanguageConfiguration`): the enter and
//! indentation rules, the character pairs (`supports/characterPair.js`) and the brackets of electric characters
//! (`supports/richEditBrackets.js`, `supports/electricCharacter.js`).

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use crate::brackets::TreeBrackets;
use crate::js_regex::Regex;
use crate::language_config::{
    bracket_piece, bracket_regex, read_optional_regex, EnterSupport, IndentRules,
};
use crate::monarch::Registry;
use crate::token_theme::{STD_COMMENT, STD_REGEX, STD_STRING};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// `text.toLowerCase()`.
pub(crate) fn lower(text: &[u16]) -> Vec<u16> {
    units(&String::from_utf16_lossy(text).to_lowercase())
}

/// The language support of one language id. A language with no configuration has the support of an empty one.
pub(crate) struct LanguageSupport {
    /// The language id this support was built for.
    pub id: String,
    pub enter: Option<EnterSupport>,
    pub indent: Option<IndentRules>,
    /// The pattern of every bracket of `bracketsNew`.
    pub brackets: Option<Regex>,
    /// `brackets`, for electric characters.
    pub rich: Option<RichBrackets>,
    /// `bracketsNew`, as the bracket pair tree reads it.
    pub tree: TreeBrackets,
    pub pairs: CharacterPairs,
    /// `getWordDefinition()`.
    pub word: Rc<Regex>,
    /// `foldingRules.offSide`.
    pub folding_off_side: bool,
    /// `foldingRules.markers`.
    pub folding_markers: Option<FoldingMarkers>,
}

/// The `foldingRules.markers` of a language configuration: the start and end
/// patterns, with the start pattern's source and flags kept because
/// `editor.foldAllMarkerRegions` builds a new `RegExp` from it.
pub struct FoldingMarkers {
    pub start: Regex,
    pub end: Regex,
    /// `(start)|(?:end)`, compiled when the flags agree, as
    /// `indentRangeProvider.js` builds it; group 1 tells a start marker
    /// from an end marker.
    pub combined: Option<Regex>,
    pub start_source: String,
    pub start_flags: String,
    pub end_source: String,
}

impl FoldingMarkers {
    /// Whether both marker patterns can only match a line containing
    /// "region" (the bundled configurations), so the per-line regex
    /// test can be skipped on lines without it. A pattern with an
    /// alternation might match without the word, so it opts out.
    pub fn region_only(&self) -> bool {
        [&self.start_source, &self.end_source].iter().all(|source| {
            let lower = source.to_lowercase();
            lower.contains("region") && !lower.contains('|')
        })
    }
}

fn folding_markers(conf: &Value) -> Result<Option<FoldingMarkers>, String> {
    let Some(markers) = conf
        .get("folding")
        .and_then(|f| f.get("markers"))
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    let part = |key: &str| -> Result<(Regex, String, String), String> {
        let value = markers.get(key).ok_or("folding marker without a pattern")?;
        let source = value
            .get("$re")
            .and_then(Value::as_str)
            .ok_or("folding marker is not a regular expression")?
            .to_string();
        let flags = value
            .get("flags")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let regex = Regex::new(&units(&source), &flags).map_err(|e| e.0)?;
        Ok((regex, source, flags))
    };
    let (start, start_source, start_flags) = part("start")?;
    let (end, end_source, end_flags) = part("end")?;
    let combined = if start_flags == end_flags {
        let source = format!("({start_source})|(?:{end_source})");
        Some(Regex::new(&units(&source), &start_flags).map_err(|e| e.0)?)
    } else {
        None
    };
    Ok(Some(FoldingMarkers {
        start,
        end,
        combined,
        start_source,
        start_flags,
        end_source,
    }))
}

impl LanguageSupport {
    /// The support of a language, built on first use.
    pub(crate) fn get(reg: &Registry, language: &str) -> Result<Rc<LanguageSupport>, String> {
        if let Some(s) = reg.supports.borrow().get(language) {
            return Ok(s.clone());
        }
        let conf = reg
            .conf(language)
            .unwrap_or_else(|| Value::Object(Default::default()));
        let conf = &conf;
        let support = Rc::new(LanguageSupport {
            id: language.to_string(),
            enter: EnterSupport::from_conf(conf)?,
            indent: IndentRules::from_conf(conf)?,
            brackets: bracket_regex(conf)?,
            rich: RichBrackets::from_conf(conf)?,
            tree: TreeBrackets::from_conf(reg, language, conf)?,
            pairs: CharacterPairs::from_conf(conf)?,
            word: match read_optional_regex(conf, "wordPattern")? {
                Some(word) => Rc::new(word),
                None => default_word_pattern(),
            },
            folding_off_side: conf
                .get("folding")
                .and_then(|f| f.get("offSide"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            folding_markers: folding_markers(conf)?,
        });
        reg.supports
            .borrow_mut()
            .insert(language.to_string(), support.clone());
        Ok(support)
    }
}

/// `DEFAULT_WORD_REGEXP`: numbers, or any text without a separator.
pub(crate) fn is_default_word_pattern(word: &Rc<Regex>) -> bool {
    Rc::ptr_eq(word, &default_word_pattern())
}

fn default_word_pattern() -> Rc<Regex> {
    thread_local! {
        static PATTERN: Rc<Regex> = {
            let separators: String = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?"
                .chars()
                .flat_map(|c| ['\\', c])
                .collect();
            let source = units(&format!("(-?\\d*\\.\\d\\w*)|([^{separators}\\s]+)"));
            Rc::new(Regex::new(&source, "g").expect("the default word pattern compiles"))
        };
    }
    PATTERN.with(Rc::clone)
}

/// `StandardAutoClosingPairConditional`.
pub(crate) struct Pair {
    pub open: Vec<u16>,
    pub close: Vec<u16>,
    before_text: Option<Regex>,
    in_string: bool,
    in_comment: bool,
    in_regex: bool,
}

impl Pair {
    fn new(open: &str, close: &str) -> Pair {
        Pair {
            open: units(open),
            close: units(close),
            before_text: None,
            in_string: true,
            in_comment: true,
            in_regex: true,
        }
    }

    fn from_value(value: &Value) -> Result<Pair, String> {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("character pair without {key}"))
        };
        let mut pair = Pair::new(text("open")?, text("close")?);
        pair.before_text = read_optional_regex(value, "beforeText")?;
        for not_in in value
            .get("notIn")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match not_in.as_str() {
                Some("string") => pair.in_string = false,
                Some("comment") => pair.in_comment = false,
                Some("regex") => pair.in_regex = false,
                _ => {}
            }
        }
        Ok(pair)
    }

    /// `shouldAutoCloseBefore(text)`: the pair's own test of the text up to and with the typed character.
    pub fn allows_before(&self, text: &[u16]) -> bool {
        self.before_text.as_ref().is_none_or(|re| re.test(text, 0))
    }

    /// Whether the pair closes in a token of this standard type (`isOK`).
    pub fn is_ok(&self, std: u8) -> bool {
        match std {
            STD_COMMENT => self.in_comment,
            STD_STRING => self.in_string,
            STD_REGEX => self.in_regex,
            _ => true,
        }
    }

    /// `findNeutralCharacter`: the first of `0-9a-zA-Z` that is in neither text.
    pub fn neutral_character(&self) -> Option<u16> {
        (b'0'..=b'9')
            .chain(b'a'..=b'z')
            .chain(b'A'..=b'Z')
            .map(u16::from)
            .find(|c| !self.open.contains(c) && !self.close.contains(c))
    }
}

/// `CharacterPairSupport`, with the maps `CursorConfiguration` makes from it.
pub(crate) struct CharacterPairs {
    pub auto_closing: Vec<Pair>,
    /// The closing text by opening text. Of two pairs with one opening text, the later one counts.
    pub surrounding: HashMap<Vec<u16>, Vec<u16>>,
    pub close_before_quotes: Vec<u16>,
    pub close_before_brackets: Vec<u16>,
    /// `comments.blockCommentStartToken`.
    pub block_comment_start: Option<Vec<u16>>,
}

const CLOSE_BEFORE_QUOTES: &str = ";:.,=}])> \n\t";
const CLOSE_BEFORE_BRACKETS: &str = "'\"`;:.,=}])> \n\t";

fn pair_list(conf: &Value, key: &str) -> Result<Option<Vec<Pair>>, String> {
    match conf.get(key) {
        Some(Value::Array(list)) => list
            .iter()
            .map(Pair::from_value)
            .collect::<Result<_, _>>()
            .map(Some),
        _ => Ok(None),
    }
}

/// The `brackets` of a configuration as Monaco stores them, or `None` when it has none.
pub(crate) fn conf_brackets(conf: &Value, key: &str) -> Option<Vec<(String, String)>> {
    let list = conf.get(key)?.as_array()?;
    Some(
        list.iter()
            .filter_map(|pair| {
                Some((
                    pair.get(0)?.as_str()?.to_string(),
                    pair.get(1)?.as_str()?.to_string(),
                ))
            })
            .collect(),
    )
}

impl CharacterPairs {
    fn from_conf(conf: &Value) -> Result<CharacterPairs, String> {
        let mut auto_closing = match pair_list(conf, "autoClosingPairs")? {
            Some(list) => list,
            None => conf_brackets(conf, "brackets")
                .unwrap_or_default()
                .iter()
                .map(|(open, close)| Pair::new(open, close))
                .collect(),
        };
        // `CharacterPairSupport`: the legacy `IDocComment` of
        // `__electricCharacterSupport` is appended as one more
        // auto-closing pair (close defaults to empty), and the
        // surrounding pairs default to the whole list including it.
        if let Some(doc_comment) = conf
            .get("__electricCharacterSupport")
            .and_then(|support| support.get("docComment"))
            .filter(|doc_comment| doc_comment.is_object())
        {
            if let Some(open) = doc_comment.get("open").and_then(Value::as_str) {
                let close = doc_comment
                    .get("close")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                auto_closing.push(Pair::new(open, close));
            }
        }
        let own = pair_list(conf, "surroundingPairs")?;
        let surrounding = own
            .as_ref()
            .unwrap_or(&auto_closing)
            .iter()
            .map(|p| (p.open.clone(), p.close.clone()))
            .collect();
        let before = conf.get("autoCloseBefore").and_then(Value::as_str);
        Ok(CharacterPairs {
            surrounding,
            close_before_quotes: units(before.unwrap_or(CLOSE_BEFORE_QUOTES)),
            close_before_brackets: units(before.unwrap_or(CLOSE_BEFORE_BRACKETS)),
            block_comment_start: conf
                .get("comments")
                .and_then(|c| c.get("blockComment"))
                .and_then(|b| b.get(0))
                .and_then(Value::as_str)
                .map(units),
            auto_closing,
        })
    }

    /// `autoClosingPairsOpenByEnd.get(ch)`.
    pub fn open_by_end<'p>(&'p self, ch: &'p [u16]) -> impl Iterator<Item = &'p Pair> + 'p {
        self.auto_closing
            .iter()
            .filter(move |p| ch.len() == 1 && p.open.last() == ch.first())
    }

    /// `autoClosingPairsCloseSingleChar.has(ch)`.
    pub fn closes_single_char(&self, ch: &[u16]) -> bool {
        self.auto_closing
            .iter()
            .any(|p| p.close.len() == 1 && p.open.len() == 1 && p.close == ch)
    }
}

/// `RichEditBracket`: brackets that share an opening or a closing text.
pub(crate) struct RichBracket {
    pub open: Vec<Vec<u16>>,
    pub close: Vec<Vec<u16>>,
    /// Finds these brackets, or longer ones that contain them, in reversed text.
    pub reversed: Regex,
}

/// `RichEditBrackets`. Every text is lower-cased.
pub(crate) struct RichBrackets {
    pub groups: Vec<RichBracket>,
    /// Finds any bracket in reversed text.
    pub reversed: Regex,
}

fn reversed_regex(pieces: &[String]) -> Result<Regex, String> {
    let source = pieces
        .iter()
        .map(|p| {
            let mut reversed = units(p);
            reversed.reverse();
            bracket_piece(&String::from_utf16_lossy(&reversed))
        })
        .collect::<Vec<_>>()
        .join(")|(");
    Regex::new(&units(&format!("({source})")), "i").map_err(|e| e.0)
}

fn push_unique(list: &mut Vec<String>, text: &str) {
    if !list.iter().any(|t| t == text) {
        list.push(text.to_string());
    }
}

impl RichBrackets {
    fn from_conf(conf: &Value) -> Result<Option<RichBrackets>, String> {
        let Some(brackets) = conf_brackets(conf, "brackets") else {
            return Ok(None);
        };
        let groups = group_fuzzy(&brackets);
        let mut all = Vec::new();
        for (open, close) in &groups {
            for text in open.iter().chain(close) {
                push_unique(&mut all, text);
            }
        }
        let own: Vec<RichBracket> = groups
            .iter()
            .enumerate()
            .map(|(index, (open, close))| {
                Ok(RichBracket {
                    open: open.iter().map(|t| units(t)).collect(),
                    close: close.iter().map(|t| units(t)).collect(),
                    reversed: reversed_regex(&with_superstrings(&groups, index))?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Some(RichBrackets {
            groups: own,
            reversed: reversed_regex(&all)?,
        }))
    }

    /// `getElectricCharacters`: whether `ch` ends a closing bracket.
    pub fn is_electric(&self, ch: &[u16]) -> bool {
        ch.len() == 1
            && self
                .groups
                .iter()
                .flat_map(|g| &g.close)
                .any(|c| c.last() == ch.first())
    }

    /// `textIsBracket[text]`: the group of a bracket text. A later group replaces an earlier one.
    pub fn group_of(&self, text: &[u16]) -> Option<&RichBracket> {
        self.groups
            .iter()
            .rev()
            .find(|g| g.open.iter().chain(&g.close).any(|t| t == text))
    }

    /// `textIsOpenBracket[text]`: the last group with the text decides, and in a group the closing texts do.
    pub fn is_open(&self, text: &[u16]) -> bool {
        self.group_of(text)
            .is_some_and(|g| !g.close.iter().any(|t| t == text))
    }
}

type FuzzyGroup = (Vec<String>, Vec<String>);

/// `groupFuzzyBrackets`: brackets with an equal text are one group.
fn group_fuzzy(brackets: &[(String, String)]) -> Vec<FuzzyGroup> {
    let n = brackets.len();
    let lowered: Vec<(String, String)> = brackets
        .iter()
        .map(|(o, c)| (o.to_lowercase(), c.to_lowercase()))
        .collect();
    let mut group: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in i + 1..n {
            let ((ao, ac), (bo, bc)) = (&lowered[i], &lowered[j]);
            if ao == bo || ao == bc || ac == bo || ac == bc {
                let (new, old) = (group[i].min(group[j]), group[i].max(group[j]));
                for g in &mut group {
                    if *g == old {
                        *g = new;
                    }
                }
            }
        }
    }
    (0..n)
        .filter(|g| group.contains(g))
        .map(|g| {
            lowered
                .iter()
                .zip(&group)
                .filter(|(_, own)| **own == g)
                .map(|(pair, _)| pair.clone())
                .unzip()
        })
        .collect()
}

/// The pieces of `getReversedRegexForBracketPair`: a group's texts and the texts of other groups that contain one
/// of them, the longest first.
fn with_superstrings(groups: &[FuzzyGroup], index: usize) -> Vec<String> {
    let mut pieces: Vec<String> = groups[index]
        .0
        .iter()
        .chain(&groups[index].1)
        .cloned()
        .collect();
    for i in 0..pieces.len() {
        for (other, (open, close)) in groups.iter().enumerate() {
            if other != index {
                let found = open
                    .iter()
                    .chain(close)
                    .filter(|t| t.contains(&pieces[i]))
                    .cloned()
                    .collect::<Vec<_>>();
                pieces.extend(found);
            }
        }
    }
    let mut unique = Vec::new();
    for piece in &pieces {
        push_unique(&mut unique, piece);
    }
    // Monaco sorts by length and reverses the list, so equal lengths are reversed too.
    unique.sort_by_key(|p| p.encode_utf16().count());
    unique.reverse();
    unique
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monarch::bundled_registry;
    use serde_json::json;

    #[test]
    fn every_bundled_language_has_a_support() {
        let reg = bundled_registry();
        for id in reg.language_ids() {
            LanguageSupport::get(&reg, &id).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let none = LanguageSupport::get(&reg, "no-such-language").unwrap();
        assert!(none.pairs.auto_closing.is_empty() && none.rich.is_none());
    }

    #[test]
    fn fuzzy_groups_share_a_text() {
        let groups = group_fuzzy(&[
            ("IF".into(), "END".into()),
            ("for".into(), "end".into()),
            ("{".into(), "}".into()),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, ["if", "for"]);
        assert_eq!(groups[0].1, ["end", "end"]);
    }

    #[test]
    fn superstrings_of_other_groups_come_first() {
        let rich = RichBrackets::from_conf(&json!({
            "brackets": [["begin", "end"], ["if", "end if"]]
        }))
        .unwrap()
        .unwrap();
        let text: Vec<u16> = units("x end if").into_iter().rev().collect();
        let m = rich.groups[0].reversed.exec(&text, 0).unwrap();
        assert_eq!((m.start, m.end), (0, 6));
        assert!(rich.is_open(&units("begin")) && !rich.is_open(&units("end")));
        assert!(rich.is_electric(&units("d")) && rich.is_electric(&units("f")));
    }

    #[test]
    fn doc_comment_is_an_auto_closing_pair() {
        let pairs = CharacterPairs::from_conf(&json!({
            "brackets": [["{", "}"]],
            "__electricCharacterSupport": { "docComment": { "open": "/**", "close": " */" } }
        }))
        .unwrap();
        assert_eq!(pairs.auto_closing.len(), 2);
        assert_eq!(pairs.auto_closing[1].open, units("/**"));
        assert_eq!(pairs.auto_closing[1].close, units(" */"));
        // Surrounding defaults to the whole list, doc comment included.
        assert_eq!(pairs.surrounding.get(&units("/**")), Some(&units(" */")));
        // A missing close defaults to empty, as Monaco's `|| ''` does.
        let pairs = CharacterPairs::from_conf(&json!({
            "__electricCharacterSupport": { "docComment": { "open": "/**" } }
        }))
        .unwrap();
        assert_eq!(pairs.auto_closing[0].close, units(""));
    }

    #[test]
    fn a_neutral_character_is_in_neither_text() {
        assert_eq!(
            Pair::new("0(", ")1").neutral_character(),
            Some(u16::from(b'2'))
        );
    }
}
