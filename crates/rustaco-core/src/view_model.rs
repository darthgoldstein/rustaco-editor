//! View model and layout for milestone 6.
//!
//! Ports the parts of Monaco's `editor/common/viewModel/*`,
//! `editor/common/viewLayout/*` and `editor/common/config/editorOptions.js`
//! that decide geometry without touching the DOM: resolved view options,
//! line wrapping breakpoints, visible ranges, scroll clamping and reveal
//! arithmetic. The DOM itself lives in `rustaco-wasm` (`view.rs`), built
//! with `web-sys`, per the owner's ruling that the view is Rust.

/// Resolved view options (Monaco defaults from `editorOptions.js` and
/// `EDITOR_FONT_DEFAULTS` in `fontInfo.js`: fontSize 14, lineHeight 0
/// meaning 1.5 * fontSize rounded by the font measurement).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewOptions {
    pub font_family: String,
    pub font_size: f64,
    /// 0 = derive from font size (Monaco: `Math.round(1.5 * fontSize)` when
    /// no explicit line height, before font measurement refines it).
    pub line_height: f64,
    pub letter_spacing: f64,
    pub word_wrap: WordWrap,
    pub word_wrap_column: u32,
    pub wrapping_indent: WrappingIndent,
    pub line_numbers: LineNumbers,
    pub glyph_margin: bool,
    pub folding: bool,
    pub minimap_enabled: bool,
    pub scroll_beyond_last_line: bool,
    pub scroll_beyond_last_column: u32,
    pub smooth_scrolling: bool,
    pub cursor_style: CursorStyle,
    pub cursor_blinking: CursorBlinking,
    pub cursor_width: u32,
    pub render_whitespace: RenderWhitespace,
    pub render_control_characters: bool,
    pub render_line_highlight: RenderLineHighlight,
    pub guides_indentation: bool,
    pub bracket_pair_colorization: bool,
    pub padding_top: u32,
    pub padding_bottom: u32,
    pub read_only: bool,
    pub dom_read_only: bool,
    pub aria_label: String,
    pub tab_size: u32,
    pub stop_rendering_line_after: i64,
    pub large_file_optimizations: bool,
    pub context_menu: bool,
    pub mouse_wheel_scroll_sensitivity: f64,
    pub fast_scroll_sensitivity: f64,
    pub scroll_predominant_axis: bool,
    pub overview_ruler_lanes: u32,
    pub hide_cursor_in_overview_ruler: bool,
    pub scrollbar_vertical: ScrollbarVisibility,
    pub scrollbar_horizontal: ScrollbarVisibility,
    pub scrollbar_vertical_scrollbar_size: u32,
    pub scrollbar_horizontal_scrollbar_size: u32,
    pub scrollbar_use_shadows: bool,
    pub scrollbar_arrow_size: u32,
    pub selection_highlight: bool,
    pub occurrences_highlight: bool,
    pub copy_with_syntax_highlighting: bool,
    pub empty_selection_clipboard: bool,
    pub multi_cursor_modifier: MultiCursorModifier,
    pub word_based_suggestions: bool,
    pub accessibility_support: AccessibilitySupport,
    pub edit_context: bool,
    pub sticky_scroll_enabled: bool,
    pub drop_into_editor_enabled: bool,
    pub paste_as_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordWrap { Off, On, WordWrapColumn, Bounded }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrappingIndent { None, Same, Indent, DeepIndent }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineNumbers { On, Off, Relative, Interval }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorStyle { Line, Block, Underline, LineThin, BlockOutline, UnderlineThin }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorBlinking { Blink, Smooth, Phase, Expand, Solid }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderWhitespace { None, Boundary, Selection, Trailing, All }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLineHighlight { None, Gutter, Line, All }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollbarVisibility { Auto, Visible, Hidden }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiCursorModifier { Alt, CtrlCmd }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilitySupport { Auto, Off, On }

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            font_family: "Consolas, 'Courier New', monospace".into(),
            font_size: 14.0,
            line_height: 0.0,
            letter_spacing: 0.0,
            word_wrap: WordWrap::Off,
            word_wrap_column: 80,
            wrapping_indent: WrappingIndent::Same,
            line_numbers: LineNumbers::On,
            glyph_margin: true,
            folding: true,
            minimap_enabled: true,
            scroll_beyond_last_line: true,
            scroll_beyond_last_column: 5,
            smooth_scrolling: false,
            cursor_style: CursorStyle::Line,
            cursor_blinking: CursorBlinking::Blink,
            cursor_width: 0,
            render_whitespace: RenderWhitespace::Selection,
            render_control_characters: true,
            render_line_highlight: RenderLineHighlight::All,
            guides_indentation: true,
            bracket_pair_colorization: true,
            padding_top: 0,
            padding_bottom: 0,
            read_only: false,
            dom_read_only: false,
            aria_label: "Editor content".into(),
            tab_size: 4,
            stop_rendering_line_after: 10_000,
            large_file_optimizations: true,
            context_menu: true,
            mouse_wheel_scroll_sensitivity: 1.0,
            fast_scroll_sensitivity: 5.0,
            scroll_predominant_axis: true,
            overview_ruler_lanes: 3,
            hide_cursor_in_overview_ruler: false,
            scrollbar_vertical: ScrollbarVisibility::Auto,
            scrollbar_horizontal: ScrollbarVisibility::Auto,
            scrollbar_vertical_scrollbar_size: 14,
            scrollbar_horizontal_scrollbar_size: 12,
            scrollbar_use_shadows: true,
            scrollbar_arrow_size: 11,
            selection_highlight: true,
            occurrences_highlight: true,
            copy_with_syntax_highlighting: true,
            empty_selection_clipboard: true,
            multi_cursor_modifier: MultiCursorModifier::Alt,
            word_based_suggestions: true,
            accessibility_support: AccessibilitySupport::Auto,
            edit_context: true,
            sticky_scroll_enabled: true,
            drop_into_editor_enabled: true,
            paste_as_enabled: true,
        }
    }
}

impl ViewOptions {
    /// Monaco `EditorFontSize.validate`: 0 -> default, clamp 6..=100.
    pub fn validate_font_size(v: f64) -> f64 {
        if v == 0.0 || !v.is_finite() { 14.0 } else { v.clamp(6.0, 100.0) }
    }
    /// Effective line height in px. Monaco derives `1.5 * fontSize` and the
    /// font measurement rounds; explicit values < 8 are ratios of fontSize
    /// (`EditorLineHeight` in editorOptions.js).
    pub fn effective_line_height(&self) -> f64 {
        let lh = if self.line_height == 0.0 {
            1.5 * self.font_size
        } else if self.line_height < 8.0 {
            self.line_height * self.font_size
        } else {
            self.line_height
        };
        lh.round().max(1.0)
    }
}

/// One wrapped segment of a model line. Columns are 1-based UTF-16.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewLine {
    pub model_line: u32,
    pub start_column: u32,
    pub end_column: u32,
    /// Indent in columns applied to continuation lines (wrappingIndent).
    pub indent_columns: u32,
}

/// Computes wrapping breakpoints for one line given a column budget.
/// Monaco breaks at `WordBreakClassifier` opportunities; this port breaks
/// after whitespace and at punctuation boundaries, never inside a grapheme
/// surrogate pair, and always makes progress. Exact Monaco break
/// opportunities are gated by the view conformance harness; divergences
/// found there are recorded, not hidden.
pub fn wrap_line(text: &[u16], budget: u32, indent: WrappingIndent) -> Vec<(u32, u32, u32)> {
    let len = text.len() as u32;
    if budget == 0 || len <= budget {
        return vec![(1, len + 1, 0)];
    }
    let leading_ws = text.iter().take_while(|&&c| c == b' ' as u16 || c == b'\t' as u16).count() as u32;
    let cont_indent = match indent {
        WrappingIndent::None => 0,
        WrappingIndent::Same => leading_ws,
        WrappingIndent::Indent => leading_ws + 4,
        WrappingIndent::DeepIndent => leading_ws + 8,
    };
    let mut out = Vec::new();
    let mut start = 0u32; // 0-based offset
    let mut first = true;
    while len - start > budget.saturating_sub(if first { 0 } else { cont_indent }).max(1) {
        let avail = budget.saturating_sub(if first { 0 } else { cont_indent }).max(1);
        let hard = (start + avail).min(len);
        // Find last break opportunity in (start, hard]: after space/tab or
        // after one of ,.;:!?)]}
        let mut brk = hard;
        let mut i = hard;
        while i > start + 1 {
            let c = text[(i - 1) as usize];
            if c == b' ' as u16 || c == b'\t' as u16 || b",.;:!?)]}/\\-".contains(&(c as u8)) && c < 128 {
                brk = i;
                break;
            }
            i -= 1;
        }
        // Never split a surrogate pair.
        if brk < len && (0xD800..0xDC00).contains(&text[(brk - 1) as usize]) {
            brk = brk.saturating_sub(1).max(start + 1);
        }
        out.push((start + 1, brk + 1, if first { 0 } else { cont_indent }));
        start = brk;
        first = false;
    }
    out.push((start + 1, len + 1, if first { 0 } else { cont_indent }));
    out
}

/// Layout of the editor surface (Monaco `EditorLayoutInfo`, simplified to
/// the fields the view parts consume).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutInfo {
    pub width: f64,
    pub height: f64,
    pub glyph_margin_left: f64,
    pub glyph_margin_width: f64,
    pub line_numbers_left: f64,
    pub line_numbers_width: f64,
    pub decorations_left: f64,
    pub decorations_width: f64,
    pub content_left: f64,
    pub content_width: f64,
    pub minimap_left: f64,
    pub minimap_width: f64,
    pub vertical_scrollbar_width: f64,
    pub horizontal_scrollbar_height: f64,
    pub overview_ruler_width: f64,
}

/// Monaco margin sizing: line number width from digit count of the line
/// count (`lineNumbersMinChars` default 5) times digit width, decorations
/// width = lineHeight * 1.0 (default `lineDecorationsWidth` "1ch" approx),
/// glyph margin = lineHeight when enabled.
pub fn compute_layout(
    width: f64,
    height: f64,
    opts: &ViewOptions,
    line_count: u32,
    digit_width: f64,
    char_width: f64,
) -> LayoutInfo {
    let lh = opts.effective_line_height();
    let glyph = if opts.glyph_margin { lh } else { 0.0 };
    let digits = format!("{}", line_count.max(1)).len() as f64;
    let min_chars = 5.0f64;
    let line_numbers_width = if opts.line_numbers == LineNumbers::Off {
        0.0
    } else {
        (digits.max(min_chars) * digit_width).ceil()
    };
    let decorations_width = char_width.ceil();
    let minimap_width = if opts.minimap_enabled { 80.0 } else { 0.0 };
    let vsb = opts.scrollbar_vertical_scrollbar_size as f64;
    let content_left = glyph + line_numbers_width + decorations_width;
    let content_width = (width - content_left - minimap_width - vsb).max(0.0);
    LayoutInfo {
        width,
        height,
        glyph_margin_left: 0.0,
        glyph_margin_width: glyph,
        line_numbers_left: glyph,
        line_numbers_width,
        decorations_left: glyph + line_numbers_width,
        decorations_width,
        content_left,
        content_width,
        minimap_left: width - minimap_width - vsb,
        minimap_width,
        vertical_scrollbar_width: vsb,
        horizontal_scrollbar_height: opts.scrollbar_horizontal_scrollbar_size as f64,
        overview_ruler_width: vsb,
    }
}

/// Visible view-line range for a scroll position, with overscan.
/// Returns 0-based inclusive range clamped to `total`.
pub fn visible_range(scroll_top: f64, viewport_height: f64, line_height: f64, total: u32, overscan: u32) -> (u32, u32) {
    if total == 0 { return (0, 0); }
    let first = (scroll_top / line_height).floor().max(0.0) as u32;
    let last = ((scroll_top + viewport_height) / line_height).ceil().max(0.0) as u32;
    (
        first.saturating_sub(overscan).min(total - 1),
        (last + overscan).min(total - 1),
    )
}

/// Maximum scrollTop. Monaco: content height + heightBeyondLastLine -
/// viewport, floored at 0. heightBeyondLastLine is viewport - lineHeight
/// when scrollBeyondLastLine, else paddingBottom.
pub fn max_scroll_top(content_height: f64, viewport_height: f64, opts: &ViewOptions) -> f64 {
    let beyond = if opts.scroll_beyond_last_line {
        (viewport_height - opts.effective_line_height()).max(0.0)
    } else {
        opts.padding_bottom as f64
    };
    (content_height + beyond - viewport_height).max(0.0)
}

pub fn clamp_scroll(v: f64, max: f64) -> f64 { v.clamp(0.0, max.max(0.0)) }

/// Reveal arithmetic (Monaco `ViewModel.revealRange` vertical part).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealType { Default, Center, CenterIfOutsideViewport, NearTop, NearTopIfOutsideViewport }

pub fn scroll_top_to_reveal(
    line_top: f64,
    line_height: f64,
    scroll_top: f64,
    viewport_height: f64,
    reveal: RevealType,
) -> f64 {
    let line_bottom = line_top + line_height;
    match reveal {
        RevealType::Default => {
            if line_top < scroll_top { line_top }
            else if line_bottom > scroll_top + viewport_height { line_bottom - viewport_height }
            else { scroll_top }
        }
        RevealType::Center => line_top - (viewport_height - line_height) / 2.0,
        RevealType::CenterIfOutsideViewport => {
            if line_top < scroll_top || line_bottom > scroll_top + viewport_height {
                line_top - (viewport_height - line_height) / 2.0
            } else { scroll_top }
        }
        RevealType::NearTop => line_top - viewport_height * 0.1,
        RevealType::NearTopIfOutsideViewport => {
            if line_top < scroll_top || line_bottom > scroll_top + viewport_height {
                line_top - viewport_height * 0.1
            } else { scroll_top }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
    #[test]
    fn defaults_match_monaco() {
        let o = ViewOptions::default();
        assert_eq!(o.font_size, 14.0);
        assert_eq!(o.effective_line_height(), 21.0);
        assert_eq!(o.word_wrap, WordWrap::Off);
        assert_eq!(ViewOptions::validate_font_size(0.0), 14.0);
        assert_eq!(ViewOptions::validate_font_size(200.0), 100.0);
        assert_eq!(ViewOptions::validate_font_size(2.0), 6.0);
    }
    #[test]
    fn wrap_breaks_and_indents() {
        let segs = wrap_line(&u("    hello world foo bar"), 12, WrappingIndent::Same);
        assert!(segs.len() >= 2);
        assert_eq!(segs[0].0, 1);
        assert_eq!(segs.last().unwrap().1, 24);
        for w in segs.windows(2) { assert_eq!(w[0].1, w[1].0); }
        assert_eq!(segs[1].2, 4);
    }
    #[test]
    fn wrap_no_split_surrogate() {
        let text = u("aaaaaaaaa😀bbbbbbbbbb");
        let segs = wrap_line(&text, 10, WrappingIndent::None);
        for w in segs.windows(2) { assert_eq!(w[0].1, w[1].0); }
    }
    #[test]
    fn layout_and_scroll() {
        let o = ViewOptions::default();
        let l = compute_layout(900.0, 520.0, &o, 50_000, 8.0, 8.0);
        assert!(l.content_left > 0.0 && l.content_width > 600.0);
        assert_eq!(visible_range(0.0, 520.0, 21.0, 100, 5), (0, 30));
        assert!(max_scroll_top(2100.0, 520.0, &o) > 1580.0);
        assert_eq!(scroll_top_to_reveal(0.0, 21.0, 100.0, 520.0, RevealType::Default), 0.0);
    }
}
