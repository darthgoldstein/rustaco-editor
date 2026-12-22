//! Positions, ranges and selections.
//!
//! Lines and columns are 1-based; columns count UTF-16 code units (Monaco's
//! convention). `Position` derives `Ord` with line first, so ordering is
//! document order.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// A normalized range: `start <= end` always holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    pub fn new(a: Position, b: Position) -> Self {
        if a <= b {
            Self { start: a, end: b }
        } else {
            Self { start: b, end: a }
        }
    }

    /// A range exactly as the caller gave it, with `start` possibly after `end`. Monaco validates
    /// each endpoint by its role first and orders the pair afterwards, so validation must see the
    /// raw roles. Use `new` for ranges that are already ordered.
    pub fn raw(start: Position, end: Position) -> Self {
        Self { start, end }
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// A selection with a fixed `anchor` and a moving `active` end, as in Monaco.
/// An empty selection is a caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: Position,
    pub active: Position,
}

impl Selection {
    pub const fn caret(at: Position) -> Self {
        Self {
            anchor: at,
            active: at,
        }
    }

    pub fn range(&self) -> Range {
        Range::new(self.anchor, self.active)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.active
    }

    /// Monaco's `Selection.createWithDirection`: `ltr` puts the cursor at the end.
    pub fn directed(start: Position, end: Position, ltr: bool) -> Self {
        if ltr {
            Self {
                anchor: start,
                active: end,
            }
        } else {
            Self {
                anchor: end,
                active: start,
            }
        }
    }

    /// Whether the cursor is at the end, or the selection is empty (`getDirection() === LTR`).
    pub fn is_ltr(&self) -> bool {
        self.anchor <= self.active
    }

    /// Monaco's `setEndPosition`: the end moves and the direction stays.
    pub fn with_end(&self, end: Position) -> Self {
        Self::directed(self.range().start, end, self.is_ltr())
    }
}

/// Maps a position from before a single replacement to after it.
///
/// `replaced` is the replaced range in pre-edit coordinates and `inserted_end`
/// is where the inserted text ends in post-edit coordinates. A caret sitting
/// exactly at an insertion point moves past the inserted text, while the start
/// of a non-empty replaced range stays put.
pub fn map_position(p: Position, replaced: Range, inserted_end: Position) -> Position {
    if p < replaced.start {
        return p;
    }
    if p == replaced.start && !replaced.is_empty() {
        return p;
    }
    if p <= replaced.end {
        return inserted_end;
    }
    // Strictly after the replaced range: shift by the change in line count
    // and, on the same line as the old end, by the change in column.
    if p.line == replaced.end.line {
        Position::new(
            inserted_end.line,
            inserted_end.column + (p.column - replaced.end.column),
        )
    } else {
        Position::new((p.line - replaced.end.line) + inserted_end.line, p.column)
    }
}
