//! One editor's side of the find widget (`findController.js`,
//! `findWidget.js`): its keys, the search and replace histories
//! (`historyNavigator.js`), the history hint and what is read out. The
//! search itself is `find.rs`; the host draws and runs the actions.

/// The entries a history keeps.
const LIMIT: usize = 100;

/// One editor's place in a history that editors share.
#[derive(Clone, Copy, Debug, Default)]
pub struct History {
    position: Option<usize>,
}

impl History {
    /// Puts `value` last.
    pub fn add(&mut self, entries: &mut Vec<String>, value: &str) {
        if value.is_empty() {
            return;
        }
        if entries.last().is_none_or(|last| last != value) {
            entries.retain(|entry| entry != value);
            entries.push(value.to_string());
            if entries.len() > LIMIT {
                entries.drain(..entries.len() - LIMIT);
            }
        }
        self.position = None;
    }

    fn step(&mut self, entries: &[String], back: bool) -> Option<String> {
        let mut position = self.position.unwrap_or(entries.len());
        if back {
            let Some(before) = position.checked_sub(1) else {
                self.position = Some(position);
                return None;
            };
            position = before;
        } else if position < entries.len() {
            position += 1;
        }
        self.position = Some(position);
        entries.get(position).cloned()
    }

    /// The entry before or after the one showing (`value`). `None` when
    /// there is nothing earlier; `""` past the latest.
    pub fn show(&mut self, entries: &mut Vec<String>, value: &str, back: bool) -> Option<String> {
        if !entries.iter().any(|entry| entry == value) {
            self.add(entries, value);
        }
        let mut next = self.step(entries, back);
        if next.as_deref() == Some(value) {
            next = self.step(entries, back);
        }
        match next {
            None if back => None,
            next => Some(next.unwrap_or_default()),
        }
    }
}

/// What of the search state the keys and the view read.
#[derive(Clone, Copy, Debug, Default)]
pub struct Found<'a> {
    pub revealed: bool,
    pub search: &'a str,
    pub replace: &'a str,
    pub matches: usize,
    pub back: bool,
    pub forward: bool,
    pub replace_revealed: bool,
    pub read_only: bool,
}

/// A pressed key and its modifiers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Press<'a> {
    pub key: &'a str,
    pub code: &'a str,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What a find key does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Run(&'static str),
    /// Step through the history of the `find` or `replace` input.
    History { replace: bool, back: bool },
    /// Focus an input, selecting its text or not.
    Input { replace: bool, select: bool },
    /// Focus a toggle or button of the widget.
    Element(&'static str),
    Editor,
    /// Put this in the input: a line break was typed.
    Break { replace: bool, value: String },
    /// Search for what was typed with `findOnType` off.
    Pending,
    AddSelection,
}

fn toggle(key: &str) -> Option<&'static str> {
    match key {
        "c" => Some("toggleFindCaseSensitive"),
        "w" => Some("toggleFindWholeWord"),
        "r" => Some("toggleFindRegex"),
        "l" => Some("toggleFindInSelection"),
        "p" => Some("togglePreserveCase"),
        _ => None,
    }
}

const REPLACE_ONE: &str = "editor.action.replaceOne";
const REPLACE_ALL: &str = "editor.action.replaceAll";
const START_REPLACE: &str = "editor.action.startFindReplaceAction";
const SELECT_ALL: &str = "editor.action.selectAllMatches";

fn next_match(shift: bool) -> &'static str {
    if shift {
        "editor.action.previousMatchFindAction"
    } else {
        "editor.action.nextMatchFindAction"
    }
}

fn next_selection_match(shift: bool) -> &'static str {
    if shift {
        "editor.action.previousSelectionMatchFindAction"
    } else {
        "editor.action.nextSelectionMatchFindAction"
    }
}

/// `value` with a line break over the selection, in UTF-16 offsets.
fn broken(value: &str, start: Option<usize>, end: Option<usize>) -> String {
    let units: Vec<u16> = value.encode_utf16().collect();
    let start = start.unwrap_or(units.len()).min(units.len());
    let end = end.unwrap_or(units.len()).min(units.len());
    let mut out = String::from_utf16_lossy(&units[..start]);
    out.push('\n');
    out.push_str(&String::from_utf16_lossy(&units[end..]));
    out
}

/// The keys of the widget. `target` names what has the focus and
/// `selection` is the input's.
pub fn widget_key(
    press: Press,
    target: &str,
    selection: (Option<usize>, Option<usize>),
    found: Found,
    pending: bool,
    mac: bool,
) -> Option<Act> {
    let Press { key, code, ctrl, meta, alt, shift } = press;
    let modifier = ctrl || meta;
    let lower = key.to_lowercase();
    let in_find = target == "find";
    let in_replace = target == "replace";
    let input = in_find || in_replace;
    let arrow = key == "ArrowUp" || key == "ArrowDown";
    let history = Act::History { replace: in_replace, back: key == "ArrowUp" };
    let value = if in_replace { found.replace } else { found.search };
    let focus = |replace| Some(Act::Input { replace, select: false });
    let element = |name| Some(Act::Element(name));
    if key == "Escape" && !modifier && !alt {
        return Some(Act::Run("closeFindWidget"));
    }
    if alt && !modifier {
        if let Some(id) = toggle(&lower) {
            return Some(Act::Run(id));
        }
        if key == "Enter" && found.revealed {
            return Some(Act::Run(SELECT_ALL));
        }
        if arrow && input {
            return Some(history);
        }
        let order: &[&str] = match target {
            "preserveCase" => &["preserveCase"],
            "matchCase" | "wholeWord" | "isRegex" => &["matchCase", "wholeWord", "isRegex"],
            _ => return None,
        };
        let step = match key {
            "ArrowRight" => 1,
            "ArrowLeft" => -1,
            _ => return None,
        };
        let at = order.iter().position(|&name| name == target).map_or(0, |at| at as i64) + step;
        let toggled = usize::try_from(at).ok().and_then(|at| order.get(at));
        return Some(match toggled {
            Some(&"matchCase") => Act::Element("matchCase"),
            Some(&"wholeWord") => Act::Element("wholeWord"),
            Some(&"isRegex") => Act::Element("isRegex"),
            _ => Act::Input { replace: target == "preserveCase", select: true },
        });
    }
    if modifier && alt && key == "Enter" {
        return Some(Act::Run(REPLACE_ALL));
    }
    if modifier && key == "Enter" && input {
        let value = broken(value, selection.0, selection.1);
        return Some(Act::Break { replace: in_replace, value });
    }
    if modifier && !alt {
        return match lower.as_str() {
            "f" => Some(Act::Run("actions.find")),
            "h" if !mac => Some(Act::Run(START_REPLACE)),
            _ if key == "F3" => Some(Act::Run(next_selection_match(shift))),
            _ if shift && code == "Digit1" => Some(Act::Run(REPLACE_ONE)),
            "d" => Some(Act::AddSelection),
            _ => None,
        };
    }
    if key == "F3" {
        return Some(Act::Run(next_match(shift)));
    }
    if key == "Enter" && input {
        return Some(if in_replace {
            Act::Run(if mac && meta { REPLACE_ALL } else { REPLACE_ONE })
        } else if pending {
            Act::Pending
        } else {
            Act::Run(next_match(shift))
        });
    }
    if arrow && input {
        return (!value.contains('\n')).then_some(history);
    }
    if key != "Tab" {
        return None;
    }
    let replacing = found.replace_revealed && !found.read_only;
    let stepping = !found.search.is_empty() && found.matches > 0;
    match (target, shift) {
        ("find", false) if replacing => focus(true),
        ("find", false) => element("matchCase"),
        ("replace", false) => element("matchCase"),
        ("replace", true) => focus(false),
        ("matchCase", true) if replacing => focus(true),
        ("isRegex", false) if replacing => element("preserveCase"),
        ("preserveCase", false) if stepping && found.back => element("previous"),
        ("preserveCase", false) if stepping && found.forward => element("next"),
        ("preserveCase", false) => element("close"),
        ("close", false) if replacing && !found.search.is_empty() => element("replace"),
        ("close", false) if replacing => Some(Act::Editor),
        _ => None,
    }
}

/// The height of the widget, which the extra space above the text
/// takes (`FindWidget._showViewZone`).
pub fn widget_height(search: &str, replace: &str, replacing: bool) -> f64 {
    let input = |text: &str| 23.0 + 19.0 * (text.split('\n').count().min(5) as f64 - 1.0);
    let replace = if replacing { 4.0 + input(replace) + 2.0 } else { 0.0 };
    4.0 + input(search) + 2.0 + replace + 4.0
}

/// Whether the view scrolls down with the extra space when the widget is revealed
/// (`FindWidget._reveal`): it stays where the widget would cover the selection that the search is
/// seeded from. The places are from the editor's top left.
pub fn reveal_scrolls(start_top: f64, start_left: f64, end_left: f64, widget_left: f64, multiline: bool) -> bool {
    // Monaco compares with the height of a zone that holds the search field alone.
    start_top >= 33.0 || !(multiline || start_left > widget_left || end_left > widget_left)
}

/// A search string that a "find next selection" left unshown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Stale {
    #[default]
    No,
    /// The next state's search string is the stale one.
    Next,
    Search(String),
}

/// What the widget shows beside the search state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub hides_search: bool,
    pub find_hint: bool,
    pub replace_hint: bool,
}

/// What is read out about the matches, and the line to read after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub text: String,
    pub line: Option<i64>,
}

#[derive(Default)]
pub struct FindUi {
    pub history: History,
    pub replace_history: History,
    hint: (bool, bool),
    last: Option<(String, String)>,
    stale: Stale,
    announced: String,
    recorded: Option<(String, String)>,
}

impl FindUi {
    /// An input got or lost the focus; it hints at a history it has.
    pub fn focus(&mut self, replace: bool, focused: bool, has_history: bool) {
        let hint = if replace { &mut self.hint.1 } else { &mut self.hint.0 };
        if !focused {
            *hint = false;
        } else if has_history {
            *hint = true;
        }
    }

    pub fn drop_find_hint(&mut self) {
        self.hint.0 = false;
    }

    pub fn leave_search_unshown(&mut self) {
        self.stale = Stale::Next;
    }

    /// The widget is drawn for this state. `typing` is false while the
    /// quick input covers the widget.
    pub fn show(
        &mut self,
        search: &str,
        replace: &str,
        typing: bool,
        has_history: bool,
        has_replace_history: bool,
    ) -> Shown {
        let changed = |last: Option<&String>, now: &str| last.is_none_or(|last| last != now);
        let last = self.last.as_ref();
        if typing && has_history && !search.is_empty() && changed(last.map(|l| &l.0), search) {
            self.hint.0 = true;
        }
        if typing && has_replace_history && !replace.is_empty() && changed(last.map(|l| &l.1), replace)
        {
            self.hint.1 = true;
        }
        self.last = Some((search.to_string(), replace.to_string()));
        match &self.stale {
            Stale::Next => self.stale = Stale::Search(search.to_string()),
            Stale::Search(stale) if stale != search => self.stale = Stale::No,
            _ => {}
        }
        let hides_search = self.stale != Stale::No;
        Shown {
            hides_search,
            find_hint: self.hint.0 && !hides_search,
            replace_hint: self.hint.1,
        }
    }

    /// What to read out, once for each change.
    pub fn announce(
        &mut self,
        found: Found,
        position: usize,
        current: Option<[i64; 4]>,
    ) -> Option<Announcement> {
        if !found.revealed {
            return None;
        }
        let key = format!("{}|{position}|{}|{current:?}", found.search, found.matches);
        if key == self.announced {
            return None;
        }
        self.announced = key;
        if found.search.is_empty() {
            return None;
        }
        if found.matches == 0 {
            return Some(Announcement { text: "No results found".to_string(), line: None });
        }
        Some(Announcement {
            text: format!("{position} of {}", found.matches),
            line: current.map(|current| current[0]),
        })
    }

    /// Whether these strings are new, to be put in the histories soon.
    pub fn changed(&mut self, search: &str, replace: &str) -> bool {
        let now = (search.to_string(), replace.to_string());
        if self.recorded.as_ref() == Some(&now) {
            return false;
        }
        self.recorded = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &str) -> Press<'_> {
        Press { key, ..Press::default() }
    }

    #[test]
    fn the_history_steps_back_and_forward() {
        let mut entries = Vec::new();
        let mut history = History::default();
        history.add(&mut entries, "a");
        history.add(&mut entries, "b");
        assert_eq!(history.show(&mut entries, "b", true).as_deref(), Some("a"));
        assert_eq!(history.show(&mut entries, "a", true), None);
        assert_eq!(history.show(&mut entries, "a", false).as_deref(), Some("b"));
        assert_eq!(history.show(&mut entries, "b", false).as_deref(), Some(""));
        history.add(&mut entries, "a");
        assert_eq!(entries, ["b", "a"]);
    }

    #[test]
    fn keys_in_the_widget() {
        let found = Found { revealed: true, search: "ab", replace_revealed: true, ..Found::default() };
        let key = |p, target: &str| widget_key(p, target, (Some(1), Some(1)), found, false, false);
        assert_eq!(key(press("Tab"), "find"), Some(Act::Input { replace: true, select: false }));
        let mut enter = press("Enter");
        enter.ctrl = true;
        assert_eq!(
            key(enter, "find"),
            Some(Act::Break { replace: false, value: "a\nb".to_string() }),
        );
        let mut left = press("ArrowLeft");
        left.alt = true;
        assert_eq!(key(left, "wholeWord"), Some(Act::Element("matchCase")));
        assert_eq!(key(left, "matchCase"), Some(Act::Input { replace: false, select: true }));
    }

    #[test]
    fn the_widget_hints_and_announces_once() {
        let mut ui = FindUi::default();
        assert!(ui.show("a", "", true, true, false).find_hint);
        ui.leave_search_unshown();
        assert!(ui.show("b", "", true, true, false).hides_search);
        assert!(!ui.show("c", "", true, true, false).hides_search);
        let found = Found { revealed: true, search: "a", matches: 2, ..Found::default() };
        let first = ui.announce(found, 1, Some([4, 1, 4, 2])).unwrap();
        assert_eq!((first.text.as_str(), first.line), ("1 of 2", Some(4)));
        assert_eq!(ui.announce(found, 1, Some([4, 1, 4, 2])), None);
        assert!(ui.changed("a", "") && !ui.changed("a", ""));
        assert_eq!(widget_height("a\nb", "", false), 52.0);
    }
}
