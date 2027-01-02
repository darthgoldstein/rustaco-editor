//! Snippet insertion and tabstops for JavaScript. Texts cross as
//! UTF-16, so lone surrogates survive.

use ferroedit_core::snippet_session as ss;
use js_sys::{Array, JsString, Object, Reflect};
use wasm_bindgen::prelude::*;

use crate::model::FerroeditModel;
use crate::{js_units, to_js_string};

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn units(object: &JsValue, name: &str) -> Vec<u16> {
    let value = field(object, name);
    if value.is_string() {
        js_units(&JsString::from(value))
    } else {
        Vec::new()
    }
}

fn string(object: &JsValue, name: &str) -> String {
    field(object, name).as_string().unwrap_or_default()
}

fn number(object: &JsValue, name: &str) -> f64 {
    field(object, name).as_f64().unwrap_or(0.0)
}

fn numbers(value: &JsValue) -> Vec<i64> {
    Array::from(value).iter().map(|v| v.as_f64().unwrap_or(0.0) as i64).collect()
}

fn set(object: &Object, name: &str, value: &JsValue) {
    let _ = Reflect::set(object, &name.into(), value);
}

fn range(range: ss::Range4) -> JsValue {
    range.iter().map(|&v| JsValue::from(v as f64)).collect::<Array>().into()
}

fn object(fields: &[(&str, JsValue)]) -> JsValue {
    let object = Object::new();
    for (name, value) in fields {
        set(&object, name, value);
    }
    object.into()
}

#[wasm_bindgen(js_name = SnippetSession)]
pub struct SnippetSession {
    plan: ss::Plan,
    walk: ss::Walk,
    tabstops: usize,
}

/// The comment tokens a language's configuration names.
fn comments(language: &str) -> ss::Comments {
    let registry = ferroedit_core::monarch::bundled_registry();
    registry.request_basic_language(language);
    let config = registry.conf(language);
    let comments = config.as_ref().and_then(|c| c.get("comments"));
    let units = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_str)
            .map(|text| text.encode_utf16().collect::<Vec<u16>>())
    };
    let line = comments.and_then(|c| c.get("lineComment"));
    let block = comments.and_then(|c| c.get("blockComment"));
    ss::Comments {
        line: units(line.and_then(|l| l.get("comment")).or(line)),
        block_start: units(block.and_then(|b| b.get(0))),
        block_end: units(block.and_then(|b| b.get(1))),
    }
}

#[wasm_bindgen(js_class = SnippetSession)]
impl SnippetSession {
    /// `input` is `{ cursors, path, clipboard, now, overwriteBefore,
    /// overwriteAfter, adjustWhitespace }`, each cursor with its
    /// `selection`, `position`, `word`, `selected` and random values.
    #[wasm_bindgen(constructor)]
    pub fn new(model: &FerroeditModel, template: &JsString, input: &JsValue) -> SnippetSession {
        let now = field(input, "now");
        let around = ss::Surroundings {
            path: string(input, "path"),
            fs_path: string(input, "fsPath"),
            clipboard: units(input, "clipboard"),
            spread_clipboard: field(input, "spread").is_truthy(),
            timezone_offset: number(&now, "timezoneOffset") as i64,
            timezone_name: string(&now, "timezoneName"),
            clock: ss::Clock {
                year: number(&now, "year") as i64,
                month: number(&now, "month") as u32,
                date: number(&now, "date") as u32,
                weekday: number(&now, "weekday") as u32,
                hour: number(&now, "hour") as u32,
                minute: number(&now, "minute") as u32,
                second: number(&now, "second") as u32,
                millisecond: number(&now, "millisecond") as u32,
                unix_millis: number(&now, "unixMillis") as i64,
            },
        };
        let cursors: Vec<ss::Cursor> = Array::from(&field(input, "cursors"))
            .iter()
            .map(|cursor| {
                let selection = numbers(&field(&cursor, "selection"));
                let position = numbers(&field(&cursor, "position"));
                ss::Cursor {
                    selection: selection.try_into().unwrap_or_default(),
                    position: match position[..] {
                        [line, column] => (line, column),
                        _ => (1, 1),
                    },
                    word: units(&cursor, "word"),
                    selected: units(&cursor, "selected"),
                    random: string(&cursor, "random"),
                    random_hex: string(&cursor, "randomHex"),
                    uuid: string(&cursor, "uuid"),
                    // `selectionStart`: where the selection was begun.
                    comments: comments(&model.language_at(
                        number(&cursor, "startLine") as usize,
                        number(&cursor, "startColumn") as usize,
                    )),
                }
            })
            .collect();
        let text_model = model.model.borrow();
        let (plan, groups) = ss::insert(
            &js_units(template),
            &cursors,
            &around,
            (number(input, "overwriteBefore") as i64, number(input, "overwriteAfter") as i64),
            field(input, "adjustWhitespace").is_truthy(),
            |line| {
                usize::try_from(line)
                    .ok()
                    .and_then(|line| text_model.line_content_units(line))
                    .map(|units| units.to_vec())
                    .unwrap_or_default()
            },
            |text| text_model.normalize_indentation(text),
        );
        SnippetSession { tabstops: groups.len(), walk: ss::Walk::new(groups, 0), plan }
    }

    /// `{ edits: [{range, text}], selections, trivial, marks:
    /// [{range, finish}] }`, ranges as four numbers.
    pub fn plan(&self) -> JsValue {
        let edits: Array = self
            .plan
            .edits
            .iter()
            .map(|edit| {
                object(&[("range", range(edit.range)), ("text", to_js_string(&edit.text).into())])
            })
            .collect();
        let selections: Array = self.plan.selections.iter().map(|&r| range(r)).collect();
        let marks: Array = self
            .plan
            .marks
            .iter()
            .map(|mark| {
                object(&[
                    ("range", range(mark.range)),
                    ("finish", mark.finish.into()),
                ])
            })
            .collect();
        object(&[
            ("edits", edits.into()),
            ("selections", selections.into()),
            ("trivial", self.plan.trivial.into()),
            ("marks", marks.into()),
        ])
    }

    #[wasm_bindgen(getter)]
    pub fn tabstops(&self) -> usize {
        self.tabstops
    }

    #[wasm_bindgen(getter, js_name = hasNext)]
    pub fn has_next(&self) -> bool {
        self.walk.has_next()
    }

    #[wasm_bindgen(getter, js_name = hasPrev)]
    pub fn has_prev(&self) -> bool {
        self.walk.has_prev()
    }

    /// Starts the walk over the inserted text, at model `version`.
    #[wasm_bindgen(js_name = startAt)]
    pub fn start_at(&mut self, version: f64) {
        self.walk.set_version(version as i64);
    }

    /// The marks that are active with the group at `place`: its own, and those they are nested in.
    #[wasm_bindgen(js_name = activeMarks)]
    pub fn active_marks(&self, place: usize) -> Vec<u32> {
        let own = self.walk.group(place).map_or(&[][..], |group| &group.marks);
        own.iter()
            .chain(own.iter().flat_map(|&mark| &self.plan.marks[mark].enclosing))
            .map(|&mark| mark as u32)
            .collect()
    }

    /// The marks of the group at `place` (`undefined` for the current
    /// one), by their place in the plan's list.
    #[wasm_bindgen(js_name = groupMarks)]
    pub fn group_marks(&self, place: Option<usize>) -> Option<Vec<u32>> {
        let group = match place {
            Some(place) => self.walk.group(place),
            None => self.walk.current(),
        };
        group.map(|group| group.marks.iter().map(|&mark| mark as u32).collect())
    }

    /// `{ group, finish, choice }` for the group to select, or
    /// `{ cancel }` past either end.
    pub fn step(&mut self, delta: i32) -> JsValue {
        match self.walk.step(delta.into()) {
            ss::Move::To { group, finish } => {
                let choice = self.walk.group(group).and_then(|g| g.choice.as_ref()).map(
                    |choice| {
                        choice.iter().map(|o| JsValue::from(to_js_string(o))).collect::<Array>()
                    },
                );
                object(&[
                    ("group", (group as u32).into()),
                    ("finish", finish.into()),
                    ("choice", choice.map_or(JsValue::UNDEFINED, JsValue::from)),
                ])
            }
            ss::Move::Past { cancel } => object(&[("cancel", cancel.into())]),
        }
    }

    #[wasm_bindgen(js_name = endsOnChange)]
    pub fn ends_on_change(&self, flush: bool, undoing: bool, version: f64) -> bool {
        self.walk.ends_on_change(flush, undoing, version as i64)
    }
}

/// `ranges` holds four numbers per range.
#[wasm_bindgen(js_name = snippetCursorInside)]
pub fn snippet_cursor_inside(ranges: Vec<u32>, line: u32, column: u32) -> bool {
    let ranges: Vec<ss::Range4> = ranges
        .chunks_exact(4)
        .map(|r| [r[0].into(), r[1].into(), r[2].into(), r[3].into()])
        .collect();
    ss::cursor_inside(&ranges, line.into(), column.into())
}

/// `[filterText, sortText]` for each choice.
#[wasm_bindgen(js_name = snippetChoiceKeys)]
pub fn snippet_choice_keys(options: Vec<JsString>, current: &JsString) -> Array {
    let options: Vec<Vec<u16>> = options.iter().map(js_units).collect();
    ss::choice_keys(&options, &js_units(current))
        .iter()
        .map(|(filter, sort)| {
            Array::of2(&to_js_string(filter).into(), &to_js_string(sort).into())
        })
        .collect()
}
