//! Monaco's automatic indentation: `languages/autoIndent.js` (`getInheritIndentForLine`, `getIndentForEnter`,
//! `getIndentActionForType`), `languages/enterAction.js` (`getEnterAction`), the token contexts of
//! `supports/indentationLineProcessor.js`, and `EnterOperation._enter` of `cursor/cursorTypeEditOperations.js`.
//!
//! A line is tokenized only where Monaco forces it. Everywhere else the tokens are read as they are, which after an
//! edit in the same call may be the moved tokens of the old text.

use std::rc::Rc;

use crate::cursor::{visible_column_from_column, CursorConfig};
use crate::edit_ops::After;
use crate::indent::{normalize_indentation, shift_indent, unshift_indent};
use crate::js_regex::Regex;
use crate::language_config::{auto_indent, indent_mask, EnterAction, IndentAction, IndentRules};
use crate::language_support::LanguageSupport;
use crate::model::{Edit, TextModel};
use crate::model_tokens::LineTokenList;
use crate::monarch::{MonarchError, Registry};
use crate::position::{Position, Range};
use crate::token_theme::{self, DEFAULT_METADATA, STD_OTHER};

/// `strings.getLeadingWhitespace`: the leading spaces and tabs.
pub(crate) fn leading_whitespace(text: &[u16]) -> Vec<u16> {
    text.iter()
        .take_while(|&&u| u == u16::from(b' ') || u == u16::from(b'\t'))
        .copied()
        .collect()
}

/// `firstNonWhitespaceIndex`: the index of the first character that is not a space or tab, or -1.
pub(crate) fn first_non_whitespace_index(text: &[u16]) -> i64 {
    text.iter()
        .position(|&u| u != u16::from(b' ') && u != u16::from(b'\t'))
        .map_or(-1, |i| i as i64)
}

/// `/^\s*$/` over UTF-16: JavaScript's whitespace set.
pub(crate) fn is_blank(text: &[u16]) -> bool {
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
    pub meta: u32,
    pub language: String,
}

impl Tok {
    /// The standard token type.
    pub fn std(&self) -> u8 {
        token_theme::metadata_standard_type(self.meta)
    }
}

/// A line's text with its tokens (`LineTokens`, and `SliceLineTokens` for a slice of one).
#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub text: Vec<u16>,
    pub toks: Vec<Tok>,
    /// `getLanguageId(0)` of the line, or of the first token of a slice (`_firstTokenIndex`).
    pub first_language: String,
    /// Monaco's `BALANCED_BRACKETS` bit of the line's tokens.
    pub balanced: bool,
}

/// `createScopedLineTokens`: the run of tokens around an offset that share its language.
pub(crate) struct Scoped {
    pub language: String,
    pub first_char: usize,
    pub last_char: usize,
}

impl Line {
    /// The tokens of a model's line as the model has them now, without forcing them.
    pub(crate) fn of_model(
        model: &mut TextModel,
        reg: &Registry,
        line: usize,
    ) -> Result<Line, String> {
        let tokens = model
            .current_line_tokens(reg, line)
            .map_err(|e: MonarchError| e.to_string())?;
        let text = model.line_content_units(line).unwrap_or_default();
        Ok(Line::from_tokens(
            text,
            tokens.as_deref(),
            model.language_id(),
        ))
    }

    /// A line from its stored tokens. A line without any is one token of the model's language. Neighbouring tokens
    /// of equal metadata are one token, as Monaco's tokenizer joins them.
    pub(crate) fn from_tokens(
        text: Vec<u16>,
        list: Option<&LineTokenList>,
        model_language: &str,
    ) -> Line {
        let list = list.filter(|l| !l.blank && !l.tokens.is_empty());
        let mut toks: Vec<Tok> = Vec::new();
        for t in list.map_or(&[][..], |l| &l.tokens) {
            let meta = token_theme::metadata(&t.token_type);
            if let Some(last) = toks.last_mut() {
                if last.meta == meta && last.language == t.language {
                    continue;
                }
                last.end = t.offset;
            }
            toks.push(Tok {
                start: t.offset,
                end: text.len(),
                meta,
                language: t.language.clone(),
            });
        }
        if toks.is_empty() {
            toks.push(Tok {
                start: 0,
                end: text.len(),
                meta: DEFAULT_METADATA,
                language: model_language.to_string(),
            });
        }
        let first_language = toks[0].language.clone();
        Line {
            text,
            toks,
            first_language,
            balanced: list.is_none_or(|l| l.unbalanced.is_empty()),
        }
    }

    /// `LineTokens.createEmpty('')`.
    fn empty() -> Line {
        Line {
            text: Vec::new(),
            toks: vec![Tok {
                start: 0,
                end: 0,
                meta: DEFAULT_METADATA,
                language: String::new(),
            }],
            first_language: String::new(),
            balanced: true,
        }
    }

    /// `findIndexInTokensArray`: a binary search over the token end offsets, as Monaco runs it.
    pub(crate) fn find_index(&self, desired: i64) -> usize {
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
    pub(crate) fn language_at(&self, offset: i64) -> String {
        self.toks[self.find_index(offset)].language.clone()
    }

    /// `createScopedLineTokens(lineTokens, offset)`.
    pub(crate) fn scoped(&self, offset: i64) -> Scoped {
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
                meta: tok.meta,
                language: tok.language.clone(),
            });
        }
        if toks.is_empty() {
            toks.push(Tok {
                start: 0,
                end: 0,
                meta: DEFAULT_METADATA,
                language: first_language.clone(),
            });
        }
        Line {
            text,
            toks,
            first_language,
            balanced: self.balanced,
        }
    }

    /// The `getLineContent()` of this line's tokens.
    fn content(&self) -> &[u16] {
        &self.text
    }
}

/// `IndentationLineProcessor.getProcessedTokens`: the brackets are removed from the string, comment and regex
/// tokens, each token on its own, with the bracket patterns of the first token's language.
fn processed(line: &Line, reg: &Registry) -> Result<Line, String> {
    let support = LanguageSupport::get(reg, &line.first_language)?;
    let mut text = Vec::with_capacity(line.text.len());
    let mut toks = Vec::with_capacity(line.toks.len());
    for tok in &line.toks {
        let mut piece =
            line.text[tok.start.min(line.text.len())..tok.end.min(line.text.len())].to_vec();
        if tok.std() != STD_OTHER {
            if let Some(re) = &support.brackets {
                piece = remove_all(&piece, re);
            }
        }
        let start = text.len();
        text.extend_from_slice(&piece);
        toks.push(Tok {
            start,
            end: text.len(),
            meta: tok.meta,
            language: tok.language.clone(),
        });
    }
    Ok(Line {
        text,
        toks,
        first_language: line.first_language.clone(),
        balanced: line.balanced,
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

/// The virtual model that a command looks at while its edits are not applied yet (`createVirtualModel` of
/// `moveLinesCommand.js`). The languages are always those of the real model at the same line.
pub(crate) struct Virtual {
    /// Which real line stands at a virtual one, for its tokens and its text.
    pub line_of: Box<dyn Fn(usize) -> usize>,
    /// The text of one virtual line, when it is not the text of the real line there.
    pub text: Option<(usize, Vec<u16>)>,
}

/// The model, as the indentation code sees it: its tokens, and at most one line replaced by a virtual one
/// (`createVirtualModelWithModifiedTokensAtLine`), or a whole virtual model.
pub(crate) struct Doc<'a> {
    pub(crate) model: &'a mut TextModel,
    pub(crate) reg: &'a Registry,
    over: Option<(usize, Line)>,
    pub(crate) virt: Option<Virtual>,
}

impl<'a> Doc<'a> {
    pub(crate) fn new(model: &'a mut TextModel, reg: &'a Registry) -> Doc<'a> {
        Doc {
            model,
            reg,
            over: None,
            virt: None,
        }
    }

    /// The support of a language.
    pub(crate) fn support(&self, language: &str) -> Result<Rc<LanguageSupport>, String> {
        LanguageSupport::get(self.reg, language)
    }

    /// `forceTokenization(line)`.
    pub(crate) fn force(&mut self, line: usize) -> Result<(), String> {
        self.model
            .force_tokenization(self.reg, line)
            .map_err(|e| e.to_string())
    }

    /// `isCheapToTokenize(line)`.
    pub(crate) fn is_cheap(&mut self, line: usize) -> Result<bool, String> {
        self.model
            .is_cheap_to_tokenize(self.reg, line)
            .map_err(|e| e.to_string())
    }

    /// `getLineTokens(line)` of the real model.
    pub(crate) fn model_line(&mut self, line: usize) -> Result<Line, String> {
        Line::of_model(self.model, self.reg, line)
    }

    /// `getLineContent(line)` of the real model.
    pub(crate) fn model_text(&self, line: usize) -> Vec<u16> {
        self.model.line_content_units(line).unwrap_or_default()
    }

    /// `getLineTokens(line)` of the (virtual) model.
    fn line(&mut self, line: usize) -> Result<Line, String> {
        if let Some((l, tokens)) = &self.over {
            if *l == line {
                return Ok(tokens.clone());
            }
        }
        let line = self.virt.as_ref().map_or(line, |v| (v.line_of)(line));
        self.model_line(line)
    }

    /// `getLineContent(line)` of the (virtual) model.
    pub(crate) fn text(&self, line: usize) -> Vec<u16> {
        if let Some((l, tokens)) = &self.over {
            if *l == line {
                return tokens.text.clone();
            }
        }
        match &self.virt {
            Some(Virtual {
                text: Some((l, text)),
                ..
            }) if *l == line => text.clone(),
            Some(v) => self.model_text((v.line_of)(line)),
            None => self.model_text(line),
        }
    }

    /// `getLanguageIdAtPosition(line, column)` of the real model. Monaco validates the position first, so a
    /// line past the end reads the last line, and a column outside the line reads its nearest end.
    pub(crate) fn language_at(&mut self, line: usize, column: usize) -> Result<String, String> {
        let line = line.clamp(1, self.model.line_count().max(1));
        let text_len = self.model.line_content_units(line).map_or(0, |t| t.len());
        let column = column.clamp(1, text_len + 1);
        Ok(self.model_line(line)?.language_at(column as i64 - 1))
    }

    pub(crate) fn model_language(&self) -> String {
        self.model.language_id().to_string()
    }
}

/// `isLanguageDifferentFromLineStart(model, position)`.
fn is_language_different_from_line_start(
    doc: &mut Doc,
    line: usize,
    column: usize,
) -> Result<bool, String> {
    doc.force(line)?;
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
    doc.force(start.line)?;
    let start_line = doc.model_line(start.line)?;
    let scoped = start_line.scoped(start.column as i64 - 1);
    let before_slice = if is_language_different_from_line_start(doc, start.line, start.column)? {
        let first = scoped.first_char;
        let within = (start.column - 1) - first;
        start_line.slice(first, first + within)
    } else {
        start_line.slice(0, start.column - 1)
    };
    let before = processed(&before_slice, doc.reg)?;

    // After the range.
    let position = if range.is_empty() {
        range.start
    } else {
        range.end
    };
    doc.force(position.line)?;
    let end_line = doc.model_line(position.line)?;
    let end_scoped = end_line.scoped(position.column as i64 - 1);
    let after_slice = end_line.slice(position.column - 1, end_scoped.last_char);
    let after = processed(&after_slice, doc.reg)?;

    // The previous line, when the language of the range's line starts there and continues from it.
    let previous = if start.line == 1 || scoped.first_char != 0 {
        Line::empty()
    } else {
        doc.force(start.line - 1)?;
        let prev_line = doc.model_line(start.line - 1)?;
        let prev_scoped = prev_line.scoped(prev_line.text.len() as i64);
        if scoped.language != prev_scoped.language {
            Line::empty()
        } else {
            let slice = prev_line.slice(prev_scoped.first_char, prev_scoped.last_char);
            processed(&slice, doc.reg)?
        }
    };
    Ok(Contexts {
        before,
        after,
        previous,
    })
}

/// `ProcessedIndentRulesSupport`: the rule tests on a line's processed text.
pub(crate) fn processed_line_text(doc: &mut Doc, line: usize) -> Result<Vec<u16>, String> {
    // The virtual models have no `forceTokenization`.
    if doc.over.is_none() && doc.virt.is_none() {
        doc.force(line)?;
    }
    let tokens = doc.line(line)?;
    Ok(processed(&tokens, doc.reg)?.text)
}

pub(crate) fn rules_of(support: &LanguageSupport) -> Result<&IndentRules, String> {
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
    /// The line that the indentation comes from, when there is one.
    pub line: Option<usize>,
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
            let text = doc.text(last);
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

/// `getInheritIndentForLine(autoIndent, model, lineNumber, honorIntentialIndent)`.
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
    let support = doc.support(&model_language)?;
    if support.indent.is_none() {
        return Ok(None);
    }
    let rules = rules_of(&support)?;
    let empty = Inherit {
        indentation: Vec::new(),
        indent: false,
        line: None,
    };
    if line <= 1 {
        return Ok(Some(empty));
    }
    for prior in (1..line).rev() {
        if !doc.text(prior).is_empty() {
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
    let preceding_text = doc.text(preceding);
    if rules.should_increase(&preceding_processed)
        || rules.should_indent_next_line(&preceding_processed)
    {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: true,
            line: Some(preceding),
        }));
    }
    if rules.should_decrease(&preceding_processed) {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: false,
            line: Some(preceding),
        }));
    }
    if preceding == 1 {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: false,
            line: Some(preceding),
        }));
    }
    let previous_line = preceding - 1;
    let previous_text = doc.text(previous_line);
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
        let text = doc.text(stop_line + 1);
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&text),
            indent: false,
            line: Some(stop_line + 1),
        }));
    }
    if honor_intentional_indent {
        return Ok(Some(Inherit {
            indentation: leading_whitespace(&preceding_text),
            indent: false,
            line: Some(preceding),
        }));
    }
    for i in (1..=preceding).rev() {
        let processed_i = processed_line_text(doc, i)?;
        if rules.should_increase(&processed_i) {
            let text = doc.text(i);
            return Ok(Some(Inherit {
                indentation: leading_whitespace(&text),
                indent: true,
                line: Some(i),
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
            let text = doc.text(stop_line + 1);
            return Ok(Some(Inherit {
                indentation: leading_whitespace(&text),
                indent: false,
                line: Some(stop_line + 1),
            }));
        } else if rules.should_decrease(&processed_i) {
            let text = doc.text(i);
            return Ok(Some(Inherit {
                indentation: leading_whitespace(&text),
                indent: false,
                line: Some(i),
            }));
        }
    }
    let text = doc.text(1);
    Ok(Some(Inherit {
        indentation: leading_whitespace(&text),
        indent: false,
        line: Some(1),
    }))
}

/// The config's `shiftIndent` and `unshiftIndent` (`cursorTypeEditOperations.js`): one level more or less,
/// computed from the indentation length plus one.
pub(crate) fn shift(cfg: &CursorConfig, indentation: &[u16]) -> Vec<u16> {
    shift_indent(
        indentation,
        indentation.len() + 1,
        cfg.tab_size,
        cfg.indent_size,
        cfg.insert_spaces,
    )
}

pub(crate) fn unshift(cfg: &CursorConfig, indentation: &[u16]) -> Vec<u16> {
    unshift_indent(
        indentation,
        indentation.len() + 1,
        cfg.tab_size,
        cfg.indent_size,
        cfg.insert_spaces,
    )
}

pub(crate) fn normalize(cfg: &CursorConfig, text: &[u16]) -> Vec<u16> {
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
    let support = doc.support(&language)?;
    if support.indent.is_none() {
        return Ok(None);
    }
    doc.force(range.start.line)?;
    let contexts = processed_contexts(doc, range)?;
    let before_enter_text = contexts.before.text.clone();
    let before_enter_indent = leading_whitespace(&before_enter_text);
    let after_enter_text = contexts.after.text.clone();

    // `createVirtualModelWithModifiedTokensAtLine`: the start line is the processed text before the range.
    doc.over = Some((range.start.line, contexts.before.clone()));
    let different =
        is_language_different_from_line_start(doc, range.start.line, range.start.column)?;
    let current_line = doc.model_text(range.start.line);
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
    /// `removeText`, as the rule gives it.
    pub remove_text: usize,
    pub indentation: Vec<u16>,
}

pub(crate) fn enter_action(
    doc: &mut Doc,
    auto_indent_level: u8,
    range: Range,
) -> Result<Option<EnterResult>, String> {
    doc.force(range.start.line)?;
    let language = doc.language_at(range.start.line, range.start.column)?;
    let support = doc.support(&language)?;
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
    let line_text = doc.model_text(range.start.line);
    let mut indentation: Vec<u16> = leading_whitespace(&line_text);
    indentation.truncate(range.start.column.saturating_sub(1));
    if remove > 0 {
        let keep = indentation.len().saturating_sub(remove);
        indentation.truncate(keep);
    }
    Ok(Some(EnterResult {
        indent_action,
        append_text: append,
        remove_text: remove,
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
    let line_text = doc.model_text(range.start.line);
    let indentation_before_caret = {
        let mut v = leading_whitespace(&line_text);
        v.truncate(range.start.column.saturating_sub(1));
        v
    };
    if cfg.auto_indent == auto_indent::KEEP || !doc.is_cheap(range.start.line)? {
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
                &doc.model_text(range.end.line),
                range.end.column,
                cfg.tab_size,
            );
            let end_text = doc.model_text(range.end.line);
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

/// `getIndentActionForType`: the indentation of the line after `ch` is typed over `range`, or `None` when typing it
/// changes nothing about the indentation.
pub(crate) fn indent_action_for_type(
    doc: &mut Doc,
    cfg: &CursorConfig,
    range: Range,
    ch: &[u16],
) -> Result<Option<Vec<u16>>, String> {
    if cfg.auto_indent < auto_indent::FULL
        || is_language_different_from_line_start(doc, range.start.line, range.start.column)?
    {
        return Ok(None);
    }
    let language = doc.language_at(range.start.line, range.start.column)?;
    let support = doc.support(&language)?;
    let Some(rules) = &support.indent else {
        return Ok(None);
    };
    let contexts = processed_contexts(doc, range)?;
    let around = [contexts.before.content(), contexts.after.content()].concat();
    let around_with_ch = [contexts.before.content(), ch, contexts.after.content()].concat();
    if !rules.should_decrease(&around) && rules.should_decrease(&around_with_ch) {
        let inherited = inherit_indent_for_line(doc, cfg.auto_indent, range.start.line, false)?;
        return Ok(inherited.map(|r| {
            if r.indent {
                r.indentation
            } else {
                unshift(cfg, &r.indentation)
            }
        }));
    }
    if !range.is_empty() || range.start.line == 1 {
        return Ok(None);
    }
    let previous = doc.model_text(range.start.line - 1);
    if !rules.should_indent_next_line(&previous) || !rules.should_increase(&around_with_ch) {
        return Ok(None);
    }
    let Some(inherited) = inherit_indent_for_line(doc, cfg.auto_indent, range.start.line, false)?
    else {
        return Ok(None);
    };
    // An indentation that is not the inferred one was changed on purpose, and stays.
    let actual = leading_whitespace(&doc.model_text(range.start.line));
    let model_support = doc.support(&doc.model_language())?;
    let opens = model_support.pairs.open_by_end(ch).next().is_some();
    if shift(cfg, &inherited.indentation) == actual && opens && is_blank(&around) {
        return Ok(Some(inherited.indentation));
    }
    Ok(None)
}
