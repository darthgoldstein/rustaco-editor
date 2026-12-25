//! Monaco's model decorations: the `deltaDecorations` family of `TextModel`, and the events they raise.
//!
//! Like Monaco's `DecorationsTrees`, decorations live in three interval trees: the normal tree, the tree of
//! overview-ruler decorations, and the tree of injected text. Every applied change moves all three through
//! `acceptReplace`, and a search returns the three results concatenated in that order.
//!
//! The events follow Monaco's `DidChangeDecorationsEmitter`: changes inside a deferred block are reported once,
//! when the outermost block ends. The affected lines are recorded as the changes happen and cleared only when
//! the outermost block ends, so, as in Monaco, a change outside a block can be reported again with the next one.
//!
//! Ids are plain numbers here; Monaco's string ids (`"<instance>;<n>"`) only add the instance prefix.

use std::collections::HashMap;

use crate::interval_tree::{IntervalTree, SearchFilter};
use crate::model::TextModel;
use crate::position::{Position, Range};
use crate::tracking::Stickiness;

/// Monaco's `LINE_HEIGHT_CEILING`: a larger line height is clamped to it.
const LINE_HEIGHT_CEILING: f64 = 300.0;

/// Monaco's `ModelDecorationOverviewRulerOptions`. `position` is the lane, which the caller defaults to Monaco's
/// `OverviewRulerLane.Center` (2) when it is absent.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct OverviewRulerOptions {
    pub color: String,
    pub dark_color: String,
    pub position: i64,
}

/// Monaco's `ModelDecorationMinimapOptions`. `position` is kept as given.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MinimapOptions {
    pub color: String,
    pub dark_color: String,
    pub position: Option<i64>,
    pub section_header_style: Option<String>,
    pub section_header_text: Option<String>,
}

/// Monaco's `ModelDecorationGlyphMarginOptions`. The lane defaults to `GlyphMarginLane.Center` (2) when absent.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphMarginOptions {
    pub position: i64,
    pub persist_lane: Option<bool>,
}

/// Monaco's `ModelDecorationInjectedTextOptions`, without the tokens and the attached data, which the model
/// does not read.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct InjectedTextOptions {
    pub content: String,
    pub inline_class_name: Option<String>,
    pub inline_class_name_affects_letter_spacing: bool,
    /// Monaco keeps the width only when it is a finite number of zero or more.
    pub width_in_em: Option<f64>,
    /// Monaco's `cursorStops`, where zero (`Both`) is kept as absent.
    pub cursor_stops: Option<i64>,
}

/// The parts of Monaco's `ModelDecorationOptions` that the model reads. Options that only the view reads
/// (hover messages, colours, the minimap's section header) are not stored.
#[derive(Clone, Debug, PartialEq)]
pub struct DecorationOptions {
    pub stickiness: Stickiness,
    pub collapse_on_replace_edit: bool,
    /// Monaco's `className`, cleaned to `[a-z0-9-_]`. `None` when absent or empty.
    pub class_name: Option<String>,
    /// Monaco's `glyphMarginClassName`, cleaned. `None` when absent or empty.
    pub glyph_margin_class_name: Option<String>,
    /// Monaco's `lineNumberClassName`, cleaned. `None` when absent or empty.
    pub line_number_class_name: Option<String>,
    /// Monaco's `fontSize`, `fontFamily`, `fontWeight` and `fontStyle`. Any of them set means the decoration
    /// affects the font. Each is `None` when absent or empty.
    pub font_size: Option<String>,
    pub font_family: Option<String>,
    pub font_weight: Option<String>,
    pub font_style: Option<String>,
    /// Monaco's `overviewRuler` object. Its colour decides the tree.
    pub overview_ruler: Option<OverviewRulerOptions>,
    /// Monaco's `minimap` object. Its position decides whether a change affects the minimap.
    pub minimap: Option<MinimapOptions>,
    /// Monaco's `glyphMargin` object, present when the glyph margin class name is set.
    pub glyph_margin: Option<GlyphMarginOptions>,
    /// Monaco's `after` and `before` injected text. Either one puts the decoration in the injected-text tree.
    pub after_text: Option<InjectedTextOptions>,
    pub before_text: Option<InjectedTextOptions>,
    /// The overview-ruler colour, the minimap position, and whether there is `after` or `before` text, as
    /// `normalised` derives them from the objects above.
    pub overview_ruler_color: Option<String>,
    pub minimap_position: Option<i64>,
    /// Monaco's `lineHeight`, clamped to 300. `None` when absent or zero.
    pub line_height: Option<f64>,
    /// Whether the decoration has `after` injected text.
    pub after: bool,
    /// Whether the decoration has `before` injected text.
    pub before: bool,
    /// The class names the view reads, cleaned like `className`. `None` when absent or empty.
    pub inline_class_name: Option<String>,
    pub before_content_class_name: Option<String>,
    pub after_content_class_name: Option<String>,
    pub margin_class_name: Option<String>,
    pub lines_decorations_class_name: Option<String>,
    /// Monaco's `linesDecorationsTooltip`, as given (the shell escapes it for the attribute).
    pub lines_decorations_tooltip: Option<String>,
    pub first_line_decoration_class_name: Option<String>,
    pub block_class_name: Option<String>,
    /// Monaco's `isWholeLine`, `showIfCollapsed`, `inlineClassNameAffectsLetterSpacing`, and `zIndex`.
    pub is_whole_line: bool,
    pub show_if_collapsed: bool,
    pub inline_class_name_affects_letter_spacing: bool,
    pub z_index: i64,
    /// Monaco's `description`, as given.
    pub description: Option<String>,
    pub block_does_not_collapse: Option<bool>,
    pub block_is_after_end: Option<bool>,
    pub block_padding: Option<i64>,
    pub should_fill_line_on_line_break: Option<bool>,
    /// Monaco's hover messages, kept when they are strings. `None` when absent or empty.
    pub hover_message: Option<String>,
    pub glyph_margin_hover_message: Option<String>,
    pub line_number_hover_message: Option<String>,
    pub hide_in_comment_tokens: bool,
    pub hide_in_string_tokens: bool,
    pub text_direction: Option<String>,
}

impl Default for DecorationOptions {
    /// Monaco's `_normalizeOptions` for a plain object: `stickiness` falls back to `0`, which is
    /// `AlwaysGrowsWhenTypingAtEdges`, and every flag is off.
    fn default() -> Self {
        Self {
            stickiness: Stickiness::AlwaysGrowsWhenTypingAtEdges,
            collapse_on_replace_edit: false,
            class_name: None,
            glyph_margin_class_name: None,
            line_number_class_name: None,
            font_size: None,
            font_family: None,
            font_weight: None,
            font_style: None,
            overview_ruler: None,
            minimap: None,
            glyph_margin: None,
            after_text: None,
            before_text: None,
            overview_ruler_color: None,
            minimap_position: None,
            line_height: None,
            after: false,
            before: false,
            inline_class_name: None,
            before_content_class_name: None,
            after_content_class_name: None,
            margin_class_name: None,
            lines_decorations_class_name: None,
            lines_decorations_tooltip: None,
            first_line_decoration_class_name: None,
            block_class_name: None,
            is_whole_line: false,
            show_if_collapsed: false,
            inline_class_name_affects_letter_spacing: false,
            z_index: 0,
            description: None,
            block_does_not_collapse: None,
            block_is_after_end: None,
            block_padding: None,
            should_fill_line_on_line_break: None,
            hover_message: None,
            glyph_margin_hover_message: None,
            line_number_hover_message: None,
            hide_in_comment_tokens: false,
            hide_in_string_tokens: false,
            text_direction: None,
        }
    }
}

impl DecorationOptions {
    /// Monaco's `ModelDecorationOptions` constructor: empty strings are absent, class names are cleaned, and a
    /// line height is clamped.
    fn normalised(mut self) -> Self {
        self.class_name = clean_class_name(self.class_name);
        self.glyph_margin_class_name = clean_class_name(self.glyph_margin_class_name);
        self.line_number_class_name = clean_class_name(self.line_number_class_name);
        self.inline_class_name = clean_class_name(self.inline_class_name);
        self.before_content_class_name = clean_class_name(self.before_content_class_name);
        self.after_content_class_name = clean_class_name(self.after_content_class_name);
        self.margin_class_name = clean_class_name(self.margin_class_name);
        self.lines_decorations_class_name = clean_class_name(self.lines_decorations_class_name);
        self.first_line_decoration_class_name =
            clean_class_name(self.first_line_decoration_class_name);
        self.block_class_name = clean_class_name(self.block_class_name);
        self.lines_decorations_tooltip = non_empty(self.lines_decorations_tooltip);
        self.hover_message = non_empty(self.hover_message);
        self.glyph_margin_hover_message = non_empty(self.glyph_margin_hover_message);
        self.line_number_hover_message = non_empty(self.line_number_hover_message);
        self.text_direction = non_empty(self.text_direction);
        self.font_size = non_empty(self.font_size);
        self.font_family = non_empty(self.font_family);
        self.font_weight = non_empty(self.font_weight);
        self.font_style = non_empty(self.font_style);
        self.overview_ruler_color = self
            .overview_ruler
            .as_ref()
            .and_then(|o| non_empty(Some(o.color.clone())));
        self.minimap_position = self
            .minimap
            .as_ref()
            .and_then(|m| m.position)
            .filter(|&p| p != 0);
        self.glyph_margin = if self.glyph_margin_class_name.is_some() {
            Some(self.glyph_margin.take().unwrap_or(GlyphMarginOptions {
                position: 2,
                persist_lane: None,
            }))
        } else {
            None
        };
        self.after = self.after_text.is_some();
        self.before = self.before_text.is_some();
        self.after_text = self.after_text.take().map(normalised_injected);
        self.before_text = self.before_text.take().map(normalised_injected);
        self.line_height = self
            .line_height
            .filter(|h| *h != 0.0 && !h.is_nan())
            .map(|h| h.min(LINE_HEIGHT_CEILING));
        self
    }

    pub fn affects_font(&self) -> bool {
        self.font_size.is_some()
            || self.font_family.is_some()
            || self.font_weight.is_some()
            || self.font_style.is_some()
    }

    fn is_injected_text(&self) -> bool {
        self.after || self.before
    }

    /// The tree this decoration lives in, as Monaco's `DecorationsTrees.insert` routes it.
    fn tree(&self) -> usize {
        if self.is_injected_text() {
            INJECTED_TEXT_TREE
        } else if self.overview_ruler_color.is_some() {
            OVERVIEW_RULER_TREE
        } else {
            NORMAL_TREE
        }
    }
}

/// Monaco's `ModelDecorationInjectedTextOptions` constructor: an empty content is `''`, and a zero cursor stop
/// is absent.
fn normalised_injected(mut t: InjectedTextOptions) -> InjectedTextOptions {
    t.inline_class_name = non_empty(t.inline_class_name);
    t.width_in_em = t.width_in_em.filter(|w| w.is_finite() && *w >= 0.0);
    t.cursor_stops = t.cursor_stops.filter(|&c| c != 0);
    t
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty())
}

/// Monaco's `cleanClassName`: every UTF-16 unit outside `[a-zA-Z0-9-_]` becomes a space.
fn clean_class_name(value: Option<String>) -> Option<String> {
    non_empty(value).map(|v| {
        v.encode_utf16()
            .map(|u| match u {
                0x30..=0x39 | 0x41..=0x5a | 0x61..=0x7a | 0x2d | 0x5f => char::from(u as u8),
                _ => ' ',
            })
            .collect()
    })
}

/// One decoration to add: Monaco's `IModelDeltaDecoration`.
#[derive(Clone, Debug, PartialEq)]
pub struct NewDecoration {
    pub range: Range,
    pub options: DecorationOptions,
}

/// One entry of a line-height event: Monaco's `ModelLineHeightChanged`.
#[derive(Clone, Debug, PartialEq)]
pub struct LineHeightChange {
    pub owner_id: u32,
    pub decoration_id: u64,
    pub line_number: usize,
    /// `None` when the decoration no longer sets a line height.
    pub line_height: Option<f64>,
}

/// One entry of a font event: Monaco's `ModelFontChanged`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontChange {
    pub owner_id: u32,
    pub line_number: usize,
}

/// The model events that decorations raise. Each variant is one of Monaco's events.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelEvent {
    /// `onDidChangeDecorations`: which views the change can affect.
    DecorationsChanged {
        affects_minimap: bool,
        affects_overview_ruler: bool,
        affects_glyph_margin: bool,
        affects_line_number: bool,
    },
    /// `onDidChangeLineHeight`.
    LineHeightChanged(Vec<LineHeightChange>),
    /// `onDidChangeFont`.
    FontChanged(Vec<FontChange>),
    /// The injected-text content change, which Monaco sends to the view models only. The lines are the
    /// affected lines, in the order they were recorded.
    InjectedTextChanged(Vec<usize>),
    /// `onDidChangeOptions`: which of the tab size, indent size, insert spaces and trim-auto-whitespace changed.
    OptionsChanged(crate::model_options::OptionsChange),
    /// `onDidChangeAttached`: fired when the first editor attaches to the model and when the last one detaches.
    AttachedChanged(bool),
    /// `onWillDispose`: fired before the model is disposed.
    WillDispose,
    /// `onDidChangeContent`, when the model logs it.
    ContentChanged(crate::model::ContentEvent),
    /// `onUnexpectedError`: something failed, and the caller is not told.
    Failed(String),
}

const NORMAL_TREE: usize = 0;
const OVERVIEW_RULER_TREE: usize = 1;
const INJECTED_TEXT_TREE: usize = 2;

#[derive(Clone, Debug)]
struct Entry {
    tree: usize,
    node: usize,
    owner_id: u32,
    options: DecorationOptions,
}

/// Monaco's `DidChangeDecorationsEmitter`.
#[derive(Clone, Debug, Default)]
pub(crate) struct DecorationsEmitter {
    deferred: u32,
    should_fire_deferred: bool,
    affects_minimap: bool,
    affects_overview_ruler: bool,
    affects_glyph_margin: bool,
    affects_line_number: bool,
    affected_injected_text_lines: Option<Vec<usize>>,
    affected_line_heights: Option<Vec<LineHeightChange>>,
    affected_font_lines: Option<Vec<FontChange>>,
    pub(crate) events: Vec<ModelEvent>,
}

impl DecorationsEmitter {
    fn begin_deferred(&mut self) {
        self.deferred += 1;
    }

    fn end_deferred(&mut self) {
        self.deferred -= 1;
        if self.deferred == 0 {
            if self.should_fire_deferred {
                self.do_fire();
            }
            self.affected_injected_text_lines = None;
            self.affected_line_heights = None;
            self.affected_font_lines = None;
        }
    }

    fn record_injected_text_line(&mut self, line: usize) {
        let lines = self
            .affected_injected_text_lines
            .get_or_insert_with(Vec::new);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }

    fn record_line_height(
        &mut self,
        owner_id: u32,
        decoration_id: u64,
        line: usize,
        height: Option<f64>,
    ) {
        let changes = self.affected_line_heights.get_or_insert_with(Vec::new);
        let change = LineHeightChange {
            owner_id,
            decoration_id,
            line_number: line,
            line_height: height,
        };
        // A set keyed by owner, decoration and line: a repeated key replaces the value, keeping its place.
        match changes.iter_mut().find(|c| {
            c.owner_id == owner_id && c.decoration_id == decoration_id && c.line_number == line
        }) {
            Some(existing) => *existing = change,
            None => changes.push(change),
        }
    }

    fn record_font(&mut self, owner_id: u32, line: usize) {
        let changes = self.affected_font_lines.get_or_insert_with(Vec::new);
        let change = FontChange {
            owner_id,
            line_number: line,
        };
        if !changes.contains(&change) {
            changes.push(change);
        }
    }

    /// Monaco's `checkAffectedAndFire(options)`.
    fn check_affected_and_fire(&mut self, options: &DecorationOptions) {
        self.affects_minimap |= options.minimap_position.is_some();
        self.affects_overview_ruler |= options.overview_ruler_color.is_some();
        self.affects_glyph_margin |= options.glyph_margin_class_name.is_some();
        self.affects_line_number |= options.line_number_class_name.is_some();
        self.try_fire();
    }

    /// Monaco's `fire()`: every view may be affected. The line-number flag is not set here.
    fn fire(&mut self) {
        self.affects_minimap = true;
        self.affects_overview_ruler = true;
        self.affects_glyph_margin = true;
        self.try_fire();
    }

    fn try_fire(&mut self) {
        if self.deferred == 0 {
            self.do_fire();
        } else {
            self.should_fire_deferred = true;
        }
    }

    /// Monaco's `doFire`: the affected lines go out first as their own events, then the decorations event. The
    /// line-number flag is not reset, as in Monaco.
    fn do_fire(&mut self) {
        if let Some(lines) = self
            .affected_injected_text_lines
            .as_ref()
            .filter(|l| !l.is_empty())
        {
            self.events
                .push(ModelEvent::InjectedTextChanged(lines.clone()));
        }
        if let Some(changes) = self
            .affected_line_heights
            .as_ref()
            .filter(|c| !c.is_empty())
        {
            self.events
                .push(ModelEvent::LineHeightChanged(changes.clone()));
        }
        if let Some(changes) = self.affected_font_lines.as_ref().filter(|c| !c.is_empty()) {
            self.events.push(ModelEvent::FontChanged(changes.clone()));
        }
        self.events.push(ModelEvent::DecorationsChanged {
            affects_minimap: self.affects_minimap,
            affects_overview_ruler: self.affects_overview_ruler,
            affects_glyph_margin: self.affects_glyph_margin,
            affects_line_number: self.affects_line_number,
        });
        self.should_fire_deferred = false;
        self.affects_minimap = false;
        self.affects_overview_ruler = false;
        self.affects_glyph_margin = false;
    }
}

/// The decoration state of a model: the three trees, the map from id to its tree and node, and the events.
#[derive(Clone, Debug, Default)]
pub(crate) struct Decorations {
    trees: [IntervalTree; 3],
    entries: HashMap<u64, Entry>,
    last_id: u64,
    /// The version that a change of the line ending made, and the ranges that the decorations had before it. They keep
    /// them in that version, also when an end was between the two characters of a line ending.
    kept: (u64, HashMap<u64, Range>),
    /// Whether a batch of edits holds back the events until `flush_batch`.
    in_batch: bool,
    pub(crate) emitter: DecorationsEmitter,
}

impl Decorations {
    /// Drops every decoration without an event, as `_setValueFromTextBuffer` does. The ids are not used again.
    pub(crate) fn clear(&mut self) {
        self.trees = Default::default();
        self.entries.clear();
    }

    /// Monaco's `DecorationsTrees.acceptReplace`, called once per applied change.
    pub(crate) fn accept_replace(
        &mut self,
        offset: usize,
        length: usize,
        text_length: usize,
        force_move_markers: bool,
    ) {
        for tree in &mut self.trees {
            tree.accept_replace(
                offset as i64,
                length as i64,
                text_length as i64,
                force_move_markers,
            );
        }
    }

    /// Monaco's `_onDidChangeDecorations.fire()`, which `_doApplyEdits` calls once per applied change.
    pub(crate) fn fire(&mut self) {
        self.emitter.fire();
    }

    /// `beginDeferredEmit` of a model operation: its content event goes out before its decoration events.
    pub(crate) fn begin_batch(&mut self) {
        if !self.in_batch {
            self.in_batch = true;
            self.emitter.begin_deferred();
        }
    }

    /// The `endDeferredEmit` of `begin_batch`.
    pub(crate) fn flush_batch(&mut self) {
        if std::mem::take(&mut self.in_batch) {
            self.emitter.end_deferred();
        }
    }
}

/// The nodes of the three trees with their ranges, as `_onBeforeEOLChange` fixes them.
pub(crate) type KeptRanges = [Vec<(usize, Range)>; 3];

/// Which of the decorations `TextModel::all_decorations` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecorationKind {
    All,
    OverviewRuler,
    Margin,
    InjectedText,
    CustomLineHeight,
}

impl TextModel {
    /// Monaco's `deltaDecorations(ownerId, oldIds, newDecorations)`. Old decorations are removed and new ones
    /// added; where both lists have an entry at the same index, the new decoration reuses the old id. Returns
    /// the id of each new decoration, in order.
    pub fn delta_decorations(
        &mut self,
        owner_id: u32,
        old_ids: &[u64],
        new: &[NewDecoration],
    ) -> Vec<u64> {
        self.decorations.emitter.begin_deferred();
        let mut result = Vec::with_capacity(new.len());
        let mut old_index = 0;
        let mut new_index = 0;
        while old_index < old_ids.len() || new_index < new.len() {
            // (1) the next old decoration that still exists
            let mut reused: Option<u64> = None;
            if old_index < old_ids.len() {
                loop {
                    let id = old_ids[old_index];
                    old_index += 1;
                    if self.decorations.entries.contains_key(&id) {
                        reused = Some(id);
                        break;
                    }
                    if old_index >= old_ids.len() {
                        break;
                    }
                }
                // (2) take it out of its tree, recording what the removal affects
                if let Some(id) = reused {
                    let entry = self.decorations.entries[&id].clone();
                    let range = self.resolved_range(&entry);
                    if entry.options.after {
                        self.decorations
                            .emitter
                            .record_injected_text_line(range.end.line);
                    }
                    if entry.options.before {
                        self.decorations
                            .emitter
                            .record_injected_text_line(range.start.line);
                    }
                    if entry.options.line_height.is_some() {
                        self.decorations.emitter.record_line_height(
                            entry.owner_id,
                            id,
                            range.start.line,
                            None,
                        );
                    }
                    if entry.options.affects_font() {
                        self.decorations
                            .emitter
                            .record_font(entry.owner_id, range.start.line);
                    }
                    self.remove_entry(id);
                    self.decorations
                        .emitter
                        .check_affected_and_fire(&entry.options);
                }
            }
            if new_index < new.len() {
                // (3) the id, reused or new
                let id = match reused {
                    Some(id) => id,
                    None => self.next_decoration_id(),
                };
                // (4) add the decoration at its validated range
                let decoration = &new[new_index];
                let range = self.validate_range_relaxed(decoration.range);
                let options = decoration.options.clone().normalised();
                if options.after {
                    self.decorations
                        .emitter
                        .record_injected_text_line(range.end.line);
                }
                if options.before {
                    self.decorations
                        .emitter
                        .record_injected_text_line(range.start.line);
                }
                if options.line_height.is_some() {
                    self.decorations.emitter.record_line_height(
                        owner_id,
                        id,
                        range.start.line,
                        options.line_height,
                    );
                }
                if options.affects_font() {
                    self.decorations
                        .emitter
                        .record_font(owner_id, range.start.line);
                }
                self.decorations.emitter.check_affected_and_fire(&options);
                self.insert_decoration(id, owner_id, range, options);
                result.push(id);
                new_index += 1;
            }
        }
        self.decorations.emitter.end_deferred();
        result
    }

    /// `beginDeferredEmit` of the decorations: until `end_decoration_changes`, the events are held back and merged.
    /// Such pairs can be nested.
    pub fn begin_decoration_changes(&mut self) {
        self.decorations.emitter.begin_deferred();
    }

    /// The end of `begin_decoration_changes`.
    pub fn end_decoration_changes(&mut self) {
        self.decorations.emitter.end_deferred();
    }

    /// Monaco's `changeDecoration(id, newRange)`, which runs inside `changeDecorations`.
    pub fn change_decoration_range(&mut self, id: u64, range: Range) {
        let Some(entry) = self.decorations.entries.get(&id).cloned() else {
            return;
        };
        self.decorations.emitter.begin_deferred();
        let old = self.resolved_range(&entry);
        if entry.options.after {
            self.decorations
                .emitter
                .record_injected_text_line(old.end.line);
        }
        if entry.options.before {
            self.decorations
                .emitter
                .record_injected_text_line(old.start.line);
        }
        if entry.options.line_height.is_some() {
            self.decorations
                .emitter
                .record_line_height(entry.owner_id, id, old.start.line, None);
        }
        if entry.options.affects_font() {
            self.decorations
                .emitter
                .record_font(entry.owner_id, old.start.line);
        }
        self.remove_entry(id);
        let range = self.validate_range_relaxed(range);
        self.insert_decoration(id, entry.owner_id, range, entry.options.clone());
        self.decorations
            .emitter
            .check_affected_and_fire(&entry.options);
        if entry.options.after {
            self.decorations
                .emitter
                .record_injected_text_line(range.end.line);
        }
        if entry.options.before {
            self.decorations
                .emitter
                .record_injected_text_line(range.start.line);
        }
        if entry.options.line_height.is_some() {
            self.decorations.emitter.record_line_height(
                entry.owner_id,
                id,
                range.start.line,
                entry.options.line_height,
            );
        }
        if entry.options.affects_font() {
            self.decorations
                .emitter
                .record_font(entry.owner_id, range.start.line);
        }
        self.decorations.emitter.end_deferred();
    }

    /// Monaco's `changeDecorationOptions(id, options)`, which runs inside `changeDecorations`. The node is
    /// moved to another tree only when Monaco would move it: when its overview-ruler membership or its
    /// injected-text status changes. Otherwise its options change in place.
    pub fn change_decoration_options(&mut self, id: u64, options: DecorationOptions) {
        let options = options.normalised();
        let Some(entry) = self.decorations.entries.get(&id).cloned() else {
            return;
        };
        self.decorations.emitter.begin_deferred();
        self.decorations
            .emitter
            .check_affected_and_fire(&entry.options);
        self.decorations.emitter.check_affected_and_fire(&options);
        let range = self.resolved_range(&entry);
        if entry.options.after || options.after {
            self.decorations
                .emitter
                .record_injected_text_line(range.end.line);
        }
        if entry.options.before || options.before {
            self.decorations
                .emitter
                .record_injected_text_line(range.start.line);
        }
        if entry.options.line_height.is_some() || options.line_height.is_some() {
            self.decorations.emitter.record_line_height(
                entry.owner_id,
                id,
                range.start.line,
                options.line_height,
            );
        }
        if entry.options.affects_font() || options.affects_font() {
            self.decorations
                .emitter
                .record_font(entry.owner_id, range.start.line);
        }
        let moved_in_overview_ruler =
            entry.options.overview_ruler_color.is_some() != options.overview_ruler_color.is_some();
        let changed_injected_text = entry.options.is_injected_text() != options.is_injected_text();
        if moved_in_overview_ruler || changed_injected_text {
            self.remove_entry(id);
            self.insert_decoration(id, entry.owner_id, range, options);
        } else {
            let tree = &mut self.decorations.trees[entry.tree];
            apply_node_options(tree, entry.node, entry.owner_id, &options);
            self.decorations.entries.get_mut(&id).unwrap().options = options;
        }
        self.decorations.emitter.end_deferred();
    }

    pub(crate) fn decoration_positions(&mut self) -> KeptRanges {
        let mut kept = KeptRanges::default();
        for (tree, kept) in kept.iter_mut().enumerate() {
            for node in self.decorations.trees[tree].collect_nodes_post_order() {
                kept.push((node, self.node_range(tree, node)));
            }
        }
        kept
    }

    pub(crate) fn restore_decoration_positions(&mut self, kept: KeptRanges) {
        let version = self.version_id();
        self.decorations.kept = (version, HashMap::new());
        for (tree, kept) in kept.into_iter().enumerate() {
            for &(node, range) in &kept {
                let id = self.decorations.trees[tree].node(node).id;
                self.decorations.kept.1.insert(id, range);
            }
            let offset = |p: Position| self.offset_of_kept(p) as i64;
            let nodes: Vec<(usize, i64, i64)> = kept
                .into_iter()
                .map(|(node, range)| (node, offset(range.start), offset(range.end)))
                .collect();
            self.decorations.trees[tree].move_nodes(&nodes, version);
        }
    }

    /// Monaco's `_setTrackedRange(id, newRange, stickiness)`: a decoration that raises no events. `None` for the
    /// range removes it.
    pub fn set_tracked_range(
        &mut self,
        id: Option<u64>,
        range: Option<Range>,
        stickiness: Stickiness,
    ) -> Option<u64> {
        let id = id.filter(|id| self.decorations.entries.contains_key(id));
        if let Some(id) = id {
            self.remove_entry(id);
        }
        let range = self.validate_range_relaxed(range?);
        let id = id.unwrap_or_else(|| self.next_decoration_id());
        let description = match stickiness {
            Stickiness::AlwaysGrowsWhenTypingAtEdges => "always-grows-when-typing-at-edges",
            Stickiness::NeverGrowsWhenTypingAtEdges => "never-grows-when-typing-at-edges",
            Stickiness::GrowsOnlyWhenTypingBefore => "grows-only-when-typing-before",
            Stickiness::GrowsOnlyWhenTypingAfter => "grows-only-when-typing-after",
        };
        let options = DecorationOptions {
            description: Some(format!("tracked-range-{description}")),
            stickiness,
            ..DecorationOptions::default()
        };
        self.insert_decoration(id, 0, range, options);
        Some(id)
    }

    fn next_decoration_id(&mut self) -> u64 {
        self.decorations.last_id += 1;
        self.decorations.last_id
    }

    /// Monaco's `removeDecoration(id)`.
    pub fn remove_decoration(&mut self, id: u64) {
        self.delta_decorations(0, &[id], &[]);
    }

    /// Monaco's `removeAllDecorationsWithOwnerId`: every decoration whose owner is `owner_id` is removed.
    /// Monaco raises no events for this.
    pub fn remove_all_decorations_with_owner(&mut self, owner_id: u32) {
        let ids: Vec<u64> = self
            .decorations
            .entries
            .iter()
            .filter(|(_, e)| e.owner_id == owner_id)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.remove_entry(id);
        }
    }

    /// Monaco's `getDecorationRange(id)`: the current range, or `None` for an unknown id.
    pub fn decoration_range(&self, id: u64) -> Option<Range> {
        let entry = self.decorations.entries.get(&id)?;
        Some(self.resolved_range(entry))
    }

    /// Monaco's `getDecorationOptions(id)`.
    pub fn decoration_options(&self, id: u64) -> Option<&DecorationOptions> {
        self.decorations.entries.get(&id).map(|e| &e.options)
    }

    /// Monaco's `getDecorationsInRange`: the decorations overlapping `range` (touching counts), with their
    /// current ranges. The normal tree's results come first, then the overview-ruler tree's, then the
    /// injected-text tree's, as Monaco concatenates them.
    pub fn decorations_in_range(
        &mut self,
        range: Range,
        owner_id: u32,
        filter_out_validation: bool,
        filter_font_decorations: bool,
        only_margin_decorations: bool,
    ) -> Vec<(u64, Range)> {
        let filter = SearchFilter {
            owner_id,
            filter_out_validation,
            filter_font_decorations,
            only_margin_decorations,
        };
        self.search_decorations(range, filter, DecorationKind::All)
    }

    /// `_decorationsTree.getAllInInterval`, or `getCustomLineHeightsInInterval` for `CustomLineHeight`.
    pub fn search_decorations(
        &mut self,
        range: Range,
        filter: SearchFilter,
        kind: DecorationKind,
    ) -> Vec<(u64, Range)> {
        let start = self.offset_at(range.start) as i64;
        let end = self.offset_at(range.end) as i64;
        let version = self.version_id();
        let mut found = Vec::new();
        for (index, tree) in self.decorations.trees.iter_mut().enumerate() {
            let nodes = tree.interval_search(start, end, filter, version);
            found.extend(nodes.into_iter().map(|node| (index, node)));
        }
        self.found_decorations(found, kind)
    }

    /// `_decorationsTree.getAll` and its variants for one kind of decoration.
    pub fn all_decorations(
        &mut self,
        mut filter: SearchFilter,
        kind: DecorationKind,
    ) -> Vec<(u64, Range)> {
        let version = self.version_id();
        filter.only_margin_decorations |= kind == DecorationKind::Margin;
        let mut found = Vec::new();
        for (index, tree) in self.decorations.trees.iter_mut().enumerate() {
            let wanted = match kind {
                DecorationKind::OverviewRuler => index == OVERVIEW_RULER_TREE,
                DecorationKind::InjectedText => index == INJECTED_TEXT_TREE,
                _ => true,
            };
            if wanted {
                let nodes = tree.search(filter, version);
                found.extend(nodes.into_iter().map(|node| (index, node)));
            }
        }
        self.found_decorations(found, kind)
    }

    fn found_decorations(
        &self,
        found: Vec<(usize, usize)>,
        kind: DecorationKind,
    ) -> Vec<(u64, Range)> {
        found
            .into_iter()
            .filter_map(|(tree, node)| {
                let id = self.decorations.trees[tree].node(node).id;
                let range = self.node_range(tree, node);
                let options = &self.decorations.entries[&id].options;
                let wanted = match kind {
                    DecorationKind::InjectedText => options.show_if_collapsed || !range.is_empty(),
                    DecorationKind::CustomLineHeight => options.line_height.is_some(),
                    _ => true,
                };
                wanted.then_some((id, range))
            })
            .collect()
    }

    /// The owner of a decoration.
    pub fn decoration_owner(&self, id: u64) -> Option<u32> {
        self.decorations.entries.get(&id).map(|e| e.owner_id)
    }

    /// Monaco's `getRangeAt`.
    fn range_at(&self, start: i64, end: i64) -> Range {
        Range::new(
            self.position_at(start as usize),
            self.position_at(end as usize),
        )
    }

    /// Takes the model events raised since the last call, in the order Monaco fires them.
    pub fn take_model_events(&mut self) -> Vec<ModelEvent> {
        std::mem::take(&mut self.decorations.emitter.events)
    }

    /// Monaco's `validateRangeRelaxedNoAllocations`: both ends are clamped to the document, and the
    /// range is normalised.
    fn validate_range_relaxed(&self, range: Range) -> Range {
        let start: Position = self.validate_position_relaxed(range.start);
        let end: Position = self.validate_position_relaxed(range.end);
        Range::new(start, end)
    }

    fn resolved_range(&self, entry: &Entry) -> Range {
        self.node_range(entry.tree, entry.node)
    }

    /// `getNodeRange`.
    fn node_range(&self, tree: usize, node: usize) -> Range {
        let tree = &self.decorations.trees[tree];
        let (version, ranges) = &self.decorations.kept;
        if *version == self.version_id() {
            if let Some(range) = ranges.get(&tree.node(node).id) {
                return *range;
            }
        }
        let (start, end) = tree.resolved_offsets(node);
        self.range_at(start, end)
    }

    /// Takes a decoration out of its tree and forgets it. Nothing else changes.
    fn remove_entry(&mut self, id: u64) {
        self.decorations.kept.1.remove(&id);
        if let Some(entry) = self.decorations.entries.remove(&id) {
            self.decorations.trees[entry.tree].delete(entry.node);
        }
    }

    /// Adds a decoration with id `id` at the given (already validated) range, in the tree its options select.
    fn insert_decoration(
        &mut self,
        id: u64,
        owner_id: u32,
        range: Range,
        options: DecorationOptions,
    ) {
        let start = self.offset_at(range.start) as i64;
        let end = self.offset_at(range.end) as i64;
        let tree_index = options.tree();
        let tree = &mut self.decorations.trees[tree_index];
        let node = tree.new_node(id, start, end);
        apply_node_options(tree, node, owner_id, &options);
        tree.insert(node);
        self.decorations.entries.insert(
            id,
            Entry {
                tree: tree_index,
                node,
                owner_id,
                options,
            },
        );
    }
}

/// Monaco's `IntervalNode.setOptions`: the flags the tree keeps are derived from the options.
fn apply_node_options(
    tree: &mut IntervalTree,
    node: usize,
    owner_id: u32,
    options: &DecorationOptions,
) {
    let is_for_validation = matches!(
        options.class_name.as_deref(),
        Some("squiggly-error" | "squiggly-warning" | "squiggly-info")
    );
    tree.set_options(
        node,
        owner_id,
        is_for_validation,
        options.glyph_margin_class_name.is_some(),
        options.stickiness,
        options.collapse_on_replace_edit,
        options.affects_font(),
    );
}
