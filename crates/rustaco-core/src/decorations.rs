//! Monaco's model decorations: the `deltaDecorations` family of `TextModel`, kept in an [`IntervalTree`]
//! so that they move with every edit through `acceptReplace`.
//!
//! Ids are plain numbers here; Monaco's string ids (`"<instance>;<n>"`) only add the instance prefix.

use std::collections::HashMap;

use crate::interval_tree::{IntervalTree, SearchFilter};
use crate::model::TextModel;
use crate::position::{Position, Range};
use crate::tracking::Stickiness;

/// The parts of Monaco's `ModelDecorationOptions` that decide where a decoration lives in the tree.
/// Visual options (class names, hover messages, overview ruler colours) are not stored here yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecorationOptions {
    pub stickiness: Stickiness,
    pub collapse_on_replace_edit: bool,
    pub is_for_validation: bool,
    pub is_in_glyph_margin: bool,
    pub affects_font: bool,
}

impl Default for DecorationOptions {
    /// Monaco's `_normalizeOptions` defaults: `NeverGrowsWhenTypingAtEdges` and every flag off.
    fn default() -> Self {
        Self {
            stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
            collapse_on_replace_edit: false,
            is_for_validation: false,
            is_in_glyph_margin: false,
            affects_font: false,
        }
    }
}

/// One decoration to add: Monaco's `IModelDeltaDecoration`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDecoration {
    pub range: Range,
    pub options: DecorationOptions,
}

#[derive(Clone, Debug)]
struct Entry {
    node: usize,
    owner_id: u32,
    options: DecorationOptions,
}

/// The decoration state of a model: the tree, and the map from id to tree node.
#[derive(Clone, Debug, Default)]
pub(crate) struct Decorations {
    tree: IntervalTree,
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
        self.tree.accept_replace(
            offset as i64,
            length as i64,
            text_length as i64,
            force_move_markers,
        );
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
                // (2) take it out of the tree
                if let Some(id) = reused {
                    if let Some(entry) = self.decorations.entries.remove(&id) {
                        self.decorations.tree.delete(entry.node);
                    }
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
                self.insert_decoration(id, owner_id, range, decoration.options.clone());
                result.push(id);
                new_index += 1;
            }
        }
        result
    }

    /// Monaco's `changeDecoration(id, newRange)`.
    pub fn change_decoration_range(&mut self, id: u64, range: Range) {
        let Some(entry) = self.decorations.entries.remove(&id) else {
            return;
        };
        self.decorations.tree.delete(entry.node);
        let range = self.validate_range_relaxed(range);
        self.insert_decoration(id, entry.owner_id, range, entry.options);
    }

    /// Monaco's `changeDecorationOptions(id, options)`. The stored options change in place; the node stays
    /// where it is, since its position depends only on its range.
    pub fn change_decoration_options(&mut self, id: u64, options: DecorationOptions) {
        let Some(entry) = self.decorations.entries.get_mut(&id) else {
            return;
        };
        entry.options = options.clone();
        let (node, owner_id) = (entry.node, entry.owner_id);
        apply_node_options(&mut self.decorations.tree, node, owner_id, &options);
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
            if let Some(entry) = self.decorations.entries.remove(&id) {
                self.decorations.tree.delete(entry.node);
            }
        }
    }

    /// Monaco's `getDecorationRange(id)`: the current range, or `None` for an unknown id.
    pub fn decoration_range(&self, id: u64) -> Option<Range> {
        let entry = self.decorations.entries.get(&id)?;
        let (start, end) = self.decorations.tree.resolved_offsets(entry.node);
        Some(Range::new(
            self.position_at(start as usize),
            self.position_at(end as usize),
        ))
    }

    /// Monaco's `getDecorationOptions(id)`.
    pub fn decoration_options(&self, id: u64) -> Option<&DecorationOptions> {
        self.decorations.entries.get(&id).map(|e| &e.options)
    }

    /// Monaco's `getDecorationsInRange`: the decorations overlapping `range` (touching counts), with their
    /// current ranges, in the tree's traversal order.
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
        let nodes = self
            .decorations
            .tree
            .interval_search(start, end, filter, version);
        nodes
            .into_iter()
            .map(|node| {
                let id = self.decorations.tree.node(node).id;
                let (s, e) = self.decorations.tree.resolved_offsets(node);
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

    /// Adds a node for a decoration with id `id` at the given (already validated) range.
    fn insert_decoration(
        &mut self,
        id: u64,
        owner_id: u32,
        range: Range,
        options: DecorationOptions,
    ) {
        let start = self.offset_at(range.start) as i64;
        let end = self.offset_at(range.end) as i64;
        let tree = &mut self.decorations.tree;
        let node = tree.new_node(id, start, end);
        apply_node_options(tree, node, owner_id, &options);
        tree.insert(node);
        self.decorations.entries.insert(
            id,
            Entry {
                node,
                owner_id,
                options,
            },
        );
    }
}

fn apply_node_options(
    tree: &mut IntervalTree,
    node: usize,
    owner_id: u32,
    options: &DecorationOptions,
) {
    tree.set_options(
        node,
        owner_id,
        options.is_for_validation,
        options.is_in_glyph_margin,
        options.stickiness,
        options.collapse_on_replace_edit,
        options.affects_font,
    );
}
