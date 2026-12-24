//! WebAssembly bindings for `rustaco-core`.
//!
//! Values cross the boundary with Monaco's field names: positions are
//! `{ lineNumber, column }`, ranges are `{ startLineNumber, startColumn,
//! endLineNumber, endColumn }`, and selections are Monaco's `ISelection`
//! shape. Content changes match `IModelContentChange`. The JavaScript layer
//! (see `web/rustaco.js`) is the shell; the DOM view is Rust (`view.rs`).

mod model;
mod view;

use std::cell::{RefCell, RefMut};
use std::cmp::Ordering;
use std::ops::{Deref, DerefMut};

use js_sys::{Array, JsString, Object, Reflect};
use rustaco_core::markers::{MarkerInput, MarkerService};
use rustaco_core::model_options::{ModelOptions, ModelSettings};
use rustaco_core::{ActionArgs, ContributionOptions, Locale, MatchMode, Reason, WordSegmenter};
use rustaco_core::{
    ColumnMove, Command, ContentChange, CursorMoveArgs, DecorationOptions, Edit, EditError, Editor,
    NewDecoration, Position, Range, Selection, Stickiness, TextModel, WordNavigation,
};
use rustaco_core::{
    GlyphMarginOptions, InjectedTextOptions, MinimapOptions, ModelEvent, OverviewRulerOptions,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use crate::model::{selections_from, RustacoContentEvent, RustacoModel, SharedModel};

// Text crosses the boundary as JavaScript strings read and written by UTF-16 code unit, so a lone
// surrogate in the document or in an edit arrives in JavaScript exactly as it was sent.

fn js_units(s: &JsString) -> Vec<u16> {
    // The conversion to a Rust string is fast, but it turns lone surrogates into U+FFFD.
    let text = String::from(s);
    if !text.contains('\u{fffd}') {
        return text.encode_utf16().collect();
    }
    (0..s.length()).map(|i| s.char_code_at(i) as u16).collect()
}

/// Builds a JavaScript string from code units. `fromCharCode` takes its units as call arguments, so
/// a long document is converted in chunks to stay within the engine's argument limit.
fn to_js_string(units: &[u16]) -> JsString {
    const CHUNK: usize = 8192;
    if let Ok(text) = String::from_utf16(units) {
        return JsString::from(text);
    }
    let mut out = JsString::from("");
    for chunk in units.chunks(CHUNK) {
        let piece = JsString::from_char_code(chunk);
        out = out.concat(piece.as_ref());
    }
    out
}

/// Text of an optional JavaScript value: nullish is empty, anything else is converted with `String(v)`.
fn js_text_units(v: &JsValue) -> Vec<u16> {
    if v.is_undefined() || v.is_null() {
        return Vec::new();
    }
    js_units(&JsString::from(v.clone()))
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct PositionDto {
    line_number: usize,
    column: usize,
}

impl From<Position> for PositionDto {
    fn from(p: Position) -> Self {
        Self {
            line_number: p.line,
            column: p.column,
        }
    }
}

impl From<PositionDto> for Position {
    fn from(p: PositionDto) -> Self {
        Position::new(p.line_number, p.column)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct RangeDto {
    start_line_number: usize,
    start_column: usize,
    end_line_number: usize,
    end_column: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecorationDto {
    /// Required by `deltaDecorations`, absent from the options of `changeDecorationOptions`.
    range: Option<RangeDto>,
    stickiness: Option<u32>,
    class_name: Option<String>,
    glyph_margin_class_name: Option<String>,
    font_size: Option<String>,
    overview_ruler: Option<OverviewDto>,
    line_height: Option<f64>,
    line_number_class_name: Option<String>,
    minimap: Option<MinimapDto>,
    glyph_margin: Option<GlyphDto>,
    after: Option<InjectedDto>,
    before: Option<InjectedDto>,
    inline_class_name: Option<String>,
    before_content_class_name: Option<String>,
    after_content_class_name: Option<String>,
    margin_class_name: Option<String>,
    lines_decorations_class_name: Option<String>,
    first_line_decoration_class_name: Option<String>,
    block_class_name: Option<String>,
    is_whole_line: Option<bool>,
    show_if_collapsed: Option<bool>,
    inline_class_name_affects_letter_spacing: Option<bool>,
    z_index: Option<i64>,
    collapse_on_replace_edit: Option<bool>,
    description: Option<String>,
    block_does_not_collapse: Option<bool>,
    block_is_after_end: Option<bool>,
    block_padding: Option<i64>,
    should_fill_line_on_line_break: Option<bool>,
    hover_message: Option<String>,
    glyph_margin_hover_message: Option<String>,
    line_number_hover_message: Option<String>,
    hide_in_comment_tokens: Option<bool>,
    hide_in_string_tokens: Option<bool>,
    text_direction: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverviewDto {
    color: Option<String>,
    dark_color: Option<String>,
    position: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MinimapDto {
    color: Option<String>,
    dark_color: Option<String>,
    position: Option<i64>,
    section_header_style: Option<String>,
    section_header_text: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlyphDto {
    position: Option<i64>,
    persist_lane: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InjectedDto {
    content: Option<String>,
    inline_class_name: Option<String>,
    inline_class_name_affects_letter_spacing: Option<bool>,
    width_in_em: Option<f64>,
    cursor_stops: Option<i64>,
}

fn overview_from(d: &OverviewDto) -> OverviewRulerOptions {
    OverviewRulerOptions {
        color: d.color.clone().unwrap_or_default(),
        dark_color: d.dark_color.clone().unwrap_or_default(),
        // Monaco's default lane when the position is not a number.
        position: d.position.unwrap_or(2),
    }
}

fn minimap_from(d: &MinimapDto) -> MinimapOptions {
    MinimapOptions {
        color: d.color.clone().unwrap_or_default(),
        dark_color: d.dark_color.clone().unwrap_or_default(),
        position: d.position,
        section_header_style: d.section_header_style.clone(),
        section_header_text: d.section_header_text.clone(),
    }
}

fn injected_from(d: &InjectedDto) -> InjectedTextOptions {
    InjectedTextOptions {
        content: d.content.clone().unwrap_or_default(),
        inline_class_name: d.inline_class_name.clone(),
        inline_class_name_affects_letter_spacing: d
            .inline_class_name_affects_letter_spacing
            .unwrap_or(false),
        width_in_em: d.width_in_em,
        cursor_stops: d.cursor_stops,
    }
}

/// The options as `getDecorationOptions` reports them: the same keys on both sides of the oracle.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OptionsSummaryDto {
    class_name: Option<String>,
    inline_class_name: Option<String>,
    before_content_class_name: Option<String>,
    after_content_class_name: Option<String>,
    glyph_margin_class_name: Option<String>,
    lines_decorations_class_name: Option<String>,
    line_number_class_name: Option<String>,
    margin_class_name: Option<String>,
    first_line_decoration_class_name: Option<String>,
    block_class_name: Option<String>,
    is_whole_line: bool,
    show_if_collapsed: bool,
    z_index: i64,
    collapse_on_replace_edit: bool,
    stickiness: u32,
    line_height: Option<f64>,
    inline_class_name_affects_letter_spacing: bool,
    overview_ruler: Option<OverviewSummary>,
    minimap: Option<MinimapSummary>,
    glyph_margin: Option<GlyphSummary>,
    after: Option<InjectedSummary>,
    before: Option<InjectedSummary>,
    affects_font: bool,
    font_size: Option<String>,
    description: Option<String>,
    block_does_not_collapse: Option<bool>,
    block_is_after_end: Option<bool>,
    block_padding: Option<i64>,
    should_fill_line_on_line_break: Option<bool>,
    hover_message: Option<String>,
    glyph_margin_hover_message: Option<String>,
    line_number_hover_message: Option<String>,
    hide_in_comment_tokens: bool,
    hide_in_string_tokens: bool,
    text_direction: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OverviewSummary {
    color: String,
    dark_color: String,
    position: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MinimapSummary {
    color: String,
    dark_color: String,
    position: Option<i64>,
    section_header_style: Option<String>,
    section_header_text: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GlyphSummary {
    position: i64,
    persist_lane: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InjectedSummary {
    content: String,
    inline_class_name: Option<String>,
    inline_class_name_affects_letter_spacing: bool,
    width_in_em: Option<f64>,
    cursor_stops: Option<i64>,
}

fn injected_summary(t: &InjectedTextOptions) -> InjectedSummary {
    InjectedSummary {
        content: t.content.clone(),
        inline_class_name: t.inline_class_name.clone(),
        inline_class_name_affects_letter_spacing: t.inline_class_name_affects_letter_spacing,
        width_in_em: t.width_in_em,
        cursor_stops: t.cursor_stops,
    }
}

fn stickiness_value(s: Stickiness) -> u32 {
    match s {
        Stickiness::AlwaysGrowsWhenTypingAtEdges => 0,
        Stickiness::NeverGrowsWhenTypingAtEdges => 1,
        Stickiness::GrowsOnlyWhenTypingBefore => 2,
        Stickiness::GrowsOnlyWhenTypingAfter => 3,
    }
}

fn summary_of(o: &DecorationOptions) -> OptionsSummaryDto {
    OptionsSummaryDto {
        class_name: o.class_name.clone(),
        inline_class_name: o.inline_class_name.clone(),
        before_content_class_name: o.before_content_class_name.clone(),
        after_content_class_name: o.after_content_class_name.clone(),
        glyph_margin_class_name: o.glyph_margin_class_name.clone(),
        lines_decorations_class_name: o.lines_decorations_class_name.clone(),
        line_number_class_name: o.line_number_class_name.clone(),
        margin_class_name: o.margin_class_name.clone(),
        first_line_decoration_class_name: o.first_line_decoration_class_name.clone(),
        block_class_name: o.block_class_name.clone(),
        is_whole_line: o.is_whole_line,
        show_if_collapsed: o.show_if_collapsed,
        z_index: o.z_index,
        collapse_on_replace_edit: o.collapse_on_replace_edit,
        stickiness: stickiness_value(o.stickiness),
        line_height: o.line_height,
        inline_class_name_affects_letter_spacing: o.inline_class_name_affects_letter_spacing,
        overview_ruler: o.overview_ruler.as_ref().map(|r| OverviewSummary {
            color: r.color.clone(),
            dark_color: r.dark_color.clone(),
            position: r.position,
        }),
        minimap: o.minimap.as_ref().map(|m| MinimapSummary {
            color: m.color.clone(),
            dark_color: m.dark_color.clone(),
            position: m.position,
            section_header_style: m.section_header_style.clone(),
            section_header_text: m.section_header_text.clone(),
        }),
        glyph_margin: o.glyph_margin.as_ref().map(|g| GlyphSummary {
            position: g.position,
            persist_lane: g.persist_lane,
        }),
        after: o.after_text.as_ref().map(injected_summary),
        before: o.before_text.as_ref().map(injected_summary),
        affects_font: o.affects_font(),
        font_size: o.font_size.clone(),
        description: o.description.clone(),
        block_does_not_collapse: o.block_does_not_collapse,
        block_is_after_end: o.block_is_after_end,
        block_padding: o.block_padding,
        should_fill_line_on_line_break: o.should_fill_line_on_line_break,
        hover_message: o.hover_message.clone(),
        glyph_margin_hover_message: o.glyph_margin_hover_message.clone(),
        line_number_hover_message: o.line_number_hover_message.clone(),
        hide_in_comment_tokens: o.hide_in_comment_tokens,
        hide_in_string_tokens: o.hide_in_string_tokens,
        text_direction: o.text_direction.clone(),
    }
}

fn options_from_dto(d: &DecorationDto) -> DecorationOptions {
    DecorationOptions {
        inline_class_name: d.inline_class_name.clone(),
        before_content_class_name: d.before_content_class_name.clone(),
        after_content_class_name: d.after_content_class_name.clone(),
        margin_class_name: d.margin_class_name.clone(),
        lines_decorations_class_name: d.lines_decorations_class_name.clone(),
        first_line_decoration_class_name: d.first_line_decoration_class_name.clone(),
        block_class_name: d.block_class_name.clone(),
        is_whole_line: d.is_whole_line.unwrap_or(false),
        show_if_collapsed: d.show_if_collapsed.unwrap_or(false),
        inline_class_name_affects_letter_spacing: d
            .inline_class_name_affects_letter_spacing
            .unwrap_or(false),
        z_index: d.z_index.unwrap_or(0),
        collapse_on_replace_edit: d.collapse_on_replace_edit.unwrap_or(false),
        description: d.description.clone(),
        block_does_not_collapse: d.block_does_not_collapse,
        block_is_after_end: d.block_is_after_end,
        block_padding: d.block_padding,
        should_fill_line_on_line_break: d.should_fill_line_on_line_break,
        hover_message: d.hover_message.clone(),
        glyph_margin_hover_message: d.glyph_margin_hover_message.clone(),
        line_number_hover_message: d.line_number_hover_message.clone(),
        hide_in_comment_tokens: d.hide_in_comment_tokens.unwrap_or(false),
        hide_in_string_tokens: d.hide_in_string_tokens.unwrap_or(false),
        text_direction: d.text_direction.clone(),
        font_size: d.font_size.clone(),
        stickiness: stickiness_from(d.stickiness),
        class_name: d.class_name.clone(),
        glyph_margin_class_name: d.glyph_margin_class_name.clone(),
        line_number_class_name: d.line_number_class_name.clone(),
        overview_ruler: d.overview_ruler.as_ref().map(overview_from),
        minimap: d.minimap.as_ref().map(minimap_from),
        glyph_margin: d.glyph_margin.as_ref().map(|g| GlyphMarginOptions {
            position: g.position.unwrap_or(2),
            persist_lane: g.persist_lane,
        }),
        after_text: d.after.as_ref().map(injected_from),
        before_text: d.before.as_ref().map(injected_from),
        line_height: d.line_height,
        ..Default::default()
    }
}

/// A model event as the harness reads it. Decoration ids are the model's own numbers.
#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum ModelEventDto {
    Decorations {
        affects_minimap: bool,
        affects_overview_ruler: bool,
        affects_glyph_margin: bool,
        affects_line_number: bool,
    },
    LineHeight {
        changes: Vec<LineHeightDto>,
    },
    Font {
        changes: Vec<FontDto>,
    },
    InjectedText {
        lines: Vec<usize>,
    },
    Options {
        tab_size: bool,
        indent_size: bool,
        insert_spaces: bool,
        trim_auto_whitespace: bool,
    },
    Attached {
        attached: bool,
    },
    WillDispose,
    Failed {
        message: String,
    },
    /// Only for a model that logs its content events, which the methods of an editor return themselves.
    Content,
}

/// Monaco's `TextModelResolvedOptions` as `getOptions` reports it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelOptionsDto {
    tab_size: i64,
    indent_size: i64,
    insert_spaces: bool,
    #[serde(rename = "defaultEOL")]
    default_eol: i64,
    trim_auto_whitespace: bool,
    bracket_pair_colorization_options: BracketPairDto,
}

impl From<ModelOptions> for ModelOptionsDto {
    fn from(o: ModelOptions) -> Self {
        Self {
            tab_size: o.tab_size,
            indent_size: o.indent_size,
            insert_spaces: o.insert_spaces,
            default_eol: o.default_eol,
            trim_auto_whitespace: o.trim_auto_whitespace,
            bracket_pair_colorization_options: o.bracket_pair_colorization.into(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BracketPairDto {
    enabled: bool,
    independent_color_pool_per_bracket_type: bool,
}

impl From<rustaco_core::model_options::BracketPairColorizationOptions> for BracketPairDto {
    fn from(b: rustaco_core::model_options::BracketPairColorizationOptions) -> Self {
        Self {
            enabled: b.enabled,
            independent_color_pool_per_bracket_type: b.independent_color_pool_per_bracket_type,
        }
    }
}

impl From<BracketPairDto> for rustaco_core::model_options::BracketPairColorizationOptions {
    fn from(b: BracketPairDto) -> Self {
        Self {
            enabled: b.enabled,
            independent_color_pool_per_bracket_type: b.independent_color_pool_per_bracket_type,
        }
    }
}

/// `indentSize` as JavaScript gives it: a number, or the string `'tabSize'`.
#[derive(Deserialize)]
#[serde(untagged)]
enum IndentSizeInput {
    Size(i64),
    Text(String),
}

/// Monaco's `updateOptions` argument.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateOptionsInput {
    tab_size: Option<i64>,
    indent_size: Option<IndentSizeInput>,
    insert_spaces: Option<bool>,
    trim_auto_whitespace: Option<bool>,
    bracket_colorization_options: Option<BracketPairDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LineHeightDto {
    owner_id: u32,
    decoration_id: u64,
    line_number: usize,
    line_height: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FontDto {
    owner_id: u32,
    line_number: usize,
}

impl From<ModelEvent> for ModelEventDto {
    fn from(e: ModelEvent) -> Self {
        match e {
            ModelEvent::DecorationsChanged {
                affects_minimap,
                affects_overview_ruler,
                affects_glyph_margin,
                affects_line_number,
            } => ModelEventDto::Decorations {
                affects_minimap,
                affects_overview_ruler,
                affects_glyph_margin,
                affects_line_number,
            },
            ModelEvent::LineHeightChanged(changes) => ModelEventDto::LineHeight {
                changes: changes
                    .into_iter()
                    .map(|c| LineHeightDto {
                        owner_id: c.owner_id,
                        decoration_id: c.decoration_id,
                        line_number: c.line_number,
                        line_height: c.line_height,
                    })
                    .collect(),
            },
            ModelEvent::FontChanged(changes) => ModelEventDto::Font {
                changes: changes
                    .into_iter()
                    .map(|c| FontDto {
                        owner_id: c.owner_id,
                        line_number: c.line_number,
                    })
                    .collect(),
            },
            ModelEvent::InjectedTextChanged(lines) => ModelEventDto::InjectedText { lines },
            ModelEvent::AttachedChanged(attached) => ModelEventDto::Attached { attached },
            ModelEvent::WillDispose => ModelEventDto::WillDispose,
            ModelEvent::Failed(message) => ModelEventDto::Failed { message },
            ModelEvent::ContentChanged(_) => ModelEventDto::Content,
            ModelEvent::OptionsChanged(c) => ModelEventDto::Options {
                tab_size: c.tab_size,
                indent_size: c.indent_size,
                insert_spaces: c.insert_spaces,
                trim_auto_whitespace: c.trim_auto_whitespace,
            },
        }
    }
}

/// Monaco's `TrackedRangeStickiness` values: 0 always grows, 1 never grows, 2 grows only before, 3 grows only
/// after. A missing value is `0`, as Monaco's `_normalizeOptions` gives it.
pub(crate) fn stickiness_from(value: Option<u32>) -> Stickiness {
    match value.unwrap_or(0) {
        1 => Stickiness::NeverGrowsWhenTypingAtEdges,
        2 => Stickiness::GrowsOnlyWhenTypingBefore,
        3 => Stickiness::GrowsOnlyWhenTypingAfter,
        _ => Stickiness::AlwaysGrowsWhenTypingAtEdges,
    }
}

impl From<Range> for RangeDto {
    fn from(r: Range) -> Self {
        Self {
            start_line_number: r.start.line,
            start_column: r.start.column,
            end_line_number: r.end.line,
            end_column: r.end.column,
        }
    }
}

/// Caller ranges keep their endpoint roles (see `Range::raw`): Monaco validates before ordering.
impl From<RangeDto> for Range {
    fn from(r: RangeDto) -> Self {
        Range::raw(
            Position::new(r.start_line_number, r.start_column),
            Position::new(r.end_line_number, r.end_column),
        )
    }
}

/// Monaco's `ISelection` as passed in from JavaScript.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
struct SelectionIn {
    selection_start_line_number: usize,
    selection_start_column: usize,
    position_line_number: usize,
    position_column: usize,
}

impl From<SelectionIn> for Selection {
    fn from(s: SelectionIn) -> Self {
        Selection {
            anchor: Position::new(s.selection_start_line_number, s.selection_start_column),
            active: Position::new(s.position_line_number, s.position_column),
        }
    }
}

/// Monaco's `ISelection` as returned to JavaScript.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectionOut {
    selection_start_line_number: usize,
    selection_start_column: usize,
    position_line_number: usize,
    position_column: usize,
    start_line_number: usize,
    start_column: usize,
    end_line_number: usize,
    end_column: usize,
    /// Monaco's `SelectionDirection`: 0 = LTR, 1 = RTL.
    direction: u8,
}

impl From<Selection> for SelectionOut {
    fn from(s: Selection) -> Self {
        let r = s.range();
        Self {
            selection_start_line_number: s.anchor.line,
            selection_start_column: s.anchor.column,
            position_line_number: s.active.line,
            position_column: s.active.column,
            start_line_number: r.start.line,
            start_column: r.start.column,
            end_line_number: r.end.line,
            end_column: r.end.column,
            direction: if s.active < s.anchor { 1 } else { 0 },
        }
    }
}

fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    serde_wasm_bindgen::to_value(value).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Like `to_js`, but an absent value (an `Option` that is `None`) is `null`, as Monaco's search results have it.
fn to_js_nulls<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let ser = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
    value
        .serialize(&ser)
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

fn from_js<T: serde::de::DeserializeOwned>(value: JsValue) -> Result<T, JsValue> {
    serde_wasm_bindgen::from_value(value).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// The locale-dependent functions of the JavaScript engine.
struct HostLocale {
    compare: js_sys::Function,
}

impl HostLocale {
    fn new() -> Self {
        Self {
            compare: js_sys::Intl::Collator::new(&Array::new(), &Object::new()).compare(),
        }
    }
}

impl Locale for HostLocale {
    fn compare(&self, a: &[u16], b: &[u16]) -> Ordering {
        self.compare
            .call2(&JsValue::UNDEFINED, &to_js_string(a), &to_js_string(b))
            .ok()
            .and_then(|v| v.as_f64())
            .and_then(|v| v.partial_cmp(&0.0))
            .unwrap_or(Ordering::Equal)
    }

    fn upper(&self, text: &[u16]) -> Vec<u16> {
        js_units(&to_js_string(text).to_locale_upper_case(None))
    }

    fn lower(&self, text: &[u16]) -> Vec<u16> {
        js_units(&to_js_string(text).to_locale_lower_case(None))
    }
}

/// `WordSegmenterLocales.validate`, and the segmenter of `WordCharacterClassifier` for the locales that are left.
fn word_segmenter(value: &JsValue) -> Result<Option<WordSegmenter>, JsValue> {
    let given = if value.is_string() {
        Array::of1(value)
    } else if Array::is_array(value) {
        Array::from(value)
    } else {
        return Ok(None);
    };
    let get = |object: &JsValue, name: &str| Reflect::get(object, &JsValue::from_str(name));
    let class = get(&get(&js_sys::global(), "Intl")?, "Segmenter")?;
    let Some(class) = class.dyn_ref::<js_sys::Function>() else {
        return Ok(None);
    };
    let supported: js_sys::Function = get(class, "supportedLocalesOf")?.dyn_into()?;
    let valid = |locale: &JsValue| {
        let found = supported.call1(class, locale);
        locale.is_string() && found.is_ok_and(|found| Array::from(&found).length() > 0)
    };
    let locales: Array = given.iter().filter(valid).collect();
    if locales.length() == 0 {
        return Ok(None);
    }
    let options = Object::new();
    set_prop(&options, "granularity", &JsValue::from_str("word"))?;
    let segmenter = Reflect::construct(class, &Array::of2(&locales, &options))?;
    let segment: js_sys::Function = get(&segmenter, "segment")?.dyn_into()?;
    Ok(Some(WordSegmenter::new(move |line| {
        let words = || {
            let mut words = Vec::new();
            let segments = segment.call1(&segmenter, &to_js_string(line))?;
            for item in js_sys::try_iter(&segments)?.into_iter().flatten() {
                let item = item?;
                if get(&item, "isWordLike")?.is_truthy() {
                    let start = get(&item, "index")?.as_f64().unwrap_or(0.0) as usize;
                    let text: JsString = get(&item, "segment")?.dyn_into()?;
                    words.push((start, start + text.length() as usize));
                }
            }
            Ok::<_, JsValue>(words)
        };
        words().unwrap_or_default()
    })))
}

fn edit_error(e: EditError) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn set_prop(obj: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(obj, &JsValue::from_str(key), value).map(|_| ())
}

/// Monaco's `IModelContentChange`, built as a plain object so that `text` keeps its code units.
fn change_to_js(c: ContentChange) -> Result<JsValue, JsValue> {
    let obj = Object::new();
    set_prop(&obj, "range", &to_js(&RangeDto::from(c.range))?)?;
    set_prop(
        &obj,
        "rangeOffset",
        &JsValue::from_f64(c.range_offset as f64),
    )?;
    set_prop(
        &obj,
        "rangeLength",
        &JsValue::from_f64(c.range_length as f64),
    )?;
    set_prop(&obj, "text", &to_js_string(&c.text).into())?;
    set_prop(&obj, "forceMoveMarkers", &JsValue::FALSE)?;
    Ok(obj.into())
}

fn changes_to_js(changes: Vec<ContentChange>) -> Result<JsValue, JsValue> {
    let out = Array::new();
    for c in changes {
        out.push(&change_to_js(c)?);
    }
    Ok(out.into())
}

/// Monaco's `IMarkerData`, as passed to `setModelMarkers`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarkerDto {
    code: Option<String>,
    severity: i64,
    message: Option<String>,
    source: Option<String>,
    start_line_number: Option<i64>,
    start_column: Option<i64>,
    end_line_number: Option<i64>,
    end_column: Option<i64>,
}

impl From<MarkerDto> for MarkerInput {
    fn from(d: MarkerDto) -> Self {
        MarkerInput {
            code: d.code,
            severity: d.severity,
            message: d.message,
            source: d.source,
            start_line_number: d.start_line_number,
            start_column: d.start_column,
            end_line_number: d.end_line_number,
            end_column: d.end_column,
        }
    }
}

/// Monaco's `getModelMarkers` filter.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MarkerFilterDto {
    owner: Option<String>,
    resource: Option<String>,
    severities: Option<i64>,
    take: Option<i64>,
}

/// A marker as `getModelMarkers` returns it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MarkerOutDto {
    owner: String,
    resource: String,
    code: Option<String>,
    severity: i64,
    message: String,
    source: Option<String>,
    start_line_number: i64,
    start_column: i64,
    end_line_number: i64,
    end_column: i64,
}

fn is_nullish(v: &JsValue) -> bool {
    v.is_undefined() || v.is_null()
}

/// Maps a Monaco command id (as passed to `editor.trigger`) to a cursor command.
fn parse_command(id: &str) -> Result<Command, JsValue> {
    Ok(match id {
        "cursorLeft" => Command::Left,
        "cursorRight" => Command::Right,
        "cursorUp" => Command::Up,
        "cursorDown" => Command::Down,
        "cursorHome" => Command::Home,
        "cursorLineStart" => Command::LineStart,
        "cursorEnd" => Command::End,
        "cursorLineEnd" => Command::LineEnd,
        "cursorTop" => Command::Top,
        "cursorBottom" => Command::Bottom,
        "cursorPageUp" => Command::PageUp,
        "cursorPageDown" => Command::PageDown,
        "editor.action.selectAll" => Command::SelectAll,
        "cancelSelection" => Command::CancelSelection,
        "removeSecondaryCursors" => Command::RemoveSecondaryCursors,
        "editor.action.insertCursorAbove" => Command::AddCursorAbove,
        "editor.action.insertCursorBelow" => Command::AddCursorBelow,
        "cursorWordStartLeft" => Command::WordLeft(WordNavigation::WordStart),
        "cursorWordEndLeft" => Command::WordLeft(WordNavigation::WordEnd),
        "cursorWordLeft" => Command::WordLeft(WordNavigation::WordStartFast),
        "cursorWordAccessibilityLeft" => Command::WordLeft(WordNavigation::WordAccessibility),
        "cursorWordStartRight" => Command::WordRight(WordNavigation::WordStart),
        "cursorWordEndRight" | "cursorWordRight" => Command::WordRight(WordNavigation::WordEnd),
        "cursorWordAccessibilityRight" => Command::WordRight(WordNavigation::WordAccessibility),
        "cursorWordPartLeft" => Command::WordPartLeft,
        "cursorWordPartRight" => Command::WordPartRight,
        other => {
            return Err(JsValue::from_str(&format!(
                "unknown cursor command: {other}"
            )))
        }
    })
}

/// A text editor model with cursors and undo history.
#[wasm_bindgen(js_name = RustacoEditor)]
pub struct RustacoEditor {
    /// Without `shared`, the editor has a model of its own.
    inner: RefCell<Editor>,
    /// The model that `setModel` gave to the editor, which other editors may show too.
    shared: Option<SharedModel>,
    markers: MarkerService,
}

/// The editor for the time of one call, with the shared model in it.
struct Lent<'a> {
    editor: RefMut<'a, Editor>,
    model: Option<RefMut<'a, TextModel>>,
}

impl Deref for Lent<'_> {
    type Target = Editor;

    fn deref(&self) -> &Editor {
        &self.editor
    }
}

impl DerefMut for Lent<'_> {
    fn deref_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        if let Some(model) = &mut self.model {
            self.editor.track_cursor_selections();
            self.editor.swap_model(model);
        }
    }
}

impl RustacoEditor {
    fn ed(&self) -> Lent<'_> {
        let mut editor = self.inner.borrow_mut();
        let mut model = self.shared.as_ref().map(|m| m.borrow_mut());
        if let Some(model) = &mut model {
            editor.swap_model(model);
        }
        Lent { editor, model }
    }
}

/// `ModelService._readModelOptions`: reads and validates the settings of models. What is missing has its default.
/// `defaultEOL` is not a setting: the host sets it to 2 on Windows.
fn model_settings(settings: &JsValue) -> Result<ModelSettings, JsValue> {
    let defaults = ModelSettings::default();
    if !settings.is_object() {
        return Ok(defaults);
    }
    let get = |name: &str| Reflect::get(settings, &JsValue::from_str(name));
    let boolean = |name: &str, default: bool| {
        let value = get(name)?;
        Ok::<_, JsValue>(match value.as_string().as_deref() {
            _ if value.is_undefined() => default,
            Some("false") => false,
            _ => value.is_truthy(),
        })
    };
    // `clampedInt(value, default, 1, 100)`.
    let size = |name: &str| {
        let value = get(name)?;
        let number = match value.as_string() {
            Some(text) => js_sys::parse_int(&text, 10),
            None => value.as_f64().unwrap_or(f64::NAN),
        };
        Ok::<_, JsValue>((!number.is_nan()).then(|| number.clamp(1.0, 100.0) as i64))
    };
    let colors = get("bracketPairColorization")?;
    let color = |name: &str| Ok::<_, JsValue>(Reflect::get(&colors, &name.into())?.is_truthy());
    Ok(ModelSettings {
        tab_size: size("tabSize")?.unwrap_or(defaults.tab_size),
        indent_size: size("indentSize")?.map_or(
            rustaco_core::model_options::IndentSize::TabSize,
            rustaco_core::model_options::IndentSize::Size,
        ),
        insert_spaces: boolean("insertSpaces", defaults.insert_spaces)?,
        detect_indentation: boolean("detectIndentation", defaults.detect_indentation)?,
        trim_auto_whitespace: boolean("trimAutoWhitespace", defaults.trim_auto_whitespace)?,
        bracket_pair_colorization: if colors.is_object() {
            rustaco_core::model_options::BracketPairColorizationOptions {
                enabled: color("enabled")?,
                independent_color_pool_per_bracket_type: color(
                    "independentColorPoolPerBracketType",
                )?,
            }
        } else {
            defaults.bracket_pair_colorization
        },
        default_eol: if get("defaultEOL")?.as_f64() == Some(2.0) {
            2
        } else {
            1
        },
    })
}

#[wasm_bindgen(js_class = RustacoEditor)]
impl RustacoEditor {
    /// `settings` are the options of the editor, of which the settings for models are read. It may be left out.
    #[wasm_bindgen(constructor)]
    pub fn new(text: JsString, settings: JsValue) -> Result<RustacoEditor, JsValue> {
        Ok(RustacoEditor {
            inner: RefCell::new(Editor::with_settings(
                &js_units(&text),
                model_settings(&settings)?,
            )),
            shared: None,
            markers: MarkerService::new(),
        })
    }

    /// Sets the id that owns the decorations of the editor in a model that it shares.
    #[wasm_bindgen(js_name = setOwnerId)]
    pub fn set_owner_id(&self, id: u32) {
        self.ed().set_owner_id(id);
    }

    /// Shows a shared model in place of the one before, with new cursors.
    #[wasm_bindgen(js_name = setSharedModel)]
    pub fn set_shared_model(&mut self, model: &RustacoModel, uri: &str) {
        self.leave_shared_model();
        self.shared = Some(model.model.clone());
        let mut editor = self.ed();
        editor.attach_model(uri);
        editor.sync_model_options();
        // The JavaScript side has its own event.
        editor.take_model_changes();
    }

    /// Leaves the shared model. The editor shows nothing then.
    #[wasm_bindgen(js_name = leaveSharedModel)]
    pub fn leave_shared_model(&mut self) {
        if self.shared.is_some() {
            let mut editor = self.ed();
            editor.detach_model();
            editor.take_model_changes();
            drop(editor);
            self.shared = None;
        }
    }

    /// The text of the shared model has changed, by other means than this editor. `focused` says whether the editor has
    /// the focus.
    #[wasm_bindgen(js_name = modelContentChanged)]
    pub fn model_content_changed(&self, event: &RustacoContentEvent, focused: bool) {
        self.ed().model_content_changed(&event.event, focused);
    }

    /// The options of the shared model have changed.
    #[wasm_bindgen(js_name = modelOptionsChanged)]
    pub fn model_options_changed(&self) {
        self.ed().sync_model_options();
    }

    /// The language of the shared model has changed.
    #[wasm_bindgen(js_name = modelLanguageChanged)]
    pub fn model_language_changed(&self) {
        self.ed().model_language_changed();
    }

    /// The cursors as Monaco compares them (`SingleCursorState.equals`), nine numbers for each: the anchor range, its
    /// kind and its leftover columns, and the position and its leftover columns.
    #[wasm_bindgen(js_name = cursorStates)]
    pub fn cursor_states(&self) -> Vec<f64> {
        // Not with the model: that would take the ranges of the cursors anew, also before the editor has heard of a
        // change that they have to follow.
        let editor = self.inner.borrow();
        let states = editor.cursor_states().iter();
        states
            .flat_map(|s| {
                [
                    s.selection_start.start.line as f64,
                    s.selection_start.start.column as f64,
                    s.selection_start.end.line as f64,
                    s.selection_start.end.column as f64,
                    s.selection_start_kind as u8 as f64,
                    s.selection_start_leftover as f64,
                    s.position.line as f64,
                    s.position.column as f64,
                    s.leftover as f64,
                ]
            })
            .collect()
    }

    /// Sets the cursors, four numbers for each: the anchor and the position.
    #[wasm_bindgen(js_name = setCursors)]
    pub fn set_cursors(&self, selections: Vec<u32>) {
        self.ed().set_selections(&selections_from(&selections));
    }

    /// The options of the editor have changed. `settings` are all options, and `changed` the names of those with a new
    /// value.
    #[wasm_bindgen(js_name = configureModel)]
    pub fn configure_model(
        &mut self,
        settings: JsValue,
        changed: Vec<String>,
    ) -> Result<(), JsValue> {
        self.ed()
            .configure_model(model_settings(&settings)?, &changed);
        Ok(())
    }

    #[wasm_bindgen(js_name = getValue)]
    pub fn get_value(&self) -> JsString {
        to_js_string(&self.ed().value_units())
    }

    /// Replaces the document. Returns the change list for event dispatch.
    #[wasm_bindgen(js_name = setValue)]
    pub fn set_value(&mut self, text: JsString) -> Result<JsValue, JsValue> {
        let change = self.ed().set_value_units(&js_units(&text));
        changes_to_js(vec![change])
    }

    #[wasm_bindgen(js_name = getEOL)]
    pub fn get_eol(&self) -> String {
        self.ed().model().eol().as_str().to_owned()
    }

    #[wasm_bindgen(js_name = getVersionId)]
    pub fn get_version_id(&self) -> f64 {
        self.ed().model().version_id() as f64
    }

    #[wasm_bindgen(js_name = getLineCount)]
    pub fn get_line_count(&self) -> usize {
        self.ed().model().line_count()
    }

    /// Returns `undefined` for an out-of-range line.
    #[wasm_bindgen(js_name = getLineContent)]
    pub fn get_line_content(&self, line_number: usize) -> Option<JsString> {
        self.ed()
            .model()
            .line_content_units(line_number)
            .map(|u| to_js_string(&u))
    }

    #[wasm_bindgen(js_name = getLineMaxColumn)]
    pub fn get_line_max_column(&self, line_number: usize) -> Option<usize> {
        self.ed().model().line_max_column(line_number)
    }

    #[wasm_bindgen(js_name = getValueInRange)]
    pub fn get_value_in_range(&self, range: JsValue) -> Result<JsString, JsValue> {
        let r: RangeDto = from_js(range)?;
        Ok(to_js_string(
            &self.ed().model().value_in_range_units(r.into()),
        ))
    }

    #[wasm_bindgen(js_name = getOffsetAt)]
    pub fn get_offset_at(&self, position: JsValue) -> Result<usize, JsValue> {
        let p: PositionDto = from_js(position)?;
        Ok(self.ed().model().offset_at(p.into()))
    }

    #[wasm_bindgen(js_name = getPositionAt)]
    pub fn get_position_at(&self, offset: usize) -> Result<JsValue, JsValue> {
        to_js(&PositionDto::from(self.ed().model().position_at(offset)))
    }

    #[wasm_bindgen(js_name = validatePosition)]
    pub fn validate_position(&self, position: JsValue) -> Result<JsValue, JsValue> {
        let p: PositionDto = from_js(position)?;
        to_js(&PositionDto::from(
            self.ed().model().validate_position(p.into()),
        ))
    }

    #[wasm_bindgen(js_name = validateRange)]
    pub fn validate_range(&self, range: JsValue) -> Result<JsValue, JsValue> {
        let r: RangeDto = from_js(range)?;
        to_js(&RangeDto::from(self.ed().model().validate_range(r.into())))
    }

    #[wasm_bindgen(js_name = getSelections)]
    pub fn get_selections(&self) -> Result<JsValue, JsValue> {
        // Without the model, for the same reason as `cursor_states`.
        let out: Vec<SelectionOut> = self
            .inner
            .borrow()
            .selections()
            .iter()
            .copied()
            .map(SelectionOut::from)
            .collect();
        to_js(&out)
    }

    #[wasm_bindgen(js_name = setSelections)]
    pub fn set_selections(&mut self, selections: JsValue) -> Result<(), JsValue> {
        let input: Vec<SelectionIn> = from_js(selections)?;
        let sels: Vec<Selection> = input.into_iter().map(Selection::from).collect();
        self.ed().set_selections(&sels);
        Ok(())
    }

    /// Monaco's `type` for a non-keyboard source: one `ReplaceCommand` for the whole text.
    #[wasm_bindgen(js_name = typeText)]
    pub fn type_text(&mut self, text: JsString) -> Result<JsValue, JsValue> {
        let changes = self.ed().type_units(&js_units(&text)).map_err(edit_error)?;
        changes_to_js(changes)
    }

    /// Monaco's `paste`. `multicursorText` is an array of strings, one per cursor, or null.
    #[wasm_bindgen(js_name = paste)]
    pub fn paste(
        &mut self,
        text: JsString,
        paste_on_new_line: bool,
        multicursor_text: JsValue,
        is_block: bool,
    ) -> Result<JsValue, JsValue> {
        let texts: Vec<Vec<u16>> = if multicursor_text.is_null() || multicursor_text.is_undefined()
        {
            Vec::new()
        } else {
            Array::from(&multicursor_text)
                .iter()
                .map(|v| js_units(&JsString::from(v)))
                .collect()
        };
        let changes = self
            .ed()
            .paste(&js_units(&text), paste_on_new_line, &texts, is_block)
            .map_err(edit_error)?;
        changes_to_js(changes)
    }

    /// Monaco's `cut`, which returns the content changes.
    #[wasm_bindgen(js_name = cut)]
    pub fn cut(&mut self) -> Result<JsValue, JsValue> {
        changes_to_js(self.ed().cut().map_err(edit_error)?)
    }

    /// The text for the clipboard, with the metadata that Monaco keeps next to it: `{ text, multicursorText,
    /// isFromEmptySelection, isBlock }`.
    #[wasm_bindgen(js_name = getCopyData)]
    pub fn copy_data(&self, force_crlf: bool) -> Result<Object, JsValue> {
        let data = self.ed().copy_data(force_crlf);
        let texts = data.multicursor_text.map_or(JsValue::NULL, |texts| {
            let texts = texts.iter().map(|t| JsValue::from(to_js_string(t)));
            texts.collect::<Array>().into()
        });
        let object = Object::new();
        set_prop(&object, "text", &to_js_string(&data.text).into())?;
        set_prop(&object, "multicursorText", &texts)?;
        set_prop(
            &object,
            "isFromEmptySelection",
            &data.is_from_empty_selection.into(),
        )?;
        set_prop(&object, "isBlock", &data.is_block.into())?;
        Ok(object)
    }

    /// Monaco's Tab command, which returns the content changes.
    #[wasm_bindgen(js_name = tab)]
    pub fn tab(&mut self) -> Result<JsValue, JsValue> {
        changes_to_js(self.ed().tab().map_err(edit_error)?)
    }

    /// Monaco's Outdent command, which returns the content changes.
    #[wasm_bindgen(js_name = outdent)]
    pub fn outdent(&mut self) -> Result<JsValue, JsValue> {
        changes_to_js(self.ed().outdent().map_err(edit_error)?)
    }

    /// Monaco's `type` for the keyboard source: one code point at a time, with a line break as Enter.
    #[wasm_bindgen(js_name = typeKeyboard)]
    pub fn type_keyboard(&mut self, text: JsString) -> Result<JsValue, JsValue> {
        let changes = self
            .ed()
            .type_keyboard_units(&js_units(&text))
            .map_err(edit_error)?;
        changes_to_js(changes)
    }

    #[wasm_bindgen(js_name = deleteLeft)]
    pub fn delete_left(&mut self) -> Result<JsValue, JsValue> {
        let changes = self.ed().delete_left().map_err(edit_error)?;
        changes_to_js(changes)
    }

    #[wasm_bindgen(js_name = deleteRight)]
    pub fn delete_right(&mut self) -> Result<JsValue, JsValue> {
        let changes = self.ed().delete_right().map_err(edit_error)?;
        changes_to_js(changes)
    }

    /// Monaco's `EditorOption` layout inputs for the page size: the editor's height and line height.
    /// Monaco's `setEOL` with `EndOfLineSequence`: 0 is LF and 1 is CRLF. Other values are LF, as Monaco.
    /// Monaco's `setModelMarkers(model, owner, markers)` for this editor's model, whose resource is `resource`.
    #[wasm_bindgen(js_name = setModelMarkers)]
    pub fn set_model_markers(
        &mut self,
        owner: &str,
        resource: &str,
        markers: JsValue,
    ) -> Result<(), JsValue> {
        let markers: Vec<MarkerDto> = from_js(markers)?;
        let inputs: Vec<MarkerInput> = markers.into_iter().map(Into::into).collect();
        self.markers.change_one(owner, resource, &inputs, false);
        Ok(())
    }

    /// Monaco's `removeAllMarkers(owner)`.
    #[wasm_bindgen(js_name = removeAllMarkers)]
    pub fn remove_all_markers(&mut self, owner: &str) {
        self.markers.remove_all(owner);
    }

    /// Monaco's `onDidChangeMarkers`, as the changes since the last call: the changed resources, merged.
    #[wasm_bindgen(js_name = takeMarkerChanges)]
    pub fn take_marker_changes(&mut self) -> Result<JsValue, JsValue> {
        to_js(&self.markers.take_changes())
    }

    /// Monaco's `getModelMarkers(filter)`.
    #[wasm_bindgen(js_name = getModelMarkers)]
    pub fn get_model_markers(&self, filter: JsValue) -> Result<JsValue, JsValue> {
        let filter: MarkerFilterDto = if is_nullish(&filter) {
            MarkerFilterDto::default()
        } else {
            from_js(filter)?
        };
        let filter = rustaco_core::markers::MarkerFilter {
            owner: filter.owner,
            resource: filter.resource,
            severities: filter.severities,
            take: filter.take,
        };
        let out: Vec<MarkerOutDto> = self
            .markers
            .read(&filter)
            .into_iter()
            .map(|m| MarkerOutDto {
                owner: m.owner,
                resource: m.resource,
                code: m.code,
                severity: m.severity,
                message: m.message,
                source: m.source,
                start_line_number: m.start_line_number,
                start_column: m.start_column,
                end_line_number: m.end_line_number,
                end_column: m.end_column,
            })
            .collect();
        to_js(&out)
    }

    #[wasm_bindgen(js_name = setEOL)]
    pub fn set_eol(&mut self, sequence: u32) -> Result<JsValue, JsValue> {
        let eol = if sequence == 1 {
            rustaco_core::Eol::CrLf
        } else {
            rustaco_core::Eol::Lf
        };
        changes_to_js(self.ed().set_eol(eol).into_iter().collect())
    }

    /// Monaco's `deltaDecorations`. `added` is a list of `{ range, stickiness? }` where `stickiness` is
    /// `TrackedRangeStickiness` (0 to 3). Returns the id of each added decoration, in order.
    #[wasm_bindgen(js_name = deltaDecorations)]
    pub fn delta_decorations(
        &mut self,
        owner_id: u32,
        old_ids: Vec<f64>,
        added: JsValue,
    ) -> Result<Vec<f64>, JsValue> {
        let added: Vec<DecorationDto> = from_js(added)?;
        let new: Vec<NewDecoration> = added
            .into_iter()
            .map(|d| {
                let range = d
                    .range
                    .ok_or_else(|| JsValue::from_str("a decoration needs a range"))?;
                Ok(NewDecoration {
                    range: range.into(),
                    options: options_from_dto(&d),
                })
            })
            .collect::<Result<_, JsValue>>()?;
        let old: Vec<u64> = old_ids.iter().map(|&id| id as u64).collect();
        Ok(self
            .ed()
            .model_mut()
            .delta_decorations(owner_id, &old, &new)
            .into_iter()
            .map(|id| id as f64)
            .collect())
    }

    /// Monaco's `getDecorationsInRange`, as the ids of the decorations found, in the order Monaco returns them.
    #[wasm_bindgen(js_name = decorationsInRange)]
    pub fn decorations_in_range(
        &mut self,
        range: JsValue,
        owner_id: u32,
        filter_out_validation: bool,
        filter_font_decorations: bool,
        only_margin_decorations: bool,
    ) -> Result<Vec<f64>, JsValue> {
        let range: RangeDto = from_js(range)?;
        Ok(self
            .ed()
            .model_mut()
            .decorations_in_range(
                range.into(),
                owner_id,
                filter_out_validation,
                filter_font_decorations,
                only_margin_decorations,
            )
            .into_iter()
            .map(|(id, _)| id as f64)
            .collect())
    }

    /// Monaco's `getDecorationOptions(id)`, reported as the summary, or `null` for an unknown id.
    #[wasm_bindgen(js_name = getDecorationOptions)]
    pub fn get_decoration_options(&self, id: f64) -> Result<JsValue, JsValue> {
        match self.ed().model().decoration_options(id as u64) {
            Some(o) => to_js(&summary_of(o)),
            None => Ok(JsValue::NULL),
        }
    }

    /// The model events raised since the last call, in the order Monaco fires them.
    /// Monaco's `getOptions` on the model.
    #[wasm_bindgen(js_name = getModelOptions)]
    pub fn get_model_options(&self) -> Result<JsValue, JsValue> {
        let options = self.ed().model().options();
        to_js(&ModelOptionsDto::from(options))
    }

    /// Monaco's `updateOptions` on the model. Absent fields keep their values.
    #[wasm_bindgen(js_name = updateModelOptions)]
    pub fn update_model_options(&mut self, options: JsValue) -> Result<(), JsValue> {
        let input: UpdateOptionsInput = from_js(options)?;
        let indent_size = match input.indent_size {
            None => None,
            Some(IndentSizeInput::Size(n)) => {
                Some(rustaco_core::model_options::IndentSize::Size(n))
            }
            Some(IndentSizeInput::Text(t)) if t == "tabSize" => {
                Some(rustaco_core::model_options::IndentSize::TabSize)
            }
            Some(IndentSizeInput::Text(_)) => {
                return Err(JsValue::from_str(
                    "indentSize must be a number or 'tabSize'",
                ))
            }
        };
        self.ed()
            .update_model_options(rustaco_core::model_options::UpdateOptions {
                tab_size: input.tab_size,
                indent_size,
                insert_spaces: input.insert_spaces,
                trim_auto_whitespace: input.trim_auto_whitespace,
                bracket_pair_colorization: input.bracket_colorization_options.map(Into::into),
            });
        Ok(())
    }

    /// Monaco's `detectIndentation(defaultInsertSpaces, defaultTabSize)` on the model.
    #[wasm_bindgen(js_name = detectModelIndentation)]
    pub fn detect_model_indentation(&mut self, default_insert_spaces: bool, default_tab_size: i32) {
        self.ed()
            .detect_model_indentation(default_insert_spaces, i64::from(default_tab_size));
    }

    /// Monaco's `setModel(model)` for this editor.
    #[wasm_bindgen(js_name = attachModel)]
    pub fn attach_model(&mut self, uri: &str) {
        self.ed().attach_model(uri);
    }

    /// Monaco's `setModel(null)` for this editor.
    #[wasm_bindgen(js_name = detachModel)]
    pub fn detach_model(&mut self) {
        self.ed().detach_model();
    }

    /// Monaco's `onDidChangeModel` events since the last call: `{oldModelUrl, newModelUrl}` for each.
    #[wasm_bindgen(js_name = takeModelChanges)]
    pub fn take_model_changes(&mut self) -> Result<JsValue, JsValue> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct ChangeDto {
            old_model_url: Option<String>,
            new_model_url: Option<String>,
        }
        let changes: Vec<ChangeDto> = self
            .ed()
            .take_model_changes()
            .into_iter()
            .map(|(old_model_url, new_model_url)| ChangeDto {
                old_model_url,
                new_model_url,
            })
            .collect();
        to_js(&changes)
    }

    /// Monaco's `model.isAttachedToEditor()`.
    #[wasm_bindgen(js_name = isAttachedToEditor)]
    pub fn is_attached_to_editor(&self) -> bool {
        self.ed().model().is_attached_to_editor()
    }

    /// Monaco's `model.dispose()`.
    #[wasm_bindgen(js_name = disposeModel)]
    pub fn dispose_model(&mut self) {
        self.ed().dispose_model();
    }

    #[wasm_bindgen(js_name = takeModelEvents)]
    pub fn take_model_events(&mut self) -> Result<JsValue, JsValue> {
        let events: Vec<ModelEventDto> = self
            .ed()
            .model_mut()
            .take_model_events()
            .into_iter()
            .map(Into::into)
            .collect();
        to_js(&events)
    }

    /// Monaco's `changeDecorationOptions(id, options)`. The options replace the old ones.
    #[wasm_bindgen(js_name = changeDecorationOptions)]
    pub fn change_decoration_options(&mut self, id: f64, options: JsValue) -> Result<(), JsValue> {
        let d: DecorationDto = from_js(options)?;
        self.ed()
            .model_mut()
            .change_decoration_options(id as u64, options_from_dto(&d));
        Ok(())
    }

    /// Monaco's `getDecorationRange(id)` as a range object, or `null` for an unknown id.
    #[wasm_bindgen(js_name = getDecorationRange)]
    pub fn get_decoration_range(&self, id: f64) -> Result<JsValue, JsValue> {
        match self.ed().model().decoration_range(id as u64) {
            Some(r) => to_js(&RangeDto::from(r)),
            None => Ok(JsValue::NULL),
        }
    }

    #[wasm_bindgen(js_name = setWordSeparators)]
    pub fn set_word_separators(&mut self, value: &str) {
        self.ed().set_word_separators(value);
    }

    /// Monaco's `wordSegmenterLocales` option: a locale or a list of them. Locales that `Intl.Segmenter` does not
    /// support are ignored.
    #[wasm_bindgen(js_name = setWordSegmenterLocales)]
    pub fn set_word_segmenter_locales(&mut self, value: JsValue) -> Result<(), JsValue> {
        self.ed().set_word_segmenter(word_segmenter(&value)?);
        Ok(())
    }

    /// Monaco's `emptySelectionClipboard` option.
    #[wasm_bindgen(js_name = setEmptySelectionClipboard)]
    pub fn set_empty_selection_clipboard(&mut self, value: bool) {
        self.ed().set_empty_selection_clipboard(value);
    }

    /// Monaco's `multiCursorPaste` option: `spread` or `full`.
    #[wasm_bindgen(js_name = setMultiCursorPaste)]
    pub fn set_multi_cursor_paste(&mut self, value: &str) {
        self.ed().set_multi_cursor_paste_spread(value != "full");
    }

    /// Monaco's `compositionStart`.
    #[wasm_bindgen(js_name = compositionStart)]
    pub fn composition_start(&mut self) {
        self.ed().start_composition();
    }

    /// Monaco's `compositionType`: the text replaces characters around each caret, which then moves by `delta`.
    #[wasm_bindgen(js_name = compositionType)]
    pub fn composition_type(
        &mut self,
        text: JsString,
        previous: usize,
        next: usize,
        delta: i32,
    ) -> Result<JsValue, JsValue> {
        let changes =
            self.ed()
                .composition_type(&js_units(&text), previous, next, i64::from(delta));
        changes_to_js(changes.map_err(edit_error)?)
    }

    /// Monaco's `compositionEnd`. `keyboard` says that the user composed the text.
    #[wasm_bindgen(js_name = compositionEnd)]
    pub fn composition_end(&mut self, keyboard: bool) -> Result<JsValue, JsValue> {
        changes_to_js(self.ed().end_composition(keyboard).map_err(edit_error)?)
    }

    /// Monaco's `autoIndent` option by name: `none`, `keep`, `brackets`, `advanced` or `full`.
    #[wasm_bindgen(js_name = setAutoIndent)]
    pub fn set_auto_indent(&mut self, value: &str) -> Result<(), JsValue> {
        let level = match value {
            "none" => 0,
            "keep" => 1,
            "brackets" => 2,
            "advanced" => 3,
            "full" => 4,
            other => return Err(JsValue::from_str(&format!("unknown autoIndent {other}"))),
        };
        self.ed().set_auto_indent(level);
        Ok(())
    }

    /// Monaco's `autoClosingBrackets` option: `always`, `languageDefined`, `beforeWhitespace` or `never`.
    #[wasm_bindgen(js_name = setAutoClosingBrackets)]
    pub fn set_auto_closing_brackets(&mut self, value: &str) -> Result<(), JsValue> {
        self.ed().set_auto_closing_brackets(auto_close(value)?);
        Ok(())
    }

    /// Monaco's `autoClosingComments` option: `always`, `languageDefined`, `beforeWhitespace` or `never`.
    #[wasm_bindgen(js_name = setAutoClosingComments)]
    pub fn set_auto_closing_comments(&mut self, value: &str) -> Result<(), JsValue> {
        self.ed().set_auto_closing_comments(auto_close(value)?);
        Ok(())
    }

    /// Monaco's `autoClosingQuotes` option: `always`, `languageDefined`, `beforeWhitespace` or `never`.
    #[wasm_bindgen(js_name = setAutoClosingQuotes)]
    pub fn set_auto_closing_quotes(&mut self, value: &str) -> Result<(), JsValue> {
        self.ed().set_auto_closing_quotes(auto_close(value)?);
        Ok(())
    }

    /// Monaco's `autoClosingDelete` option: `always`, `auto` or `never`.
    #[wasm_bindgen(js_name = setAutoClosingDelete)]
    pub fn set_auto_closing_delete(&mut self, value: &str) -> Result<(), JsValue> {
        self.ed().set_auto_closing_delete(auto_close_edit(value)?);
        Ok(())
    }

    /// Monaco's `autoClosingOvertype` option: `always`, `auto` or `never`.
    #[wasm_bindgen(js_name = setAutoClosingOvertype)]
    pub fn set_auto_closing_overtype(&mut self, value: &str) -> Result<(), JsValue> {
        self.ed().set_auto_closing_overtype(auto_close_edit(value)?);
        Ok(())
    }

    /// Monaco's `autoSurround` option: `languageDefined`, `quotes`, `brackets` or `never`.
    #[wasm_bindgen(js_name = setAutoSurround)]
    pub fn set_auto_surround(&mut self, value: &str) -> Result<(), JsValue> {
        use rustaco_core::AutoSurround;
        self.ed().set_auto_surround(match value {
            "languageDefined" => AutoSurround::LanguageDefined,
            "quotes" => AutoSurround::Quotes,
            "brackets" => AutoSurround::Brackets,
            "never" => AutoSurround::Never,
            other => return Err(JsValue::from_str(&format!("unknown autoSurround {other}"))),
        });
        Ok(())
    }

    /// Monaco's `useTabStops` option.
    #[wasm_bindgen(js_name = setUseTabStops)]
    pub fn set_use_tab_stops(&mut self, value: bool) {
        self.ed().set_use_tab_stops(value);
    }

    /// Monaco's `setModelLanguage` on this editor's model: an unregistered id becomes `plaintext`.
    #[wasm_bindgen(js_name = setLanguage)]
    pub fn set_language(&mut self, language_id: &str) {
        self.ed()
            .set_language(&registered_or_plaintext(language_id));
    }

    #[wasm_bindgen(js_name = setTrimWhitespaceOnDelete)]
    pub fn set_trim_whitespace_on_delete(&mut self, value: bool) {
        self.ed().set_trim_whitespace_on_delete(value);
    }

    #[wasm_bindgen(js_name = setStickyTabStops)]
    pub fn set_sticky_tab_stops(&mut self, value: bool) {
        self.ed().set_sticky_tab_stops(value);
    }

    #[wasm_bindgen(js_name = setLayout)]
    pub fn set_layout(&mut self, height: f64, line_height: f64) {
        self.ed().set_layout(height, line_height);
    }

    /// Monaco's mouse `ColumnSelect` command, with a 1-based mouse column in visual columns.
    #[wasm_bindgen(js_name = columnSelect)]
    pub fn column_select(&mut self, line: u32, mouse_column: u32, do_column_select: bool) {
        self.ed()
            .column_select_mouse(line as usize, mouse_column as i64, do_column_select);
    }

    /// Monaco's `cursorMove` command, given its arguments object `{ to, by?, value?, select? }`. A missing
    /// or unknown `to` does nothing, as in Monaco. The viewport directions (`viewPortTop` and the like)
    /// throw, because they need the scroll position, which is not ported yet.
    #[wasm_bindgen(js_name = cursorMove)]
    pub fn cursor_move(&mut self, args: &JsValue) -> Result<(), JsValue> {
        let field =
            |key: &str| Reflect::get(args, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED);
        let Some(to) = field("to").as_string() else {
            return Ok(());
        };
        let by = field("by").as_string();
        let select = field("select").is_truthy();
        let value = field("value").as_f64().map(|v| v as i64);
        let Some(parsed) = CursorMoveArgs::parse(&to, by.as_deref(), select, value) else {
            return Ok(());
        };
        self.ed().cursor_move(parsed).ok_or_else(|| {
            JsValue::from_str(
                "cursorMove viewport directions need the scroll position, which is not ported",
            )
        })
    }

    /// Runs a cursor command by its Monaco command id, such as `cursorLeft` or
    /// `editor.action.insertCursorBelow`. `select` selects the `...Select` form of a move.
    #[wasm_bindgen(js_name = runCursorCommand)]
    pub fn run_cursor_command(&mut self, id: &str, select: bool) -> Result<(), JsValue> {
        match id {
            "tab" => self.ed().tab().map(|_| ()).map_err(edit_error),
            "cursorColumnSelectLeft" => {
                self.ed().column_select_move(ColumnMove::Left);
                Ok(())
            }
            "cursorColumnSelectRight" => {
                self.ed().column_select_move(ColumnMove::Right);
                Ok(())
            }
            "cursorColumnSelectUp" => {
                self.ed().column_select_move(ColumnMove::Up);
                Ok(())
            }
            "cursorColumnSelectPageUp" => {
                self.ed().column_select_move(ColumnMove::PageUp);
                Ok(())
            }
            "cursorColumnSelectDown" => {
                self.ed().column_select_move(ColumnMove::Down);
                Ok(())
            }
            "cursorColumnSelectPageDown" => {
                self.ed().column_select_move(ColumnMove::PageDown);
                Ok(())
            }
            "outdent" => self.ed().outdent().map(|_| ()).map_err(edit_error),
            "undo" => {
                self.ed().undo();
                Ok(())
            }
            "redo" => {
                self.ed().redo();
                Ok(())
            }
            _ => {
                self.ed().run_cursor_command(parse_command(id)?, select);
                Ok(())
            }
        }
    }

    /// Runs one of Monaco's editor actions by its id, and returns the content changes, or `undefined` for an id that is
    /// not one of them. `args` is the action's payload. The host adds `textFocus`, whether the text has the focus.
    #[wasm_bindgen(js_name = runAction)]
    pub fn run_action(&mut self, id: &str, args: JsValue) -> Result<JsValue, JsValue> {
        let get = |name: &str| {
            if args.is_object() {
                Reflect::get(&args, &JsValue::from_str(name))
            } else {
                Ok(JsValue::UNDEFINED)
            }
        };
        let args = ActionArgs {
            auto_save: get("reason")?.as_string().as_deref() == Some("auto-save"),
            only_word: get("onlyWord")?.is_truthy(),
            text_focus: get("textFocus")?.is_truthy(),
        };
        match self.ed().run_action(id, &args, &HostLocale::new()) {
            Some(changes) => changes_to_js(changes.map_err(edit_error)?),
            None => Ok(JsValue::UNDEFINED),
        }
    }

    /// `AutoIndentOnPaste`: indents the lines of a paste by the user, and returns the content changes.
    #[wasm_bindgen(js_name = indentPasted)]
    pub fn indent_pasted(&mut self, range: JsValue) -> Result<JsValue, JsValue> {
        let range: RangeDto = from_js(range)?;
        changes_to_js(self.ed().indent_pasted(range.into()).map_err(edit_error)?)
    }

    /// Tells the core that the page is idle for the first time, or that the user is about to interact with it.
    #[wasm_bindgen(js_name = contributionsReady)]
    pub fn contributions_ready(&mut self) {
        self.ed().contributions_ready();
    }

    /// Tells the core that an editor option has changed its value: Monaco's `onDidChangeConfiguration`.
    #[wasm_bindgen(js_name = configurationChanged)]
    pub fn configuration_changed(&mut self) {
        self.ed().configuration_changed();
    }

    /// Reports the scroll position of the view, which `cursorUndo` restores.
    #[wasm_bindgen(js_name = setScrollPosition)]
    pub fn set_scroll_position(&mut self, top: f64, left: f64) {
        self.ed().set_scroll_position(top, left);
    }

    /// The scroll position `[top, left]` that the last action asks for, or `undefined`.
    #[wasm_bindgen(js_name = takeScrollRequest)]
    pub fn take_scroll_request(&mut self) -> Option<Vec<f64>> {
        let (top, left) = self.ed().take_scroll_request()?;
        Some(vec![top, left])
    }

    /// The delay in milliseconds after which to call `updateSelectionHighlights`, or `undefined`. A new delay replaces
    /// the one before.
    #[wasm_bindgen(js_name = takeHighlightTimer)]
    pub fn take_highlight_timer(&mut self) -> Option<u32> {
        self.ed().take_highlight_timer()
    }

    /// From now on the host calls `highlightSelection` when it sends `onDidChangeCursorSelection`.
    #[wasm_bindgen(js_name = highlightLater)]
    pub fn highlight_later(&mut self) {
        self.ed().highlight_later();
    }

    /// Updates the highlights for new selections. `explicit` is whether the reason of the event is `Explicit`.
    #[wasm_bindgen(js_name = highlightSelection)]
    pub fn highlight_selection(&mut self, explicit: bool) {
        self.ed().highlight_selection(if explicit {
            Reason::Explicit
        } else {
            Reason::Other
        });
    }

    #[wasm_bindgen(js_name = updateSelectionHighlights)]
    pub fn update_selection_highlights(&mut self) {
        self.ed().update_selection_highlights();
    }

    /// The text of the editor lost the focus.
    #[wasm_bindgen(js_name = textBlurred)]
    pub fn text_blurred(&mut self) {
        self.ed().text_blurred();
    }

    /// The text of the editor got the focus.
    #[wasm_bindgen(js_name = textFocused)]
    pub fn text_focused(&mut self) {
        self.ed().text_focused();
    }

    /// Monaco's context key `selectionAnchorSet`.
    #[wasm_bindgen(js_name = isSelectionAnchorSet)]
    pub fn is_selection_anchor_set(&self) -> bool {
        self.ed().is_selection_anchor_set()
    }

    fn update_contribution_options(&mut self, update: impl FnOnce(&mut ContributionOptions)) {
        let mut options = self.ed().contribution_options().clone();
        update(&mut options);
        self.ed().set_contribution_options(options);
    }

    #[wasm_bindgen(js_name = setAutoIndentOnPaste)]
    pub fn set_auto_indent_on_paste(&mut self, value: bool) {
        self.update_contribution_options(|o| o.auto_indent_on_paste = value);
    }

    #[wasm_bindgen(js_name = setAutoIndentOnPasteWithinString)]
    pub fn set_auto_indent_on_paste_within_string(&mut self, value: bool) {
        self.update_contribution_options(|o| o.auto_indent_on_paste_within_string = value);
    }

    /// `findOptions`, `caseSensitive` or `caseInsensitive`. Any other value gives the default, as in Monaco.
    #[wasm_bindgen(js_name = setSelectedTextMatchMode)]
    pub fn set_selected_text_match_mode(&mut self, value: &str) {
        let mode = match value {
            "caseSensitive" => MatchMode::CaseSensitive,
            "caseInsensitive" => MatchMode::CaseInsensitive,
            _ => MatchMode::FindOptions,
        };
        self.update_contribution_options(|o| o.selected_text_match_mode = mode);
    }

    #[wasm_bindgen(js_name = setSelectionHighlight)]
    pub fn set_selection_highlight(&mut self, value: bool) {
        self.update_contribution_options(|o| o.selection_highlight = value);
    }

    /// Monaco's `occurrencesHighlight`: `off`, `singleFile` or `multiFile`. `false` used to be `off`.
    #[wasm_bindgen(js_name = setOccurrencesHighlight)]
    pub fn set_occurrences_highlight(&mut self, value: JsValue) {
        let off = value == false || value.as_string().as_deref() == Some("off");
        self.update_contribution_options(|o| o.occurrences_highlight = !off);
    }

    #[wasm_bindgen(js_name = setSelectionHighlightMultiline)]
    pub fn set_selection_highlight_multiline(&mut self, value: bool) {
        self.update_contribution_options(|o| o.selection_highlight_multiline = value);
    }

    /// The longest selection whose other occurrences are marked. 0 is no limit.
    #[wasm_bindgen(js_name = setSelectionHighlightMaxLength)]
    pub fn set_selection_highlight_max_length(&mut self, value: u32) {
        self.update_contribution_options(|o| o.selection_highlight_max_length = value as usize);
    }

    /// Applies Monaco-style edit operations `{ range, text }`.
    /// `selectionsAfter` may be an `ISelection[]` or nullish to keep mapped cursors.
    #[wasm_bindgen(js_name = executeEdits)]
    pub fn execute_edits(
        &mut self,
        edits: JsValue,
        selections_after: JsValue,
        coalesce: bool,
    ) -> Result<JsValue, JsValue> {
        let list: Array = edits
            .dyn_into()
            .map_err(|_| JsValue::from_str("edits must be an array"))?;
        let mut edits: Vec<Edit> = Vec::with_capacity(list.length() as usize);
        for item in list.iter() {
            let range: RangeDto = from_js(Reflect::get(&item, &JsValue::from_str("range"))?)?;
            let text = js_text_units(&Reflect::get(&item, &JsValue::from_str("text"))?);
            edits.push(Edit {
                range: range.into(),
                text,
                auto_whitespace: false,
                force_move_markers: false,
            });
        }
        let after = if is_nullish(&selections_after) {
            None
        } else {
            let sels: Vec<SelectionIn> = from_js(selections_after)?;
            Some(sels.into_iter().map(Selection::from).collect())
        };
        let changes = self
            .ed()
            .execute_edits(&edits, after, coalesce)
            .map_err(edit_error)?;
        changes_to_js(changes)
    }

    /// Returns the change list, or `undefined` when there is nothing to undo.
    pub fn undo(&mut self) -> Result<JsValue, JsValue> {
        match self.ed().undo() {
            Some(changes) => changes_to_js(changes),
            None => Ok(JsValue::UNDEFINED),
        }
    }

    pub fn redo(&mut self) -> Result<JsValue, JsValue> {
        match self.ed().redo() {
            Some(changes) => changes_to_js(changes),
            None => Ok(JsValue::UNDEFINED),
        }
    }

    #[wasm_bindgen(js_name = canUndo)]
    pub fn can_undo(&self) -> bool {
        self.ed().model().can_undo()
    }

    #[wasm_bindgen(js_name = canRedo)]
    pub fn can_redo(&self) -> bool {
        self.ed().model().can_redo()
    }

    #[wasm_bindgen(js_name = pushUndoStop)]
    pub fn push_undo_stop(&mut self) {
        self.ed().push_undo_stop();
    }

    #[wasm_bindgen(js_name = setReadOnly)]
    pub fn set_read_only(&mut self, read_only: bool) {
        self.ed().set_read_only(read_only);
    }

    #[wasm_bindgen(js_name = isReadOnly)]
    pub fn is_read_only(&self) -> bool {
        self.ed().read_only()
    }
}

/// Monaco's model registry (`editor.createModel`, `getModel`, `getModels`, and the create and dispose events).
impl Default for RustacoModelRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
pub struct RustacoModelRegistry {
    inner: rustaco_core::model_registry::ModelRegistry,
}

#[wasm_bindgen]
impl RustacoModelRegistry {
    #[wasm_bindgen(constructor)]
    pub fn new() -> RustacoModelRegistry {
        RustacoModelRegistry {
            inner: rustaco_core::model_registry::ModelRegistry::new(),
        }
    }

    /// Monaco's `createModel(value, language, uri)`. Throws when the URI already has a model.
    #[wasm_bindgen(js_name = createModel)]
    pub fn create_model(
        &mut self,
        uri: &str,
        text: JsString,
        language: Option<String>,
    ) -> Result<(), JsValue> {
        let text = String::from(text);
        self.inner
            .create_with_language(
                uri,
                &text,
                language.map(|l| registered_or_plaintext(&l)).as_deref(),
            )
            .map_err(|_| {
                JsValue::from_str("ModelService: Cannot add model because it already exists!")
            })
    }

    /// The options of an editor have changed, which all models follow. `settings` are all options, and `changed` the names
    /// of those with a new value.
    pub fn configure(&mut self, settings: JsValue, changed: Vec<String>) -> Result<(), JsValue> {
        self.inner.configure(model_settings(&settings)?, &changed);
        Ok(())
    }

    /// Monaco's `getModel(uri)`: whether a model exists for the URI.
    #[wasm_bindgen(js_name = hasModel)]
    pub fn has_model(&self, uri: &str) -> bool {
        self.inner.get(uri).is_some()
    }

    /// Monaco's `getModel(uri).getValue()`.
    #[wasm_bindgen(js_name = modelValue)]
    pub fn model_value(&self, uri: &str) -> Option<String> {
        self.inner.get(uri).map(|m| m.value())
    }

    /// Monaco's `getModels()`, as URIs in creation order.
    #[wasm_bindgen(js_name = getModels)]
    pub fn get_models(&self) -> Result<JsValue, JsValue> {
        to_js(&self.inner.uris())
    }

    /// Monaco's `model.dispose()`. Returns whether a model was removed.
    #[wasm_bindgen(js_name = disposeModel)]
    pub fn dispose_model(&mut self, uri: &str) -> bool {
        self.inner.dispose(uri)
    }

    /// Monaco's `model.getLanguageId()`.
    #[wasm_bindgen(js_name = modelLanguage)]
    pub fn model_language(&self, uri: &str) -> Option<String> {
        self.inner.get(uri).map(|m| m.language_id().to_string())
    }

    /// Monaco's `monaco.editor.setModelLanguage(model, language)`. Returns false when there is no such model.
    #[wasm_bindgen(js_name = setModelLanguage)]
    pub fn set_model_language(&mut self, uri: &str, language: &str) -> bool {
        self.inner
            .set_language(uri, &registered_or_plaintext(language))
    }

    /// Monaco's `model.setValue(text)`. Returns false when there is no such model.
    #[wasm_bindgen(js_name = setModelValue)]
    pub fn set_model_value(&mut self, uri: &str, text: JsString) -> bool {
        match self.inner.get_mut(uri) {
            Some(m) => {
                m.set_value(&String::from(text));
                true
            }
            None => false,
        }
    }

    /// Monaco's `model.applyEdits` with one edit: the range from `(startLine, startColumn)` to `(endLine,
    /// endColumn)`, 1-based, replaced by `text`. Returns false when there is no such model.
    #[wasm_bindgen(js_name = applyModelEdit)]
    pub fn apply_model_edit(
        &mut self,
        uri: &str,
        start_line: usize,
        start_column: usize,
        end_line: usize,
        end_column: usize,
        text: JsString,
    ) -> Result<bool, JsValue> {
        let Some(m) = self.inner.get_mut(uri) else {
            return Ok(false);
        };
        let edit = Edit {
            range: Range::new(
                Position::new(start_line, start_column),
                Position::new(end_line, end_column),
            ),
            text: String::from(text).encode_utf16().collect(),
            auto_whitespace: false,
            force_move_markers: false,
        };
        m.apply_edits(&[edit], false, &[])
            .map_err(|e| JsValue::from_str(&format!("{e:?}")))?;
        Ok(true)
    }

    /// Monaco's `model.getLineTokens(lineNumber)`, as the classic tokens `{offset, type, language}`. Tokenizes the
    /// lines before it as needed. Throws for a line outside the model, or a Monarch definition error.
    #[wasm_bindgen(js_name = modelLineTokens)]
    pub fn model_line_tokens(&mut self, uri: &str, line: usize) -> Result<JsValue, JsValue> {
        let Some(m) = self.inner.get_mut(uri) else {
            return Err(JsValue::from_str("no such model"));
        };
        let tokens = MONARCH
            .with(|reg| m.line_tokens(reg, line))
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        to_js(&tokens.into_iter().map(TokenDto::from).collect::<Vec<_>>())
    }

    /// Monaco's `model.findMatches(search, scopes, isRegex, matchCase, wordSeparators, captureMatches, limit)`.
    /// `scopes` is a flat list of `[startLine, startColumn, endLine, endColumn]` quadruples, or empty for the
    /// whole model. Each match is `{range: [sl, sc, el, ec], matches: string[] | null}`.
    #[wasm_bindgen(js_name = findMatches)]
    #[allow(clippy::too_many_arguments)]
    pub fn find_matches(
        &self,
        uri: &str,
        search: &str,
        is_regex: bool,
        match_case: bool,
        word_separators: Option<String>,
        scopes: Vec<u32>,
        capture: bool,
        limit: u32,
    ) -> Result<JsValue, JsValue> {
        let Some(m) = self.inner.get(uri) else {
            return Err(JsValue::from_str("no such model"));
        };
        let params = search_params(search, is_regex, match_case, word_separators);
        let scopes = (!scopes.is_empty()).then(|| {
            scopes
                .chunks(4)
                .map(|q| {
                    rustaco_core::Range::new(
                        rustaco_core::Position::new(q[0] as usize, q[1] as usize),
                        rustaco_core::Position::new(q[2] as usize, q[3] as usize),
                    )
                })
                .collect()
        });
        let found =
            rustaco_core::text_search::find_matches(m, &params, scopes, capture, limit as usize);
        to_js_nulls(&found.into_iter().map(search_dto).collect::<Vec<_>>())
    }

    /// Monaco's `model.findNextMatch(search, position, isRegex, matchCase, wordSeparators, captureMatches)`.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = findNextMatch)]
    pub fn find_next_match(
        &self,
        uri: &str,
        search: &str,
        line: u32,
        column: u32,
        is_regex: bool,
        match_case: bool,
        word_separators: Option<String>,
        capture: bool,
    ) -> Result<JsValue, JsValue> {
        let Some(m) = self.inner.get(uri) else {
            return Err(JsValue::from_str("no such model"));
        };
        let params = search_params(search, is_regex, match_case, word_separators);
        let at = rustaco_core::Position::new(line as usize, column as usize);
        let found = rustaco_core::text_search::find_next_match(m, &params, at, capture);
        to_js_nulls(&found.map(search_dto))
    }

    /// Monaco's `model.findPreviousMatch(search, position, isRegex, matchCase, wordSeparators, captureMatches)`.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = findPreviousMatch)]
    pub fn find_previous_match(
        &self,
        uri: &str,
        search: &str,
        line: u32,
        column: u32,
        is_regex: bool,
        match_case: bool,
        word_separators: Option<String>,
        capture: bool,
    ) -> Result<JsValue, JsValue> {
        let Some(m) = self.inner.get(uri) else {
            return Err(JsValue::from_str("no such model"));
        };
        let params = search_params(search, is_regex, match_case, word_separators);
        let at = rustaco_core::Position::new(line as usize, column as usize);
        let found = rustaco_core::text_search::find_previous_match(m, &params, at, capture);
        to_js_nulls(&found.map(search_dto))
    }

    /// Monaco's `model.createSnapshot(preserveBOM)`, read to the end: the chunks, as strings.
    #[wasm_bindgen(js_name = createSnapshot)]
    pub fn create_snapshot(&self, uri: &str, preserve_bom: bool) -> Result<Array, JsValue> {
        let Some(m) = self.inner.get(uri) else {
            return Err(JsValue::from_str("no such model"));
        };
        let out = Array::new();
        for chunk in m.snapshot_chunks(preserve_bom) {
            out.push(&JsValue::from(to_js_string(&chunk)));
        }
        Ok(out)
    }

    /// Monaco's piece tree `getNearestChunk(offset)` for a model.
    #[wasm_bindgen(js_name = getNearestChunk)]
    pub fn get_nearest_chunk(&self, uri: &str, offset: u32) -> Result<JsString, JsValue> {
        let Some(m) = self.inner.get(uri) else {
            return Err(JsValue::from_str("no such model"));
        };
        match m.nearest_chunk(offset as usize) {
            Some(chunk) => Ok(to_js_string(&chunk)),
            None => Err(JsValue::from_str("no piece contains the offset")),
        }
    }

    /// The registry events since the last call, as `{kind, uri}`, with `oldLanguage` and `newLanguage` for
    /// `languageChanged`.
    #[wasm_bindgen(js_name = takeRegistryEvents)]
    pub fn take_registry_events(&mut self) -> Result<JsValue, JsValue> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Dto {
            kind: &'static str,
            uri: String,
            #[serde(skip_serializing_if = "Option::is_none")]
            old_language: Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            new_language: Option<String>,
        }
        let events: Vec<Dto> = self
            .inner
            .take_events()
            .into_iter()
            .map(|e| match e {
                rustaco_core::model_registry::RegistryEvent::Created(uri) => Dto {
                    kind: "created",
                    uri,
                    old_language: None,
                    new_language: None,
                },
                rustaco_core::model_registry::RegistryEvent::WillDispose(uri) => Dto {
                    kind: "willDispose",
                    uri,
                    old_language: None,
                    new_language: None,
                },
                rustaco_core::model_registry::RegistryEvent::LanguageChanged {
                    uri, old, ..
                } => Dto {
                    kind: "languageChanged",
                    uri,
                    old_language: Some(old),
                    new_language: None,
                },
            })
            .collect();
        to_js(&events)
    }
}

/// A classic token as `{offset, type, language}`, the shape of Monaco's token objects.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenDto {
    pub offset: usize,
    #[serde(rename = "type")]
    pub token_type: String,
    pub language: String,
}

impl From<rustaco_core::monarch::Token> for TokenDto {
    fn from(t: rustaco_core::monarch::Token) -> Self {
        TokenDto {
            offset: t.offset,
            token_type: t.token_type,
            language: t.language,
        }
    }
}

fn auto_close(value: &str) -> Result<rustaco_core::AutoClose, JsValue> {
    use rustaco_core::AutoClose;
    Ok(match value {
        "always" => AutoClose::Always,
        "languageDefined" => AutoClose::LanguageDefined,
        "beforeWhitespace" => AutoClose::BeforeWhitespace,
        "never" => AutoClose::Never,
        other => {
            return Err(JsValue::from_str(&format!(
                "unknown auto closing value {other}"
            )))
        }
    })
}

fn auto_close_edit(value: &str) -> Result<rustaco_core::AutoCloseEdit, JsValue> {
    use rustaco_core::AutoCloseEdit;
    Ok(match value {
        "always" => AutoCloseEdit::Always,
        "auto" => AutoCloseEdit::Auto,
        "never" => AutoCloseEdit::Never,
        other => {
            return Err(JsValue::from_str(&format!(
                "unknown auto closing value {other}"
            )))
        }
    })
}

/// A language id as Monaco's `createById` resolves it: the id when registered, else `plaintext`.
fn registered_or_plaintext(id: &str) -> String {
    MONARCH.with(|r| {
        if r.is_registered(id) {
            id.to_string()
        } else {
            "plaintext".to_string()
        }
    })
}

thread_local! {
    /// The Monarch languages of monaco-editor 0.58.0, compiled on first use.
    static MONARCH: std::rc::Rc<rustaco_core::monarch::Registry> =
        rustaco_core::monarch::bundled_registry();
}

/// `monaco.editor.tokenize(text, languageId)`: one array of `{offset, type, language}` per line. Throws the
/// Monarch error message when the definition fails, as Monaco's tokenizer does.
#[wasm_bindgen(js_name = monarchTokenize)]
pub fn monarch_tokenize(language_id: &str, text: &str) -> Result<JsValue, JsValue> {
    let lines = MONARCH
        .with(|r| r.tokenize_text(language_id, text))
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let dto: Vec<Vec<TokenDto>> = lines
        .into_iter()
        .map(|line| line.into_iter().map(TokenDto::from).collect())
        .collect();
    to_js(&dto)
}

/// The search parameters from the JavaScript arguments.
fn search_params(
    search: &str,
    is_regex: bool,
    match_case: bool,
    word_separators: Option<String>,
) -> rustaco_core::text_search::SearchParams {
    rustaco_core::text_search::SearchParams {
        search_string: search.encode_utf16().collect(),
        is_regex,
        match_case,
        word_separators,
    }
}

/// A found match as the JavaScript side reads it: its range as a quadruple, and its captures as strings.
#[derive(Serialize)]
struct SearchDto {
    range: [usize; 4],
    matches: Option<Vec<Option<String>>>,
}

fn search_dto(f: rustaco_core::text_search::FindMatch) -> SearchDto {
    SearchDto {
        range: [
            f.range.start.line,
            f.range.start.column,
            f.range.end.line,
            f.range.end.column,
        ],
        matches: f.matches.map(|list| {
            list.into_iter()
                .map(|g| g.map(|units| String::from_utf16_lossy(&units)))
                .collect()
        }),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Themes (`standaloneThemeService.js` and `colorizer.js`, through the core)
// ---------------------------------------------------------------------------------------------------------------

thread_local! {
    /// Monaco's standalone theme service, one per page.
    static THEMES: RefCell<rustaco_core::token_theme::ThemeService> =
        RefCell::new(rustaco_core::token_theme::ThemeService::new());
}

/// What the JavaScript layer needs to apply a theme: its name and colours, and the token CSS.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThemeInfoDto {
    changed: bool,
    name: String,
    id: String,
    base: String,
    scheme: &'static str,
    /// Colour id and CSS value, for the colours the theme defines.
    colors: Vec<(String, String)>,
    /// The colour map by id, CSS values with `null` at 0.
    color_map: Vec<Option<String>>,
    token_css: String,
}

/// The current theme as the JavaScript layer applies it. Computing its token theme can throw, as Monaco's
/// does when the theme is set; the theme is current either way.
fn theme_info(changed: bool) -> Result<JsValue, JsValue> {
    THEMES.with(|themes| {
        let mut themes = themes.borrow_mut();
        let token_theme = themes
            .current_token_theme()
            .map_err(|e| JsValue::from_str(&e))?;
        rustaco_core::token_theme::set_current_token_theme(token_theme.clone());
        let current = themes.current().clone();
        let colors = current
            .colors(themes.builtin())
            .into_iter()
            .map(|(id, color)| (id, color.css()))
            .collect();
        to_js_nulls(&ThemeInfoDto {
            changed,
            name: current.name.clone(),
            id: current.id.clone(),
            base: current.base().to_string(),
            scheme: current.scheme(),
            colors,
            color_map: token_theme
                .color_map()
                .iter()
                .map(|color| color.map(|c| c.css()))
                .collect(),
            token_css: rustaco_core::token_theme::generate_tokens_css(token_theme.color_map()),
        })
    })
}

/// A theme data object as Monaco reads it: only the fields it looks at, with their types checked the way the
/// theme service checks them.
fn theme_data_from_js(data: &JsValue) -> Result<rustaco_core::token_theme::ThemeData, JsValue> {
    use rustaco_core::token_theme::{ThemeData, TokenThemeRule};
    if data.is_null() || data.is_undefined() {
        return Err(JsValue::from_str(&format!(
            "Cannot read properties of {} (reading 'base')",
            if data.is_null() { "null" } else { "undefined" }
        )));
    }
    let get = |name: &str| Reflect::get(data, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED);
    let text = |value: JsValue| value.as_string();
    let rules = {
        let value = get("rules");
        if value.is_array() {
            let array = Array::from(&value);
            let mut rules = Vec::new();
            for entry in array.iter() {
                let field = |name: &str| {
                    Reflect::get(&entry, &JsValue::from_str(name))
                        .ok()
                        .and_then(|v| v.as_string())
                };
                rules.push(TokenThemeRule {
                    token: field("token").unwrap_or_default(),
                    foreground: field("foreground"),
                    background: field("background"),
                    font_style: field("fontStyle"),
                });
            }
            Some(rules)
        } else {
            None
        }
    };
    let colors = {
        let value = get("colors");
        if value.is_object() {
            let mut colors = Vec::new();
            for key in Object::keys(&Object::from(value)).iter() {
                if let Some(id) = key.as_string() {
                    let color = Reflect::get(&get("colors"), &key).unwrap_or(JsValue::UNDEFINED);
                    colors.push((id, color.as_string().unwrap_or_default()));
                }
            }
            Some(colors)
        } else {
            None
        }
    };
    let encoded_tokens_colors = {
        let value = get("encodedTokensColors");
        if value.is_array() {
            Some(
                Array::from(&value)
                    .iter()
                    .filter_map(|v| v.as_string())
                    .collect(),
            )
        } else {
            None
        }
    };
    Ok(ThemeData {
        base: text(get("base")).unwrap_or_default(),
        inherit: !get("inherit").is_falsy(),
        rules,
        encoded_tokens_colors,
        colors,
    })
}

/// Monaco's `editor.defineTheme(themeName, themeData)`. Answers the theme to apply when the defined theme is
/// the current one and Monaco refreshes it, else nothing.
#[wasm_bindgen(js_name = defineTheme)]
pub fn define_theme(name: &str, data: JsValue) -> Result<JsValue, JsValue> {
    let data = theme_data_from_js(&data)?;
    let changed = THEMES
        .with(|themes| themes.borrow_mut().define_theme(name, data))
        .map_err(|e| JsValue::from_str(&e))?;
    if changed {
        theme_info(true)
    } else {
        Ok(JsValue::NULL)
    }
}

/// Monaco's `editor.setTheme(themeName)`. Answers the theme to apply, with whether it changed.
#[wasm_bindgen(js_name = setTheme)]
pub fn set_theme(name: &str) -> Result<JsValue, JsValue> {
    let changed = THEMES.with(|themes| themes.borrow_mut().set_theme(name));
    theme_info(changed)
}

/// The current theme, for the first editor or colorize call of a page.
#[wasm_bindgen(js_name = currentTheme)]
pub fn current_theme() -> Result<JsValue, JsValue> {
    theme_info(false)
}

/// `setAutoDetectHighContrast`, with whether the operating system wants high contrast.
#[wasm_bindgen(js_name = setAutoDetectHighContrast)]
pub fn set_auto_detect_high_contrast(auto_detect: bool, wants_high_contrast: bool) -> Result<JsValue, JsValue> {
    let changed = THEMES.with(|themes| {
        themes
            .borrow_mut()
            .set_auto_detect_high_contrast(auto_detect, wants_high_contrast)
    });
    theme_info(changed)
}

/// The operating system's colour scheme changed, with whether it now wants high contrast.
#[wasm_bindgen(js_name = osSchemeChanged)]
pub fn os_scheme_changed(wants_high_contrast: bool) -> Result<JsValue, JsValue> {
    let changed = THEMES.with(|themes| themes.borrow_mut().os_scheme_changed(wants_high_contrast));
    theme_info(changed)
}

/// The current token theme, for tokenizing. Throws as Monaco's does when the theme's rules are illegal.
pub(crate) fn current_token_theme(
) -> Result<std::rc::Rc<rustaco_core::token_theme::TokenTheme>, JsValue> {
    THEMES.with(|themes| {
        themes
            .borrow_mut()
            .current_token_theme()
            .map_err(|e| JsValue::from_str(&e))
    })
}

/// Monaco's `editor.colorize(text, languageId, options)`, without the promise.
#[wasm_bindgen(js_name = colorize)]
pub fn colorize(text: JsString, language_id: &str, tab_size: f64) -> Result<JsString, JsValue> {
    let units = js_units(&text);
    let has_tokenizer = MONARCH.with(|reg| {
        reg.is_registered(language_id) && reg.has_tokenizer(language_id).unwrap_or(false)
    });
    // A fake colorize does not read the theme, so an illegal theme does not stop it.
    let theme = if has_tokenizer {
        current_token_theme()?
    } else {
        rustaco_core::token_theme::current_token_theme()
    };
    let html = MONARCH
        .with(|reg| rustaco_core::colorize::colorize(reg, &theme, &units, language_id, tab_size))
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(to_js_string(&html))
}
