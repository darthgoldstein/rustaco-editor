//! A port of Monaco 0.58.0's interval tree (`common/model/intervalTree.js`): an augmented red-black tree of
//! ranges, with lazy deltas so that an edit moves the ranges after it in one step. Decorations and tracked
//! ranges are stored in it.
//!
//! Monaco's nodes are objects that point at each other, and its `SENTINEL` is a shared object. Here the nodes
//! live in an arena and point at each other by index, and index [`SENTINEL`] (0) is Monaco's sentinel. The
//! traversals keep Monaco's `visited` flags, so the nodes come back in the same order.
//!
//! Monaco packs the flags in one `metadata` number. Here they are separate fields with the same meaning.
//! Monaco's `range` field on a node is the decoration model's cache and is not ported here.

use crate::tracking::Stickiness;

/// Monaco's `SENTINEL`: the shared black leaf that stands for "no node".
pub const SENTINEL: usize = 0;

/// Monaco's `Constants.MIN_SAFE_DELTA` and `MAX_SAFE_DELTA`: a delta beyond these asks for a normalisation.
const MAX_SAFE_DELTA: i64 = 1 << 30;
const MIN_SAFE_DELTA: i64 = -(1 << 30);

/// Monaco's `MarkerMoveSemantics`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MarkerMoveSemantics {
    MarkerDefined,
    ForceMove,
    ForceStay,
}

/// The filters of Monaco's `search` and `intervalSearch`. A zero `owner_id` does not filter, and neither does
/// a node whose owner is zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchFilter {
    pub owner_id: u32,
    pub filter_out_validation: bool,
    pub filter_font_decorations: bool,
    pub only_margin_decorations: bool,
}

impl SearchFilter {
    fn includes(&self, node: &IntervalNode) -> bool {
        if self.owner_id != 0 && node.owner_id != 0 && node.owner_id != self.owner_id {
            return false;
        }
        if self.filter_out_validation && node.is_for_validation {
            return false;
        }
        if self.filter_font_decorations && node.affects_font {
            return false;
        }
        if self.only_margin_decorations && !node.is_in_glyph_margin {
            return false;
        }
        true
    }
}

/// Monaco's `IntervalNode`.
#[derive(Clone, Debug)]
pub struct IntervalNode {
    pub id: u64,
    pub owner_id: u32,
    pub start: i64,
    pub end: i64,
    pub delta: i64,
    pub max_end: i64,
    pub parent: usize,
    pub left: usize,
    pub right: usize,
    pub red: bool,
    visited: bool,
    pub stickiness: Stickiness,
    pub collapse_on_replace_edit: bool,
    pub is_for_validation: bool,
    pub is_in_glyph_margin: bool,
    pub affects_font: bool,
    pub cached_version_id: u64,
    pub cached_absolute_start: i64,
    pub cached_absolute_end: i64,
}

/// Monaco's `IntervalTree`. Node 0 is the sentinel; the root is [`SENTINEL`] when the tree is empty.
#[derive(Clone, Debug)]
pub struct IntervalTree {
    nodes: Vec<IntervalNode>,
    root: usize,
    request_normalize_delta: bool,
}

impl Default for IntervalTree {
    fn default() -> Self {
        Self::new()
    }
}

fn interval_compare(a_start: i64, a_end: i64, b_start: i64, b_end: i64) -> i64 {
    if a_start == b_start {
        a_end - b_end
    } else {
        a_start - b_start
    }
}

/// Monaco's `adjustMarkerBeforeColumn`: whether a marker at `marker_offset` is moved to before `check_offset`.
fn adjust_marker_before_column(
    marker_offset: i64,
    marker_stick_to_previous_character: bool,
    check_offset: i64,
    move_semantics: MarkerMoveSemantics,
) -> bool {
    if marker_offset < check_offset {
        return true;
    }
    if marker_offset > check_offset {
        return false;
    }
    match move_semantics {
        MarkerMoveSemantics::ForceMove => false,
        MarkerMoveSemantics::ForceStay => true,
        MarkerMoveSemantics::MarkerDefined => marker_stick_to_previous_character,
    }
}

impl IntervalTree {
    /// An empty tree.
    pub fn new() -> Self {
        let sentinel = IntervalNode {
            id: 0,
            owner_id: 0,
            start: 0,
            end: 0,
            delta: 0,
            max_end: 0,
            parent: SENTINEL,
            left: SENTINEL,
            right: SENTINEL,
            red: false,
            visited: false,
            stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
            collapse_on_replace_edit: false,
            is_for_validation: false,
            is_in_glyph_margin: false,
            affects_font: false,
            cached_version_id: 0,
            cached_absolute_start: 0,
            cached_absolute_end: 0,
        };
        Self {
            nodes: vec![sentinel],
            root: SENTINEL,
            request_normalize_delta: false,
        }
    }

    /// `new IntervalNode(id, start, end)`: a node that is not yet in any tree, with Monaco's defaults.
    /// Set the rest with [`IntervalTree::set_options`].
    pub fn new_node(&mut self, id: u64, start: i64, end: i64) -> usize {
        self.nodes.push(IntervalNode {
            id,
            owner_id: 0,
            start,
            end,
            delta: 0,
            max_end: end,
            parent: SENTINEL,
            left: SENTINEL,
            right: SENTINEL,
            red: true,
            visited: false,
            stickiness: Stickiness::NeverGrowsWhenTypingAtEdges,
            collapse_on_replace_edit: false,
            is_for_validation: false,
            is_in_glyph_margin: false,
            affects_font: false,
            cached_version_id: 0,
            cached_absolute_start: start,
            cached_absolute_end: end,
        });
        self.nodes.len() - 1
    }

    /// `IntervalNode.setOptions`. Monaco derives `is_for_validation` from the squiggle class names and
    /// `is_in_glyph_margin` from the glyph margin class name; the caller passes those results.
    #[allow(clippy::too_many_arguments)]
    pub fn set_options(
        &mut self,
        node: usize,
        owner_id: u32,
        is_for_validation: bool,
        is_in_glyph_margin: bool,
        stickiness: Stickiness,
        collapse_on_replace_edit: bool,
        affects_font: bool,
    ) {
        let n = &mut self.nodes[node];
        n.owner_id = owner_id;
        n.is_for_validation = is_for_validation;
        n.is_in_glyph_margin = is_in_glyph_margin;
        n.stickiness = stickiness;
        n.collapse_on_replace_edit = collapse_on_replace_edit;
        n.affects_font = affects_font;
    }

    /// Read access to a node. Its `start` and `end` are relative to its parent's delta, so use
    /// [`IntervalTree::resolve_node`] or a search result for absolute offsets.
    pub fn node(&self, index: usize) -> &IntervalNode {
        &self.nodes[index]
    }

    /// Whether the tree has no nodes.
    pub fn is_empty(&self) -> bool {
        self.root == SENTINEL
    }

    // ---- Monaco's `IntervalTree` methods ----

    /// `intervalSearch`: the nodes overlapping `start..=end` (touching counts), in traversal order. Each node
    /// that is returned gets its cached absolute offsets.
    pub fn interval_search(
        &mut self,
        start: i64,
        end: i64,
        filter: SearchFilter,
        cached_version_id: u64,
    ) -> Vec<usize> {
        if self.root == SENTINEL {
            return Vec::new();
        }
        let mut node = self.root;
        let mut delta: i64 = 0;
        let mut result = Vec::new();
        while node != SENTINEL {
            if self.nodes[node].visited {
                // going up from this node
                let (l, r) = (self.nodes[node].left, self.nodes[node].right);
                self.nodes[l].visited = false;
                self.nodes[r].visited = false;
                if node == self.nodes[self.nodes[node].parent].right {
                    delta -= self.nodes[self.nodes[node].parent].delta;
                }
                node = self.nodes[node].parent;
                continue;
            }
            if !self.nodes[self.nodes[node].left].visited {
                // first time seeing this node
                let node_max_end = delta + self.nodes[node].max_end;
                if node_max_end < start {
                    // case b): nothing under this node can overlap
                    self.nodes[node].visited = true;
                    continue;
                }
                if self.nodes[node].left != SENTINEL {
                    // go left
                    node = self.nodes[node].left;
                    continue;
                }
            }
            // handle current node
            let node_start = delta + self.nodes[node].start;
            if node_start > end {
                // case a): this node and its right subtree start after the interval
                self.nodes[node].visited = true;
                continue;
            }
            let node_end = delta + self.nodes[node].end;
            if node_end >= start {
                self.set_cached_offsets(node, node_start, node_end, cached_version_id);
                if filter.includes(&self.nodes[node]) {
                    result.push(node);
                }
            }
            self.nodes[node].visited = true;
            if self.nodes[node].right != SENTINEL && !self.nodes[self.nodes[node].right].visited {
                // go right
                delta += self.nodes[node].delta;
                node = self.nodes[node].right;
                continue;
            }
        }
        self.nodes[self.root].visited = false;
        result
    }

    /// `search`: every node that passes the filter, in traversal order. Each visited node gets its cached
    /// absolute offsets, whether or not it passes.
    pub fn search(&mut self, filter: SearchFilter, cached_version_id: u64) -> Vec<usize> {
        if self.root == SENTINEL {
            return Vec::new();
        }
        let mut node = self.root;
        let mut delta: i64 = 0;
        let mut result = Vec::new();
        while node != SENTINEL {
            if self.nodes[node].visited {
                let (l, r) = (self.nodes[node].left, self.nodes[node].right);
                self.nodes[l].visited = false;
                self.nodes[r].visited = false;
                if node == self.nodes[self.nodes[node].parent].right {
                    delta -= self.nodes[self.nodes[node].parent].delta;
                }
                node = self.nodes[node].parent;
                continue;
            }
            if self.nodes[node].left != SENTINEL && !self.nodes[self.nodes[node].left].visited {
                // go left
                node = self.nodes[node].left;
                continue;
            }
            // handle current node
            let node_start = delta + self.nodes[node].start;
            let node_end = delta + self.nodes[node].end;
            self.set_cached_offsets(node, node_start, node_end, cached_version_id);
            if filter.includes(&self.nodes[node]) {
                result.push(node);
            }
            self.nodes[node].visited = true;
            if self.nodes[node].right != SENTINEL && !self.nodes[self.nodes[node].right].visited {
                // go right
                delta += self.nodes[node].delta;
                node = self.nodes[node].right;
                continue;
            }
        }
        self.nodes[self.root].visited = false;
        result
    }

    /// `collectNodesFromOwner`: the nodes with `owner_id`, in traversal order. Cached offsets are not set.
    pub fn collect_nodes_from_owner(&mut self, owner_id: u32) -> Vec<usize> {
        let mut node = self.root;
        let mut result = Vec::new();
        while node != SENTINEL {
            if self.nodes[node].visited {
                let (l, r) = (self.nodes[node].left, self.nodes[node].right);
                self.nodes[l].visited = false;
                self.nodes[r].visited = false;
                node = self.nodes[node].parent;
                continue;
            }
            if self.nodes[node].left != SENTINEL && !self.nodes[self.nodes[node].left].visited {
                node = self.nodes[node].left;
                continue;
            }
            if self.nodes[node].owner_id == owner_id {
                result.push(node);
            }
            self.nodes[node].visited = true;
            if self.nodes[node].right != SENTINEL && !self.nodes[self.nodes[node].right].visited {
                node = self.nodes[node].right;
                continue;
            }
        }
        self.nodes[self.root].visited = false;
        result
    }

    /// `collectNodesPostOrder`: every node, children before parents. Cached offsets are not set.
    pub fn collect_nodes_post_order(&mut self) -> Vec<usize> {
        let mut node = self.root;
        let mut result = Vec::new();
        while node != SENTINEL {
            if self.nodes[node].visited {
                let (l, r) = (self.nodes[node].left, self.nodes[node].right);
                self.nodes[l].visited = false;
                self.nodes[r].visited = false;
                node = self.nodes[node].parent;
                continue;
            }
            if self.nodes[node].left != SENTINEL && !self.nodes[self.nodes[node].left].visited {
                node = self.nodes[node].left;
                continue;
            }
            if self.nodes[node].right != SENTINEL && !self.nodes[self.nodes[node].right].visited {
                node = self.nodes[node].right;
                continue;
            }
            result.push(node);
            self.nodes[node].visited = true;
        }
        self.nodes[self.root].visited = false;
        result
    }

    /// `insert(node)`.
    pub fn insert(&mut self, node: usize) {
        self.rb_tree_insert(node);
        self.normalize_delta_if_necessary();
    }

    /// `delete(node)`.
    pub fn delete(&mut self, node: usize) {
        self.rb_tree_delete(node);
        self.normalize_delta_if_necessary();
    }

    /// `resolveNode(node, cachedVersionId)`: the absolute offsets of a node that is in the tree, from the
    /// deltas of its ancestors.
    pub fn resolve_node(&mut self, node: usize, cached_version_id: u64) {
        let (start, end) = self.resolved_offsets(node);
        self.set_cached_offsets(node, start, end, cached_version_id);
    }

    /// The absolute offsets of a node, computed without touching its cache.
    pub fn resolved_offsets(&self, node: usize) -> (i64, i64) {
        let mut current = node;
        let mut delta: i64 = 0;
        while current != self.root {
            let parent = self.nodes[current].parent;
            if current == self.nodes[parent].right {
                delta += self.nodes[parent].delta;
            }
            current = parent;
        }
        (self.nodes[node].start + delta, self.nodes[node].end + delta)
    }

    /// The part of `TextModel._onAfterEOLChange` for one tree: gives nodes new absolute offsets and keeps the shape of
    /// the tree. The nodes are all those of the tree, in post-order, and keep their order in the text.
    pub fn move_nodes(&mut self, nodes: &[(usize, i64, i64)], cached_version_id: u64) {
        for &(node, start, end) in nodes {
            let delta = self.resolved_offsets(node).0 - self.nodes[node].start;
            self.set_cached_offsets(node, start, end, cached_version_id);
            self.nodes[node].start = start - delta;
            self.nodes[node].end = end - delta;
            self.recompute_max_end(node);
        }
    }

    /// `acceptReplace(offset, length, textLength, forceMoveMarkers)`: the edit replaced `length` units at
    /// `offset` with `text_length` units. Nodes that the edit touches are taken out, moved by
    /// [`node_accept_edit`], and put back.
    pub fn accept_replace(
        &mut self,
        offset: i64,
        length: i64,
        text_length: i64,
        force_move_markers: bool,
    ) {
        // (1) every node that intersects the edit
        let nodes_of_interest = self.search_for_editing(offset, offset + length);
        // (2) take those nodes out
        for &node in &nodes_of_interest {
            self.rb_tree_delete(node);
        }
        self.normalize_delta_if_necessary();
        // (3) move the other nodes
        self.no_overlap_replace(offset, offset + length, text_length);
        self.normalize_delta_if_necessary();
        // (4) move the nodes of interest and put them back
        for &node in &nodes_of_interest {
            let cached_start = self.nodes[node].cached_absolute_start;
            let cached_end = self.nodes[node].cached_absolute_end;
            self.nodes[node].start = cached_start;
            self.nodes[node].end = cached_end;
            self.node_accept_edit(
                node,
                offset,
                offset + length,
                text_length,
                force_move_markers,
            );
            self.nodes[node].max_end = self.nodes[node].end;
            self.rb_tree_insert(node);
        }
        self.normalize_delta_if_necessary();
    }

    fn normalize_delta_if_necessary(&mut self) {
        if !self.request_normalize_delta {
            return;
        }
        self.request_normalize_delta = false;
        self.normalize_delta();
    }

    fn set_cached_offsets(&mut self, node: usize, start: i64, end: i64, version: u64) {
        let n = &mut self.nodes[node];
        n.cached_version_id = version;
        n.cached_absolute_start = start;
        n.cached_absolute_end = end;
    }

    // ---- Delta normalisation ----

    /// `normalizeDelta`: pushes every pending delta down into the nodes, so that all deltas are zero.
    fn normalize_delta(&mut self) {
        let mut node = self.root;
        let mut delta: i64 = 0;
        while node != SENTINEL {
            let (l, r) = (self.nodes[node].left, self.nodes[node].right);
            if l != SENTINEL && !self.nodes[l].visited {
                // go left
                node = l;
                continue;
            }
            if r != SENTINEL && !self.nodes[r].visited {
                // go right
                delta += self.nodes[node].delta;
                node = r;
                continue;
            }
            // handle current node
            self.nodes[node].start += delta;
            self.nodes[node].end += delta;
            self.nodes[node].delta = 0;
            self.recompute_max_end(node);
            self.nodes[node].visited = true;
            // going up from this node
            self.nodes[l].visited = false;
            self.nodes[r].visited = false;
            let parent = self.nodes[node].parent;
            if node == self.nodes[parent].right {
                delta -= self.nodes[parent].delta;
            }
            node = parent;
        }
        self.nodes[self.root].visited = false;
    }

    // ---- nodeAcceptEdit ----

    /// `nodeAcceptEdit`: moves the ends of one node for an edit that replaced `start..end` with `text_length`
    /// units. Monaco's comments on this function say it is more complicated than it needs to be, to match the
    /// behaviour of decorations that were once two markers.
    fn node_accept_edit(
        &mut self,
        node: usize,
        start: i64,
        end: i64,
        text_length: i64,
        force_move_markers: bool,
    ) {
        let stickiness = self.nodes[node].stickiness;
        let start_stick_to_previous_character = matches!(
            stickiness,
            Stickiness::AlwaysGrowsWhenTypingAtEdges | Stickiness::GrowsOnlyWhenTypingBefore
        );
        let end_stick_to_previous_character = matches!(
            stickiness,
            Stickiness::NeverGrowsWhenTypingAtEdges | Stickiness::GrowsOnlyWhenTypingBefore
        );
        let deleting_cnt = end - start;
        let inserting_cnt = text_length;
        let common_length = deleting_cnt.min(inserting_cnt);
        let node_start = self.nodes[node].start;
        let mut start_done = false;
        let node_end = self.nodes[node].end;
        let mut end_done = false;

        if start <= node_start && node_end <= end && self.nodes[node].collapse_on_replace_edit {
            // This edit covers the whole range, and the decoration asked to collapse.
            self.nodes[node].start = start;
            start_done = true;
            self.nodes[node].end = start;
            end_done = true;
        }

        {
            let move_semantics = if force_move_markers {
                MarkerMoveSemantics::ForceMove
            } else if deleting_cnt > 0 {
                MarkerMoveSemantics::ForceStay
            } else {
                MarkerMoveSemantics::MarkerDefined
            };
            if !start_done
                && adjust_marker_before_column(
                    node_start,
                    start_stick_to_previous_character,
                    start,
                    move_semantics,
                )
            {
                start_done = true;
            }
            if !end_done
                && adjust_marker_before_column(
                    node_end,
                    end_stick_to_previous_character,
                    start,
                    move_semantics,
                )
            {
                end_done = true;
            }
        }

        if common_length > 0 && !force_move_markers {
            let move_semantics = if deleting_cnt > inserting_cnt {
                MarkerMoveSemantics::ForceStay
            } else {
                MarkerMoveSemantics::MarkerDefined
            };
            if !start_done
                && adjust_marker_before_column(
                    node_start,
                    start_stick_to_previous_character,
                    start + common_length,
                    move_semantics,
                )
            {
                start_done = true;
            }
            if !end_done
                && adjust_marker_before_column(
                    node_end,
                    end_stick_to_previous_character,
                    start + common_length,
                    move_semantics,
                )
            {
                end_done = true;
            }
        }

        {
            let move_semantics = if force_move_markers {
                MarkerMoveSemantics::ForceMove
            } else {
                MarkerMoveSemantics::MarkerDefined
            };
            if !start_done
                && adjust_marker_before_column(
                    node_start,
                    start_stick_to_previous_character,
                    end,
                    move_semantics,
                )
            {
                self.nodes[node].start = start + inserting_cnt;
                start_done = true;
            }
            if !end_done
                && adjust_marker_before_column(
                    node_end,
                    end_stick_to_previous_character,
                    end,
                    move_semantics,
                )
            {
                self.nodes[node].end = start + inserting_cnt;
                end_done = true;
            }
        }

        // Finish
        let delta_column = inserting_cnt - deleting_cnt;
        if !start_done {
            self.nodes[node].start = (node_start + delta_column).max(0);
        }
        if !end_done {
            self.nodes[node].end = (node_end + delta_column).max(0);
        }
        if self.nodes[node].start > self.nodes[node].end {
            self.nodes[node].end = self.nodes[node].start;
        }
    }

    // ---- Searches used by acceptReplace ----

    /// `searchForEditing`: the nodes that overlap `start..end`, with cached absolute offsets set.
    fn search_for_editing(&mut self, start: i64, end: i64) -> Vec<usize> {
        let mut node = self.root;
        let mut delta: i64 = 0;
        let mut result = Vec::new();
        while node != SENTINEL {
            if self.nodes[node].visited {
                // going up from this node
                let (l, r) = (self.nodes[node].left, self.nodes[node].right);
                self.nodes[l].visited = false;
                self.nodes[r].visited = false;
                if node == self.nodes[self.nodes[node].parent].right {
                    delta -= self.nodes[self.nodes[node].parent].delta;
                }
                node = self.nodes[node].parent;
                continue;
            }
            if !self.nodes[self.nodes[node].left].visited {
                // first time seeing this node
                let node_max_end = delta + self.nodes[node].max_end;
                if node_max_end < start {
                    self.nodes[node].visited = true;
                    continue;
                }
                if self.nodes[node].left != SENTINEL {
                    node = self.nodes[node].left;
                    continue;
                }
            }
            // handle current node
            let node_start = delta + self.nodes[node].start;
            if node_start > end {
                self.nodes[node].visited = true;
                continue;
            }
            let node_end = delta + self.nodes[node].end;
            if node_end >= start {
                self.set_cached_offsets(node, node_start, node_end, 0);
                result.push(node);
            }
            self.nodes[node].visited = true;
            if self.nodes[node].right != SENTINEL && !self.nodes[self.nodes[node].right].visited {
                // go right
                delta += self.nodes[node].delta;
                node = self.nodes[node].right;
                continue;
            }
        }
        self.nodes[self.root].visited = false;
        result
    }

    /// `noOverlapReplace`: moves every node that is not an edited node past the edit, by changing its delta.
    fn no_overlap_replace(&mut self, start: i64, end: i64, text_length: i64) {
        let mut node = self.root;
        let mut delta: i64 = 0;
        let edit_delta = text_length - (end - start);
        while node != SENTINEL {
            if self.nodes[node].visited {
                // going up from this node
                let (l, r) = (self.nodes[node].left, self.nodes[node].right);
                self.nodes[l].visited = false;
                self.nodes[r].visited = false;
                if node == self.nodes[self.nodes[node].parent].right {
                    delta -= self.nodes[self.nodes[node].parent].delta;
                }
                self.recompute_max_end(node);
                node = self.nodes[node].parent;
                continue;
            }
            if !self.nodes[self.nodes[node].left].visited {
                // first time seeing this node
                let node_max_end = delta + self.nodes[node].max_end;
                if node_max_end < start {
                    self.nodes[node].visited = true;
                    continue;
                }
                if self.nodes[node].left != SENTINEL {
                    node = self.nodes[node].left;
                    continue;
                }
            }
            // handle current node
            let node_start = delta + self.nodes[node].start;
            if node_start > end {
                self.nodes[node].start += edit_delta;
                self.nodes[node].end += edit_delta;
                self.nodes[node].delta += edit_delta;
                if self.nodes[node].delta < MIN_SAFE_DELTA
                    || self.nodes[node].delta > MAX_SAFE_DELTA
                {
                    self.request_normalize_delta = true;
                }
                // case a): nothing under this node can move
                self.nodes[node].visited = true;
                continue;
            }
            self.nodes[node].visited = true;
            if self.nodes[node].right != SENTINEL && !self.nodes[self.nodes[node].right].visited {
                // go right
                delta += self.nodes[node].delta;
                node = self.nodes[node].right;
                continue;
            }
        }
        self.nodes[self.root].visited = false;
    }

    // ---- Red-black tree insertion ----

    /// `rbTreeInsert`.
    fn rb_tree_insert(&mut self, new_node: usize) {
        if self.root == SENTINEL {
            self.nodes[new_node].parent = SENTINEL;
            self.nodes[new_node].left = SENTINEL;
            self.nodes[new_node].right = SENTINEL;
            self.nodes[new_node].red = false;
            self.root = new_node;
            return;
        }
        self.tree_insert(new_node);
        self.recompute_max_end_walk_to_root(self.nodes[new_node].parent);

        // repair the tree
        let mut x = new_node;
        while x != self.root && self.nodes[self.nodes[x].parent].red {
            let parent = self.nodes[x].parent;
            let grandparent = self.nodes[parent].parent;
            if parent == self.nodes[grandparent].left {
                let y = self.nodes[grandparent].right;
                if self.nodes[y].red {
                    self.nodes[parent].red = false;
                    self.nodes[y].red = false;
                    self.nodes[grandparent].red = true;
                    x = grandparent;
                } else {
                    if x == self.nodes[parent].right {
                        x = parent;
                        self.left_rotate(x);
                    }
                    let parent = self.nodes[x].parent;
                    let grandparent = self.nodes[parent].parent;
                    self.nodes[parent].red = false;
                    self.nodes[grandparent].red = true;
                    self.right_rotate(grandparent);
                }
            } else {
                let y = self.nodes[grandparent].left;
                if self.nodes[y].red {
                    self.nodes[parent].red = false;
                    self.nodes[y].red = false;
                    self.nodes[grandparent].red = true;
                    x = grandparent;
                } else {
                    if x == self.nodes[parent].left {
                        x = parent;
                        self.right_rotate(x);
                    }
                    let parent = self.nodes[x].parent;
                    let grandparent = self.nodes[parent].parent;
                    self.nodes[parent].red = false;
                    self.nodes[grandparent].red = true;
                    self.left_rotate(grandparent);
                }
            }
        }
        let root = self.root;
        self.nodes[root].red = false;
    }

    /// `treeInsert`: a plain binary-search insert that keeps the deltas right.
    fn tree_insert(&mut self, z: usize) {
        let mut delta: i64 = 0;
        let mut x = self.root;
        let z_absolute_start = self.nodes[z].start;
        let z_absolute_end = self.nodes[z].end;
        loop {
            let cmp = interval_compare(
                z_absolute_start,
                z_absolute_end,
                self.nodes[x].start + delta,
                self.nodes[x].end + delta,
            );
            if cmp < 0 {
                // this node goes to the left, which is not affected by the node's delta
                if self.nodes[x].left == SENTINEL {
                    self.nodes[z].start -= delta;
                    self.nodes[z].end -= delta;
                    self.nodes[z].max_end -= delta;
                    self.nodes[x].left = z;
                    break;
                }
                x = self.nodes[x].left;
            } else {
                // this node goes to the right
                if self.nodes[x].right == SENTINEL {
                    let shift = delta + self.nodes[x].delta;
                    self.nodes[z].start -= shift;
                    self.nodes[z].end -= shift;
                    self.nodes[z].max_end -= shift;
                    self.nodes[x].right = z;
                    break;
                }
                delta += self.nodes[x].delta;
                x = self.nodes[x].right;
            }
        }
        self.nodes[z].parent = x;
        self.nodes[z].left = SENTINEL;
        self.nodes[z].right = SENTINEL;
        self.nodes[z].red = true;
    }

    // ---- Red-black tree deletion ----

    /// `rbTreeDelete`. It always deletes the node it is given, without swapping it with its successor (Monaco
    /// keeps the node identity for its ranges).
    fn rb_tree_delete(&mut self, z: usize) {
        let x;
        let y;
        // RB-DELETE, except that z and y are not swapped in the third case.
        if self.nodes[z].left == SENTINEL {
            x = self.nodes[z].right;
            y = z;
            // x's delta is no longer influenced by z's delta
            let z_delta = self.nodes[z].delta;
            self.nodes[x].delta += z_delta;
            if self.nodes[x].delta < MIN_SAFE_DELTA || self.nodes[x].delta > MAX_SAFE_DELTA {
                self.request_normalize_delta = true;
            }
            self.nodes[x].start += z_delta;
            self.nodes[x].end += z_delta;
        } else if self.nodes[z].right == SENTINEL {
            x = self.nodes[z].left;
            y = z;
        } else {
            y = self.leftest(self.nodes[z].right);
            x = self.nodes[y].right;
            // y's delta is no longer influenced by z's delta, but z's delta is kept in y, and only x is adjusted
            let y_delta = self.nodes[y].delta;
            self.nodes[x].start += y_delta;
            self.nodes[x].end += y_delta;
            self.nodes[x].delta += y_delta;
            if self.nodes[x].delta < MIN_SAFE_DELTA || self.nodes[x].delta > MAX_SAFE_DELTA {
                self.request_normalize_delta = true;
            }
            let z_delta = self.nodes[z].delta;
            self.nodes[y].start += z_delta;
            self.nodes[y].end += z_delta;
            self.nodes[y].delta = z_delta;
            if self.nodes[y].delta < MIN_SAFE_DELTA || self.nodes[y].delta > MAX_SAFE_DELTA {
                self.request_normalize_delta = true;
            }
        }

        if y == self.root {
            self.root = x;
            self.nodes[x].red = false;
            self.detach(z);
            self.reset_sentinel();
            self.recompute_max_end(x);
            self.nodes[self.root].parent = SENTINEL;
            return;
        }

        let y_was_red = self.nodes[y].red;
        let y_parent = self.nodes[y].parent;
        if y == self.nodes[y_parent].left {
            self.nodes[y_parent].left = x;
        } else {
            self.nodes[y_parent].right = x;
        }

        if y == z {
            self.nodes[x].parent = self.nodes[y].parent;
        } else {
            if self.nodes[y].parent == z {
                self.nodes[x].parent = y;
            } else {
                self.nodes[x].parent = self.nodes[y].parent;
            }
            self.nodes[y].left = self.nodes[z].left;
            self.nodes[y].right = self.nodes[z].right;
            self.nodes[y].parent = self.nodes[z].parent;
            self.nodes[y].red = self.nodes[z].red;
            if z == self.root {
                self.root = y;
            } else {
                let z_parent = self.nodes[z].parent;
                if z == self.nodes[z_parent].left {
                    self.nodes[z_parent].left = y;
                } else {
                    self.nodes[z_parent].right = y;
                }
            }
            let (yl, yr) = (self.nodes[y].left, self.nodes[y].right);
            if yl != SENTINEL {
                self.nodes[yl].parent = y;
            }
            if yr != SENTINEL {
                self.nodes[yr].parent = y;
            }
        }

        self.detach(z);

        if y_was_red {
            let xp = self.nodes[x].parent;
            self.recompute_max_end_walk_to_root(xp);
            if y != z {
                self.recompute_max_end_walk_to_root(y);
                let yp = self.nodes[y].parent;
                self.recompute_max_end_walk_to_root(yp);
            }
            self.reset_sentinel();
            return;
        }

        self.recompute_max_end_walk_to_root(x);
        let xp = self.nodes[x].parent;
        self.recompute_max_end_walk_to_root(xp);
        if y != z {
            self.recompute_max_end_walk_to_root(y);
            let yp = self.nodes[y].parent;
            self.recompute_max_end_walk_to_root(yp);
        }

        // RB-DELETE-FIXUP
        let mut x = x;
        while x != self.root && !self.nodes[x].red {
            let x_parent = self.nodes[x].parent;
            if x == self.nodes[x_parent].left {
                let mut w = self.nodes[x_parent].right;
                if self.nodes[w].red {
                    self.nodes[w].red = false;
                    self.nodes[x_parent].red = true;
                    self.left_rotate(x_parent);
                    w = self.nodes[self.nodes[x].parent].right;
                }
                let (wl, wr) = (self.nodes[w].left, self.nodes[w].right);
                if !self.nodes[wl].red && !self.nodes[wr].red {
                    self.nodes[w].red = true;
                    x = self.nodes[x].parent;
                } else {
                    if !self.nodes[wr].red {
                        self.nodes[wl].red = false;
                        self.nodes[w].red = true;
                        self.right_rotate(w);
                        w = self.nodes[self.nodes[x].parent].right;
                    }
                    let xp = self.nodes[x].parent;
                    self.nodes[w].red = self.nodes[xp].red;
                    self.nodes[xp].red = false;
                    let wr = self.nodes[w].right;
                    self.nodes[wr].red = false;
                    self.left_rotate(xp);
                    x = self.root;
                }
            } else {
                let mut w = self.nodes[x_parent].left;
                if self.nodes[w].red {
                    self.nodes[w].red = false;
                    self.nodes[x_parent].red = true;
                    self.right_rotate(x_parent);
                    w = self.nodes[self.nodes[x].parent].left;
                }
                let (wl, wr) = (self.nodes[w].left, self.nodes[w].right);
                if !self.nodes[wl].red && !self.nodes[wr].red {
                    self.nodes[w].red = true;
                    x = self.nodes[x].parent;
                } else {
                    if !self.nodes[wl].red {
                        self.nodes[wr].red = false;
                        self.nodes[w].red = true;
                        self.left_rotate(w);
                        w = self.nodes[self.nodes[x].parent].left;
                    }
                    let xp = self.nodes[x].parent;
                    self.nodes[w].red = self.nodes[xp].red;
                    self.nodes[xp].red = false;
                    let wl = self.nodes[w].left;
                    self.nodes[wl].red = false;
                    self.right_rotate(xp);
                    x = self.root;
                }
            }
        }
        self.nodes[x].red = false;
        self.reset_sentinel();
    }

    /// `z.detach()`: a deleted node points at nothing.
    fn detach(&mut self, z: usize) {
        self.nodes[z].parent = SENTINEL;
        self.nodes[z].left = SENTINEL;
        self.nodes[z].right = SENTINEL;
    }

    fn leftest(&self, mut node: usize) -> usize {
        while self.nodes[node].left != SENTINEL {
            node = self.nodes[node].left;
        }
        node
    }

    /// `resetSentinel`: the sentinel's fields are scratch space during a rebalance, so they are reset after it.
    fn reset_sentinel(&mut self) {
        let s = &mut self.nodes[SENTINEL];
        s.parent = SENTINEL;
        s.delta = 0;
        s.start = 0;
        s.end = 0;
    }

    // ---- Rotations ----

    fn left_rotate(&mut self, x: usize) {
        let y = self.nodes[x].right;
        // y's delta is no longer influenced by x's delta
        self.nodes[y].delta += self.nodes[x].delta;
        if self.nodes[y].delta < MIN_SAFE_DELTA || self.nodes[y].delta > MAX_SAFE_DELTA {
            self.request_normalize_delta = true;
        }
        let x_delta = self.nodes[x].delta;
        self.nodes[y].start += x_delta;
        self.nodes[y].end += x_delta;
        // turn y's left subtree into x's right subtree
        let yl = self.nodes[y].left;
        self.nodes[x].right = yl;
        if yl != SENTINEL {
            self.nodes[yl].parent = x;
        }
        // link x's parent to y
        self.nodes[y].parent = self.nodes[x].parent;
        let xp = self.nodes[x].parent;
        if xp == SENTINEL {
            self.root = y;
        } else if x == self.nodes[xp].left {
            self.nodes[xp].left = y;
        } else {
            self.nodes[xp].right = y;
        }
        // put x on y's left
        self.nodes[y].left = x;
        self.nodes[x].parent = y;
        self.recompute_max_end(x);
        self.recompute_max_end(y);
    }

    fn right_rotate(&mut self, y: usize) {
        let x = self.nodes[y].left;
        self.nodes[y].delta -= self.nodes[x].delta;
        if self.nodes[y].delta < MIN_SAFE_DELTA || self.nodes[y].delta > MAX_SAFE_DELTA {
            self.request_normalize_delta = true;
        }
        let x_delta = self.nodes[x].delta;
        self.nodes[y].start -= x_delta;
        self.nodes[y].end -= x_delta;
        self.nodes[y].left = self.nodes[x].right;
        let xr = self.nodes[x].right;
        if xr != SENTINEL {
            self.nodes[xr].parent = y;
        }
        self.nodes[x].parent = self.nodes[y].parent;
        let yp = self.nodes[y].parent;
        if yp == SENTINEL {
            self.root = x;
        } else if y == self.nodes[yp].right {
            self.nodes[yp].right = x;
        } else {
            self.nodes[yp].left = x;
        }
        self.nodes[x].right = y;
        self.nodes[y].parent = x;
        self.recompute_max_end(y);
        self.recompute_max_end(x);
    }

    // ---- The max-end augmentation ----

    fn compute_max_end(&self, node: usize) -> i64 {
        let n = &self.nodes[node];
        let mut max_end = n.end;
        if n.left != SENTINEL {
            let left_max_end = self.nodes[n.left].max_end;
            if left_max_end > max_end {
                max_end = left_max_end;
            }
        }
        if n.right != SENTINEL {
            let right_max_end = self.nodes[n.right].max_end + n.delta;
            if right_max_end > max_end {
                max_end = right_max_end;
            }
        }
        max_end
    }

    fn recompute_max_end(&mut self, node: usize) {
        self.nodes[node].max_end = self.compute_max_end(node);
    }

    fn recompute_max_end_walk_to_root(&mut self, mut node: usize) {
        while node != SENTINEL {
            let max_end = self.compute_max_end(node);
            if self.nodes[node].max_end == max_end {
                // no need to go further
                return;
            }
            self.nodes[node].max_end = max_end;
            node = self.nodes[node].parent;
        }
    }
}
