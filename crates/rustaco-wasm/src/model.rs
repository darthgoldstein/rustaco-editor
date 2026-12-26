//! Monaco's `ITextModel` for `web/model.js`: a model that lives apart from the editors that show it.
//!
//! Positions and ranges cross the boundary as plain numbers. Selections are quadruples of the anchor and the position.
//! The JavaScript side checks its arguments first, so a line or a column here is a whole number that is not negative.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Array, JsString, Object};
use rustaco_core::interval_tree::SearchFilter;
use rustaco_core::model_options::{
    BracketPairColorizationOptions, IndentSize, ModelDefaults, UpdateOptions,
};
use rustaco_core::text_search::{self, SearchParams};
use rustaco_core::{
    ContentEvent, DecorationKind, Edit, Eol, FoundDecoration, ModelEvent, NewDecoration, Position,
    Range, ReverseEdit, Selection, TextModel,
};
use wasm_bindgen::prelude::*;

use crate::{
    changes_to_js, from_js, js_text_units, js_units, model_settings, options_from_dto, set_prop,
    stickiness_from, summary_of, to_js, to_js_string, DecorationDto, IndentSizeInput,
    ModelEventDto, ModelOptionsDto, UpdateOptionsInput, MONARCH,
};

/// The model that a `RustacoModel` and the editors on it share.
pub(crate) type SharedModel = Rc<RefCell<TextModel>>;

#[wasm_bindgen]
pub struct RustacoModel {
    pub(crate) model: SharedModel,
}

/// Monaco's `EndOfLinePreference`: 1 is LF, 2 is CRLF, and anything else is the line ending of the text.
fn preferred_eol(value: u32) -> Option<Eol> {
    match value {
        1 => Some(Eol::Lf),
        2 => Some(Eol::CrLf),
        _ => None,
    }
}

/// Monaco's `EndOfLineSequence`.
fn sequence(value: u32) -> Eol {
    if value == 1 {
        Eol::CrLf
    } else {
        Eol::Lf
    }
}

fn number(value: usize) -> JsValue {
    JsValue::from_f64(value as f64)
}

fn range_of(q: [u32; 4]) -> Range {
    // The ends stay as given. A range that ends before it starts is put in order once it is valid.
    Range {
        start: position(q[0], q[1]),
        end: position(q[2], q[3]),
    }
}

fn position(line: u32, column: u32) -> Position {
    Position::new(line as usize, column as usize)
}

fn quad(r: Range) -> Vec<u32> {
    vec![
        r.start.line as u32,
        r.start.column as u32,
        r.end.line as u32,
        r.end.column as u32,
    ]
}

pub(crate) fn selections_from(flat: &[u32]) -> Vec<Selection> {
    flat.chunks_exact(4)
        .map(|q| Selection {
            anchor: position(q[0], q[1]),
            active: position(q[2], q[3]),
        })
        .collect()
}

/// Edits as three parallel lists. A flag is 1 for `forceMoveMarkers`, plus 2 for `isAutoWhitespaceEdit`.
fn edits_from(ranges: &[u32], texts: &Array, flags: &[u8]) -> Vec<Edit> {
    ranges
        .chunks_exact(4)
        .zip(texts.iter())
        .zip(flags)
        .map(|((q, text), flag)| Edit {
            range: range_of([q[0], q[1], q[2], q[3]]),
            text: js_text_units(&text),
            auto_whitespace: flag & 2 != 0,
            force_move_markers: flag & 1 != 0,
        })
        .collect()
}

/// The edits that revert a batch: `{index, range, text, textChange}`, where `index` is that of the edit it reverts.
fn reverse_to_js(reverse: Vec<ReverseEdit>) -> Result<Array, JsValue> {
    let out = Array::new();
    for edit in reverse {
        let object = Object::new();
        set_prop(&object, "index", &number(edit.index))?;
        set_prop(&object, "range", &to_js(&quad(edit.range))?)?;
        set_prop(&object, "text", &to_js_string(&edit.text).into())?;
        let change = Object::new();
        set_prop(
            &change,
            "oldPosition",
            &number(edit.text_change.old_position),
        )?;
        set_prop(
            &change,
            "oldText",
            &to_js_string(&edit.text_change.old_text).into(),
        )?;
        set_prop(
            &change,
            "newPosition",
            &number(edit.text_change.new_position),
        )?;
        set_prop(
            &change,
            "newText",
            &to_js_string(&edit.text_change.new_text).into(),
        )?;
        set_prop(&object, "textChange", &change)?;
        out.push(&object);
    }
    Ok(out)
}

fn match_to_js(found: text_search::FindMatch) -> Result<JsValue, JsValue> {
    let object = Object::new();
    set_prop(&object, "range", &to_js(&quad(found.range))?)?;
    let matches = found.matches.map(|groups| {
        let groups = groups
            .into_iter()
            .map(|g| g.map_or(JsValue::UNDEFINED, |units| to_js_string(&units).into()));
        JsValue::from(groups.collect::<Array>())
    });
    set_prop(&object, "matches", &matches.unwrap_or(JsValue::NULL))?;
    Ok(object.into())
}

/// One `IModelContentChangedEvent` as the text model makes it, before the events of an operation are merged. The
/// selections that an undo or a redo restores come along for the editors.
fn content_to_js(event: &ContentEvent) -> Result<JsValue, JsValue> {
    let object = Object::new();
    let changes = Array::from(&changes_to_js(event.changes.clone())?);
    for (change, force) in changes.iter().zip(&event.forces) {
        let change = Object::from(change);
        match force {
            Some(force) => set_prop(&change, "forceMoveMarkers", &(*force).into())?,
            None => {
                js_sys::Reflect::delete_property(&change, &"forceMoveMarkers".into())?;
            }
        }
    }
    set_prop(&object, "changes", &changes)?;
    set_prop(&object, "eol", &event.eol.as_str().into())?;
    set_prop(&object, "isEolChange", &event.is_eol_change.into())?;
    set_prop(&object, "versionId", &(event.version_id as f64).into())?;
    set_prop(&object, "isUndoing", &event.is_undoing.into())?;
    set_prop(&object, "isRedoing", &event.is_redoing.into())?;
    set_prop(&object, "isFlush", &event.is_flush.into())?;
    let lengths: Array = event
        .reasons_change_lengths
        .iter()
        .map(|&n| number(n))
        .collect();
    set_prop(&object, "detailedReasonsChangeLengths", &lengths)?;
    Ok(object.into())
}

/// An event of the text for `RustacoEditor.modelContentChanged`, with what JavaScript shows to listeners.
#[wasm_bindgen]
pub struct RustacoContentEvent {
    pub(crate) event: ContentEvent,
}

#[wasm_bindgen]
impl RustacoContentEvent {
    /// The event as `IModelContentChangedEvent`.
    #[wasm_bindgen(js_name = toEvent)]
    pub fn to_event(&self) -> Result<JsValue, JsValue> {
        content_to_js(&self.event)
    }

    /// Whether an undo or a redo gives its selections to the editor with the focus.
    #[wasm_bindgen(getter, js_name = hasSelections)]
    pub fn has_selections(&self) -> bool {
        let given = self.event.resulting_selection.as_ref();
        given.is_some_and(|s| !s.is_empty())
    }

    /// The events that were merged into this one, for the editors. Empty when there was only one.
    pub fn parts(&self) -> Vec<RustacoContentEvent> {
        let parts = self.event.parts.iter().cloned();
        parts.map(|event| RustacoContentEvent { event }).collect()
    }
}

/// Decorations as `[id, ownerId, startLine, startColumn, endLine, endColumn]` for one of the model's own, and as
/// `{id, className, range}` for a coloured bracket.
fn found_to_js(model: &TextModel, found: Vec<FoundDecoration>) -> Result<Array, JsValue> {
    let out = Array::new();
    for decoration in found {
        match decoration {
            FoundDecoration::Own(id, range) => {
                let owner = model.decoration_owner(id).unwrap_or(0);
                let mut fields = vec![id as f64, f64::from(owner)];
                fields.extend(quad(range).into_iter().map(f64::from));
                out.push(&js_sys::Float64Array::from(&fields[..]));
            }
            FoundDecoration::Bracket(bracket) => {
                let object = Object::new();
                set_prop(&object, "id", &bracket.id().into())?;
                set_prop(&object, "className", &bracket.class_name.clone().into())?;
                set_prop(&object, "range", &to_js(&quad(bracket.range))?)?;
                out.push(&object);
            }
        }
    }
    Ok(out)
}

fn js_error(e: impl ToString) -> JsValue {
    js_sys::Error::new(&e.to_string()).into()
}

#[wasm_bindgen]
impl RustacoModel {
    // Reading

    #[wasm_bindgen(js_name = getValue)]
    pub fn value(&self, eol: u32) -> JsString {
        let model = self.model.borrow();
        to_js_string(&model.value_in_range_with_eol(model.full_range(), preferred_eol(eol)))
    }

    #[wasm_bindgen(js_name = getValueInRange)]
    pub fn value_in_range(&self, a: u32, b: u32, c: u32, d: u32, eol: u32) -> JsString {
        let model = self.model.borrow();
        to_js_string(&model.value_in_range_with_eol(range_of([a, b, c, d]), preferred_eol(eol)))
    }

    #[wasm_bindgen(js_name = getValueLengthInRange)]
    pub fn value_length_in_range(&self, a: u32, b: u32, c: u32, d: u32, eol: u32) -> usize {
        let model = self.model.borrow();
        model.value_length_in_range(range_of([a, b, c, d]), preferred_eol(eol))
    }

    #[wasm_bindgen(js_name = getCharacterCountInRange)]
    pub fn character_count_in_range(&self, a: u32, b: u32, c: u32, d: u32, eol: u32) -> usize {
        let model = self.model.borrow();
        model.character_count_in_range(range_of([a, b, c, d]), preferred_eol(eol))
    }

    /// The byte order mark, or an empty string.
    #[wasm_bindgen(js_name = getBOM)]
    pub fn bom(&self) -> JsString {
        to_js_string(self.model.borrow().bom())
    }

    /// The chunks that `createSnapshot(preserveBOM)` reads.
    #[wasm_bindgen(js_name = snapshotChunks)]
    pub fn snapshot_chunks(&self, preserve_bom: bool) -> Array {
        let chunks = self.model.borrow().snapshot_chunks(preserve_bom);
        chunks
            .iter()
            .map(|c| JsValue::from(to_js_string(c)))
            .collect()
    }

    #[wasm_bindgen(js_name = getEOL)]
    pub fn eol(&self) -> String {
        self.model.borrow().eol().as_str().to_string()
    }

    #[wasm_bindgen(js_name = getVersionId)]
    pub fn version_id(&self) -> f64 {
        self.model.borrow().version_id() as f64
    }

    #[wasm_bindgen(js_name = getAlternativeVersionId)]
    pub fn alternative_version_id(&self) -> f64 {
        self.model.borrow().alternative_version_id() as f64
    }

    #[wasm_bindgen(js_name = getLineCount)]
    pub fn line_count(&self) -> usize {
        self.model.borrow().line_count()
    }

    #[wasm_bindgen(js_name = getLineContent)]
    pub fn line_content(&self, line: usize) -> Option<JsString> {
        let content = self.model.borrow().line_content_units(line)?;
        Some(to_js_string(&content))
    }

    #[wasm_bindgen(js_name = getLineLength)]
    pub fn line_length(&self, line: usize) -> Option<usize> {
        self.model.borrow().line_length(line)
    }

    #[wasm_bindgen(js_name = getLinesContent)]
    pub fn lines_content(&self) -> Array {
        let lines = self.model.borrow().lines_content();
        lines
            .iter()
            .map(|l| JsValue::from(to_js_string(l)))
            .collect()
    }

    #[wasm_bindgen(js_name = getLineFirstNonWhitespaceColumn)]
    pub fn line_first_non_whitespace_column(&self, line: usize) -> Option<usize> {
        self.model.borrow().line_first_non_whitespace_column(line)
    }

    #[wasm_bindgen(js_name = getLineLastNonWhitespaceColumn)]
    pub fn line_last_non_whitespace_column(&self, line: usize) -> Option<usize> {
        self.model.borrow().line_last_non_whitespace_column(line)
    }

    // Positions

    #[wasm_bindgen(js_name = getOffsetAt)]
    pub fn offset_at(&self, line: u32, column: u32) -> usize {
        self.model.borrow().offset_at(position(line, column))
    }

    #[wasm_bindgen(js_name = getPositionAt)]
    pub fn position_at(&self, offset: u32) -> Vec<u32> {
        let p = self.model.borrow().position_at(offset as usize);
        vec![p.line as u32, p.column as u32]
    }

    #[wasm_bindgen(js_name = validatePosition)]
    pub fn validate_position(&self, line: u32, column: u32) -> Vec<u32> {
        let p = self
            .model
            .borrow()
            .validate_position(position(line, column));
        vec![p.line as u32, p.column as u32]
    }

    #[wasm_bindgen(js_name = validateRange)]
    pub fn validate_range(&self, a: u32, b: u32, c: u32, d: u32) -> Vec<u32> {
        quad(self.model.borrow().validate_range(range_of([a, b, c, d])))
    }

    #[wasm_bindgen(js_name = isValidRange)]
    pub fn is_valid_range(&self, a: u32, b: u32, c: u32, d: u32) -> bool {
        self.model.borrow().is_valid_range(range_of([a, b, c, d]))
    }

    /// `{word, startColumn, endColumn}`, or `null`. The column is the one that was asked for, valid or not.
    #[wasm_bindgen(js_name = getWordAtPosition)]
    pub fn word_at_position(&self, line: u32, column: u32) -> Result<JsValue, JsValue> {
        let word = MONARCH
            .with(|reg| {
                let mut model = self.model.borrow_mut();
                model.word_at_position(reg, position(line, column))
            })
            .map_err(js_error)?;
        let Some(word) = word else {
            return Ok(JsValue::NULL);
        };
        let object = Object::new();
        set_prop(&object, "word", &to_js_string(&word.word).into())?;
        set_prop(&object, "startColumn", &number(word.start_column))?;
        set_prop(&object, "endColumn", &number(word.end_column))?;
        Ok(object.into())
    }

    /// The word-based suggestion words of this model (`$textualSuggest`
    /// for one model): distinct words without the leading word and
    /// without numbers, in first-seen order.
    #[wasm_bindgen(js_name = wordBasedWords)]
    pub fn word_based_words(&self, leading_word: Option<JsString>) -> Result<Array, JsValue> {
        let leading = leading_word.as_ref().map(js_units);
        let words = MONARCH
            .with(|reg| self.model.borrow().word_based_words(reg, leading.as_deref()))
            .map_err(|e| JsValue::from_str(&e))?;
        let out = Array::new();
        for word in words {
            out.push(&to_js_string(&word).into());
        }
        Ok(out)
    }

    // Searching

    /// `scopes` holds four numbers for each range, and is empty for the whole model.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = findMatches)]
    pub fn find_matches(
        &self,
        search: JsString,
        scopes: Vec<u32>,
        is_regex: bool,
        match_case: bool,
        word_separators: Option<String>,
        capture: bool,
        limit: u32,
    ) -> Result<Array, JsValue> {
        let params = search_params(&search, is_regex, match_case, word_separators);
        let ranges = scopes
            .chunks_exact(4)
            .map(|q| range_of([q[0], q[1], q[2], q[3]]));
        let scopes = (!scopes.is_empty()).then(|| ranges.collect());
        let model = self.model.borrow();
        text_search::find_matches(&model, &params, scopes, capture, limit as usize)
            .into_iter()
            .map(match_to_js)
            .collect()
    }

    /// `findNextMatch`, or `findPreviousMatch` when `previous` is set. The result is `null` when nothing is found.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = findMatch)]
    pub fn find_match(
        &self,
        previous: bool,
        search: JsString,
        line: u32,
        column: u32,
        is_regex: bool,
        match_case: bool,
        word_separators: Option<String>,
        capture: bool,
    ) -> Result<JsValue, JsValue> {
        let params = search_params(&search, is_regex, match_case, word_separators);
        let model = self.model.borrow();
        let start = position(line, column);
        let found = if previous {
            text_search::find_previous_match(&model, &params, start, capture)
        } else {
            text_search::find_next_match(&model, &params, start, capture)
        };
        found.map_or(Ok(JsValue::NULL), match_to_js)
    }

    // Options and language

    #[wasm_bindgen(js_name = getOptions)]
    pub fn options(&self) -> Result<JsValue, JsValue> {
        let options = self.model.borrow().options();
        let object = to_js(&ModelOptionsDto::from(options))?;
        let follows = options.original_indent_size() == IndentSize::TabSize;
        set_prop(
            &Object::from(object.clone()),
            "indentSizeIsTabSize",
            &follows.into(),
        )?;
        Ok(object)
    }

    #[wasm_bindgen(js_name = updateOptions)]
    pub fn update_options(&self, options: JsValue) -> Result<(), JsValue> {
        let input: UpdateOptionsInput = from_js(options)?;
        self.model.borrow_mut().update_options(UpdateOptions {
            tab_size: input.tab_size,
            indent_size: input.indent_size.map(|size| match size {
                IndentSizeInput::Size(n) => IndentSize::Size(n),
                IndentSizeInput::Text(_) => IndentSize::TabSize,
            }),
            insert_spaces: input.insert_spaces,
            trim_auto_whitespace: input.trim_auto_whitespace,
            bracket_pair_colorization: input
                .bracket_colorization_options
                .map(BracketPairColorizationOptions::from),
        });
        Ok(())
    }

    #[wasm_bindgen(js_name = detectIndentation)]
    pub fn detect_indentation(&self, insert_spaces: bool, tab_size: i32) {
        let mut model = self.model.borrow_mut();
        model.detect_indentation(insert_spaces, i64::from(tab_size));
    }

    #[wasm_bindgen(js_name = normalizeIndentation)]
    pub fn normalize_indentation(&self, text: JsString) -> JsString {
        to_js_string(&self.model.borrow().normalize_indentation(&js_units(&text)))
    }

    #[wasm_bindgen(js_name = getLanguageId)]
    pub fn language_id(&self) -> String {
        self.model.borrow().language_id().to_string()
    }

    /// Returns the previous language when it changed.
    #[wasm_bindgen(js_name = setLanguage)]
    pub fn set_language(&self, id: &str) -> Option<String> {
        self.model.borrow_mut().set_language_id(id)
    }

    /// Tokenizes the text to its end, as Monaco does in idle time for a model that an editor shows. Returns whether a
    /// line has new tokens.
    #[wasm_bindgen(js_name = tokenizeInBackground)]
    pub fn tokenize_in_background(&self) -> Result<bool, JsValue> {
        MONARCH
            .with(|reg| self.model.borrow_mut().tokenize_in_background(reg))
            .map_err(js_error)
    }

    /// The same for up to `count` lines of a model of `RustacoModelDefaults`. Returns whether there are more.
    #[wasm_bindgen(js_name = tokenizeSome)]
    pub fn tokenize_some(&self, count: usize) -> Result<bool, JsValue> {
        MONARCH
            .with(|reg| self.model.borrow_mut().tokenize_some(reg, count))
            .map_err(js_error)
    }

    /// Whether the language of the model has a tokenizer, and the model is not too large for it.
    #[wasm_bindgen(js_name = hasTokenizer)]
    pub fn has_tokenizer(&self) -> bool {
        MONARCH.with(|reg| self.model.borrow().has_tokenizer(reg))
    }

    /// Whether there is something to tokenize in the background.
    #[wasm_bindgen(js_name = needsTokens)]
    pub fn needs_tokens(&self) -> bool {
        MONARCH.with(|reg| self.model.borrow_mut().needs_tokens(reg))
    }

    /// The lines that the editor `view` shows, or nothing for an editor that has left.
    #[wasm_bindgen(js_name = setVisibleLines)]
    pub fn set_visible_lines(&self, view: u32, first: Option<usize>, last: Option<usize>) {
        let lines = first.zip(last);
        self.model.borrow_mut().set_visible_lines(view, lines);
    }

    /// Tokenizes lines that have come into view.
    #[wasm_bindgen(js_name = refreshLines)]
    pub fn refresh_lines(&self, first: usize, last: usize) -> Result<(), JsValue> {
        MONARCH
            .with(|reg| self.model.borrow_mut().refresh_lines(reg, first, last))
            .map_err(js_error)
    }

    /// The encoded tokens of a line, end offset and metadata pairs, tokenizing up to it as needed.
    #[wasm_bindgen(js_name = encodedLineTokens)]
    pub fn encoded_line_tokens(&self, line: usize) -> Result<Vec<u32>, JsValue> {
        let theme = crate::current_token_theme()?;
        MONARCH
            .with(|reg| {
                self.model
                    .borrow_mut()
                    .encoded_line_tokens(reg, line, &theme)
                    .map(|tokens| tokens.raw().to_vec())
            })
            .map_err(js_error)
    }

    /// `tokenization.tokenizeIfCheap(lineNumber)`.
    #[wasm_bindgen(js_name = tokenizeIfCheap)]
    pub fn tokenize_if_cheap(&self, line: usize) -> Result<(), JsValue> {
        MONARCH
            .with(|reg| self.model.borrow_mut().tokenize_if_cheap(reg, line))
            .map_err(js_error)
    }

    /// How many times a line has got new tokens, for the editor's render cache.
    #[wasm_bindgen(js_name = tokenEpoch)]
    pub fn token_epoch(&self) -> f64 {
        self.model.borrow().token_epoch() as f64
    }

    /// The encoded tokens of a line as they are now, for drawing it.
    #[wasm_bindgen(js_name = currentEncodedLineTokens)]
    pub fn current_encoded_line_tokens(&self, line: usize) -> Vec<u32> {
        let theme = rustaco_core::token_theme::current_token_theme();
        MONARCH.with(|reg| {
            self.model
                .borrow()
                .current_encoded_line_tokens(reg, line, &theme)
                .raw()
                .to_vec()
        })
    }

    /// `matchBracket` / `findEnclosingBrackets` / `findNextBracket`
    /// for a position, computed on the model in place.
    #[wasm_bindgen(js_name = bracketInfo)]
    pub fn bracket_info(&self, line: usize, column: usize) -> JsValue {
        MONARCH.with(|reg| {
            crate::json_to_js(&rustaco_core::misc::bracket_info_model(
                &mut self.model.borrow_mut(),
                reg,
                line as i64,
                column as i64,
            ))
        })
    }

    /// Whether the buffer might contain U+2028/U+2029
    /// (`TextModel.mightContainUnusualLineTerminators`).
    #[wasm_bindgen(js_name = mightContainUnusualLineTerminators)]
    pub fn might_contain_unusual_line_terminators(&self) -> bool {
        self.model.borrow().might_contain_unusual_line_terminators()
    }

    /// Clears the unusual-line-terminator flag after removal.
    #[wasm_bindgen(js_name = resetUnusualLineTerminatorsFlag)]
    pub fn reset_unusual_line_terminators_flag(&self) {
        self.model
            .borrow_mut()
            .reset_unusual_line_terminators_flag();
    }

    /// Monaco's `editor.colorizeModelLine(model, lineNumber, tabSize)` for this model.
    #[wasm_bindgen(js_name = colorizeLine)]
    pub fn colorize_line(&self, line: usize, tab_size: f64) -> Result<JsString, JsValue> {
        let theme = crate::current_token_theme()?;
        let (text, tokens) = MONARCH
            .with(|reg| {
                let mut model = self.model.borrow_mut();
                let tokens = model.encoded_line_tokens(reg, line, &theme)?;
                let text = model.line_content_units(line).unwrap_or_default();
                Ok::<_, rustaco_core::monarch::MonarchError>((text, tokens))
            })
            .map_err(js_error)?;
        Ok(to_js_string(&rustaco_core::colorize::render_line_html(
            &text, &tokens, tab_size,
        )))
    }

    /// `tokenization.setSemanticTokens`: decode `data` against the
    /// legend (JSON `{tokenTypes, tokenModifiers}`) under the current
    /// theme and replace the model's semantic tokens. Null data
    /// clears them.
    #[wasm_bindgen(js_name = setSemanticTokens)]
    pub fn set_semantic_tokens(
        &self,
        data: Option<Vec<u32>>,
        legend_json: &str,
        complete: bool,
    ) {
        let spans = match data {
            Some(data) => decode_semantic(&data, legend_json),
            None => Vec::new(),
        };
        self.model.borrow_mut().set_semantic_tokens(spans, complete);
    }

    /// `tokenization.setPartialSemanticTokens`.
    #[wasm_bindgen(js_name = setPartialSemanticTokens)]
    pub fn set_partial_semantic_tokens(
        &self,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        data: Vec<u32>,
        legend_json: &str,
    ) {
        let spans = decode_semantic(&data, legend_json);
        let range = Range::new(
            Position::new(start_line, start_column),
            Position::new(end_line, end_column),
        );
        self.model
            .borrow_mut()
            .set_partial_semantic_tokens(range, spans);
    }

    /// `tokenization.hasCompleteSemanticTokens`.
    #[wasm_bindgen(js_name = hasCompleteSemanticTokens)]
    pub fn has_complete_semantic_tokens(&self) -> bool {
        self.model.borrow().has_complete_semantic_tokens()
    }

    /// `tokenization.hasSomeSemanticTokens`.
    #[wasm_bindgen(js_name = hasSomeSemanticTokens)]
    pub fn has_some_semantic_tokens(&self) -> bool {
        self.model.borrow().has_some_semantic_tokens()
    }

    /// A language configuration changed.
    #[wasm_bindgen(js_name = languageConfigurationChanged)]
    pub fn language_configuration_changed(&self) {
        self.model.borrow_mut().language_configuration_changed();
    }

    /// Drops the tokens, as a change of theme does.
    #[wasm_bindgen(js_name = resetTokenization)]
    pub fn reset_tokenization(&self) {
        self.model.borrow_mut().reset_tokenization();
    }

    // Editing

    #[wasm_bindgen(js_name = setValue)]
    pub fn set_value(&self, text: JsString) {
        self.model.borrow_mut().set_value_units(&js_units(&text));
    }

    #[wasm_bindgen(js_name = setEOL)]
    pub fn set_eol(&self, eol: u32) {
        self.model.borrow_mut().set_eol(sequence(eol));
    }

    #[wasm_bindgen(js_name = pushEOL)]
    pub fn push_eol(&self, eol: u32) {
        self.model.borrow_mut().push_eol(sequence(eol));
    }

    #[wasm_bindgen(js_name = pushStackElement)]
    pub fn push_stack_element(&self) {
        self.model.borrow_mut().push_stack_element();
    }

    #[wasm_bindgen(js_name = popStackElement)]
    pub fn pop_stack_element(&self) {
        self.model.borrow_mut().pop_stack_element();
    }

    /// `applyEdits`, and returns the edits that revert it.
    #[wasm_bindgen(js_name = applyEdits)]
    pub fn apply_edits(
        &self,
        ranges: Vec<u32>,
        texts: Array,
        flags: Vec<u8>,
    ) -> Result<Array, JsValue> {
        let edits = edits_from(&ranges, &texts, &flags);
        let applied = self
            .model
            .borrow_mut()
            .apply_edits_without_history(&edits)
            .map_err(js_error)?;
        reverse_to_js(applied.reverse)
    }

    /// `pushEditOperations`, without the cursors after the edit, which `setCursorsAfter` tells next. `before` is
    /// `undefined` without cursors. An edit that is tracked is not merged with others.
    #[wasm_bindgen(js_name = pushEdits)]
    pub fn push_edits(
        &self,
        before: Option<Vec<u32>>,
        ranges: Vec<u32>,
        texts: Array,
        flags: Vec<u8>,
        tracked: bool,
    ) -> Result<Array, JsValue> {
        let edits = edits_from(&ranges, &texts, &flags);
        let before = before.map(|flat| selections_from(&flat));
        let applied = self
            .model
            .borrow_mut()
            .push_edit_operations(&edits, before.as_deref(), !tracked)
            .map_err(js_error)?;
        reverse_to_js(applied.reverse)
    }

    #[wasm_bindgen(js_name = setCursorsAfter)]
    pub fn set_cursors_after(&self, selections: Option<Vec<u32>>) {
        let mut model = self.model.borrow_mut();
        match selections {
            Some(flat) => model.set_cursor_after(&selections_from(&flat)),
            None => model.clear_cursor_after(),
        }
    }

    pub fn undo(&self) {
        self.model.borrow_mut().undo();
    }

    pub fn redo(&self) {
        self.model.borrow_mut().redo();
    }

    #[wasm_bindgen(js_name = canUndo)]
    pub fn can_undo(&self) -> bool {
        self.model.borrow().can_undo()
    }

    #[wasm_bindgen(js_name = canRedo)]
    pub fn can_redo(&self) -> bool {
        self.model.borrow().can_redo()
    }

    // Decorations

    #[wasm_bindgen(js_name = beginDecorationChanges)]
    pub fn begin_decoration_changes(&self) {
        self.model.borrow_mut().begin_decoration_changes();
    }

    #[wasm_bindgen(js_name = endDecorationChanges)]
    pub fn end_decoration_changes(&self) {
        self.model.borrow_mut().end_decoration_changes();
    }

    /// `ranges` holds four numbers for each new decoration, and `options` its options.
    #[wasm_bindgen(js_name = deltaDecorations)]
    pub fn delta_decorations(
        &self,
        owner: u32,
        old_ids: Vec<f64>,
        ranges: Vec<u32>,
        options: Array,
    ) -> Result<Vec<f64>, JsValue> {
        let new = ranges
            .chunks_exact(4)
            .zip(options.iter())
            .map(|(q, options)| {
                let options: DecorationDto = from_js(options)?;
                Ok(NewDecoration {
                    range: range_of([q[0], q[1], q[2], q[3]]),
                    options: options_from_dto(&options),
                })
            })
            .collect::<Result<Vec<_>, JsValue>>()?;
        let old: Vec<u64> = old_ids.iter().map(|&id| id as u64).collect();
        let ids = self.model.borrow_mut().delta_decorations(owner, &old, &new);
        Ok(ids.into_iter().map(|id| id as f64).collect())
    }

    #[wasm_bindgen(js_name = changeDecorationRange)]
    pub fn change_decoration_range(&self, id: f64, a: u32, b: u32, c: u32, d: u32) {
        let mut model = self.model.borrow_mut();
        model.change_decoration_range(id as u64, range_of([a, b, c, d]));
    }

    #[wasm_bindgen(js_name = changeDecorationOptions)]
    pub fn change_decoration_options(&self, id: f64, options: JsValue) -> Result<(), JsValue> {
        let options: DecorationDto = from_js(options)?;
        let mut model = self.model.borrow_mut();
        model.change_decoration_options(id as u64, options_from_dto(&options));
        Ok(())
    }

    #[wasm_bindgen(js_name = removeAllDecorationsWithOwnerId)]
    pub fn remove_all_decorations_with_owner(&self, owner: u32) {
        let mut model = self.model.borrow_mut();
        model.remove_all_decorations_with_owner(owner);
    }

    /// `_setTrackedRange`: a decoration that raises no events. Returns its id, or nothing when it is removed.
    #[wasm_bindgen(js_name = setTrackedRange)]
    pub fn set_tracked_range(
        &self,
        id: Option<f64>,
        range: Option<Vec<u32>>,
        stickiness: u32,
    ) -> Option<f64> {
        let id = id.map(|id| id as u64);
        let range = range.map(|q| range_of([q[0], q[1], q[2], q[3]]));
        let mut model = self.model.borrow_mut();
        let id = model.set_tracked_range(id, range, stickiness_from(Some(stickiness)))?;
        Some(id as f64)
    }

    /// The options of a decoration as the core knows them, or `null`.
    #[wasm_bindgen(js_name = getDecorationOptions)]
    pub fn decoration_options(&self, id: f64) -> Result<JsValue, JsValue> {
        match self.model.borrow().decoration_options(id as u64) {
            Some(options) => to_js(&summary_of(options)),
            None => Ok(JsValue::NULL),
        }
    }

    #[wasm_bindgen(js_name = getDecorationRange)]
    pub fn decoration_range(&self, id: f64) -> Option<Vec<u32>> {
        self.model.borrow().decoration_range(id as u64).map(quad)
    }

    /// `getDecorationsInRange` for a valid range.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = getDecorationsInRange)]
    pub fn decorations_in_range(
        &self,
        a: u32,
        b: u32,
        c: u32,
        d: u32,
        owner: u32,
        filter_out_validation: bool,
        filter_font_decorations: bool,
        only_minimap: bool,
        only_margin: bool,
    ) -> Result<Array, JsValue> {
        let filter = SearchFilter {
            owner_id: owner,
            filter_out_validation,
            filter_font_decorations,
            only_margin_decorations: only_margin,
        };
        let mut model = self.model.borrow_mut();
        let found = MONARCH
            .with(|reg| model.find_decorations(reg, range_of([a, b, c, d]), filter, only_minimap))
            .map_err(js_error)?;
        found_to_js(&model, found)
    }

    #[wasm_bindgen(js_name = getAllDecorations)]
    pub fn all_decorations(
        &self,
        owner: u32,
        filter_out_validation: bool,
        filter_font_decorations: bool,
    ) -> Result<Array, JsValue> {
        let filter = SearchFilter {
            owner_id: owner,
            filter_out_validation,
            filter_font_decorations,
            only_margin_decorations: false,
        };
        let mut model = self.model.borrow_mut();
        let found = MONARCH
            .with(|reg| model.find_all_decorations(reg, filter))
            .map_err(js_error)?;
        found_to_js(&model, found)
    }

    /// The decorations of one kind: `overviewRuler`, `margin`, `injectedText` or `lineHeight`. With `range`, only those
    /// in it.
    #[wasm_bindgen(js_name = getDecorationsOfKind)]
    pub fn decorations_of_kind(
        &self,
        kind: &str,
        range: Option<Vec<u32>>,
        owner: u32,
        filter_out_validation: bool,
        filter_font_decorations: bool,
    ) -> Result<Array, JsValue> {
        let kind = match kind {
            "overviewRuler" => DecorationKind::OverviewRuler,
            "margin" => DecorationKind::Margin,
            "injectedText" => DecorationKind::InjectedText,
            "lineHeight" => DecorationKind::CustomLineHeight,
            _ => DecorationKind::All,
        };
        let filter = SearchFilter {
            owner_id: owner,
            filter_out_validation,
            filter_font_decorations,
            only_margin_decorations: false,
        };
        let mut model = self.model.borrow_mut();
        let found = match range.as_deref() {
            Some(&[a, b, c, d]) => model.search_decorations(range_of([a, b, c, d]), filter, kind),
            _ => model.all_decorations(filter, kind),
        };
        let own = found
            .into_iter()
            .map(|(id, range)| FoundDecoration::Own(id, range));
        found_to_js(&model, own.collect())
    }

    // Events and lifecycle

    /// The events since the last call, in the order Monaco fires them. An event of the text is a
    /// `RustacoContentEvent`, and the others are objects with a `kind`.
    #[wasm_bindgen(js_name = takeEvents)]
    pub fn take_events(&self) -> Result<Array, JsValue> {
        let events = self.model.borrow_mut().take_model_events();
        let out = Array::new();
        for event in events {
            match event {
                ModelEvent::ContentChanged(event) => {
                    out.push(&RustacoContentEvent { event }.into());
                }
                other => {
                    out.push(&to_js(&ModelEventDto::from(other))?);
                }
            }
        }
        Ok(out)
    }

    /// Drops the text, once the model is disposed.
    pub fn dispose(&self) {
        self.model.borrow_mut().dispose();
    }

    /// The size of the undo history in Monaco's count, or `undefined` without one.
    #[wasm_bindgen(js_name = historyBytes)]
    pub fn history_bytes(&self) -> Option<usize> {
        self.model.borrow().history_bytes()
    }

    /// Takes over the history of a closed model, if the text is still the same. Returns whether it is.
    #[wasm_bindgen(js_name = restoreHistory)]
    pub fn restore_history(&self, closed: &RustacoModel) -> bool {
        let mut closed = closed.model.borrow_mut();
        self.model.borrow_mut().restore_history(&mut closed)
    }

    #[wasm_bindgen(js_name = clearHistory)]
    pub fn clear_history(&self) {
        self.model.borrow_mut().clear_history();
    }
}

fn search_params(
    search: &JsString,
    is_regex: bool,
    match_case: bool,
    word_separators: Option<String>,
) -> SearchParams {
    SearchParams {
        search_string: js_units(search),
        is_regex,
        match_case,
        word_separators,
    }
}

/// The part of Monaco's `ModelService` that gives models their options, from the settings that all editors share.
#[wasm_bindgen]
#[derive(Default)]
pub struct RustacoModelDefaults {
    defaults: ModelDefaults,
    /// The options that models had before the settings changed.
    old: Option<ModelDefaults>,
}

#[wasm_bindgen]
impl RustacoModelDefaults {
    #[wasm_bindgen(constructor)]
    pub fn new(settings: JsValue) -> Result<RustacoModelDefaults, JsValue> {
        Ok(Self {
            defaults: ModelDefaults::new(model_settings(&settings)?),
            old: None,
        })
    }

    /// Creates a model with the options for its language.
    #[wasm_bindgen(js_name = createModel)]
    pub fn create_model(&mut self, text: JsString, language: &str, uri: &str) -> RustacoModel {
        let options = self.defaults.creation_options(language, uri);
        let mut model = TextModel::with_creation_options(&js_units(&text), options);
        model.set_language_id(language);
        model.log_content_events();
        model.tokenize_live();
        RustacoModel {
            model: Rc::new(RefCell::new(model)),
        }
    }

    /// The settings have changed. `configureModel` applies them to each model.
    #[wasm_bindgen(js_name = beginConfigure)]
    pub fn begin_configure(&mut self, settings: JsValue) -> Result<(), JsValue> {
        self.old = Some(self.defaults.begin_configure(model_settings(&settings)?));
        Ok(())
    }

    /// `changed` names the settings that have a new value.
    #[wasm_bindgen(js_name = configureModel)]
    pub fn configure_model(&mut self, model: &RustacoModel, uri: &str, changed: Vec<String>) {
        if let Some(old) = &mut self.old {
            let mut model = model.model.borrow_mut();
            self.defaults
                .configure_model(old, &changed, uri, &mut model);
        }
    }

    /// The language of a model has changed from `old`.
    #[wasm_bindgen(js_name = languageChanged)]
    pub fn language_changed(&mut self, model: &RustacoModel, uri: &str, old: &str) {
        let mut model = model.model.borrow_mut();
        self.defaults.language_changed(&mut model, uri, old);
    }

    /// A model is disposed.
    pub fn forget(&mut self, language: &str, uri: &str) {
        self.defaults.forget(language, uri);
    }
}

/// `guessLanguageIdByFilepathOrFirstLine`, for the path of a URI.
#[wasm_bindgen(js_name = detectLanguage)]
pub fn detect_language(path: &str, first_line: JsString) -> Option<String> {
    let line = js_units(&first_line);
    MONARCH.with(|reg| reg.detect_language(path, &line))
}

/// `getLanguageIdByMimeType`.
#[wasm_bindgen(js_name = languageOfMimeType)]
pub fn language_of_mime_type(mime: &str) -> Option<String> {
    MONARCH.with(|reg| reg.language_of_mime_type(mime))
}

#[wasm_bindgen(js_name = isRegisteredLanguage)]
pub fn is_registered_language(id: &str) -> bool {
    MONARCH.with(|reg| reg.is_registered(id))
}

/// Decode semantic token data against a legend under the current theme.
fn decode_semantic(data: &[u32], legend_json: &str) -> Vec<rustaco_core::semantic_tokens::SemanticSpan> {
    #[derive(serde::Deserialize)]
    struct Legend {
        #[serde(rename = "tokenTypes", default)]
        token_types: Vec<String>,
        #[serde(rename = "tokenModifiers", default)]
        token_modifiers: Vec<String>,
    }
    let legend: Legend = serde_json::from_str(legend_json).unwrap_or(Legend {
        token_types: Vec::new(),
        token_modifiers: Vec::new(),
    });
    let theme = rustaco_core::token_theme::current_token_theme();
    rustaco_core::semantic_tokens::decode(data, &legend.token_types, &legend.token_modifiers, &theme)
}

/// Apply semantic token edits to previous data. Returns the new data,
/// or an empty array with `invalid` set through the error string:
/// `invalidDeleteCount` or `invalidStart`.
#[wasm_bindgen(js_name = applySemanticTokenEdits)]
pub fn apply_semantic_token_edits(previous: Vec<u32>, edits_json: &str) -> Result<Vec<u32>, JsValue> {
    #[derive(serde::Deserialize)]
    struct Edit {
        start: usize,
        #[serde(rename = "deleteCount")]
        delete_count: usize,
        data: Option<Vec<u32>>,
    }
    let edits: Vec<Edit> = serde_json::from_str(edits_json).unwrap_or_default();
    let edits: Vec<(usize, usize, Option<Vec<u32>>)> = edits
        .into_iter()
        .map(|edit| (edit.start, edit.delete_count, edit.data))
        .collect();
    rustaco_core::semantic_tokens::apply_edits(&previous, &edits).map_err(|error| {
        JsValue::from_str(match error {
            rustaco_core::semantic_tokens::EditsError::InvalidDeleteCount => {
                "invalidDeleteCount"
            }
            rustaco_core::semantic_tokens::EditsError::InvalidStart => "invalidStart",
        })
    })
}
