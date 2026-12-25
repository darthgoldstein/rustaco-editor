//! Monaco's folding contribution (`editor/contrib/folding/browser`):
//! `foldingRanges.js`, `indentRangeProvider.js`, `syntaxRangeProvider.js`,
//! `foldingModel.js`, `hiddenRangeModel.js`, `foldingDecorations.js` and the
//! actions of `folding.js`, ported to the core.
//!
//! The controller glue Monaco puts in `folding.js` — the 200 ms debounce of
//! range recomputation, collecting ranges from registered
//! `FoldingRangeProvider`s, mouse and key routing, reveal — lives in the
//! shell (`web/rustaco.js`), as with find. The state lives in `Contributions`
//! (actions.rs). Folding decorations are model decorations with Monaco's
//! descriptions and classes, owned by the editor, so they are observable
//! through `getAllDecorations` and drawn by the view like any other
//! decoration; their ranges track edits, which is what
//! `_currentFoldedOrManualRanges` reads when ranges are recomputed.

use crate::decorations::{DecorationOptions, MinimapOptions, NewDecoration};
use crate::editor::Editor;
use crate::js_regex::Regex;
use crate::language_config::escape_regexp;
use crate::language_support::LanguageSupport;
use crate::model::TextModel;
use crate::monarch::bundled_registry;
use crate::position::{Position, Range, Selection};
use crate::tracking::Stickiness;

const MAX_FOLDING_REGIONS: usize = 0xFFFF;
const MAX_LINE_NUMBER: usize = 0xFF_FFFF;

/// `FoldSource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldSource {
    Provider = 0,
    UserDefined = 1,
    Recovered = 2,
}

/// One `FoldRange` of `foldingRanges.js`.
#[derive(Debug, Clone, PartialEq)]
pub struct FoldRange {
    pub start: usize,
    pub end: usize,
    pub kind: Option<String>,
    pub collapsed: bool,
    pub source: FoldSource,
}

impl FoldRange {
    fn provider(start: usize, end: usize, kind: Option<String>) -> FoldRange {
        FoldRange {
            start,
            end,
            kind,
            collapsed: false,
            source: FoldSource::Provider,
        }
    }
    fn contains(&self, line: usize) -> bool {
        self.start <= line && line <= self.end
    }
    fn contained_by(&self, other: &FoldRange) -> bool {
        other.start <= self.start && other.end >= self.end
    }
}

/// `FoldingRegions`: the ranges in start-line order, with parent indices.
#[derive(Debug, Clone, Default)]
pub struct FoldingRegions {
    ranges: Vec<FoldRange>,
    parents: Vec<i64>,
}

impl FoldingRegions {
    fn from_ranges(ranges: Vec<FoldRange>) -> FoldingRegions {
        // `ensureParentIndices`, computed eagerly: it changes no result.
        let mut parents = Vec::with_capacity(ranges.len());
        let mut stack: Vec<usize> = Vec::new();
        for (i, range) in ranges.iter().enumerate() {
            while let Some(&top) = stack.last() {
                let parent = &ranges[top];
                if parent.start <= range.start && parent.end >= range.end {
                    break;
                }
                stack.pop();
            }
            parents.push(stack.last().map(|&i| i as i64).unwrap_or(-1));
            stack.push(i);
        }
        FoldingRegions { ranges, parents }
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }
    fn has_types(&self) -> bool {
        self.ranges.iter().any(|r| r.kind.is_some())
    }
    fn parent(&self, index: usize) -> i64 {
        self.parents.get(index).copied().unwrap_or(-1)
    }
    /// `findIndex`: the last region starting at or before `line`, or -1.
    fn find_index(&self, line: usize) -> i64 {
        let mut low = 0usize;
        let mut high = self.ranges.len();
        if high == 0 {
            return -1;
        }
        while low < high {
            let mid = (low + high) / 2;
            if line < self.ranges[mid].start {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        low as i64 - 1
    }
    /// `findRange`: the innermost region containing `line`, or -1.
    fn find_range(&self, line: usize) -> i64 {
        let mut index = self.find_index(line);
        if index >= 0 {
            if self.ranges[index as usize].end >= line {
                return index;
            }
            index = self.parent(index as usize);
            while index != -1 {
                if self.ranges[index as usize].contains(line) {
                    return index;
                }
                index = self.parent(index as usize);
            }
        }
        -1
    }
    /// `setCollapsedAllOfType`: whether any region has the type. Monaco
    /// reports a change even when the regions were already collapsed.
    fn set_collapsed_all_of_type(&mut self, kind: &str, collapsed: bool) -> bool {
        let mut changed = false;
        for range in &mut self.ranges {
            if range.kind.as_deref() == Some(kind) {
                range.collapsed = collapsed;
                changed = true;
            }
        }
        changed
    }

    /// `FoldingRegions.sanitizeAndMerge`. `selection_starts` are the start
    /// lines of the editor selections (`toSelectedLines`).
    fn sanitize_and_merge(
        a: Vec<FoldRange>,
        b: Vec<FoldRange>,
        max_line: usize,
        selection_starts: &[usize],
    ) -> Vec<FoldRange> {
        let starts_inside = |start: usize, end: usize| {
            selection_starts.iter().any(|&line| start <= line && line <= end)
        };
        let mut index_a = 0usize;
        let mut index_b = 0usize;
        let mut stacked: Vec<FoldRange> = Vec::new();
        let mut top: Option<FoldRange> = None;
        let mut prev_line = 0usize;
        let mut result: Vec<FoldRange> = Vec::new();
        while index_a < a.len() || index_b < b.len() {
            let next_a = a.get(index_a);
            let next_b = b.get(index_b);
            let mut use_range: Option<FoldRange> = None;
            if let Some(next_b) = next_b.filter(|b| next_a.is_none_or(|a| a.start >= b.start)) {
                let next_b = next_b.clone();
                if let Some(next_a) = next_a.filter(|a| a.start == next_b.start) {
                    if next_b.source == FoldSource::UserDefined {
                        use_range = Some(next_b);
                    } else {
                        let mut range = next_a.clone();
                        range.collapsed = next_b.collapsed
                            && (next_a.end == next_b.end
                                || !starts_inside(next_a.start + 1, next_a.end + 1));
                        range.source = FoldSource::Provider;
                        use_range = Some(range);
                    }
                    index_a += 1;
                } else {
                    let mut range = next_b;
                    if range.collapsed && range.source == FoldSource::Provider {
                        range.source = FoldSource::Recovered;
                    }
                    use_range = Some(range);
                }
                index_b += 1;
            } else if let Some(next_a) = next_a {
                // The user-folded B set takes precedence; look ahead in it
                // for a conflict.
                let mut scan = index_b;
                loop {
                    let prescan = b.get(scan);
                    match prescan {
                        None => {
                            use_range = Some(next_a.clone());
                            break;
                        }
                        Some(p) if p.start > next_a.end => {
                            use_range = Some(next_a.clone());
                            break;
                        }
                        Some(p)
                            if p.source == FoldSource::UserDefined && p.end > next_a.end =>
                        {
                            break; // the user range wins; skip this A range
                        }
                        Some(_) => scan += 1,
                    }
                }
                index_a += 1;
            }
            if let Some(range) = use_range {
                while top.as_ref().is_some_and(|t| t.end < range.start) {
                    top = stacked.pop();
                }
                if range.end > range.start
                    && range.start > prev_line
                    && range.end <= max_line
                    && top.as_ref().is_none_or(|t| t.end >= range.end)
                {
                    prev_line = range.start;
                    if let Some(t) = top.take() {
                        stacked.push(t);
                    }
                    top = Some(range.clone());
                    result.push(range);
                }
            }
        }
        result
    }
}

/// The editor options the folding contribution reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoldingOptions {
    pub enabled: bool,
    /// `foldingStrategy !== 'indentation'`.
    pub use_providers: bool,
    pub highlight: bool,
    pub imports_by_default: bool,
    pub maximum_regions: usize,
    pub show_controls: ShowFoldingControls,
    pub unfold_on_click_after_end_of_line: bool,
}

/// `showFoldingControls`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShowFoldingControls {
    #[default]
    Mouseover,
    Always,
    Never,
}

impl Default for FoldingOptions {
    fn default() -> Self {
        FoldingOptions {
            enabled: true,
            use_providers: true,
            highlight: true,
            imports_by_default: false,
            maximum_regions: 5000,
            show_controls: ShowFoldingControls::Mouseover,
            unfold_on_click_after_end_of_line: false,
        }
    }
}

/// One range a `FoldingRangeProvider` gave, with the provider's rank in the
/// ordered provider list (`collectSyntaxRanges`).
#[derive(Debug, Clone)]
pub struct ProviderRange {
    pub start: i64,
    pub end: i64,
    pub kind: Option<String>,
    pub rank: usize,
}

/// The payload of a folding action (`levels`, `direction`, `selectionLines`).
#[derive(Debug, Clone, Default)]
pub struct FoldingArgs {
    pub levels: Option<f64>,
    pub direction: Option<String>,
    /// 0-based start lines, as Monaco's argument takes them.
    pub selection_lines: Option<Vec<i64>>,
}

/// What a folding action asks the shell to do afterwards.
#[derive(Debug, Clone, Copy, Default)]
pub struct FoldingOutcome {
    /// `triggerFoldingModelChanged`: recompute the ranges (debounced).
    pub schedule_update: bool,
}

/// The folding state of one editor (`FoldingController` + `FoldingModel` +
/// `HiddenRangeModel`, without the timers).
#[derive(Debug, Clone, Default)]
pub(crate) struct FoldingState {
    regions: FoldingRegions,
    decoration_ids: Vec<u64>,
    has_folded_imports: bool,
    provider_id: Option<String>,
    restoring: bool,
}

impl FoldingState {
    pub(crate) fn model_changed(&mut self) {
        self.regions = FoldingRegions::default();
        self.decoration_ids.clear();
        self.has_folded_imports = false;
        self.provider_id = None;
    }
}

/// Whether `id` is one of the folding actions.
pub fn is_folding_action(id: &str) -> bool {
    matches!(
        id,
        "editor.fold"
            | "editor.unfold"
            | "editor.foldRecursively"
            | "editor.unfoldRecursively"
            | "editor.toggleFold"
            | "editor.toggleFoldRecursively"
            | "editor.foldAll"
            | "editor.unfoldAll"
            | "editor.foldAllExcept"
            | "editor.unfoldAllExcept"
            | "editor.foldAllBlockComments"
            | "editor.foldAllMarkerRegions"
            | "editor.unfoldAllMarkerRegions"
            | "editor.gotoParentFold"
            | "editor.gotoPreviousFold"
            | "editor.gotoNextFold"
            | "editor.createFoldingRangeFromSelection"
            | "editor.removeManualFoldingRanges"
            | "editor.toggleImportFold"
    ) || (id.starts_with("editor.foldLevel")
        && id["editor.foldLevel".len()..]
            .parse::<usize>()
            .is_ok_and(|level| (1..=7).contains(&level)))
}

// ---------------------------------------------------------------------------
// Range providers
// ---------------------------------------------------------------------------

/// `computeIndentLevel` of `model/utils.js`. -1 for a whitespace-only line.
fn indent_level(line: &[u16], tab_size: usize) -> i64 {
    let mut indent = 0i64;
    let tab = tab_size.max(1) as i64;
    for &ch in line {
        match ch {
            32 => indent += 1,
            9 => indent = indent - indent % tab + tab,
            _ => return indent,
        }
    }
    -1
}

/// `RangesCollector` of `indentRangeProvider.js`, with the region limit.
struct IndentCollector {
    starts: Vec<usize>,
    ends: Vec<usize>,
    indent_occurrences: Vec<usize>,
    limit: usize,
}

impl IndentCollector {
    fn insert_first(&mut self, start: usize, end: usize, indent: i64) {
        if start > MAX_LINE_NUMBER || end > MAX_LINE_NUMBER {
            return;
        }
        self.starts.push(start);
        self.ends.push(end);
        if (0..1000).contains(&indent) {
            let indent = indent as usize;
            if self.indent_occurrences.len() <= indent {
                self.indent_occurrences.resize(indent + 1, 0);
            }
            self.indent_occurrences[indent] += 1;
        }
    }
    fn to_ranges(self, model: &TextModel) -> Vec<FoldRange> {
        let length = self.starts.len();
        if length <= self.limit {
            return (0..length)
                .rev()
                .map(|i| FoldRange::provider(self.starts[i], self.ends[i], None))
                .collect();
        }
        let mut entries = 0usize;
        let mut max_indent = self.indent_occurrences.len();
        for (i, &n) in self.indent_occurrences.iter().enumerate() {
            if n > 0 {
                if n + entries > self.limit {
                    max_indent = i;
                    break;
                }
                entries += n;
            }
        }
        let tab_size = model.options().tab_size as usize;
        let mut out = Vec::with_capacity(self.limit);
        for i in (0..length).rev() {
            if out.len() >= self.limit {
                break;
            }
            let start = self.starts[i];
            let line = model.line_content_units(start).unwrap_or_default();
            let indent = indent_level(&line, tab_size);
            if indent < max_indent as i64 || (indent == max_indent as i64 && entries < self.limit)
            {
                if indent == max_indent as i64 {
                    entries += 1;
                }
                out.push(FoldRange::provider(start, self.ends[i], None));
            }
        }
        out
    }
}

/// Case-insensitive "region" in a line's UTF-16 units.
fn contains_region(content: &[u16]) -> bool {
    const NEEDLE: &[u8] = b"region";
    // First-byte prefilter: most lines have no `r` at all.
    content.iter().enumerate().any(|(i, &c)| {
        (c == b'r' as u16 || c == b'R' as u16)
            && content.len() - i >= NEEDLE.len()
            && content[i..i + NEEDLE.len()]
                .iter()
                .zip(NEEDLE)
                .all(|(&c, &n)| c < 128 && (c as u8).eq_ignore_ascii_case(&n))
    })
}

/// `computeRanges` of `indentRangeProvider.js`.
fn indent_ranges(model: &TextModel, support: &LanguageSupport, limit: usize) -> Vec<FoldRange> {
    let tab_size = model.options().tab_size as usize;
    let off_side = support.folding_off_side;
    let markers = support.folding_markers.as_ref();
    let mut result = IndentCollector {
        starts: Vec::new(),
        ends: Vec::new(),
        indent_occurrences: Vec::new(),
        limit,
    };
    struct Previous {
        indent: i64,
        end_above: usize,
        line: usize,
    }
    let line_count = model.line_count();
    let mut previous_regions = vec![Previous {
        indent: -1,
        end_above: line_count + 1,
        line: line_count + 1,
    }];
    let mut content: Vec<u16> = Vec::new();
    for line in (1..=line_count).rev() {
        model.line_content_units_into(line, &mut content);
        let indent = indent_level(&content, tab_size);
        if indent == -1 {
            if off_side {
                if let Some(previous) = previous_regions.last_mut() {
                    previous.end_above = line;
                }
            }
            continue;
        }
        let (mut is_start, mut is_end) = (false, false);
        // The marker regexes are the expensive part of this scan on a
        // large file; bundled patterns only match "region" lines.
        let markers = markers.filter(|m| !m.region_only() || contains_region(&content));
        if let Some(markers) = markers {
            if let Some(combined) = &markers.combined {
                if let Some(m) = combined.exec(&content, 0) {
                    if m.groups.first().copied().flatten().is_some() {
                        is_start = true;
                    } else {
                        is_end = true;
                    }
                }
            } else {
                is_start = markers.start.test(&content, 0);
                if !is_start {
                    is_end = markers.end.test(&content, 0);
                }
            }
        }
        if is_start || is_end {
            if is_start {
                let mut i = previous_regions.len() - 1;
                while i > 0 && previous_regions[i].indent != -2 {
                    i -= 1;
                }
                if i > 0 {
                    previous_regions.truncate(i + 1);
                    let previous = &mut previous_regions[i];
                    result.insert_first(line, previous.line, indent);
                    previous.line = line;
                    previous.indent = indent;
                    previous.end_above = line;
                    continue;
                }
            } else {
                previous_regions.push(Previous {
                    indent: -2,
                    end_above: line,
                    line,
                });
                continue;
            }
        }
        if previous_regions.last().unwrap().indent > indent {
            while previous_regions.last().unwrap().indent > indent {
                previous_regions.pop();
            }
            let end_line = previous_regions.last().unwrap().end_above - 1;
            if end_line >= line + 1 {
                result.insert_first(line, end_line, indent);
            }
        }
        if previous_regions.last().unwrap().indent == indent {
            previous_regions.last_mut().unwrap().end_above = line;
        } else {
            previous_regions.push(Previous {
                indent,
                end_above: line,
                line,
            });
        }
    }
    result.to_ranges(model)
}

/// `sanitizeRanges` of `syntaxRangeProvider.js`, with its limit collector.
fn syntax_ranges(ranges: Vec<ProviderRange>, line_count: usize, limit: usize) -> Vec<FoldRange> {
    let mut data: Vec<ProviderRange> = ranges
        .into_iter()
        .filter(|r| r.start > 0 && r.end > r.start && r.end <= line_count as i64)
        .collect();
    data.sort_by(|a, b| a.start.cmp(&b.start).then(a.rank.cmp(&b.rank)));
    // The collector keeps (start, end, kind, nesting level).
    let mut collected: Vec<(usize, usize, Option<String>, usize)> = Vec::new();
    let mut level_counts: Vec<usize> = Vec::new();
    let add = |collected: &mut Vec<(usize, usize, Option<String>, usize)>,
                   level_counts: &mut Vec<usize>,
                   entry: &ProviderRange,
                   level: usize| {
        let (start, end) = (entry.start as usize, entry.end as usize);
        if start > MAX_LINE_NUMBER || end > MAX_LINE_NUMBER {
            return;
        }
        collected.push((start, end, entry.kind.clone(), level));
        if level < 30 {
            if level_counts.len() <= level {
                level_counts.resize(level + 1, 0);
            }
            level_counts[level] += 1;
        }
    };
    let mut top: Option<ProviderRange> = None;
    let mut previous: Vec<ProviderRange> = Vec::new();
    for entry in data {
        match &top {
            None => {
                add(&mut collected, &mut level_counts, &entry, previous.len());
                top = Some(entry);
            }
            Some(current) => {
                if entry.start > current.start {
                    if entry.end <= current.end {
                        previous.push(current.clone());
                        add(&mut collected, &mut level_counts, &entry, previous.len());
                        top = Some(entry);
                    } else {
                        if entry.start > current.end {
                            let mut popped = previous.pop();
                            while popped
                                .as_ref()
                                .is_some_and(|p| entry.start > p.end)
                            {
                                popped = previous.pop();
                            }
                            if let Some(p) = popped {
                                previous.push(p);
                            }
                        }
                        add(&mut collected, &mut level_counts, &entry, previous.len());
                        top = Some(entry);
                    }
                }
            }
        }
    }
    if collected.len() <= limit {
        return collected
            .into_iter()
            .map(|(s, e, k, _)| FoldRange::provider(s, e, k))
            .collect();
    }
    let mut entries = 0usize;
    let mut max_level = level_counts.len();
    for (i, &n) in level_counts.iter().enumerate() {
        if n > 0 {
            if n + entries > limit {
                max_level = i;
                break;
            }
            entries += n;
        }
    }
    let mut out = Vec::with_capacity(limit);
    for (start, end, kind, level) in collected {
        if out.len() >= limit {
            break;
        }
        if level < max_level || (level == max_level && entries < limit) {
            if level == max_level {
                entries += 1;
            }
            out.push(FoldRange::provider(start, end, kind));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Decorations (`foldingDecorations.js`)
// ---------------------------------------------------------------------------

fn decoration_option(
    options: &FoldingOptions,
    collapsed: bool,
    hidden: bool,
    manual: bool,
) -> DecorationOptions {
    let mut option = DecorationOptions {
        stickiness: Stickiness::AlwaysGrowsWhenTypingAtEdges,
        ..DecorationOptions::default()
    };
    if hidden {
        option.description = Some("folding-hidden-range-decoration".into());
        option.stickiness = Stickiness::NeverGrowsWhenTypingAtEdges;
        return option;
    }
    let highlighted = options.highlight;
    let (description, first_line, tooltip): (&str, Option<String>, Option<&str>) =
        if options.show_controls == ShowFoldingControls::Never {
            if collapsed {
                (
                    "folding-no-controls-range-decoration",
                    None,
                    Some("Click to expand the range."),
                )
            } else {
                ("folding-no-controls-range-decoration", None, None)
            }
        } else if collapsed {
            let icon = if manual {
                "codicon codicon-folding-manual-collapsed"
            } else {
                "codicon codicon-folding-collapsed"
            };
            (
                match (manual, highlighted) {
                    (true, true) => "folding-manually-collapsed-highlighted-visual-decoration",
                    (true, false) => "folding-manually-collapsed-visual-decoration",
                    (false, true) => "folding-collapsed-highlighted-visual-decoration",
                    (false, false) => "folding-collapsed-visual-decoration",
                },
                Some(icon.into()),
                Some("Click to expand the range."),
            )
        } else if options.show_controls == ShowFoldingControls::Mouseover {
            let icon = if manual {
                "codicon codicon-folding-manual-expanded"
            } else {
                "codicon codicon-folding-expanded"
            };
            (
                if manual {
                    "folding-manually-expanded-auto-hide-visual-decoration"
                } else {
                    "folding-expanded-auto-hide-visual-decoration"
                },
                Some(icon.into()),
                Some("Click to collapse the range."),
            )
        } else {
            let icon = if manual {
                "alwaysShowFoldIcons codicon codicon-folding-manual-expanded"
            } else {
                "alwaysShowFoldIcons codicon codicon-folding-expanded"
            };
            (
                if manual {
                    "folding-manually-expanded-visual-decoration"
                } else {
                    "folding-expanded-visual-decoration"
                },
                Some(icon.into()),
                Some("Click to collapse the range."),
            )
        };
    option.description = Some(description.into());
    option.is_whole_line = true;
    option.first_line_decoration_class_name = first_line;
    option.lines_decorations_tooltip = tooltip.map(str::to_string);
    if collapsed {
        option.after_content_class_name = Some("inline-folded".into());
        if highlighted {
            option.class_name = Some("folded-background".into());
            option.minimap = Some(MinimapOptions {
                color: "editor.foldBackground".into(),
                dark_color: String::new(),
                position: Some(1),
                section_header_style: None,
                section_header_text: None,
            });
        }
    } else if !manual && options.show_controls != ShowFoldingControls::Never {
        // The expanded provider decorations never grow at the edges; the
        // manual and no-controls ones always grow.
        option.stickiness = Stickiness::NeverGrowsWhenTypingAtEdges;
    }
    option
}

// ---------------------------------------------------------------------------
// The editor side
// ---------------------------------------------------------------------------

impl Editor {
    pub fn folding_options(&self) -> FoldingOptions {
        self.contrib.options.folding
    }

    /// The hidden ranges (`HiddenRangeModel.hiddenRanges`): the lines a
    /// collapsed region hides, from the decoration ranges so they track
    /// edits between recomputations.
    pub fn folding_hidden_ranges(&self) -> Vec<(usize, usize)> {
        let state = &self.contrib.folding;
        let mut hidden = Vec::new();
        let mut last_start = usize::MAX;
        let mut last_end = 0usize;
        for (i, range) in state.regions.ranges.iter().enumerate() {
            if !range.collapsed {
                continue;
            }
            let (start, end) = match state
                .decoration_ids
                .get(i)
                .and_then(|id| self.model.decoration_range(*id))
            {
                Some(decoration) => (decoration.start.line, decoration.end.line),
                None => (range.start, range.end),
            };
            let start = start + 1;
            if last_start <= start && end <= last_end {
                continue;
            }
            if start <= end {
                hidden.push((start, end));
            }
            last_start = start;
            last_end = end;
        }
        hidden
    }

    pub fn folding_is_hidden(&self, line: usize) -> bool {
        self.folding_hidden_ranges()
            .iter()
            .any(|&(s, e)| s <= line && line <= e)
    }

    /// The regions as `(start, end, collapsed, kind, source)` for the shell.
    pub fn folding_regions(&self) -> Vec<(usize, usize, bool, Option<String>, u8)> {
        self.contrib
            .folding
            .regions
            .ranges
            .iter()
            .map(|r| (r.start, r.end, r.collapsed, r.kind.clone(), r.source as u8))
            .collect()
    }

    pub fn folding_provider_id(&self) -> Option<&str> {
        self.contrib.folding.provider_id.as_deref()
    }

    /// The indentation model's regions for sticky scroll
    /// (`IndentRangeProvider`), computed without touching the folding
    /// controller's own regions.
    pub fn indent_folding_regions(&self) -> Vec<(usize, usize)> {
        let registry = bundled_registry();
        let support = LanguageSupport::get(&registry, self.model.language_id())
            .unwrap_or_else(|_| {
                LanguageSupport::get(&registry, "plaintext").expect("plaintext support")
            });
        let limit = self
            .folding_options()
            .maximum_regions
            .min(MAX_FOLDING_REGIONS);
        FoldingRegions::from_ranges(indent_ranges(&self.model, &support, limit))
            .ranges
            .iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    /// Folding turned off, or the model went away: the decorations and the
    /// hidden areas go with it (`FoldingController.onModelChanged`).
    pub fn folding_disable(&mut self) {
        let ids = std::mem::take(&mut self.contrib.folding.decoration_ids);
        if !ids.is_empty() {
            self.model.delta_decorations(self.owner_id, &ids, &[]);
        }
        self.contrib.folding.model_changed();
    }

    /// One recomputation (`triggerFoldingModelChanged`'s task): the provider
    /// ranges when a syntax provider answered, otherwise the indent ranges,
    /// merged with the folded and manual ranges the decorations track.
    /// `provider_id` is `syntax` when providers are in use, else `indent`.
    pub fn folding_update(
        &mut self,
        provider_ranges: Option<Vec<ProviderRange>>,
        provider_id: &str,
    ) {
        let options = self.folding_options();
        if !options.enabled || self.model.is_too_large_for_tokenization() {
            return;
        }
        self.contrib.folding.provider_id = Some(provider_id.to_string());
        let limit = options.maximum_regions.min(MAX_FOLDING_REGIONS);
        let mut new_regions = match provider_ranges {
            Some(ranges) => FoldingRegions::from_ranges(syntax_ranges(
                ranges,
                self.model.line_count(),
                limit,
            )),
            None => {
                let registry = bundled_registry();
                let support = LanguageSupport::get(&registry, self.model.language_id())
                    .unwrap_or_else(|_| {
                        LanguageSupport::get(&registry, "plaintext")
                            .expect("plaintext support")
                    });
                FoldingRegions::from_ranges(indent_ranges(&self.model, &support, limit))
            }
        };
        if options.imports_by_default && !self.contrib.folding.has_folded_imports {
            if new_regions.set_collapsed_all_of_type("imports", true) {
                self.contrib.folding.has_folded_imports = true;
            }
        }
        let selections = self.cursors.selections();
        let selection_starts: Vec<usize> =
            selections.iter().map(|s| s.range().start.line).collect();
        let folded_or_manual = self.current_folded_or_manual_ranges(&selection_starts);
        let merged = FoldingRegions::sanitize_and_merge(
            new_regions.ranges,
            folded_or_manual,
            self.model.line_count(),
            &selection_starts,
        );
        self.folding_update_post(FoldingRegions::from_ranges(merged));
    }

    /// `_currentFoldedOrManualRanges`, reading the decoration ranges.
    fn current_folded_or_manual_ranges(&self, selection_starts: &[usize]) -> Vec<FoldRange> {
        let state = &self.contrib.folding;
        let mut folded = Vec::new();
        for (i, range) in state.regions.ranges.iter().enumerate() {
            if range.collapsed || range.source != FoldSource::Provider {
                let Some(decoration) = state
                    .decoration_ids
                    .get(i)
                    .and_then(|id| self.model.decoration_range(*id))
                else {
                    continue;
                };
                let mut collapsed = range.collapsed;
                if collapsed
                    && selection_starts
                        .iter()
                        .any(|&line| decoration.start.line + 1 <= line && line <= decoration.end.line)
                {
                    collapsed = false;
                }
                folded.push(FoldRange {
                    start: decoration.start.line,
                    end: decoration.end.line,
                    kind: range.kind.clone(),
                    collapsed,
                    source: range.source,
                });
            }
        }
        folded
    }

    /// `FoldingModel.updatePost`: new decorations for the regions, then the
    /// hidden areas (and the selections they move) follow.
    fn folding_update_post(&mut self, new_regions: FoldingRegions) {
        let options = self.folding_options();
        let mut decorations = Vec::with_capacity(new_regions.len());
        let mut last_hidden = 0usize;
        for range in &new_regions.ranges {
            let manual = range.source != FoldSource::Provider;
            decorations.push(NewDecoration {
                range: Range::new(
                    Position::new(
                        range.start,
                        self.model.line_max_column(range.start).unwrap_or(1),
                    ),
                    Position::new(
                        range.end,
                        self.model.line_max_column(range.end).unwrap_or(1) + 1,
                    ),
                ),
                options: decoration_option(
                    &options,
                    range.collapsed,
                    range.end <= last_hidden,
                    manual,
                ),
            });
            if range.collapsed && range.end > last_hidden {
                last_hidden = range.end;
            }
        }
        let old_ids = std::mem::take(&mut self.contrib.folding.decoration_ids);
        let ids = self
            .model
            .delta_decorations(self.owner_id, &old_ids, &decorations);
        self.contrib.folding.decoration_ids = ids;
        self.contrib.folding.regions = new_regions;
        self.adjust_selections_to_hidden();
    }

    /// `HiddenRangeModel.adjustSelections` through `onHiddenRangesChanges`:
    /// a selection end inside a hidden range moves to the end of the
    /// collapsed line. Nothing moves when nothing is hidden, or while a
    /// view state is being restored.
    fn adjust_selections_to_hidden(&mut self) {
        if self.contrib.folding.restoring {
            return;
        }
        let hidden = self.folding_hidden_ranges();
        if hidden.is_empty() {
            return;
        }
        let adjust = |line: usize| {
            hidden
                .iter()
                .find(|&&(s, e)| s <= line && line <= e)
                .map(|&(s, _)| s - 1)
        };
        let selections = self.cursors.selections();
        let mut changed = false;
        let adjusted: Vec<Selection> = selections
            .iter()
            .map(|selection| {
                let range = selection.range();
                let mut start = range.start;
                let mut end = range.end;
                if let Some(line) = adjust(start.line) {
                    start = Position::new(line, self.model.line_max_column(line).unwrap_or(1));
                    changed = true;
                }
                if let Some(line) = adjust(end.line) {
                    end = Position::new(line, self.model.line_max_column(line).unwrap_or(1));
                    changed = true;
                }
                // `Selection.setStartPosition` / `setEndPosition` keep the
                // direction: the anchor is the start of a forward selection
                // and the end of a backward one.
                if selection.anchor <= selection.active {
                    Selection {
                        anchor: start,
                        active: end,
                    }
                } else {
                    Selection {
                        anchor: end,
                        active: start,
                    }
                }
            })
            .collect();
        if changed {
            self.set_selections(&adjusted);
        }
    }

    /// `FoldingModel.toggleCollapseState`.
    fn toggle_collapse_state(&mut self, mut indices: Vec<usize>) {
        if indices.is_empty() {
            return;
        }
        indices.sort_unstable();
        let options = self.folding_options();
        // The decoration updates of `toggleCollapseState`: every region up
        // to the last toggled one's end gets its option recomputed, because
        // hidden-ness may have changed.
        let mut dirty_end = 0i64;
        let mut last_hidden = 0usize;
        let mut k = 0usize;
        let mut processed: Vec<u64> = Vec::new();
        let update_until = |editor: &mut Editor,
                            k: &mut usize,
                            last_hidden: &mut usize,
                            dirty_end: i64,
                            index: usize| {
            while *k < index {
                let range = editor.contrib.folding.regions.ranges[*k].clone();
                if range.end as i64 <= dirty_end {
                    if let Some(&id) = editor.contrib.folding.decoration_ids.get(*k) {
                        let manual = range.source != FoldSource::Provider;
                        editor.model.change_decoration_options(
                            id,
                            decoration_option(
                                &options,
                                range.collapsed,
                                range.end <= *last_hidden,
                                manual,
                            ),
                        );
                    }
                }
                if range.collapsed && range.end > *last_hidden {
                    *last_hidden = range.end;
                }
                *k += 1;
            }
        };
        for index in indices {
            let Some(&id) = self.contrib.folding.decoration_ids.get(index) else {
                continue;
            };
            if processed.contains(&id) {
                continue;
            }
            processed.push(id);
            update_until(self, &mut k, &mut last_hidden, dirty_end, index);
            let range = &mut self.contrib.folding.regions.ranges[index];
            range.collapsed = !range.collapsed;
            dirty_end = dirty_end.max(range.end as i64);
        }
        let length = self.contrib.folding.regions.len();
        update_until(self, &mut k, &mut last_hidden, dirty_end, length);
        self.adjust_selections_to_hidden();
    }

    // -- Region queries (`FoldingModel`) ------------------------------------

    fn region_at_line(&self, line: usize) -> Option<usize> {
        let index = self.contrib.folding.regions.find_range(line);
        (index >= 0).then_some(index as usize)
    }

    fn all_regions_at_line(
        &self,
        line: usize,
        filter: impl Fn(&FoldRange, usize) -> bool,
    ) -> Vec<usize> {
        let regions = &self.contrib.folding.regions;
        let mut result = Vec::new();
        let mut index = regions.find_range(line);
        let mut level = 1usize;
        while index >= 0 {
            let range = &regions.ranges[index as usize];
            if filter(range, level) {
                result.push(index as usize);
            }
            level += 1;
            index = regions.parent(index as usize);
        }
        result
    }

    fn regions_inside(
        &self,
        region: Option<usize>,
        filter: impl Fn(&FoldRange, usize) -> bool,
    ) -> Vec<usize> {
        let regions = &self.contrib.folding.regions;
        let start = region.map(|i| i + 1).unwrap_or(0);
        let end_line = region
            .map(|i| regions.ranges[i].end)
            .unwrap_or(usize::MAX);
        let mut result = Vec::new();
        let mut level_stack: Vec<usize> = Vec::new();
        for i in start..regions.len() {
            let range = &regions.ranges[i];
            if range.start >= end_line {
                break;
            }
            while level_stack
                .last()
                .is_some_and(|&top| !range.contained_by(&regions.ranges[top]))
            {
                level_stack.pop();
            }
            level_stack.push(i);
            if filter(range, level_stack.len()) {
                result.push(i);
            }
        }
        result
    }

    // -- Collapse-state helpers (`foldingModel.js`) --------------------------

    fn toggle_at(&mut self, levels: f64, line_numbers: &[usize]) {
        let mut to_toggle = Vec::new();
        for &line in line_numbers {
            if let Some(index) = self.region_at_line(line) {
                let collapse = !self.contrib.folding.regions.ranges[index].collapsed;
                to_toggle.push(index);
                if levels > 1.0 {
                    to_toggle.extend(self.regions_inside(Some(index), |r, level| {
                        r.collapsed != collapse && (level as f64) < levels
                    }));
                }
            }
        }
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_levels_down(
        &mut self,
        collapse: bool,
        levels: f64,
        line_numbers: Option<&[usize]>,
    ) {
        let mut to_toggle = Vec::new();
        match line_numbers {
            Some(lines) if !lines.is_empty() => {
                for &line in lines {
                    if let Some(index) = self.region_at_line(line) {
                        if self.contrib.folding.regions.ranges[index].collapsed != collapse {
                            to_toggle.push(index);
                        }
                        if levels > 1.0 {
                            to_toggle.extend(self.regions_inside(Some(index), |r, level| {
                                r.collapsed != collapse && (level as f64) < levels
                            }));
                        }
                    }
                }
            }
            _ => {
                to_toggle.extend(self.regions_inside(None, |r, level| {
                    r.collapsed != collapse && (level as f64) < levels
                }));
            }
        }
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_levels_up(&mut self, collapse: bool, levels: f64, line_numbers: &[usize]) {
        let mut to_toggle = Vec::new();
        for &line in line_numbers {
            to_toggle.extend(
                self.all_regions_at_line(line, |r, level| {
                    r.collapsed != collapse && (level as f64) <= levels
                }),
            );
        }
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_up(&mut self, collapse: bool, line_numbers: &[usize]) {
        let mut to_toggle = Vec::new();
        for &line in line_numbers {
            let regions = self.all_regions_at_line(line, |r, _| r.collapsed != collapse);
            if let Some(&first) = regions.first() {
                to_toggle.push(first);
            }
        }
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_at_level(&mut self, level: usize, collapse: bool, blocked: &[usize]) {
        let to_toggle = self.regions_inside(None, |r, l| {
            l == level
                && r.collapsed != collapse
                && !blocked.iter().any(|&line| r.contains(line))
        });
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_for_rest(&mut self, collapse: bool, blocked: &[usize]) {
        let mut filtered: Vec<FoldRange> = Vec::new();
        for &line in blocked {
            let regions = self.all_regions_at_line(line, |_, _| true);
            if let Some(&first) = regions.first() {
                filtered.push(self.contrib.folding.regions.ranges[first].clone());
            }
        }
        let to_toggle = self.regions_inside(None, |r, _| {
            filtered
                .iter()
                .all(|f| !f.contained_by(r) && !r.contained_by(f))
                && r.collapsed != collapse
        });
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_for_matching_lines(&mut self, pattern: &Regex, collapse: bool) {
        let mut to_toggle = Vec::new();
        for i in (0..self.contrib.folding.regions.len()).rev() {
            let range = &self.contrib.folding.regions.ranges[i];
            if collapse != range.collapsed {
                let line = self
                    .model
                    .line_content_units(range.start)
                    .unwrap_or_default();
                if pattern.test(&line, 0) {
                    to_toggle.push(i);
                }
            }
        }
        self.toggle_collapse_state(to_toggle);
    }

    fn set_collapse_for_type(&mut self, kind: &str, collapse: bool) {
        let to_toggle: Vec<usize> = (0..self.contrib.folding.regions.len())
            .rev()
            .filter(|&i| {
                let range = &self.contrib.folding.regions.ranges[i];
                collapse != range.collapsed && range.kind.as_deref() == Some(kind)
            })
            .collect();
        self.toggle_collapse_state(to_toggle);
    }

    // -- Actions -------------------------------------------------------------

    fn selected_lines(&self) -> Vec<usize> {
        self.cursors
            .selections()
            .iter()
            .map(|s| s.range().start.line)
            .collect()
    }

    /// Runs a folding action by id, after the shell has let the debounced
    /// recomputation settle (`FoldingAction.runEditorCommand`). `None` when
    /// the id is not a folding action or folding is off.
    pub fn run_folding_action(
        &mut self,
        id: &str,
        args: &FoldingArgs,
    ) -> Option<FoldingOutcome> {
        if !is_folding_action(id) || !self.folding_options().enabled {
            return None;
        }
        let mut outcome = FoldingOutcome::default();
        let line_numbers = |editor: &Editor| -> Vec<usize> {
            match &args.selection_lines {
                Some(lines) => lines.iter().map(|l| (l + 1).max(0) as usize).collect(),
                None => editor.selected_lines(),
            }
        };
        match id {
            "editor.unfold" => {
                let levels = args.levels.filter(|l| *l != 0.0).unwrap_or(1.0);
                let lines = line_numbers(self);
                if args.direction.as_deref() == Some("up") {
                    self.set_collapse_levels_up(false, levels, &lines);
                } else {
                    self.set_collapse_levels_down(false, levels, Some(&lines));
                }
            }
            "editor.unfoldRecursively" => {
                let lines = self.selected_lines();
                self.set_collapse_levels_down(false, f64::MAX, Some(&lines));
            }
            "editor.fold" => {
                let lines = line_numbers(self);
                if args.levels.is_none() && args.direction.is_none() {
                    self.set_collapse_up(true, &lines);
                } else if args.direction.as_deref() == Some("up") {
                    let levels = args.levels.filter(|l| *l != 0.0).unwrap_or(1.0);
                    self.set_collapse_levels_up(true, levels, &lines);
                } else {
                    let levels = args.levels.filter(|l| *l != 0.0).unwrap_or(1.0);
                    self.set_collapse_levels_down(true, levels, Some(&lines));
                }
            }
            "editor.toggleFold" => {
                let lines = self.selected_lines();
                self.toggle_at(1.0, &lines);
            }
            "editor.foldRecursively" => {
                let lines = self.selected_lines();
                self.set_collapse_levels_down(true, f64::MAX, Some(&lines));
            }
            "editor.toggleFoldRecursively" => {
                let lines = self.selected_lines();
                self.toggle_at(f64::MAX, &lines);
            }
            "editor.foldAllBlockComments" => {
                if self.contrib.folding.regions.has_types() {
                    self.set_collapse_for_type("comment", true);
                } else {
                    let registry = bundled_registry();
                    if let Ok(support) =
                        LanguageSupport::get(&registry, self.model.language_id())
                    {
                        if let Some(token) = &support.pairs.block_comment_start {
                            let token = String::from_utf16_lossy(token);
                            let source = format!("^\\s*{}", escape_regexp(&token));
                            if let Ok(pattern) =
                                Regex::new(&source.encode_utf16().collect::<Vec<_>>(), "")
                            {
                                self.set_collapse_for_matching_lines(&pattern, true);
                            }
                        }
                    }
                }
            }
            "editor.foldAllMarkerRegions" | "editor.unfoldAllMarkerRegions" => {
                let collapse = id == "editor.foldAllMarkerRegions";
                if self.contrib.folding.regions.has_types() {
                    self.set_collapse_for_type("region", collapse);
                } else {
                    let registry = bundled_registry();
                    if let Ok(support) =
                        LanguageSupport::get(&registry, self.model.language_id())
                    {
                        if let Some(markers) = &support.folding_markers {
                            if let Ok(pattern) = Regex::new(
                                &markers.start_source.encode_utf16().collect::<Vec<_>>(),
                                &markers.start_flags,
                            ) {
                                self.set_collapse_for_matching_lines(&pattern, collapse);
                            }
                        }
                    }
                }
            }
            "editor.foldAllExcept" => {
                let lines = self.selected_lines();
                self.set_collapse_for_rest(true, &lines);
            }
            "editor.unfoldAllExcept" => {
                let lines = self.selected_lines();
                self.set_collapse_for_rest(false, &lines);
            }
            "editor.foldAll" => self.set_collapse_levels_down(true, f64::MAX, None),
            "editor.unfoldAll" => self.set_collapse_levels_down(false, f64::MAX, None),
            "editor.gotoParentFold" | "editor.gotoPreviousFold" | "editor.gotoNextFold" => {
                let lines = self.selected_lines();
                if let Some(&line) = lines.first() {
                    let target = match id {
                        "editor.gotoParentFold" => self.parent_fold_line(line),
                        "editor.gotoPreviousFold" => self.previous_fold_line(line),
                        _ => self.next_fold_line(line),
                    };
                    if let Some(target) = target {
                        self.set_selections(&[Selection::caret(Position::new(target, 1))]);
                    }
                }
            }
            "editor.createFoldingRangeFromSelection" => {
                let selections = self.cursors.selections();
                let mut collapse_ranges: Vec<FoldRange> = Vec::new();
                for selection in &selections {
                    let range = selection.range();
                    let mut end = range.end.line;
                    if range.end.column == 1 {
                        end = end.saturating_sub(1);
                    }
                    if end > range.start.line {
                        collapse_ranges.push(FoldRange {
                            start: range.start.line,
                            end,
                            kind: None,
                            collapsed: true,
                            source: FoldSource::UserDefined,
                        });
                        self.set_selections(&[Selection::caret(Position::new(
                            range.start.line,
                            1,
                        ))]);
                    }
                }
                if !collapse_ranges.is_empty() {
                    collapse_ranges.sort_by_key(|r| r.start);
                    let merged = FoldingRegions::sanitize_and_merge(
                        self.contrib.folding.regions.ranges.clone(),
                        collapse_ranges,
                        self.model.line_count(),
                        &[],
                    );
                    self.folding_update_post(FoldingRegions::from_ranges(merged));
                }
            }
            "editor.removeManualFoldingRanges" => {
                let selections = self.cursors.selections();
                self.remove_manual_ranges(&selections);
                outcome.schedule_update = true;
            }
            "editor.toggleImportFold" => {
                let to_toggle: Vec<usize> = (0..self.contrib.folding.regions.len())
                    .rev()
                    .filter(|&i| {
                        self.contrib.folding.regions.ranges[i].kind.as_deref()
                            == Some("imports")
                    })
                    .collect();
                self.toggle_collapse_state(to_toggle);
                outcome.schedule_update = true;
            }
            _ => {
                // editor.foldLevel1 .. editor.foldLevel7
                let level: usize = id["editor.foldLevel".len()..].parse().ok()?;
                let lines = self.selected_lines();
                self.set_collapse_at_level(level, true, &lines);
            }
        }
        Some(outcome)
    }

    fn remove_manual_ranges(&mut self, selections: &[Selection]) {
        let regions = &self.contrib.folding.regions;
        let mut remove: Vec<usize> = Vec::new();
        let mut remove_all = false;
        for selection in selections {
            let range = selection.range();
            if range.start == range.end {
                let mut index = regions.find_range(range.start.line);
                while index != -1
                    && regions.ranges[index as usize].source == FoldSource::Provider
                {
                    index = regions.parent(index as usize);
                }
                if index == -1 {
                    remove_all = true;
                } else {
                    remove.push(index as usize);
                }
            }
        }
        let intersects = |fold: &FoldRange| {
            selections.iter().any(|selection| {
                let range = selection.range();
                range.start != range.end
                    && !(range.start.line > fold.end || fold.start > range.end.line)
            })
        };
        let kept: Vec<FoldRange> = regions
            .ranges
            .iter()
            .enumerate()
            .filter(|(i, fold)| {
                fold.source == FoldSource::Provider
                    || (!remove_all && !remove.contains(i) && !intersects(fold))
            })
            .map(|(_, fold)| fold.clone())
            .collect();
        self.folding_update_post(FoldingRegions::from_ranges(kept));
    }

    fn parent_fold_line(&self, line: usize) -> Option<usize> {
        let index = self.region_at_line(line)?;
        let regions = &self.contrib.folding.regions;
        let start = regions.ranges[index].start;
        if line == start {
            let parent = regions.parent(index);
            if parent == -1 {
                return None;
            }
            return Some(regions.ranges[parent as usize].start);
        }
        Some(start)
    }

    fn previous_fold_line(&self, line: usize) -> Option<usize> {
        let regions = &self.contrib.folding.regions;
        if let Some(index) = self.region_at_line(line).filter(|&i| regions.ranges[i].start == line)
        {
            let expected_parent = regions.parent(index);
            let min_line = if expected_parent != -1 {
                regions.ranges[expected_parent as usize].start
            } else {
                0
            };
            let mut index = index;
            loop {
                if index == 0 {
                    return None;
                }
                index -= 1;
                if regions.ranges[index].start <= min_line {
                    return None;
                }
                if regions.parent(index) == expected_parent {
                    return Some(regions.ranges[index].start);
                }
            }
        }
        (0..regions.len())
            .rev()
            .find(|&i| regions.ranges[i].start < line)
            .map(|i| regions.ranges[i].start)
    }

    fn next_fold_line(&self, line: usize) -> Option<usize> {
        let regions = &self.contrib.folding.regions;
        if let Some(index) = self.region_at_line(line).filter(|&i| regions.ranges[i].start == line)
        {
            let expected_parent = regions.parent(index);
            let max_line = if expected_parent != -1 {
                regions.ranges[expected_parent as usize].end
            } else if regions.len() == 0 {
                return None;
            } else {
                regions.ranges[regions.len() - 1].end
            };
            let mut index = index;
            loop {
                index += 1;
                if index >= regions.len() {
                    // Monaco reads the region past the last one here: its
                    // start line is 0 and its parent index is 0, so a region
                    // whose parent is the first region "goes to" line 0,
                    // which the selection validation clamps to line 1.
                    if index == regions.len() && expected_parent == 0 && max_line > 0 {
                        return Some(1);
                    }
                    return None;
                }
                if regions.ranges[index].start >= max_line {
                    return None;
                }
                if regions.parent(index) == expected_parent {
                    return Some(regions.ranges[index].start);
                }
            }
        }
        (0..regions.len())
            .find(|&i| regions.ranges[i].start > line)
            .map(|i| regions.ranges[i].start)
    }

    /// A mouse click on a folding control or on the end of a collapsed
    /// line (`onEditorMouseUp`). Returns whether a region toggled.
    pub fn folding_mouse(
        &mut self,
        line: usize,
        icon_clicked: bool,
        alt: bool,
        recursive: bool,
    ) -> bool {
        let Some(index) = self.region_at_line(line) else {
            return false;
        };
        let region = self.contrib.folding.regions.ranges[index].clone();
        if region.start != line {
            return false;
        }
        if !icon_clicked && !region.collapsed {
            return false;
        }
        let to_toggle = if alt {
            let surrounding = self.regions_inside(None, |other, _| {
                !other.contained_by(&region) && !region.contained_by(other)
            });
            let folded: Vec<usize> = surrounding
                .iter()
                .copied()
                .filter(|&i| self.contrib.folding.regions.ranges[i].collapsed)
                .collect();
            if folded.is_empty() {
                surrounding
            } else {
                folded
            }
        } else {
            let mut to_toggle = Vec::new();
            if recursive {
                to_toggle.extend(self.regions_inside(Some(index), |r, _| {
                    r.collapsed == region.collapsed
                }));
            }
            if region.collapsed || !recursive || to_toggle.is_empty() {
                to_toggle.push(index);
            }
            to_toggle
        };
        self.toggle_collapse_state(to_toggle);
        true
    }

    /// `revealCursor`: unfold the collapsed regions hiding a selection
    /// start. Returns whether anything unfolded.
    pub fn folding_reveal_cursor(&mut self) -> bool {
        let selections = self.cursors.selections();
        let mut to_toggle = Vec::new();
        for selection in &selections {
            let line = selection.range().start.line;
            if self.folding_is_hidden(line) {
                to_toggle.extend(self.all_regions_at_line(line, |r, _| {
                    r.collapsed && line > r.start
                }));
            }
        }
        if to_toggle.is_empty() {
            return false;
        }
        self.toggle_collapse_state(to_toggle);
        true
    }

    // -- View state memento ---------------------------------------------------

    fn lines_checksum(&self, line1: usize, line2: usize) -> i64 {
        // `hash` of `base/common/hash.js` over the two lines' text.
        let mut hash = number_hash(149417, 0);
        for line in [line1, line2] {
            for unit in self.model.line_content_units(line).unwrap_or_default() {
                hash = number_hash(unit as i32, hash);
            }
        }
        (hash as i64) % 1_000_000
    }

    /// `FoldingModel.getMemento`: `(start, end, collapsed, source, checksum)`.
    pub fn folding_memento(&self) -> Vec<(usize, usize, bool, u8, i64)> {
        if !self.folding_options().enabled || self.model.is_too_large_for_tokenization() {
            return Vec::new();
        }
        let selection_starts: Vec<usize> = Vec::new();
        let folded = self.current_folded_or_manual_ranges(&selection_starts);
        let max_line = self.model.line_count();
        folded
            .into_iter()
            .filter(|r| r.start < r.end && r.start >= 1 && r.end <= max_line)
            .map(|r| {
                let checksum = self.lines_checksum(r.start + 1, r.end);
                (r.start, r.end, r.collapsed, r.source as u8, checksum)
            })
            .collect()
    }

    pub fn folding_has_folded_imports(&self) -> bool {
        self.contrib.folding.has_folded_imports
    }

    /// `FoldingModel.applyMemento` through `restoreViewState`.
    pub fn folding_apply_memento(
        &mut self,
        state: &[(usize, usize, bool, u8, Option<i64>)],
        folded_imports: bool,
    ) {
        if !self.folding_options().enabled || self.model.is_too_large_for_tokenization() {
            return;
        }
        self.contrib.folding.has_folded_imports = folded_imports;
        if state.is_empty() {
            return;
        }
        let max_line = self.model.line_count();
        let mut restore: Vec<FoldRange> = Vec::new();
        for &(start, end, collapsed, source, checksum) in state {
            if start >= end || start < 1 || end > max_line {
                continue;
            }
            if checksum.is_none_or(|c| c == self.lines_checksum(start + 1, end)) {
                restore.push(FoldRange {
                    start,
                    end,
                    kind: None,
                    collapsed,
                    source: match source {
                        1 => FoldSource::UserDefined,
                        2 => FoldSource::Recovered,
                        _ => FoldSource::Provider,
                    },
                });
            }
        }
        let merged = FoldingRegions::sanitize_and_merge(
            self.contrib.folding.regions.ranges.clone(),
            restore,
            max_line,
            &[],
        );
        self.contrib.folding.restoring = true;
        self.folding_update_post(FoldingRegions::from_ranges(merged));
        self.contrib.folding.restoring = false;
    }

}

/// `CursorMoveCommands._targetFoldedDown`: the model line `count` visible
/// steps below `start`, treating each hidden range as no step at all.
pub fn target_folded_down(
    start: usize,
    count: i64,
    hidden: &[(usize, usize)],
    line_count: usize,
) -> usize {
    let mut line = start;
    let mut i = 0usize;
    while i < hidden.len() && hidden[i].1 < line + 1 {
        i += 1;
    }
    for _ in 0..count.max(0) {
        if line >= line_count {
            return line_count;
        }
        let mut candidate = line + 1;
        while i < hidden.len() && hidden[i].1 < candidate {
            i += 1;
        }
        if i < hidden.len() && hidden[i].0 <= candidate {
            candidate = hidden[i].1 + 1;
        }
        if candidate > line_count {
            return line;
        }
        line = candidate;
    }
    line
}

/// `CursorMoveCommands._targetFoldedUp`, the mirror of
/// [`target_folded_down`].
pub fn target_folded_up(start: usize, count: i64, hidden: &[(usize, usize)]) -> usize {
    let mut line = start;
    let mut i = hidden.len() as i64 - 1;
    while i >= 0 && hidden[i as usize].0 > line.saturating_sub(1) {
        i -= 1;
    }
    for _ in 0..count.max(0) {
        if line <= 1 {
            return 1;
        }
        let mut candidate = line - 1;
        while i >= 0 && hidden[i as usize].0 > candidate {
            i -= 1;
        }
        if i >= 0 && hidden[i as usize].1 >= candidate {
            candidate = hidden[i as usize].0 - 1;
        }
        if candidate < 1 {
            return line;
        }
        line = candidate;
    }
    line
}

fn number_hash(value: i32, hash: i32) -> i32 {
    hash.wrapping_shl(5).wrapping_sub(hash).wrapping_add(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::position::Selection;

    fn editor(text: &str, language: &str) -> Editor {
        let mut editor = Editor::new(text);
        editor.set_language(language);
        editor.attach_model("file:///test");
        editor.folding_update(None, "indent");
        editor
    }

    fn regions(editor: &Editor) -> Vec<(usize, usize, bool)> {
        editor
            .folding_regions()
            .into_iter()
            .map(|(s, e, c, _, _)| (s, e, c))
            .collect()
    }

    #[test]
    fn indent_ranges_nest() {
        let editor = editor(
            "fn main() {\n    if x {\n        y();\n    }\n    z();\n}\n",
            "rust",
        );
        assert_eq!(
            regions(&editor),
            vec![(1, 5, false), (2, 3, false)]
        );
    }

    #[test]
    fn markers_fold_regions() {
        let editor = editor(
            "// #region one\nconst a = 1;\nconst b = 2;\n// #endregion\nconst c = 3;\n",
            "javascript",
        );
        assert!(regions(&editor).contains(&(1, 4, false)));
    }

    #[test]
    fn fold_and_unfold_hide_lines() {
        let mut editor = editor("a\n    b\n    c\nd\n", "plaintext");
        editor.set_selections(&[Selection::caret(Position::new(1, 1))]);
        editor.run_folding_action("editor.fold", &FoldingArgs::default());
        assert_eq!(editor.folding_hidden_ranges(), vec![(2, 3)]);
        editor.run_folding_action("editor.unfold", &FoldingArgs::default());
        assert!(editor.folding_hidden_ranges().is_empty());
    }

    #[test]
    fn folding_moves_the_cursor_out_of_hidden_lines() {
        let mut editor = editor("a\n    b\n    c\nd\n", "plaintext");
        editor.set_selections(&[Selection::caret(Position::new(2, 3))]);
        editor.run_folding_action(
            "editor.fold",
            &FoldingArgs {
                selection_lines: Some(vec![0]),
                ..FoldingArgs::default()
            },
        );
        assert_eq!(
            editor.primary_selection().active,
            Position::new(1, 2),
            "the cursor lands at the end of the collapsed line"
        );
    }

    #[test]
    fn manual_range_survives_recompute() {
        let mut editor = editor("a\nb\nc\nd\n", "plaintext");
        editor.set_selections(&[Selection {
            anchor: Position::new(1, 1),
            active: Position::new(3, 2),
        }]);
        editor.run_folding_action(
            "editor.createFoldingRangeFromSelection",
            &FoldingArgs::default(),
        );
        assert_eq!(editor.folding_hidden_ranges(), vec![(2, 3)]);
        editor.folding_update(None, "indent");
        assert_eq!(editor.folding_hidden_ranges(), vec![(2, 3)]);
        editor.run_folding_action(
            "editor.removeManualFoldingRanges",
            &FoldingArgs::default(),
        );
        assert!(editor.folding_hidden_ranges().is_empty());
    }

    #[test]
    fn syntax_ranges_sanitize_and_keep_kinds() {
        let mut editor = editor("a\nb\nc\nd\ne\n", "plaintext");
        editor.folding_update(
            Some(vec![
                ProviderRange { start: 1, end: 5, kind: None, rank: 0 },
                ProviderRange { start: 2, end: 3, kind: Some("comment".into()), rank: 0 },
                ProviderRange { start: 2, end: 4, kind: None, rank: 1 },
                ProviderRange { start: 9, end: 10, kind: None, rank: 0 },
            ]),
            "syntax",
        );
        assert_eq!(regions(&editor), vec![(1, 5, false), (2, 3, false)]);
        editor.run_folding_action(
            "editor.foldAllBlockComments",
            &FoldingArgs::default(),
        );
        assert_eq!(editor.folding_hidden_ranges(), vec![(3, 3)]);
    }

    #[test]
    fn goto_folds() {
        let mut editor = editor(
            "a\n    b\n        c\n    d\ne\n    f\ng\n",
            "plaintext",
        );
        editor.set_selections(&[Selection::caret(Position::new(3, 1))]);
        editor.run_folding_action("editor.gotoParentFold", &FoldingArgs::default());
        assert_eq!(editor.primary_selection().active.line, 2);
        editor.run_folding_action("editor.gotoParentFold", &FoldingArgs::default());
        assert_eq!(editor.primary_selection().active.line, 1);
        editor.run_folding_action("editor.gotoNextFold", &FoldingArgs::default());
        assert_eq!(editor.primary_selection().active.line, 5);
        editor.run_folding_action("editor.gotoPreviousFold", &FoldingArgs::default());
        assert_eq!(editor.primary_selection().active.line, 1);
    }
}
