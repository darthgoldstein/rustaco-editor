//! Monaco's indentation for a line break: `languages/autoIndent.js` (`getInheritIndentForLine`,
//! `getIndentForEnter`), `languages/enterAction.js` (`getEnterAction`), the token contexts of
//! `supports/indentationLineProcessor.js`, and `EnterOperation._enter` of `cursor/cursorTypeEditOperations.js`.
//!
//! The model is tokenized on demand, so `isCheapToTokenize` is always true here. Monaco answers it from its
//! asynchronous tokenization state, and the conformance harness tokenizes the whole model first, which is the
//! state in which Monaco answers true for every line.

use std::collections::HashMap;
use std::rc::Rc;

use crate::cursor::{visible_column_from_column, CursorConfig};
use crate::edit_ops::After;
use crate::indent::{normalize_indentation, shift_indent, unshift_indent};
use crate::js_regex::Regex;
use crate::language_config::{
    auto_indent, bracket_regex, indent_mask, EnterAction, EnterSupport, IndentAction, IndentRules,
};
use crate::model::{Edit, TextModel};
use crate::monarch::{MonarchError, Registry, Token};
use crate::position::{Position, Range};

/// `StandardTokenType`: `Other`, `Comment`, `String`, `RegEx`.
const STD_COMMENT: u8 = 1;
const STD_STRING: u8 = 2;
const STD_REGEX: u8 = 3;

/// Monaco's `toStandardTokenType`: the first of `comment`, `string`, `regex` or `regexp` that is a whole word of
/// the token type, with `\b` word boundaries on `\w` characters.
pub(crate) fn standard_token_type(token_type: &str) -> u8 {
    for word in token_type.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        match word {
            "comment" => return STD_COMMENT,
            "string" => return STD_STRING,
            "regex" | "regexp" => return STD_REGEX,
            _ => {}
        }
    }
    0
}

/// `strings.getLeadingWhitespace`: the leading spaces and tabs.
fn leading_whitespace(text: &[u16]) -> Vec<u16> {
    text.iter()
        .take_while(|&&u| u == u16::from(b' ') || u == u16::from(b'\t'))
        .copied()
        .collect()
}

/// `firstNonWhitespaceIndex`: the index of the first character that is not a space or tab, or -1.
fn first_non_whitespace_index(text: &[u16]) -> i64 {
    text.iter()
        .position(|&u| u != u16::from(b' ') && u != u16::from(b'\t'))
        .map_or(-1, |i| i as i64)
}

/// `/^\s*$/` over UTF-16: JavaScript's whitespace set.
fn is_blank(text: &[u16]) -> bool {
    text.iter().all(|&u| is_js_space(u))
}

fn is_js_space(u: u16) -> bool {
    matches!(u, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// One token of a line: its code-unit range, its standard type and its language.
#[derive(Clone, Debug)]
pub(crate) struct Tok {
    pub start: usize,
    pub end: usize,
    pub std: u8,
    pub language: String,
}

/// A line's text with its tokens (`LineTokens`, and `SliceLineTokens` for a slice of one).
#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub text: Vec<u16>,
    pub toks: Vec<Tok>,
    /// `getLanguageId(0)` of the line, or of the first token of a slice (`_firstTokenIndex`).
    pub first_language: String,
}

/// `createScopedLineTokens`: the run of tokens around an offset that share its language.
struct Scoped {
    language: String,
    first_char: usize,
    last_char: usize,
}

impl Line {
    /// A line from the classic tokens of the model. A line with no tokens gets one empty token, as
    /// `LineTokens.createEmpty` does.
    fn from_tokens(text: Vec<u16>, tokens: &[Token], model_language: &str) -> Line {
        let mut toks = Vec::with_capacity(tokens.len().max(1));
        for (i, t) in tokens.iter().enumerate() {
            let end = tokens.get(i + 1).map_or(text.len(), |n| n.offset);
            toks.push(Tok {
                start: t.offset,
                end,
                std: standard_token_type(&t.token_type),
                language: t.language.clone(),
            });
        }
        if toks.is_empty() {
            toks.push(Tok {
                start: 0,
                end: text.len(),
                std: 0,
                language: model_language.to_string(),
            });
        }
        let first_language = toks[0].language.clone();
        Line {
            text,
            toks,
            first_language,
        }
    }

    /// `LineTokens.createEmpty('')`.
    fn empty() -> Line {
        Line {
            text: Vec::new(),
            toks: vec![Tok {
                start: 0,
                end: 0,
                std: 0,
                language: String::new(),
            }],
            first_language: String::new(),
        }
    }

    /// `findIndexInTokensArray`: a binary search over the token end offsets, as Monaco runs it.
    fn find_index(&self, desired: i64) -> usize {
        let count = self.toks.len();
        if count <= 1 {
            return 0;
        }
        let mut low = 0usize;
        let mut high = count - 1;
        while low < high {
            let mid = low + (high - low) / 2;
            let end = self.toks[mid].end as i64;
            if end == desired {
                return mid + 1;
            } else if end < desired {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }

    /// `findTokenIndexAtOffset` and the language of that token.
    fn language_at(&self, offset: i64) -> String {
        self.toks[self.find_index(offset)].language.clone()
    }

    /// `createScopedLineTokens(lineTokens, offset)`.
    fn scoped(&self, offset: i64) -> Scoped {
        let index = self.find_index(offset);
        let language = self.toks[index].language.clone();
        let mut last = index;
        while last + 1 < self.toks.len() && self.toks[last + 1].language == language {
            last += 1;
        }
        let mut first = index;
        while first > 0 && self.toks[first - 1].language == language {
            first -= 1;
        }
        Scoped {
            language,
            first_char: self.toks[first].start,
            last_char: self.toks[last].end,
        }
    }

    /// `sliceAndInflate(start, end, 0)`: the tokens that start before `end`, clipped to the slice.
    fn slice(&self, start: usize, end: usize) -> Line {
        let first = self.find_index(start as i64);
        let first_language = self.toks[first].language.clone();
        let len = self.text.len();
        let text_start = start.min(len);
        let text_end = end.min(len).max(text_start);
        let text = self.text[text_start..text_end].to_vec();
        let mut toks = Vec::new();
        for tok in &self.toks[first..] {
            if tok.start >= end {
                break;
            }
            let s = tok.start.max(start);
            let e = tok.end.min(end).max(s);
            toks.push(Tok {
                start: s - start,
                end: e - start,
                std: tok.std,
                language: tok.language.clone(),
            });
        }
        if toks.is_empty() {
            toks.push(Tok {
                start: 0,
                end: 0,
                std: 0,
                language: first_language.clone(),
            });
        }
        Line {
            text,
            toks,
            first_language,
        }
    }

    /// The `getLineContent()` of this line's tokens.
    fn content(&self) -> &[u16] {
        &self.text
    }
}

/// The language support Enter needs for one language id: its enter rules, its indentation rules and the
/// pattern of its brackets (`bracketsNew`).
pub(crate) struct LanguageSupport {
    enter: Option<EnterSupport>,
    indent: Option<IndentRules>,
    brackets: Option<Regex>,
}

/// The language supports of a registry, built on first use.
pub(crate) struct Supports<'r> {
    reg: &'r Registry,
    cache: HashMap<String, Rc<LanguageSupport>>,
}

impl<'r> Supports<'r> {
    fn new(reg: &'r Registry) -> Self {
        Supports {
            reg,
            cache: HashMap::new(),
        }
    }

    fn get(&mut self, language: &str) -> Result<Rc<LanguageSupport>, String> {
        if let Some(s) = self.cache.get(language) {
            return Ok(s.clone());
        }
        let support = match self.reg.conf(language) {
            None => LanguageSupport {
                enter: None,
                indent: None,
                brackets: None,
            },
            Some(conf) => LanguageSupport {
                enter: EnterSupport::from_conf(conf)?,
                indent: IndentRules::from_conf(conf)?,
                brackets: bracket_regex(conf)?,
            },
        };
        let rc = Rc::new(support);
        self.cache.insert(language.to_string(), rc.clone());
        Ok(rc)
    }
}

/// `IndentationLineProcessor.getProcessedTokens`: the brackets are removed from the string, comment and regex
/// tokens, each token on its own, with the bracket patterns of the first token's language.
fn processed(line: &Line, supports: &mut Supports) -> Result<Line, String> {
    let brackets = supports.get(&line.first_language)?.brackets.clone();
    let mut text = Vec::with_capacity(line.text.len());
    let mut toks = Vec::with_capacity(line.toks.len());
    for tok in &line.toks {
        let mut piece =
            line.text[tok.start.min(line.text.len())..tok.end.min(line.text.len())].to_vec();
        if matches!(tok.std, STD_COMMENT | STD_STRING | STD_REGEX) {
            if let Some(re) = &brackets {
                piece = remove_all(&piece, re);
            }
        }
        let start = text.len();
        text.extend_from_slice(&piece);
        toks.push(Tok {
            start,
            end: text.len(),
            std: tok.std,
            language: tok.language.clone(),
        });
    }
    Ok(Line {
        text,
        toks,
        first_language: line.first_language.clone(),
    })
}

/// `text.replace(re, '')` for a global pattern: every non-empty match is removed, left to right.
fn remove_all(input: &[u16], re: &Regex) -> Vec<u16> {
    let mut out = Vec::with_capacity(input.len());
    let mut pos = 0;
    let mut copied = 0;
    while pos <= input.len() {
        let Some(m) = re.exec(input, pos) else { break };
        if m.end == m.start {
            pos = m.end + 1;
            continue;
        }
        out.extend_from_slice(&input[copied..m.start]);
        copied = m.end;
        pos = m.end;
    }
    out.extend_from_slice(&input[copied..]);
    out
}

/// The model, as the indentation code sees it: its tokens, and at most one line replaced by a virtual one
/// (`createVirtualModelWithModifiedTokensAtLine`).
pub(crate) struct Doc<'a> {
    model: &'a mut TextModel,
    reg: &'a Registry,
    pub(crate) supports: Supports<'a>,
    over: Option<(usize, Line)>,
}

impl<'a> Doc<'a> {
    pub(crate) fn new(model: &'a mut TextModel, reg: &'a Registry) -> Doc<'a> {
        Doc {
            model,
            reg,
            supports: Supports::new(reg),
            over: None,
        }
    }

    fn model_line(&mut self, line: usize) -> Result<Line, String> {
        let text = self.model.line_content_units(line).unwrap_or_default();
        let tokens = self
            .model
            .line_tokens(self.reg, line)
            .map_err(|e: MonarchError| e.to_string())?;
        let language = self.model.language_id().to_string();
        Ok(Line::from_tokens(text, &tokens, &language))
    }

    /// `getLineTokens(line)` of the (virtual) model.
    fn line(&mut self, line: usize) -> Result<Line, String> {
        if let Some((l, tokens)) = &self.over {
            if *l == line {
                return Ok(tokens.clone());
            }
        }
        self.model_line(line)
    }

    /// `getLineContent(line)` of the (virtual) model.
    fn text(&mut self, line: usize) -> Result<Vec<u16>, String> {
        Ok(self.line(line)?.text)
    }

    /// `getLanguageIdAtPosition(line, column)` of the real model. Monaco validates the position first, so a
    /// line past the end reads the last line, and a column outside the line reads its nearest end.
    pub(crate) fn language_at(&mut self, line: usize, column: usize) -> Result<String, String> {
        let line = line.clamp(1, self.model.line_count().max(1));
        let text_len = self.model.line_content_units(line).map_or(0, |t| t.len());
        let column = column.clamp(1, text_len + 1);
        Ok(self.model_line(line)?.language_at(column as i64 - 1))
    }

    fn model_language(&self) -> String {
        self.model.language_id().to_string()
    }
}

/// `isLanguageDifferentFromLineStart(model, position)`.
fn is_language_different_from_line_start(
    doc: &mut Doc,
    line: usize,
    column: usize,
) -> Result<bool, String> {
    let tokens = doc.model_line(line)?;
    let scoped = tokens.scoped(column as i64 - 1);
    let starts_at_zero = scoped.first_char == 0;
    let same_as_first = tokens.toks[0].language == scoped.language;
    Ok(!starts_at_zero && !same_as_first)
}

/// `IndentationContextProcessor.getProcessedTokenContextAroundRange`: the processed text before the range on its
/// start line, after it on its end line, and the processed previous line when the language continues there.
struct Contexts {
    before: Line,
    after: Line,
    previous: Line,
}

fn processed_contexts(doc: &mut Doc, range: Range) -> Result<Contexts, String> {
    let start = range.start;
    // Before the range.
    let start_line = doc.model_line(start.line)?;
    let scoped = start_line.scoped(start.column as i64 - 1);
    let before_slice = if is_language_different_from_line_start(doc, start.line, start.column)? {
        let first = scoped.first_char;
        let within = (start.column - 1) - first;
        start_line.slice(first, first + within)
    } else {
        start_line.slice(0, start.column - 1)
    };
    let before = processed(&before_slice, &mut doc.supports)?;

    // After the range.
    let position = if range.is_empty() {
        range.start
    } else {
        range.end
    };
    let end_line = doc.model_line(position.line)?;
    let end_scoped = end_line.scoped(position.column as i64 - 1);
    let after_slice = end_line.slice(position.column - 1, end_scoped.last_char);
    let after = processed(&after_slice, &mut doc.supports)?;

    // The previous line, when the language of the range's line starts there and continues from it.
    let previous = if start.line == 1 || scoped.first_char != 0 {
        Line::empty()
    } else {
        let prev_line = doc.model_line(start.line - 1)?;
        let prev_scoped = prev_line.scoped(prev_line.text.len() as i64);
        if scoped.language != prev_scoped.language {
            Line::empty()
        } else {
            let slice = prev_line.slice(prev_scoped.first_char, prev_scoped.last_char);
            processed(&slice, &mut doc.supports)?
        }
    };
    Ok(Contexts {
        before,
        after,
        previous,
    })
}

/// `ProcessedIndentRulesSupport`: the rule tests on a line's processed text.
fn processed_line_text(doc: &mut Doc, line: usize) -> Result<Vec<u16>, String> {
    let tokens = doc.line(line)?;
    Ok(processed(&tokens, &mut doc.supports)?.text)
}

fn rules_of(support: &LanguageSupport) -> Result<&IndentRules, String> {
    support
        .indent
        .as_ref()
        .ok_or_else(|| "no indentation rules".to_string())
}

/// The results of `getInheritIndentForLine`.
pub(crate) struct Inherit {
    pub indentation: Vec<u16>,
    /// Monaco's `action === IndentAction.Indent`.
    pub indent: bool,
}

/// `getPrecedingValidLine`: the closest line above that is not ignored or blank, in the same language.
fn preceding_valid_line(doc: &mut Doc, line: usize, rules: &IndentRules) -> Result<i64, String> {
    let language = doc.language_at(line, 0)?;
    if line > 1 {
        let mut result: i64 = -1;
        for last in (1..line).rev() {
            if doc.language_at(last, 0)? != language {
                return Ok(result);
            }
            let text = doc.text(last)?;
            let processed_text = processed_line_text(doc, last)?;
            if rules.should_ignore(&processed_text) || is_blank(&text) {
                result = last as i64;
                continue;
            }
            return Ok(last as i64);
        }
    }
    Ok(-1)
}

/// `getInheritIndentForLine(autoIndent, model, lineNumber, honorIntentialIndent)`. The result's `line` is not
/// needed by the Enter paths, so it is not returned.
pub(crate) fn inherit_indent_for_line(
    doc: &mut Doc,
    auto_indent_level: u8,
    line: usize,
    honor_intentional_indent: bool,
) -> Result<Option<Inherit>, String> {
    if auto_indent_level < auto_indent::FULL {
        return Ok(None);
    }
    let model_language = doc.model_language();
    let support = doc.supports.get(&model_language)?;
    if support.indent.is_none() {
        return Ok(None);
    }
    let rules = rules_of(&support)?;
    let empty = Inherit {
        indentation: Vec::new(),
        indent: false,
    };
    if line <= 1 {
        return Ok(Some(empty));
    }
    for prior in (1..line).rev() {
        if !doc.text(prior)?.is_empty() {
            break;
        }
        if prior == 1 {
            return Ok(Some(empty));
        }
    }
    let preceding = preceding_valid_line(doc, line, rules)?;
    if preceding < 0 {
        return Ok(None);
    }
    let preceding = preceding as usize;
    let preceding_processed = processed_line_text(doc, preceding)?;
    let preceding_text = doc.text(preceding)?;
    if rules.should_increase(&preceding_processed)
        || rules.should_indent_next_line(&preceding_processed)
    {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: true,
        }));
    }
    if rules.should_decrease(&preceding_processed) {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: false,
        }));
    }
    if preceding == 1 {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: false,
        }));
    }
    let previous_line = preceding - 1;
    let previous_text = doc.text(previous_line)?;
    let meta = rules.indent_metadata(&previous_text);
    if meta & (indent_mask::INCREASE | indent_mask::DECREASE) == 0
        && meta & indent_mask::INDENT_NEXT_LINE != 0
    {
        let mut stop_line = 0;
        for i in (1..previous_line).rev() {
            if rules.should_indent_next_line(&processed_line_text(doc, i)?) {
                continue;
            }
            stop_line = i;
            break;
        }
        let text = doc.text(stop_line + 1)?;
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&text),
            indent: false,
        }));
    }
    if honor_intentional_indent {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: false,
        }));
    }
    for i in (1..=preceding).rev() {
        let processed_i = processed_line_text(doc, i)?;
        if rules.should_increase(&processed_i) {
            let text = doc.text(i)?;
            return Ok(Some(Inherit {
                indentation: leading_whitespace(&text),
                indent: true,
            }));
        } else if rules.should_indent_next_line(&processed_i) {
            // Monaco tests `shouldIndentNextLine(i)` inside its loop, not `shouldIndentNextLine(j)`, so the loop
            // never stops and the result is line 1. The port keeps that.
            let mut stop_line = 0;
            for j in (1..i).rev() {
                if rules.should_indent_next_line(&processed_i) {
                    continue;
                }
                stop_line = j;
                break;
            }
            let text = doc.text(stop_line + 1)?;
            return Ok(Some(Inherit {
                indentation: leading_whitespace(&text),
                indent: false,
            }));
        } else if rules.should_decrease(&processed_i) {
            let text = doc.text(i)?;
            return Ok(Some(Inherit {
                indentation: leading_whitespace(&text),
                indent: false,
            }));
        }
    }
    let text = doc.text(1)?;
    Ok(Some(Inherit {
        indentation: leading_whitespace(&text),
        indent: false,
    }))
}

/// The config's `shiftIndent` and `unshiftIndent` (`cursorTypeEditOperations.js`): one level more or less,
/// computed from the indentation length plus one.
fn shift(cfg: &CursorConfig, indentation: &[u16]) -> Vec<u16> {
    shift_indent(
        indentation,
        indentation.len() + 1,
        cfg.tab_size,
        cfg.indent_size,
        cfg.insert_spaces,
    )
}

fn unshift(cfg: &CursorConfig, indentation: &[u16]) -> Vec<u16> {
    unshift_indent(
        indentation,
        indentation.len() + 1,
        cfg.tab_size,
        cfg.indent_size,
        cfg.insert_spaces,
    )
}

fn normalize(cfg: &CursorConfig, text: &[u16]) -> Vec<u16> {
    normalize_indentation(text, cfg.indent_size, cfg.insert_spaces)
}

/// The `beforeEnter` and `afterEnter` indentation of `getIndentForEnter`.
type EnterIndents = (Vec<u16>, Vec<u16>);

/// `getIndentForEnter`: the indentation of the line before the break and of the new line. `None` when Monaco
/// answers null.
pub(crate) fn indent_for_enter(
    doc: &mut Doc,
    cfg: &CursorConfig,
    range: Range,
) -> Result<Option<EnterIndents>, String> {
    if cfg.auto_indent < auto_indent::FULL {
        return Ok(None);
    }
    let language = doc.language_at(range.start.line, range.start.column)?;
    let support = doc.supports.get(&language)?;
    if support.indent.is_none() {
        return Ok(None);
    }
    let contexts = processed_contexts(doc, range)?;
    let before_enter_text = contexts.before.text.clone();
    let before_enter_indent = leading_whitespace(&before_enter_text);
    let after_enter_text = contexts.after.text.clone();

    // `createVirtualModelWithModifiedTokensAtLine`: the start line is the processed text before the range.
    doc.over = Some((range.start.line, contexts.before.clone()));
    let different =
        is_language_different_from_line_start(doc, range.start.line, range.start.column)?;
    let current_line = doc.model_line(range.start.line)?.text;
    let current_indent = leading_whitespace(&current_line);
    let after_action = inherit_indent_for_line(doc, cfg.auto_indent, range.start.line + 1, true);
    doc.over = None;
    let after_action = after_action?;

    let Some(action) = after_action else {
        let before = if different {
            current_indent
        } else {
            before_enter_indent
        };
        return Ok(Some((before.clone(), before)));
    };
    let mut after_indent = if different {
        current_indent.clone()
    } else {
        action.indentation.clone()
    };
    if action.indent {
        after_indent = shift(cfg, &after_indent);
    }
    let rules = rules_of(&support)?;
    if rules.should_decrease(&after_enter_text) {
        after_indent = unshift(cfg, &after_indent);
    }
    let before = if different {
        current_indent
    } else {
        before_enter_indent
    };
    Ok(Some((before, after_indent)))
}

/// `getEnterAction`: the enter rule that applies at a range, with the indentation the rule starts from.
pub(crate) struct EnterResult {
    pub indent_action: IndentAction,
    pub append_text: Vec<u16>,
    pub indentation: Vec<u16>,
}

pub(crate) fn enter_action(
    doc: &mut Doc,
    auto_indent_level: u8,
    range: Range,
) -> Result<Option<EnterResult>, String> {
    let language = doc.language_at(range.start.line, range.start.column)?;
    let support = doc.supports.get(&language)?;
    let contexts = processed_contexts(doc, range)?;
    let Some(enter) = support.enter.as_ref() else {
        return Ok(None);
    };
    let Some(EnterAction {
        indent_action,
        append_text,
        remove_text,
    }) = enter.on_enter(
        auto_indent_level,
        contexts.previous.content(),
        contexts.before.content(),
        contexts.after.content(),
    )
    else {
        return Ok(None);
    };
    let append = match append_text {
        Some(text) if !text.is_empty() => {
            let mut units = units(&text);
            if indent_action == IndentAction::Indent {
                units.insert(0, u16::from(b'\t'));
            }
            units
        }
        _ => match indent_action {
            IndentAction::Indent | IndentAction::IndentOutdent => vec![u16::from(b'\t')],
            _ => Vec::new(),
        },
    };
    let remove = remove_text.unwrap_or(0);
    let line_text = doc.model_line(range.start.line)?.text;
    let mut indentation: Vec<u16> = leading_whitespace(&line_text);
    indentation.truncate(range.start.column.saturating_sub(1));
    if remove > 0 {
        let keep = indentation.len().saturating_sub(remove);
        indentation.truncate(keep);
    }
    Ok(Some(EnterResult {
        indent_action,
        append_text: append,
        indentation,
    }))
}

/// A command's edit and the caret rule it uses, as `EnterOperation._enter` produces them.
pub(crate) struct EnterPlan {
    pub edit: Edit,
    pub after: After,
}

fn type_command(range: Range, text: &[u16]) -> EnterPlan {
    EnterPlan {
        edit: Edit {
            range,
            text: text.to_vec(),
            auto_whitespace: true,
            force_move_markers: false,
        },
        after: After::LastEdit,
    }
}

fn offset_command(range: Range, text: &[u16], line_delta: i64, column_delta: i64) -> EnterPlan {
    EnterPlan {
        edit: Edit {
            range,
            text: text.to_vec(),
            auto_whitespace: true,
            force_move_markers: false,
        },
        after: After::Offset {
            line_delta,
            column_delta,
        },
    }
}

/// `EnterOperation._enter(config, model, false, range)`.
pub(crate) fn enter_plan(
    doc: &mut Doc,
    cfg: &CursorConfig,
    range: Range,
) -> Result<EnterPlan, String> {
    let newline = u16::from(b'\n');
    if cfg.auto_indent == auto_indent::NONE {
        return Ok(type_command(range, &[newline]));
    }
    let line_text = doc.model_line(range.start.line)?.text;
    let indentation_before_caret = {
        let mut v = leading_whitespace(&line_text);
        v.truncate(range.start.column.saturating_sub(1));
        v
    };
    // Monaco's `isCheapToTokenize`: see the module comment.
    if cfg.auto_indent == auto_indent::KEEP {
        let mut text = vec![newline];
        text.extend(normalize(cfg, &indentation_before_caret));
        return Ok(type_command(range, &text));
    }
    if let Some(r) = enter_action(doc, cfg.auto_indent, range)? {
        match r.indent_action {
            IndentAction::None | IndentAction::Indent => {
                let mut text = vec![newline];
                let mut joined = r.indentation.clone();
                joined.extend_from_slice(&r.append_text);
                text.extend(normalize(cfg, &joined));
                return Ok(type_command(range, &text));
            }
            IndentAction::IndentOutdent => {
                let normal = normalize(cfg, &r.indentation);
                let mut increased_source = r.indentation.clone();
                increased_source.extend_from_slice(&r.append_text);
                let increased = normalize(cfg, &increased_source);
                let mut text = vec![newline];
                text.extend_from_slice(&increased);
                text.push(newline);
                text.extend_from_slice(&normal);
                let delta = increased.len() as i64 - normal.len() as i64;
                return Ok(offset_command(range, &text, -1, delta));
            }
            IndentAction::Outdent => {
                let actual = unshift(cfg, &r.indentation);
                let mut joined = actual;
                joined.extend_from_slice(&r.append_text);
                let mut text = vec![newline];
                text.extend(normalize(cfg, &joined));
                return Ok(type_command(range, &text));
            }
        }
    }
    if cfg.auto_indent >= auto_indent::FULL {
        if let Some((_before_enter, after_enter)) = indent_for_enter(doc, cfg, range)? {
            let mut range = range;
            let old_end_column = range.end.column;
            let old_end_view_column = visible_column_from_column(
                &doc.model_line(range.end.line)?.text,
                range.end.column,
                cfg.tab_size,
            );
            let end_text = doc.model_line(range.end.line)?.text;
            let first_non_whitespace = first_non_whitespace_index(&end_text);
            let new_end_column = if first_non_whitespace >= 0 {
                range.end.column.max(first_non_whitespace as usize + 1)
            } else {
                end_text.len() + 1
            };
            range.end = Position {
                line: range.end.line,
                column: new_end_column,
            };
            let after_text = normalize(cfg, &after_enter);
            let mut offset: i64 = 0;
            if (old_end_column as i64) <= first_non_whitespace + 1 {
                let mut view = old_end_view_column;
                if !cfg.insert_spaces {
                    let size = cfg.indent_size as i64;
                    view = (view + size - 1) / size;
                }
                offset = (view + 1 - after_text.len() as i64 - 1).min(0);
            }
            let mut text = vec![newline];
            text.extend_from_slice(&after_text);
            return Ok(offset_command(range, &text, 0, offset));
        }
    }
    let mut text = vec![newline];
    text.extend(normalize(cfg, &indentation_before_caret));
    Ok(type_command(range, &text))
}

/// The registry Enter uses when the editor has no other: the bundled Monarch languages, parsed once per thread.
pub(crate) fn bundled_registry() -> Rc<Registry> {
    thread_local! {
        static BUNDLED: Rc<Registry> = Rc::new(
            Registry::bundled().expect("the bundled language definitions parse"),
        );
    }
    BUNDLED.with(|r| r.clone())
}
