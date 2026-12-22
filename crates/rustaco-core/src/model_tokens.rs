//! Monaco's tokens of a model: `ContiguousTokensStore` with `ContiguousTokensEditing` (the tokens of each line and
//! how an edit moves them) and `TrackingTokenizationStateStore` (the state at the end of each line, and which of
//! those states an edit made invalid).
//!
//! A line is tokenized when something forces it, from the first invalid line on. Tokenizing stops as soon as a
//! line ends in the state it ended in before the edit, so a keystroke in a long document costs one line.
//!
//! Monaco also tokenizes in the background, between user actions. The port has no background: a caller that asks
//! what Monaco's typing code asks (`has_accurate_tokens`, `is_cheap_to_tokenize`) first calls
//! `assume_background_complete`, which stands for the state Monaco reaches when it is left alone.

use std::ops::Range as IndexRange;
use std::rc::Rc;

use crate::brackets::Hit;
use crate::model::{ContentChange, TextModel};
use crate::monarch::{request_language, LineState, MonarchError, Registry, Token};
use crate::position::{Position, Range};

/// `CHEAP_TOKENIZATION_LENGTH_LIMIT`.
const CHEAP_LENGTH: usize = 2048;

/// `LARGE_FILE_SIZE_THRESHOLD` and `LARGE_FILE_LINE_COUNT_THRESHOLD`: a model above either has no tokens.
const LARGE_FILE_SIZE: usize = 20 * 1024 * 1024;
const LARGE_FILE_LINES: usize = 300_000;

/// The tokens of a line as the store keeps them.
#[derive(Clone, Debug)]
pub(crate) struct LineTokenList {
    pub tokens: Vec<Token>,
    /// The end of the last token, which is the line's length.
    pub len: usize,
    /// Monaco's `BALANCED_BRACKETS` bit. Only `nullTokenizeEncoded` leaves it out: the line was too long, or its
    /// tokenizer threw.
    pub balanced: bool,
    /// Monaco's `EMPTY_LINE_TOKENS`, which it stores for a line with no text that starts in the model's language.
    /// Text inserted in such a line has no token until the line is tokenized again.
    pub blank: bool,
}

#[derive(Clone, Debug, Default)]
struct Entry {
    /// `None` until the line is tokenized, and for a line an edit inserted.
    tokens: Option<Rc<LineTokenList>>,
    end_state: Option<LineState>,
    /// The brackets the bracket tokenizer finds on the line, kept until its tokens or text change.
    hits: Option<Rc<Vec<Hit>>>,
    /// The brackets of the line in the tree that Monaco shows until the background tokenization completes. New tokens
    /// do not change them.
    initial_hits: Option<Rc<Vec<Hit>>>,
}

/// The language of a model, and its line tokens.
#[derive(Clone, Debug)]
pub(crate) struct ModelTokens {
    /// Monaco's `getLanguageId()`. A model's default language is `plaintext`.
    pub(crate) language_id: String,
    /// One entry per line, or none after a flush.
    entries: Vec<Entry>,
    /// `RangePriorityQueueImpl`: the 0-based lines whose end state is invalid, as sorted, disjoint ranges.
    invalid: Vec<IndexRange<usize>>,
    background_complete: bool,
    /// Monaco's `BackgroundTokenizationState.Completed`, which an edit does not take back.
    pub(crate) completed: bool,
    /// Goes up each time a line gets new tokens.
    pub(crate) epoch: u64,
    /// Monaco's `isTooLargeForTokenization()`, decided when the model is created.
    too_large: bool,
    /// The registry's `generation` the tokens were made with.
    generation: u32,
}

impl Default for ModelTokens {
    fn default() -> Self {
        ModelTokens {
            language_id: "plaintext".to_string(),
            entries: Vec::new(),
            invalid: Vec::new(),
            background_complete: false,
            completed: false,
            epoch: 0,
            too_large: false,
            generation: 0,
        }
    }
}

impl ModelTokens {
    /// Decides `isTooLargeForTokenization()` from the text a model is created with.
    pub(crate) fn set_initial_size(&mut self, length: usize, line_count: usize) {
        self.too_large = length > LARGE_FILE_SIZE || line_count > LARGE_FILE_LINES;
    }

    /// `todo_resetTokenization`: every line is to be tokenized again.
    pub(crate) fn flush(&mut self) {
        self.entries.clear();
        self.invalid.clear();
        self.epoch += 1;
    }

    pub(crate) fn forget_initial_hits(&mut self) {
        for entry in &mut self.entries {
            entry.initial_hits = None;
        }
    }

    fn ensure(&mut self, line_count: usize) {
        if self.entries.is_empty() {
            self.entries.resize_with(line_count, Entry::default);
            self.invalid = vec![IndexRange {
                start: 0,
                end: line_count,
            }];
        }
        debug_assert_eq!(self.entries.len(), line_count);
    }

    /// `handleDidChangeContent` for an edit: the tokens move with the text, and the edited lines become invalid.
    pub(crate) fn accept_changes(&mut self, changes: &[ContentChange]) {
        if changes.is_empty() {
            return;
        }
        self.background_complete = false;
        if self.entries.is_empty() {
            return;
        }
        for change in changes {
            let newline = u16::from(b'\n');
            let eol_count = change.text.iter().filter(|&&u| u == newline).count();
            let first_line_length = change
                .text
                .iter()
                .position(|&u| u == newline || u == u16::from(b'\r'))
                .unwrap_or(change.text.len());
            self.accept_edit(change.range, eol_count, first_line_length);
        }
    }

    fn accept_edit(&mut self, range: Range, eol_count: usize, first_line_length: usize) {
        let first = range.start.line - 1;
        let last = range.end.line - 1;
        // `ContiguousTokensStore.acceptEdit`.
        let mut tokens = self.entries[first].tokens.take();
        if first == last {
            tokens = delete(tokens, range.start.column - 1, range.end.column - 1);
        } else {
            tokens = tokens.and_then(|t| {
                let end = t.len;
                delete(Some(t), range.start.column - 1, end)
            });
            let rest = delete(self.entries[last].tokens.take(), 0, range.end.column - 1);
            tokens = append(tokens, rest);
        }
        if eol_count > 0 || first_line_length > 0 {
            if eol_count > 0 {
                tokens = tokens.and_then(|t| {
                    let end = t.len;
                    delete(Some(t), range.start.column - 1, end)
                });
            }
            tokens = insert(tokens, range.start.column - 1, first_line_length);
        }
        // `TokenizationStateStore.acceptChange`: the last end state is kept, though it belongs to old text. When
        // the new state equals it, the lines after it are still right.
        let old_count = last - first + 1;
        let end_state = self.entries[last].end_state.take();
        let mut replacement = vec![Entry::default(); eol_count + 1];
        replacement[0].tokens = tokens;
        replacement[eol_count].end_state = end_state;
        self.entries.splice(first..=last, replacement);
        self.invalidate_and_resize(first, last + 1, eol_count + 1, old_count);
    }

    /// `RangePriorityQueueImpl.addRangeAndResize`: the lines `start..end` are replaced by `new_length` lines, all
    /// invalid.
    fn invalidate_and_resize(
        &mut self,
        start: usize,
        end: usize,
        new_length: usize,
        old_length: usize,
    ) {
        let moved = |line: usize| line + new_length - old_length;
        let mut merged = IndexRange {
            start,
            end: start + new_length,
        };
        let mut out = Vec::with_capacity(self.invalid.len() + 1);
        let mut after = Vec::new();
        for r in self.invalid.drain(..) {
            if r.end < start {
                out.push(r);
            } else if r.start > end {
                after.push(moved(r.start)..moved(r.end));
            } else {
                merged.start = merged.start.min(r.start);
                if r.end > end {
                    merged.end = merged.end.max(moved(r.end));
                }
            }
        }
        out.push(merged);
        out.extend(after);
        self.invalid = out;
    }

    fn first_invalid(&self) -> Option<usize> {
        self.invalid.first().map(|r| r.start)
    }

    /// `TrackingTokenizationStateStore.setEndState` for the first invalid line.
    fn set_end_state(&mut self, line: usize, state: LineState) {
        let first = &mut self.invalid[0];
        debug_assert_eq!(first.start, line);
        first.start += 1;
        if first.start == first.end {
            self.invalid.remove(0);
        }
        let old = &mut self.entries[line].end_state;
        if old.as_ref().is_some_and(|o| o.equals(&state)) {
            return;
        }
        *old = Some(state);
        let next = line + 1;
        if next < self.entries.len() && self.first_invalid() != Some(next) {
            // The next line starts in another state than before.
            match self.invalid.first_mut() {
                Some(r) if r.start == next + 1 => r.start = next,
                _ => self.invalid.insert(0, next..next + 1),
            }
        }
    }

    /// The tokens of a 0-based line as they are now, without tokenizing.
    fn current(&self, line: usize) -> Option<Rc<LineTokenList>> {
        self.entries.get(line).and_then(|e| e.tokens.clone())
    }

    /// Whether the model has a tokenizer: its language has one, and it is not too large.
    fn has_tokenizer(&self, reg: &Registry) -> Result<bool, MonarchError> {
        Ok(!self.too_large && reg.has_tokenizer(&self.language_id)?)
    }
}

/// `ContiguousTokensEditing.delete`. `None` stays `None`, and a line whose text is all deleted has no tokens, which
/// is Monaco's `EMPTY_LINE_TOKENS`.
fn delete(line: Option<Rc<LineTokenList>>, from: usize, to: usize) -> Option<Rc<LineTokenList>> {
    let line = line?;
    if from == to || line.blank {
        return Some(line);
    }
    let delta = to - from;
    let mut out: Vec<Token> = Vec::with_capacity(line.tokens.len());
    let mut last_end = 0;
    for (i, t) in line.tokens.iter().enumerate() {
        let end = line.tokens.get(i + 1).map_or(line.len, |n| n.offset);
        let new_end = if end <= from {
            end
        } else if end <= to {
            from
        } else {
            end - delta
        };
        if new_end > last_end {
            out.push(Token {
                offset: last_end,
                token_type: t.token_type.clone(),
                language: t.language.clone(),
            });
            last_end = new_end;
        }
    }
    Some(Rc::new(LineTokenList {
        blank: out.is_empty(),
        tokens: out,
        len: line.len.saturating_sub(delta),
        balanced: line.balanced,
    }))
}

/// `ContiguousTokensEditing.append`.
fn append(
    line: Option<Rc<LineTokenList>>,
    other: Option<Rc<LineTokenList>>,
) -> Option<Rc<LineTokenList>> {
    // An empty other line leaves this one as it is, and an empty line becomes the other one.
    if other.as_ref().is_some_and(|o| o.blank) {
        return line;
    }
    if line.as_ref().is_some_and(|l| l.blank) {
        return other;
    }
    let (line, other) = (line?, other?);
    let mut tokens = line.tokens.clone();
    tokens.extend(other.tokens.iter().map(|t| Token {
        offset: t.offset + line.len,
        token_type: t.token_type.clone(),
        language: t.language.clone(),
    }));
    Some(Rc::new(LineTokenList {
        tokens,
        len: line.len + other.len,
        balanced: line.balanced && other.balanced,
        blank: false,
    }))
}

/// `ContiguousTokensEditing.insert`: the text joins the token before it.
fn insert(line: Option<Rc<LineTokenList>>, at: usize, length: usize) -> Option<Rc<LineTokenList>> {
    let line = line?;
    if line.blank || length == 0 {
        return Some(line);
    }
    let mut out = (*line).clone();
    for t in out.tokens.iter_mut().skip(1) {
        if t.offset >= at.max(1) {
            t.offset += length;
        }
    }
    // A token that starts exactly at the insertion moves, so the one before it grows.
    out.len += length;
    Some(Rc::new(out))
}

impl TextModel {
    /// Monaco's `getLanguageId()`.
    pub fn language_id(&self) -> &str {
        &self.tokens.language_id
    }

    /// Monaco's `setLanguage`: the previous language when it changed, and the tokens are dropped.
    pub fn set_language_id(&mut self, language_id: &str) -> Option<String> {
        if self.tokens.language_id == language_id {
            return None;
        }
        request_language(language_id);
        self.tokens.flush();
        self.tokens.background_complete = false;
        let old = std::mem::replace(&mut self.tokens.language_id, language_id.to_string());
        self.reset_bracket_tree();
        Some(old)
    }

    /// The classic tokens of a line (1-based), tokenizing the lines before it as needed.
    pub fn line_tokens(&mut self, reg: &Registry, line: usize) -> Result<Vec<Token>, MonarchError> {
        if line == 0 || line > self.line_count() {
            return Err(MonarchError::Definition(format!(
                "line {line} is out of range"
            )));
        }
        self.force_tokenization(reg, line)?;
        Ok(match self.tokens.current(line - 1) {
            Some(t) => t.tokens.clone(),
            None => vec![Token {
                offset: 0,
                token_type: String::new(),
                language: self.tokens.language_id.clone(),
            }],
        })
    }

    /// `forceTokenization(line)`: tokenizes the invalid lines up to `line` (1-based).
    pub(crate) fn force_tokenization(
        &mut self,
        reg: &Registry,
        line: usize,
    ) -> Result<(), MonarchError> {
        if self.tokens.generation != reg.generation() {
            self.tokens.generation = reg.generation();
            self.tokens.flush();
        }
        self.tokens.ensure(self.line_count());
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(());
        }
        while let Some(index) = self.tokens.first_invalid().filter(|&i| i < line) {
            let state = self.start_state(reg, index)?;
            let text = self.line_content_units(index + 1).unwrap_or_default();
            let (list, end) = self.safe_tokenize(reg, &text, &state);
            let entry = &mut self.tokens.entries[index];
            entry.tokens = Some(Rc::new(list));
            entry.hits = None;
            self.tokens.epoch += 1;
            self.tokens.set_end_state(index, end);
        }
        Ok(())
    }

    /// `getStartState`, for a line whose previous line is valid.
    fn start_state(&self, reg: &Registry, index: usize) -> Result<LineState, MonarchError> {
        match index.checked_sub(1) {
            None => reg.initial_state_for(&self.tokens.language_id),
            Some(previous) => Ok(self.tokens.entries[previous]
                .end_state
                .clone()
                .expect("the line before the first invalid line has an end state")),
        }
    }

    /// Monaco's `safeTokenize`: when the tokenizer throws, the line is one token of the model's language, with no
    /// brackets, and the state goes on unchanged.
    fn safe_tokenize(
        &self,
        reg: &Registry,
        text: &[u16],
        state: &LineState,
    ) -> (LineTokenList, LineState) {
        let language = &self.tokens.language_id;
        match reg.tokenize_line(language, text, true, state) {
            Ok((tokens, end)) => (
                LineTokenList {
                    blank: text.is_empty()
                        && tokens.first().is_none_or(|t| t.language == *language),
                    tokens,
                    len: text.len(),
                    balanced: !reg.is_too_long(language, text.len()),
                },
                end,
            ),
            Err(_) => (
                LineTokenList {
                    tokens: vec![Token {
                        offset: 0,
                        token_type: String::new(),
                        language: language.clone(),
                    }],
                    len: text.len(),
                    balanced: false,
                    blank: text.is_empty(),
                },
                state.clone(),
            ),
        }
    }

    /// `getLineTokens(line)`: the tokens as they are now, which may be stale after an edit. `None` when the line was
    /// never tokenized.
    pub(crate) fn current_line_tokens(
        &mut self,
        reg: &Registry,
        line: usize,
    ) -> Result<Option<Rc<LineTokenList>>, MonarchError> {
        if self.tokens.background_complete {
            self.force_tokenization(reg, line)?;
        }
        Ok(self.tokens.current(line - 1))
    }

    /// Takes the background tokenization as finished until the next edit.
    pub(crate) fn assume_background_complete(&mut self) {
        self.tokens.background_complete = true;
        self.tokens.completed = true;
    }

    /// The background tokenization of a model that is attached to an editor, run to its end. Returns whether a line
    /// has new tokens.
    pub fn tokenize_in_background(&mut self, reg: &Registry) -> Result<bool, MonarchError> {
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(false);
        }
        let epoch = self.tokens.epoch;
        self.force_tokenization(reg, self.line_count())?;
        let changed = epoch != self.tokens.epoch;
        if changed {
            self.bracket_tokens_changed(false);
        }
        if !std::mem::replace(&mut self.tokens.completed, true) {
            self.bracket_tokens_changed(true);
        }
        Ok(changed)
    }

    /// Monaco's `isTooLargeForTokenization()`.
    pub(crate) fn is_too_large_for_tokenization(&self) -> bool {
        self.tokens.too_large
    }

    /// `hasAccurateTokensForLine(line)`.
    pub(crate) fn has_accurate_tokens(
        &self,
        reg: &Registry,
        line: usize,
    ) -> Result<bool, MonarchError> {
        if self.tokens.background_complete || !self.tokens.has_tokenizer(reg)? {
            return Ok(true);
        }
        if self.tokens.entries.is_empty() {
            return Ok(false);
        }
        Ok(self.tokens.first_invalid().is_none_or(|i| line < i + 1))
    }

    /// `isCheapToTokenize(line)`.
    pub(crate) fn is_cheap_to_tokenize(
        &self,
        reg: &Registry,
        line: usize,
    ) -> Result<bool, MonarchError> {
        if self.has_accurate_tokens(reg, line)? {
            return Ok(true);
        }
        let first_invalid = self.tokens.first_invalid().unwrap_or(0) + 1;
        Ok(line == first_invalid
            && self
                .line_max_column(line)
                .is_some_and(|c| c - 1 < CHEAP_LENGTH))
    }

    /// The tokens of the line at `position` with `character` inserted there, or `None` when the model has no
    /// tokenizer (`getTokenTypeIfInsertingCharacter`, up to reading the token type).
    pub(crate) fn tokens_if_inserting(
        &mut self,
        reg: &Registry,
        position: Position,
        character: u16,
    ) -> Result<Option<(Vec<u16>, LineTokenList)>, MonarchError> {
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(None);
        }
        self.force_tokenization(reg, position.line)?;
        let state = self.start_state(reg, position.line - 1)?;
        let mut text = self.line_content_units(position.line).unwrap_or_default();
        text.insert(position.column - 1, character);
        let (list, _) = self.safe_tokenize(reg, &text, &state);
        Ok(Some((text, list)))
    }

    /// The brackets of a line that were kept by `store_line_hits`.
    pub(crate) fn line_hits(&mut self, line: usize) -> Option<Rc<Vec<Hit>>> {
        self.tokens.ensure(self.line_count());
        self.tokens.entries[line - 1].hits.clone()
    }

    pub(crate) fn initial_line_hits(&mut self, line: usize) -> Option<Rc<Vec<Hit>>> {
        self.tokens.ensure(self.line_count());
        self.tokens.entries[line - 1].initial_hits.clone()
    }

    pub(crate) fn store_initial_line_hits(&mut self, line: usize, hits: Rc<Vec<Hit>>) {
        self.tokens.entries[line - 1].initial_hits = Some(hits);
    }

    pub(crate) fn store_line_hits(&mut self, line: usize, hits: Rc<Vec<Hit>>) {
        self.tokens.entries[line - 1].hits = Some(hits);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Edit;
    use crate::monarch::bundled_registry;

    fn fresh_tokens(model: &TextModel, reg: &Registry) -> Vec<Vec<Token>> {
        let mut copy = TextModel::new(&model.value());
        copy.set_language_id(model.language_id());
        (1..=copy.line_count())
            .map(|l| copy.line_tokens(reg, l).unwrap())
            .collect()
    }

    #[test]
    fn edits_keep_the_tokens_equal_to_a_fresh_model() {
        let reg = bundled_registry();
        let mut model = TextModel::new("let a = 1;\n/* b\n c */ let d;\nfoo(`x`);\nend");
        model.set_language_id("javascript");
        model.force_tokenization(&reg, 5).unwrap();
        let edits = [
            (Range::new(Position::new(1, 1), Position::new(1, 1)), "/*"),
            (Range::new(Position::new(3, 2), Position::new(4, 3)), "\n\n"),
            (Range::new(Position::new(2, 1), Position::new(2, 3)), ""),
            (Range::new(Position::new(1, 3), Position::new(3, 1)), "`\n"),
            (Range::new(Position::new(2, 1), Position::new(2, 1)), "`"),
        ];
        for (range, text) in edits {
            model
                .apply_edits(&[Edit::new(range, text)], false, &[])
                .unwrap();
            let got: Vec<Vec<Token>> = (1..=model.line_count())
                .map(|l| model.line_tokens(&reg, l).unwrap())
                .collect();
            assert_eq!(got, fresh_tokens(&model, &reg), "after {text:?}");
        }
    }

    #[test]
    fn an_edit_invalidates_only_its_line_when_the_state_is_unchanged() {
        let reg = bundled_registry();
        let mut model = TextModel::new("a\nb\nc\nd");
        model.set_language_id("javascript");
        model.force_tokenization(&reg, 4).unwrap();
        let at = Position::new(2, 2);
        model
            .apply_edits(&[Edit::new(Range::new(at, at), "x")], false, &[])
            .unwrap();
        assert!(!model.has_accurate_tokens(&reg, 4).unwrap());
        assert!(model.has_accurate_tokens(&reg, 1).unwrap());
        assert!(model.is_cheap_to_tokenize(&reg, 2).unwrap());
        assert!(!model.is_cheap_to_tokenize(&reg, 3).unwrap());
        model.force_tokenization(&reg, 2).unwrap();
        assert!(model.has_accurate_tokens(&reg, 4).unwrap());
    }

    #[test]
    fn an_opened_comment_invalidates_the_next_line() {
        let reg = bundled_registry();
        let mut model = TextModel::new("a\nb\nc");
        model.set_language_id("javascript");
        model.force_tokenization(&reg, 3).unwrap();
        let at = Position::new(1, 1);
        model
            .apply_edits(&[Edit::new(Range::new(at, at), "/*")], false, &[])
            .unwrap();
        model.force_tokenization(&reg, 1).unwrap();
        assert!(!model.has_accurate_tokens(&reg, 2).unwrap());
        assert!(model.is_cheap_to_tokenize(&reg, 2).unwrap());
    }
}
