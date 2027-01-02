//! One editor's parameter hints and inlay hints controllers
//! (`parameterHintsModel.js`, `parameterHintsWidget.js`,
//! `inlayHintsController.js`). The host keeps the providers and their
//! results, the timers, the decorations and the widget's place.

use crate::hints::{inlay_fixed_lengths, merge_trigger_context};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Default,
    Pending,
    Active,
}

/// Which signature help a new request is told is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Earlier {
    None,
    Active,
    /// The one showing when the running request started.
    Previous,
}

/// A request to make, once the delayer fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// The trigger context used, by its place among those queued.
    pub context: usize,
    pub retrigger: bool,
    pub earlier: Earlier,
}

/// What a change of hints does to the widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Nothing,
    /// Show it, fading in after a moment.
    Show,
    Redraw,
    Hide,
}

#[derive(Default)]
pub struct ParameterHints {
    pub state: State,
    queued: Vec<i64>,
    latest: u32,
    delaying: bool,
    trigger_chars: Vec<u16>,
    retrigger_chars: Vec<u16>,
    pub trigger_on_type: bool,
    pub visible: bool,
    pub show_class: bool,
    announced: Option<String>,
}

impl ParameterHints {
    pub fn new() -> ParameterHints {
        ParameterHints { trigger_on_type: true, ..ParameterHints::default() }
    }

    /// The providers' characters. A trigger character retriggers too.
    pub fn set_characters(&mut self, trigger: Vec<u16>, retrigger: Vec<u16>) {
        self.retrigger_chars = retrigger;
        self.retrigger_chars.extend_from_slice(&trigger);
        self.trigger_chars = trigger;
    }

    pub fn is_triggered(&self) -> bool {
        self.state != State::Default || self.delaying
    }

    /// Queues a trigger; the delayer runs the latest.
    pub fn trigger(&mut self, kind: i64) -> u32 {
        self.latest += 1;
        self.queued.push(kind);
        self.delaying = true;
        self.latest
    }

    /// The delayer fired: what is asked, if anything is queued.
    pub fn request(&mut self) -> Option<Request> {
        let retrigger = self.state != State::Default;
        let earlier = match self.state {
            State::Active => Earlier::Active,
            State::Pending => Earlier::Previous,
            State::Default => Earlier::None,
        };
        self.cancel();
        let mut context = 0;
        for (index, &kind) in self.queued.iter().enumerate().skip(1) {
            if merge_trigger_context(self.queued[context], kind) {
                context = index;
            }
        }
        let any = !std::mem::take(&mut self.queued).is_empty();
        if !any {
            return None;
        }
        self.state = State::Pending;
        Some(Request { context, retrigger, earlier })
    }

    pub fn is_current(&self, request: u32) -> bool {
        self.latest == request
    }

    pub fn failed(&mut self, request: u32) {
        if self.is_current(request) {
            self.state = State::Default;
        }
    }

    pub fn activate(&mut self) {
        self.state = State::Active;
    }

    pub fn cancel(&mut self) {
        self.state = State::Default;
        self.delaying = false;
    }

    /// `onChangedHints`.
    pub fn changed(&mut self, has_hints: bool) -> Change {
        match (has_hints, self.visible) {
            (true, false) => {
                self.visible = true;
                self.show_class = false;
                Change::Show
            }
            (true, true) => Change::Redraw,
            (false, true) => {
                self.visible = false;
                self.show_class = false;
                self.announced = None;
                Change::Hide
            }
            (false, false) => Change::Nothing,
        }
    }

    /// Whether a label is to be read out.
    pub fn announces(&mut self, label: &str) -> bool {
        if label.is_empty() || self.announced.as_deref() == Some(label) {
            return false;
        }
        self.announced = Some(label.to_string());
        true
    }

    /// Whether typing this last character asks for hints.
    pub fn typed(&self, last: u16) -> bool {
        self.trigger_on_type
            && (self.trigger_chars.contains(&last)
                || (self.is_triggered() && self.retrigger_chars.contains(&last)))
    }

}

/// An inlay hint decoration on the cursor's line.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub item: usize,
    pub start_column: i64,
    pub whitespace: bool,
    pub length: i64,
}

/// While typing, the hints before the cursor keep their lengths, so
/// that it does not jump: `(item, length)` for the new `items`, each a
/// `(line, end column)`, given what the line shows.
pub fn kept_lengths(
    line: i64,
    column: i64,
    shown: &[Shown],
    items: &[(i64, i64)],
) -> Vec<(usize, i64)> {
    let mut lengths: Vec<(usize, i64)> = Vec::new();
    for part in shown.iter().filter(|p| p.start_column <= column && !p.whitespace) {
        match lengths.iter_mut().find(|(item, _)| *item == part.item) {
            Some((_, length)) => *length += part.length,
            None => lengths.push((part.item, part.length)),
        }
    }
    let eligible: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, (l, end))| *l == line && *end <= column)
        .map(|(index, _)| index)
        .collect();
    let old: Vec<i64> = lengths.into_iter().map(|(_, length)| length).collect();
    let matched = inlay_fixed_lengths(&old, eligible.len());
    eligible.into_iter().zip(matched).collect()
}

/// Whether hints are shown, by the `inlayHints.enabled` option and the
/// Ctrl+Alt that the `…UnlessPressed` values watch.
pub fn visible_mode(enabled: &str, alt: bool, ctrl: bool, shift: bool, meta: bool) -> bool {
    let pressed = alt && ctrl && !(shift || meta);
    match enabled {
        "onUnlessPressed" => !pressed,
        "offUnlessPressed" => pressed,
        _ => true,
    }
}

/// What a mouse up on a hint's part does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Nothing,
    /// Go to the part's location.
    Location,
    Command,
    /// A double click inserts the hint's edits.
    Edits,
}

/// `detail` counts the clicks; `link` says the mouse went down with
/// the trigger modifier on a part of this line.
pub fn gesture(detail: u32, link: bool, has_location: bool, has_command: bool) -> Gesture {
    match detail {
        2 => Gesture::Edits,
        _ if link && has_location => Gesture::Location,
        _ if link && has_command => Gesture::Command,
        _ => Gesture::Nothing,
    }
}

/// The context menu of a part with a location: label, command, the
/// kind of navigation and whether it peeks.
pub const MENU: [(&str, &str, &str, bool); 10] = [
    ("Go to Definition", "editor.action.revealDefinition", "definition", false),
    ("Go to Declaration", "editor.action.revealDeclaration", "declaration", false),
    ("Go to Type Definition", "editor.action.goToTypeDefinition", "typeDefinition", false),
    ("Go to Implementations", "editor.action.goToImplementation", "implementation", false),
    ("Go to References", "editor.action.goToReferences", "references", false),
    ("Peek Definition", "editor.action.peekDefinition", "definition", true),
    ("Peek Declaration", "editor.action.peekDeclaration", "declaration", true),
    ("Peek Type Definition", "editor.action.peekTypeDefinition", "typeDefinition", true),
    ("Peek Implementations", "editor.action.peekImplementation", "implementation", true),
    ("Peek References", "editor.action.referenceSearch.trigger", "references", true),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retrigger_keeps_the_invoking_context() {
        let mut hints = ParameterHints::new();
        hints.trigger(1);
        let latest = hints.trigger(3);
        assert!(hints.is_triggered() && hints.is_current(latest));
        let request = hints.request().unwrap();
        assert_eq!(request.earlier, Earlier::None);
        assert!(!request.retrigger);
        hints.activate();
        hints.trigger(3);
        assert_eq!(hints.request().unwrap().earlier, Earlier::Active);
        hints.trigger(3);
        assert_eq!(hints.request().unwrap().earlier, Earlier::Previous);
        assert_eq!(hints.request(), None);
    }

    #[test]
    fn characters_show_and_announce() {
        let mut hints = ParameterHints::new();
        hints.set_characters(vec![b'(' as u16], vec![b')' as u16]);
        assert!(hints.typed(b'(' as u16) && !hints.typed(b')' as u16));
        hints.trigger(1);
        assert!(hints.typed(b')' as u16));
        assert_eq!(hints.changed(true), Change::Show);
        assert!(hints.announces("a") && !hints.announces("a"));
    }

    #[test]
    fn hints_before_the_cursor_keep_their_lengths() {
        let shown = [
            Shown { item: 0, start_column: 3, whitespace: false, length: 2 },
            Shown { item: 0, start_column: 3, whitespace: false, length: 3 },
            Shown { item: 1, start_column: 20, whitespace: false, length: 9 },
        ];
        assert_eq!(kept_lengths(1, 10, &shown, &[(1, 5), (1, 30), (2, 5)]), vec![(0, 5)]);
        assert!(visible_mode("offUnlessPressed", true, true, false, false));
        assert!(!visible_mode("onUnlessPressed", true, true, false, false));
    }
}
