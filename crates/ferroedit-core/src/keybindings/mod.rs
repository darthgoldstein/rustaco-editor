//! Monaco's keybinding service: its default keybindings, the rules a page adds, which command
//! a key press runs (`KeybindingResolver`), and the key pairs under way
//! (`AbstractKeybindingService`).
//!
//! A chord is one press: its key code, with 0x100 for Ctrl, 0x200 for Shift, 0x400 for Alt
//! and 0x800 for Meta. A keybinding is one chord, or two.

use serde_json::Value;

mod table;
pub mod when;

use when::Expr;

const CTRL: u16 = 0x100;
const SHIFT: u16 = 0x200;
const ALT: u16 = 0x400;
const META: u16 = 0x800;

/// A key pair is given up this long after its first key.
const CHORD_MILLIS: f64 = 5000.0;

/// A default keybinding as `table` lists it.
pub struct Binding {
    pub chords: &'static [u16],
    pub command: &'static str,
    pub args: Option<&'static str>,
    pub when: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    Mac,
    Windows,
}

/// The chords of a keybinding number (`decodeKeybinding`): KeyMod bits and a key code, two of
/// them in the halves for a `KeyMod.chord`.
pub fn decode(keybinding: u32, os: Os) -> Vec<u16> {
    let chord = |bits: u32| {
        let (ctrl_cmd, win_ctrl) = (bits & 2048 != 0, bits & 256 != 0);
        let (ctrl, meta) = if os == Os::Mac { (win_ctrl, ctrl_cmd) } else { (ctrl_cmd, win_ctrl) };
        (bits & 255) as u16
            | if ctrl { CTRL } else { 0 }
            | if bits & 1024 != 0 { SHIFT } else { 0 }
            | if bits & 512 != 0 { ALT } else { 0 }
            | if meta { META } else { 0 }
    };
    let (first, second) = (keybinding & 0xffff, keybinding >> 16);
    match (keybinding, second) {
        (0, _) => Vec::new(),
        (_, 0) => vec![chord(first)],
        _ => vec![chord(first), chord(second)],
    }
}

/// The chord a key press is, or `None` for a modifier by itself or a key the input method
/// has (`code` is Monaco's key code; `modifiers`, its 0x100 bits).
pub fn pressed(code: u8, modifiers: u16) -> Option<u16> {
    // Unknown, Shift, Ctrl, Alt, Meta; and 114, a key in composition.
    (!matches!(code, 0 | 4 | 5 | 6 | 57 | 114)).then(|| u16::from(code) | (modifiers & 0xf00))
}

#[derive(Debug, Clone)]
struct Rule {
    id: u32,
    chords: Vec<u16>,
    /// Empty for a rule that only takes a key from the rules before it.
    command: String,
    args: Option<&'static str>,
    when: Option<Expr>,
    default: bool,
}

impl Rule {
    fn applies(&self, get: &dyn Fn(&str) -> Value) -> bool {
        self.when.as_ref().is_none_or(|when| when.holds(get))
    }

    /// Whether the removal `-command` rule `removal` takes this one away.
    fn removed_by(&self, removal: &Rule) -> bool {
        self.default
            && removal.command.strip_prefix('-') == Some(self.command.as_str())
            && removal.chords.iter().enumerate().all(|(i, c)| self.chords.get(i) == Some(c))
            && match &removal.when {
                None | Some(Expr::True) => true,
                Some(removal) => self.when.as_ref().is_some_and(|when| when.implies(removal)),
            }
    }
}

/// What a key press does.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    /// Not a press that keybindings read.
    Ignored,
    /// Nothing is bound to it. `removed` says that a removal took a default away.
    Unbound { removed: bool },
    /// The first key of a pair.
    MoreChords,
    /// A second key that completes no pair: the key is spent.
    NotACommand,
    /// `default` is false for a page's rule; `command` is empty for one that binds nothing.
    /// `paired` says that the press was the second of a pair.
    Run { command: &'a str, args: Option<&'a str>, id: u32, default: bool, paired: bool },
}

#[derive(Debug)]
pub struct Service {
    os: Os,
    defaults: Vec<Rule>,
    added: Vec<Rule>,
    next_id: u32,
    /// The first key of the pair under way, and when it was pressed.
    pending: Option<(u16, f64)>,
}

impl Service {
    pub fn new(os: Os) -> Self {
        let table = match os {
            Os::Linux => table::LINUX,
            Os::Mac => table::MAC,
            Os::Windows => table::WINDOWS,
        };
        let defaults = table
            .iter()
            .map(|entry| Rule {
                id: 0,
                chords: entry.chords.to_vec(),
                command: entry.command.to_string(),
                args: entry.args,
                when: entry.when.and_then(when::parse),
                default: true,
            })
            .collect();
        Service { os, defaults, added: Vec::new(), next_id: 1, pending: None }
    }

    /// Adds a page's rule, which comes before every default and earlier rule; returns its id.
    pub fn add(&mut self, keybinding: u32, command: &str, when: Option<&str>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.added.push(Rule {
            id,
            chords: decode(keybinding, self.os),
            command: command.to_string(),
            args: None,
            when: when.and_then(when::parse),
            default: false,
        });
        id
    }

    pub fn clear_added(&mut self) {
        self.added.clear();
    }

    pub fn chord_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn leave_chord(&mut self) {
        self.pending = None;
    }

    /// Gives up a pair whose first key is old, or whose window lost the focus.
    pub fn expire(&mut self, now: f64, focused: bool) {
        if self.pending.is_some_and(|(_, since)| !focused || now - since > CHORD_MILLIS) {
            self.pending = None;
        }
    }

    /// What the press of `chord` does now (`_doDispatch`).
    pub fn dispatch(&mut self, chord: u16, now: f64, get: &dyn Fn(&str) -> Value) -> Outcome<'_> {
        let first = self.pending.map(|(first, _)| first);
        let presses: Vec<u16> = first.into_iter().chain([chord]).collect();
        let removals: Vec<&Rule> =
            self.added.iter().filter(|rule| rule.command.starts_with('-')).collect();
        let mut removed = false;
        // The last rule that holds wins.
        let found = self
            .added
            .iter()
            .rev()
            .chain(self.defaults.iter().rev())
            .filter(|rule| !rule.command.starts_with('-'))
            .filter(|rule| rule.chords.len() >= presses.len() && rule.chords.starts_with(&presses))
            .find(|rule| {
                if !rule.applies(get) {
                    return false;
                }
                let gone = removals.iter().any(|removal| rule.removed_by(removal));
                removed |= gone;
                !gone
            });
        let chording = first.is_some();
        match found {
            None => {
                self.pending = None;
                if chording {
                    Outcome::NotACommand
                } else {
                    Outcome::Unbound { removed }
                }
            }
            Some(rule) if rule.chords.len() > presses.len() => {
                self.pending = Some((chord, now));
                Outcome::MoreChords
            }
            Some(rule) if rule.command.is_empty() && chording => {
                self.pending = None;
                Outcome::NotACommand
            }
            Some(rule) => {
                self.pending = None;
                Outcome::Run {
                    command: &rule.command,
                    args: rule.args,
                    id: rule.id,
                    default: rule.default,
                    paired: chording,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn editor(key: &str) -> Value {
        match key {
            "editorTextFocus" | "textInputFocus" | "foldingEnabled" => json!(true),
            _ => Value::Null,
        }
    }

    const K: u16 = 41 | CTRL;

    #[test]
    fn key_pairs() {
        let mut service = Service::new(Os::Linux);
        assert_eq!(service.dispatch(K, 0.0, &editor), Outcome::MoreChords);
        let run = service.dispatch(21 | CTRL, 1.0, &editor);
        assert!(matches!(run, Outcome::Run { command: "editor.foldAll", default: true, .. }));
        assert_eq!(service.dispatch(K, 2.0, &editor), Outcome::MoreChords);
        assert_eq!(service.dispatch(47, 3.0, &editor), Outcome::NotACommand);
        assert!(!service.chord_pending());
        service.dispatch(K, 10.0, &editor);
        service.expire(5009.0, true);
        assert!(service.chord_pending());
        service.expire(5011.0, true);
        assert!(!service.chord_pending());
    }

    #[test]
    fn added_rules_come_first() {
        let mut service = Service::new(Os::Linux);
        let f9 = decode(67, Os::Linux)[0];
        let id = service.add(67, "mine", None);
        assert!(matches!(
            service.dispatch(f9, 0.0, &editor),
            Outcome::Run { command: "mine", default: false, id: found, .. } if found == id
        ));
        service.add(67, "other", Some("never"));
        assert!(matches!(service.dispatch(f9, 0.0, &editor), Outcome::Run { command: "mine", .. }));
        // `KeyMod.chord(CtrlCmd | KeyK, CtrlCmd | KeyO)`.
        let pair = (2048 | 41) | ((2048 | 45) << 16);
        service.add(pair, "paired", Some("editorTextFocus"));
        service.dispatch(K, 0.0, &editor);
        assert!(matches!(
            service.dispatch(45 | CTRL, 0.0, &editor),
            Outcome::Run { command: "paired", .. }
        ));
    }

    #[test]
    fn removed_defaults() {
        let mut service = Service::new(Os::Linux);
        let enter = 3;
        assert!(matches!(service.dispatch(2, 0.0, &editor), Outcome::Run { command: "tab", .. }));
        service.add(2, "-tab", None);
        assert_eq!(service.dispatch(2, 0.0, &editor), Outcome::Unbound { removed: true });
        assert_eq!(service.dispatch(enter | META, 0.0, &editor), Outcome::Unbound { removed: false });
    }

    #[test]
    fn modifiers_of_a_keybinding_follow_the_platform() {
        assert_eq!(decode(2048 | 41, Os::Mac), [41 | META]);
        assert_eq!(decode(256 | 41, Os::Mac), [41 | CTRL]);
        assert_eq!(decode(256 | 41, Os::Windows), [41 | META]);
        assert_eq!(pressed(4, SHIFT), None);
        assert_eq!(pressed(41, CTRL), Some(K));
    }
}
