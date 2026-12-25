//! The inline completions ghost-text additional-lines widget and
//! the hints toolbar DOM
//! (`editor/contrib/inlineCompletions/browser/view/ghostText/ghostTextView.js`
//! `AdditionalLinesWidget`, and
//! `hintsWidget/inlineCompletionsHintsWidget.js`), in Rust via
//! `web-sys` like the rest of the view. The shell owns the
//! controller state (providers, timers, commands); this module
//! builds Monaco's DOM structure and classes, syncs it from the
//! state the shell passes, and reports toolbar clicks
//! (`inlinePrev`, `inlineNext`, `inlineAccept`, `inlineAcceptWord`,
//! `inlineCommand`) through the view's event callback. Codicon
//! glyphs are not drawn (the font is milestone 8); classes match.

use std::rc::Rc;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement};

use super::{el, n, obj, s, set_style};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct AdditionalLineSync {
    pub content: String,
    /// Ghost-text column ranges `[start, end)` (1-based) in the line.
    pub decorations: Vec<(i64, i64)>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct InlineCommandSync {
    pub title: String,
    pub index: i64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct InlineSync {
    /// The additional ghost lines below the ghost line.
    pub additional_lines: Vec<AdditionalLineSync>,
    /// Extra ghost classes (`syntax-highlighted`, `warning`, …).
    pub ghost_class: String,
    /// Geometry of the additional-lines zone, relative to the root.
    pub left: f64,
    pub top: f64,
    pub line_height: f64,
    pub font_family: String,
    pub font_size: f64,
    /// The hints toolbar (`showToolbar: 'always'`).
    pub toolbar_visible: bool,
    pub toolbar_left: f64,
    pub toolbar_top: f64,
    pub count_label: String,
    pub prev_next_enabled: bool,
    pub warning: String,
    pub commands: Vec<InlineCommandSync>,
    pub edit: Option<InlineEditSync>,
}


#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct InlineSpanSync {
    pub text: String,
    pub class_name: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct InlineModifiedLineSync {
    pub text: String,
    pub spans: Vec<InlineSpanSync>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct InlineGrownSync {
    pub text: String,
    pub left: f64,
    pub top: f64,
}

/// The inline-edit view sync (`InlineEditsView` + gutter indicator
/// + jump-to + long-distance hint + gutter menu).
#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct InlineEditSync {
    pub kind: String,
    pub tab_action: String,
    pub gutter_line: i64,
    pub gutter_top: f64,
    pub gutter_width: f64,
    pub line_height: f64,
    pub content_left: f64,
    pub top: f64,
    pub modified_lines: Vec<InlineModifiedLineSync>,
    pub grown: Vec<InlineGrownSync>,
    pub hint_content: String,
    pub hint_style: i64,
    pub menu_open: bool,
    pub display_name: String,
    pub show_collapsed: bool,
    pub long_distance: bool,
    pub filename: String,
    pub jump_left: f64,
}

pub struct InlineDom {
    zone: HtmlElement,
    toolbar: HtmlElement,
    edit_root: HtmlElement,
    emit: Emit,
    closures: Vec<Closure<dyn FnMut(Event)>>,
}

impl InlineDom {
    pub fn new(container: &HtmlElement, emit: Emit, closures: &mut Closures) -> InlineDom {
        let zone = el("div", "");
        set_style(&zone, "position:absolute;display:none;");
        let _ = container.append_child(&zone);
        let toolbar = el("div", "inlineSuggestionsHints monaco-hover monaco-hover-content");
        set_style(&toolbar, "position:absolute;display:none;z-index:50;");
        let _ = container.append_child(&toolbar);
        let edit_root = el("div", "");
        set_style(&edit_root, "position:absolute;top:0;left:0;overflow:visible;pointer-events:none;z-index:40;");
        let _ = container.append_child(&edit_root);
        let _ = closures;
        InlineDom {
            zone,
            toolbar,
            edit_root,
            emit,
            closures: Vec::new(),
        }
    }

    fn button(
        &self,
        class: &str,
        label: &str,
        title: &str,
        enabled: bool,
        kind: &str,
        index: i64,
        closures: &mut Vec<Closure<dyn FnMut(Event)>>,
    ) -> HtmlElement {
        let item = el("li", "action-item");
        let _ = item.set_attribute("role", "presentation");
        let link = el(
            "a",
            &format!(
                "action-label {class}{}",
                if enabled { "" } else { " disabled" }
            ),
        );
        let _ = link.set_attribute("role", "button");
        let _ = link.set_attribute("aria-label", title);
        let _ = link.set_attribute("title", title);
        if !label.is_empty() {
            link.set_text_content(Some(label));
        }
        let emit = self.emit.clone();
        let kind = kind.to_string();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            e.prevent_default();
            e.stop_propagation();
            emit(&obj(&[("type", s(&kind)), ("index", n(index as f64))]));
        }) as Box<dyn FnMut(Event)>);
        let _ = link.add_event_listener_with_callback(
            "mousedown",
            closure.as_ref().unchecked_ref(),
        );
        closures.push(closure);
        let _ = item.append_child(&link);
        item
    }

    fn edit_event(
        &self,
        element: &HtmlElement,
        event: &str,
        kind: &str,
        index: i64,
        closures: &mut Vec<Closure<dyn FnMut(Event)>>,
    ) {
        let emit = self.emit.clone();
        let kind = kind.to_string();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            e.prevent_default();
            e.stop_propagation();
            emit(&obj(&[("type", s(&kind)), ("index", n(index as f64))]));
        }) as Box<dyn FnMut(Event)>);
        let _ = element.add_event_listener_with_callback(event, closure.as_ref().unchecked_ref());
        closures.push(closure);
    }

    /// The inline-edit views: gutter indicator (with its menu on
    /// hover), word replacement below the line, line replacement /
    /// side-by-side modified lines, collapsed, jump-to, custom
    /// hint and the long-distance hint.
    fn sync_edit(
        &mut self,
        sync: &InlineSync,
        closures: &mut Vec<Closure<dyn FnMut(Event)>>,
    ) {
        self.edit_root.set_inner_html("");
        let Some(edit) = &sync.edit else { return };
        let lh = if edit.line_height > 0.0 { edit.line_height } else { 20.0 };
        // Gutter indicator.
        let gutter = el("div", "inline-edits-view-gutter-indicator");
        set_style(
            &gutter,
            &format!(
                "position:absolute;overflow:visible;left:0;top:{}px;width:{}px;height:{}px;pointer-events:auto;font-size:{}px;line-height:{}px;",
                edit.gutter_top, edit.gutter_width, lh, sync.font_size, lh
            ),
        );
        let bg = el("div", "");
        set_style(
            &bg,
            &format!(
                "position:absolute;background:var(--vscode-inlineEdit-gutterIndicator-background,rgba(0,122,204,0.2));border-radius:3px;left:1px;top:0;width:{}px;height:{}px;",
                (edit.gutter_width - 2.0).max(0.0),
                lh
            ),
        );
        let _ = gutter.append_child(&bg);
        let icon = el("div", "icon");
        let _ = icon.set_attribute("tabindex", "0");
        let primary = edit.tab_action != "inactive";
        set_style(
            &icon,
            &format!(
                "cursor:pointer;z-index:20;position:absolute;left:1px;top:0;width:{}px;height:{}px;box-sizing:border-box;border-radius:3px;display:flex;align-items:center;justify-content:flex-end;background:{};color:{};border:1px solid {};",
                (edit.gutter_width - 2.0).max(0.0),
                lh,
                if primary {
                    "var(--vscode-inlineEdit-indicator-primaryBackground,#007acc)"
                } else {
                    "var(--vscode-inlineEdit-indicator-secondaryBackground,#3c3c3c)"
                },
                "var(--vscode-inlineEdit-indicator-primaryForeground,#fff)",
                "var(--vscode-inlineEdit-indicator-primaryBorder,#007acc)"
            ),
        );
        let line_number = el("div", "line-number");
        set_style(
            &line_number,
            &format!(
                "display:flex;align-items:center;justify-content:flex-end;height:100%;line-height:{}px;",
                lh
            ),
        );
        line_number.set_text_content(Some(&edit.gutter_line.to_string()));
        let _ = icon.append_child(&line_number);
        let glyph = el(
            "div",
            if edit.tab_action == "accept" {
                "codicon codicon-check"
            } else {
                "codicon codicon-arrow-right"
            },
        );
        let _ = icon.append_child(&glyph);
        self.edit_event(&icon, "click", "inlineGutterClick", 0, closures);
        self.edit_event(&icon, "mouseenter", "inlineGutterHover", 1, closures);
        self.edit_event(&icon, "mouseleave", "inlineGutterHover", 0, closures);
        let _ = gutter.append_child(&icon);
        let _ = self.edit_root.append_child(&gutter);
        // Gutter menu (hover).
        if edit.menu_open {
            let menu = el("div", "inline-edits-gutter-menu monaco-hover monaco-hover-content");
            set_style(
                &menu,
                &format!(
                    "position:absolute;left:{}px;top:{}px;pointer-events:auto;z-index:60;min-width:180px;",
                    edit.gutter_width + 4.0,
                    edit.gutter_top
                ),
            );
            let content = el("div", "content");
            set_style(&content, "margin:4px;min-width:180px;");
            if !edit.display_name.is_empty() {
                let header = el("div", "header");
                header.set_text_content(Some(&edit.display_name));
                let _ = content.append_child(&header);
            }
            let options: [(&str, &str, i64); 5] = [
                ("Go To / Accept", "inlineMenuAccept", 0),
                ("Reject", "inlineMenuReject", 0),
                (
                    if edit.show_collapsed { "Show Expanded" } else { "Show Collapsed" },
                    "inlineMenuToggleCollapsed",
                    0,
                ),
                ("Snooze", "inlineMenuSnooze", 0),
                ("Settings", "inlineMenuSettings", 0),
            ];
            for (title, kind, index) in options {
                let row = el("div", "option");
                set_style(&row, "cursor:pointer;padding:2px 6px;");
                let _ = row.set_attribute("role", "button");
                row.set_text_content(Some(title));
                self.edit_event(&row, "click", kind, index, closures);
                let _ = content.append_child(&row);
            }
            let _ = menu.append_child(&content);
            let _ = self.edit_root.append_child(&menu);
        }
        let modified_block = |top: f64, left: f64| -> HtmlElement {
            let view = el("div", "inline-edits-view");
            set_style(
                &view,
                &format!(
                    "position:absolute;overflow:visible;left:{}px;top:{}px;pointer-events:auto;font-family:{};font-size:{}px;line-height:{}px;",
                    left, top, sync.font_family, sync.font_size, lh
                ),
            );
            for line in &edit.modified_lines {
                let view_line = el("div", "view-line");
                set_style(
                    &view_line,
                    &format!(
                        "background:var(--vscode-inlineEdit-modifiedBackground,rgba(155,185,85,0.2));white-space:pre;height:{}px;",
                        lh
                    ),
                );
                if line.spans.is_empty() {
                    view_line.set_text_content(Some(&line.text));
                } else {
                    for span in &line.spans {
                        let element = el(
                            "span",
                            &format!(
                                "{} ghost-text inline-edit syntax-highlighted modified-background",
                                span.class_name
                            ),
                        );
                        element.set_text_content(Some(&span.text));
                        let _ = view_line.append_child(&element);
                    }
                }
                let _ = view.append_child(&view_line);
            }
            view
        };
        match edit.kind.as_str() {
            "wordReplacements" => {
                for grown in &edit.grown {
                    let view = el("div", "inline-edits-view");
                    set_style(
                        &view,
                        &format!(
                            "position:absolute;overflow:visible;left:{}px;top:{}px;pointer-events:auto;font-family:{};font-size:{}px;line-height:{}px;",
                            grown.left,
                            grown.top + lh,
                            sync.font_family,
                            sync.font_size,
                            lh
                        ),
                    );
                    let arrow = el("span", "codicon codicon-arrow-down");
                    let _ = view.append_child(&arrow);
                    let text = el(
                        "span",
                        "ghost-text inline-edit syntax-highlighted modified-background",
                    );
                    set_style(
                        &text,
                        "background:var(--vscode-inlineEdit-modifiedBackground,rgba(155,185,85,0.25));border:1px solid var(--vscode-inlineEdit-indicator-primaryBorder,#007acc);border-radius:3px;white-space:pre;",
                    );
                    text.set_text_content(Some(&grown.text));
                    self.edit_event(&text, "click", "inlineEditClick", 0, closures);
                    let _ = view.append_child(&text);
                    let _ = self.edit_root.append_child(&view);
                }
            }
            "lineReplacement" | "insertionMultiLine" => {
                let view = modified_block(edit.top + lh, edit.content_left);
                self.edit_event(&view, "click", "inlineEditClick", 0, closures);
                let _ = self.edit_root.append_child(&view);
            }
            "sideBySide" => {
                let left = edit.content_left
                    + edit
                        .modified_lines
                        .iter()
                        .map(|line| line.text.chars().count())
                        .max()
                        .unwrap_or(0) as f64
                        * (sync.font_size * 0.6)
                    + 16.0;
                let view = modified_block(edit.top, left);
                self.edit_event(&view, "click", "inlineEditClick", 0, closures);
                let _ = self.edit_root.append_child(&view);
            }
            "collapsed" => {
                let view = el("div", "inline-edits-collapsed-view");
                set_style(
                    &view,
                    &format!(
                        "position:absolute;overflow:visible;left:{}px;top:{}px;display:block;",
                        edit.content_left, edit.top
                    ),
                );
                let _ = self.edit_root.append_child(&view);
            }
            "jumpTo" => {
                let view = el("div", "inline-edit-jump-to-widget");
                set_style(
                    &view,
                    &format!(
                        "position:absolute;align-items:center;cursor:pointer;user-select:none;display:flex;left:{}px;top:{}px;height:{}px;pointer-events:auto;font-size:{}px;",
                        edit.jump_left, edit.top, lh, sync.font_size
                    ),
                );
                let key = el("span", "keybinding-label");
                key.set_text_content(Some("Tab"));
                let label = el("span", "");
                label.set_text_content(Some("to jump"));
                let _ = view.append_child(&key);
                let _ = view.append_child(&label);
                self.edit_event(&view, "click", "inlineEditClick", 0, closures);
                let _ = self.edit_root.append_child(&view);
            }
            "custom" => {
                if !edit.hint_content.is_empty() {
                    let view = el("div", "inline-edits-custom-view");
                    set_style(
                        &view,
                        &format!(
                            "position:absolute;overflow:visible;left:{}px;top:{}px;display:block;pointer-events:auto;font-size:{}px;line-height:{}px;",
                            edit.content_left, edit.top, sync.font_size, lh
                        ),
                    );
                    let hint = el(
                        "span",
                        if edit.hint_style == 2 {
                            "inline-edits-hint warning"
                        } else {
                            "inline-edits-hint"
                        },
                    );
                    set_style(
                        &hint,
                        "border:1px solid var(--vscode-inlineEdit-indicator-primaryBorder,#007acc);border-radius:3px;padding:0 4px;white-space:pre;",
                    );
                    hint.set_text_content(Some(&edit.hint_content));
                    let _ = view.append_child(&hint);
                    let _ = self.edit_root.append_child(&view);
                }
            }
            _ => {}
        }
        // Long-distance hint: a preview of the target line with
        // "Tab to jump", shown when the edit is far from the cursor.
        if edit.long_distance {
            let hint = el(
                "div",
                "inline-edits-long-distance-hint-widget show-file-icons",
            );
            set_style(
                &hint,
                &format!(
                    "position:absolute;overflow:hidden;cursor:pointer;background:var(--vscode-editorWidget-background,#252526);box-sizing:border-box;border-radius:6px;display:flex;flex-direction:column;left:{}px;top:{}px;pointer-events:auto;z-index:55;padding:4px 8px;font-size:{}px;",
                    edit.content_left + 40.0,
                    edit.gutter_top.max(0.0),
                    sync.font_size
                ),
            );
            let header = el("div", "header");
            header.set_text_content(Some(&format!(
                "{}:{}",
                edit.filename, edit.gutter_line
            )));
            let _ = hint.append_child(&header);
            for line in &edit.modified_lines {
                let preview = el("div", "view-line");
                preview.set_text_content(Some(&line.text));
                let _ = hint.append_child(&preview);
            }
            let footer = el("div", "footer");
            footer.set_text_content(Some("Tab to jump"));
            let _ = hint.append_child(&footer);
            self.edit_event(&hint, "click", "inlineEditClick", 0, closures);
            let _ = self.edit_root.append_child(&hint);
        }
    }

    pub fn sync(&mut self, sync: &InlineSync) {
        self.closures.clear();
        let mut closures = Vec::new();
        self.sync_edit(sync, &mut closures);
        // Additional lines (`renderLines`): a `suggest-preview-text`
        // block of `view-line`s, ghost spans carrying the ghost
        // class, the original suffix plain.
        if sync.additional_lines.is_empty() {
            set_style(&self.zone, "position:absolute;display:none;");
            self.zone.set_inner_html("");
        } else {
            set_style(
                &self.zone,
                &format!(
                    "position:absolute;left:{}px;top:{}px;font-family:{};font-size:{}px;line-height:{}px;",
                    sync.left, sync.top, sync.font_family, sync.font_size, sync.line_height
                ),
            );
            self.zone.set_inner_html("");
            let block = el("div", "suggest-preview-text");
            for (index, line) in sync.additional_lines.iter().enumerate() {
                let view_line = el("div", "view-line");
                set_style(
                    &view_line,
                    &format!(
                        "top:{}px;width:1000000px;",
                        index as f64 * sync.line_height
                    ),
                );
                let units: Vec<u16> = line.content.encode_utf16().collect();
                let mut bounds: Vec<usize> = vec![0, units.len()];
                for (start, end) in &line.decorations {
                    bounds.push((*start - 1).clamp(0, units.len() as i64) as usize);
                    bounds.push((*end - 1).clamp(0, units.len() as i64) as usize);
                }
                bounds.sort_unstable();
                bounds.dedup();
                for window in bounds.windows(2) {
                    let (from, to) = (window[0], window[1]);
                    if from == to {
                        continue;
                    }
                    let ghost = line
                        .decorations
                        .iter()
                        .any(|(start, end)| from as i64 + 1 >= *start && (to as i64) < *end);
                    let class = if ghost {
                        format!("ghost-text{}", sync.ghost_class)
                    } else {
                        "mtk1".to_string()
                    };
                    let span = el("span", &class);
                    span.set_text_content(Some(&String::from_utf16_lossy(&units[from..to])));
                    let _ = view_line.append_child(&span);
                }
                if line.content.is_empty() {
                    let span = el("span", &format!("ghost-text{}", sync.ghost_class));
                    let _ = view_line.append_child(&span);
                }
                let _ = block.append_child(&view_line);
            }
            let _ = self.zone.append_child(&block);
        }
        // The hints toolbar: warning message plus the action bar
        // (previous, count, next, Accept, Accept Word, commands).
        if !sync.toolbar_visible {
            set_style(&self.toolbar, "position:absolute;display:none;z-index:50;");
            self.toolbar.set_inner_html("");
            self.closures = closures;
            return;
        }
        set_style(
            &self.toolbar,
            &format!(
                "position:absolute;left:{}px;top:{}px;z-index:50;",
                sync.toolbar_left, sync.toolbar_top
            ),
        );
        self.toolbar.set_inner_html("");
        if !sync.warning.is_empty() {
            let warning = el("div", "warningMessage");
            set_style(
                &warning,
                "max-width:400px;margin:4px;margin-bottom:4px;display:block;",
            );
            warning.set_text_content(Some(&sync.warning));
            let _ = self.toolbar.append_child(&warning);
        }
        let bar = el("div", "monaco-action-bar");
        let actions = el("ul", "actions-container");
        let _ = actions.set_attribute("role", "toolbar");
        let enabled = sync.prev_next_enabled;
        let _ = actions.append_child(&self.button(
            "codicon codicon-inline-suggestion-hints-previous",
            "",
            "Previous",
            enabled,
            "inlinePrev",
            0,
            &mut closures,
        ));
        let count = el("li", "action-item availableSuggestionCount");
        let count_label = el("a", "action-label");
        count_label.set_text_content(Some(&sync.count_label));
        let _ = count.append_child(&count_label);
        let _ = actions.append_child(&count);
        let _ = actions.append_child(&self.button(
            "codicon codicon-inline-suggestion-hints-next",
            "",
            "Next",
            enabled,
            "inlineNext",
            0,
            &mut closures,
        ));
        let _ = actions.append_child(&self.button(
            "",
            "Accept",
            "Accept Inline Suggestion",
            true,
            "inlineAccept",
            0,
            &mut closures,
        ));
        let _ = actions.append_child(&self.button(
            "",
            "Accept Word",
            "Accept Next Word Of Inline Suggestion",
            true,
            "inlineAcceptWord",
            0,
            &mut closures,
        ));
        for command in &sync.commands {
            let _ = actions.append_child(&self.button(
                "",
                &command.title,
                &command.title,
                true,
                "inlineCommand",
                command.index,
                &mut closures,
            ));
        }
        let _ = bar.append_child(&actions);
        let _ = self.toolbar.append_child(&bar);
        self.closures = closures;
    }
}
