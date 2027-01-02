//! The suggest controller's state and rules: when a session starts, ends, retriggers or
//! freezes (`suggestModel.js`), what is filtered and focused (`completionModel.js`,
//! `suggestMemory.js`), how the list is navigated and how the widget and its details are placed
//! (`suggestWidget.js`, `suggestWidgetDetails.js`), and what accepting an item replaces
//! (`suggestController.js`).
//!
//! The shell keeps what only JavaScript can: the providers and the objects they answered with,
//! cancellation tokens, timers and events. Items are named here by their index in the sorted
//! list. Columns are 1-based and text is UTF-16.

use std::collections::HashMap;

use crate::suggest::{filter_items, initial_sort, is_number_word, CompletionItemInfo};

/// The editor options the controller reads, already validated.
#[derive(Clone, Debug, Default)]
pub struct SessionOptions {
    pub filter_graceful: bool,
    pub match_on_word_start_only: bool,
    pub snippet_suggestions: String,
    pub selection_mode: String,
    pub suggest_selection: String,
    pub replace_mode: bool,
    pub accept_on_commit_character: bool,
    pub accept_on_enter: String,
    pub show_icons: bool,
    pub show_status_bar: bool,
    pub show_inline_details: bool,
    pub fit_width_to_details: bool,
    pub item_height: f64,
}

/// A replace or insert range of a completion item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemRange {
    pub start_line: u32,
    pub start_column: usize,
    pub end_line: u32,
    pub end_column: usize,
}

/// A completion item as the controller reads it.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub label: Vec<u16>,
    /// The parts of an object label; a string label has none.
    pub string_label: bool,
    pub signature: Vec<u16>,
    pub description: Vec<u16>,
    pub has_label: bool,
    pub filter_text: Option<Vec<u16>>,
    pub sort_text: Option<Vec<u16>>,
    pub kind: Option<i32>,
    pub detail: Option<Vec<u16>>,
    pub documentation: Option<Vec<u16>>,
    pub documentation_is_markdown: bool,
    pub deprecated: bool,
    pub preselect: bool,
    pub insert_text: Vec<u16>,
    pub insert_text_rules: u32,
    pub commit_characters: Vec<u16>,
    pub has_additional_edits: bool,
    pub has_resolve: bool,
    pub resolved: bool,
    /// The line and column completion was requested at.
    pub line: u32,
    pub position_column: usize,
    pub insert: Option<ItemRange>,
    pub replace: Option<ItemRange>,
    pub distance: i64,
    // Set by `Session::set_items` and filtering.
    pub invalid: bool,
    pub edit_start_column: usize,
    pub insert_end_column: usize,
    pub replace_end_column: usize,
    pub score: i32,
    pub word: Vec<u16>,
    pub matches: Vec<(usize, usize)>,
}

impl Item {
    /// `CompletionItem`'s checks of its ranges: both on the request line, from one column.
    fn place(&mut self) {
        self.invalid = !self.has_label || self.label.is_empty();
        self.edit_start_column = self.position_column;
        self.insert_end_column = self.position_column;
        self.replace_end_column = self.position_column;
        if self.invalid {
            return;
        }
        if let (Some(insert), Some(replace)) = (self.insert, self.replace) {
            if insert.start_line != insert.end_line
                || replace.start_line != replace.end_line
                || insert.start_line != self.line
                || replace.start_line != self.line
                || insert.start_column != replace.start_column
            {
                self.invalid = true;
            } else {
                self.edit_start_column = insert.start_column;
                self.insert_end_column = insert.end_column;
                self.replace_end_column = replace.end_column;
            }
        }
    }

    fn info(&self, distance_active: bool) -> CompletionItemInfo {
        CompletionItemInfo {
            label: self.label.clone(),
            filter_text: self.filter_text.clone(),
            sort_text: self.sort_text.clone(),
            kind: self.kind.unwrap_or(0),
            edit_start_column: self.edit_start_column,
            position_column: self.position_column,
            invalid: self.invalid,
            distance: if distance_active { self.distance } else { 0 },
        }
    }

    /// Whether the details pane has something to show for this item.
    pub fn can_expand(&self, explain: bool) -> bool {
        if explain {
            return true;
        }
        let documented = self.documentation.as_ref().is_some_and(|d| !d.is_empty());
        documented || self.detail.as_ref().is_some_and(|d| !d.is_empty() && *d != self.label)
    }

    /// Whether accepting the item would change the text before the cursor.
    pub fn makes_text_edit(&self, line: &[u16], column: usize) -> bool {
        if self.has_additional_edits || self.insert_text_rules & 4 != 0 {
            return true;
        }
        let overwrite_before = column.saturating_sub(self.edit_start_column);
        let start = (self.edit_start_column - 1).min(line.len());
        let end = (column - 1).min(line.len()).max(start);
        line[start..end] != self.insert_text[..] || overwrite_before != self.insert_text.len()
    }
}

/// How much an accepted item overwrites before and after the cursor.
pub fn accept_overwrites(
    item: &Item,
    alternative: bool,
    replace_mode: bool,
    column: usize,
    suffix_delta: i64,
) -> (i64, i64) {
    let replace = alternative != replace_mode;
    let column = column as i64;
    let column_delta = column - item.position_column as i64;
    let before = column - item.edit_start_column as i64 + column_delta;
    let end = if replace { item.replace_end_column } else { item.insert_end_column };
    (before, end as i64 - column + suffix_delta)
}

/// Selection memory (`suggestMemory.js`), shared by every editor of the page.
#[derive(Default)]
pub struct Memory {
    /// `language/label` keys, most recent last.
    recent: Vec<String>,
    /// `language/word` to the label accepted after it.
    by_prefix: HashMap<String, String>,
}

impl Memory {
    pub fn memorize(&mut self, language: &str, label: &str, word_until: &str) {
        let key = format!("{language}/{label}");
        if let Some(i) = self.recent.iter().position(|k| *k == key) {
            self.recent.remove(i);
        }
        self.recent.push(key);
        if self.recent.len() > 300 {
            self.recent.remove(0);
        }
        if !word_until.is_empty() {
            self.by_prefix.insert(format!("{language}/{word_until}"), label.to_string());
        }
    }

    /// The index to focus: a preselected item among the best scored, and for the
    /// recently-used modes otherwise the one accepted last.
    pub fn select(&self, items: &[&Item], language: &str, word_until: &str, mode: &str) -> usize {
        let Some(best) = items.iter().map(|i| i.score).max() else { return 0 };
        if mode == "first" {
            return items.iter().position(|i| i.score == best && i.preselect).unwrap_or(0);
        }
        let prefix = if mode == "recentlyUsedByPrefix" && !word_until.is_empty() {
            self.by_prefix.get(&format!("{language}/{word_until}"))
        } else {
            None
        };
        let mut result = 0;
        let mut best_recent: i64 = -1;
        for (i, item) in items.iter().enumerate() {
            if item.score != best {
                continue;
            }
            let label = String::from_utf16_lossy(&item.label);
            if item.preselect || prefix.is_some_and(|p| *p == label) {
                return i;
            }
            let key = format!("{language}/{label}");
            let recent = self.recent.iter().position(|k| *k == key).map_or(-1, |i| i as i64);
            if recent > best_recent {
                best_recent = recent;
                result = i;
            }
        }
        result
    }
}

/// What the widget keeps between sessions (`suggestWidget.size`, `expandSuggestionDocs`).
#[derive(Clone, Copy, Default)]
pub struct Storage {
    pub expand_docs: bool,
    pub size: Option<(f64, f64)>,
}

/// The text around the cursor.
#[derive(Clone, Debug, Default)]
pub struct Cursor {
    pub line: u32,
    pub column: usize,
    /// The line up to the cursor.
    pub leading: Vec<u16>,
    /// The word that ends at the cursor (`getWordUntilPosition`).
    pub word_start: usize,
    pub word: Vec<u16>,
    /// The word touching the cursor (`getWordAtPosition`): its columns and text.
    pub word_at: Option<(usize, usize, Vec<u16>)>,
}

impl Cursor {
    /// Whether typing here opens suggestions by itself: at the end of a word, or after its
    /// first character, and the word is not a number.
    pub fn should_auto_trigger(&self) -> bool {
        let Some((start, end, word)) = &self.word_at else { return false };
        (self.column == *end || self.column == *start + 1) && !is_number_word(word)
    }

    fn before_word(leading: &[u16], word_start: usize) -> &[u16] {
        &leading[..word_start.saturating_sub(1).min(leading.len())]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Manual,
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Widget {
    #[default]
    Hidden,
    Loading,
    Empty,
    Open,
    Frozen,
    Details,
}

impl Widget {
    pub fn name(self) -> &'static str {
        match self {
            Widget::Hidden => "hidden",
            Widget::Loading => "loading",
            Widget::Empty => "empty",
            Widget::Open => "open",
            Widget::Frozen => "frozen",
            Widget::Details => "details",
        }
    }
}

/// How a request was started.
#[derive(Clone, Copy, Debug, Default)]
pub struct Trigger {
    pub auto: bool,
    /// Tab completion: show nothing rather than an empty list.
    pub shy: bool,
    pub retrigger: bool,
    /// `CompletionTriggerKind`.
    pub kind: u32,
    /// From quick suggestions.
    pub quick: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct TriggerContext {
    pub line: u32,
    pub column: usize,
    pub word_start: usize,
}

#[derive(Clone, Debug)]
struct LineContext {
    leading: Vec<u16>,
    word_start: usize,
    word: Vec<u16>,
    delta: i64,
}

/// Which providers' items a retrigger asks for again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reuse {
    /// Ask every provider.
    None,
    /// Keep every provider's items.
    All,
    /// Keep the items of the providers whose lists were complete.
    Complete,
}

/// What the shell must do after the cursor moved or the text changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Nothing,
    /// The session ended.
    Cancel,
    Retrigger { auto: bool, kind: u32, reuse: Reuse },
    /// The list changed; `visible_timer` when the fade-in is to be scheduled.
    Changed { focused: Option<usize>, visible_timer: bool },
}

/// What filtering led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filtered {
    /// Nothing matched an automatic request, which ended the session.
    Cancelled,
    /// Nothing matched: the widget is hidden (Tab completion) or says so.
    Empty { visible_timer: bool },
    /// The list is shown; `focused` is the item, if one took the focus.
    Shown { focused: Option<usize>, visible_timer: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Manual,
    Auto,
    Refilter,
}

/// One editor's suggest session.
#[derive(Default)]
pub struct Session {
    pub options: SessionOptions,
    pub state: State,
    pub auto: bool,
    shy: bool,
    trigger_kind: u32,
    quick: bool,
    request: u32,
    trigger: Option<TriggerContext>,
    line: Option<LineContext>,
    pub widget: Widget,
    items: Vec<Item>,
    /// Indices of `items`, best first.
    pub filtered: Vec<usize>,
    incomplete: bool,
    /// An index into `filtered`.
    pub focused: Option<usize>,
    pub scroll_top: f64,
    pub visible_class: bool,
    pub details_visible: bool,
    pub details_focused: bool,
    /// Whether the status bar offers "Show Less".
    pub details_ctx_visible: bool,
    pub aria_details_visible: bool,
    pub details_loading: bool,
    pub explain: bool,
    pub size: Option<(f64, f64)>,
    pub details_size: Option<(f64, f64)>,
    commit: Vec<u16>,
}

impl Session {
    pub fn new(storage: &Storage) -> Session {
        Session { size: storage.size, ..Session::default() }
    }

    pub fn item(&self, id: usize) -> Option<&Item> {
        self.items.get(id)
    }

    pub fn item_mut(&mut self, id: usize) -> Option<&mut Item> {
        self.items.get_mut(id)
    }

    pub fn items_len(&self) -> usize {
        self.items.len()
    }

    /// The id of the focused item.
    pub fn focused_id(&self) -> Option<usize> {
        self.focused.and_then(|i| self.filtered.get(i)).copied()
    }

    pub fn focused_item(&self) -> Option<&Item> {
        self.focused_id().and_then(|id| self.items.get(id))
    }

    pub fn trigger_context(&self) -> Option<TriggerContext> {
        self.trigger
    }

    pub fn word_until(&self) -> String {
        self.line.as_ref().map_or_else(String::new, |l| String::from_utf16_lossy(&l.word))
    }

    /// Whether the widget takes the list's keys and commands (`open`, `frozen`, `details`).
    pub fn list_visible(&self) -> bool {
        matches!(self.widget, Widget::Open | Widget::Frozen | Widget::Details)
    }

    /// Whether the widget counts as visible to the rest of the editor.
    pub fn visible(&self) -> bool {
        self.list_visible() || (self.widget == Widget::Empty && self.state == State::Manual && !self.shy)
    }

    // -- Starting and ending (`suggestModel.js`) --

    /// Starts a request and returns its number.
    pub fn begin(&mut self, trigger: Trigger, cursor: &Cursor) -> u32 {
        self.cancel(trigger.retrigger);
        self.state = if trigger.auto { State::Auto } else { State::Manual };
        self.auto = trigger.auto;
        self.shy = trigger.shy;
        self.trigger_kind = trigger.kind;
        self.quick = trigger.quick;
        self.trigger =
            Some(TriggerContext { line: cursor.line, column: cursor.column, word_start: cursor.word_start });
        self.request
    }

    /// Whether `request` is still the one to answer.
    pub fn is_current(&self, request: u32) -> bool {
        request == self.request && self.state != State::Idle
    }

    /// The loading message is due; true when it is to be drawn.
    pub fn loading_elapsed(&mut self, request: u32) -> bool {
        if self.is_current(request) && self.widget == Widget::Hidden {
            self.widget = Widget::Loading;
            return true;
        }
        false
    }

    pub fn cancel(&mut self, retrigger: bool) {
        self.request = self.request.wrapping_add(1);
        self.state = State::Idle;
        self.commit.clear();
        if !retrigger {
            self.widget = Widget::Hidden;
            self.visible_class = false;
        }
    }

    /// Forgets the items of the session.
    pub fn clear(&mut self) {
        self.items.clear();
        self.filtered.clear();
        self.incomplete = false;
        self.focused = None;
    }

    /// Takes the collected items and returns their order (`getSuggestionComparator`):
    /// `items[i]` is what `order[i]` of the argument was.
    pub fn set_items(&mut self, mut items: Vec<Item>, incomplete: bool, cursor: &Cursor) -> Vec<usize> {
        for item in &mut items {
            item.place();
            item.score = -100;
            item.word.clear();
            item.matches.clear();
        }
        let infos: Vec<CompletionItemInfo> = items.iter().map(|i| i.info(true)).collect();
        let snippet_order = match self.options.snippet_suggestions.as_str() {
            "top" => 0,
            "bottom" => 2,
            _ => 1,
        };
        let order = initial_sort(&infos, snippet_order);
        let mut taken: Vec<Option<Item>> = items.into_iter().map(Some).collect();
        self.items = order.iter().filter_map(|&i| taken[i].take()).collect();
        self.filtered.clear();
        self.focused = None;
        self.incomplete = incomplete;
        let requested = self.trigger.map_or(cursor.column, |t| t.column);
        self.line = Some(LineContext {
            leading: cursor.leading.clone(),
            word_start: cursor.word_start,
            word: cursor.word.clone(),
            delta: cursor.column as i64 - requested as i64,
        });
        order
    }

    // -- Filtering (`completionModel.js`) --

    /// Filters `source`, or every item, against the line context.
    pub fn refilter(
        &mut self,
        reason: Reason,
        source: Option<Vec<usize>>,
        cursor: &Cursor,
        language: &str,
        memory: &Memory,
        storage: &Storage,
    ) -> Filtered {
        let source = source.unwrap_or_else(|| (0..self.items.len()).collect());
        let distance_active = self.trigger.is_some_and(|t| t.line == cursor.line && t.column == cursor.column);
        let infos: Vec<CompletionItemInfo> =
            source.iter().map(|&id| self.items[id].info(distance_active)).collect();
        let (leading, delta) =
            self.line.as_ref().map_or((Vec::new(), 0), |l| (l.leading.clone(), l.delta));
        let found = filter_items(
            &infos,
            &leading,
            delta,
            cursor.column,
            self.options.filter_graceful,
            self.options.match_on_word_start_only,
            &self.options.snippet_suggestions,
        );
        self.filtered = found
            .into_iter()
            .map(|entry| {
                let id = source[entry.index];
                let item = &mut self.items[id];
                item.score = entry.score.score;
                item.matches = entry.score.matches();
                item.word = entry.word;
                id
            })
            .collect();
        if self.filtered.is_empty() {
            if self.auto {
                self.cancel(false);
                self.clear();
                return Filtered::Cancelled;
            }
            if self.shy {
                self.widget = Widget::Hidden;
                return Filtered::Empty { visible_timer: false };
            }
            self.widget = Widget::Empty;
            return Filtered::Empty { visible_timer: !self.visible_class };
        }
        let index = self.memory_index(language, memory);
        let mut no_focus = false;
        if self.auto {
            no_focus = match self.options.selection_mode.as_str() {
                "never" => true,
                "whenTriggerCharacter" => self.trigger_kind != 1,
                "whenQuickSuggestion" => !(reason == Reason::Refilter || self.quick),
                _ => false,
            };
        }
        self.details_visible = storage.expand_docs;
        self.aria_details_visible = self.details_visible;
        self.widget = Widget::Open;
        if no_focus {
            self.focused = None;
            self.commit.clear();
        } else {
            self.focus_index(index, true, storage);
        }
        Filtered::Shown { focused: if no_focus { None } else { self.focused_id() }, visible_timer: !self.visible_class }
    }

    fn memory_index(&self, language: &str, memory: &Memory) -> usize {
        let items: Vec<&Item> = self.filtered.iter().map(|&id| &self.items[id]).collect();
        memory.select(&items, language, &self.word_until(), &self.options.suggest_selection)
    }

    /// The cursor moved or the text changed while a session runs (`_onNewContext`).
    pub fn new_context(&mut self, cursor: &Cursor, language: &str, memory: &Memory, storage: &Storage) -> Context {
        let Some(trigger) = self.trigger else { return Context::Nothing };
        if self.state == State::Idle {
            return Context::Nothing;
        }
        if cursor.line != trigger.line {
            return self.end();
        }
        if let Some(old) = &self.line {
            if Cursor::before_word(&old.leading, old.word_start) != Cursor::before_word(&cursor.leading, cursor.word_start) {
                return self.end();
            }
        }
        let auto = self.auto;
        if cursor.column < trigger.column {
            if cursor.should_auto_trigger() {
                return Context::Retrigger { auto, kind: 0, reuse: Reuse::None };
            }
            return self.end();
        }
        let new_word = cursor.word_start > trigger.word_start;
        if new_word && cursor.should_auto_trigger() {
            return Context::Retrigger { auto, kind: 0, reuse: Reuse::All };
        }
        if self.incomplete && cursor.should_auto_trigger() {
            return Context::Retrigger { auto, kind: 2, reuse: Reuse::Complete };
        }
        // Refilter against the new line context.
        let previous = self.filtered.clone();
        self.line = Some(LineContext {
            leading: cursor.leading.clone(),
            word_start: cursor.word_start,
            word: cursor.word.clone(),
            delta: cursor.column as i64 - trigger.column as i64,
        });
        let source = (!previous.is_empty()).then(|| previous.clone());
        let outcome = self.refilter(Reason::Refilter, source, cursor, language, memory, storage);
        if self.filtered.is_empty() && self.state != State::Idle {
            if new_word {
                return Context::Retrigger { auto, kind: 0, reuse: Reuse::None };
            }
            if !auto {
                // Freeze: keep showing the previous items.
                if previous.is_empty() || cursor.word_at.is_none() {
                    return self.end();
                }
                let last = previous.len() - 1;
                self.filtered = previous;
                self.widget = Widget::Frozen;
                if self.focused.is_none_or(|i| i > last) {
                    self.focused = Some(last);
                }
            }
        }
        match outcome {
            Filtered::Cancelled => Context::Cancel,
            Filtered::Empty { visible_timer } => Context::Changed { focused: None, visible_timer },
            Filtered::Shown { focused, visible_timer } => Context::Changed { focused, visible_timer },
        }
    }

    fn end(&mut self) -> Context {
        self.cancel(false);
        self.clear();
        Context::Cancel
    }

    // -- Commit characters --

    /// Whether typing `unit` accepts the focused item first.
    pub fn commits_on(&self, unit: u16) -> bool {
        self.state != State::Idle
            && self.widget != Widget::Frozen
            && self.options.accept_on_commit_character
            && self.commit.contains(&unit)
    }

    // -- Focus and navigation --

    /// Focuses the item at `index` of the list; returns its id.
    pub fn focus_index(&mut self, index: usize, reveal: bool, storage: &Storage) -> Option<usize> {
        if self.filtered.is_empty() {
            return None;
        }
        let index = index.min(self.filtered.len() - 1);
        self.focused = Some(index);
        let id = self.filtered[index];
        self.commit = self.items[id].commit_characters.clone();
        if reveal {
            self.reveal(index);
        }
        self.details_visible = storage.expand_docs;
        Some(id)
    }

    fn status_height(&self) -> f64 {
        if self.options.show_status_bar {
            self.options.item_height
        } else {
            0.0
        }
    }

    pub fn list_height(&self) -> f64 {
        let item = self.options.item_height;
        let status = self.status_height();
        let height = self.size.map_or(status + 12.0 * item, |s| s.1);
        let full = status + self.filtered.len() as f64 * item + 2.0;
        item.max(height.min(full) - status)
    }

    fn max_scroll(&self) -> f64 {
        (self.filtered.len() as f64 * self.options.item_height - self.list_height()).max(0.0)
    }

    fn reveal(&mut self, index: usize) {
        let item = self.options.item_height;
        let list = self.list_height();
        let top = index as f64 * item;
        let padding = if index == 0 { 0.0 } else { item * 0.33 };
        if top - padding < self.scroll_top {
            self.scroll_top = (top - padding).max(0.0);
        } else if top + item + padding > self.scroll_top + list {
            self.scroll_top = top + item + padding - list;
        }
        self.scroll_top = self.scroll_top.min(self.max_scroll()).max(0.0);
    }

    /// Moves the focus by one, around the ends; returns the focused id.
    pub fn select(&mut self, delta: i32, storage: &Storage) -> Option<usize> {
        if self.filtered.is_empty() {
            return None;
        }
        if self.widget == Widget::Details && self.details_focused {
            self.details_focused = false;
            self.widget = Widget::Open;
        }
        let count = self.filtered.len() as i64;
        let next = match self.focused {
            None if delta > 0 => 0,
            None => count - 1,
            Some(i) => (i as i64 + delta as i64 + count) % count,
        };
        self.focus_index(next as usize, true, storage)
    }

    /// Moves the focus a page down or up; returns the focused id.
    pub fn select_page(&mut self, delta: i32, storage: &Storage) -> Option<usize> {
        if self.filtered.is_empty() {
            return None;
        }
        let item = self.options.item_height;
        let list = self.list_height();
        let count = self.filtered.len();
        let max_scroll = self.max_scroll();
        loop {
            let focused = self.focused.map_or(-1, |i| i as i64);
            if delta > 0 {
                let page_end = ((self.scroll_top + list) / item).floor() as i64;
                let last = (count as i64 - 1).min(if page_end == 0 { 0 } else { page_end - 1 });
                if focused != last && last > focused {
                    return self.focus_index(last as usize, false, storage);
                }
                let previous = self.scroll_top;
                self.scroll_top = max_scroll.min(self.scroll_top + list);
                if self.scroll_top != previous {
                    self.focused = None;
                    continue;
                }
                return self.focus_index(count - 1, false, storage);
            }
            let first = if self.scroll_top == 0.0 {
                0
            } else {
                (count as i64 - 1).min(((self.scroll_top - 1.0) / item).floor() as i64 + 1)
            };
            if focused != first && focused >= first {
                return self.focus_index(first as usize, false, storage);
            }
            let previous = self.scroll_top;
            self.scroll_top = (self.scroll_top - list).max(0.0);
            if self.scroll_top != previous {
                self.focused = None;
                continue;
            }
            return self.focus_index(0, false, storage);
        }
    }

    /// Focuses the remembered item when none has the focus.
    pub fn focus_remembered(&mut self, language: &str, memory: &Memory, storage: &Storage) -> Option<usize> {
        if self.focused.is_some() || self.filtered.is_empty() {
            return None;
        }
        let index = self.memory_index(language, memory);
        self.focus_index(index, true, storage)
    }

    pub fn toggle_details(&mut self, storage: &mut Storage) {
        if storage.expand_docs {
            storage.expand_docs = false;
            self.details_visible = false;
            self.details_ctx_visible = false;
            if self.widget == Widget::Details {
                self.widget = Widget::Open;
            }
            self.details_focused = false;
        } else if self.list_visible() && self.focused_item().is_some_and(|i| i.can_expand(self.explain)) {
            storage.expand_docs = true;
            self.details_visible = true;
            self.details_ctx_visible = true;
        }
    }

    /// Moves the keyboard between the list and the details; true when the details took it.
    pub fn toggle_focus(&mut self, storage: &mut Storage) -> bool {
        match self.widget {
            Widget::Details => {
                self.widget = Widget::Open;
                self.details_focused = false;
                false
            }
            Widget::Open | Widget::Frozen => {
                self.widget = Widget::Details;
                self.details_focused = true;
                if !storage.expand_docs {
                    self.toggle_details(storage);
                }
                true
            }
            _ => false,
        }
    }

    pub fn reset_size(&mut self, storage: &mut Storage) {
        self.size = None;
        storage.size = None;
    }

    pub fn resize(&mut self, details: bool, width: f64, height: f64, done: bool, storage: &mut Storage) {
        let size = (width.max(220.0), height.max(self.options.item_height * 2.0));
        if details {
            self.details_size = Some(size);
        } else {
            self.size = Some(size);
            if done {
                storage.size = Some(size);
            }
        }
    }

    /// A wheel step over the list, in pixels or (`lines`) rows.
    pub fn wheel(&mut self, delta: f64, lines: bool) {
        let delta = if lines { delta * self.options.item_height } else { delta };
        let max = self.max_scroll();
        self.scroll_top = (self.scroll_top + delta).min(max).max(0.0);
    }
}

impl Session {
    /// Whether Enter takes the focused item (`suggestionMakesTextEdit`).
    pub fn enter_accepts(&self, line: &[u16], column: usize) -> bool {
        match self.options.accept_on_enter.as_str() {
            "off" => false,
            "smart" if self.auto => self.focused_item().is_some_and(|i| i.makes_text_edit(line, column)),
            _ => true,
        }
    }
}

/// Where the widget goes: at the caret, below it unless only above has room.
#[derive(Clone, Copy, Debug, Default)]
pub struct Placement {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub above: bool,
}

/// `root` is the editor's size and `caret` the caret's place in it.
pub fn place_widget(session: &Session, caret: (f64, f64), line_height: f64, root: (f64, f64)) -> Placement {
    let message = matches!(session.widget, Widget::Loading | Widget::Empty);
    let item = session.options.item_height;
    let status = if session.options.show_status_bar && !message { item } else { 0.0 };
    let border = 2.0;
    let mut width = session.size.map_or(430.0, |s| s.0);
    let mut height = session.size.map_or(status + 12.0 * item, |s| s.1);
    if message {
        height = item + border;
        width = width.min(215.0);
    } else {
        let full = status + session.filtered.len() as f64 * item + border;
        height = (item + status + border).max(height.min(full));
    }
    let (anchor_left, anchor_top) = caret;
    let (root_width, root_height) = root;
    let space_below = root_height - (anchor_top + line_height);
    let above = space_below < height && anchor_top > space_below;
    let top = if above { anchor_top - height } else { anchor_top + line_height };
    let top = top.min((root_height - height).max(0.0)).max(0.0);
    let mut left = (anchor_left + 0.5).floor().max(0.0);
    if left + width > root_width {
        left = (root_width - width).max(0.0);
    }
    Placement { left, top, width, height, above }
}

/// Where the details go beside the widget, and the sashes they can be resized by.
#[derive(Clone, Copy, Debug)]
pub struct DetailsPlacement {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub sashes: [bool; 4],
}

/// The height of the details' type and documentation paragraphs in a pane of `width`.
fn details_content_height(detail: &str, documentation: &str, width: f64, line_height: f64) -> f64 {
    let lines = |text: &str| -> f64 {
        let per_line = ((width - 10.0) / 7.0).max(10.0);
        text.split('\n').map(|part| (part.encode_utf16().count() as f64 / per_line).ceil().max(1.0)).sum()
    };
    let mut height = 0.0;
    if !detail.is_empty() {
        height += lines(detail) * line_height + if documentation.is_empty() { 8.0 } else { 16.0 };
    }
    if !documentation.is_empty() {
        height += lines(documentation) * line_height + 8.0;
    }
    height
}

/// `_placeAtAnchor` of the details overlay: east of the widget, else west, else below.
/// `widget` is in editor coordinates, `root` is the editor's place in the page and `body` the
/// page's size; the answer is in editor coordinates.
pub fn place_details(
    session: &Session,
    detail: &str,
    documentation: &str,
    widget: Placement,
    root: (f64, f64),
    body: (f64, f64),
) -> DetailsPlacement {
    let line_height = session.options.item_height;
    let anchor_left = root.0 + widget.left;
    let anchor_top = root.1 + widget.top;
    let anchor_width = widget.width + 2.0;
    let anchor_height = widget.height + 2.0;
    let border_width = 1.0;
    let border_height = 2.0;
    let vertical_padding = 22.0;
    let horizontal_padding = 14.0;
    let size_width = session.details_size.map_or(330.0, |s| s.0);
    let size_height = session
        .details_size
        .map_or_else(|| details_content_height(detail, documentation, 330.0, line_height), |s| s.1);
    #[derive(Clone, Copy)]
    struct Side {
        top: f64,
        left: f64,
        fit: f64,
        max_width: f64,
        max_height_top: f64,
        max_height_bottom: f64,
    }
    let east_width = body.0 - (anchor_left + anchor_width + border_width + horizontal_padding);
    let east = Side {
        top: anchor_top,
        left: -border_width + anchor_left + anchor_width,
        fit: east_width - size_width,
        max_width: east_width,
        max_height_top: body.1 - anchor_top - border_height - vertical_padding,
        max_height_bottom: anchor_top + anchor_height - border_height - vertical_padding,
    };
    let west_width = anchor_left - border_width - horizontal_padding;
    let west = Side {
        top: anchor_top,
        left: horizontal_padding.max(anchor_left - size_width - border_width),
        fit: west_width - size_width,
        max_width: west_width,
        max_height_top: east.max_height_top,
        max_height_bottom: east.max_height_bottom,
    };
    let below = body.1 - anchor_top - anchor_height - vertical_padding;
    let south = Side {
        top: -border_width + anchor_top + anchor_height,
        left: anchor_left,
        fit: below - size_height,
        max_width: anchor_width - border_height,
        max_height_top: below,
        max_height_bottom: below,
    };
    let sides = [east, west, south];
    let chosen = sides.iter().position(|s| s.fit >= 0.0).unwrap_or_else(|| {
        (1..3).fold(0, |best, i| if sides[i].fit > sides[best].fit { i } else { best })
    });
    let side = sides[chosen];
    let south_chosen = chosen == 2;
    let width = side.max_width.min(if size_width == 330.0 && south_chosen { side.max_width } else { size_width });
    let mut height = session
        .details_size
        .map_or_else(|| details_content_height(detail, documentation, width, line_height), |s| s.1);
    height = height.min(side.max_height_top.max(side.max_height_bottom));
    let align_top = height <= side.max_height_top;
    let mut top = side.top;
    if !align_top && height > anchor_height && !south_chosen {
        top = anchor_top + anchor_height - border_height - height;
    }
    let sashes =
        if chosen == 0 { [!align_top, true, align_top, false] } else { [!align_top, false, align_top, true] };
    DetailsPlacement { left: side.left - root.0, top: top - root.1, width, height, sashes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn item(label: &str) -> Item {
        Item {
            label: text(label),
            has_label: true,
            string_label: true,
            line: 1,
            position_column: 3,
            insert: Some(ItemRange { start_line: 1, start_column: 1, end_line: 1, end_column: 3 }),
            replace: Some(ItemRange { start_line: 1, start_column: 1, end_line: 1, end_column: 3 }),
            insert_text: text(label),
            ..Item::default()
        }
    }

    fn cursor(line: &str, column: usize) -> Cursor {
        let leading = text(&line[..column - 1]);
        let start = line[..column - 1].rfind(|c: char| !c.is_alphanumeric()).map_or(1, |i| i + 2);
        let end = line[column - 1..].find(|c: char| !c.is_alphanumeric()).map_or(line.len() + 1, |i| column + i);
        let word_at = (end > start).then(|| (start, end, text(&line[start - 1..end - 1])));
        Cursor { line: 1, column, leading, word_start: start, word: text(&line[start - 1..column - 1]), word_at }
    }

    fn session(labels: &[&str], line: &str, column: usize) -> (Session, Memory, Storage) {
        let storage = Storage::default();
        let memory = Memory::default();
        let mut session = Session::new(&storage);
        session.options = SessionOptions {
            filter_graceful: true,
            snippet_suggestions: "inline".into(),
            suggest_selection: "first".into(),
            item_height: 20.0,
            accept_on_commit_character: true,
            ..SessionOptions::default()
        };
        let at = cursor(line, column);
        session.begin(Trigger::default(), &at);
        session.set_items(labels.iter().map(|l| item(l)).collect(), false, &at);
        session.refilter(Reason::Manual, None, &at, "plaintext", &memory, &storage);
        (session, memory, storage)
    }

    #[test]
    fn a_stale_request_is_not_current() {
        let mut session = Session::default();
        let first = session.begin(Trigger::default(), &cursor("al", 3));
        let second = session.begin(Trigger { retrigger: true, ..Trigger::default() }, &cursor("al", 3));
        assert!(!session.is_current(first));
        assert!(session.is_current(second));
        session.cancel(false);
        assert!(!session.is_current(second));
    }

    #[test]
    fn filtering_focuses_the_first_match_and_selection_wraps() {
        let (mut session, _, storage) = session(&["alpha", "beta", "alphabet"], "al", 3);
        assert_eq!(session.filtered.len(), 2);
        assert_eq!(session.focused, Some(0));
        session.select(-1, &storage);
        assert_eq!(session.focused, Some(1));
        session.select(1, &storage);
        assert_eq!(session.focused, Some(0));
    }

    #[test]
    fn typing_past_every_item_freezes_a_manual_list() {
        let (mut session, memory, storage) = session(&["alpha", "beta"], "al", 3);
        let found = session.new_context(&cursor("alz", 4), "plaintext", &memory, &storage);
        assert!(matches!(found, Context::Changed { .. }));
        assert_eq!(session.widget, Widget::Frozen);
        assert!(!session.commits_on(b'.' as u16));
    }

    #[test]
    fn leaving_the_line_ends_the_session() {
        let (mut session, memory, storage) = session(&["alpha"], "al", 3);
        let mut moved = cursor("al", 3);
        moved.line = 2;
        assert_eq!(session.new_context(&moved, "plaintext", &memory, &storage), Context::Cancel);
        assert_eq!(session.state, State::Idle);
    }

    #[test]
    fn accepting_overwrites_the_typed_word() {
        let mut entry = item("alpha");
        entry.insert = Some(ItemRange { start_line: 1, start_column: 1, end_line: 1, end_column: 3 });
        entry.replace = Some(ItemRange { start_line: 1, start_column: 1, end_line: 1, end_column: 6 });
        entry.place();
        assert_eq!(accept_overwrites(&entry, false, false, 3, 0), (2, 0));
        assert_eq!(accept_overwrites(&entry, true, false, 3, 0), (2, 3));
        assert!(entry.makes_text_edit(&text("al"), 3));
    }

    #[test]
    fn numbers_do_not_open_suggestions() {
        assert!(cursor("al", 3).should_auto_trigger());
        assert!(!cursor("12", 3).should_auto_trigger());
    }
}
