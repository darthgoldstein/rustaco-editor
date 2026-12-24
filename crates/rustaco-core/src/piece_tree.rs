//! A line-for-line port of Monaco's piece tree text buffer
//! (`editor/common/model/pieceTreeTextBuffer/pieceTreeBase.js`, `rbTreeBase.js` and
//! `pieceTreeTextBufferBuilder.js`, Monaco 0.58.0).
//!
//! Differences from the JavaScript, none of which change any observable result:
//! - Tree nodes live in an arena. Index [`SENTINEL`] is Monaco's shared sentinel node. Released
//!   nodes are reused. Node pointers become indices.
//! - Monaco's search cache and last-visited-line cache are not ported. Each lookup takes the
//!   uncached path, which the cache is designed to shortcut.
//! - Text is UTF-16 code units (`u16`), as in JavaScript strings. Lone surrogates are kept.
//! - Search (`findMatches*`), snapshots and `getNearestChunk` belong to later milestones and are
//!   not ported here.
//!
//! Coordinates are 0-based line and column inside the code, as in Monaco's internal code.
//!
//! The module exposes the whole ported surface; parts not yet reached from the public API are allowed
//! to be unused until the milestones that need them land.

#![allow(dead_code)]

use std::cell::RefCell;
use std::cmp::Ordering;

pub const SENTINEL: usize = 0;
const AVERAGE_BUFFER_SIZE: i64 = 65535;

const CR: u16 = 13;
const LF: u16 = 10;
const BOM: u16 = 0xFEFF;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub line: i64,
    pub column: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Piece {
    pub buffer_index: usize,
    pub start: Cursor,
    pub end: Cursor,
    pub line_feed_cnt: i64,
    pub length: i64,
}

#[derive(Clone, Debug, Default)]
pub struct StringBuffer {
    pub buffer: Vec<u16>,
    pub line_starts: Vec<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    Black,
    Red,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    piece: Piece,
    color: Color,
    size_left: i64,
    lf_left: i64,
    parent: usize,
    left: usize,
    right: usize,
}

/// Monaco's `{ node, remainder, nodeStartOffset }`.
#[derive(Clone, Copy, Debug)]
pub struct NodePos {
    pub node: usize,
    pub remainder: i64,
    pub node_start_offset: i64,
}

pub fn is_high_surrogate(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

/// `createLineStartsFast`: start offsets of each line in `s`, with `\r\n`, lone `\r` and `\n` as breaks.
pub fn create_line_starts_fast(s: &[u16]) -> Vec<i64> {
    let mut r = vec![0i64];
    let len = s.len();
    let mut i = 0;
    while i < len {
        let c = s[i];
        if c == CR {
            if i + 1 < len && s[i + 1] == LF {
                r.push(i as i64 + 2);
                i += 1;
            } else {
                r.push(i as i64 + 1);
            }
        } else if c == LF {
            r.push(i as i64 + 1);
        }
        i += 1;
    }
    r
}

/// `createLineStarts`: the same line starts, plus the counts of CR, LF and CRLF breaks.
struct LineStartInfo {
    line_starts: Vec<i64>,
    cr: i64,
    lf: i64,
    crlf: i64,
}

fn create_line_starts(s: &[u16]) -> LineStartInfo {
    let mut r = vec![0i64];
    let (mut cr, mut lf, mut crlf) = (0i64, 0i64, 0i64);
    let len = s.len();
    let mut i = 0;
    while i < len {
        let c = s[i];
        if c == CR {
            if i + 1 < len && s[i + 1] == LF {
                crlf += 1;
                r.push(i as i64 + 2);
                i += 1;
            } else {
                cr += 1;
                r.push(i as i64 + 1);
            }
        } else if c == LF {
            lf += 1;
            r.push(i as i64 + 1);
        }
        i += 1;
    }
    LineStartInfo {
        line_starts: r,
        cr,
        lf,
        crlf,
    }
}

fn starts_with_lf(val: &[u16]) -> bool {
    val.first() == Some(&LF)
}

fn ends_with_cr(val: &[u16]) -> bool {
    val.last() == Some(&CR)
}

/// Monaco's `PieceTreeTextBufferBuilder`: accepts text chunks, then produces buffers and the EOL.
#[derive(Default)]
pub struct Builder {
    chunks: Vec<StringBuffer>,
    bom: Vec<u16>,
    has_previous_char: bool,
    previous_char: u16,
    cr: i64,
    lf: i64,
    crlf: i64,
}

impl Builder {
    pub fn accept_chunk(&mut self, chunk: &[u16]) {
        if chunk.is_empty() {
            return;
        }
        let mut chunk = chunk;
        if self.chunks.is_empty() && chunk.first() == Some(&BOM) {
            self.bom = vec![BOM];
            chunk = &chunk[1..];
        }
        match chunk.last() {
            Some(&last) if last == CR || is_high_surrogate(last) => {
                self.accept_chunk1(&chunk[..chunk.len() - 1], false);
                self.has_previous_char = true;
                self.previous_char = last;
            }
            last => {
                self.accept_chunk1(chunk, false);
                self.has_previous_char = false;
                self.previous_char = last.copied().unwrap_or(0);
            }
        }
    }

    fn accept_chunk1(&mut self, chunk: &[u16], allow_empty: bool) {
        if !allow_empty && chunk.is_empty() {
            return;
        }
        if self.has_previous_char {
            let mut joined = vec![self.previous_char];
            joined.extend_from_slice(chunk);
            self.accept_chunk2(&joined);
        } else {
            self.accept_chunk2(chunk);
        }
    }

    fn accept_chunk2(&mut self, chunk: &[u16]) {
        let info = create_line_starts(chunk);
        self.chunks.push(StringBuffer {
            buffer: chunk.to_vec(),
            line_starts: info.line_starts,
        });
        self.cr += info.cr;
        self.lf += info.lf;
        self.crlf += info.crlf;
    }

    /// `finish(normalizeEOL = true)`: completes the last chunk and returns the buffer.
    pub fn finish(mut self) -> PieceTree {
        self.finish_chunks();
        let eol = self.get_eol();
        let mut chunks = self.chunks;
        if (eol == "\r\n" && (self.cr > 0 || self.lf > 0))
            || (eol == "\n" && (self.cr > 0 || self.crlf > 0))
        {
            for chunk in chunks.iter_mut() {
                let text = normalize_breaks(&chunk.buffer, eol);
                chunk.line_starts = create_line_starts_fast(&text);
                chunk.buffer = text;
            }
        }
        PieceTree::create(chunks, self.bom, eol, true)
    }

    fn finish_chunks(&mut self) {
        if self.chunks.is_empty() {
            self.accept_chunk1(&[], true);
        }
        if self.has_previous_char {
            self.has_previous_char = false;
            let last_chunk = self
                .chunks
                .last_mut()
                .expect("a chunk exists after accept_chunk1");
            last_chunk.buffer.push(self.previous_char);
            last_chunk.line_starts = create_line_starts_fast(&last_chunk.buffer);
            if self.previous_char == CR {
                self.cr += 1;
            }
        }
    }

    /// `_getEOL(defaultEOL)` with the default LF, as used by `createModel` and `setValue`.
    fn get_eol(&self) -> &'static str {
        let total = self.cr + self.lf + self.crlf;
        let total_cr = self.cr + self.crlf;
        if total == 0 {
            return "\n";
        }
        if total_cr as f64 > total as f64 / 2.0 {
            return "\r\n";
        }
        "\n"
    }
}

/// `text.replace(/\r\n|\r|\n/g, eol)`.
pub fn normalize_breaks(text: &[u16], eol: &str) -> Vec<u16> {
    let eol_units: Vec<u16> = eol.encode_utf16().collect();
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            CR if i + 1 < text.len() && text[i + 1] == LF => {
                out.extend_from_slice(&eol_units);
                i += 2;
            }
            CR | LF => {
                out.extend_from_slice(&eol_units);
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Monaco's `PieceTreeBase` with the red-black tree of `rbTreeBase.js` folded in.
#[derive(Debug, Clone)]
pub struct PieceTree {
    buffers: Vec<StringBuffer>,
    nodes: Vec<Node>,
    free: Vec<usize>,
    root: usize,
    last_change_buffer_pos: Cursor,
    line_cnt: i64,
    length: i64,
    bom: Vec<u16>,
    eol: &'static str,
    eol_normalized: bool,
    /// Monaco's `PieceTreeSearchCache(1)` for `nodeAt`, and the line cache of `getLineRawContent`.
    search_cache: RefCell<Vec<CacheNode>>,
    /// Monaco's `_lastVisitedLine`: the last line read by `getLineContent`, and its text.
    last_visited: RefCell<(i64, Vec<u16>)>,
}

/// A cached node position: the node, its start offset, and, for line lookups, its start line (0 when absent).
#[derive(Clone, Copy, Debug)]
struct CacheNode {
    node: usize,
    node_start_offset: i64,
    node_start_line_number: i64,
}

impl PieceTree {
    /// `PieceTreeBase.create`: the buffers and the tree built from chunks in order.
    fn create(
        chunks: Vec<StringBuffer>,
        bom: Vec<u16>,
        eol: &'static str,
        eol_normalized: bool,
    ) -> Self {
        let sentinel = Node {
            piece: Piece::default(),
            color: Color::Black,
            size_left: 0,
            lf_left: 0,
            parent: SENTINEL,
            left: SENTINEL,
            right: SENTINEL,
        };
        let mut tree = PieceTree {
            buffers: vec![StringBuffer {
                buffer: Vec::new(),
                line_starts: vec![0],
            }],
            nodes: vec![sentinel],
            free: Vec::new(),
            root: SENTINEL,
            last_change_buffer_pos: Cursor::default(),
            search_cache: RefCell::new(Vec::new()),
            last_visited: RefCell::new((0, Vec::new())),
            line_cnt: 1,
            length: 0,
            bom,
            eol,
            eol_normalized,
        };
        let mut last_node = SENTINEL;
        for (i, mut chunk) in chunks.into_iter().enumerate() {
            if !chunk.buffer.is_empty() {
                if chunk.line_starts.is_empty() {
                    chunk.line_starts = create_line_starts_fast(&chunk.buffer);
                }
                let last = *chunk
                    .line_starts
                    .last()
                    .expect("line starts are never empty");
                let piece = Piece {
                    buffer_index: i + 1,
                    start: Cursor { line: 0, column: 0 },
                    end: Cursor {
                        line: chunk.line_starts.len() as i64 - 1,
                        column: chunk.buffer.len() as i64 - last,
                    },
                    line_feed_cnt: chunk.line_starts.len() as i64 - 1,
                    length: chunk.buffer.len() as i64,
                };
                tree.buffers.push(chunk);
                last_node = tree.rb_insert_right(last_node, piece);
            }
        }
        tree.compute_buffer_metadata();
        tree
    }

    /// `createTextBuffer(text)`: the builder path used for `createModel` and `setValue`.
    pub fn from_text(text: &[u16]) -> Self {
        let mut builder = Builder::default();
        builder.accept_chunk(text);
        builder.finish()
    }

    pub fn bom(&self) -> &[u16] {
        &self.bom
    }

    pub fn eol(&self) -> &'static str {
        self.eol
    }

    pub fn eol_normalized(&self) -> bool {
        self.eol_normalized
    }

    fn eol_length(&self) -> i64 {
        self.eol.len() as i64
    }

    /// `normalizeEOL(eol)`: rebuilds the buffers with every break replaced by `eol`, chunked as Monaco does.
    pub fn normalize_eol(&mut self, eol: &'static str) {
        let average = AVERAGE_BUFFER_SIZE;
        let min = average - average / 3;
        let max = min * 2;
        let mut temp_chunk: Vec<u16> = Vec::new();
        let mut temp_chunk_len: i64 = 0;
        let mut chunks: Vec<StringBuffer> = Vec::new();
        let mut pieces: Vec<Vec<u16>> = Vec::new();
        self.iterate(self.root, &mut |tree, node| {
            let content = tree.node_content(node);
            let len = content.len() as i64;
            if temp_chunk_len <= min || temp_chunk_len + len < max {
                temp_chunk.extend_from_slice(&content);
                temp_chunk_len += len;
                return true;
            }
            pieces.push(std::mem::take(&mut temp_chunk));
            temp_chunk = content;
            temp_chunk_len = len;
            true
        });
        if temp_chunk_len > 0 {
            pieces.push(temp_chunk);
        }
        for piece in pieces {
            let text = normalize_breaks(&piece, eol);
            chunks.push(StringBuffer {
                line_starts: create_line_starts_fast(&text),
                buffer: text,
            });
        }
        let bom = std::mem::take(&mut self.bom);
        *self = PieceTree::create(chunks, bom, eol, true);
    }

    pub fn length(&self) -> i64 {
        self.length
    }

    pub fn line_count(&self) -> i64 {
        self.line_cnt
    }

    // ---- node arena and red-black tree (rbTreeBase.js) --------------------------------------

    fn alloc(&mut self, piece: Piece, color: Color) -> usize {
        let node = Node {
            piece,
            color,
            size_left: 0,
            lf_left: 0,
            parent: SENTINEL,
            left: SENTINEL,
            right: SENTINEL,
        };
        if let Some(i) = self.free.pop() {
            self.nodes[i] = node;
            i
        } else {
            self.nodes.push(node);
            self.nodes.len() - 1
        }
    }

    /// `TreeNode.detach()`: the node is no longer part of the tree and its index can be reused.
    fn release(&mut self, z: usize) {
        self.nodes[z].parent = SENTINEL;
        self.nodes[z].left = SENTINEL;
        self.nodes[z].right = SENTINEL;
        self.free.push(z);
    }

    fn reset_sentinel(&mut self) {
        self.nodes[SENTINEL].parent = SENTINEL;
    }

    fn leftest(&self, mut x: usize) -> usize {
        while self.nodes[x].left != SENTINEL {
            x = self.nodes[x].left;
        }
        x
    }

    fn righttest(&self, mut x: usize) -> usize {
        while self.nodes[x].right != SENTINEL {
            x = self.nodes[x].right;
        }
        x
    }

    /// `TreeNode.next()`.
    fn next(&self, x: usize) -> usize {
        if self.nodes[x].right != SENTINEL {
            return self.leftest(self.nodes[x].right);
        }
        let mut node = x;
        while self.nodes[node].parent != SENTINEL {
            if self.nodes[self.nodes[node].parent].left == node {
                break;
            }
            node = self.nodes[node].parent;
        }
        if self.nodes[node].parent == SENTINEL {
            SENTINEL
        } else {
            self.nodes[node].parent
        }
    }

    /// `TreeNode.prev()`.
    fn prev(&self, x: usize) -> usize {
        if self.nodes[x].left != SENTINEL {
            return self.righttest(self.nodes[x].left);
        }
        let mut node = x;
        while self.nodes[node].parent != SENTINEL {
            if self.nodes[self.nodes[node].parent].right == node {
                break;
            }
            node = self.nodes[node].parent;
        }
        if self.nodes[node].parent == SENTINEL {
            SENTINEL
        } else {
            self.nodes[node].parent
        }
    }

    fn calculate_size(&self, mut node: usize) -> i64 {
        let mut total = 0;
        while node != SENTINEL {
            total += self.nodes[node].size_left + self.nodes[node].piece.length;
            node = self.nodes[node].right;
        }
        total
    }

    fn calculate_lf(&self, mut node: usize) -> i64 {
        let mut total = 0;
        while node != SENTINEL {
            total += self.nodes[node].lf_left + self.nodes[node].piece.line_feed_cnt;
            node = self.nodes[node].right;
        }
        total
    }

    fn left_rotate(&mut self, x: usize) {
        let y = self.nodes[x].right;
        self.nodes[y].size_left += self.nodes[x].size_left + self.nodes[x].piece.length;
        self.nodes[y].lf_left += self.nodes[x].lf_left + self.nodes[x].piece.line_feed_cnt;
        self.nodes[x].right = self.nodes[y].left;
        if self.nodes[y].left != SENTINEL {
            let yl = self.nodes[y].left;
            self.nodes[yl].parent = x;
        }
        self.nodes[y].parent = self.nodes[x].parent;
        let p = self.nodes[x].parent;
        if p == SENTINEL {
            self.root = y;
        } else if self.nodes[p].left == x {
            self.nodes[p].left = y;
        } else {
            self.nodes[p].right = y;
        }
        self.nodes[y].left = x;
        self.nodes[x].parent = y;
    }

    fn right_rotate(&mut self, y: usize) {
        let x = self.nodes[y].left;
        self.nodes[y].left = self.nodes[x].right;
        if self.nodes[x].right != SENTINEL {
            let xr = self.nodes[x].right;
            self.nodes[xr].parent = y;
        }
        self.nodes[x].parent = self.nodes[y].parent;
        self.nodes[y].size_left -= self.nodes[x].size_left + self.nodes[x].piece.length;
        self.nodes[y].lf_left -= self.nodes[x].lf_left + self.nodes[x].piece.line_feed_cnt;
        let p = self.nodes[y].parent;
        if p == SENTINEL {
            self.root = x;
        } else if y == self.nodes[p].right {
            self.nodes[p].right = x;
        } else {
            self.nodes[p].left = x;
        }
        self.nodes[x].right = y;
        self.nodes[y].parent = x;
    }

    fn rb_delete(&mut self, z: usize) {
        let (x, y);
        if self.nodes[z].left == SENTINEL {
            y = z;
            x = self.nodes[y].right;
        } else if self.nodes[z].right == SENTINEL {
            y = z;
            x = self.nodes[y].left;
        } else {
            y = self.leftest(self.nodes[z].right);
            x = self.nodes[y].right;
        }

        if y == self.root {
            self.root = x;
            self.nodes[x].color = Color::Black;
            self.release(z);
            self.reset_sentinel();
            let root = self.root;
            self.nodes[root].parent = SENTINEL;
            return;
        }

        let y_was_red = self.nodes[y].color == Color::Red;
        let yp = self.nodes[y].parent;
        if y == self.nodes[yp].left {
            self.nodes[yp].left = x;
        } else {
            self.nodes[yp].right = x;
        }

        if y == z {
            self.nodes[x].parent = self.nodes[y].parent;
            self.recompute_tree_metadata(x);
        } else {
            if self.nodes[y].parent == z {
                self.nodes[x].parent = y;
            } else {
                self.nodes[x].parent = self.nodes[y].parent;
            }
            self.recompute_tree_metadata(x);
            self.nodes[y].left = self.nodes[z].left;
            self.nodes[y].right = self.nodes[z].right;
            self.nodes[y].parent = self.nodes[z].parent;
            self.nodes[y].color = self.nodes[z].color;
            if z == self.root {
                self.root = y;
            } else {
                let zp = self.nodes[z].parent;
                if z == self.nodes[zp].left {
                    self.nodes[zp].left = y;
                } else {
                    self.nodes[zp].right = y;
                }
            }
            if self.nodes[y].left != SENTINEL {
                let yl = self.nodes[y].left;
                self.nodes[yl].parent = y;
            }
            if self.nodes[y].right != SENTINEL {
                let yr = self.nodes[y].right;
                self.nodes[yr].parent = y;
            }
            self.nodes[y].size_left = self.nodes[z].size_left;
            self.nodes[y].lf_left = self.nodes[z].lf_left;
            self.recompute_tree_metadata(y);
        }
        self.release(z);

        let xp = self.nodes[x].parent;
        if self.nodes[xp].left == x {
            let new_size_left = self.calculate_size(x);
            let new_lf_left = self.calculate_lf(x);
            if new_size_left != self.nodes[xp].size_left || new_lf_left != self.nodes[xp].lf_left {
                let delta = new_size_left - self.nodes[xp].size_left;
                let lf_delta = new_lf_left - self.nodes[xp].lf_left;
                self.nodes[xp].size_left = new_size_left;
                self.nodes[xp].lf_left = new_lf_left;
                self.update_tree_metadata(xp, delta, lf_delta);
            }
        }
        let xp = self.nodes[x].parent;
        self.recompute_tree_metadata(xp);

        if y_was_red {
            self.reset_sentinel();
            return;
        }

        // RB-DELETE-FIXUP
        let mut x = x;
        while x != self.root && self.nodes[x].color == Color::Black {
            let p = self.nodes[x].parent;
            if x == self.nodes[p].left {
                let mut w = self.nodes[p].right;
                if self.nodes[w].color == Color::Red {
                    self.nodes[w].color = Color::Black;
                    self.nodes[p].color = Color::Red;
                    self.left_rotate(p);
                    w = self.nodes[self.nodes[x].parent].right;
                }
                let (wl, wr) = (self.nodes[w].left, self.nodes[w].right);
                if self.nodes[wl].color == Color::Black && self.nodes[wr].color == Color::Black {
                    self.nodes[w].color = Color::Red;
                    x = self.nodes[x].parent;
                } else {
                    if self.nodes[wr].color == Color::Black {
                        self.nodes[wl].color = Color::Black;
                        self.nodes[w].color = Color::Red;
                        self.right_rotate(w);
                        w = self.nodes[self.nodes[x].parent].right;
                    }
                    let xp = self.nodes[x].parent;
                    self.nodes[w].color = self.nodes[xp].color;
                    self.nodes[xp].color = Color::Black;
                    let wr = self.nodes[w].right;
                    self.nodes[wr].color = Color::Black;
                    self.left_rotate(xp);
                    x = self.root;
                }
            } else {
                let mut w = self.nodes[p].left;
                if self.nodes[w].color == Color::Red {
                    self.nodes[w].color = Color::Black;
                    self.nodes[p].color = Color::Red;
                    self.right_rotate(p);
                    w = self.nodes[self.nodes[x].parent].left;
                }
                let (wl, wr) = (self.nodes[w].left, self.nodes[w].right);
                if self.nodes[wl].color == Color::Black && self.nodes[wr].color == Color::Black {
                    self.nodes[w].color = Color::Red;
                    x = self.nodes[x].parent;
                } else {
                    if self.nodes[wl].color == Color::Black {
                        self.nodes[wr].color = Color::Black;
                        self.nodes[w].color = Color::Red;
                        self.left_rotate(w);
                        w = self.nodes[self.nodes[x].parent].left;
                    }
                    let xp = self.nodes[x].parent;
                    self.nodes[w].color = self.nodes[xp].color;
                    self.nodes[xp].color = Color::Black;
                    let wl = self.nodes[w].left;
                    self.nodes[wl].color = Color::Black;
                    self.right_rotate(xp);
                    x = self.root;
                }
            }
        }
        self.nodes[x].color = Color::Black;
        self.reset_sentinel();
    }

    fn fix_insert(&mut self, mut x: usize) {
        self.recompute_tree_metadata(x);
        while x != self.root && self.nodes[self.nodes[x].parent].color == Color::Red {
            let p = self.nodes[x].parent;
            if p == self.nodes[self.nodes[p].parent].left {
                let g = self.nodes[p].parent;
                let y = self.nodes[g].right;
                if self.nodes[y].color == Color::Red {
                    self.nodes[p].color = Color::Black;
                    self.nodes[y].color = Color::Black;
                    self.nodes[g].color = Color::Red;
                    x = g;
                } else {
                    if x == self.nodes[p].right {
                        x = p;
                        self.left_rotate(x);
                    }
                    let p = self.nodes[x].parent;
                    let g = self.nodes[p].parent;
                    self.nodes[p].color = Color::Black;
                    self.nodes[g].color = Color::Red;
                    self.right_rotate(g);
                }
            } else {
                let g = self.nodes[p].parent;
                let y = self.nodes[g].left;
                if self.nodes[y].color == Color::Red {
                    self.nodes[p].color = Color::Black;
                    self.nodes[y].color = Color::Black;
                    self.nodes[g].color = Color::Red;
                    x = g;
                } else {
                    if x == self.nodes[p].left {
                        x = p;
                        self.right_rotate(x);
                    }
                    let p = self.nodes[x].parent;
                    let g = self.nodes[p].parent;
                    self.nodes[p].color = Color::Black;
                    self.nodes[g].color = Color::Red;
                    self.left_rotate(g);
                }
            }
        }
        let root = self.root;
        self.nodes[root].color = Color::Black;
    }

    fn update_tree_metadata(&mut self, mut x: usize, delta: i64, lf_delta: i64) {
        while x != self.root && x != SENTINEL {
            let p = self.nodes[x].parent;
            if self.nodes[p].left == x {
                self.nodes[p].size_left += delta;
                self.nodes[p].lf_left += lf_delta;
            }
            x = p;
        }
    }

    fn recompute_tree_metadata(&mut self, mut x: usize) {
        if x == self.root {
            return;
        }
        while x != self.root && x == self.nodes[self.nodes[x].parent].right {
            x = self.nodes[x].parent;
        }
        if x == self.root {
            return;
        }
        x = self.nodes[x].parent;
        let left = self.nodes[x].left;
        let delta = self.calculate_size(left) - self.nodes[x].size_left;
        let lf_delta = self.calculate_lf(left) - self.nodes[x].lf_left;
        self.nodes[x].size_left += delta;
        self.nodes[x].lf_left += lf_delta;
        while x != self.root && (delta != 0 || lf_delta != 0) {
            let p = self.nodes[x].parent;
            if self.nodes[p].left == x {
                self.nodes[p].size_left += delta;
                self.nodes[p].lf_left += lf_delta;
            }
            x = p;
        }
    }

    /// `rbInsertRight(node, p)`. `node` is ignored when the tree is empty.
    fn rb_insert_right(&mut self, node: usize, p: Piece) -> usize {
        let z = self.alloc(p, Color::Red);
        if self.root == SENTINEL {
            self.root = z;
            self.nodes[z].color = Color::Black;
        } else if self.nodes[node].right == SENTINEL {
            self.nodes[node].right = z;
            self.nodes[z].parent = node;
        } else {
            let next = self.leftest(self.nodes[node].right);
            self.nodes[next].left = z;
            self.nodes[z].parent = next;
        }
        self.fix_insert(z);
        z
    }

    /// `rbInsertLeft(node, p)`. `node` is ignored when the tree is empty.
    fn rb_insert_left(&mut self, node: usize, p: Piece) -> usize {
        let z = self.alloc(p, Color::Red);
        if self.root == SENTINEL {
            self.root = z;
            self.nodes[z].color = Color::Black;
        } else if self.nodes[node].left == SENTINEL {
            self.nodes[node].left = z;
            self.nodes[z].parent = node;
        } else {
            let prev = self.righttest(self.nodes[node].left);
            self.nodes[prev].right = z;
            self.nodes[z].parent = prev;
        }
        self.fix_insert(z);
        z
    }

    fn delete_nodes(&mut self, nodes: &[usize]) {
        for &n in nodes {
            self.rb_delete(n);
        }
    }

    /// In-order traversal; the callback returns `false` to stop. Mirrors `iterate` in Monaco,
    /// including the call on the sentinel for an empty tree.
    fn iterate(&self, node: usize, callback: &mut dyn FnMut(&Self, usize) -> bool) -> bool {
        if node == SENTINEL {
            return callback(self, SENTINEL);
        }
        let left_ret = self.iterate(self.nodes[node].left, callback);
        if !left_ret {
            return left_ret;
        }
        callback(self, node) && self.iterate(self.nodes[node].right, callback)
    }

    // ---- buffer helpers ---------------------------------------------------------------------

    fn offset_in_buffer(&self, buffer_index: usize, cursor: Cursor) -> i64 {
        self.buffers[buffer_index].line_starts[cursor.line as usize] + cursor.column
    }

    fn node_content(&self, node: usize) -> Vec<u16> {
        if node == SENTINEL {
            return Vec::new();
        }
        self.piece_content(self.nodes[node].piece)
    }

    fn piece_content(&self, piece: Piece) -> Vec<u16> {
        let start = self.offset_in_buffer(piece.buffer_index, piece.start) as usize;
        let end = self.offset_in_buffer(piece.buffer_index, piece.end) as usize;
        self.buffers[piece.buffer_index].buffer[start..end].to_vec()
    }

    /// `positionInBuffer(node, remainder)`: the line and column of a node offset inside its buffer.
    fn position_in_buffer(&self, node: usize, remainder: i64) -> Cursor {
        let piece = self.nodes[node].piece;
        let line_starts = &self.buffers[piece.buffer_index].line_starts;
        let start_offset = line_starts[piece.start.line as usize] + piece.start.column;
        let offset = start_offset + remainder;
        let mut low = piece.start.line;
        let mut high = piece.end.line;
        let mut mid: i64 = 0;
        let mut mid_start: i64 = 0;
        while low <= high {
            mid = low + (high - low) / 2;
            mid_start = line_starts[mid as usize];
            if mid == high {
                break;
            }
            let mid_stop = line_starts[mid as usize + 1];
            if offset < mid_start {
                high = mid - 1;
            } else if offset >= mid_stop {
                low = mid + 1;
            } else {
                break;
            }
        }
        Cursor {
            line: mid,
            column: offset - mid_start,
        }
    }

    /// `getLineFeedCnt(bufferIndex, start, end)`: line breaks between two cursors in one buffer,
    /// where a CR at `end` that is followed by LF does not count.
    fn get_line_feed_cnt(&self, buffer_index: usize, start: Cursor, end: Cursor) -> i64 {
        if end.column == 0 {
            return end.line - start.line;
        }
        let line_starts = &self.buffers[buffer_index].line_starts;
        if end.line == line_starts.len() as i64 - 1 {
            return end.line - start.line;
        }
        let next_line_start_offset = line_starts[end.line as usize + 1];
        let end_offset = line_starts[end.line as usize] + end.column;
        if next_line_start_offset > end_offset + 1 {
            return end.line - start.line;
        }
        let previous_char_offset = end_offset - 1;
        if self.buffers[buffer_index].buffer[previous_char_offset as usize] == CR {
            end.line - start.line + 1
        } else {
            end.line - start.line
        }
    }

    /// `getIndexOf(node, accumulatedValue)`.
    fn get_index_of(&self, node: usize, accumulated_value: i64) -> (i64, i64) {
        let piece = self.nodes[node].piece;
        let pos = self.position_in_buffer(node, accumulated_value);
        let line_cnt = pos.line - piece.start.line;
        if self.offset_in_buffer(piece.buffer_index, piece.end)
            - self.offset_in_buffer(piece.buffer_index, piece.start)
            == accumulated_value
        {
            let real_line_cnt = self.get_line_feed_cnt(piece.buffer_index, piece.start, pos);
            if real_line_cnt != line_cnt {
                return (real_line_cnt, 0);
            }
        }
        (line_cnt, pos.column)
    }

    /// `getAccumulatedValue(node, index)`: the offset of the start of line `index + 1` in the node.
    fn get_accumulated_value(&self, node: usize, index: i64) -> i64 {
        if index < 0 {
            return 0;
        }
        let piece = self.nodes[node].piece;
        let line_starts = &self.buffers[piece.buffer_index].line_starts;
        let expected_line_start_index = piece.start.line + index + 1;
        if expected_line_start_index > piece.end.line {
            line_starts[piece.end.line as usize] + piece.end.column
                - line_starts[piece.start.line as usize]
                - piece.start.column
        } else {
            line_starts[expected_line_start_index as usize]
                - line_starts[piece.start.line as usize]
                - piece.start.column
        }
    }

    fn delete_node_tail(&mut self, node: usize, pos: Cursor) {
        let piece = self.nodes[node].piece;
        let original_lf_cnt = piece.line_feed_cnt;
        let original_end_offset = self.offset_in_buffer(piece.buffer_index, piece.end);
        let new_end = pos;
        let new_end_offset = self.offset_in_buffer(piece.buffer_index, new_end);
        let new_line_feed_cnt = self.get_line_feed_cnt(piece.buffer_index, piece.start, new_end);
        let lf_delta = new_line_feed_cnt - original_lf_cnt;
        let size_delta = new_end_offset - original_end_offset;
        let new_length = piece.length + size_delta;
        self.nodes[node].piece = Piece {
            buffer_index: piece.buffer_index,
            start: piece.start,
            end: new_end,
            line_feed_cnt: new_line_feed_cnt,
            length: new_length,
        };
        self.update_tree_metadata(node, size_delta, lf_delta);
    }

    fn delete_node_head(&mut self, node: usize, pos: Cursor) {
        let piece = self.nodes[node].piece;
        let original_lf_cnt = piece.line_feed_cnt;
        let original_start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
        let new_start = pos;
        let new_line_feed_cnt = self.get_line_feed_cnt(piece.buffer_index, new_start, piece.end);
        let new_start_offset = self.offset_in_buffer(piece.buffer_index, new_start);
        let lf_delta = new_line_feed_cnt - original_lf_cnt;
        let size_delta = original_start_offset - new_start_offset;
        let new_length = piece.length + size_delta;
        self.nodes[node].piece = Piece {
            buffer_index: piece.buffer_index,
            start: new_start,
            end: piece.end,
            line_feed_cnt: new_line_feed_cnt,
            length: new_length,
        };
        self.update_tree_metadata(node, size_delta, lf_delta);
    }

    fn shrink_node(&mut self, node: usize, start: Cursor, end: Cursor) {
        let piece = self.nodes[node].piece;
        let original_start_pos = piece.start;
        let original_end_pos = piece.end;
        let old_length = piece.length;
        let old_lf_cnt = piece.line_feed_cnt;

        let new_end = start;
        let new_line_feed_cnt = self.get_line_feed_cnt(piece.buffer_index, piece.start, new_end);
        let new_length = self.offset_in_buffer(piece.buffer_index, start)
            - self.offset_in_buffer(piece.buffer_index, original_start_pos);
        self.nodes[node].piece = Piece {
            buffer_index: piece.buffer_index,
            start: piece.start,
            end: new_end,
            line_feed_cnt: new_line_feed_cnt,
            length: new_length,
        };
        self.update_tree_metadata(
            node,
            new_length - old_length,
            new_line_feed_cnt - old_lf_cnt,
        );

        let new_piece = Piece {
            buffer_index: piece.buffer_index,
            start: end,
            end: original_end_pos,
            line_feed_cnt: self.get_line_feed_cnt(piece.buffer_index, end, original_end_pos),
            length: self.offset_in_buffer(piece.buffer_index, original_end_pos)
                - self.offset_in_buffer(piece.buffer_index, end),
        };
        let new_node = self.rb_insert_right(node, new_piece);
        self.validate_crlf_with_prev_node(new_node);
    }

    fn append_to_node(&mut self, node: usize, value: &[u16]) {
        let mut value = value.to_vec();
        if self.adjust_carriage_return_from_next(&value, node) {
            value.push(LF);
        }
        let hit_crlf =
            self.should_check_crlf() && starts_with_lf(&value) && self.ends_with_cr_node(node);
        let start_offset = self.buffers[0].buffer.len() as i64;
        self.buffers[0].buffer.extend_from_slice(&value);
        let mut line_starts = create_line_starts_fast(&value);
        for ls in line_starts.iter_mut() {
            *ls += start_offset;
        }
        if hit_crlf {
            let n = self.buffers[0].line_starts.len();
            let prev_start_offset = self.buffers[0].line_starts[n - 2];
            self.buffers[0].line_starts.pop();
            self.last_change_buffer_pos = Cursor {
                line: self.last_change_buffer_pos.line - 1,
                column: start_offset - prev_start_offset,
            };
        }
        self.buffers[0]
            .line_starts
            .extend_from_slice(&line_starts[1..]);
        let end_index = self.buffers[0].line_starts.len() as i64 - 1;
        let end_column =
            self.buffers[0].buffer.len() as i64 - self.buffers[0].line_starts[end_index as usize];
        let new_end = Cursor {
            line: end_index,
            column: end_column,
        };
        let piece = self.nodes[node].piece;
        let new_length = piece.length + value.len() as i64;
        let old_lf_cnt = piece.line_feed_cnt;
        let new_lf_cnt = self.get_line_feed_cnt(0, piece.start, new_end);
        let lf_delta = new_lf_cnt - old_lf_cnt;
        self.nodes[node].piece = Piece {
            buffer_index: piece.buffer_index,
            start: piece.start,
            end: new_end,
            line_feed_cnt: new_lf_cnt,
            length: new_length,
        };
        self.last_change_buffer_pos = new_end;
        self.update_tree_metadata(node, value.len() as i64, lf_delta);
    }

    // ---- search cache (PieceTreeSearchCache with limit 1) ---------------------------------

    /// `get(offset)`: the newest entry whose node contains the offset, both ends included.
    fn cache_get(&self, offset: i64) -> Option<CacheNode> {
        self.search_cache.borrow().iter().rev().copied().find(|e| {
            e.node_start_offset <= offset
                && e.node_start_offset + self.nodes[e.node].piece.length >= offset
        })
    }

    /// `get2(lineNumber)`: the newest entry whose node holds the line strictly after its start line.
    fn cache_get2(&self, line_number: i64) -> Option<CacheNode> {
        self.search_cache.borrow().iter().rev().copied().find(|e| {
            e.node_start_line_number != 0
                && e.node_start_line_number < line_number
                && e.node_start_line_number + self.nodes[e.node].piece.line_feed_cnt >= line_number
        })
    }

    /// `set(nodePosition)`: adds an entry, dropping the oldest when the limit (1) is reached.
    fn cache_set(&self, entry: CacheNode) {
        let mut cache = self.search_cache.borrow_mut();
        if !cache.is_empty() {
            cache.remove(0);
        }
        cache.push(entry);
    }

    /// `validate(offset)`: drops entries whose node has no parent (the root, or a released node) or which start at
    /// or after the offset.
    fn cache_validate(&self, offset: i64) {
        self.search_cache
            .borrow_mut()
            .retain(|e| self.nodes[e.node].parent != SENTINEL && e.node_start_offset < offset);
    }

    /// `nodeAt(offset)`: the node containing an offset, with the offset inside that node. The search cache
    /// answers first when it holds the offset.
    fn node_at(&self, mut offset: i64) -> Option<NodePos> {
        if let Some(c) = self.cache_get(offset) {
            return Some(NodePos {
                node: c.node,
                remainder: offset - c.node_start_offset,
                node_start_offset: c.node_start_offset,
            });
        }
        let mut x = self.root;
        let mut node_start_offset = 0;
        while x != SENTINEL {
            let n = self.nodes[x];
            if n.size_left > offset {
                x = n.left;
            } else if n.size_left + n.piece.length >= offset {
                node_start_offset += n.size_left;
                self.cache_set(CacheNode {
                    node: x,
                    node_start_offset,
                    node_start_line_number: 0,
                });
                return Some(NodePos {
                    node: x,
                    remainder: offset - n.size_left,
                    node_start_offset,
                });
            } else {
                offset -= n.size_left + n.piece.length;
                node_start_offset += n.size_left + n.piece.length;
                x = n.right;
            }
        }
        None
    }

    /// `nodeAt2(lineNumber, column)`: the node holding a 1-based line and column.
    fn node_at2(&self, mut line_number: i64, mut column: i64) -> Option<NodePos> {
        let mut x = self.root;
        let mut node_start_offset = 0;
        while x != SENTINEL {
            let n = self.nodes[x];
            if n.left != SENTINEL && n.lf_left >= line_number - 1 {
                x = n.left;
            } else if n.lf_left + n.piece.line_feed_cnt > line_number - 1 {
                let prev_accumulated = self.get_accumulated_value(x, line_number - n.lf_left - 2);
                let accumulated = self.get_accumulated_value(x, line_number - n.lf_left - 1);
                node_start_offset += n.size_left;
                return Some(NodePos {
                    node: x,
                    remainder: (prev_accumulated + column - 1).min(accumulated),
                    node_start_offset,
                });
            } else if n.lf_left + n.piece.line_feed_cnt == line_number - 1 {
                let prev_accumulated = self.get_accumulated_value(x, line_number - n.lf_left - 2);
                if prev_accumulated + column - 1 <= n.piece.length {
                    return Some(NodePos {
                        node: x,
                        remainder: prev_accumulated + column - 1,
                        node_start_offset,
                    });
                } else {
                    column -= n.piece.length - prev_accumulated;
                    break;
                }
            } else {
                line_number -= n.lf_left + n.piece.line_feed_cnt;
                node_start_offset += n.size_left + n.piece.length;
                x = n.right;
            }
        }

        // search in order, to find the node contains position.column
        x = self.next(x);
        while x != SENTINEL {
            let n = self.nodes[x];
            if n.piece.line_feed_cnt > 0 {
                let accumulated = self.get_accumulated_value(x, 0);
                let node_start_offset = self.offset_of_node(x);
                return Some(NodePos {
                    node: x,
                    remainder: (column - 1).min(accumulated),
                    node_start_offset,
                });
            } else if n.piece.length >= column - 1 {
                let node_start_offset = self.offset_of_node(x);
                return Some(NodePos {
                    node: x,
                    remainder: column - 1,
                    node_start_offset,
                });
            } else {
                column -= n.piece.length;
            }
            x = self.next(x);
        }
        None
    }

    /// `nodeCharCodeAt(node, offset)`: `None` where Monaco returns -1 (node without line breaks).
    fn node_char_code_at(&self, node: usize, offset: i64) -> Option<u16> {
        if self.nodes[node].piece.line_feed_cnt < 1 {
            return None;
        }
        let piece = self.nodes[node].piece;
        let index = self.offset_in_buffer(piece.buffer_index, piece.start) + offset;
        self.buffers[piece.buffer_index]
            .buffer
            .get(index as usize)
            .copied()
    }

    /// `offsetOfNode(node)`: the document offset where the node starts.
    fn offset_of_node(&self, mut node: usize) -> i64 {
        if node == SENTINEL {
            return 0;
        }
        let mut pos = self.nodes[node].size_left;
        while node != self.root {
            let p = self.nodes[node].parent;
            if self.nodes[p].right == node {
                pos += self.nodes[p].size_left + self.nodes[p].piece.length;
            }
            node = p;
        }
        pos
    }

    // ---- CRLF repair across piece boundaries ------------------------------------------------

    fn should_check_crlf(&self) -> bool {
        !(self.eol_normalized && self.eol == "\n")
    }

    /// `startWithLF(node)`.
    fn starts_with_lf_node(&self, node: usize) -> bool {
        if node == SENTINEL || self.nodes[node].piece.line_feed_cnt == 0 {
            return false;
        }
        let piece = self.nodes[node].piece;
        let line_starts = &self.buffers[piece.buffer_index].line_starts;
        let line = piece.start.line;
        let start_offset = line_starts[line as usize] + piece.start.column;
        if line == line_starts.len() as i64 - 1 {
            return false;
        }
        let next_line_offset = line_starts[line as usize + 1];
        if next_line_offset > start_offset + 1 {
            return false;
        }
        self.buffers[piece.buffer_index].buffer[start_offset as usize] == LF
    }

    /// `endWithCR(node)`.
    fn ends_with_cr_node(&self, node: usize) -> bool {
        if node == SENTINEL || self.nodes[node].piece.line_feed_cnt == 0 {
            return false;
        }
        self.node_char_code_at(node, self.nodes[node].piece.length - 1) == Some(CR)
    }

    fn validate_crlf_with_prev_node(&mut self, next_node: usize) {
        if self.should_check_crlf() && self.starts_with_lf_node(next_node) {
            let node = self.prev(next_node);
            if self.ends_with_cr_node(node) {
                self.fix_crlf(node, next_node);
            }
        }
    }

    fn validate_crlf_with_next_node(&mut self, node: usize) {
        if self.should_check_crlf() && self.ends_with_cr_node(node) {
            let next_node = self.next(node);
            if self.starts_with_lf_node(next_node) {
                self.fix_crlf(node, next_node);
            }
        }
    }

    fn fix_crlf(&mut self, prev: usize, next: usize) {
        let mut nodes_to_del = Vec::new();
        let prev_piece = self.nodes[prev].piece;
        let line_starts = self.buffers[prev_piece.buffer_index].line_starts.clone();
        let new_end = if prev_piece.end.column == 0 {
            Cursor {
                line: prev_piece.end.line - 1,
                column: line_starts[prev_piece.end.line as usize]
                    - line_starts[prev_piece.end.line as usize - 1]
                    - 1,
            }
        } else {
            Cursor {
                line: prev_piece.end.line,
                column: prev_piece.end.column - 1,
            }
        };
        self.nodes[prev].piece = Piece {
            buffer_index: prev_piece.buffer_index,
            start: prev_piece.start,
            end: new_end,
            line_feed_cnt: prev_piece.line_feed_cnt - 1,
            length: prev_piece.length - 1,
        };
        self.update_tree_metadata(prev, -1, -1);
        if self.nodes[prev].piece.length == 0 {
            nodes_to_del.push(prev);
        }

        let next_piece = self.nodes[next].piece;
        let new_start = Cursor {
            line: next_piece.start.line + 1,
            column: 0,
        };
        let new_length = next_piece.length - 1;
        let new_line_feed_cnt =
            self.get_line_feed_cnt(next_piece.buffer_index, new_start, next_piece.end);
        self.nodes[next].piece = Piece {
            buffer_index: next_piece.buffer_index,
            start: new_start,
            end: next_piece.end,
            line_feed_cnt: new_line_feed_cnt,
            length: new_length,
        };
        self.update_tree_metadata(next, -1, -1);
        if self.nodes[next].piece.length == 0 {
            nodes_to_del.push(next);
        }

        let pieces = self.create_new_pieces(&[CR, LF]);
        self.rb_insert_right(prev, pieces[0]);
        self.delete_nodes(&nodes_to_del);
    }

    /// `adjustCarriageReturnFromNext(value, node)`. The caller appends the `\n` when this returns true.
    fn adjust_carriage_return_from_next(&mut self, value: &[u16], node: usize) -> bool {
        if self.should_check_crlf() && ends_with_cr(value) {
            let next_node = self.next(node);
            if self.starts_with_lf_node(next_node) {
                if self.nodes[next_node].piece.length == 1 {
                    self.rb_delete(next_node);
                } else {
                    let piece = self.nodes[next_node].piece;
                    let new_start = Cursor {
                        line: piece.start.line + 1,
                        column: 0,
                    };
                    let new_length = piece.length - 1;
                    let new_line_feed_cnt =
                        self.get_line_feed_cnt(piece.buffer_index, new_start, piece.end);
                    self.nodes[next_node].piece = Piece {
                        buffer_index: piece.buffer_index,
                        start: new_start,
                        end: piece.end,
                        line_feed_cnt: new_line_feed_cnt,
                        length: new_length,
                    };
                    self.update_tree_metadata(next_node, -1, -1);
                }
                return true;
            }
        }
        false
    }

    // ---- edits ------------------------------------------------------------------------------

    /// `createNewPieces(text)`: pieces for new text, appended to buffers as Monaco does.
    fn create_new_pieces(&mut self, text: &[u16]) -> Vec<Piece> {
        if text.len() as i64 > AVERAGE_BUFFER_SIZE {
            let mut new_pieces = Vec::new();
            let mut text = text;
            let avg = AVERAGE_BUFFER_SIZE as usize;
            while text.len() > avg {
                let last_char = text[avg - 1];
                let split_len = if last_char == CR || is_high_surrogate(last_char) {
                    avg - 1
                } else {
                    avg
                };
                let split_text = &text[..split_len];
                text = &text[split_len..];
                let line_starts = create_line_starts_fast(split_text);
                new_pieces.push(Piece {
                    buffer_index: self.buffers.len(),
                    start: Cursor { line: 0, column: 0 },
                    end: Cursor {
                        line: line_starts.len() as i64 - 1,
                        column: split_text.len() as i64 - line_starts[line_starts.len() - 1],
                    },
                    line_feed_cnt: line_starts.len() as i64 - 1,
                    length: split_text.len() as i64,
                });
                self.buffers.push(StringBuffer {
                    buffer: split_text.to_vec(),
                    line_starts,
                });
            }
            let line_starts = create_line_starts_fast(text);
            new_pieces.push(Piece {
                buffer_index: self.buffers.len(),
                start: Cursor { line: 0, column: 0 },
                end: Cursor {
                    line: line_starts.len() as i64 - 1,
                    column: text.len() as i64 - line_starts[line_starts.len() - 1],
                },
                line_feed_cnt: line_starts.len() as i64 - 1,
                length: text.len() as i64,
            });
            self.buffers.push(StringBuffer {
                buffer: text.to_vec(),
                line_starts,
            });
            return new_pieces;
        }

        let mut start_offset = self.buffers[0].buffer.len() as i64;
        let mut line_starts = create_line_starts_fast(text);
        let mut start = self.last_change_buffer_pos;
        let last_line_start = *self.buffers[0]
            .line_starts
            .last()
            .expect("buffer 0 always has a line start");
        if last_line_start == start_offset
            && start_offset != 0
            && starts_with_lf(text)
            && ends_with_cr(&self.buffers[0].buffer)
        {
            self.last_change_buffer_pos = Cursor {
                line: self.last_change_buffer_pos.line,
                column: self.last_change_buffer_pos.column + 1,
            };
            start = self.last_change_buffer_pos;
            for ls in line_starts.iter_mut() {
                *ls += start_offset + 1;
            }
            self.buffers[0]
                .line_starts
                .extend_from_slice(&line_starts[1..]);
            self.buffers[0].buffer.push(u16::from(b'_'));
            self.buffers[0].buffer.extend_from_slice(text);
            start_offset += 1;
        } else {
            if start_offset != 0 {
                for ls in line_starts.iter_mut() {
                    *ls += start_offset;
                }
            }
            self.buffers[0]
                .line_starts
                .extend_from_slice(&line_starts[1..]);
            self.buffers[0].buffer.extend_from_slice(text);
        }

        let end_offset = self.buffers[0].buffer.len() as i64;
        let end_index = self.buffers[0].line_starts.len() as i64 - 1;
        let end_column = end_offset - self.buffers[0].line_starts[end_index as usize];
        let end_pos = Cursor {
            line: end_index,
            column: end_column,
        };
        let new_piece = Piece {
            buffer_index: 0,
            start,
            end: end_pos,
            line_feed_cnt: self.get_line_feed_cnt(0, start, end_pos),
            length: end_offset - start_offset,
        };
        self.last_change_buffer_pos = end_pos;
        vec![new_piece]
    }

    fn insert_content_to_node_left(&mut self, value: &[u16], node: usize) {
        let mut nodes_to_del = Vec::new();
        let mut value = value.to_vec();
        if self.should_check_crlf() && ends_with_cr(&value) && self.starts_with_lf_node(node) {
            let piece = self.nodes[node].piece;
            let new_start = Cursor {
                line: piece.start.line + 1,
                column: 0,
            };
            let n_piece = Piece {
                buffer_index: piece.buffer_index,
                start: new_start,
                end: piece.end,
                line_feed_cnt: self.get_line_feed_cnt(piece.buffer_index, new_start, piece.end),
                length: piece.length - 1,
            };
            self.nodes[node].piece = n_piece;
            value.push(LF);
            self.update_tree_metadata(node, -1, -1);
            if self.nodes[node].piece.length == 0 {
                nodes_to_del.push(node);
            }
        }
        let new_pieces = self.create_new_pieces(&value);
        let mut new_node = self.rb_insert_left(node, new_pieces[new_pieces.len() - 1]);
        for k in (0..new_pieces.len() - 1).rev() {
            new_node = self.rb_insert_left(new_node, new_pieces[k]);
        }
        self.validate_crlf_with_prev_node(new_node);
        self.delete_nodes(&nodes_to_del);
    }

    fn insert_content_to_node_right(&mut self, value: &[u16], node: usize) {
        let mut value = value.to_vec();
        if self.adjust_carriage_return_from_next(&value, node) {
            value.push(LF);
        }
        let new_pieces = self.create_new_pieces(&value);
        let new_node = self.rb_insert_right(node, new_pieces[0]);
        let mut tmp = new_node;
        for piece in new_pieces.iter().skip(1) {
            tmp = self.rb_insert_right(tmp, *piece);
        }
        self.validate_crlf_with_prev_node(new_node);
    }

    /// `insert(offset, value, eolNormalized)`.
    pub fn insert(&mut self, offset: i64, value: &[u16], eol_normalized: bool) {
        self.eol_normalized = self.eol_normalized && eol_normalized;
        *self.last_visited.borrow_mut() = (0, Vec::new());
        let mut value = value.to_vec();
        if self.root != SENTINEL {
            let np = self.node_at(offset).expect("offset is within the buffer");
            let node = np.node;
            let remainder = np.remainder;
            let node_start_offset = np.node_start_offset;
            let piece = self.nodes[node].piece;
            let buffer_index = piece.buffer_index;
            let insert_pos_in_buffer = self.position_in_buffer(node, remainder);

            if piece.buffer_index == 0
                && piece.end == self.last_change_buffer_pos
                && node_start_offset + piece.length == offset
                && (value.len() as i64) < AVERAGE_BUFFER_SIZE
            {
                // changed buffer
                self.append_to_node(node, &value);
                self.compute_buffer_metadata();
                return;
            }

            if node_start_offset == offset {
                self.insert_content_to_node_left(&value, node);
                self.cache_validate(offset);
            } else if node_start_offset + self.nodes[node].piece.length > offset {
                // we are inserting into the middle of a node.
                let mut nodes_to_del = Vec::new();
                let mut new_right_piece = Piece {
                    buffer_index,
                    start: insert_pos_in_buffer,
                    end: piece.end,
                    line_feed_cnt: self.get_line_feed_cnt(
                        buffer_index,
                        insert_pos_in_buffer,
                        piece.end,
                    ),
                    length: self.offset_in_buffer(buffer_index, piece.end)
                        - self.offset_in_buffer(buffer_index, insert_pos_in_buffer),
                };
                if self.should_check_crlf() && ends_with_cr(&value) {
                    let head_of_right = self.node_char_code_at(node, remainder);
                    if head_of_right == Some(LF) {
                        let new_start = Cursor {
                            line: new_right_piece.start.line + 1,
                            column: 0,
                        };
                        new_right_piece = Piece {
                            buffer_index: new_right_piece.buffer_index,
                            start: new_start,
                            end: new_right_piece.end,
                            line_feed_cnt: self.get_line_feed_cnt(
                                new_right_piece.buffer_index,
                                new_start,
                                new_right_piece.end,
                            ),
                            length: new_right_piece.length - 1,
                        };
                        value.push(LF);
                    }
                }

                // reuse node for content before insertion point.
                if self.should_check_crlf() && starts_with_lf(&value) {
                    let tail_of_left = self.node_char_code_at(node, remainder - 1);
                    if tail_of_left == Some(CR) {
                        let previous_pos = self.position_in_buffer(node, remainder - 1);
                        self.delete_node_tail(node, previous_pos);
                        value.insert(0, CR);
                        if self.nodes[node].piece.length == 0 {
                            nodes_to_del.push(node);
                        }
                    } else {
                        self.delete_node_tail(node, insert_pos_in_buffer);
                    }
                } else {
                    self.delete_node_tail(node, insert_pos_in_buffer);
                }

                let new_pieces = self.create_new_pieces(&value);
                if new_right_piece.length > 0 {
                    self.rb_insert_right(node, new_right_piece);
                }
                let mut tmp_node = node;
                for piece in new_pieces {
                    tmp_node = self.rb_insert_right(tmp_node, piece);
                }
                self.delete_nodes(&nodes_to_del);
            } else {
                self.insert_content_to_node_right(&value, node);
            }
        } else {
            // insert new node
            let pieces = self.create_new_pieces(&value);
            let mut node = self.rb_insert_left(SENTINEL, pieces[0]);
            for piece in pieces.iter().skip(1) {
                node = self.rb_insert_right(node, *piece);
            }
        }
        self.compute_buffer_metadata();
    }

    /// `delete(offset, cnt)`.
    pub fn delete(&mut self, offset: i64, cnt: i64) {
        *self.last_visited.borrow_mut() = (0, Vec::new());
        if cnt <= 0 || self.root == SENTINEL {
            return;
        }
        let start_position = self.node_at(offset).expect("offset is within the buffer");
        let end_position = self
            .node_at(offset + cnt)
            .expect("end is within the buffer");
        let start_node = start_position.node;
        let end_node = end_position.node;

        if start_node == end_node {
            let start_split = self.position_in_buffer(start_node, start_position.remainder);
            let end_split = self.position_in_buffer(start_node, end_position.remainder);
            if start_position.node_start_offset == offset {
                if cnt == self.nodes[start_node].piece.length {
                    // delete node
                    let next = self.next(start_node);
                    self.rb_delete(start_node);
                    self.validate_crlf_with_prev_node(next);
                    self.compute_buffer_metadata();
                    return;
                }
                self.delete_node_head(start_node, end_split);
                self.cache_validate(offset);
                self.validate_crlf_with_prev_node(start_node);
                self.compute_buffer_metadata();
                return;
            }
            if start_position.node_start_offset + self.nodes[start_node].piece.length
                == offset + cnt
            {
                self.delete_node_tail(start_node, start_split);
                self.validate_crlf_with_next_node(start_node);
                self.compute_buffer_metadata();
                return;
            }
            // delete content in the middle, this node will be splitted to nodes
            self.shrink_node(start_node, start_split, end_split);
            self.compute_buffer_metadata();
            return;
        }

        let mut nodes_to_del = Vec::new();
        let start_split = self.position_in_buffer(start_node, start_position.remainder);
        self.delete_node_tail(start_node, start_split);
        self.cache_validate(offset);
        if self.nodes[start_node].piece.length == 0 {
            nodes_to_del.push(start_node);
        }

        // update last touched node
        let end_split = self.position_in_buffer(end_node, end_position.remainder);
        self.delete_node_head(end_node, end_split);
        if self.nodes[end_node].piece.length == 0 {
            nodes_to_del.push(end_node);
        }

        // delete nodes in between
        let mut node = self.next(start_node);
        while node != SENTINEL && node != end_node {
            nodes_to_del.push(node);
            node = self.next(node);
        }

        let prev = if self.nodes[start_node].piece.length == 0 {
            self.prev(start_node)
        } else {
            start_node
        };
        self.delete_nodes(&nodes_to_del);
        self.validate_crlf_with_next_node(prev);
        self.compute_buffer_metadata();
    }

    fn compute_buffer_metadata(&mut self) {
        let mut x = self.root;
        let mut lf_cnt: i64 = 1;
        let mut len: i64 = 0;
        while x != SENTINEL {
            lf_cnt += self.nodes[x].lf_left + self.nodes[x].piece.line_feed_cnt;
            len += self.nodes[x].size_left + self.nodes[x].piece.length;
            x = self.nodes[x].right;
        }
        self.line_cnt = lf_cnt;
        self.length = len;
        self.cache_validate(self.length);
    }

    // ---- reads ------------------------------------------------------------------------------

    /// `getOffsetAt(lineNumber, column)` with 1-based inputs.
    pub fn get_offset_at(&self, line_number: i64, column: i64) -> i64 {
        let mut line_number = line_number;
        let mut column = column;
        let mut left_len = 0;
        let mut x = self.root;
        while x != SENTINEL {
            let n = self.nodes[x];
            if n.left != SENTINEL && n.lf_left + 1 >= line_number {
                x = n.left;
            } else if n.lf_left + n.piece.line_feed_cnt + 1 >= line_number {
                left_len += n.size_left;
                let accumulated = self.get_accumulated_value(x, line_number - n.lf_left - 2);
                return left_len + accumulated + column - 1;
            } else {
                line_number -= n.lf_left + n.piece.line_feed_cnt;
                left_len += n.size_left + n.piece.length;
                x = n.right;
            }
        }
        let _ = &mut column;
        left_len
    }

    /// `getPositionAt(offset)`: 1-based line and column.
    pub fn get_position_at(&self, offset: i64) -> (i64, i64) {
        let original_offset = offset.max(0);
        let mut offset = original_offset;
        let mut x = self.root;
        let mut lf_cnt: i64 = 0;
        while x != SENTINEL {
            let n = self.nodes[x];
            if n.size_left != 0 && n.size_left >= offset {
                x = n.left;
            } else if n.size_left + n.piece.length >= offset {
                let (index, remainder) = self.get_index_of(x, offset - n.size_left);
                lf_cnt += n.lf_left + index;
                if index == 0 {
                    let line_start_offset = self.get_offset_at(lf_cnt + 1, 1);
                    let column = original_offset - line_start_offset;
                    return (lf_cnt + 1, column + 1);
                }
                return (lf_cnt + 1, remainder + 1);
            } else {
                offset -= n.size_left + n.piece.length;
                lf_cnt += n.lf_left + n.piece.line_feed_cnt;
                if n.right == SENTINEL {
                    // last node
                    let line_start_offset = self.get_offset_at(lf_cnt + 1, 1);
                    let column = original_offset - offset - line_start_offset;
                    return (lf_cnt + 1, column + 1);
                } else {
                    x = n.right;
                }
            }
        }
        (1, 1)
    }

    /// `getValueInRange(range, eol)` for a range already validated by the caller, with 1-based positions.
    /// `eol` replaces every break when it differs from the buffer's, as Monaco does.
    pub fn get_value_in_range(&self, sl: i64, sc: i64, el: i64, ec: i64, eol: &str) -> Vec<u16> {
        if sl == el && sc == ec {
            return Vec::new();
        }
        let start = self.node_at2(sl, sc).expect("start is within the buffer");
        let end = self.node_at2(el, ec).expect("end is within the buffer");
        let value = self.get_value_in_range2(start, end);
        if eol != self.eol || !self.eol_normalized {
            return normalize_breaks(&value, eol);
        }
        value
    }

    fn get_value_in_range2(&self, start: NodePos, end: NodePos) -> Vec<u16> {
        if start.node == end.node {
            let piece = self.nodes[start.node].piece;
            let buffer = &self.buffers[piece.buffer_index].buffer;
            let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
            return buffer[(start_offset + start.remainder) as usize
                ..(start_offset + end.remainder) as usize]
                .to_vec();
        }
        let mut x = start.node;
        let mut ret = Vec::new();
        {
            let piece = self.nodes[x].piece;
            let buffer = &self.buffers[piece.buffer_index].buffer;
            let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
            ret.extend_from_slice(
                &buffer[(start_offset + start.remainder) as usize
                    ..(start_offset + piece.length) as usize],
            );
        }
        x = self.next(x);
        while x != SENTINEL {
            let piece = self.nodes[x].piece;
            let buffer = &self.buffers[piece.buffer_index].buffer;
            let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
            if x == end.node {
                ret.extend_from_slice(
                    &buffer[start_offset as usize..(start_offset + end.remainder) as usize],
                );
                break;
            } else {
                ret.extend_from_slice(
                    &buffer[start_offset as usize..(start_offset + piece.length) as usize],
                );
            }
            x = self.next(x);
        }
        ret
    }

    /// `getLineRawContent(lineNumber, endOffset)`.
    fn get_line_raw_content(&self, line_number: i64, end_offset: i64, ret: &mut Vec<u16>) {
        let mut line_number = line_number;
        let mut x = self.root;
        ret.clear();
        if let Some(cache) = self.cache_get2(line_number) {
            x = cache.node;
            let piece = self.nodes[x].piece;
            let prev_accumulated =
                self.get_accumulated_value(x, line_number - cache.node_start_line_number - 1);
            let buffer = &self.buffers[piece.buffer_index].buffer;
            let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
            if cache.node_start_line_number + piece.line_feed_cnt == line_number {
                ret.extend_from_slice(
                    &buffer[(start_offset + prev_accumulated) as usize
                        ..(start_offset + piece.length) as usize],
                );
            } else {
                let accumulated =
                    self.get_accumulated_value(x, line_number - cache.node_start_line_number);
                ret.extend_from_slice(
                    &buffer[(start_offset + prev_accumulated) as usize
                        ..(start_offset + accumulated - end_offset) as usize],
                );
                return;
            }
        } else {
            let mut node_start_offset = 0;
            let original_line_number = line_number;
            while x != SENTINEL {
                let n = self.nodes[x];
                if n.left != SENTINEL && n.lf_left >= line_number - 1 {
                    x = n.left;
                } else if n.lf_left + n.piece.line_feed_cnt > line_number - 1 {
                    let prev_accumulated =
                        self.get_accumulated_value(x, line_number - n.lf_left - 2);
                    let accumulated = self.get_accumulated_value(x, line_number - n.lf_left - 1);
                    let piece = n.piece;
                    let buffer = &self.buffers[piece.buffer_index].buffer;
                    let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
                    node_start_offset += n.size_left;
                    self.cache_set(CacheNode {
                        node: x,
                        node_start_offset,
                        node_start_line_number: original_line_number
                            - (line_number - 1 - n.lf_left),
                    });
                    ret.extend_from_slice(
                        &buffer[(start_offset + prev_accumulated) as usize
                            ..(start_offset + accumulated - end_offset) as usize],
                    );
                    return;
                } else if n.lf_left + n.piece.line_feed_cnt == line_number - 1 {
                    let prev_accumulated =
                        self.get_accumulated_value(x, line_number - n.lf_left - 2);
                    let piece = n.piece;
                    let buffer = &self.buffers[piece.buffer_index].buffer;
                    let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
                    ret.extend_from_slice(
                        &buffer[(start_offset + prev_accumulated) as usize
                            ..(start_offset + piece.length) as usize],
                    );
                    break;
                } else {
                    line_number -= n.lf_left + n.piece.line_feed_cnt;
                    node_start_offset += n.size_left + n.piece.length;
                    x = n.right;
                }
            }
        }

        // search in order, to find the node contains end column
        x = self.next(x);
        while x != SENTINEL {
            let piece = self.nodes[x].piece;
            let buffer = &self.buffers[piece.buffer_index].buffer;
            if piece.line_feed_cnt > 0 {
                let accumulated = self.get_accumulated_value(x, 0);
                let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
                ret.extend_from_slice(
                    &buffer
                        [start_offset as usize..(start_offset + accumulated - end_offset) as usize],
                );
                return;
            } else {
                let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
                ret.extend_from_slice(
                    &buffer[start_offset as usize..(start_offset + piece.length) as usize],
                );
            }
            x = self.next(x);
        }
    }

    /// `getLineContent(lineNumber)`, answered from `_lastVisitedLine` when it holds the line.
    pub fn get_line_content(&self, line_number: i64) -> Vec<u16> {
        if self.last_visited.borrow().0 == line_number {
            return self.last_visited.borrow().1.clone();
        }
        self.last_visited.borrow_mut().0 = line_number;
        let mut value = Vec::new();
        self.get_line_content_into(line_number, &mut value);
        self.last_visited.borrow_mut().1 = value.clone();
        value
    }

    /// The content of a line, as `get_line_content` answers it, written into a buffer the caller reuses for the
    /// next line. A scan of a whole file then allocates once, for its longest line, instead of once per line. The
    /// `_lastVisitedLine` cache is left as it is.
    pub fn get_line_content_into(&self, line_number: i64, out: &mut Vec<u16>) {
        if line_number == self.line_cnt {
            self.get_line_raw_content(line_number, 0, out);
        } else if self.eol_normalized {
            self.get_line_raw_content(line_number, self.eol_length(), out);
        } else {
            self.get_line_raw_content(line_number, 0, out);
            strip_trailing_break(out);
        }
    }

    /// `getLineCharCode(lineNumber, index)` with a 0-based index. Out-of-range reads give 0.
    pub fn get_line_char_code(&self, line_number: i64, index: i64) -> u16 {
        match self.node_at2(line_number, index + 1) {
            Some(np) => self.get_char_code(np),
            None => 0,
        }
    }

    fn get_char_code(&self, np: NodePos) -> u16 {
        let piece = self.nodes[np.node].piece;
        if np.remainder == piece.length {
            let matching = self.next(np.node);
            if matching == SENTINEL {
                return 0;
            }
            let mp = self.nodes[matching].piece;
            let start_offset = self.offset_in_buffer(mp.buffer_index, mp.start);
            return self.buffers[mp.buffer_index]
                .buffer
                .get(start_offset as usize)
                .copied()
                .unwrap_or(0);
        }
        let start_offset = self.offset_in_buffer(piece.buffer_index, piece.start);
        let target = start_offset + np.remainder;
        self.buffers[piece.buffer_index]
            .buffer
            .get(target as usize)
            .copied()
            .unwrap_or(0)
    }

    /// `getLineLength(lineNumber)`, in UTF-16 code units, without the line break.
    pub fn get_line_length(&self, line_number: i64) -> i64 {
        if line_number == self.line_cnt {
            let start_offset = self.get_offset_at(line_number, 1);
            return self.length - start_offset;
        }
        self.get_offset_at(line_number + 1, 1)
            - self.get_offset_at(line_number, 1)
            - self.eol_length()
    }

    /// Monaco's `getLinesContent()`: every line's text.
    pub fn get_lines_content(&self) -> Vec<Vec<u16>> {
        (1..=self.line_cnt)
            .map(|l| self.get_line_content(l))
            .collect()
    }
}

/// `text.replace(/(\r\n|\r|\n)$/, '')`.
fn strip_trailing_break(text: &mut Vec<u16>) {
    if text.len() >= 2 && text[text.len() - 2] == CR && text[text.len() - 1] == LF {
        text.truncate(text.len() - 2);
    } else if matches!(text.last(), Some(&CR) | Some(&LF)) {
        text.pop();
    }
}

/// Compares two cursors in document order, for tests and assertions.
pub fn cmp_cursor(a: Cursor, b: Cursor) -> Ordering {
    (a.line, a.column).cmp(&(b.line, b.column))
}

// Monaco's `findMatchesLineByLine`, `findMatchesInNode` and `_findMatchesInLine` on the piece tree (pieceTreeBase.js).
impl PieceTree {
    /// Searches a range of 1-based line and column positions, as the piece tree does. Inside one node the
    /// search runs on the raw buffer, so a pattern can match across a line break; across nodes it is per line.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn find_matches_line_by_line(
        &self,
        sl: i64,
        sc: i64,
        el: i64,
        ec: i64,
        data: &crate::text_search::SearchData,
        capture: bool,
        limit: usize,
    ) -> Vec<crate::text_search::FindMatch> {
        use crate::text_search::{find_in_line, Searcher};
        let mut result = Vec::new();
        let mut searcher = Searcher::new(data);
        let Some(start_pos) = self.node_at2(sl, sc) else {
            return result;
        };
        let Some(end_pos) = self.node_at2(el, ec) else {
            return result;
        };
        let mut start = self.position_in_buffer(start_pos.node, start_pos.remainder);
        let end = self.position_in_buffer(end_pos.node, end_pos.remainder);
        if start_pos.node == end_pos.node {
            self.find_matches_in_node(
                start_pos.node,
                &mut searcher,
                sl,
                sc,
                start,
                end,
                data,
                capture,
                limit,
                &mut result,
            );
            return result;
        }
        let mut start_line_number = sl;
        let mut current_node = start_pos.node;
        while current_node != end_pos.node {
            let piece = self.nodes[current_node].piece;
            let line_break_cnt = self.get_line_feed_cnt(piece.buffer_index, start, piece.end);
            if line_break_cnt >= 1 {
                let line_starts = &self.buffers[piece.buffer_index].line_starts;
                let start_offset_in_buffer = self.offset_in_buffer(piece.buffer_index, piece.start);
                let next_line_start_offset = line_starts[(start.line + line_break_cnt) as usize];
                let start_column = if start_line_number == sl { sc } else { 1 };
                let node_end = self.position_in_buffer(
                    current_node,
                    next_line_start_offset - start_offset_in_buffer,
                );
                self.find_matches_in_node(
                    current_node,
                    &mut searcher,
                    start_line_number,
                    start_column,
                    start,
                    node_end,
                    data,
                    capture,
                    limit,
                    &mut result,
                );
                if result.len() >= limit {
                    return result;
                }
                start_line_number += line_break_cnt;
            }
            let start_column = if start_line_number == sl { sc - 1 } else { 0 };
            if start_line_number == el {
                let text = js_substring(
                    &self.get_line_content(start_line_number),
                    start_column,
                    ec - 1,
                );
                find_in_line(
                    data,
                    &mut searcher,
                    &text,
                    (el) as usize,
                    (start_column) as usize,
                    &mut result,
                    capture,
                    limit,
                );
                return result;
            }
            let text = js_substr_from(&self.get_line_content(start_line_number), start_column);
            find_in_line(
                data,
                &mut searcher,
                &text,
                (start_line_number) as usize,
                (start_column) as usize,
                &mut result,
                capture,
                limit,
            );
            if result.len() >= limit {
                return result;
            }
            start_line_number += 1;
            let next = self
                .node_at2(start_line_number, 1)
                .expect("line within the document");
            current_node = next.node;
            start = self.position_in_buffer(next.node, next.remainder);
        }
        if start_line_number == el {
            let start_column = if start_line_number == sl { sc - 1 } else { 0 };
            let text = js_substring(
                &self.get_line_content(start_line_number),
                start_column,
                ec - 1,
            );
            find_in_line(
                data,
                &mut searcher,
                &text,
                (el) as usize,
                (start_column) as usize,
                &mut result,
                capture,
                limit,
            );
            return result;
        }
        let start_column = if start_line_number == sl { sc } else { 1 };
        self.find_matches_in_node(
            end_pos.node,
            &mut searcher,
            start_line_number,
            start_column,
            start,
            end,
            data,
            capture,
            limit,
            &mut result,
        );
        result
    }

    /// `findMatchesInNode`: the matches of a search over one piece, with the buffer text from its start.
    #[allow(clippy::too_many_arguments)]
    fn find_matches_in_node(
        &self,
        node: usize,
        searcher: &mut crate::text_search::Searcher<'_>,
        start_line_number: i64,
        start_column: i64,
        start_cursor: Cursor,
        end_cursor: Cursor,
        data: &crate::text_search::SearchData,
        capture: bool,
        limit: usize,
        result: &mut Vec<crate::text_search::FindMatch>,
    ) {
        use crate::position::{Position, Range};
        use crate::text_search::create_find_match;
        let piece = self.nodes[node].piece;
        let buffer_index = piece.buffer_index;
        let start_offset_in_buffer = self.offset_in_buffer(buffer_index, piece.start);
        let start = self.offset_in_buffer(buffer_index, start_cursor);
        let end = self.offset_in_buffer(buffer_index, end_cursor);
        // With word separators the search is limited to [start, end); otherwise it runs on the whole buffer.
        let has_separators = data.word_separators.is_some();
        let (search_text, base): (Vec<u16>, i64) = if has_separators {
            (
                self.buffers[buffer_index].buffer[start as usize..end as usize].to_vec(),
                start,
            )
        } else {
            (self.buffers[buffer_index].buffer.clone(), 0)
        };
        searcher.reset(if has_separators { 0 } else { start as usize });
        while let Some(m) = searcher.next(&search_text) {
            let index = m.start as i64 + base;
            if index >= end {
                return;
            }
            let ret = self.position_in_buffer(node, index - start_offset_in_buffer);
            let line_feed_cnt = self.get_line_feed_cnt(buffer_index, start_cursor, ret);
            let ret_start_column = if ret.line == start_cursor.line {
                ret.column - start_cursor.column + start_column
            } else {
                ret.column + 1
            };
            let len = (m.end - m.start) as i64;
            let ret_end_column = ret_start_column + len;
            let line = start_line_number + line_feed_cnt;
            let range = Range::new(
                Position::new(line as usize, ret_start_column as usize),
                Position::new(line as usize, ret_end_column as usize),
            );
            result.push(create_find_match(range, &m, &search_text, capture));
            if index + len >= end {
                return;
            }
            if result.len() >= limit {
                return;
            }
        }
    }
}

/// JavaScript's `substring(from, to)`: clamped to the text, with the arguments swapped if out of order.
fn js_substring(s: &[u16], from: i64, to: i64) -> Vec<u16> {
    let len = s.len() as i64;
    let (a, b) = (from.clamp(0, len), to.clamp(0, len));
    let (a, b) = if a > b { (b, a) } else { (a, b) };
    s[a as usize..b as usize].to_vec()
}

/// JavaScript's `substr(from)`: from the index to the end.
fn js_substr_from(s: &[u16], from: i64) -> Vec<u16> {
    s[from.clamp(0, s.len() as i64) as usize..].to_vec()
}

/// Monaco's `PieceTreeSnapshot` and `TextModelSnapshot`: the pieces in tree order at creation, read back as chunks
/// of at least 64 KiB (or the rest of the text). The BOM is read first when it is preserved.
pub struct Snapshot {
    pieces: Vec<Piece>,
    bom: Vec<u16>,
    index: usize,
    eos: bool,
}

impl PieceTree {
    /// `createSnapshot(BOM)`.
    pub(crate) fn create_snapshot(&self, bom: &[u16]) -> Snapshot {
        let mut pieces = Vec::new();
        if self.root != SENTINEL {
            self.iterate(self.root, &mut |tree, node| {
                if node != SENTINEL {
                    pieces.push(tree.nodes[node].piece);
                }
                true
            });
        }
        Snapshot {
            pieces,
            bom: bom.to_vec(),
            index: 0,
            eos: false,
        }
    }

    /// `getNearestChunk(offset)`: the text of the piece at the offset, or of the next piece when the offset is at
    /// the end of one.
    pub(crate) fn nearest_chunk(&self, offset: i64) -> Option<Vec<u16>> {
        let pos = self.node_at(offset)?;
        let piece = self.nodes[pos.node].piece;
        if pos.remainder == piece.length {
            let next = self.next(pos.node);
            if next == SENTINEL {
                return Some(Vec::new());
            }
            return Some(self.piece_content(self.nodes[next].piece));
        }
        let buffer_start = self.offset_in_buffer(piece.buffer_index, piece.start);
        let target = buffer_start + pos.remainder;
        let end = buffer_start + piece.length;
        Some(self.buffers[piece.buffer_index].buffer[target as usize..end as usize].to_vec())
    }
}

impl Snapshot {
    /// `PieceTreeSnapshot.read`.
    fn read_piece(&mut self, tree: &PieceTree) -> Option<Vec<u16>> {
        if self.pieces.is_empty() {
            if self.index == 0 {
                self.index += 1;
                return Some(self.bom.clone());
            }
            return None;
        }
        if self.index > self.pieces.len() - 1 {
            return None;
        }
        let mut out = Vec::new();
        if self.index == 0 {
            out.extend_from_slice(&self.bom);
        }
        out.extend(tree.piece_content(self.pieces[self.index]));
        self.index += 1;
        Some(out)
    }

    /// `TextModelSnapshot.read`: the next chunk, or `None` at the end.
    pub fn read(&mut self, tree: &PieceTree) -> Option<Vec<u16>> {
        if self.eos {
            return None;
        }
        let mut out = Vec::new();
        let mut count = 0usize;
        let mut len = 0usize;
        loop {
            match self.read_piece(tree) {
                None => {
                    self.eos = true;
                    return if count == 0 { None } else { Some(out) };
                }
                Some(tmp) => {
                    if !tmp.is_empty() {
                        len += tmp.len();
                        count += 1;
                        out.extend(tmp);
                    }
                    if len >= 64 * 1024 {
                        return Some(out);
                    }
                }
            }
        }
    }
}
