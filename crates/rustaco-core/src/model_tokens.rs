//! Monaco's tokens of a model: `ContiguousTokensStore` with `ContiguousTokensEditing` (the tokens of each line and
//! how an edit moves them) and `TrackingTokenizationStateStore` (the state at the end of each line, and which of
//! those states an edit made invalid).
//!
//! A line is tokenized when something forces it, from the first invalid line on. Tokenizing stops as soon as a
//! line ends in the state it ended in before the edit, so a keystroke in a long document costs one line.
//!
//! Monaco also tokenizes in the background, between user actions. A host can do the same: it calls `tokenize_live`
//! once, and `tokenize_in_background` in its idle time. For a host without a background, a caller that asks what
//! Monaco's typing code asks (`has_accurate_tokens`, `is_cheap_to_tokenize`) first calls `assume_background_complete`,
//! which stands for the state Monaco reaches when it is left alone.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range as IndexRange;
use std::rc::Rc;

use crate::model::{first_non_whitespace, ContentChange, TextModel};
use crate::monarch::{bundled_registry, LineState, MonarchError, Registry, Token};
use crate::position::{Position, Range};
use crate::line_tokens::LineTokens;
use crate::semantic_tokens::{self, SemanticSpan};
use crate::token_theme::{TokenTheme, BALANCED_BRACKETS_MASK, DEFAULT_METADATA};

/// `CHEAP_TOKENIZATION_LENGTH_LIMIT`.
const CHEAP_LENGTH: usize = 2048;

/// `LARGE_FILE_SIZE_THRESHOLD` and `LARGE_FILE_LINE_COUNT_THRESHOLD`: a model above either has no tokens.
const LARGE_FILE_SIZE: usize = 20 * 1024 * 1024;
const LARGE_FILE_LINES: usize = 300_000;

/// The tokens of a line as the store keeps them.
#[derive(Debug)]
pub(crate) struct LineTokenList {
    pub tokens: Vec<Token>,
    /// The end of the last token, which is the line's length.
    pub len: usize,
    /// The tokens without Monaco's `BALANCED_BRACKETS` bit. Only `nullTokenizeEncoded` leaves it out: the line
    /// was too long, or its tokenizer threw. Such a token has the default metadata of the model's language.
    pub unbalanced: Vec<usize>,
    /// Monaco's `EMPTY_LINE_TOKENS`, which it stores for a line with no text that starts in the model's language.
    /// Text inserted in such a line has no token until the line is tokenized again.
    pub blank: bool,
    /// The tokens that look like the one before them, and are still apart from it in Monaco: an embedded
    /// region began or ended there, an edit has joined two lines there, or has deleted what was between them.
    pub seams: Vec<usize>,
    /// The encoded tokens of this line under one theme and registry, for the renderer, which asks for the same
    /// lines on every frame. A new list for the line, as an edit or a tokenization makes, starts without one.
    encoded_cache: RefCell<Option<(u64, u64, u32, LineTokens)>>,
}

impl Clone for LineTokenList {
    fn clone(&self) -> LineTokenList {
        LineTokenList {
            tokens: self.tokens.clone(),
            len: self.len,
            unbalanced: self.unbalanced.clone(),
            blank: self.blank,
            seams: self.seams.clone(),
            // The clone may be edited into another line's tokens, as `insert` does.
            encoded_cache: RefCell::new(None),
        }
    }
}

impl LineTokenList {
    /// Whether the token at `index` has the `BALANCED_BRACKETS` bit.
    pub fn balanced_at(&self, index: usize) -> bool {
        !self.unbalanced.contains(&index)
    }

    /// `ContiguousTokensStore._equals`, for new tokens: the encoded tokens, compared as Monaco compares them.
    fn same(&self, new: &LineTokenList) -> bool {
        if self.blank || new.blank {
            return self.blank && new.blank;
        }
        self.len == new.len && self.runs().eq(new.runs())
    }

    /// The tokens as the encoded collector leaves them: neighbouring tokens of equal metadata and language
    /// joined, unless a seam keeps them apart. An iterator, so comparing two lines allocates nothing.
    fn runs(&self) -> impl Iterator<Item = (usize, u32, &str)> {
        let mut last: Option<(u32, &str)> = None;
        self.tokens.iter().enumerate().filter_map(move |(i, t)| {
            let mut meta = t.meta();
            if self.balanced_at(i) {
                meta |= BALANCED_BRACKETS_MASK;
            }
            let look = (meta, t.language.as_str());
            if !self.seams.contains(&i) && last == Some(look) {
                return None;
            }
            last = Some(look);
            Some((t.offset, look.0, look.1))
        })
    }

    /// The encoded tokens of the line (`getLineTokens`), under `theme`. `model_language` is the encoded id of
    /// the model's language, which a token without the balanced-brackets bit takes its metadata from.
    fn encoded(&self, reg: &Registry, theme: &TokenTheme, model_language: u32) -> LineTokens {
        if self.blank || self.tokens.is_empty() {
            return LineTokens::default_for_language(self.len, model_language);
        }
        if let Some((theme_id, registry_id, language, encoded)) = &*self.encoded_cache.borrow() {
            if *theme_id == theme.id() && *registry_id == reg.id() && *language == model_language {
                return encoded.clone();
            }
        }
        let mut out: Vec<u32> = Vec::new();
        let mut last_metadata: Option<u32> = None;
        for (i, t) in self.tokens.iter().enumerate() {
            let metadata = if let Some(metadata) = t.metadata {
                metadata
            } else if self.balanced_at(i) {
                theme.match_token(reg.encode_language_id(&t.language), &t.token_type)
                    | BALANCED_BRACKETS_MASK
            } else {
                model_language | DEFAULT_METADATA
            };
            if last_metadata == Some(metadata) && !self.seams.contains(&i) {
                continue;
            }
            last_metadata = Some(metadata);
            out.push(t.offset as u32);
            out.push(metadata);
        }
        let encoded = LineTokens::from_start_offsets(out, self.len);
        *self.encoded_cache.borrow_mut() =
            Some((theme.id(), reg.id(), model_language, encoded.clone()));
        encoded
    }
}

#[derive(Clone, Debug, Default)]
struct Entry {
    /// `None` until the line is tokenized, and for a line an edit inserted.
    tokens: Option<Rc<LineTokenList>>,
    end_state: Option<LineState>,
}

/// The lines (1-based, with the last one) that `setMultilineTokens` reports: of each run of lines, those from the first
/// one with other tokens than before.
#[derive(Default)]
struct Changes {
    runs: Vec<(usize, usize)>,
    last: Option<usize>,
}

impl Changes {
    fn add(&mut self, index: usize, is_same: impl FnOnce() -> bool) {
        let goes_on = self.last.replace(index).is_some_and(|i| i + 1 == index);
        match self.runs.last_mut() {
            Some(run) if goes_on && run.1 == index => run.1 = index + 1,
            _ if !is_same() => self.runs.push((index + 1, index + 1)),
            _ => {}
        }
    }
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
    /// Whether a line has got tokens since the last flush.
    has_tokens: bool,
    /// Goes up each time a line gets new tokens.
    pub(crate) epoch: u64,
    /// Monaco's `isTooLargeForTokenization()`, decided when the model is created.
    too_large: bool,
    /// The registry's `generation` the tokens were made with.
    generation: u32,
    /// Whether the host tokenizes in the background, so that nothing is assumed about it.
    pub(crate) live: bool,
    /// The lines that each view shows (`AttachedViewHandler.lineRanges`), 1-based and with the last one.
    visible: BTreeMap<u32, (usize, usize)>,
    /// Monaco's `SparseTokensStore`: the semantic tokens, sorted.
    semantic: Vec<SemanticSpan>,
    /// `SparseTokensStore.isComplete`: a document provider answered.
    semantic_complete: bool,
}

impl Default for ModelTokens {
    fn default() -> Self {
        ModelTokens {
            language_id: "plaintext".to_string(),
            entries: Vec::new(),
            invalid: Vec::new(),
            background_complete: false,
            completed: false,
            has_tokens: false,
            epoch: 0,
            too_large: false,
            generation: 0,
            live: false,
            visible: BTreeMap::new(),
            semantic: Vec::new(),
            semantic_complete: false,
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
        self.flush_syntax();
        self.semantic.clear();
        self.semantic_complete = false;
    }

    /// The syntax tokens only: a tokenizer or theme change does not
    /// drop the semantic tokens, which live in their own store.
    pub(crate) fn flush_syntax(&mut self) {
        self.entries.clear();
        self.invalid.clear();
        self.has_tokens = false;
        self.epoch += 1;
    }

    /// `setSemanticTokens`: replace all semantic tokens.
    pub(crate) fn set_semantic(&mut self, spans: Vec<SemanticSpan>, complete: bool) {
        self.semantic = spans;
        self.semantic_complete = complete;
        self.epoch += 1;
    }

    /// `setPartialSemanticTokens`.
    pub(crate) fn set_partial_semantic(&mut self, range: Range, spans: Vec<SemanticSpan>) {
        semantic_tokens::set_partial(&mut self.semantic, range, spans);
        self.epoch += 1;
    }

    pub(crate) fn has_complete_semantic(&self) -> bool {
        self.semantic_complete
    }

    pub(crate) fn has_some_semantic(&self) -> bool {
        !self.semantic.is_empty()
    }

    /// The semantic spans of one 1-based line.
    fn semantic_line(&self, line: usize) -> &[SemanticSpan] {
        let start = self.semantic.partition_point(|span| span.line < line);
        let end = self.semantic.partition_point(|span| span.line <= line);
        &self.semantic[start..end]
    }

    /// Merge the line's semantic spans over its classic tokens.
    fn merged(&self, line: usize, classic: LineTokens) -> LineTokens {
        let spans = self.semantic_line(line);
        if spans.is_empty() {
            classic
        } else {
            semantic_tokens::merge_line(&classic, spans)
        }
    }

    /// `ContiguousTokensStore.hasTokens`, which stays when an edit takes the tokens.
    pub(crate) fn has_tokens(&self) -> bool {
        self.has_tokens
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
            // Semantic tokens still move with the text.
            for change in changes {
                let newline = u16::from(b'\n');
                let eol_count = change.text.iter().filter(|&&u| u == newline).count();
                let first_line_length = change
                    .text
                    .iter()
                    .position(|&u| u == newline || u == u16::from(b'\r'))
                    .unwrap_or(change.text.len());
                let last_line_length = change
                    .text
                    .iter()
                    .rposition(|&u| u == newline || u == u16::from(b'\r'))
                    .map_or(change.text.len(), |index| change.text.len() - index - 1);
                semantic_tokens::adjust_for_edit(
                    &mut self.semantic,
                    change.range,
                    eol_count,
                    first_line_length,
                    last_line_length,
                );
            }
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
            let last_line_length = change
                .text
                .iter()
                .rposition(|&u| u == newline || u == u16::from(b'\r'))
                .map_or(change.text.len(), |index| change.text.len() - index - 1);
            semantic_tokens::adjust_for_edit(
                &mut self.semantic,
                change.range,
                eol_count,
                first_line_length,
                last_line_length,
            );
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
        if eol_count + 1 == old_count {
            // The line count is unchanged, as for a keystroke: the entries are replaced where they stand instead
            // of splicing, which would move every entry after the edit in a large file.
            for entry in &mut self.entries[first..=last] {
                *entry = Entry::default();
            }
            self.entries[first].tokens = tokens;
            self.entries[last].end_state = end_state;
        } else {
            let mut replacement = vec![Entry::default(); eol_count + 1];
            replacement[0].tokens = tokens;
            replacement[eol_count].end_state = end_state;
            self.entries.splice(first..=last, replacement);
        }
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
        if self.invalid.is_empty() {
            self.invalid.push(merged);
            return;
        }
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
    pub(crate) fn current(&self, line: usize) -> Option<Rc<LineTokenList>> {
        self.entries.get(line).and_then(|e| e.tokens.clone())
    }

    /// Whether the model has a tokenizer: its language has one, and it is not too large.
    fn has_tokenizer(&self, reg: &Registry) -> Result<bool, MonarchError> {
        Ok(!self.too_large && reg.has_tokenizer(&self.language_id)?)
    }
}

fn looks_like(a: &Token, b: &Token) -> bool {
    a.language == b.language
        && (a.token_type == b.token_type
            || a.meta() == b.meta())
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
    let mut seams = Vec::new();
    let mut unbalanced = Vec::new();
    let mut last_end = 0;
    // Whether Monaco has the token apart from the last one that is left.
    let mut is_apart = false;
    for (i, t) in line.tokens.iter().enumerate() {
        is_apart |= i > 0 && (!looks_like(&line.tokens[i - 1], t) || line.seams.contains(&i));
        let end = line.tokens.get(i + 1).map_or(line.len, |n| n.offset);
        let new_end = if end <= from {
            end
        } else if end <= to {
            from
        } else {
            end - delta
        };
        if new_end > last_end {
            if is_apart && out.last().is_some_and(|last| looks_like(last, t)) {
                seams.push(out.len());
            }
            if !line.balanced_at(i) {
                unbalanced.push(out.len());
            }
            is_apart = false;
            out.push(Token {
                offset: last_end,
                token_type: t.token_type.clone(),
                language: t.language.clone(),
                metadata: t.metadata,
            });
            last_end = new_end;
        }
    }
    Some(Rc::new(LineTokenList {
        blank: out.is_empty(),
        tokens: out,
        len: line.len.saturating_sub(delta),
        unbalanced,
        seams,
        encoded_cache: RefCell::new(None),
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
    let count = line.tokens.len();
    let mut seams = line.seams.clone();
    if let (Some(a), Some(b)) = (line.tokens.last(), other.tokens.first()) {
        if looks_like(a, b) {
            seams.push(count);
        }
    }
    seams.extend(other.seams.iter().map(|i| i + count));
    let mut unbalanced = line.unbalanced.clone();
    unbalanced.extend(other.unbalanced.iter().map(|i| i + count));
    let mut tokens = line.tokens.clone();
    tokens.extend(other.tokens.iter().map(|t| Token {
        offset: t.offset + line.len,
        token_type: t.token_type.clone(),
        language: t.language.clone(),
        metadata: t.metadata,
    }));
    Some(Rc::new(LineTokenList {
        tokens,
        len: line.len + other.len,
        unbalanced,
        blank: false,
        seams,
        encoded_cache: RefCell::new(None),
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
    /// How many times a line has got new tokens, for a renderer that caches what it drew: it changes whenever
    /// the encoded tokens of some line may have changed without the text changing.
    pub fn token_epoch(&self) -> u64 {
        self.tokens.epoch
    }

    /// The first line (1-based) whose tokens are not accurate, or `None` when every line's are. A model whose
    /// token store was never made has no accurate line.
    pub(crate) fn first_invalid_line(&self) -> Option<usize> {
        if self.tokens.entries.is_empty() {
            return Some(1);
        }
        self.tokens.first_invalid().map(|index| index + 1)
    }

    /// Monaco's `getLanguageId()`.
    pub fn language_id(&self) -> &str {
        &self.tokens.language_id
    }

    /// Monaco's `setLanguage`: the previous language when it changed, and the tokens are dropped.
    pub fn set_language_id(&mut self, language_id: &str) -> Option<String> {
        if self.tokens.language_id == language_id {
            return None;
        }
        bundled_registry().request_rich_language(language_id);
        self.tokens.flush();
        self.tokens.background_complete = false;
        let old = std::mem::replace(&mut self.tokens.language_id, language_id.to_string());
        if self.tokens.live {
            // `todo_resetTokenization`.
            let last = self.line_count();
            self.bracket_tokens_changed(&[(1, last)]);
            self.refresh_visible_lines();
        }
        self.reset_bracket_tree();
        Some(old)
    }

    /// A language configuration changed: the bracket pairs are made
    /// again from the new configuration
    /// (`handleLanguageConfigurationServiceChange`).
    pub fn language_configuration_changed(&mut self) {
        self.reset_bracket_tree();
    }

    /// `todo_resetTokenization`: the syntax tokens are dropped and
    /// made again, as when the theme or the tokenizer changes. The
    /// semantic tokens stay: they are another store.
    pub fn reset_tokenization(&mut self) {
        self.tokens.flush_syntax();
        if self.tokens.live {
            self.refresh_visible_lines();
        }
    }

    /// `todo_resetTokenization(false)` for a new text.
    pub(crate) fn reset_tokens(&mut self) {
        self.tokens.flush();
        if self.tokens.live {
            self.refresh_visible_lines();
        }
    }

    /// `refreshAllVisibleLineTokens`.
    fn refresh_visible_lines(&mut self) {
        let mut views: Vec<(usize, usize)> = self.tokens.visible.values().copied().collect();
        views.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::new();
        for (first, last) in views {
            match joined.last_mut() {
                Some(before) if first <= before.1 + 1 => before.1 = before.1.max(last),
                _ => joined.push((first, last)),
            }
        }
        let reg = crate::monarch::bundled_registry();
        for (first, last) in joined {
            // A broken language definition has no tokens.
            let _ = self.refresh_lines(&reg, first, last);
        }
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
                metadata: None,
            }],
        })
    }

    /// Monaco's `getLineTokens(lineNumber)`: the encoded tokens of a line, tokenizing the lines before it as
    /// needed. A line with no tokens of its own has the default metadata of the model's language.
    pub fn encoded_line_tokens(
        &mut self,
        reg: &Registry,
        line: usize,
        theme: &TokenTheme,
    ) -> Result<LineTokens, MonarchError> {
        if line == 0 || line > self.line_count() {
            return Err(MonarchError::Definition(format!(
                "line {line} is out of range"
            )));
        }
        self.force_tokenization(reg, line)?;
        let len = self.line_max_column(line).map_or(0, |c| c - 1);
        let model_language = reg.encode_language_id(&self.tokens.language_id);
        let classic = match self.tokens.current(line - 1) {
            Some(list) => list.encoded(reg, theme, model_language),
            None => LineTokens::default_for_language(len, model_language),
        };
        Ok(self.tokens.merged(line, classic))
    }

    /// The encoded tokens of a line as they are now, without forcing them, for drawing: a line that was never
    /// tokenized has the default metadata.
    pub fn current_encoded_line_tokens(
        &self,
        reg: &Registry,
        line: usize,
        theme: &TokenTheme,
    ) -> LineTokens {
        let len = self.line_max_column(line).map_or(0, |c| c - 1);
        let model_language = reg.encode_language_id(&self.tokens.language_id);
        let classic = match self.tokens.current(line - 1) {
            Some(list) => list.encoded(reg, theme, model_language),
            None => LineTokens::default_for_language(len, model_language),
        };
        self.tokens.merged(line, classic)
    }

    /// `tokenization.setSemanticTokens`.
    pub fn set_semantic_tokens(&mut self, spans: Vec<SemanticSpan>, complete: bool) {
        self.tokens.set_semantic(spans, complete);
    }

    /// `tokenization.setPartialSemanticTokens`.
    pub fn set_partial_semantic_tokens(&mut self, range: Range, spans: Vec<SemanticSpan>) {
        self.tokens.set_partial_semantic(range, spans);
    }

    /// `tokenization.hasCompleteSemanticTokens`.
    pub fn has_complete_semantic_tokens(&self) -> bool {
        self.tokens.has_complete_semantic()
    }

    /// `tokenization.hasSomeSemanticTokens`.
    pub fn has_some_semantic_tokens(&self) -> bool {
        self.tokens.has_some_semantic()
    }

    /// `forceTokenization(line)`: tokenizes the invalid lines up to `line` (1-based).
    pub(crate) fn force_tokenization(
        &mut self,
        reg: &Registry,
        line: usize,
    ) -> Result<(), MonarchError> {
        if self.tokens.generation != reg.generation() {
            self.tokens.generation = reg.generation();
            self.tokens.flush_syntax();
        }
        self.tokens.ensure(self.line_count());
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(());
        }
        let mut changes = Changes::default();
        while let Some(index) = self.tokens.first_invalid().filter(|&i| i < line) {
            let state = self.start_state(reg, index)?;
            let text = self.line_content_units(index + 1).unwrap_or_default();
            let (list, end) = self.safe_tokenize(reg, &text, true, &state);
            self.set_line_tokens(index, list, &mut changes);
            self.tokens.set_end_state(index, end);
        }
        self.fire_changes(&changes);
        if self.tokens.live {
            self.check_finished();
        }
        Ok(())
    }

    /// `ContiguousTokensStore.setTokens`, for a 0-based line.
    fn set_line_tokens(&mut self, index: usize, list: LineTokenList, changes: &mut Changes) {
        // The list moves into its `Rc`; the comparison below reads it through the `Rc` instead of a deep clone.
        // It stays lazy: `Changes::add` only asks when the line is not part of the run before it, and a line
        // with no tokens before compares nothing.
        let list = Rc::new(list);
        let old = self.tokens.entries[index].tokens.replace(list.clone());
        changes.add(index, || old.is_some_and(|old| old.same(&list)));
        self.tokens.has_tokens = true;
        self.tokens.epoch += 1;
    }

    fn fire_changes(&mut self, changes: &Changes) {
        if !changes.runs.is_empty() {
            self.bracket_tokens_changed(&changes.runs);
        }
    }

    /// `DefaultBackgroundTokenizer.checkFinished`.
    fn check_finished(&mut self) {
        if self.tokens.first_invalid().is_none() && !self.tokens.completed {
            self.tokens.completed = true;
            self.bracket_tokens_completed();
        }
    }

    /// The host tokenizes the model in its idle time from now on.
    pub fn tokenize_live(&mut self) {
        self.tokens.live = true;
    }

    /// Tokenizes up to `count` lines of a live model, in the background. Returns whether there are more.
    pub fn tokenize_some(&mut self, reg: &Registry, count: usize) -> Result<bool, MonarchError> {
        self.tokens.ensure(self.line_count());
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(false);
        }
        let first = self.tokens.first_invalid().unwrap_or(0);
        self.force_tokenization(reg, first + count)?;
        Ok(self.tokens.first_invalid().is_some())
    }

    /// Whether the background tokenizer has a language to work with.
    pub fn has_tokenizer(&self, reg: &Registry) -> bool {
        self.tokens.has_tokenizer(reg).unwrap_or(false)
    }

    /// `_hasLinesToTokenize`.
    pub fn needs_tokens(&mut self, reg: &Registry) -> bool {
        self.tokens.ensure(self.line_count());
        self.tokens.first_invalid().is_some() && self.tokens.has_tokenizer(reg).unwrap_or(false)
    }

    /// The lines that a view shows, or `None` for a view that is gone.
    pub fn set_visible_lines(&mut self, view: u32, lines: Option<(usize, usize)>) {
        match lines {
            Some(lines) => self.tokens.visible.insert(view, lines),
            None => self.tokens.visible.remove(&view),
        };
    }

    /// `refreshRange` with `tokenizeHeuristically`: tokenizes the lines from `first` to `last`. When the lines before
    /// them have no tokens yet, it guesses the state that the first one starts in, and the lines stay invalid.
    pub fn refresh_lines(
        &mut self,
        reg: &Registry,
        first: usize,
        last: usize,
    ) -> Result<(), MonarchError> {
        let line_count = self.line_count();
        self.tokens.ensure(line_count);
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(());
        }
        let first = first.clamp(1, line_count);
        let last = last.min(line_count);
        let first_invalid = self.tokens.first_invalid().map_or(usize::MAX, |i| i + 1);
        if last > first_invalid {
            if first <= first_invalid {
                self.force_tokenization(reg, last)?;
            } else {
                let mut state = self.guess_start_state(reg, first)?;
                let mut changes = Changes::default();
                for line in first..=last {
                    let text = self.line_content_units(line).unwrap_or_default();
                    let (list, end) = self.safe_tokenize(reg, &text, true, &state);
                    self.set_line_tokens(line - 1, list, &mut changes);
                    state = end;
                }
                self.fire_changes(&changes);
            }
        }
        self.check_finished();
        Ok(())
    }

    /// `guessStartState` with `findLikelyRelevantLines`: the state after the lines before `line` with less and less
    /// indentation, from the nearest one whose start state is known.
    fn guess_start_state(&self, reg: &Registry, line: usize) -> Result<LineState, MonarchError> {
        let content = |line| self.line_content_units(line).unwrap_or_default();
        let mut lines = Vec::new();
        let mut known = None;
        // A line of white space alone does not start inside anything.
        let mut least = first_non_whitespace(&content(line)).unwrap_or(0);
        for before in (1..line).rev() {
            if least == 0 {
                break;
            }
            let text = content(before);
            let Some(found) = first_non_whitespace(&text).filter(|&i| i < least) else {
                continue;
            };
            lines.push(text);
            least = found;
            known = match before {
                1 => Some(reg.initial_state_for(&self.tokens.language_id)?),
                _ => self.tokens.entries[before - 2].end_state.clone(),
            };
            if known.is_some() {
                break;
            }
        }
        let mut state = match known {
            Some(state) => state,
            None => reg.initial_state_for(&self.tokens.language_id)?,
        };
        for text in lines.iter().rev() {
            state = self.safe_tokenize(reg, text, false, &state).1;
        }
        Ok(state)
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
        has_eol: bool,
        state: &LineState,
    ) -> (LineTokenList, LineState) {
        let language = &self.tokens.language_id;
        match reg.tokenize_line_for_model(language, text, has_eol, state) {
            Ok((tokens, seams, end)) => {
                let unbalanced = if reg.is_too_long(language, text.len()) {
                    (0..tokens.len()).collect()
                } else {
                    Vec::new()
                };
                (
                    LineTokenList {
                        blank: text.is_empty()
                            && tokens.first().is_none_or(|t| t.language == *language),
                        tokens,
                        len: text.len(),
                        unbalanced,
                        seams,
                        encoded_cache: RefCell::new(None),
                    },
                    end,
                )
            }
            Err(_) => (
                LineTokenList {
                    tokens: vec![Token {
                        offset: 0,
                        token_type: String::new(),
                        language: language.clone(),
                        metadata: None,
                    }],
                    len: text.len(),
                    unbalanced: vec![0],
                    blank: text.is_empty(),
                    seams: Vec::new(),
                    encoded_cache: RefCell::new(None),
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

    /// The tokens of a line as they are now, without forcing them:
    /// what `currentEncodedLineTokens` reads.
    pub(crate) fn current_token_list(&self, line: usize) -> Option<Rc<LineTokenList>> {
        self.tokens.current(line - 1)
    }

    /// Takes the background tokenization as finished until the next edit.
    pub(crate) fn assume_background_complete(&mut self) {
        if self.tokens.live {
            return;
        }
        self.tokens.background_complete = true;
        if !std::mem::replace(&mut self.tokens.completed, true) {
            self.assume_bracket_tokens_completed();
        }
    }

    /// The tokens of every line, when they are taken as complete.
    pub(crate) fn finish_assumed_tokens(&mut self, reg: &Registry) -> Result<(), MonarchError> {
        if self.tokens.background_complete {
            self.force_tokenization(reg, self.line_count())?;
        }
        Ok(())
    }

    /// The background tokenization of a model that is attached to an editor, run to its end. Returns whether a line
    /// has new tokens.
    pub fn tokenize_in_background(&mut self, reg: &Registry) -> Result<bool, MonarchError> {
        if !self.tokens.has_tokenizer(reg)? {
            return Ok(false);
        }
        let epoch = self.tokens.epoch;
        self.force_tokenization(reg, self.line_count())?;
        if !std::mem::replace(&mut self.tokens.completed, true) {
            self.bracket_tokens_completed();
        }
        Ok(epoch != self.tokens.epoch)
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

    /// `tokenizeIfCheap(line)`: force tokenization only when it is
    /// cheap, as Monaco's suggest/inlay paths do; otherwise the
    /// caller reads the line's current (possibly default) tokens.
    pub fn tokenize_if_cheap(
        &mut self,
        reg: &Registry,
        line: usize,
    ) -> Result<(), MonarchError> {
        if line == 0 || line > self.line_count() {
            return Ok(());
        }
        if self.is_cheap_to_tokenize(reg, line)? {
            self.force_tokenization(reg, line)?;
        }
        Ok(())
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
        let (list, _) = self.safe_tokenize(reg, &text, true, &state);
        Ok(Some((text, list)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token_theme;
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
    #[test]
    fn encoded_tokens_join_by_metadata_and_keep_embedded_seams() {
        let reg = bundled_registry();
        let theme = token_theme::current_token_theme();
        let mut model = TextModel::new("const x = 1;");
        model.set_language_id("javascript");
        let encoded = model.encoded_line_tokens(&reg, 1, &theme).unwrap();
        // End offsets cover the line, and every token has the balanced-brackets bit.
        assert_eq!(encoded.end_offset(encoded.count() - 1), 12);
        for i in 0..encoded.count() {
            assert_ne!(encoded.metadata(i) & BALANCED_BRACKETS_MASK, 0);
            assert_eq!(
                token_theme::metadata_language_id(encoded.metadata(i)),
                reg.encode_language_id("javascript")
            );
        }
        // The classic tokens joined by metadata are the encoded tokens.
        let classic = model.line_tokens(&reg, 1).unwrap();
        assert!(encoded.count() <= classic.len());

        let mut model = TextModel::new("<script>let a = 1;</script>");
        model.set_language_id("html");
        let encoded = model.encoded_line_tokens(&reg, 1, &theme).unwrap();
        let languages: Vec<u32> = (0..encoded.count())
            .map(|i| token_theme::metadata_language_id(encoded.metadata(i)))
            .collect();
        assert!(languages.contains(&reg.encode_language_id("javascript")));
        assert!(languages.contains(&reg.encode_language_id("html")));
        assert_eq!(encoded.end_offset(encoded.count() - 1), 27);
    }

    #[test]
    fn a_line_without_a_tokenizer_has_the_default_metadata() {
        let reg = bundled_registry();
        let theme = token_theme::current_token_theme();
        let mut model = TextModel::new("plain text");
        let encoded = model.encoded_line_tokens(&reg, 1, &theme).unwrap();
        assert_eq!(encoded.count(), 1);
        assert_eq!(encoded.end_offset(0), 10);
        assert_eq!(
            encoded.metadata(0),
            1 | DEFAULT_METADATA | BALANCED_BRACKETS_MASK
        );
    }
}
