//! WebAssembly bindings for `rustaco-core`.
//!
//! Values cross the boundary with Monaco's field names: positions are
//! `{ lineNumber, column }`, ranges are `{ startLineNumber, startColumn,
//! endLineNumber, endColumn }`, and selections are Monaco's `ISelection`
//! shape. Content changes match `IModelContentChange`. The JavaScript layer
//! (see `web/rustaco.js`) owns event dispatch and rendering.

use rustaco_core::{ContentChange, Edit, EditError, Editor, Movement, Position, Range, Selection};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct PositionDto {
    line_number: usize,
    column: usize,
}

impl From<Position> for PositionDto {
    fn from(p: Position) -> Self {
        Self {
            line_number: p.line,
            column: p.column,
        }
    }
}

impl From<PositionDto> for Position {
    fn from(p: PositionDto) -> Self {
        Position::new(p.line_number, p.column)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct RangeDto {
    start_line_number: usize,
    start_column: usize,
    end_line_number: usize,
    end_column: usize,
}

impl From<Range> for RangeDto {
    fn from(r: Range) -> Self {
        Self {
            start_line_number: r.start.line,
            start_column: r.start.column,
            end_line_number: r.end.line,
            end_column: r.end.column,
        }
    }
}

/// Caller ranges keep their endpoint roles (see `Range::raw`): Monaco validates before ordering.
impl From<RangeDto> for Range {
    fn from(r: RangeDto) -> Self {
        Range::raw(
            Position::new(r.start_line_number, r.start_column),
            Position::new(r.end_line_number, r.end_column),
        )
    }
}

/// Monaco's `ISelection` as passed in from JavaScript.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
struct SelectionIn {
    selection_start_line_number: usize,
    selection_start_column: usize,
    position_line_number: usize,
    position_column: usize,
}

impl From<SelectionIn> for Selection {
    fn from(s: SelectionIn) -> Self {
        Selection {
            anchor: Position::new(s.selection_start_line_number, s.selection_start_column),
            active: Position::new(s.position_line_number, s.position_column),
        }
    }
}

/// Monaco's `ISelection` as returned to JavaScript.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectionOut {
    selection_start_line_number: usize,
    selection_start_column: usize,
    position_line_number: usize,
    position_column: usize,
    start_line_number: usize,
    start_column: usize,
    end_line_number: usize,
    end_column: usize,
    /// Monaco's `SelectionDirection`: 0 = LTR, 1 = RTL.
    direction: u8,
}

impl From<Selection> for SelectionOut {
    fn from(s: Selection) -> Self {
        let r = s.range();
        Self {
            selection_start_line_number: s.anchor.line,
            selection_start_column: s.anchor.column,
            position_line_number: s.active.line,
            position_column: s.active.column,
            start_line_number: r.start.line,
            start_column: r.start.column,
            end_line_number: r.end.line,
            end_column: r.end.column,
            direction: if s.active < s.anchor { 1 } else { 0 },
        }
    }
}

/// Monaco's `IModelContentChange`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangeOut {
    range: RangeDto,
    range_offset: usize,
    range_length: usize,
    text: String,
    force_move_markers: bool,
}

impl From<ContentChange> for ChangeOut {
    fn from(c: ContentChange) -> Self {
        Self {
            range: c.range.into(),
            range_offset: c.range_offset,
            range_length: c.range_length,
            text: c.text,
            force_move_markers: false,
        }
    }
}

/// Monaco's `IIdentifiedSingleEditOperation`, without the identifier.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditIn {
    range: RangeDto,
    #[serde(default)]
    text: Option<String>,
}

fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    serde_wasm_bindgen::to_value(value).map_err(|e| JsValue::from_str(&e.to_string()))
}

fn from_js<T: serde::de::DeserializeOwned>(value: JsValue) -> Result<T, JsValue> {
    serde_wasm_bindgen::from_value(value).map_err(|e| JsValue::from_str(&e.to_string()))
}

fn edit_error(e: EditError) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn changes_to_js(changes: Vec<ContentChange>) -> Result<JsValue, JsValue> {
    let out: Vec<ChangeOut> = changes.into_iter().map(ChangeOut::from).collect();
    to_js(&out)
}

fn is_nullish(v: &JsValue) -> bool {
    v.is_undefined() || v.is_null()
}

fn parse_movement(name: &str) -> Result<Movement, JsValue> {
    Ok(match name {
        "left" => Movement::Left,
        "right" => Movement::Right,
        "up" => Movement::Up,
        "down" => Movement::Down,
        "lineStart" => Movement::LineStart,
        "lineEnd" => Movement::LineEnd,
        "documentStart" => Movement::DocumentStart,
        "documentEnd" => Movement::DocumentEnd,
        other => return Err(JsValue::from_str(&format!("unknown movement: {other}"))),
    })
}

/// A text editor model with cursors and undo history.
#[wasm_bindgen(js_name = RustacoEditor)]
pub struct RustacoEditor {
    inner: Editor,
}

#[wasm_bindgen(js_class = RustacoEditor)]
impl RustacoEditor {
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str) -> RustacoEditor {
        RustacoEditor {
            inner: Editor::new(text),
        }
    }

    #[wasm_bindgen(js_name = getValue)]
    pub fn get_value(&self) -> String {
        self.inner.value()
    }

    /// Replaces the document. Returns the change list for event dispatch.
    #[wasm_bindgen(js_name = setValue)]
    pub fn set_value(&mut self, text: &str) -> Result<JsValue, JsValue> {
        let change = self.inner.set_value(text);
        changes_to_js(vec![change])
    }

    #[wasm_bindgen(js_name = getEOL)]
    pub fn get_eol(&self) -> String {
        self.inner.model().eol().as_str().to_owned()
    }

    #[wasm_bindgen(js_name = getVersionId)]
    pub fn get_version_id(&self) -> f64 {
        self.inner.model().version_id() as f64
    }

    #[wasm_bindgen(js_name = getLineCount)]
    pub fn get_line_count(&self) -> usize {
        self.inner.model().line_count()
    }

    /// Returns `undefined` for an out-of-range line.
    #[wasm_bindgen(js_name = getLineContent)]
    pub fn get_line_content(&self, line_number: usize) -> Option<String> {
        self.inner
            .model()
            .line_content(line_number)
            .map(str::to_owned)
    }

    #[wasm_bindgen(js_name = getLineMaxColumn)]
    pub fn get_line_max_column(&self, line_number: usize) -> Option<usize> {
        self.inner.model().line_max_column(line_number)
    }

    #[wasm_bindgen(js_name = getValueInRange)]
    pub fn get_value_in_range(&self, range: JsValue) -> Result<String, JsValue> {
        let r: RangeDto = from_js(range)?;
        Ok(self.inner.model().value_in_range(r.into()))
    }

    #[wasm_bindgen(js_name = getOffsetAt)]
    pub fn get_offset_at(&self, position: JsValue) -> Result<usize, JsValue> {
        let p: PositionDto = from_js(position)?;
        Ok(self.inner.model().offset_at(p.into()))
    }

    #[wasm_bindgen(js_name = getPositionAt)]
    pub fn get_position_at(&self, offset: usize) -> Result<JsValue, JsValue> {
        to_js(&PositionDto::from(self.inner.model().position_at(offset)))
    }

    #[wasm_bindgen(js_name = validatePosition)]
    pub fn validate_position(&self, position: JsValue) -> Result<JsValue, JsValue> {
        let p: PositionDto = from_js(position)?;
        to_js(&PositionDto::from(
            self.inner.model().validate_position(p.into()),
        ))
    }

    #[wasm_bindgen(js_name = validateRange)]
    pub fn validate_range(&self, range: JsValue) -> Result<JsValue, JsValue> {
        let r: RangeDto = from_js(range)?;
        to_js(&RangeDto::from(self.inner.model().validate_range(r.into())))
    }

    #[wasm_bindgen(js_name = getSelections)]
    pub fn get_selections(&self) -> Result<JsValue, JsValue> {
        let out: Vec<SelectionOut> = self
            .inner
            .selections()
            .iter()
            .copied()
            .map(SelectionOut::from)
            .collect();
        to_js(&out)
    }

    #[wasm_bindgen(js_name = setSelections)]
    pub fn set_selections(&mut self, selections: JsValue) -> Result<(), JsValue> {
        let input: Vec<SelectionIn> = from_js(selections)?;
        let sels: Vec<Selection> = input.into_iter().map(Selection::from).collect();
        self.inner.set_selections(&sels);
        Ok(())
    }

    #[wasm_bindgen(js_name = typeText)]
    pub fn type_text(&mut self, text: &str) -> Result<JsValue, JsValue> {
        let changes = self.inner.type_text(text).map_err(edit_error)?;
        changes_to_js(changes)
    }

    #[wasm_bindgen(js_name = deleteLeft)]
    pub fn delete_left(&mut self) -> Result<JsValue, JsValue> {
        let changes = self.inner.delete_left().map_err(edit_error)?;
        changes_to_js(changes)
    }

    #[wasm_bindgen(js_name = deleteRight)]
    pub fn delete_right(&mut self) -> Result<JsValue, JsValue> {
        let changes = self.inner.delete_right().map_err(edit_error)?;
        changes_to_js(changes)
    }

    /// `movement` is one of `left`, `right`, `up`, `down`, `lineStart`,
    /// `lineEnd`, `documentStart`, `documentEnd`.
    #[wasm_bindgen(js_name = moveCursor)]
    pub fn move_cursor(&mut self, movement: &str, select: bool) -> Result<(), JsValue> {
        self.inner.move_cursor(parse_movement(movement)?, select);
        Ok(())
    }

    #[wasm_bindgen(js_name = selectAll)]
    pub fn select_all(&mut self) {
        self.inner.select_all();
    }

    /// Applies Monaco-style edit operations `{ range, text }`.
    /// `selectionsAfter` may be an `ISelection[]` or nullish to keep mapped cursors.
    #[wasm_bindgen(js_name = executeEdits)]
    pub fn execute_edits(
        &mut self,
        edits: JsValue,
        selections_after: JsValue,
        coalesce: bool,
    ) -> Result<JsValue, JsValue> {
        let input: Vec<EditIn> = from_js(edits)?;
        let edits: Vec<Edit> = input
            .into_iter()
            .map(|e| Edit {
                range: e.range.into(),
                text: e.text.unwrap_or_default(),
            })
            .collect();
        let after = if is_nullish(&selections_after) {
            None
        } else {
            let sels: Vec<SelectionIn> = from_js(selections_after)?;
            Some(sels.into_iter().map(Selection::from).collect())
        };
        let changes = self
            .inner
            .execute_edits(&edits, after, coalesce)
            .map_err(edit_error)?;
        changes_to_js(changes)
    }

    /// Returns the change list, or `undefined` when there is nothing to undo.
    pub fn undo(&mut self) -> Result<JsValue, JsValue> {
        match self.inner.undo() {
            Some(changes) => changes_to_js(changes),
            None => Ok(JsValue::UNDEFINED),
        }
    }

    pub fn redo(&mut self) -> Result<JsValue, JsValue> {
        match self.inner.redo() {
            Some(changes) => changes_to_js(changes),
            None => Ok(JsValue::UNDEFINED),
        }
    }

    #[wasm_bindgen(js_name = canUndo)]
    pub fn can_undo(&self) -> bool {
        self.inner.model().can_undo()
    }

    #[wasm_bindgen(js_name = canRedo)]
    pub fn can_redo(&self) -> bool {
        self.inner.model().can_redo()
    }

    #[wasm_bindgen(js_name = pushUndoStop)]
    pub fn push_undo_stop(&mut self) {
        self.inner.push_undo_stop();
    }

    #[wasm_bindgen(js_name = setReadOnly)]
    pub fn set_read_only(&mut self, read_only: bool) {
        self.inner.set_read_only(read_only);
    }

    #[wasm_bindgen(js_name = isReadOnly)]
    pub fn is_read_only(&self) -> bool {
        self.inner.read_only()
    }
}
