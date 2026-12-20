//! Monaco's model decorations: the `deltaDecorations` family of `TextModel`.
//!
//! Like Monaco's `DecorationsTrees`, decorations live in three interval trees: the normal tree, the tree of
//! overview-ruler decorations, and the tree of injected text. Every applied change moves all three through
//! `acceptReplace`, and a search returns the three results concatenated in that order.
//!
//! Ids are plain numbers here; Monaco's string ids (`"<instance>;<n>"`) only add the instance prefix.

use std::collections::HashMap;

use crate::interval_tree::{IntervalTree, SearchFilter};
use crate::model::TextModel;
use crate::position::{Position, Range};
use crate::tracking::Stickiness;

/// The parts of Monaco's `ModelDecorationOptions` that the model reads. Options that only the view reads
/// (hover messages, colours, minimap, line heights, and the injected text contents) are not stored yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecorationOptions {
    pub stickiness: Stickiness,
    pub collapse_on_replace_edit: bool,
    /// Monaco's `className`, cleaned to `[a-z0-9-_]`. `None` when absent or empty.
    pub class_name: Option<String>,
    /// Monaco's `glyphMarginClassName`, cleaned. `None` when absent or empty.
    pub glyph_margin_class_name: Option<String>,
    /// Monaco's `fontSize`, `fontFamily`, `fontWeight` and `fontStyle`. Any of them set means the decoration
    /// affects the font. Each is `None` when absent or empty.
    pub font_size: Option<String>,
    pub font_family: Option<String>,
    pub font_weight: Option<String>,
    pub font_style: Option<String>,
    /// Monaco's `overviewRuler.color`. A decoration with a colour lives in the overview-ruler tree.
    pub overview_ruler_color: Option<String>,
    /// Whether the decoration has `before` or `after` injected text. Such decorations live in the
    /// injected-text tree.
    pub injected_text: bool,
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
            font_size: None,
            font_family: None,
            font_weight: None,
            font_style: None,
            overview_ruler_color: None,
            injected_text: false,
        }
    }
}

impl DecorationOptions {
    /// Monaco's `ModelDecorationOptions` constructor: empty strings are absent, class names are cleaned.
    fn normalised(mut self) -> Self {
        self.class_name = clean_class_name(self.class_name);
        self.glyph_margin_class_name = clean_class_name(self.glyph_margin_class_name);
        self.font_size = non_empty(self.font_size);
        self.font_family = non_empty(self.font_family);
        self.font_weight = non_empty(self.font_weight);
        self.font_style = non_empty(self.font_style);
        self.overview_ruler_color = non_empty(self.overview_ruler_color);
        self
    }

    fn affects_font(&self) -> bool {
        self.font_size.is_some()
            || self.font_family.is_some()
            || self.font_weight.is_some()
            || self.font_style.is_some()
    }

    /// The tree this decoration lives in, as Monaco's `DecorationsTrees.insert` routes it.
    fn tree(&self) -> usize {
        if self.injected_text {
            INJECTED_TEXT_TREE
        } else if self.overview_ruler_color.is_some() {
            OVERVIEW_RULER_TREE
        } else {
            NORMAL_TREE
        }
    }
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDecoration {
    pub range: Range,
    pub options: DecorationOptions,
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

/// The decoration state of a model: the three trees, and the map from id to its tree and node.
#[derive(Clone, Debug, Default)]
pub(crate) struct Decorations {
    trees: [IntervalTree; 3],
    entries: HashMap<u64, Entry>,
    last_id: u64,
}

impl Decorations {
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
                // (2) take it out of its tree
                if let Some(id) = reused {
                    self.remove_entry(id);
                }
            }
            if new_index < new.len() {
                // (3) the id, reused or new
                let id = match reused {
                    Some(id) => id,
                    None => {
                        self.decorations.last_id += 1;
                        self.decorations.last_id
                    }
                };
                // (4) add the decoration at its validated range
                let decoration = &new[new_index];
                let range = self.validate_range_relaxed(decoration.range);
                let options = decoration.options.clone().normalised();
                self.insert_decoration(id, owner_id, range, options);
                result.push(id);
                new_index += 1;
            }
        }
        result
    }

    /// Monaco's `changeDecoration(id, newRange)`.
    pub fn change_decoration_range(&mut self, id: u64, range: Range) {
        let Some(entry) = self.decorations.entries.get(&id).cloned() else {
            return;
        };
        self.remove_entry(id);
        let range = self.validate_range_relaxed(range);
        self.insert_decoration(id, entry.owner_id, range, entry.options);
    }

    /// Monaco's `changeDecorationOptions(id, options)`. The node is moved to another tree only when Monaco
    /// would move it: when its overview-ruler membership or its injected-text status changes. Otherwise its
    /// options change in place.
    pub fn change_decoration_options(&mut self, id: u64, options: DecorationOptions) {
        let options = options.normalised();
        let Some(entry) = self.decorations.entries.get(&id).cloned() else {
            return;
        };
        let moved_in_overview_ruler =
            entry.options.overview_ruler_color.is_some() != options.overview_ruler_color.is_some();
        let changed_injected_text = entry.options.injected_text != options.injected_text;
        if moved_in_overview_ruler || changed_injected_text {
            let range = self.resolved_range(&entry);
            self.remove_entry(id);
            self.insert_decoration(id, entry.owner_id, range, options);
        } else {
            let tree = &mut self.decorations.trees[entry.tree];
            apply_node_options(tree, entry.node, entry.owner_id, &options);
            self.decorations.entries.get_mut(&id).unwrap().options = options;
        }
    }

    /// Monaco's `removeDecoration(id)`.
    pub fn remove_decoration(&mut self, id: u64) {
        self.delta_decorations(0, &[id], &[]);
    }

    /// Monaco's `removeAllDecorationsWithOwnerId`: every decoration whose owner is `owner_id` is removed.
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
        let start = self.offset_at(range.start) as i64;
        let end = self.offset_at(range.end) as i64;
        let filter = SearchFilter {
            owner_id,
            filter_out_validation,
            filter_font_decorations,
            only_margin_decorations,
        };
        let version = self.version_id();
        let mut found: Vec<(usize, usize)> = Vec::new();
        for tree in 0..self.decorations.trees.len() {
            for node in self.decorations.trees[tree].interval_search(start, end, filter, version) {
                found.push((tree, node));
            }
        }
        found
            .into_iter()
            .map(|(tree, node)| {
                let id = self.decorations.trees[tree].node(node).id;
                let (s, e) = self.decorations.trees[tree].resolved_offsets(node);
                let range = Range::new(self.position_at(s as usize), self.position_at(e as usize));
                (id, range)
            })
            .collect()
    }

    /// Monaco's `validateRangeRelaxedNoAllocations`: both ends are clamped to the document, and the
    /// range is normalised.
    fn validate_range_relaxed(&self, range: Range) -> Range {
        let start: Position = self.validate_position_relaxed(range.start);
        let end: Position = self.validate_position_relaxed(range.end);
        Range::new(start, end)
    }

    fn resolved_range(&self, entry: &Entry) -> Range {
        let (start, end) = self.decorations.trees[entry.tree].resolved_offsets(entry.node);
        Range::new(
            self.position_at(start as usize),
            self.position_at(end as usize),
        )
    }

    /// Takes a decoration out of its tree and forgets it. Nothing else changes.
    fn remove_entry(&mut self, id: u64) {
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
