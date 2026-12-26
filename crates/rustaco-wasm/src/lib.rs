//! WebAssembly bindings for `rustaco-core`.
//!
//! Values cross the boundary with Monaco's field names: positions are
//! `{ lineNumber, column }`, ranges are `{ startLineNumber, startColumn,
//! endLineNumber, endColumn }`, and selections are Monaco's `ISelection`
//! shape. Content changes match `IModelContentChange`. The JavaScript layer
//! (see `web/rustaco.js`) is the shell; the DOM view is Rust (`view.rs`).

mod languages;
mod model;
mod view;

use std::cell::{RefCell, RefMut};
use std::cmp::Ordering;
use std::ops::{Deref, DerefMut};

use js_sys::{Array, JsString, Object, Reflect};
use rustaco_core::markers::{MarkerInput, MarkerService};
use rustaco_core::model_options::{ModelOptions, ModelSettings};
use rustaco_core::{
    ActionArgs, AutoScope, ContributionOptions, FindArgs, FindChange, FindFocus, FindOutcome,
    FoldingArgs, FoldingOptions, Locale, MatchMode, ProviderRange, Reason, SeedMode,
    ShowFoldingControls, WordSegmenter,
};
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
    lines_decorations_tooltip: Option<String>,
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
    lines_decorations_tooltip: Option<String>,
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
        lines_decorations_tooltip: o.lines_decorations_tooltip.clone(),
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
        lines_decorations_tooltip: d.lines_decorations_tooltip.clone(),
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


fn range_to_js(range: Range) -> Array {
    let out = Array::new();
    for n in [
        range.start.line,
        range.start.column,
        range.end.line,
        range.end.column,
    ] {
        out.push(&JsValue::from(n as f64));
    }
    out
}

/// The find state as the widget reads it: effective toggles, the actual
/// toggles for persistence, and the match info.
fn find_state_to_js(editor: &Editor) -> Result<Object, JsValue> {
    let state = editor.find_state();
    let out = Object::new();
    let set = |name: &str, value: JsValue| Reflect::set(&out, &JsValue::from_str(name), &value);
    set("searchString", to_js_string(&state.search).into())?;
    set("replaceString", to_js_string(&state.replace).into())?;
    set("isRevealed", state.revealed.into())?;
    set("isReplaceRevealed", state.replace_revealed.into())?;
    set("isRegex", state.eff_is_regex().into())?;
    set("wholeWord", state.eff_whole_word().into())?;
    set("matchCase", state.eff_match_case().into())?;
    set("preserveCase", state.eff_preserve_case().into())?;
    set("actualIsRegex", state.is_regex.into())?;
    set("actualWholeWord", state.whole_word.into())?;
    set("actualMatchCase", state.match_case.into())?;
    set("actualPreserveCase", state.preserve_case.into())?;
    set("searchScope", state.search_scope.is_some().into())?;
    set("matchesPosition", (state.matches_position as f64).into())?;
    set("matchesCount", (state.matches_count as f64).into())?;
    set(
        "currentMatch",
        state.current_match.map_or(JsValue::NULL, |r| range_to_js(r).into()),
    )?;
    set("loop", state.loop_.into())?;
    set("canNavigateBack", state.can_navigate_back().into())?;
    set("canNavigateForward", state.can_navigate_forward().into())?;
    Ok(out)
}

fn find_outcome_to_js(editor: &Editor, outcome: &FindOutcome) -> Result<Object, JsValue> {
    let out = Object::new();
    let set = |name: &str, value: JsValue| Reflect::set(&out, &JsValue::from_str(name), &value);
    set(
        "focus",
        JsValue::from_str(match outcome.focus {
            FindFocus::None => "none",
            FindFocus::FindInput => "find",
            FindFocus::ReplaceInput => "replace",
            FindFocus::Editor => "editor",
        }),
    )?;
    set(
        "reveal",
        outcome.reveal.map_or(JsValue::NULL, |r| range_to_js(r).into()),
    )?;
    set("highlightOptions", outcome.highlight_options.into())?;
    set("goToMatch", outcome.go_to_match.into())?;
    set("noMatchesWarning", outcome.no_matches_warning.into())?;
    set(
        "replaceSelection",
        outcome
            .replace_selection
            .map_or(JsValue::NULL, |r| range_to_js(r).into()),
    )?;
    set("state", find_state_to_js(editor)?.into())?;
    Ok(out)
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

    #[wasm_bindgen(js_name = mightContainUnusualLineTerminators)]
    pub fn might_contain_unusual_line_terminators(&self) -> bool {
        self.ed().model().might_contain_unusual_line_terminators()
    }

    #[wasm_bindgen(js_name = resetUnusualLineTerminatorsFlag)]
    pub fn reset_unusual_line_terminators_flag(&mut self) {
        self.ed().model_mut().reset_unusual_line_terminators_flag();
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


    /// Runs a find action or command by id (`findController.js`). The result
    /// carries what the host must do: focus, reveal, flash the options, open
    /// the go-to-match input; and the find state for the widget.
    #[wasm_bindgen(js_name = findAction)]
    pub fn find_action(&mut self, id: &str, args: JsValue) -> Result<JsValue, JsValue> {
        let get = |name: &str| -> Result<JsValue, JsValue> {
            if args.is_object() {
                Ok(Reflect::get(&args, &JsValue::from_str(name))?)
            } else {
                Ok(JsValue::UNDEFINED)
            }
        };
        let text = |name: &str| -> Result<Option<Vec<u16>>, JsValue> {
            let value = get(name)?;
            Ok((!value.is_undefined() && !value.is_null())
                .then(|| js_units(&JsString::from(value))))
        };
        let boolean = |name: &str| -> Result<Option<bool>, JsValue> {
            let value = get(name)?;
            Ok(value.as_bool())
        };
        let find_args = FindArgs {
            text_focus: get("textFocus")?.is_truthy(),
            find_input_focused: get("findInputFocused")?.is_truthy(),
            search_string: text("searchString")?,
            replace_string: text("replaceString")?,
            is_regex: boolean("isRegex")?,
            match_whole_word: boolean("matchWholeWord")?,
            is_case_sensitive: boolean("isCaseSensitive")?,
            preserve_case: boolean("preserveCase")?,
            find_in_selection: get("findInSelection")?.is_truthy(),
            go_to_index: get("goToIndex")?.as_f64().map(|n| n as i64),
        };
        let mut editor = self.ed();
        match editor.run_find_action(id, &find_args) {
            Some(outcome) => {
                let outcome = outcome.map_err(edit_error)?;
                Ok(find_outcome_to_js(&editor, &outcome)?.into())
            }
            None => Ok(JsValue::UNDEFINED),
        }
    }

    /// A change of the find state from the widget (`FindReplaceState.change`).
    #[wasm_bindgen(js_name = findChange)]
    pub fn find_change(&mut self, change: JsValue) -> Result<JsValue, JsValue> {
        let get = |name: &str| -> Result<JsValue, JsValue> {
            if change.is_object() {
                Ok(Reflect::get(&change, &JsValue::from_str(name))?)
            } else {
                Ok(JsValue::UNDEFINED)
            }
        };
        let text = |name: &str| -> Result<Option<Vec<u16>>, JsValue> {
            let value = get(name)?;
            Ok((!value.is_undefined() && !value.is_null())
                .then(|| js_units(&JsString::from(value))))
        };
        let boolean = |name: &str| -> Result<Option<bool>, JsValue> {
            Ok(get(name)?.as_bool())
        };
        let scope_value = get("searchScope")?;
        let search_scope = if scope_value.is_undefined() {
            None
        } else if scope_value.is_null() {
            Some(None)
        } else {
            let list: Array = scope_value
                .dyn_into()
                .map_err(|_| JsValue::from_str("searchScope must be an array"))?;
            let mut ranges = Vec::new();
            for item in list.iter() {
                let range: RangeDto = from_js(item)?;
                ranges.push(range.into());
            }
            Some(Some(ranges))
        };
        let change = FindChange {
            search: text("searchString")?,
            replace: text("replaceString")?,
            is_regex: boolean("isRegex")?,
            whole_word: boolean("wholeWord")?,
            match_case: boolean("matchCase")?,
            preserve_case: boolean("preserveCase")?,
            search_scope,
            replace_revealed: boolean("isReplaceRevealed")?,
            move_cursor: get("moveCursor")?.is_truthy(),
        };
        let mut editor = self.ed();
        let outcome = editor.find_change(change);
        Ok(find_outcome_to_js(&editor, &outcome)?.into())
    }

    /// The find state, for the widget.
    #[wasm_bindgen(js_name = findState)]
    pub fn find_state(&self) -> Result<JsValue, JsValue> {
        Ok(find_state_to_js(&self.ed())?.into())
    }

    /// The persisted find toggles (`loadQueryState`).
    #[wasm_bindgen(js_name = findLoadQueryState)]
    pub fn find_load_query_state(
        &mut self,
        match_case: bool,
        whole_word: bool,
        is_regex: bool,
        preserve_case: bool,
    ) {
        self.ed()
            .find_load_query_state(match_case, whole_word, is_regex, preserve_case);
    }

    /// The model changed under the find widget.
    #[wasm_bindgen(js_name = findModelChanged)]
    pub fn find_model_changed(
        &mut self,
        match_case: bool,
        whole_word: bool,
        is_regex: bool,
        preserve_case: bool,
    ) -> Result<JsValue, JsValue> {
        let mut editor = self.ed();
        let outcome =
            editor.find_model_changed(match_case, whole_word, is_regex, preserve_case);
        Ok(find_outcome_to_js(&editor, &outcome)?.into())
    }

    /// Research after the content changed (the host's 100ms timer).
    #[wasm_bindgen(js_name = findContentChanged)]
    pub fn find_content_changed(&mut self, flush: bool) -> Result<JsValue, JsValue> {
        let mut editor = self.ed();
        let outcome = editor.find_content_changed(flush);
        Ok(find_outcome_to_js(&editor, &outcome)?.into())
    }

    /// An explicit cursor move sets the find start position.
    #[wasm_bindgen(js_name = findCursorMoved)]
    pub fn find_cursor_moved(&mut self) {
        self.ed().find_cursor_moved();
    }

    /// The editor height, for the overview-ruler approximation.
    #[wasm_bindgen(js_name = setFindLayoutHeight)]
    pub fn set_find_layout_height(&mut self, height: f64) {
        self.ed().set_find_layout_height(height);
    }

    /// The `find` editor option, validated as Monaco validates it.
    #[wasm_bindgen(js_name = setFindOptions)]
    pub fn set_find_options(&mut self, value: JsValue) -> Result<(), JsValue> {
        let defaults = rustaco_core::FindOptions::default();
        let get = |name: &str| -> Result<JsValue, JsValue> {
            if value.is_object() {
                Ok(Reflect::get(&value, &JsValue::from_str(name))?)
            } else {
                Ok(JsValue::UNDEFINED)
            }
        };
        let boolean = |name: &str, default: bool| -> Result<bool, JsValue> {
            Ok(get(name)?.as_bool().unwrap_or(default))
        };
        let seed = match get("seedSearchStringFromSelection")?.as_string().as_deref() {
            Some("never") => SeedMode::Never,
            Some("selection") => SeedMode::Selection,
            _ if get("seedSearchStringFromSelection")? == false => SeedMode::Never,
            _ => SeedMode::Always,
        };
        let auto = match get("autoFindInSelection")?.as_string().as_deref() {
            Some("always") => AutoScope::Always,
            Some("multiline") => AutoScope::Multiline,
            _ if get("autoFindInSelection")? == true => AutoScope::Always,
            _ => AutoScope::Never,
        };
        let history = |name: &str| -> Result<bool, JsValue> {
            Ok(get(name)?.as_string().as_deref() != Some("never"))
        };
        let options = rustaco_core::FindOptions {
            cursor_move_on_type: boolean("cursorMoveOnType", defaults.cursor_move_on_type)?,
            find_on_type: boolean("findOnType", defaults.find_on_type)?,
            seed_search_string_from_selection: seed,
            auto_find_in_selection: auto,
            add_extra_space_on_top: boolean(
                "addExtraSpaceOnTop",
                defaults.add_extra_space_on_top,
            )?,
            loop_: boolean("loop", defaults.loop_)?,
            close_on_result: boolean("closeOnResult", defaults.close_on_result)?,
            history: history("history")?,
            replace_history: history("replaceHistory")?,
        };
        self.update_contribution_options(|o| o.find = options);
        Ok(())
    }

    /// The folding options, as the shell resolves them from the editor
    /// options. Turning folding off removes the decorations and hidden
    /// areas at once, as `FoldingController.onModelChanged` does.
    #[wasm_bindgen(js_name = setFoldingOptions)]
    pub fn set_folding_options(&mut self, value: JsValue) -> Result<(), JsValue> {
        let get = |name: &str| -> Result<JsValue, JsValue> {
            if value.is_object() {
                Ok(Reflect::get(&value, &JsValue::from_str(name))?)
            } else {
                Ok(JsValue::UNDEFINED)
            }
        };
        let defaults = FoldingOptions::default();
        let boolean = |name: &str, default: bool| -> Result<bool, JsValue> {
            Ok(get(name)?.as_bool().unwrap_or(default))
        };
        let options = FoldingOptions {
            enabled: boolean("enabled", defaults.enabled)?,
            use_providers: boolean("useProviders", defaults.use_providers)?,
            highlight: boolean("highlight", defaults.highlight)?,
            imports_by_default: boolean("importsByDefault", defaults.imports_by_default)?,
            maximum_regions: get("maximumRegions")?
                .as_f64()
                .map(|n| n.max(0.0) as usize)
                .unwrap_or(defaults.maximum_regions),
            show_controls: match get("showControls")?.as_string().as_deref() {
                Some("always") => ShowFoldingControls::Always,
                Some("never") => ShowFoldingControls::Never,
                _ => ShowFoldingControls::Mouseover,
            },
            unfold_on_click_after_end_of_line: boolean(
                "unfoldOnClickAfterEndOfLine",
                defaults.unfold_on_click_after_end_of_line,
            )?,
        };
        let was_enabled = self.ed().folding_options().enabled;
        self.update_contribution_options(|o| o.folding = options);
        if was_enabled && !options.enabled {
            self.ed().folding_disable();
        }
        Ok(())
    }

    /// One folding recomputation. `providerRanges` is the collected syntax
    /// ranges (`[start, end, kind, rank]` rows), or null to compute the
    /// indent ranges. Returns the hidden ranges as flat `[start, end]` pairs.
    #[wasm_bindgen(js_name = foldingUpdate)]
    pub fn folding_update(
        &mut self,
        provider_ranges: JsValue,
        provider_id: &str,
    ) -> Result<Vec<u32>, JsValue> {
        let ranges = if provider_ranges.is_null() || provider_ranges.is_undefined() {
            None
        } else {
            let list: Array = provider_ranges
                .dyn_into()
                .map_err(|_| JsValue::from_str("providerRanges must be an array"))?;
            let mut ranges = Vec::with_capacity(list.length() as usize);
            for item in list.iter() {
                let row: Array = item
                    .dyn_into()
                    .map_err(|_| JsValue::from_str("provider range must be an array"))?;
                ranges.push(ProviderRange {
                    start: row.get(0).as_f64().unwrap_or(0.0) as i64,
                    end: row.get(1).as_f64().unwrap_or(0.0) as i64,
                    kind: row.get(2).as_string(),
                    rank: row.get(3).as_f64().unwrap_or(0.0) as usize,
                });
            }
            Some(ranges)
        };
        let mut editor = self.ed();
        editor.folding_update(ranges, provider_id);
        Ok(editor
            .folding_hidden_ranges()
            .into_iter()
            .flat_map(|(s, e)| [s as u32, e as u32])
            .collect())
    }

    /// Runs a folding action by id; the shell has let the debounced
    /// recomputation settle first. Returns `{ scheduleUpdate }`, or
    /// `undefined` for an id that is not a folding action.
    #[wasm_bindgen(js_name = foldingAction)]
    pub fn folding_action(&mut self, id: &str, args: JsValue) -> Result<JsValue, JsValue> {
        let get = |name: &str| -> Result<JsValue, JsValue> {
            if args.is_object() {
                Ok(Reflect::get(&args, &JsValue::from_str(name))?)
            } else {
                Ok(JsValue::UNDEFINED)
            }
        };
        let selection_lines = {
            let value = get("selectionLines")?;
            if value.is_undefined() || value.is_null() {
                None
            } else {
                let list: Array = value
                    .dyn_into()
                    .map_err(|_| JsValue::from_str("selectionLines must be an array"))?;
                Some(
                    list.iter()
                        .map(|v| v.as_f64().unwrap_or(0.0) as i64)
                        .collect(),
                )
            }
        };
        let folding_args = FoldingArgs {
            levels: get("levels")?.as_f64(),
            direction: get("direction")?.as_string(),
            selection_lines,
        };
        match self.ed().run_folding_action(id, &folding_args) {
            Some(outcome) => {
                let object = Object::new();
                Reflect::set(
                    &object,
                    &JsValue::from_str("scheduleUpdate"),
                    &JsValue::from(outcome.schedule_update),
                )?;
                Ok(object.into())
            }
            None => Ok(JsValue::UNDEFINED),
        }
    }

    /// The hidden ranges as flat `[start, end]` pairs.
    #[wasm_bindgen(js_name = foldingHiddenRanges)]
    pub fn folding_hidden_ranges(&self) -> Vec<u32> {
        self.ed()
            .folding_hidden_ranges()
            .into_iter()
            .flat_map(|(s, e)| [s as u32, e as u32])
            .collect()
    }

    /// The folding regions as rows `[start, end, collapsed, kind, source]`.
    #[wasm_bindgen(js_name = foldingRegions)]
    pub fn folding_regions(&self) -> Result<JsValue, JsValue> {
        let rows = Array::new();
        for (start, end, collapsed, kind, source) in self.ed().folding_regions() {
            let row = Array::new();
            row.push(&JsValue::from(start as f64));
            row.push(&JsValue::from(end as f64));
            row.push(&JsValue::from(collapsed));
            row.push(&kind.map(|k| JsValue::from_str(&k)).unwrap_or(JsValue::NULL));
            row.push(&JsValue::from(source as f64));
            rows.push(&row);
        }
        Ok(rows.into())
    }

    /// Indentation regions `[start, end]` for the sticky-scroll
    /// indentation model.
    #[wasm_bindgen(js_name = indentFoldingRegions)]
    pub fn indent_folding_regions(&self) -> Result<JsValue, JsValue> {
        let rows = Array::new();
        for (start, end) in self.ed().indent_folding_regions() {
            let row = Array::new();
            row.push(&JsValue::from(start as f64));
            row.push(&JsValue::from(end as f64));
            rows.push(&row);
        }
        Ok(rows.into())
    }

    /// Section headers of the current model (see core `contrib2`).
    #[wasm_bindgen(js_name = sectionHeadersForModel)]
    pub fn section_headers_for_model(&self, options: JsValue) -> JsValue {
        json_to_js(&self.ed().section_headers(&hn_json(&options)))
    }

    /// A click on a folding control or the end of a collapsed line.
    #[wasm_bindgen(js_name = foldingMouse)]
    pub fn folding_mouse(&mut self, line: u32, icon: bool, alt: bool, recursive: bool) -> bool {
        self.ed()
            .folding_mouse(line as usize, icon, alt, recursive)
    }

    /// Unfolds the regions hiding a selection start (`revealCursor`).
    #[wasm_bindgen(js_name = foldingRevealCursor)]
    pub fn folding_reveal_cursor(&mut self) -> bool {
        self.ed().folding_reveal_cursor()
    }

    /// The view-state memento: rows `[start, end, collapsed, source, checksum]`.
    #[wasm_bindgen(js_name = foldingMemento)]
    pub fn folding_memento(&self) -> Result<JsValue, JsValue> {
        let editor = self.ed();
        let object = Object::new();
        let rows = Array::new();
        for (start, end, collapsed, source, checksum) in editor.folding_memento() {
            let row = Array::new();
            row.push(&JsValue::from(start as f64));
            row.push(&JsValue::from(end as f64));
            row.push(&JsValue::from(collapsed));
            row.push(&JsValue::from(source as f64));
            row.push(&JsValue::from(checksum as f64));
            rows.push(&row);
        }
        Reflect::set(&object, &JsValue::from_str("collapsedRegions"), &rows)?;
        Reflect::set(
            &object,
            &JsValue::from_str("foldedImports"),
            &JsValue::from(editor.folding_has_folded_imports()),
        )?;
        Reflect::set(
            &object,
            &JsValue::from_str("provider"),
            &editor
                .folding_provider_id()
                .map(JsValue::from_str)
                .unwrap_or(JsValue::UNDEFINED),
        )?;
        Ok(object.into())
    }

    /// Applies a view-state memento (rows as `foldingMemento` gives).
    #[wasm_bindgen(js_name = foldingApplyMemento)]
    pub fn folding_apply_memento(
        &mut self,
        rows: JsValue,
        folded_imports: bool,
    ) -> Result<(), JsValue> {
        let mut state = Vec::new();
        if let Ok(list) = rows.dyn_into::<Array>() {
            for item in list.iter() {
                if let Ok(row) = item.dyn_into::<Array>() {
                    state.push((
                        row.get(0).as_f64().unwrap_or(0.0) as usize,
                        row.get(1).as_f64().unwrap_or(0.0) as usize,
                        row.get(2).is_truthy(),
                        row.get(3).as_f64().unwrap_or(0.0) as u8,
                        row.get(4).as_f64().map(|n| n as i64),
                    ));
                }
            }
        }
        self.ed().folding_apply_memento(&state, folded_imports);
        Ok(())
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
        .map_err(|e| JsValue::from(js_sys::Error::new(&e.to_string())))?;
    let dto: Vec<Vec<TokenDto>> = lines
        .into_iter()
        .map(|line| line.into_iter().map(TokenDto::from).collect())
        .collect();
    to_js(&dto)
}

// ---------------------------------------------------------------------------------------------------------------
// Suggest (`editor/contrib/suggest`): scoring, filtering, sorting and
// snippet expansion are the core's (`suggest.rs`); the shell owns the
// providers, the session state and the widget sync.
// ---------------------------------------------------------------------------------------------------------------

fn completion_items_from_js(value: &JsValue) -> Vec<rustaco_core::suggest::CompletionItemInfo> {
    let array = Array::from(value);
    let mut items = Vec::new();
    for entry in array.iter() {
        let get = |key: &str| Reflect::get(&entry, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED);
        let text = |key: &str| -> Option<Vec<u16>> {
            let v = get(key);
            if v.is_undefined() || v.is_null() {
                None
            } else {
                Some(js_units(&JsString::from(v)))
            }
        };
        items.push(rustaco_core::suggest::CompletionItemInfo {
            label: text("label").unwrap_or_default(),
            filter_text: text("filterText"),
            sort_text: text("sortText"),
            kind: get("kind").as_f64().unwrap_or(0.0) as i32,
            edit_start_column: get("editStartColumn").as_f64().unwrap_or(1.0) as usize,
            position_column: get("positionColumn").as_f64().unwrap_or(1.0) as usize,
            invalid: get("invalid").as_bool().unwrap_or(false),
            distance: get("distance").as_f64().unwrap_or(0.0) as i64,
        });
    }
    items
}

/// The initial order of completion items (`getSuggestionComparator`).
#[wasm_bindgen(js_name = suggestInitialSort)]
pub fn suggest_initial_sort(items: JsValue, snippet_sort_order: i32) -> Vec<usize> {
    let items = completion_items_from_js(&items);
    rustaco_core::suggest::initial_sort(&items, snippet_sort_order)
}

/// Filters and sorts completion items against the line context
/// (`CompletionModel`). Returns `[{index, score, word, matches}]`.
#[wasm_bindgen(js_name = suggestFilter)]
#[allow(clippy::too_many_arguments)]
pub fn suggest_filter(
    items: JsValue,
    leading_line_content: JsString,
    character_count_delta: i32,
    column: usize,
    filter_graceful: bool,
    match_on_word_start_only: bool,
    snippet_suggestions: &str,
) -> JsValue {
    let items = completion_items_from_js(&items);
    let filtered = rustaco_core::suggest::filter_items(
        &items,
        &js_units(&leading_line_content),
        character_count_delta as i64,
        column,
        filter_graceful,
        match_on_word_start_only,
        snippet_suggestions,
    );
    let out = Array::new();
    for item in filtered {
        let object = Object::new();
        let _ = Reflect::set(&object, &"index".into(), &JsValue::from_f64(item.index as f64));
        let _ = Reflect::set(&object, &"score".into(), &JsValue::from_f64(item.score.score as f64));
        let _ = Reflect::set(&object, &"word".into(), &to_js_string(&item.word).into());
        let matches = Array::new();
        for (start, end) in item.score.matches() {
            let pair = Array::new();
            pair.push(&JsValue::from_f64(start as f64));
            pair.push(&JsValue::from_f64(end as f64));
            matches.push(&pair);
        }
        let _ = Reflect::set(&object, &"matches".into(), &matches.into());
        out.push(&object);
    }
    out.into()
}

/// Expands a snippet template (`snippetParser.js`) with the given
/// variables. Returns `{text, placeholders: [{index, ranges, choice}]}`.
#[wasm_bindgen(js_name = expandSnippet)]
pub fn expand_snippet(template: JsString, variables: JsValue) -> JsValue {
    let mut vars = std::collections::HashMap::new();
    if let Ok(entries) = Object::entries(&Object::from(variables)).dyn_into::<Array>() {
        for entry in entries.iter() {
            let pair = Array::from(&entry);
            if let (Some(name), value) = (pair.get(0).as_string(), pair.get(1)) {
                if !value.is_undefined() && !value.is_null() {
                    vars.insert(name, js_units(&JsString::from(value)));
                }
            }
        }
    }
    let expanded = rustaco_core::suggest::expand_snippet(&js_units(&template), &vars);
    let object = Object::new();
    let _ = Reflect::set(&object, &"text".into(), &to_js_string(&expanded.text).into());
    let placeholders = Array::new();
    for placeholder in expanded.placeholders {
        let entry = Object::new();
        let _ = Reflect::set(
            &entry,
            &"index".into(),
            &JsValue::from_f64(placeholder.index as f64),
        );
        let ranges = Array::new();
        for (start, end) in placeholder.ranges {
            let pair = Array::new();
            pair.push(&JsValue::from_f64(start as f64));
            pair.push(&JsValue::from_f64(end as f64));
            ranges.push(&pair);
        }
        let _ = Reflect::set(&entry, &"ranges".into(), &ranges.into());
        let choice = match placeholder.choice {
            Some(options) => {
                let array = Array::new();
                for option in options {
                    array.push(&to_js_string(&option).into());
                }
                array.into()
            }
            None => JsValue::NULL,
        };
        let _ = Reflect::set(&entry, &"choice".into(), &choice);
        placeholders.push(&entry);
    }
    let _ = Reflect::set(&object, &"placeholders".into(), &placeholders.into());
    object.into()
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
    /// Colour id and CSS value, for every registered colour resolved
    /// for the theme (defined colours plus registered defaults).
    colors: Vec<(String, String)>,
    /// The colour ids the theme itself defines (`theme.defines`).
    defined_colors: Vec<String>,
    /// The same colours as RGBA components, for the theming
    /// participants (whose alpha arithmetic needs Monaco's
    /// three-decimal alpha, not the two-decimal CSS form).
    color_rgba: Vec<(String, u8, u8, u8, f64)>,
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
        let color_map = themes
            .effective_color_map()
            .map_err(|e| JsValue::from_str(&e))?;
        let current = themes.current().clone();
        let resolved = current.colors(themes.builtin());
        let colors = resolved
            .iter()
            .map(|(id, color)| (id.clone(), color.css()))
            .collect();
        let color_rgba = resolved
            .iter()
            .map(|(id, color)| (id.clone(), color.r, color.g, color.b, color.a))
            .collect();
        to_js_nulls(&ThemeInfoDto {
            changed,
            name: current.name.clone(),
            id: current.id.clone(),
            base: current.base().to_string(),
            scheme: current.scheme(),
            colors,
            defined_colors: current.defined_color_ids(themes.builtin()),
            color_rgba,
            color_map: color_map
                .iter()
                .map(|color| color.map(|c| c.css()))
                .collect(),
            token_css: rustaco_core::token_theme::generate_tokens_css(&color_map),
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

/// `languages.setColorMap`: the colours by id, or nothing to go back
/// to the theme's. Answers the theme to apply; Monaco fires the
/// theme change either way.
#[wasm_bindgen(js_name = setColorMap)]
pub fn set_color_map(color_map: JsValue) -> Result<JsValue, JsValue> {
    let colors = if color_map.is_null() || color_map.is_undefined() || color_map.is_falsy() {
        None
    } else {
        Some(
            Array::from(&color_map)
                .iter()
                .map(|color| color.as_string().unwrap_or_default())
                .collect(),
        )
    };
    THEMES.with(|themes| themes.borrow_mut().set_color_map(colors));
    theme_info(true)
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
        .map_err(|e| JsValue::from(js_sys::Error::new(&e.to_string())))?;
    Ok(to_js_string(&html))
}

/// Monaco's `tokenizeToString` for markdown code blocks.
#[wasm_bindgen(js_name = tokenizeToString)]
pub fn tokenize_to_string(text: JsString, language_id: &str) -> Result<JsString, JsValue> {
    let units = js_units(&text);
    let has_tokenizer = MONARCH.with(|reg| {
        reg.is_registered(language_id) && reg.has_tokenizer(language_id).unwrap_or(false)
    });
    let theme = if has_tokenizer {
        current_token_theme()?
    } else {
        rustaco_core::token_theme::current_token_theme()
    };
    let html = MONARCH
        .with(|reg| rustaco_core::colorize::tokenize_to_string(reg, &theme, &units, language_id))
        .map_err(|e| JsValue::from(js_sys::Error::new(&e.to_string())))?;
    Ok(to_js_string(&html))
}

// ---------------------------------------------------------------------------------------------------------------
// Hover (`editor/contrib/hover`): option validation, the anchor and
// decoration computation, marker ordering and the markdown subset are
// the core's (`hover.rs`); the shell owns the providers, the
// controller timers and the widget sync.
// ---------------------------------------------------------------------------------------------------------------

fn js_to_json(value: &JsValue) -> Option<serde_json::Value> {
    if value.is_undefined() || value.is_null() {
        return None;
    }
    let text = js_sys::JSON::stringify(value).ok()?;
    serde_json::from_str(&String::from(text)).ok()
}

fn json_to_js(value: &serde_json::Value) -> JsValue {
    js_sys::JSON::parse(&value.to_string()).unwrap_or(JsValue::NULL)
}

/// The `hover` option as Monaco validates it (`EditorHover`).
#[wasm_bindgen(js_name = hoverValidateOptions)]
pub fn hover_validate_options(value: JsValue) -> JsValue {
    let input = js_to_json(&value);
    json_to_js(&rustaco_core::hover::HoverOptions::validate(input.as_ref()).to_json())
}

/// `shouldShowHover` / `isTriggerModifierPressed`.
#[wasm_bindgen(js_name = hoverShouldShow)]
pub fn hover_should_show(
    enabled: &str,
    multi_cursor_modifier: &str,
    ctrl: bool,
    meta: bool,
    alt: bool,
) -> bool {
    rustaco_core::hover::should_show_hover(enabled, multi_cursor_modifier, ctrl, meta, alt)
}

#[wasm_bindgen(js_name = hoverTriggerModifier)]
pub fn hover_trigger_modifier(
    multi_cursor_modifier: &str,
    ctrl: bool,
    meta: bool,
    alt: bool,
) -> bool {
    rustaco_core::hover::is_trigger_modifier_pressed(multi_cursor_modifier, ctrl, meta, alt)
}

fn markdown_flags(support_html: bool, support_theme_icons: bool) -> rustaco_core::hover::MarkdownFlags {
    rustaco_core::hover::MarkdownFlags {
        support_html,
        support_theme_icons,
        trusted_all: false,
    }
}

fn markdown_trust(trusted: &JsValue) -> rustaco_core::hover::MarkdownTrust {
    if trusted.as_bool() == Some(true) {
        return rustaco_core::hover::MarkdownTrust { all: true, commands: vec![] };
    }
    let commands = js_to_json(trusted)
        .and_then(|value| {
            value
                .get("enabledCommands")
                .and_then(|list| list.as_array().cloned())
        })
        .map(|list| {
            list.iter()
                .filter_map(|entry| entry.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    rustaco_core::hover::MarkdownTrust { all: false, commands }
}

/// One markdown string parsed into blocks/inlines (the core subset).
/// Returns `{blocks, hasCode}` as JSON text.
#[wasm_bindgen(js_name = hoverMarkdown)]
pub fn hover_markdown(
    value: JsString,
    trusted: JsValue,
    support_html: bool,
    support_theme_icons: bool,
) -> String {
    let text = String::from(value);
    let blocks = rustaco_core::hover::parse_markdown(
        &text,
        &markdown_flags(support_html, support_theme_icons),
        &markdown_trust(&trusted),
    );
    serde_json::json!({
        "blocks": blocks,
        "hasCode": rustaco_core::hover::markdown_has_code_block(&blocks),
    })
    .to_string()
}

/// The plain text of one markdown string (copy / accessible content).
#[wasm_bindgen(js_name = hoverMarkdownText)]
pub fn hover_markdown_text(
    value: JsString,
    trusted: JsValue,
    support_html: bool,
    support_theme_icons: bool,
) -> String {
    let text = String::from(value);
    rustaco_core::hover::markdown_plain_text(
        &text,
        &markdown_flags(support_html, support_theme_icons),
        &markdown_trust(&trusted),
    )
}

/// `ContentHoverComputer._getLineDecorations` over JSON decorations:
/// returns the indices that contain the anchor.
#[wasm_bindgen(js_name = hoverFilterLineDecorations)]
pub fn hover_filter_line_decorations(
    anchor_start_column: i32,
    anchor_end_column: i32,
    line_number: i32,
    max_column: i32,
    decorations: JsValue,
) -> Vec<usize> {
    let parsed = js_to_json(&decorations).unwrap_or(serde_json::Value::Null);
    let list: Vec<rustaco_core::hover::LineDecoration> = parsed
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| rustaco_core::hover::LineDecoration {
                    start_line: entry["startLineNumber"].as_i64().unwrap_or(1),
                    start_column: entry["startColumn"].as_i64().unwrap_or(1),
                    end_line: entry["endLineNumber"].as_i64().unwrap_or(1),
                    end_column: entry["endColumn"].as_i64().unwrap_or(1),
                    is_whole_line: entry["isWholeLine"].as_bool().unwrap_or(false),
                    show_if_collapsed: entry["showIfCollapsed"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    rustaco_core::hover::filter_line_decorations(
        i64::from(anchor_start_column),
        i64::from(anchor_end_column),
        i64::from(line_number),
        i64::from(max_column),
        &list,
    )
}

/// `MarkerSeverity.compare` order over severities.
#[wasm_bindgen(js_name = hoverMarkerOrder)]
pub fn hover_marker_order(severities: Vec<i32>) -> Vec<usize> {
    let severities: Vec<i64> = severities.into_iter().map(i64::from).collect();
    rustaco_core::hover::marker_severity_order(&severities)
}

/// `RenderedContentHover.computeHoverPositions` over JSON ranges:
/// returns `[showLine, showColumn, secondaryLine, secondaryColumn]`.
#[wasm_bindgen(js_name = hoverComputePositions)]
pub fn hover_compute_positions(
    anchor: JsValue,
    parts: JsValue,
    start_column_boundary: i32,
) -> Vec<i32> {
    let range_of = |value: &serde_json::Value| {
        (
            value["startLineNumber"].as_i64().unwrap_or(1),
            value["startColumn"].as_i64().unwrap_or(1),
            value["endLineNumber"].as_i64().unwrap_or(1),
            value["endColumn"].as_i64().unwrap_or(1),
        )
    };
    let anchor_json = js_to_json(&anchor).unwrap_or(serde_json::Value::Null);
    let parts_json = js_to_json(&parts).unwrap_or(serde_json::Value::Null);
    let part_ranges: Vec<(i64, i64, i64, i64)> = parts_json
        .as_array()
        .map(|entries| entries.iter().map(range_of).collect())
        .unwrap_or_default();
    let force = parts_json
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["forceShowAtRange"].as_bool() == Some(true))
        })
        .map(range_of);
    let (show, secondary) = rustaco_core::hover::compute_hover_positions(
        range_of(&anchor_json),
        &part_ranges,
        force,
        i64::from(start_column_boundary),
    );
    vec![show.0 as i32, show.1 as i32, secondary.0 as i32, secondary.1 as i32]
}

/// `computeDistanceFromPointToRectangle`.
#[wasm_bindgen(js_name = hoverDistanceToRect)]
pub fn hover_distance_to_rect(
    px: f64,
    py: f64,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
) -> f64 {
    rustaco_core::hover::distance_to_rectangle(px, py, left, top, width, height)
}

// ---------------------------------------------------------------------------------------------------------------
// Code actions (`editor/contrib/codeAction`): kind filtering, the
// comparator, documentation choice, command-argument parsing, the
// lightbulb oracle/placement/info and menu grouping are the core's
// (`code_action.rs`); the shell owns the providers, the controller
// state and applying edits/commands, and the widget DOM is the
// view's (`code_action_widget.rs`).
// ---------------------------------------------------------------------------------------------------------------

use rustaco_core::code_action as ca;

fn ca_filter(value: &JsValue) -> ca::Filter {
    ca::Filter::from_json(&js_to_json(value).unwrap_or(serde_json::Value::Null))
}

fn ca_metas(value: &JsValue) -> Vec<ca::ActionMeta> {
    js_to_json(value)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|entries| entries.iter().map(ca::ActionMeta::from_json).collect())
        .unwrap_or_default()
}

/// The indices of the providers that may be asked, given each one's
/// declared `providedCodeActionKinds` (`null` when undeclared).
#[wasm_bindgen(js_name = codeActionProvidersToAsk)]
pub fn code_action_providers_to_ask(filter: JsValue, provided_kinds: JsValue) -> Vec<usize> {
    let filter = ca_filter(&filter);
    let parsed = js_to_json(&provided_kinds).unwrap_or(serde_json::Value::Null);
    let Some(entries) = parsed.as_array() else {
        return Vec::new();
    };
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            let kinds: Option<Vec<String>> = entry.as_array().map(|list| {
                list.iter()
                    .filter_map(|kind| kind.as_str().map(str::to_string))
                    .collect()
            });
            ca::provider_may_be_asked(&filter, kinds.as_deref())
        })
        .map(|(index, _)| index)
        .collect()
}

/// The indices of the actions that pass the filter (`filtersAction`).
#[wasm_bindgen(js_name = codeActionFilterActions)]
pub fn code_action_filter_actions(filter: JsValue, actions: JsValue) -> Vec<usize> {
    let filter = ca_filter(&filter);
    ca_metas(&actions)
        .iter()
        .enumerate()
        .filter(|(_, meta)| {
            ca::filters_action(&filter, meta.kind.as_deref(), meta.is_preferred)
        })
        .map(|(index, _)| index)
        .collect()
}

/// The managed-set order of the actions (`codeActionsComparator`), or
/// the nearby-quick-fix order when `nearby` is set.
#[wasm_bindgen(js_name = codeActionSort)]
pub fn code_action_sort(actions: JsValue, nearby: bool) -> Vec<usize> {
    let metas = ca_metas(&actions);
    if nearby {
        ca::sort_nearby(&metas)
    } else {
        ca::sort_actions(&metas)
    }
}

/// `{hasAutoFix, hasAIFix, allAIFixes}` over the valid actions.
#[wasm_bindgen(js_name = codeActionSetFlags)]
pub fn code_action_set_flags(valid_actions: JsValue) -> JsValue {
    let (has_auto_fix, has_ai_fix, all_ai_fixes) = ca::set_flags(&ca_metas(&valid_actions));
    json_to_js(&serde_json::json!({
        "hasAutoFix": has_auto_fix,
        "hasAIFix": has_ai_fix,
        "allAIFixes": all_ai_fixes,
    }))
}

/// The documentation entry to show for one provider, or -1
/// (`getDocumentationFromProvider`).
#[wasm_bindgen(js_name = codeActionDocumentation)]
pub fn code_action_documentation(
    entry_kinds: JsValue,
    action_kinds: JsValue,
    only: JsValue,
) -> i32 {
    let entries: Vec<String> = js_to_json(&entry_kinds)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|list| {
            list.iter()
                .filter_map(|kind| kind.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let actions: Vec<Option<String>> = js_to_json(&action_kinds)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|list| {
            list.iter()
                .map(|kind| kind.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let only = only.as_string();
    ca::documentation_index(&entries, &actions, only.as_deref())
        .map(|index| index as i32)
        .unwrap_or(-1)
}

/// `CodeActionCommandArgs.fromUser` as `{kind, apply, preferred}`.
#[wasm_bindgen(js_name = codeActionCommandArgs)]
pub fn code_action_command_args(
    user: JsValue,
    default_kind: &str,
    default_apply: &str,
) -> JsValue {
    let user = js_to_json(&user);
    let (kind, apply, preferred) =
        ca::command_args(user.as_ref(), default_kind, default_apply);
    json_to_js(&serde_json::json!({
        "kind": kind,
        "apply": apply,
        "preferred": preferred,
    }))
}

/// Whether the supported-actions context value matches a kind.
#[wasm_bindgen(js_name = codeActionSupportedContains)]
pub fn code_action_supported_contains(supported: &str, kind: &str) -> bool {
    ca::supported_contains(supported, kind)
}

/// The `lightbulb` option as Monaco validates it: `{enabled}`.
#[wasm_bindgen(js_name = codeActionValidateLightbulb)]
pub fn code_action_validate_lightbulb(value: JsValue) -> JsValue {
    let input = js_to_json(&value);
    json_to_js(&serde_json::json!({
        "enabled": ca::validate_lightbulb(input.as_ref()),
    }))
}

/// Whether an auto trigger at this selection asks the providers
/// (the lightbulb oracle's whitespace rule).
#[wasm_bindgen(js_name = codeActionOracleShouldTrigger)]
pub fn code_action_oracle_should_trigger(
    enabled: &str,
    ignore_lightbulb_off: bool,
    selection_empty: bool,
    line: JsString,
    column: i32,
    max_column: i32,
) -> bool {
    ca::oracle_should_trigger(
        enabled,
        ignore_lightbulb_off,
        selection_empty,
        &String::from(line),
        i64::from(column),
        i64::from(max_column),
    )
}

/// `computeIndentLevel` of a line.
#[wasm_bindgen(js_name = codeActionIndentLevel)]
pub fn code_action_indent_level(line: JsString, tab_size: i32) -> i32 {
    ca::compute_indent_level(&String::from(line), i64::from(tab_size)) as i32
}

/// Where the lightbulb goes: `{placement: "hidden"|"gutter"|"content",
/// line, column}` (`LightBulbWidget.update`).
#[wasm_bindgen(js_name = codeActionLightbulbPlacement)]
pub fn code_action_lightbulb_placement(input: JsValue) -> JsValue {
    let parsed = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let number = |key: &str| parsed.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
    let text = |key: &str| parsed.get(key).and_then(serde_json::Value::as_str);
    let flag = |key: &str| parsed.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
    let placement = ca::lightbulb_placement(
        number("lineNumber"),
        number("column"),
        number("lineCount"),
        number("indent"),
        parsed
            .get("spaceWidth")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0),
        text("previousLine"),
        text("currentLine").unwrap_or(""),
        text("nextLine"),
        flag("previousFolded"),
        flag("nextFolded"),
        flag("hasGlyphDecoration"),
    );
    let value = match placement {
        ca::LightBulbPlacement::Hidden => serde_json::json!({ "placement": "hidden" }),
        ca::LightBulbPlacement::Gutter => serde_json::json!({ "placement": "gutter" }),
        ca::LightBulbPlacement::Content { line, column } => {
            serde_json::json!({ "placement": "content", "line": line, "column": column })
        }
    };
    json_to_js(&value)
}

/// `computeLightBulbInfo` as `{icon, title, autoRun}`, or null.
#[wasm_bindgen(js_name = codeActionLightbulbInfo)]
pub fn code_action_lightbulb_info(input: JsValue) -> JsValue {
    let parsed = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let flag = |key: &str| parsed.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
    let text = |key: &str| parsed.get(key).and_then(serde_json::Value::as_str);
    match ca::lightbulb_info(
        parsed
            .get("validCount")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize,
        flag("hasAutoFix"),
        flag("hasAIFix"),
        flag("allAIFixes"),
        text("firstTitle").unwrap_or(""),
        text("preferredKbLabel"),
        text("quickFixKbLabel"),
        flag("forGutter"),
    ) {
        Some(info) => json_to_js(&info),
        None => JsValue::NULL,
    }
}

/// `toMenuItems`: the menu rows for the actions to show.
#[wasm_bindgen(js_name = codeActionMenuItems)]
pub fn code_action_menu_items(actions: JsValue, show_headers: bool) -> JsValue {
    let parsed = js_to_json(&actions).unwrap_or(serde_json::Value::Null);
    let menu_actions: Vec<ca::MenuAction> = parsed
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| ca::MenuAction {
                    title: entry
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    kind: entry
                        .get("kind")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    disabled: entry
                        .get("disabled")
                        .and_then(serde_json::Value::as_str)
                        .filter(|reason| !reason.is_empty())
                        .map(str::to_string),
                    is_ai: entry
                        .get("isAI")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    edit_count: entry
                        .get("editCount")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0) as usize,
                })
                .collect()
        })
        .unwrap_or_default();
    json_to_js(&serde_json::Value::Array(ca::menu_items(
        &menu_actions,
        show_headers,
    )))
}

/// The keybinding label to show beside an action, or null
/// (`CodeActionKeybindingResolver`).
#[wasm_bindgen(js_name = codeActionKeybindingLabel)]
pub fn code_action_keybinding_label(
    candidates: JsValue,
    action_kind: JsValue,
    is_preferred: bool,
) -> JsValue {
    let parsed = js_to_json(&candidates).unwrap_or(serde_json::Value::Null);
    let candidates: Vec<(String, bool, String)> = parsed
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    Some((
                        entry.get("kind")?.as_str()?.to_string(),
                        entry
                            .get("preferred")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        entry.get("label")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    match ca::keybinding_label(&candidates, action_kind.as_string().as_deref(), is_preferred) {
        Some(label) => JsValue::from_str(&label),
        None => JsValue::NULL,
    }
}

/// `{apply, invalidWouldApply}` for a scoped trigger
/// (`tryGetValidActionToApply` and its invalid twin).
#[wasm_bindgen(js_name = codeActionAutoApply)]
pub fn code_action_auto_apply(auto_apply: JsValue, valid_count: i32, all_count: i32) -> JsValue {
    let (apply, invalid) = ca::auto_apply_decision(
        auto_apply.as_string().as_deref(),
        valid_count.max(0) as usize,
        all_count.max(0) as usize,
    );
    json_to_js(&serde_json::json!({ "apply": apply, "invalidWouldApply": invalid }))
}

/// Whether two ranges intersect or touch (the marker filter).
#[wasm_bindgen(js_name = codeActionRangesTouch)]
pub fn code_action_ranges_touch(a: JsValue, b: JsValue) -> bool {
    let quad = |value: &JsValue| {
        let parsed = js_to_json(value).unwrap_or(serde_json::Value::Null);
        let number = |key: &str| parsed.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
        (
            number("startLineNumber"),
            number("startColumn"),
            number("endLineNumber"),
            number("endColumn"),
        )
    };
    ca::ranges_intersecting_or_touching(quad(&a), quad(&b))
}

// ---------------------------------------------------------------------------------------------------------------
// Rename, linked editing and word highlighting
// (`editor/contrib/rename`, `editor/contrib/linkedEditing`,
// `editor/contrib/wordHighlighter`): the skeleton decisions, widget
// geometry, candidate filtering/focus, mirror-sync edits, highlight
// options/merging/navigation and the standalone bulk-edit plan are
// the core's (`rename.rs`); the shell owns the providers and the
// controller state, and the widget DOM is the view's
// (`rename_widget.rs`).
// ---------------------------------------------------------------------------------------------------------------

use rustaco_core::rename as rn;

fn rn_range(value: &JsValue) -> rn::Range4 {
    let parsed = js_to_json(value).unwrap_or(serde_json::Value::Null);
    let number = |key: &str| parsed.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
    [
        number("startLineNumber"),
        number("startColumn"),
        number("endLineNumber"),
        number("endColumn"),
    ]
}

fn rn_strings(value: &JsValue) -> Vec<String> {
    js_to_json(value)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `{action: "continue" | "reject" | "location", reason}` for one
/// `resolveRenameLocation` answer.
#[wasm_bindgen(js_name = renameResolveStep)]
pub fn rename_resolve_step(result: JsValue) -> JsValue {
    let parsed = js_to_json(&result).unwrap_or(serde_json::Value::Null);
    let (action, reason) = match rn::resolve_step(&parsed) {
        rn::ResolveStep::Continue => ("continue", None),
        rn::ResolveStep::Reject(reason) => ("reject", Some(reason)),
        rn::ResolveStep::Location => ("location", None),
    };
    json_to_js(&serde_json::json!({ "action": action, "reason": reason }))
}

/// `{action: "next" | "edit", reason}` for one `provideRenameEdits`
/// answer.
#[wasm_bindgen(js_name = renameProvideStep)]
pub fn rename_provide_step(result: JsValue) -> JsValue {
    let parsed = js_to_json(&result).unwrap_or(serde_json::Value::Null);
    let (action, reason) = match rn::provide_step(&parsed) {
        rn::ProvideStep::Next(reason) => ("next", Some(reason)),
        rn::ProvideStep::Edit => ("edit", None),
    };
    json_to_js(&serde_json::json!({ "action": action, "reason": reason }))
}

/// The word-fallback rename location (`{range, text, rejectReason}`).
#[wasm_bindgen(js_name = renameFallbackLocation)]
pub fn rename_fallback_location(
    line: i32,
    column: i32,
    word: JsValue,
    rejects: JsValue,
) -> JsValue {
    let parsed = js_to_json(&word);
    let word = parsed.as_ref().and_then(|word| {
        Some((
            word.get("startColumn")?.as_i64()?,
            word.get("endColumn")?.as_i64()?,
            word.get("word")?.as_str()?,
        ))
    });
    json_to_js(&rn::fallback_location(
        i64::from(line),
        i64::from(column),
        word,
        &rn_strings(&rejects),
    ))
}

/// The exhausted-providers rename answer.
#[wasm_bindgen(js_name = renameExhaustedEdits)]
pub fn rename_exhausted_edits(rejects: JsValue) -> JsValue {
    json_to_js(&rn::exhausted_edits(&rn_strings(&rejects)))
}

/// Whether accepting `new_name` cancels instead (same or blank).
#[wasm_bindgen(js_name = renameAcceptCancels)]
pub fn rename_accept_cancels(current_name: &str, new_name: &str) -> bool {
    rn::accept_cancels(current_name, new_name)
}

/// `{start, end, size, labelFontSize}` for the rename input.
#[wasm_bindgen(js_name = renameInputGeometry)]
pub fn rename_input_geometry(
    range: JsValue,
    current_name: &str,
    selection: JsValue,
    font_size: f64,
) -> JsValue {
    let range = rn_range(&range);
    let (start, end) = rn::input_selection(range, current_name, rn_range(&selection));
    json_to_js(&serde_json::json!({
        "start": start,
        "end": end,
        "size": rn::input_size(range),
        "labelFontSize": rn::label_font_size(font_size),
    }))
}

/// The content-widget position preference `[first, second]`.
#[wasm_bindgen(js_name = renamePositionPreference)]
pub fn rename_position_preference(px_below: f64, line_height: f64) -> Vec<i32> {
    rn::position_preference(px_below, line_height)
        .iter()
        .map(|value| *value as i32)
        .collect()
}

/// The candidate indices kept by `_updateRenameCandidates`.
#[wasm_bindgen(js_name = renameFilterCandidates)]
pub fn rename_filter_candidates(
    names: JsValue,
    input_value: &str,
    current_name: &str,
    already: JsValue,
) -> Vec<usize> {
    rn::filter_candidates(
        &rn_strings(&names),
        input_value,
        current_name,
        &rn_strings(&already),
    )
}

/// `{focus, restore}` for stepping through the candidates.
#[wasm_bindgen(js_name = renameCandidateFocus)]
pub fn rename_candidate_focus(focused: i32, count: i32, next: bool) -> JsValue {
    let (focus, restore) =
        rn::candidate_focus(i64::from(focused), i64::from(count), next);
    json_to_js(&serde_json::json!({ "focus": focus, "restore": restore }))
}

/// `{height, width}` of the candidate list.
#[wasm_bindgen(js_name = renameCandidateListSize)]
pub fn rename_candidate_list_size(
    names: JsValue,
    available_height: f64,
    line_height: f64,
    minimum_width: f64,
    typical_halfwidth: f64,
) -> JsValue {
    let names = rn_strings(&names);
    let lengths: Vec<i64> = names
        .iter()
        .map(|name| name.encode_utf16().count() as i64)
        .collect();
    json_to_js(&serde_json::json!({
        "height": rn::candidate_list_height(names.len() as i64, available_height, line_height),
        "width": rn::candidate_list_width(&lengths, minimum_width, typical_halfwidth),
    }))
}

/// The reference range index for linked editing, or -1.
#[wasm_bindgen(js_name = linkedReferenceIndex)]
pub fn linked_reference_index(ranges: JsValue, line: i32, column: i32) -> i32 {
    let parsed = js_to_json(&ranges).unwrap_or(serde_json::Value::Null);
    let ranges: Vec<rn::Range4> = parsed
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    let number = |key: &str| {
                        entry.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0)
                    };
                    [
                        number("startLineNumber"),
                        number("startColumn"),
                        number("endLineNumber"),
                        number("endColumn"),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    rn::linked_reference_index(&ranges, i64::from(line), i64::from(column)) as i32
}

/// `{clear, edits}` mirroring the reference value into the mirrors
/// (`[{range, value}]`).
#[wasm_bindgen(js_name = linkedSyncEdits)]
pub fn linked_sync_edits(
    reference_range: JsValue,
    reference_value: &str,
    word_pattern_ok: bool,
    mirrors: JsValue,
) -> JsValue {
    let parsed = js_to_json(&mirrors).unwrap_or(serde_json::Value::Null);
    let mirrors: Vec<(rn::Range4, String)> = parsed
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    let range = entry.get("range").cloned().unwrap_or(serde_json::Value::Null);
                    let number = |key: &str| {
                        range.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0)
                    };
                    (
                        [
                            number("startLineNumber"),
                            number("startColumn"),
                            number("endLineNumber"),
                            number("endColumn"),
                        ],
                        entry
                            .get("value")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    json_to_js(&rn::linked_sync_edits(
        rn_range(&reference_range),
        reference_value,
        word_pattern_ok,
        &mirrors,
    ))
}

/// The decoration options for a document highlight kind.
#[wasm_bindgen(js_name = highlightDecorationOptions)]
pub fn highlight_decoration_options(kind: i32) -> JsValue {
    json_to_js(&rn::highlight_options(i64::from(kind)))
}

/// Provider highlight results merged (`mergeHighlights`).
#[wasm_bindgen(js_name = mergeHighlights)]
pub fn merge_highlights(results: JsValue) -> JsValue {
    let parsed = js_to_json(&results).unwrap_or(serde_json::Value::Null);
    json_to_js(&rn::merge_highlights(&parsed))
}

/// Whether the selection may start an occurrence query.
#[wasm_bindgen(js_name = occurrenceQueryValid)]
pub fn occurrence_query_valid(selection: JsValue, word: JsValue) -> bool {
    let parsed = js_to_json(&word);
    let word = parsed.as_ref().and_then(|word| {
        Some((
            word.get("startColumn")?.as_i64()?,
            word.get("endColumn")?.as_i64()?,
        ))
    });
    rn::occurrence_query_valid(rn_range(&selection), word)
}

/// The next/previous highlight index, or -1.
#[wasm_bindgen(js_name = highlightMove)]
pub fn highlight_move(ranges: JsValue, line: i32, column: i32, next: bool) -> i32 {
    let parsed = js_to_json(&ranges).unwrap_or(serde_json::Value::Null);
    let ranges: Vec<rn::Range4> = parsed
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    let number = |key: &str| {
                        entry.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0)
                    };
                    [
                        number("startLineNumber"),
                        number("startColumn"),
                        number("endLineNumber"),
                        number("endColumn"),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    rn::highlight_move(&ranges, i64::from(line), i64::from(column), next) as i32
}

/// The standalone bulk-edit validation and grouping plan.
#[wasm_bindgen(js_name = bulkEditPlan)]
pub fn bulk_edit_plan(entries: JsValue) -> JsValue {
    let parsed = js_to_json(&entries).unwrap_or(serde_json::Value::Null);
    let entries: Vec<rn::BulkEditEntry> = parsed
        .as_array()
        .map(|list| {
            list.iter()
                .map(|entry| rn::BulkEditEntry {
                    resource: entry
                        .get("resource")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    is_text_edit: entry
                        .get("isTextEdit")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    is_file_edit: entry
                        .get("isFileEdit")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    model_found: entry
                        .get("modelFound")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    version_id: entry.get("versionId").and_then(serde_json::Value::as_i64),
                    model_version_id: entry
                        .get("modelVersionId")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default();
    json_to_js(&rn::bulk_edit_plan(&entries))
}

// ---------------------------------------------------------------------------------------------------------------
// Formatting (`editor/contrib/format`): provider ordering, range
// merging, the minimal-edits computation and the format-on-type
// rules are the core's (`format.rs`); the shell owns the providers,
// the asynchronous calls and applying the edits.
// ---------------------------------------------------------------------------------------------------------------

use rustaco_core::format as fmt;

fn fmt_ranges(value: &JsValue) -> Vec<fmt::Range4> {
    js_to_json(value)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|entries| entries.iter().map(fmt::range4).collect())
        .unwrap_or_default()
}

/// The registry order and scores for entries `{selector, time}` and
/// a candidate `{scheme, fsPath, language, synchronized}`.
#[wasm_bindgen(js_name = formatOrderEntries)]
pub fn format_order_entries(entries: JsValue, candidate: JsValue) -> JsValue {
    crate::languages::selector_order_entries(entries, candidate)
}

/// `getRealAndSyntheticDocumentFormattersOrdered` over the ordered
/// document and range formatters (`{extensionId}` each): `[kind,
/// index]` pairs, kind 0 document and 1 range.
#[wasm_bindgen(js_name = formatDocumentOrder)]
pub fn format_document_order(document: JsValue, range: JsValue) -> JsValue {
    let list = |value: &JsValue| {
        js_to_json(value)
            .and_then(|parsed| parsed.as_array().cloned())
            .unwrap_or_default()
    };
    let order = fmt::document_formatter_order(&list(&document), &list(&range));
    json_to_js(&serde_json::json!(order
        .into_iter()
        .map(|(kind, index)| serde_json::json!([kind, index]))
        .collect::<Vec<_>>()))
}

/// The ranges a selection formatting asks about, from entries
/// `{range, lineMaxColumn}`.
#[wasm_bindgen(js_name = formatSelectionRanges)]
pub fn format_selection_ranges(entries: JsValue) -> JsValue {
    let parsed = js_to_json(&entries)
        .and_then(|parsed| parsed.as_array().cloned())
        .unwrap_or_default();
    let entries: Vec<(fmt::Range4, i64)> = parsed
        .iter()
        .map(|entry| {
            (
                entry.get("range").map(fmt::range4).unwrap_or([0; 4]),
                entry
                    .get("lineMaxColumn")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(1),
            )
        })
        .collect();
    json_to_js(&serde_json::json!(fmt::selection_ranges(&entries)
        .into_iter()
        .map(fmt::range_json)
        .collect::<Vec<_>>()))
}

/// Ranges sorted and merged where they intersect or touch.
#[wasm_bindgen(js_name = formatMergeRanges)]
pub fn format_merge_ranges(ranges: JsValue) -> JsValue {
    json_to_js(&serde_json::json!(fmt::merge_ranges(&fmt_ranges(&ranges))
        .into_iter()
        .map(fmt::range_json)
        .collect::<Vec<_>>()))
}

/// The first pair of ranges whose edits intersect, as
/// `{i, j, range}`, or null.
#[wasm_bindgen(js_name = formatIntersectingPair)]
pub fn format_intersecting_pair(ranges: JsValue, edits: JsValue) -> JsValue {
    let ranges = fmt_ranges(&ranges);
    let edits: Vec<Vec<fmt::Range4>> = js_to_json(&edits)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|lists| {
            lists
                .iter()
                .map(|list| {
                    list.as_array()
                        .map(|entries| entries.iter().map(fmt::range4).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    match fmt::first_intersecting_pair(&ranges, &edits) {
        Some((i, j, range)) => {
            json_to_js(&serde_json::json!({ "i": i, "j": j, "range": fmt::range_json(range) }))
        }
        None => JsValue::NULL,
    }
}

/// `FormattingEdit._handleEolEdits`: `{eol, edits}`.
#[wasm_bindgen(js_name = formatEditPlan)]
pub fn format_edit_plan(edits: JsValue) -> JsValue {
    let edits = js_to_json(&edits)
        .and_then(|parsed| parsed.as_array().cloned())
        .unwrap_or_default();
    json_to_js(&fmt::edit_plan(&edits))
}

/// The format-on-type trigger character for typed text, or null.
#[wasm_bindgen(js_name = formatOnTypeTrigger)]
pub fn format_on_type_trigger(trigger_characters: JsValue, text: JsValue) -> JsValue {
    let triggers: Vec<Vec<u16>> = Array::from(&trigger_characters)
        .iter()
        .map(|entry| js_text_units(&entry))
        .collect();
    match fmt::on_type_trigger(&triggers, &js_text_units(&text)) {
        Some(unit) => to_js_string(&[unit]).into(),
        None => JsValue::NULL,
    }
}

/// Whether a content change cancels a pending format-on-type.
#[wasm_bindgen(js_name = formatOnTypeCancels)]
pub fn format_on_type_cancels(
    change_end_lines: JsValue,
    is_flush: bool,
    position_line: i32,
) -> bool {
    let lines: Vec<i64> = js_to_json(&change_end_lines)
        .and_then(|parsed| parsed.as_array().cloned())
        .map(|entries| {
            entries
                .iter()
                .filter_map(serde_json::Value::as_i64)
                .collect()
        })
        .unwrap_or_default();
    fmt::on_type_cancels(&lines, is_flush, i64::from(position_line))
}

/// The editor worker's `computeMoreMinimalEdits` over the model
/// text (joined with `eol`) and the provider's edits. Text crosses
/// as code units, so lone surrogates survive.
#[wasm_bindgen(js_name = formatMinimalEdits)]
pub fn format_minimal_edits(model_text: JsValue, eol: JsValue, edits: JsValue) -> JsValue {
    let model = js_text_units(&model_text);
    let eol = js_text_units(&eol);
    let number = |object: &JsValue, key: &str| -> Option<i64> {
        Reflect::get(object, &JsValue::from_str(key))
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| value as i64)
    };
    let edits: Vec<fmt::WorkerEdit> = Array::from(&edits)
        .iter()
        .map(|edit| {
            let range = Reflect::get(&edit, &JsValue::from_str("range"))
                .ok()
                .filter(|range| !range.is_null() && !range.is_undefined())
                .map(|range| {
                    [
                        number(&range, "startLineNumber").unwrap_or(0),
                        number(&range, "startColumn").unwrap_or(0),
                        number(&range, "endLineNumber").unwrap_or(0),
                        number(&range, "endColumn").unwrap_or(0),
                    ]
                });
            let text = Reflect::get(&edit, &JsValue::from_str("text"))
                .ok()
                .filter(|text| text.is_string())
                .map(|text| js_units(&JsString::from(text)));
            fmt::WorkerEdit {
                range,
                text,
                eol: number(&edit, "eol"),
            }
        })
        .collect();
    let result = fmt::minimal_edits(&model, &eol, edits);
    let array = Array::new();
    for edit in result {
        let object = Object::new();
        if let Some(range) = edit.range {
            let range_object = Object::new();
            for (key, value) in [
                ("startLineNumber", range[0]),
                ("startColumn", range[1]),
                ("endLineNumber", range[2]),
                ("endColumn", range[3]),
            ] {
                let _ = Reflect::set(
                    &range_object,
                    &JsValue::from_str(key),
                    &JsValue::from_f64(value as f64),
                );
            }
            let _ = Reflect::set(&object, &JsValue::from_str("range"), &range_object);
        }
        if let Some(text) = edit.text {
            let _ = Reflect::set(
                &object,
                &JsValue::from_str("text"),
                &to_js_string(&text),
            );
        }
        if let Some(eol) = edit.eol {
            let _ = Reflect::set(
                &object,
                &JsValue::from_str("eol"),
                &JsValue::from_f64(eol as f64),
            );
        }
        array.push(&object);
    }
    array.into()
}

// ---------------------------------------------------------------------------------------------------------------
// Go to definition/declaration/type definition/implementation,
// references, peek and document symbols (`editor/contrib/gotoSymbol`,
// `peekView`, `documentSymbols`): the references model, the
// navigation decision, the outline model and the quick-outline
// picks are the core's (`goto.rs`); the shell owns the providers,
// the asynchronous calls, opening editors and the widget state.
// ---------------------------------------------------------------------------------------------------------------

use rustaco_core::goto as gt;

fn gt_list(value: &JsValue) -> Vec<serde_json::Value> {
    js_to_json(value)
        .and_then(|parsed| parsed.as_array().cloned())
        .unwrap_or_default()
}

fn gt_refs(value: &JsValue) -> Vec<(String, gt::Range4)> {
    gt_list(value)
        .iter()
        .map(|reference| {
            (
                reference
                    .get("uri")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                gt::range4(reference.get("range").unwrap_or(&serde_json::Value::Null)),
            )
        })
        .collect()
}

/// The validated `gotoLocation` option.
#[wasm_bindgen(js_name = gotoValidateOptions)]
pub fn goto_validate_options(input: JsValue) -> JsValue {
    let input = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    json_to_js(&gt::validate_goto_location(&input))
}

/// `{preference, alternative}` of one navigation kind in a
/// validated option.
#[wasm_bindgen(js_name = gotoPreference)]
pub fn goto_preference(options: JsValue, kind: JsValue) -> JsValue {
    let options = js_to_json(&options).unwrap_or(serde_json::Value::Null);
    let kind = kind.as_string().unwrap_or_default();
    let (preference, alternative) = gt::preference_for(&options, &kind);
    json_to_js(&serde_json::json!({ "preference": preference, "alternative": alternative }))
}

/// Whether a location link survives the internal-scheme filter.
#[wasm_bindgen(js_name = gotoIncludeLocation)]
pub fn goto_include_location(source_scheme: JsValue, scheme: JsValue) -> JsValue {
    JsValue::from_bool(gt::should_include_location(
        &source_scheme.as_string().unwrap_or_default(),
        &scheme.as_string().unwrap_or_default(),
    ))
}

/// The compact-references re-ask rules.
#[wasm_bindgen(js_name = gotoCompact)]
pub fn goto_compact(compact: JsValue, count: JsValue, count_without: JsValue) -> JsValue {
    let count = count.as_f64().unwrap_or(0.0) as usize;
    let count_without = count_without.as_f64().map(|count| count as usize);
    json_to_js(&serde_json::json!({
        "askAgain": gt::compact_asks_again(compact.as_bool().unwrap_or(false), count),
        "keepWithout": gt::compact_keeps_without_declaration(count_without),
    }))
}

/// The peek title of one navigation kind.
#[wasm_bindgen(js_name = gotoTitle)]
pub fn goto_title(kind: JsValue) -> JsValue {
    JsValue::from_str(gt::title_for(&kind.as_string().unwrap_or_default()))
}

/// The no-result message of one navigation kind; `word` may be null.
#[wasm_bindgen(js_name = gotoNoResultMessage)]
pub fn goto_no_result_message(kind: JsValue, word: JsValue) -> JsValue {
    let word = word.as_string();
    JsValue::from_str(&gt::no_result_message(
        &kind.as_string().unwrap_or_default(),
        word.as_deref(),
    ))
}

/// What a finished navigation does: `message`, `alternative`,
/// `peek`, `gotoAndPeek` or `goto`.
#[wasm_bindgen(js_name = gotoDecision)]
pub fn goto_decision(input: JsValue) -> JsValue {
    let input = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let flag = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    JsValue::from_str(gt::goto_decision(
        input
            .get("count")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize,
        flag("openInPeek"),
        input
            .get("preference")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("peek"),
        flag("atResult"),
        flag("hasAlternative"),
    ))
}

/// The references model of a link list (see `goto.rs`).
#[wasm_bindgen(js_name = gotoReferencesModel)]
pub fn goto_references_model(links: JsValue) -> JsValue {
    json_to_js(&gt::references_model(&gt_list(&links)))
}

/// The nearest reference to a position, or null.
#[wasm_bindgen(js_name = gotoNearestReference)]
pub fn goto_nearest_reference(
    references: JsValue,
    uri: JsValue,
    line: JsValue,
    column: JsValue,
) -> JsValue {
    match gt::nearest_reference(
        &gt_refs(&references),
        &uri.as_string().unwrap_or_default(),
        line.as_f64().unwrap_or(0.0) as i64,
        column.as_f64().unwrap_or(0.0) as i64,
    ) {
        Some(index) => JsValue::from_f64(index as f64),
        None => JsValue::NULL,
    }
}

/// The reference containing a position, or null.
#[wasm_bindgen(js_name = gotoReferenceAt)]
pub fn goto_reference_at(
    references: JsValue,
    uri: JsValue,
    line: JsValue,
    column: JsValue,
) -> JsValue {
    match gt::reference_at(
        &gt_refs(&references),
        &uri.as_string().unwrap_or_default(),
        line.as_f64().unwrap_or(0.0) as i64,
        column.as_f64().unwrap_or(0.0) as i64,
    ) {
        Some(index) => JsValue::from_f64(index as f64),
        None => JsValue::NULL,
    }
}

/// The next/previous reference across the group structure, or null.
#[wasm_bindgen(js_name = gotoNextReference)]
pub fn goto_next_reference(groups: JsValue, reference: JsValue, next: JsValue) -> JsValue {
    let groups: Vec<Vec<usize>> = gt_list(&groups)
        .iter()
        .map(|group| {
            group
                .as_array()
                .map(|children| {
                    children
                        .iter()
                        .filter_map(|child| child.as_u64().map(|child| child as usize))
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    match gt::next_or_previous_reference(
        &groups,
        reference.as_f64().unwrap_or(0.0) as usize,
        next.as_bool().unwrap_or(true),
    ) {
        Some(index) => JsValue::from_f64(index as f64),
        None => JsValue::NULL,
    }
}

/// `basename`/`dirname` of a resource path.
#[wasm_bindgen(js_name = gotoResourceNames)]
pub fn goto_resource_names(path: JsValue, authority: JsValue) -> JsValue {
    let path = path.as_string().unwrap_or_default();
    let authority = authority.as_string().unwrap_or_default();
    json_to_js(&serde_json::json!({
        "basename": gt::basename(&path, &authority),
        "dirname": gt::dirname_path(&path),
    }))
}

/// The aria message of a file group.
#[wasm_bindgen(js_name = gotoFileAria)]
pub fn goto_file_aria(count: JsValue, base: JsValue, fs_path: JsValue) -> JsValue {
    JsValue::from_str(&gt::file_aria_message(
        count.as_f64().unwrap_or(0.0) as usize,
        &base.as_string().unwrap_or_default(),
        &fs_path.as_string().unwrap_or_default(),
    ))
}

/// The aria message of one reference; `preview` may be null.
#[wasm_bindgen(js_name = gotoReferenceAria)]
pub fn goto_reference_aria(preview: JsValue, base: JsValue, range: JsValue) -> JsValue {
    let preview = preview.as_string();
    let range = gt::range4(
        &js_to_json(&range).unwrap_or(serde_json::Value::Null),
    );
    JsValue::from_str(&gt::reference_aria_message(
        preview.as_deref(),
        &base.as_string().unwrap_or_default(),
        range,
    ))
}

/// The one-line preview of a reference from its three text pieces.
#[wasm_bindgen(js_name = gotoPreviewText)]
pub fn goto_preview_text(before: JsValue, inside: JsValue, after: JsValue) -> JsValue {
    json_to_js(&gt::preview_text(
        &before.as_string().unwrap_or_default(),
        &inside.as_string().unwrap_or_default(),
        &after.as_string().unwrap_or_default(),
    ))
}

/// The peek-less navigation status message.
#[wasm_bindgen(js_name = gotoSymbolMessage)]
pub fn goto_symbol_message(index: JsValue, count: JsValue, label: JsValue) -> JsValue {
    let label = label.as_string();
    JsValue::from_str(&gt::symbol_navigation_message(
        index.as_f64().unwrap_or(0.0) as usize,
        count.as_f64().unwrap_or(0.0) as usize,
        label.as_deref(),
    ))
}

/// Whether peek-less navigation resets at a position.
#[wasm_bindgen(js_name = gotoSymbolResets)]
pub fn goto_symbol_resets(
    references: JsValue,
    uri: JsValue,
    line: JsValue,
    column: JsValue,
) -> JsValue {
    JsValue::from_bool(gt::symbol_navigation_resets(
        &gt_refs(&references),
        &uri.as_string().unwrap_or_default(),
        line.as_f64().unwrap_or(0.0) as i64,
        column.as_f64().unwrap_or(0.0) as i64,
    ))
}

/// The definition-link decoration range from the word range and the
/// results' origin ranges (nulls allowed).
#[wasm_bindgen(js_name = gotoLinkRange)]
pub fn goto_link_range(word_range: JsValue, origins: JsValue) -> JsValue {
    let word_range = gt::range4(
        &js_to_json(&word_range).unwrap_or(serde_json::Value::Null),
    );
    let origins: Vec<Option<gt::Range4>> = gt_list(&origins)
        .iter()
        .map(|origin| {
            if origin.is_object() {
                Some(gt::range4(origin))
            } else {
                None
            }
        })
        .collect();
    json_to_js(&gt::range_json(gt::link_range(word_range, &origins)))
}

/// The multi-result definition-link hover text.
#[wasm_bindgen(js_name = gotoLinkHoverText)]
pub fn goto_link_hover_text(count: JsValue) -> JsValue {
    JsValue::from_str(&gt::link_hover_text(
        count.as_f64().unwrap_or(0.0) as usize,
    ))
}

/// The definition source preview range by indentation.
#[wasm_bindgen(js_name = gotoPreviewRange)]
pub fn goto_preview_range(start_line: JsValue, line_count: JsValue, indents: JsValue) -> JsValue {
    let indents: Vec<i64> = gt_list(&indents)
        .iter()
        .filter_map(|indent| indent.as_i64())
        .collect();
    json_to_js(&gt::range_json(gt::preview_range_by_indentation(
        start_line.as_f64().unwrap_or(1.0) as i64,
        line_count.as_f64().unwrap_or(1.0) as i64,
        &indents,
    )))
}

/// The definition source preview text with its indentation stripped.
#[wasm_bindgen(js_name = gotoStripPreview)]
pub fn goto_strip_preview(value: JsValue, start_indent: JsValue, indents: JsValue) -> JsValue {
    let indents: Vec<i64> = gt_list(&indents)
        .iter()
        .filter_map(|indent| indent.as_i64())
        .collect();
    JsValue::from_str(&gt::strip_preview_indentation(
        &value.as_string().unwrap_or_default(),
        start_indent.as_f64().unwrap_or(1.0) as i64,
        &indents,
    ))
}

/// Whether the definition-link gesture is enabled.
#[wasm_bindgen(js_name = gotoLinkEnabled)]
pub fn goto_link_enabled(input: JsValue) -> JsValue {
    let input = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let flag = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    JsValue::from_bool(gt::link_enabled(
        flag("hasModel"),
        flag("isLeftClick"),
        flag("isNoneOrSingleMouseDown"),
        flag("targetIsContentText"),
        flag("hasTriggerModifier"),
        flag("triggerKey"),
        flag("hasProvider"),
    ))
}

/// The outline model of `{displayName, symbols}` provider results.
#[wasm_bindgen(js_name = gotoOutlineModel)]
pub fn goto_outline_model(providers: JsValue) -> JsValue {
    json_to_js(&gt::outline_model(&gt_list(&providers)))
}

/// The name, aria word and codicon of a `SymbolKind`.
#[wasm_bindgen(js_name = gotoSymbolKindInfo)]
pub fn goto_symbol_kind_info(kind: JsValue) -> JsValue {
    json_to_js(&gt::symbol_kind_info(
        kind.as_f64().unwrap_or(0.0) as i64,
    ))
}

/// The quick-outline picks for a query over the flattened symbols.
#[wasm_bindgen(js_name = gotoSymbolPicks)]
pub fn goto_symbol_picks(symbols: JsValue, query: JsValue) -> JsValue {
    json_to_js(&gt::symbol_picks(
        &gt_list(&symbols),
        &query.as_string().unwrap_or_default(),
    ))
}

/// The label shown instead of quick-outline symbols, or null.
#[wasm_bindgen(js_name = gotoOutlineLabel)]
pub fn goto_outline_label(query: JsValue, has_provider: JsValue, has_editor: JsValue) -> JsValue {
    match gt::outline_label(
        &query.as_string().unwrap_or_default(),
        has_provider.as_bool().unwrap_or(false),
        has_editor.as_bool().unwrap_or(false),
    ) {
        Some(label) => JsValue::from_str(label),
        None => JsValue::NULL,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Quick access (`platform/quickinput` and the standalone providers):
// the provider registry, go-to line/offset parsing, quick-pick
// filtering/sorting, command palette picks, indentation picks,
// find go-to-match, focus navigation and keybinding labels are
// the core's (`quick_access.rs`); the widget DOM is the view's
// (`goto_widget.rs`) and the controller glue is the shell's.
// ---------------------------------------------------------------------------------------------------------------

use rustaco_core::quick_access as qa;

fn qa_str(value: &JsValue) -> String {
    value.as_string().unwrap_or_default()
}

fn qa_i64(value: &JsValue) -> i64 {
    value.as_f64().unwrap_or(0.0) as i64
}

/// The quick-access provider for a picker value.
#[wasm_bindgen(js_name = quickAccessProvider)]
pub fn quick_access_provider(value: JsValue) -> JsValue {
    json_to_js(&qa::provider_for_value(&qa_str(&value)))
}

/// The help provider's picks.
#[wasm_bindgen(js_name = quickAccessHelpPicks)]
pub fn quick_access_help_picks() -> JsValue {
    json_to_js(&qa::help_picks())
}

/// `parsePosition`, first phase.
#[wasm_bindgen(js_name = quickAccessGotoParse)]
pub fn quick_access_goto_parse(
    value: JsValue,
    line_count: JsValue,
    value_length: JsValue,
    zero_based: JsValue,
) -> JsValue {
    json_to_js(&qa::goto_line_parse(
        &qa_str(&value),
        qa_i64(&line_count),
        qa_i64(&value_length),
        zero_based.as_bool().unwrap_or(false),
    ))
}

/// `parsePosition`'s line form, second phase.
#[wasm_bindgen(js_name = quickAccessGotoColumn)]
pub fn quick_access_goto_column(input: JsValue) -> JsValue {
    let input = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let get = |key: &str| input.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
    json_to_js(&qa::goto_line_column(
        get("lineNumber"),
        input.get("columnPart").and_then(serde_json::Value::as_str),
        input
            .get("hasColumnPart")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        input
            .get("lineContent")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        get("maxColumn"),
        get("tabSize"),
    ))
}

/// The visible column of a model column on a line.
#[wasm_bindgen(js_name = quickAccessVisibleColumn)]
pub fn quick_access_visible_column(line: JsValue, column: JsValue, tab_size: JsValue) -> JsValue {
    JsValue::from_f64(qa::visible_column_from_column(
        &qa_str(&line),
        qa_i64(&column),
        qa_i64(&tab_size),
    ) as f64)
}

/// The offset form's label.
#[wasm_bindgen(js_name = quickAccessGotoOffsetLabel)]
pub fn quick_access_goto_offset_label(line: JsValue, visible_column: JsValue) -> JsValue {
    JsValue::from_str(&qa::goto_offset_label(qa_i64(&line), qa_i64(&visible_column)))
}

/// `QuickInputList.filter` over `{label, description, detail,
/// type, alwaysShow}` items.
#[wasm_bindgen(js_name = quickAccessFilterPicks)]
pub fn quick_access_filter_picks(items: JsValue, input: JsValue) -> JsValue {
    let input = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let flag = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    json_to_js(&qa::filter_picks(
        &gt_list(&items),
        input
            .get("query")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        flag("matchOnLabel"),
        flag("matchOnDescription"),
        flag("matchOnDetail"),
        flag("sortByLabel"),
    ))
}

/// The command palette picks.
#[wasm_bindgen(js_name = quickAccessCommandPicks)]
pub fn quick_access_command_picks(
    commands: JsValue,
    filter: JsValue,
    history: JsValue,
) -> JsValue {
    json_to_js(&qa::command_picks(
        &gt_list(&commands),
        &qa_str(&filter),
        &gt_list(&history),
    ))
}

/// The indentation tab-size picks.
#[wasm_bindgen(js_name = quickAccessIndentationPicks)]
pub fn quick_access_indentation_picks(creation: JsValue, model: JsValue) -> JsValue {
    json_to_js(&qa::indentation_picks(qa_i64(&creation), qa_i64(&model)))
}

/// The find go-to-match index, or null.
#[wasm_bindgen(js_name = quickAccessFindMatchIndex)]
pub fn quick_access_find_match_index(value: JsValue, count: JsValue) -> JsValue {
    match qa::find_match_index(&qa_str(&value), qa_i64(&count)) {
        Some(index) => JsValue::from_f64(index as f64),
        None => JsValue::NULL,
    }
}

/// List focus navigation.
#[wasm_bindgen(js_name = quickAccessFocusIndex)]
pub fn quick_access_focus_index(input: JsValue) -> JsValue {
    let input = js_to_json(&input).unwrap_or(serde_json::Value::Null);
    let separators: Vec<bool> = input
        .get("separators")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .map(|value| value.as_bool().unwrap_or(false))
                .collect()
        })
        .unwrap_or_default();
    JsValue::from_f64(qa::focus_index(
        input
            .get("count")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize,
        input
            .get("active")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(-1),
        input
            .get("what")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        &separators,
        input
            .get("pageSize")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(10) as usize,
    ) as f64)
}

/// A keybinding's label parts, or null.
#[wasm_bindgen(js_name = quickAccessKeybindingLabel)]
pub fn quick_access_keybinding_label(binding: JsValue, is_mac: JsValue) -> JsValue {
    json_to_js(&qa::keybinding_label(
        binding.as_f64().unwrap_or(0.0) as u32,
        is_mac.as_bool().unwrap_or(false),
    ))
}

// ---------------------------------------------------------------------------------------------------------------
// Parameter hints, inlay hints and code lens (`editor/contrib/parameterHints`,
// `editor/contrib/inlayHints`, `editor/contrib/codelens`): option validation, the
// trigger merging and signature cycling, the widget render plan, the inlay anchor,
// ranges, layout and decoration plan, the inlay hover parts, and the code lens
// sort, grouping, layout and children plan are the core's (`hints.rs`); the shell
// owns the providers, the controller state and applying commands/edits, and the
// widget DOM is the view's (`hints_widget.rs`).
// ---------------------------------------------------------------------------------------------------------------

use rustaco_core::hints as hn;

fn hn_json(value: &JsValue) -> serde_json::Value {
    js_to_json(value).unwrap_or(serde_json::Value::Null)
}

fn hn_list(value: &JsValue) -> Vec<serde_json::Value> {
    hn_json(value)
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The `parameterHints` option as Monaco validates it.
#[wasm_bindgen(js_name = parameterHintsValidateOptions)]
pub fn parameter_hints_validate_options(value: JsValue) -> JsValue {
    let input = js_to_json(&value);
    json_to_js(&hn::ParameterHintsOptions::validate(input.as_ref()).to_json())
}

/// The `inlayHints` option as Monaco validates it.
#[wasm_bindgen(js_name = inlayHintsValidateOptions)]
pub fn inlay_hints_validate_options(value: JsValue) -> JsValue {
    let input = js_to_json(&value);
    json_to_js(&hn::InlayHintsOptions::validate(input.as_ref()).to_json())
}

/// `mergeTriggerContexts`: whether the current context wins.
#[wasm_bindgen(js_name = parameterHintsMergeTrigger)]
pub fn parameter_hints_merge_trigger(previous: i32, current: i32) -> bool {
    hn::merge_trigger_context(i64::from(previous), i64::from(current))
}

/// The next/previous active signature, or -1 to cancel.
#[wasm_bindgen(js_name = parameterHintsNextSignature)]
pub fn parameter_hints_next_signature(
    active: i32,
    length: i32,
    cycle: bool,
    forward: bool,
) -> i32 {
    hn::next_active_signature(
        i64::from(active),
        i64::from(length),
        cycle,
        forward,
    )
    .map(|next| next as i32)
    .unwrap_or(-1)
}

/// The parameter hints widget's render plan for a `SignatureHelp`.
#[wasm_bindgen(js_name = parameterHintsRender)]
pub fn parameter_hints_render(hints: JsValue) -> JsValue {
    json_to_js(&hn::parameter_hints_render(&hn_json(&hints)))
}

/// The inlay anchor `[startColumn, endColumn, direction]` for a hint
/// at `column`, given the word range (or null) and the line's token
/// ranges as `[startOffset, endOffset]` pairs.
#[wasm_bindgen(js_name = inlayAnchor)]
pub fn inlay_anchor(column: i32, word: JsValue, tokens: JsValue) -> JsValue {
    let word = hn_json(&word);
    let word = word.as_array().and_then(|pair| {
        Some((
            pair.first()?.as_i64()?,
            pair.get(1)?.as_i64()?,
        ))
    });
    let tokens: Vec<(i64, i64)> = hn_list(&tokens)
        .iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            Some((pair.first()?.as_i64()?, pair.get(1)?.as_i64()?))
        })
        .collect();
    let (start, end, direction) = hn::inlay_anchor(i64::from(column), word, &tokens);
    json_to_js(&serde_json::json!([start, end, direction]))
}

/// `_getHintsRanges` over visible ranges and the model's line max
/// columns.
#[wasm_bindgen(js_name = inlayHintsRanges)]
pub fn inlay_hints_ranges(
    visible: JsValue,
    line_count: i32,
    line_max_columns: JsValue,
) -> JsValue {
    let visible: Vec<(i64, i64, i64, i64)> = hn_list(&visible)
        .iter()
        .filter_map(|range| {
            let range = range.as_array()?;
            Some((
                range.first()?.as_i64()?,
                range.get(1)?.as_i64()?,
                range.get(2)?.as_i64()?,
                range.get(3)?.as_i64()?,
            ))
        })
        .collect();
    let max_columns: Vec<i64> = hn_list(&line_max_columns)
        .iter()
        .map(|value| value.as_i64().unwrap_or(1))
        .collect();
    let ranges = hn::inlay_hints_ranges(&visible, i64::from(line_count), &max_columns);
    json_to_js(&serde_json::json!(ranges
        .iter()
        .map(|(sl, sc, el, ec)| serde_json::json!([sl, sc, el, ec]))
        .collect::<Vec<_>>()))
}

/// The inlay layout info `[fontSize, fontFamily, padding, isUniform]`.
#[wasm_bindgen(js_name = inlayLayoutInfo)]
pub fn inlay_layout_info(
    options: JsValue,
    editor_font_size: f64,
    editor_font_family: JsValue,
) -> JsValue {
    let options = hn::InlayHintsOptions::validate(js_to_json(&options).as_ref());
    let (font_size, font_family, padding, is_uniform) = hn::inlay_layout_info(
        &options,
        editor_font_size,
        &editor_font_family.as_string().unwrap_or_default(),
    );
    json_to_js(&serde_json::json!([font_size, font_family, padding, is_uniform]))
}

/// The fixed lengths kept while typing, matched to the eligible items.
#[wasm_bindgen(js_name = inlayFixedLengths)]
pub fn inlay_fixed_lengths(old_lengths: JsValue, eligible: i32) -> JsValue {
    let old: Vec<i64> = hn_list(&old_lengths)
        .iter()
        .map(|value| value.as_i64().unwrap_or(0))
        .collect();
    json_to_js(&serde_json::json!(hn::inlay_fixed_lengths(
        &old,
        eligible.max(0) as usize
    )))
}

/// The inlay decoration plan (`_updateHintsDecorators`).
#[wasm_bindgen(js_name = inlayDecorationsPlan)]
pub fn inlay_decorations_plan(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let items = input
        .get("items")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let number = |key: &str| input.get(key).and_then(serde_json::Value::as_f64).unwrap_or(0.0);
    let flag = |key: &str| input.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
    json_to_js(&serde_json::json!(hn::inlay_decorations_plan(
        &items,
        input
            .get("maximumLength")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0),
        number("fontSize"),
        number("editorFontSize"),
        flag("padding"),
        flag("isUniform"),
        input.get("active").filter(|active| !active.is_null()),
    )))
}

/// The inlay hover parts (`InlayHintsHover.computeAsync`).
#[wasm_bindgen(js_name = inlayHoverParts)]
pub fn inlay_hover_parts(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let flag = |key: &str| input.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
    json_to_js(&serde_json::json!(hn::inlay_hover_parts(
        input.get("hintTooltip").filter(|t| !t.is_null()),
        flag("hasTextEdits"),
        input.get("partTooltip").filter(|t| !t.is_null()),
        flag("partHasLocation"),
        input.get("partCommand").filter(|c| !c.is_null()),
        input
            .get("multiCursorModifier")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("altKey"),
        flag("isMac"),
    )))
}

/// `getCodeLensModel`'s sort order over `[line, column, rank]` rows.
#[wasm_bindgen(js_name = codeLensSort)]
pub fn code_lens_sort(entries: JsValue) -> JsValue {
    let entries: Vec<(i64, i64, i64)> = hn_list(&entries)
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_array()?;
            Some((
                entry.first()?.as_i64()?,
                entry.get(1)?.as_i64()?,
                entry.get(2)?.as_i64()?,
            ))
        })
        .collect();
    json_to_js(&serde_json::json!(hn::code_lens_sort(&entries)))
}

/// `_renderCodeLensSymbols`' grouping of sorted lens lines.
#[wasm_bindgen(js_name = codeLensGroups)]
pub fn code_lens_groups(lines: JsValue, line_count: i32) -> JsValue {
    let lines: Vec<i64> = hn_list(&lines)
        .iter()
        .map(|value| value.as_i64().unwrap_or(0))
        .collect();
    json_to_js(&serde_json::json!(hn::code_lens_groups(
        &lines,
        i64::from(line_count)
    )))
}

/// The code lens layout `[fontSize, codeLensHeight]`.
#[wasm_bindgen(js_name = codeLensLayout)]
pub fn code_lens_layout(
    code_lens_font_size: f64,
    editor_font_size: f64,
    line_height: f64,
) -> JsValue {
    let (font_size, height) =
        hn::code_lens_layout(code_lens_font_size, editor_font_size, line_height);
    json_to_js(&serde_json::json!([font_size, height]))
}

/// The code lens children plan (`withCommands`).
#[wasm_bindgen(js_name = codeLensChildren)]
pub fn code_lens_children(lenses: JsValue, id_pool: i32) -> JsValue {
    json_to_js(&hn::code_lens_children(
        &hn_list(&lenses),
        i64::from(id_pool),
    ))
}

// -- Links (`editor/contrib/links`) ------------------------------------------

use rustaco_core::links as lk;

/// `LinksList._union` over two sorted range lists: the surviving
/// `[source, index]` pairs.
#[wasm_bindgen(js_name = linksUnion)]
pub fn links_union(old: JsValue, new: JsValue) -> JsValue {
    json_to_js(&lk::links_union(&hn_list(&old), &hn_list(&new)))
}

/// `getHoverMessage`: the decoration hover message `{value, isTrusted?}`.
#[wasm_bindgen(js_name = linkHoverMessage)]
pub fn link_hover_message(
    url: Option<String>,
    tooltip: Option<String>,
    use_meta_key: bool,
    is_mac: bool,
) -> JsValue {
    json_to_js(&lk::link_hover_message(
        url.as_deref(),
        tooltip.as_deref(),
        use_meta_key,
        is_mac,
    ))
}

/// The click-link gesture modifiers for a multi-cursor modifier.
#[wasm_bindgen(js_name = linkGestureOptions)]
pub fn link_gesture_options(multi_cursor_modifier: &str, is_mac: bool) -> JsValue {
    json_to_js(&lk::link_gesture_options(multi_cursor_modifier, is_mac))
}

/// The opener decision for a target scheme.
#[wasm_bindgen(js_name = linkOpenKind)]
pub fn link_open_kind(scheme: &str) -> String {
    lk::link_open_kind(scheme).to_string()
}

/// The relative path of a `file://./…` target against a file model.
#[wasm_bindgen(js_name = linkRelativePath)]
pub fn link_relative_path(model_scheme: &str, target: &str, fs_path: &str) -> Option<String> {
    lk::link_relative_path(model_scheme, target, fs_path)
}


/// Split a model value into lines. One string crosses the boundary
/// instead of an array of per-line strings: on a 50k-line file the
/// array form costs over 100ms of string decoding per scan.
fn split_lines(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect()
}

/// `LinkComputer.computeLinks` over the model's text.
#[wasm_bindgen(js_name = computeLinks)]
pub fn compute_links(text: &str) -> JsValue {
    json_to_js(&lk::compute_links(&split_lines(text)))
}


// -- Color picker (`editor/contrib/colorPicker`) ------------------------------

use rustaco_core::color_picker as cp;

fn color_components(value: &JsValue) -> [f64; 4] {
    let list: Vec<f64> = serde_wasm_bindgen::from_value(value.clone()).unwrap_or_default();
    [
        list.first().copied().unwrap_or(0.0),
        list.get(1).copied().unwrap_or(0.0),
        list.get(2).copied().unwrap_or(0.0),
        list.get(3).copied().unwrap_or(1.0),
    ]
}

/// A picker color state from RGBA components (0-255, alpha 0-1).
#[wasm_bindgen(js_name = colorFromRgba)]
pub fn color_from_rgba(components: JsValue) -> JsValue {
    let [r, g, b, a] = color_components(&components);
    json_to_js(&cp::Color::from_rgba(cp::Rgba::new(r, g, b, a)).to_json())
}

/// A picker color state from HSVA components.
#[wasm_bindgen(js_name = colorFromHsva)]
pub fn color_from_hsva(components: JsValue) -> JsValue {
    let [h, s, v, a] = color_components(&components);
    json_to_js(&cp::Color::from_hsva(cp::Hsva::new(h, s, v, a)).to_json())
}

/// `computeDefaultDocumentColors` over the model's text.
#[wasm_bindgen(js_name = computeDefaultColors)]
pub fn compute_default_colors(text: &str) -> JsValue {
    json_to_js(&cp::compute_default_colors(&split_lines(text)))
}

/// The default provider's presentations for a color.
#[wasm_bindgen(js_name = defaultColorPresentations)]
pub fn default_color_presentations(range: JsValue, color: JsValue) -> JsValue {
    let range: serde_json::Value =
        serde_wasm_bindgen::from_value(range).unwrap_or(serde_json::Value::Null);
    let [red, green, blue, alpha] = color_components(&color);
    json_to_js(&cp::default_presentations(&range, red, green, blue, alpha))
}

/// `ColorPickerModel.guessColorPresentation`.
#[wasm_bindgen(js_name = guessColorPresentation)]
pub fn guess_color_presentation(labels: JsValue, original_text: &str) -> i64 {
    let labels: Vec<String> = serde_wasm_bindgen::from_value(labels).unwrap_or_default();
    cp::guess_presentation(&labels, original_text)
}

// -- Inline completions (`editor/contrib/inlineCompletions`) -----------------

use rustaco_core::inline_completions as ic;

fn ic_edit(value: &serde_json::Value) -> ic::TextEdit {
    let number = |key: &str| value.get(key).and_then(serde_json::Value::as_i64).unwrap_or(1);
    ic::TextEdit {
        start_line: number("startLineNumber"),
        start_column: number("startColumn"),
        end_line: number("endLineNumber"),
        end_column: number("endColumn"),
        text: value
            .get("text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string(),
    }
}

fn ic_edit_json(edit: &ic::TextEdit) -> serde_json::Value {
    serde_json::json!({
        "startLineNumber": edit.start_line,
        "startColumn": edit.start_column,
        "endLineNumber": edit.end_line,
        "endColumn": edit.end_column,
        "text": edit.text,
    })
}

/// The `inlineSuggest` option as Monaco validates it.
#[wasm_bindgen(js_name = inlineSuggestValidateOptions)]
pub fn inline_suggest_validate_options(value: JsValue) -> JsValue {
    let input = js_to_json(&value);
    json_to_js(&ic::InlineSuggestOptions::validate(input.as_ref()).to_json())
}

/// `computeGhostText`: the ghost parts, or null.
#[wasm_bindgen(js_name = inlineComputeGhostText)]
pub fn inline_compute_ghost_text(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let edit = ic_edit(input.get("edit").unwrap_or(&serde_json::Value::Null));
    let text = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    let parts = ic::compute_ghost_text(
        &edit,
        text("sourceLine"),
        text("valueInRange"),
        text("mode"),
        input
            .get("cursorColumn")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0),
        input
            .get("previewSuffixLength")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize,
    );
    match parts {
        Some(parts) => json_to_js(&serde_json::json!(
            parts.iter().map(|p| p.to_json()).collect::<Vec<_>>()
        )),
        None => JsValue::NULL,
    }
}

/// `singleTextRemoveCommonPrefix`.
#[wasm_bindgen(js_name = inlineRemoveCommonPrefix)]
pub fn inline_remove_common_prefix(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let edit = ic_edit(input.get("edit").unwrap_or(&serde_json::Value::Null));
    let valid = input.get("validRange").filter(|v| !v.is_null()).map(|v| {
        let number = |key: &str| v.get(key).and_then(serde_json::Value::as_i64).unwrap_or(1);
        (
            number("startLineNumber"),
            number("startColumn"),
            number("endLineNumber"),
            number("endColumn"),
        )
    });
    json_to_js(&ic_edit_json(&ic::remove_common_prefix(
        &edit,
        input
            .get("valueInRange")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        valid,
    )))
}

/// `singleTextEditAugments`.
#[wasm_bindgen(js_name = inlineEditAugments)]
pub fn inline_edit_augments(edit: JsValue, base: JsValue) -> bool {
    ic::edit_augments(&ic_edit(&hn_json(&edit)), &ic_edit(&hn_json(&base)))
}

/// `inlineCompletionIsVisible`.
#[wasm_bindgen(js_name = inlineIsVisible)]
pub fn inline_is_visible(input: JsValue) -> bool {
    let input = hn_json(&input);
    let edit = ic_edit(input.get("edit").unwrap_or(&serde_json::Value::Null));
    let number = |key: &str| input.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
    ic::is_visible(
        &edit,
        input
            .get("valueInRange")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        number("cursorLine"),
        number("cursorColumn"),
        number("lineIndentColumn"),
    )
}

/// The partial-accept index for a word or line accept.
#[wasm_bindgen(js_name = inlineAcceptNextIndex)]
pub fn inline_accept_next_index(input: JsValue) -> f64 {
    let input = hn_json(&input);
    let text = input
        .get("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if input.get("kind").and_then(serde_json::Value::as_str) == Some("line") {
        return ic::accept_next_line_index(text) as f64;
    }
    let word_match = input.get("wordMatch").filter(|v| !v.is_null()).map(|v| {
        (
            v.get("index")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize,
            v.get("length")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize,
        )
    });
    ic::accept_next_word_index(text, word_match) as f64
}

/// `getIndentationInfo` as `[startsWithIndentation, lessThanTabSize]`.
#[wasm_bindgen(js_name = inlineIndentationInfo)]
pub fn inline_indentation_info(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let number = |key: &str| input.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
    let (starts, less) = ic::indentation_info(
        number("column"),
        input
            .get("firstLine")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        number("lineIndentColumn"),
        number("tabSize").max(1),
    );
    json_to_js(&serde_json::json!([starts, less]))
}

/// `computeGhostTextViewData`: inline texts, additional lines and
/// the hidden column range.
#[wasm_bindgen(js_name = inlineGhostTextViewData)]
pub fn inline_ghost_text_view_data(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let parts: Vec<ic::GhostTextPart> = input
        .get("parts")
        .and_then(serde_json::Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .map(|part| ic::GhostTextPart {
                    column: part
                        .get("column")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(1),
                    text: part
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    preview: part
                        .get("preview")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    let line_content = input
        .get("lineContent")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let (inline, additional, hidden) = ic::ghost_text_view_data(&parts, line_content);
    let telemetry = ic::ghost_telemetry_view_data(
        &parts,
        line_content,
        input
            .get("cursorColumn")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(1),
    );
    json_to_js(&serde_json::json!({
        "inlineTexts": inline.iter().map(|(column, text, preview)| serde_json::json!({
            "column": column, "text": text, "preview": preview,
        })).collect::<Vec<_>>(),
        "additionalLines": additional.iter().map(|(content, decorations)| serde_json::json!({
            "content": content,
            "decorations": decorations,
        })).collect::<Vec<_>>(),
        "hiddenRange": hidden.map(|(start, end)| serde_json::json!([start, end])),
        "telemetry": telemetry,
    }))
}

/// `computeEditKind` as its JSON string.
#[wasm_bindgen(js_name = inlineEditKind)]
pub fn inline_edit_kind(input: JsValue) -> String {
    let input = hn_json(&input);
    let text = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    ic::edit_kind(
        text("oldText"),
        text("newText"),
        text("lineContent"),
        input
            .get("insertColumn")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(1),
    )
}


/// The inline-edit render plan (`InlineEditsView` determination).
#[wasm_bindgen(js_name = inlineEditPlan)]
pub fn inline_edit_plan(input: JsValue) -> JsValue {
    let input = hn_json(&input);
    let edit = ic_edit(input.get("edit").unwrap_or(&serde_json::Value::Null));
    let text = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    let number = |key: &str| input.get(key).and_then(serde_json::Value::as_i64).unwrap_or(0);
    let flag = |key: &str| {
        input
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    let original_lines: Vec<String> = input
        .get("originalLines")
        .and_then(serde_json::Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    json_to_js(&ic::inline_edit_plan(
        &edit,
        text("original"),
        &original_lines,
        number("cursorLine"),
        number("cursorColumn"),
        flag("showCollapsed"),
        text("renderSideBySide"),
        text("allowCodeShifting"),
        flag("fitsSideBySide"),
        flag("inAcceptFlow"),
        flag("jumpedTo"),
        flag("tabShouldIndent"),
    ))
}

/// `completeBracketPairs`: `closeBrackets` over the proposed line
/// (the model's line prefix plus the insert text), with the
/// language configuration's bracket pairs and string/comment
/// tokens skipped.
#[wasm_bindgen(js_name = inlineFixBrackets)]
pub fn inline_fix_brackets(text: &str, language_id: &str, line_prefix: &str) -> String {
    let pairs: Vec<(String, String)> = MONARCH.with(|reg| {
        reg.conf(language_id)
            .and_then(|conf| {
                conf.get("brackets")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
            })
            .map(|brackets| {
                brackets
                    .iter()
                    .filter_map(|pair| {
                        let pair = pair.as_array()?;
                        Some((
                            pair.first()?.as_str()?.to_string(),
                            pair.get(1)?.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    if pairs.is_empty() {
        return text.to_string();
    }
    // Tokenize prefix+text; brackets inside string/comment tokens
    // of the text part do not count.
    let proposed = format!("{line_prefix}{text}");
    let prefix_len = line_prefix.encode_utf16().count();
    let mut skip: Vec<(usize, usize)> = Vec::new();
    if let Ok(lines) = MONARCH.with(|reg| reg.tokenize_text(language_id, &proposed)) {
        if let Some(tokens) = lines.first() {
            let total = proposed.encode_utf16().count();
            for (index, token) in tokens.iter().enumerate() {
                let end = tokens
                    .get(index + 1)
                    .map(|next| next.offset)
                    .unwrap_or(total);
                if token.token_type.contains("string") || token.token_type.contains("comment") {
                    let from = token.offset.max(prefix_len) - prefix_len;
                    let to = end.max(prefix_len) - prefix_len;
                    if to > from {
                        skip.push((from, to));
                    }
                }
            }
        }
    }
    ic::fix_brackets(text, &pairs, &skip)
}

/// Syntax-tokenized ghost text: the `mtk` classes Monaco's ghost
/// view gives the proposed line's tokens, as spans over `text`
/// (the line with the ghost text inserted, from `fromColumn` on).
#[wasm_bindgen(js_name = inlineGhostTokenSpans)]
pub fn inline_ghost_token_spans(text: &str, language_id: &str) -> JsValue {
    let units: Vec<u16> = text.encode_utf16().collect();
    let theme = match current_token_theme() {
        Ok(theme) => theme,
        Err(_) => return json_to_js(&serde_json::json!([])),
    };
    let html = MONARCH.with(|reg| {
        rustaco_core::colorize::colorize(reg, &theme, &units, language_id, 4.0)
    });
    // Parse the colorizer's spans back into (text, class) pairs;
    // the colorizer escapes text, so unescape the four entities.
    let html = String::from_utf16_lossy(&html.unwrap_or_default());
    let mut spans = Vec::new();
    let mut rest = html.as_str();
    while let Some(start) = rest.find("<span class=\"") {
        rest = &rest[start + 13..];
        let Some(class_end) = rest.find('"') else { break };
        let class = rest[..class_end].to_string();
        let Some(content_start) = rest.find('>') else { break };
        rest = &rest[content_start + 1..];
        let Some(content_end) = rest.find("</span>") else { break };
        let content = rest[..content_end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
            .replace("&nbsp;", "\u{a0}");
        rest = &rest[content_end + 7..];
        if !content.is_empty() {
            spans.push(serde_json::json!({ "text": content, "className": class }));
        }
    }
    json_to_js(&serde_json::Value::Array(spans))
}

// -- Small contribs (`comment`, `bracketMatching`, `smartSelect`,
//    `gotoError`, `unicodeHighlighter`) ---------------------------------------

use rustaco_core::misc as mc;

#[wasm_bindgen(js_name = miscCommentLine)]
pub fn misc_comment_line(input: JsValue) -> JsValue {
    json_to_js(&mc::comment_line(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscBlockComment)]
pub fn misc_block_comment(input: JsValue) -> JsValue {
    json_to_js(&mc::block_comment(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscBracketInfo)]
pub fn misc_bracket_info(input: JsValue) -> JsValue {
    json_to_js(&mc::bracket_info(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscSelectionRanges)]
pub fn misc_selection_ranges(input: JsValue) -> JsValue {
    json_to_js(&mc::selection_ranges(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscNavigateValueSet)]
pub fn misc_navigate_value_set(input: JsValue) -> JsValue {
    json_to_js(&mc::navigate_value_set(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscWordDistances)]
pub fn misc_word_distances(input: JsValue) -> JsValue {
    json_to_js(&mc::word_distances(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscMarkerMove)]
pub fn misc_marker_move(input: JsValue) -> JsValue {
    json_to_js(&mc::marker_move(&hn_json(&input)))
}

#[wasm_bindgen(js_name = miscUnicodeHighlights)]
pub fn misc_unicode_highlights(input: JsValue) -> JsValue {
    json_to_js(&mc::unicode_highlights(&hn_json(&input)))
}

// -- Remaining contribs (`sectionHeaders`, sticky scroll, `middleScroll`,
//    `unusualLineTerminators`, `zoneWidget`) ----------------------------------

use rustaco_core::contrib2 as c2;

#[wasm_bindgen(js_name = sectionHeaders)]
pub fn section_headers(input: JsValue) -> JsValue {
    json_to_js(&c2::section_headers(&hn_json(&input)))
}

#[wasm_bindgen(js_name = stickyState)]
pub fn sticky_state(input: JsValue) -> JsValue {
    json_to_js(&c2::sticky_state(&hn_json(&input)))
}

#[wasm_bindgen(js_name = stickyCandidateLines)]
pub fn sticky_candidate_lines(input: JsValue) -> JsValue {
    json_to_js(&c2::sticky_candidate_lines(&hn_json(&input)))
}

#[wasm_bindgen(js_name = middleScrollFrame)]
pub fn middle_scroll_frame(input: JsValue) -> JsValue {
    json_to_js(&c2::middle_scroll_frame(&hn_json(&input)))
}

#[wasm_bindgen(js_name = unusualLineTerminatorsDecision)]
pub fn unusual_line_terminators_decision(input: JsValue) -> JsValue {
    json_to_js(&c2::unusual_line_terminators_decision(&hn_json(&input)))
}

#[wasm_bindgen(js_name = zoneWidgetLayout)]
pub fn zone_widget_layout(input: JsValue) -> JsValue {
    json_to_js(&c2::zone_widget_layout(&hn_json(&input)))
}

// -- Language-feature debounce (`languageFeatureDebounce.js`) ---------------

thread_local! {
    static DEBOUNCE: RefCell<rustaco_core::debounce::DebounceService> =
        RefCell::new(rustaco_core::debounce::DebounceService::standalone());
}

fn debounce_key(model_id: &str, provider_ids: &[i32]) -> String {
    let hash = provider_ids
        .iter()
        .fold(0i32, |acc, id| rustaco_core::debounce::do_hash_number(*id, acc));
    format!("{model_id}{hash}")
}

/// The current recomputation delay for a feature and model.
#[wasm_bindgen(js_name = debounceGet)]
pub fn debounce_get(
    feature: i32,
    min: Option<f64>,
    max: Option<f64>,
    model_id: &str,
    provider_ids: Vec<i32>,
) -> f64 {
    let key = debounce_key(model_id, &provider_ids);
    DEBOUNCE.with(|service| {
        service
            .borrow_mut()
            .for_feature(feature, min, max, None)
            .get(&key)
    })
}

/// Records a measured provider time; answers the new delay.
#[wasm_bindgen(js_name = debounceUpdate)]
pub fn debounce_update(
    feature: i32,
    min: Option<f64>,
    max: Option<f64>,
    model_id: &str,
    provider_ids: Vec<i32>,
    elapsed: f64,
) -> f64 {
    let key = debounce_key(model_id, &provider_ids);
    DEBOUNCE.with(|service| {
        service
            .borrow_mut()
            .for_feature(feature, min, max, None)
            .update(&key, elapsed)
    })
}
