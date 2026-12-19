//! Tracked ranges, ported from Monaco 0.58.0's interval tree (`common/model/intervalTree.js`). Monaco keeps a
//! selection as a decoration while a command runs, so that the selection after the command follows the text
//! around it. `nodeAcceptEdit` decides where each end moves when an edit touches it.
//!
//! The model keeps no decorations, so a `TrackedRange` is created before a batch of edits and given each applied
//! change in order. The `collapseOnReplaceEdit` option is not ported: Monaco's default is off, and the cursor
//! commands never turn it on.

/// Monaco's `TrackedRangeStickiness`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stickiness {
    /// Not created by the cursor commands, which track selections with the other three. Kept for the full enum.
    #[allow(dead_code)]
    AlwaysGrowsWhenTypingAtEdges,
    NeverGrowsWhenTypingAtEdges,
    GrowsOnlyWhenTypingBefore,
    GrowsOnlyWhenTypingAfter,
}

/// Monaco's `MarkerMoveSemantics`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkerMove {
    MarkerDefined,
    ForceMove,
    ForceStay,
}

/// A range of offsets that follows the edits applied to the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackedRange {
    pub start: usize,
    pub end: usize,
    stickiness: Stickiness,
}

impl TrackedRange {
    /// A range over `start..end` with the given stickiness, as `_setTrackedRange` creates it.
    pub fn new(start: usize, end: usize, stickiness: Stickiness) -> Self {
        Self {
            start,
            end,
            stickiness,
        }
    }

    /// Monaco's `acceptReplace`: an edit replaced `length` units at `offset` with `text_length` units.
    pub fn accept_replace(
        &mut self,
        offset: usize,
        length: usize,
        text_length: usize,
        force_move: bool,
    ) {
        let start_stick_to_previous = matches!(
            self.stickiness,
            Stickiness::AlwaysGrowsWhenTypingAtEdges | Stickiness::GrowsOnlyWhenTypingBefore
        );
        let end_stick_to_previous = matches!(
            self.stickiness,
            Stickiness::NeverGrowsWhenTypingAtEdges | Stickiness::GrowsOnlyWhenTypingBefore
        );
        let end = offset + length;
        let deleting = length;
        let inserting = text_length;
        let common = deleting.min(inserting);
        let node_start = self.start;
        let node_end = self.end;
        let mut start_done = false;
        let mut end_done = false;

        {
            let semantics = if force_move {
                MarkerMove::ForceMove
            } else if deleting > 0 {
                MarkerMove::ForceStay
            } else {
                MarkerMove::MarkerDefined
            };
            if !start_done
                && adjust_marker_before_column(
                    node_start,
                    start_stick_to_previous,
                    offset,
                    semantics,
                )
            {
                start_done = true;
            }
            if !end_done
                && adjust_marker_before_column(node_end, end_stick_to_previous, offset, semantics)
            {
                end_done = true;
            }
        }
        if common > 0 && !force_move {
            let semantics = if deleting > inserting {
                MarkerMove::ForceStay
            } else {
                MarkerMove::MarkerDefined
            };
            if !start_done
                && adjust_marker_before_column(
                    node_start,
                    start_stick_to_previous,
                    offset + common,
                    semantics,
                )
            {
                start_done = true;
            }
            if !end_done
                && adjust_marker_before_column(
                    node_end,
                    end_stick_to_previous,
                    offset + common,
                    semantics,
                )
            {
                end_done = true;
            }
        }
        {
            let semantics = if force_move {
                MarkerMove::ForceMove
            } else {
                MarkerMove::MarkerDefined
            };
            if !start_done
                && adjust_marker_before_column(node_start, start_stick_to_previous, end, semantics)
            {
                self.start = offset + inserting;
                start_done = true;
            }
            if !end_done
                && adjust_marker_before_column(node_end, end_stick_to_previous, end, semantics)
            {
                self.end = offset + inserting;
                end_done = true;
            }
        }

        let delta = inserting as i64 - deleting as i64;
        if !start_done {
            self.start = (node_start as i64 + delta).max(0) as usize;
        }
        if !end_done {
            self.end = (node_end as i64 + delta).max(0) as usize;
        }
        if self.start > self.end {
            self.end = self.start;
        }
    }
}

/// Monaco's `adjustMarkerBeforeColumn`: whether a marker at `marker` is settled by this edit point.
fn adjust_marker_before_column(
    marker: usize,
    stick_to_previous: bool,
    check: usize,
    semantics: MarkerMove,
) -> bool {
    if marker < check {
        return true;
    }
    if marker > check {
        return false;
    }
    match semantics {
        MarkerMove::ForceMove => false,
        MarkerMove::ForceStay => true,
        MarkerMove::MarkerDefined => stick_to_previous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_at_a_caret_follows_stickiness() {
        // An empty range at 5, inserting two units there.
        let mut before = TrackedRange::new(5, 5, Stickiness::GrowsOnlyWhenTypingBefore);
        before.accept_replace(5, 0, 2, false);
        assert_eq!((before.start, before.end), (5, 5));
        let mut after = TrackedRange::new(5, 5, Stickiness::GrowsOnlyWhenTypingAfter);
        after.accept_replace(5, 0, 2, false);
        assert_eq!((after.start, after.end), (7, 7));
    }

    #[test]
    fn range_before_an_edit_does_not_move() {
        let mut r = TrackedRange::new(0, 3, Stickiness::NeverGrowsWhenTypingAtEdges);
        r.accept_replace(10, 0, 4, false);
        assert_eq!((r.start, r.end), (0, 3));
    }

    #[test]
    fn deleting_inside_a_range_shrinks_it() {
        let mut r = TrackedRange::new(2, 10, Stickiness::NeverGrowsWhenTypingAtEdges);
        r.accept_replace(4, 2, 0, false);
        assert_eq!((r.start, r.end), (2, 8));
    }
}
