//! One open references peek (`referencesController.js`,
//! `referencesWidget.js`, `referencesTree.js`) and the go-to keys
//! (`goToCommands.js` keybindings). The host keeps the providers, the
//! zone widget and the preview editor.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::goto::{
    self, basename, dirname_path, file_aria_message, reference_aria_message, Range4,
};

const HEAD_HEIGHT: f64 = 22.0;

/// A reference as the peek shows it.
#[derive(Clone, Debug, Default)]
pub struct Reference {
    pub uri: String,
    pub path: String,
    pub authority: String,
    pub fs_path: String,
    pub range: Range4,
    pub group: usize,
}

/// A row of the reference tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    File(usize),
    Reference { group: usize, reference: usize },
}

/// What the host does after a click or a key in the tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Act {
    #[default]
    Nothing,
    /// Preview a reference.
    Show(usize),
    /// Go to a reference and keep the peek open there.
    Keep(usize),
    /// Close the peek and go to a reference.
    Jump(usize),
    /// Close the peek and open a reference to the side.
    Side(usize),
    Next,
    Previous,
    Close,
}

/// How a reference is to be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Open,
    Side,
    Show,
}

pub struct Peek {
    pub references: Vec<Reference>,
    pub groups: Vec<Vec<usize>>,
    pub title: String,
    pub anchor: (i64, i64),
    pub peek_mode: bool,
    pub selected: usize,
    pub focused_row: usize,
    expanded: BTreeSet<usize>,
    pub tree_focused: bool,
}

/// The sizes the peek's frame is drawn from, in pixels.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub line_height: f64,
    pub editor_width: f64,
    /// The caret's bottom at the anchor, relative to the editor.
    pub anchor_bottom: Option<f64>,
    pub ratio: f64,
    pub default_lines: f64,
    /// The zone's height, container top, decorating height and
    /// container height, and its top when it is in view.
    pub zone: Option<(f64, f64, f64, f64)>,
    pub zone_top: Option<f64>,
    pub font_family: Option<String>,
    pub font_size: f64,
}

/// A reference's preview line, split around the match.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub value: String,
    pub before: String,
    pub highlight: String,
    pub after: String,
}

impl Peek {
    /// `ReferencesController.toggleWidget`: the reference nearest the
    /// anchor is selected and its file is open.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        references: Vec<Reference>,
        groups: Vec<Vec<usize>>,
        first: Option<usize>,
        title: String,
        anchor: (i64, i64),
        peek_mode: bool,
        current_uri: &str,
        tree_focused: bool,
    ) -> Peek {
        let places: Vec<(String, Range4)> =
            references.iter().map(|r| (r.uri.clone(), r.range)).collect();
        let nearest = goto::nearest_reference(&places, current_uri, anchor.0, anchor.1);
        let selected = nearest.or(first).unwrap_or(0);
        let expanded = references.get(selected).map(|r| r.group).into_iter().collect();
        Peek {
            references,
            groups,
            title,
            anchor,
            peek_mode,
            selected,
            focused_row: 0,
            expanded,
            tree_focused,
        }
    }

    /// The tree's rows. A single file has no file row.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (group, children) in self.groups.iter().enumerate() {
            if self.groups.len() > 1 {
                rows.push(Row::File(group));
                if !self.expanded.contains(&group) {
                    continue;
                }
            }
            rows.extend(children.iter().map(|&reference| Row::Reference { group, reference }));
        }
        rows
    }

    /// Selects the reference that is previewed; the tree's focus goes
    /// to its row when it has one.
    pub fn show(&mut self, index: usize) {
        self.selected = index;
        let row = self
            .rows()
            .iter()
            .position(|row| matches!(row, Row::Reference { reference, .. } if *reference == index));
        if let Some(row) = row {
            self.focused_row = row;
        }
    }

    pub fn toggle(&mut self, group: usize) {
        if !self.expanded.remove(&group) {
            self.expanded.insert(group);
        }
    }

    /// Opening a reference (`onDidSelectReference`).
    pub fn open(&self, index: usize, how: Open) -> Act {
        match how {
            _ if index >= self.references.len() => Act::Nothing,
            Open::Show => Act::Show(index),
            Open::Open if self.peek_mode => Act::Keep(index),
            Open::Open => Act::Jump(index),
            Open::Side => Act::Side(index),
        }
    }

    /// The commands on the focused row: on a reference, opening shows
    /// it; on a file, opening folds it.
    pub fn open_focused(&mut self, how: Open) -> Act {
        match self.rows().get(self.focused_row) {
            Some(&Row::File(group)) => {
                if how == Open::Open {
                    self.toggle(group);
                }
                Act::Nothing
            }
            Some(&Row::Reference { reference, .. }) => {
                self.open(reference, if how == Open::Open { Open::Show } else { how })
            }
            None => Act::Nothing,
        }
    }

    /// A mouse down on a row; `detail` counts the clicks.
    pub fn click(&mut self, row: usize, detail: u32, modifier: bool) -> Act {
        let Some(&clicked) = self.rows().get(row) else { return Act::Nothing };
        self.focused_row = row;
        self.tree_focused = true;
        match clicked {
            Row::File(group) => {
                self.toggle(group);
                Act::Nothing
            }
            Row::Reference { reference, .. } if detail >= 2 => {
                self.open(reference, if modifier { Open::Side } else { Open::Open })
            }
            Row::Reference { reference, .. } => Act::Show(reference),
        }
    }

    /// A key in the tree; `None` when the tree does not take it.
    pub fn key(&mut self, key: &str, modifier: bool, shift: bool, stable: bool) -> Option<Act> {
        let rows = self.rows();
        let last = rows.len().saturating_sub(1) as i64;
        let row = rows.get(self.focused_row).copied();
        let moved = |delta: i64| (self.focused_row as i64 + delta).clamp(0, last) as usize;
        match key {
            "ArrowDown" => self.focused_row = moved(1),
            "ArrowUp" => self.focused_row = moved(-1),
            "PageDown" => self.focused_row = moved(10),
            "PageUp" => self.focused_row = moved(-10),
            "Home" => self.focused_row = 0,
            "End" => self.focused_row = last as usize,
            "ArrowRight" => {
                if let Some(Row::File(group)) = row {
                    self.expanded.insert(group);
                }
            }
            "ArrowLeft" => match row {
                Some(Row::File(group)) => {
                    self.expanded.remove(&group);
                }
                Some(Row::Reference { group, .. }) => {
                    if let Some(file) = rows.iter().position(|r| *r == Row::File(group)) {
                        self.focused_row = file;
                    }
                }
                None => {}
            },
            "Enter" => {
                return Some(match row {
                    Some(Row::Reference { reference, .. }) if modifier => {
                        self.open(reference, Open::Side)
                    }
                    Some(Row::File(group)) if !modifier => {
                        self.toggle(group);
                        Act::Nothing
                    }
                    Some(Row::Reference { reference, .. }) => Act::Show(reference),
                    _ => Act::Nothing,
                });
            }
            "F4" => return Some(if shift { Act::Previous } else { Act::Next }),
            "Escape" => return Some(if stable { Act::Nothing } else { Act::Close }),
            _ => return None,
        }
        Some(Act::Nothing)
    }

    /// The reference after or before the selected one.
    pub fn next(&self, forward: bool) -> Option<usize> {
        if self.references.is_empty() {
            return None;
        }
        goto::next_or_previous_reference(&self.groups, self.selected, forward)
    }

    /// The anchor moves to a reference, whose file opens.
    pub fn move_to(&mut self, index: usize) {
        if let Some(reference) = self.references.get(index) {
            self.anchor = (reference.range[0], reference.range[1]);
            self.expanded.insert(reference.group);
        }
    }

    pub fn toggle_focus(&mut self) -> bool {
        self.tree_focused = !self.tree_focused;
        self.tree_focused
    }

    fn row_view(&self, row: Row, focused: bool, preview: &dyn Fn(usize) -> Option<Preview>) -> Value {
        match row {
            Row::File(group) => {
                let children = &self.groups[group];
                let first = &self.references[children[0]];
                let name = basename(&first.path, &first.authority);
                json!({
                    "kind": "file",
                    "ariaLabel": file_aria_message(children.len(), &name, &first.fs_path),
                    "level": 1,
                    "expanded": self.expanded.contains(&group),
                    "selected": false,
                    "focused": focused,
                    "name": name,
                    "description": dirname_path(&first.path),
                    "count": children.len(),
                    "before": "", "highlight": "", "after": "",
                })
            }
            Row::Reference { reference: index, .. } => {
                let reference = &self.references[index];
                let name = basename(&reference.path, &reference.authority);
                let preview = preview(index);
                let value = preview.as_ref().map(|p| p.value.as_str());
                let aria = reference_aria_message(value, &name, reference.range);
                let preview = preview.unwrap_or_default();
                json!({
                    "kind": "reference",
                    "ariaLabel": aria,
                    "level": if self.groups.len() == 1 { 1 } else { 2 },
                    "expanded": false,
                    "selected": index == self.selected,
                    "focused": focused,
                    "name": "", "description": "", "count": 0,
                    "before": preview.before,
                    "highlight": preview.highlight,
                    "after": preview.after,
                })
            }
        }
    }

    /// What the peek widget draws.
    pub fn view(&self, frame: &Frame, preview: &dyn Fn(usize) -> Option<Preview>) -> Value {
        let (filename, dirname) = self.references.get(self.selected).map_or_else(
            Default::default,
            |r| (basename(&r.path, &r.authority), dirname_path(&r.path)),
        );
        let (height, container_top, sash, container_height) = match frame.zone {
            Some((height, container_top, decorating, container_height)) => {
                (height, container_top, height - decorating / 2.0, container_height)
            }
            None => {
                let height = frame.default_lines * frame.line_height;
                (height, 7.0, height - 7.0, height - 14.0)
            }
        };
        let width = (frame.editor_width - 14.0).max(0.0);
        let preview_width = (width * frame.ratio + 0.5).floor();
        let rows: Vec<Value> = self
            .rows()
            .into_iter()
            .enumerate()
            .map(|(at, row)| self.row_view(row, at == self.focused_row, preview))
            .collect();
        let count = self.references.len();
        let meta = if count > 0 { format!("{} ({count})", self.title) } else { String::new() };
        let mut view = json!({
            "visible": true,
            "resultsLoaded": true,
            "empty": count == 0,
            "filename": filename,
            "dirname": dirname,
            "meta": meta,
            "top": frame.zone_top.or(frame.anchor_bottom).unwrap_or(0.0),
            "left": 0,
            "width": width,
            "height": height,
            "containerTop": container_top,
            "containerHeight": container_height,
            "sashTop": sash,
            "previewWidth": preview_width,
            "treeWidth": width - preview_width,
            "headHeight": HEAD_HEIGHT,
            "rows": rows,
            "treeFocused": self.tree_focused,
            "fontSize": frame.font_size,
            "border": "var(--vscode-peekView-border)",
            "headBackground": "var(--vscode-peekViewTitle-background)",
            "headForeground": "var(--vscode-peekViewTitle-foreground)",
            "bodyBackground": "var(--vscode-peekViewEditor-background)",
            "arrowColor": "var(--vscode-peekView-border)",
        });
        if let Some(family) = &frame.font_family {
            view["fontFamily"] = json!(family);
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peek(peek_mode: bool) -> Peek {
        let reference = |uri: &str, line, group| Reference {
            uri: uri.to_string(),
            path: uri.to_string(),
            range: [line, 1, line, 4],
            group,
            ..Reference::default()
        };
        Peek::new(
            vec![reference("/a", 1, 0), reference("/a", 5, 0), reference("/b", 2, 1)],
            vec![vec![0, 1], vec![2]],
            Some(0),
            "references".to_string(),
            (5, 1),
            peek_mode,
            "/a",
            true,
        )
    }

    #[test]
    fn the_nearest_reference_is_selected_and_its_file_is_open() {
        let mut peek = peek(true);
        assert_eq!(peek.selected, 1);
        assert_eq!(peek.rows().len(), 4);
        peek.show(1);
        assert_eq!(peek.focused_row, 2);
        assert_eq!(peek.next(true), Some(2));
    }

    #[test]
    fn keys_fold_files_and_open_references() {
        let mut peek = peek(false);
        peek.show(1);
        assert_eq!(peek.key("ArrowLeft", false, false, false), Some(Act::Nothing));
        assert_eq!(peek.focused_row, 0);
        peek.key("ArrowLeft", false, false, false);
        assert_eq!(peek.rows().len(), 2);
        peek.key("ArrowRight", false, false, false);
        peek.key("ArrowDown", false, false, false);
        assert_eq!(peek.key("Enter", true, false, false), Some(Act::Side(0)));
        assert_eq!(peek.click(1, 2, false), Act::Jump(0));
        assert_eq!(peek.key("Escape", false, false, true), Some(Act::Nothing));
        assert_eq!(peek.key("a", false, false, false), None);
    }

}
