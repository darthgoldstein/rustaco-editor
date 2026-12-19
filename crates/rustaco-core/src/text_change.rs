//! A port of Monaco's `editor/common/core/textChange.js`: offset-based text changes as recorded in an
//! undo entry, and the compressor that merges consecutive entries.
//!
//! Offsets and lengths are UTF-16 code units, as in Monaco. `old_*` describes the document before the
//! change and `new_*` the document after it.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChange {
    pub old_position: usize,
    pub old_text: Vec<u16>,
    pub new_position: usize,
    pub new_text: Vec<u16>,
}

impl TextChange {
    pub fn new(
        old_position: usize,
        old_text: Vec<u16>,
        new_position: usize,
        new_text: Vec<u16>,
    ) -> Self {
        Self {
            old_position,
            old_text,
            new_position,
            new_text,
        }
    }

    pub fn old_length(&self) -> usize {
        self.old_text.len()
    }

    pub fn old_end(&self) -> usize {
        self.old_position + self.old_text.len()
    }

    pub fn new_length(&self) -> usize {
        self.new_text.len()
    }

    pub fn new_end(&self) -> usize {
        self.new_position + self.new_text.len()
    }
}

/// Monaco's `compressConsecutiveTextChanges(prevEdits, currEdits)`.
pub fn compress_consecutive_text_changes(
    prev: &[TextChange],
    curr: &[TextChange],
) -> Vec<TextChange> {
    if prev.is_empty() {
        return curr.to_vec();
    }
    TextChangeCompressor::new(prev, curr).compress()
}

struct TextChangeCompressor<'a> {
    prev_edits: &'a [TextChange],
    curr_edits: &'a [TextChange],
    result: Vec<TextChange>,
    prev_delta_offset: i64,
    curr_delta_offset: i64,
}

impl<'a> TextChangeCompressor<'a> {
    fn new(prev_edits: &'a [TextChange], curr_edits: &'a [TextChange]) -> Self {
        Self {
            prev_edits,
            curr_edits,
            result: Vec::new(),
            prev_delta_offset: 0,
            curr_delta_offset: 0,
        }
    }

    fn compress(mut self) -> Vec<TextChange> {
        let prev_len = self.prev_edits.len();
        let curr_len = self.curr_edits.len();
        let mut prev_index = 0;
        let mut curr_index = 0;
        let mut prev_edit = self.get_prev(prev_index);
        let mut curr_edit = self.get_curr(curr_index);

        while prev_index < prev_len || curr_index < curr_len {
            let Some(p) = prev_edit.clone() else {
                let c = curr_edit
                    .clone()
                    .expect("current edit exists while prev is exhausted");
                self.accept_curr(&c);
                curr_index += 1;
                curr_edit = self.get_curr(curr_index);
                continue;
            };
            let Some(c) = curr_edit.clone() else {
                self.accept_prev(&p);
                prev_index += 1;
                prev_edit = self.get_prev(prev_index);
                continue;
            };

            if c.old_end() as i64 <= p.new_position as i64 {
                self.accept_curr(&c);
                curr_index += 1;
                curr_edit = self.get_curr(curr_index);
                continue;
            }
            if p.new_end() <= c.old_position {
                self.accept_prev(&p);
                prev_index += 1;
                prev_edit = self.get_prev(prev_index);
                continue;
            }
            if c.old_position < p.new_position {
                let (e1, e2) = split_curr(&c, p.new_position - c.old_position);
                self.accept_curr(&e1);
                curr_edit = Some(e2);
                continue;
            }
            if p.new_position < c.old_position {
                let (e1, e2) = split_prev(&p, c.old_position - p.new_position);
                self.accept_prev(&e1);
                prev_edit = Some(e2);
                continue;
            }

            // At this point, currEdit.oldPosition === prevEdit.newPosition
            let (merge_prev, merge_curr);
            if c.old_end() == p.new_end() {
                merge_prev = p.clone();
                merge_curr = c.clone();
                prev_index += 1;
                prev_edit = self.get_prev(prev_index);
                curr_index += 1;
                curr_edit = self.get_curr(curr_index);
            } else if c.old_end() < p.new_end() {
                let (e1, e2) = split_prev(&p, c.old_length());
                merge_prev = e1;
                merge_curr = c.clone();
                prev_edit = Some(e2);
                curr_index += 1;
                curr_edit = self.get_curr(curr_index);
            } else {
                let (e1, e2) = split_curr(&c, p.new_length());
                merge_prev = p.clone();
                merge_curr = e1;
                prev_index += 1;
                prev_edit = self.get_prev(prev_index);
                curr_edit = Some(e2);
            }
            self.result.push(TextChange::new(
                merge_prev.old_position,
                merge_prev.old_text.clone(),
                merge_curr.new_position,
                merge_curr.new_text.clone(),
            ));
            self.prev_delta_offset +=
                merge_prev.new_length() as i64 - merge_prev.old_length() as i64;
            self.curr_delta_offset +=
                merge_curr.new_length() as i64 - merge_curr.old_length() as i64;
        }

        let merged = merge(self.result);
        remove_no_ops(merged)
    }

    fn get_curr(&self, index: usize) -> Option<TextChange> {
        self.curr_edits.get(index).cloned()
    }

    fn get_prev(&self, index: usize) -> Option<TextChange> {
        self.prev_edits.get(index).cloned()
    }

    fn accept_curr(&mut self, c: &TextChange) {
        // _rebaseCurr: the position moves back by the change made by earlier previous edits.
        self.result.push(TextChange::new(
            (c.old_position as i64 - self.prev_delta_offset) as usize,
            c.old_text.clone(),
            c.new_position,
            c.new_text.clone(),
        ));
        self.curr_delta_offset += c.new_length() as i64 - c.old_length() as i64;
    }

    fn accept_prev(&mut self, p: &TextChange) {
        // _rebasePrev: the new position moves forward by the change made by earlier current edits.
        self.result.push(TextChange::new(
            p.old_position,
            p.old_text.clone(),
            (p.new_position as i64 + self.curr_delta_offset) as usize,
            p.new_text.clone(),
        ));
        self.prev_delta_offset += p.new_length() as i64 - p.old_length() as i64;
    }
}

/// `_splitPrev(edit, offset)`: splits by the new text.
fn split_prev(edit: &TextChange, offset: usize) -> (TextChange, TextChange) {
    let pre = edit.new_text[..offset].to_vec();
    let post = edit.new_text[offset..].to_vec();
    (
        TextChange::new(
            edit.old_position,
            edit.old_text.clone(),
            edit.new_position,
            pre,
        ),
        TextChange::new(edit.old_end(), Vec::new(), edit.new_position + offset, post),
    )
}

/// `_splitCurr(edit, offset)`: splits by the old text.
fn split_curr(edit: &TextChange, offset: usize) -> (TextChange, TextChange) {
    let pre = edit.old_text[..offset].to_vec();
    let post = edit.old_text[offset..].to_vec();
    (
        TextChange::new(
            edit.old_position,
            pre,
            edit.new_position,
            edit.new_text.clone(),
        ),
        TextChange::new(edit.old_position + offset, post, edit.new_end(), Vec::new()),
    )
}

/// `_merge(edits)`: joins changes that touch in the old document.
fn merge(edits: Vec<TextChange>) -> Vec<TextChange> {
    let mut iter = edits.into_iter();
    let Some(mut prev) = iter.next() else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for curr in iter {
        if prev.old_end() == curr.old_position {
            let mut old_text = prev.old_text.clone();
            old_text.extend_from_slice(&curr.old_text);
            let mut new_text = prev.new_text.clone();
            new_text.extend_from_slice(&curr.new_text);
            prev = TextChange::new(prev.old_position, old_text, prev.new_position, new_text);
        } else {
            result.push(prev);
            prev = curr;
        }
    }
    result.push(prev);
    result
}

/// `_removeNoOps(edits)`: drops changes whose old and new text are equal.
fn remove_no_ops(edits: Vec<TextChange>) -> Vec<TextChange> {
    edits
        .into_iter()
        .filter(|e| e.old_text != e.new_text)
        .collect()
}
