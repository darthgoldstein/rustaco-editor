//! The editor's own keybindings, around the ones the features and the
//! registered commands take: the post-edit widget's, the folding
//! shortcuts, and the defaults a key has when nothing else claimed it.

/// A key press: `KeyboardEvent`'s fields.
#[derive(Debug, Clone, Copy, Default)]
pub struct Key<'a> {
    pub key: &'a str,
    pub code: &'a str,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Key<'_> {
    /// Either modifier that stands for `CtrlCmd`.
    fn command(&self) -> bool {
        self.ctrl || self.meta
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Platform {
    pub mac: bool,
    pub linux: bool,
}

/// What a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Not the editor's key.
    Pass,
    /// Handled with nothing to do.
    Taken,
    Trigger(&'static str),
    /// A cursor movement, selecting with it or not.
    Move(&'static str, bool),
    /// Format the document, if the model can be formatted.
    Format,
    Undo,
    Redo,
    Enter,
    Tab,
    Outdent,
    DeleteLeft,
    DeleteRight,
    Escape,
    /// The paste or drop options list, or the widget's dismissal.
    ShowPostEdit,
    ClearPostEdit,
}

/// The keys the editor reads outside the keybinding service (`keybindings`).
pub struct Keymap;

impl Keymap {
    /// The post-paste or post-drop widget's keys, which come first.
    pub fn post_edit(key: Key<'_>) -> Act {
        if key.command() && !key.shift && !key.alt && key.code == "Period" {
            Act::ShowPostEdit
        } else if key.key == "Escape" && !key.command() && !key.alt {
            Act::ClearPostEdit
        } else {
            Act::Pass
        }
    }

    /// The fold shortcuts.
    pub fn fold_keys(key: Key<'_>, platform: Platform) -> Act {
        let modifiers = if platform.mac { key.alt && !key.shift } else { key.shift && !key.alt };
        match key.code {
            "BracketLeft" if key.command() && modifiers => Act::Trigger("editor.fold"),
            "BracketRight" if key.command() && modifiers => Act::Trigger("editor.unfold"),
            _ => Act::Pass,
        }
    }

    /// `F2` and `F7`, which come before the widgets' own keys.
    /// `occurrences` is whether word highlights are showing.
    pub fn function_keys(key: Key<'_>, occurrences: bool) -> Act {
        let command = key.command();
        if key.code == "F2" && !key.alt {
            if command && key.shift {
                return Act::Trigger("editor.action.linkedEditing");
            }
            if !command && !key.shift {
                return Act::Trigger("editor.action.rename");
            }
        }
        if key.code == "F7" && !command && !key.alt && occurrences {
            return Act::Trigger(if key.shift {
                "editor.action.wordHighlight.prev"
            } else {
                "editor.action.wordHighlight.next"
            });
        }
        Act::Pass
    }

    /// A key no command, feature or widget claimed.
    pub fn default_key(key: Key<'_>, platform: Platform) -> Act {
        let command = key.command();
        let shift = key.shift;
        if platform.linux && command && shift && !key.alt && key.code == "KeyI" {
            return Act::Format;
        }
        if command && !key.alt {
            return match key.key.to_lowercase().as_str() {
                "z" if shift => Act::Redo,
                "z" => Act::Undo,
                "y" => Act::Redo,
                "a" => Act::Move("editor.action.selectAll", false),
                "home" => Act::Move("cursorTop", shift),
                "end" => Act::Move("cursorBottom", shift),
                "arrowleft" if shift => Act::Trigger("cursorWordStartLeftSelect"),
                "arrowleft" => Act::Trigger("cursorWordStartLeft"),
                "arrowright" if shift => Act::Trigger("cursorWordEndRightSelect"),
                "arrowright" => Act::Trigger("cursorWordEndRight"),
                "arrowup" => Act::Trigger("editor.action.moveLinesUpAction"),
                "arrowdown" => Act::Trigger("editor.action.moveLinesDownAction"),
                "/" => Act::Trigger("editor.action.commentLine"),
                "d" => Act::Trigger("editor.action.addSelectionToNextFindMatch"),
                // The clipboard events handle x, c and v.
                _ => Act::Pass,
            };
        }
        if !platform.linux && key.alt && !command && shift && key.code == "KeyF" {
            return Act::Format;
        }
        if key.alt && !command {
            return match key.key {
                "ArrowUp" => Act::Trigger("editor.action.moveLinesUpAction"),
                "ArrowDown" => Act::Trigger("editor.action.moveLinesDownAction"),
                "ArrowLeft" => Act::Trigger("cursorWordStartLeft"),
                "ArrowRight" => Act::Trigger("cursorWordEndRight"),
                _ => Act::Pass,
            };
        }
        match key.key {
            "ArrowLeft" => Act::Move("cursorLeft", shift),
            "ArrowRight" => Act::Move("cursorRight", shift),
            "ArrowUp" => Act::Move("cursorUp", shift),
            "ArrowDown" => Act::Move("cursorDown", shift),
            "Home" => Act::Move("cursorHome", shift),
            "End" => Act::Move("cursorEnd", shift),
            "Enter" => Act::Enter,
            "Tab" if shift => Act::Outdent,
            "Tab" => Act::Tab,
            "Backspace" => Act::DeleteLeft,
            "Delete" => Act::DeleteRight,
            "PageUp" if shift => Act::Trigger("cursorPageUpSelect"),
            "PageUp" => Act::Trigger("cursorPageUp"),
            "PageDown" if shift => Act::Trigger("cursorPageDownSelect"),
            "PageDown" => Act::Trigger("cursorPageDown"),
            "Escape" => Act::Escape,
            _ => Act::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press<'a>(key: &'a str, code: &'a str, ctrl: bool, shift: bool) -> Key<'a> {
        Key { key, code, ctrl, shift, ..Default::default() }
    }

    #[test]
    fn defaults() {
        let linux = Platform { mac: false, linux: true };
        let other = Platform::default();
        assert_eq!(Keymap::default_key(press("Z", "KeyZ", true, true), linux), Act::Redo);
        assert_eq!(Keymap::default_key(press("I", "KeyI", true, true), linux), Act::Format);
        assert_eq!(Keymap::default_key(press("I", "KeyI", true, true), other), Act::Pass);
        assert_eq!(Keymap::default_key(press("v", "KeyV", true, false), linux), Act::Pass);
        assert_eq!(
            Keymap::default_key(press("ArrowUp", "ArrowUp", false, true), linux),
            Act::Move("cursorUp", true),
        );
        assert_eq!(Keymap::default_key(press("Tab", "Tab", false, true), linux), Act::Outdent);
        assert_eq!(
            Keymap::function_keys(press("F7", "F7", false, false), false),
            Act::Pass
        );
        assert_eq!(
            Keymap::post_edit(press(".", "Period", true, false)),
            Act::ShowPostEdit
        );
    }
}
