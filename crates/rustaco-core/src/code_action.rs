//! Code actions (`editor/contrib/codeAction`): the computation Monaco
//! puts in `common/types.js` (`HierarchicalKind` filtering,
//! `CodeActionCommandArgs`), `browser/codeAction.js` (`getCodeActions`
//! filtering, the preferred/diagnostics/AI comparator, documentation
//! choice), `browser/codeActionMenu.js` (grouping into menu items),
//! `browser/codeActionModel.js` (the lightbulb oracle's
//! whitespace rule, the nearby-quick-fix merge), `browser/
//! lightBulbWidget.js` (`computeLightBulbInfo` and the placement
//! arithmetic), `browser/codeActionController.js` (auto-apply
//! decisions) and `browser/codeActionKeybindingResolver.js`.
//!
//! Provider collection, timers and applying edits/commands are the
//! shell's glue, as with hover and suggest; the lightbulb, menu and
//! message DOM are the wasm view's (`code_action_widget.rs`).

use serde_json::{json, Value};

/// `HierarchicalKind` (`base/common/hierarchicalKind.js`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HierarchicalKind(pub String);

impl HierarchicalKind {
    pub fn new(value: &str) -> HierarchicalKind {
        HierarchicalKind(value.to_string())
    }
    pub fn empty() -> HierarchicalKind {
        HierarchicalKind(String::new())
    }
    pub fn none() -> HierarchicalKind {
        HierarchicalKind("@@none@@".to_string())
    }
    pub fn equals(&self, other: &HierarchicalKind) -> bool {
        self.0 == other.0
    }
    pub fn contains(&self, other: &HierarchicalKind) -> bool {
        self.equals(other)
            || self.0.is_empty()
            || other.0.starts_with(&format!("{}.", self.0))
    }
    pub fn intersects(&self, other: &HierarchicalKind) -> bool {
        self.contains(other) || other.contains(self)
    }
    pub fn append(&self, parts: &[&str]) -> HierarchicalKind {
        let mut all: Vec<&str> = Vec::new();
        if !self.0.is_empty() {
            all.push(&self.0);
        }
        all.extend_from_slice(parts);
        HierarchicalKind(all.join("."))
    }
}

/// The `CodeActionKind` values (`common/types.js`).
pub mod kind {
    pub const QUICK_FIX: &str = "quickfix";
    pub const REFACTOR: &str = "refactor";
    pub const REFACTOR_EXTRACT: &str = "refactor.extract";
    pub const REFACTOR_INLINE: &str = "refactor.inline";
    pub const REFACTOR_MOVE: &str = "refactor.move";
    pub const REFACTOR_REWRITE: &str = "refactor.rewrite";
    pub const NOTEBOOK: &str = "notebook";
    pub const SOURCE: &str = "source";
    pub const SOURCE_ORGANIZE_IMPORTS: &str = "source.organizeImports";
    pub const SOURCE_FIX_ALL: &str = "source.fixAll";
    pub const SURROUND_WITH: &str = "refactor.surround";
}

/// `CodeActionTriggerType` (`languages`).
pub const TRIGGER_INVOKE: i64 = 1;
pub const TRIGGER_AUTO: i64 = 2;

/// A code-action filter (`CodeActionFilter` in `common/types.js`).
#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub include: Option<String>,
    pub excludes: Vec<String>,
    pub include_source_actions: bool,
    pub only_include_preferred_actions: bool,
}

impl Filter {
    pub fn from_json(value: &Value) -> Filter {
        Filter {
            include: value
                .get("include")
                .and_then(Value::as_str)
                .map(str::to_string),
            excludes: value
                .get("excludes")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| entry.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            include_source_actions: value
                .get("includeSourceActions")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            only_include_preferred_actions: value
                .get("onlyIncludePreferredActions")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    /// The notebook-excluding filter of an auto trigger.
    pub fn excluding_notebook(&self) -> Filter {
        let mut excludes = self.excludes.clone();
        excludes.push(kind::NOTEBOOK.to_string());
        Filter {
            excludes,
            ..self.clone()
        }
    }
}

fn excludes_action(
    provided: &HierarchicalKind,
    exclude: &HierarchicalKind,
    include: Option<&HierarchicalKind>,
) -> bool {
    if !exclude.contains(provided) {
        return false;
    }
    if let Some(include) = include {
        if exclude.contains(include) {
            // The include is more specific, don't filter out.
            return false;
        }
    }
    true
}

/// `mayIncludeActionsOfKind`: whether a provider that declares
/// `provided_kind` could return actions the filter wants.
pub fn may_include_actions_of_kind(filter: &Filter, provided_kind: &str) -> bool {
    let provided = HierarchicalKind::new(provided_kind);
    let include = filter.include.as_deref().map(HierarchicalKind::new);
    if let Some(include) = &include {
        if !include.intersects(&provided) {
            return false;
        }
    }
    if filter
        .excludes
        .iter()
        .any(|exclude| excludes_action(&provided, &HierarchicalKind::new(exclude), include.as_ref()))
    {
        return false;
    }
    // Don't return source actions unless they are explicitly requested.
    if !filter.include_source_actions
        && HierarchicalKind::new(kind::SOURCE).contains(&provided)
    {
        return false;
    }
    true
}

/// Whether a provider may be asked at all: no declared kinds means
/// unknown, so it is always asked (`getCodeActionProviders`).
pub fn provider_may_be_asked(filter: &Filter, provided_kinds: Option<&[String]>) -> bool {
    match provided_kinds {
        None => true,
        Some(kinds) => kinds
            .iter()
            .any(|provided| may_include_actions_of_kind(filter, provided)),
    }
}

/// `filtersAction`: whether one action passes the filter.
pub fn filters_action(filter: &Filter, action_kind: Option<&str>, is_preferred: bool) -> bool {
    let action_kind = action_kind.map(HierarchicalKind::new);
    let include = filter.include.as_deref().map(HierarchicalKind::new);
    if let Some(include) = &include {
        match &action_kind {
            Some(action_kind) if include.contains(action_kind) => {}
            _ => return false,
        }
    }
    if let Some(action_kind) = &action_kind {
        if filter.excludes.iter().any(|exclude| {
            excludes_action(action_kind, &HierarchicalKind::new(exclude), include.as_ref())
        }) {
            return false;
        }
    }
    if !filter.include_source_actions {
        if let Some(action_kind) = &action_kind {
            if HierarchicalKind::new(kind::SOURCE).contains(action_kind) {
                return false;
            }
        }
    }
    if filter.only_include_preferred_actions && !is_preferred {
        return false;
    }
    true
}

/// The fields of an action the comparator and the lightbulb read.
#[derive(Clone, Debug, Default)]
pub struct ActionMeta {
    pub kind: Option<String>,
    pub is_preferred: bool,
    pub is_ai: bool,
    pub has_diagnostics: bool,
    pub disabled: bool,
}

impl ActionMeta {
    pub fn from_json(value: &Value) -> ActionMeta {
        ActionMeta {
            kind: value.get("kind").and_then(Value::as_str).map(str::to_string),
            is_preferred: value
                .get("isPreferred")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            is_ai: value.get("isAI").and_then(Value::as_bool).unwrap_or(false),
            has_diagnostics: value
                .get("diagnostics")
                .and_then(Value::as_array)
                .map(|list| !list.is_empty())
                .unwrap_or(false),
            disabled: value
                .get("disabled")
                .map(|disabled| !disabled.is_null() && disabled.as_str() != Some(""))
                .unwrap_or(false),
        }
    }
}

fn preferred_comparator(a: &ActionMeta, b: &ActionMeta) -> std::cmp::Ordering {
    match (a.is_preferred, b.is_preferred) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    }
}

/// `ManagedCodeActionSet.codeActionsComparator`: AI last, then actions
/// with diagnostics first, then preferred first. The sort is stable,
/// as JavaScript's is.
pub fn sort_actions(metas: &[ActionMeta]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..metas.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&metas[a], &metas[b]);
        match (a.is_ai, b.is_ai) {
            (true, false) => return std::cmp::Ordering::Greater,
            (false, true) => return std::cmp::Ordering::Less,
            _ => {}
        }
        match (a.has_diagnostics, b.has_diagnostics) {
            (true, true) | (false, false) => preferred_comparator(a, b),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
        }
    });
    order
}

/// The nearby-quick-fix merge order (`codeActionModel.js`): preferred
/// first, then non-AI first.
pub fn sort_nearby(metas: &[ActionMeta]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..metas.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&metas[a], &metas[b]);
        let preferred = preferred_comparator(a, b);
        if preferred != std::cmp::Ordering::Equal {
            return preferred;
        }
        match (a.is_ai, b.is_ai) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Equal,
        }
    });
    order
}

/// `hasAutoFix` / `hasAIFix` / `allAIFixes` of a managed set, over its
/// valid (not disabled) actions.
pub fn set_flags(valid: &[ActionMeta]) -> (bool, bool, bool) {
    let quick_fix = HierarchicalKind::new(kind::QUICK_FIX);
    let has_auto_fix = valid.iter().any(|action| {
        action.is_preferred
            && action
                .kind
                .as_deref()
                .map(|action_kind| quick_fix.contains(&HierarchicalKind::new(action_kind)))
                .unwrap_or(false)
    });
    let has_ai_fix = valid.iter().any(|action| action.is_ai);
    // `every` on an empty valid set is true, as Monaco's getter has it.
    let all_ai_fixes = valid.iter().all(|action| action.is_ai);
    (has_auto_fix, has_ai_fix, all_ai_fixes)
}

/// `getDocumentationFromProvider`: the index of the documentation
/// entry to show, given the provider's entries, the kinds of the
/// actions it returned (after filtering) and the requested kind.
pub fn documentation_index(
    entry_kinds: &[String],
    action_kinds: &[Option<String>],
    only: Option<&str>,
) -> Option<usize> {
    if entry_kinds.is_empty() {
        return None;
    }
    let entries: Vec<HierarchicalKind> =
        entry_kinds.iter().map(|kind| HierarchicalKind::new(kind)).collect();
    if let Some(only) = only {
        let only = HierarchicalKind::new(only);
        let mut current_best: Option<usize> = None;
        for (index, entry) in entries.iter().enumerate() {
            if entry.contains(&only) {
                match current_best {
                    None => current_best = Some(index),
                    Some(best) => {
                        // Take the best (most specific) match.
                        if entries[best].contains(entry) {
                            current_best = Some(index);
                        }
                    }
                }
            }
        }
        if current_best.is_some() {
            return current_best;
        }
    }
    for action_kind in action_kinds.iter().flatten() {
        let action_kind = HierarchicalKind::new(action_kind);
        for (index, entry) in entries.iter().enumerate() {
            if entry.contains(&action_kind) {
                return Some(index);
            }
        }
    }
    None
}

/// `CodeActionCommandArgs.fromUser` over the user's argument object:
/// the kind (a string, else the default), the auto-apply mode
/// (`first` / `never` / `ifSingle`, case-insensitively, else the
/// default) and the preferred flag.
pub fn command_args(
    user: Option<&Value>,
    default_kind: &str,
    default_apply: &str,
) -> (String, String, bool) {
    let Some(user) = user.filter(|value| value.is_object()) else {
        return (default_kind.to_string(), default_apply.to_string(), false);
    };
    let kind = user
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or(default_kind)
        .to_string();
    let apply = match user
        .get("apply")
        .and_then(Value::as_str)
        .map(|apply| apply.to_lowercase())
        .as_deref()
    {
        Some("first") => "first".to_string(),
        Some("never") => "never".to_string(),
        Some("ifsingle") => "ifSingle".to_string(),
        _ => default_apply.to_string(),
    };
    let preferred = user
        .get("preferred")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    (kind, apply, preferred)
}

/// Whether the supported-actions context value (the declared kinds of
/// every provider, joined with spaces) matches a kind, as
/// `contextKeyForSupportedActions`'s regex `(\s|^)kind\b` does.
pub fn supported_contains(supported: &str, kind_value: &str) -> bool {
    let bytes = supported.as_bytes();
    let needle = kind_value.as_bytes();
    if needle.is_empty() || needle.len() > bytes.len() {
        return false;
    }
    for start in 0..=bytes.len() - needle.len() {
        if &bytes[start..start + needle.len()] != needle {
            continue;
        }
        if start > 0 && !bytes[start - 1].is_ascii_whitespace() {
            continue;
        }
        let after = start + needle.len();
        // `\b`: the next character is not a word character. A kind
        // ends in a word character, so the boundary is exactly that.
        if after < bytes.len() {
            let next = bytes[after];
            if next.is_ascii_alphanumeric() || next == b'_' {
                continue;
            }
        }
        return true;
    }
    false
}

/// The `lightbulb` option as Monaco validates it (`EditorLightbulb`):
/// `enabled` is `off`, `onCode` (the default) or `on`. There is no
/// `showFor` in Monaco 0.58.0.
pub fn validate_lightbulb(input: Option<&Value>) -> String {
    let enabled = input
        .filter(|value| value.is_object())
        .and_then(|value| value.get("enabled"))
        .and_then(Value::as_str);
    match enabled {
        Some(enabled @ ("off" | "onCode" | "on")) => enabled.to_string(),
        _ => "onCode".to_string(),
    }
}

fn is_js_whitespace(ch: char) -> bool {
    // The `\s` of a JavaScript regular expression.
    matches!(
        ch,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
            | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `CodeActionOracle._getRangeOfSelectionUnlessWhitespaceEnclosed`:
/// whether an auto trigger at this selection asks the providers.
/// `line` is the cursor line's text and `column`/`max_column` the
/// cursor column and the line's max column (UTF-16 columns; the
/// whitespace test reads the code units beside the cursor).
pub fn oracle_should_trigger(
    enabled: &str,
    ignore_lightbulb_off: bool,
    selection_empty: bool,
    line: &str,
    column: i64,
    max_column: i64,
) -> bool {
    if enabled == "off" && !ignore_lightbulb_off {
        return false;
    }
    if enabled == "off" || enabled == "on" {
        return true;
    }
    // onCode
    if !selection_empty {
        return true;
    }
    let units: Vec<u16> = line.encode_utf16().collect();
    if units.is_empty() {
        return false;
    }
    let whitespace_at = |index: i64| -> bool {
        if index < 0 || index as usize >= units.len() {
            return false;
        }
        char::decode_utf16([units[index as usize]])
            .next()
            .and_then(|result| result.ok())
            .map(is_js_whitespace)
            .unwrap_or(false)
    };
    if column == 1 {
        // Look only right.
        if whitespace_at(0) {
            return false;
        }
    } else if column == max_column {
        // Look only left.
        if whitespace_at(units.len() as i64 - 1) {
            return false;
        }
    } else if whitespace_at(column - 2) && whitespace_at(column - 1) {
        return false;
    }
    true
}

/// `computeIndentLevel`: the indent of a line in columns.
pub fn compute_indent_level(line: &str, tab_size: i64) -> i64 {
    let mut indent = 0i64;
    for ch in line.chars() {
        match ch {
            ' ' => indent += 1,
            '\t' => indent += tab_size - (indent % tab_size.max(1)),
            _ => break,
        }
    }
    indent
}

/// Where the lightbulb goes (`LightBulbWidget.update`).
#[derive(Clone, Debug, PartialEq)]
pub enum LightBulbPlacement {
    Hidden,
    /// In the glyph margin, at the cursor line.
    Gutter,
    /// As a content widget at this line and column.
    Content { line: i64, column: i64 },
}

/// The placement arithmetic of `LightBulbWidget.update`, after the
/// valid-actions, focus, option and model checks. `lines` holds the
/// text of the previous, current and next lines (`None` past the
/// ends); `folded` whether the previous and next lines are folded
/// away; `has_glyph_decoration` whether the cursor line already has
/// a glyph-margin decoration that is not a lightbulb.
#[allow(clippy::too_many_arguments)]
pub fn lightbulb_placement(
    line_number: i64,
    column: i64,
    line_count: i64,
    indent: i64,
    space_width: f64,
    previous_line: Option<&str>,
    current_line: &str,
    next_line: Option<&str>,
    previous_folded: bool,
    next_folded: bool,
    has_glyph_decoration: bool,
) -> LightBulbPlacement {
    let line_has_space = space_width * indent as f64 > 22.0;
    let mut effective_line = line_number;
    let mut effective_column = 1i64;
    if !line_has_space {
        // Empty or starting with whitespace, or at most one character.
        let empty_or_indented = |line: &str| -> bool {
            line.is_empty()
                || line.chars().next().map(is_js_whitespace).unwrap_or(false)
                || line.encode_utf16().count() as i64 <= effective_column
        };
        if line_number > 1 && !previous_folded {
            let end_line = line_number == line_count;
            let prev_empty = previous_line.map(empty_or_indented).unwrap_or(false);
            let next_empty = !end_line && next_line.map(empty_or_indented).unwrap_or(false);
            let curr_empty = empty_or_indented(current_line);
            let not_empty = !next_empty && !prev_empty;
            if !next_empty && !prev_empty && !has_glyph_decoration {
                // Both sides blocked: the gutter.
                return LightBulbPlacement::Gutter;
            } else if prev_empty || end_line || (prev_empty && !curr_empty) {
                effective_line -= 1;
            } else if next_empty || (not_empty && curr_empty) {
                effective_line += 1;
            }
        } else if line_number == 1
            && (line_number == line_count
                || (!next_line.map(empty_or_indented).unwrap_or(false)
                    && !empty_or_indented(current_line)))
        {
            if has_glyph_decoration {
                // The gutter state is set and then hidden; the content
                // widget still shows at the first line.
            } else {
                return LightBulbPlacement::Gutter;
            }
        } else if line_number < line_count && !next_folded {
            effective_line += 1;
        } else if column as f64 * space_width < 22.0 {
            return LightBulbPlacement::Hidden;
        }
        let effective_text = match effective_line - line_number {
            -1 => previous_line.unwrap_or(""),
            1 => next_line.unwrap_or(""),
            _ => current_line,
        };
        // `/^\S\s*$/`: a single non-whitespace character and the rest
        // whitespace puts the bulb in column 2.
        let mut chars = effective_text.chars();
        let single = match chars.next() {
            Some(first) => !is_js_whitespace(first) && chars.all(is_js_whitespace),
            None => false,
        };
        effective_column = if single { 2 } else { 1 };
    }
    LightBulbPlacement::Content {
        line: effective_line,
        column: effective_column,
    }
}

/// `computeLightBulbInfo`: the icon class and title, or `None` with
/// no valid actions. `for_gutter` picks the gutter icon ids.
#[allow(clippy::too_many_arguments)]
pub fn lightbulb_info(
    valid_count: usize,
    has_auto_fix: bool,
    has_ai_fix: bool,
    all_ai_fixes: bool,
    first_title: &str,
    preferred_kb_label: Option<&str>,
    quick_fix_kb_label: Option<&str>,
    for_gutter: bool,
) -> Option<Value> {
    if valid_count == 0 {
        return None;
    }
    let mut auto_run = false;
    let icon = if all_ai_fixes {
        if valid_count == 1 {
            auto_run = true;
        }
        if for_gutter {
            "codicon codicon-gutter-lightbulb-sparkle-filled"
        } else {
            "codicon codicon-sparkle-filled"
        }
    } else if has_auto_fix {
        if has_ai_fix {
            if for_gutter {
                "codicon codicon-gutter-lightbulb-aifix-auto-fix"
            } else {
                "codicon codicon-lightbulb-sparkle-autofix"
            }
        } else if for_gutter {
            "codicon codicon-gutter-lightbulb-auto-fix"
        } else {
            "codicon codicon-lightbulb-autofix"
        }
    } else if has_ai_fix {
        if for_gutter {
            "codicon codicon-gutter-lightbulb-sparkle"
        } else {
            "codicon codicon-lightbulb-sparkle"
        }
    } else if for_gutter {
        "codicon codicon-gutter-lightbulb"
    } else {
        "codicon codicon-light-bulb"
    };
    let title = if auto_run {
        format!("Run: {first_title}")
    } else if has_auto_fix {
        match preferred_kb_label {
            Some(label) => {
                format!("Show Code Actions. Preferred Quick Fix Available ({label})")
            }
            None => "Show Code Actions".to_string(),
        }
    } else if let Some(label) = quick_fix_kb_label {
        format!("Show Code Actions ({label})")
    } else {
        "Show Code Actions".to_string()
    };
    Some(json!({ "icon": icon, "title": title, "autoRun": auto_run }))
}

/// One menu group of `codeActionMenu.js`, in order.
struct Group {
    kind: &'static str,
    title: &'static str,
    icon: Option<&'static str>,
}

const GROUPS: &[Group] = &[
    Group { kind: kind::QUICK_FIX, title: "Quick Fix", icon: None },
    Group { kind: kind::REFACTOR_EXTRACT, title: "Extract", icon: Some("codicon codicon-wrench") },
    Group { kind: kind::REFACTOR_INLINE, title: "Inline", icon: Some("codicon codicon-wrench") },
    Group { kind: kind::REFACTOR_REWRITE, title: "Rewrite", icon: Some("codicon codicon-wrench") },
    Group { kind: kind::REFACTOR_MOVE, title: "Move", icon: Some("codicon codicon-wrench") },
    Group { kind: kind::SURROUND_WITH, title: "Surround With", icon: Some("codicon codicon-surround-with") },
    Group { kind: kind::SOURCE, title: "Source Action", icon: Some("codicon codicon-symbol-file") },
    Group { kind: "", title: "More Actions...", icon: None },
];

/// An action as `toMenuItems` reads it.
#[derive(Clone, Debug, Default)]
pub struct MenuAction {
    pub title: String,
    pub kind: Option<String>,
    pub disabled: Option<String>,
    pub is_ai: bool,
    pub edit_count: usize,
}

/// `toMenuItems`: the menu rows as JSON. Each row is a header
/// (`{kind:"header", title}`) or an action (`{kind:"action", index,
/// label, disabled, groupTitle, icon, canPreview}`), where `index`
/// is the action's place in the input. Without headers the label of
/// a disabled action is its disabled reason, as Monaco's is; with
/// headers it is the title and the reason is the row title.
pub fn menu_items(actions: &[MenuAction], show_headers: bool) -> Vec<Value> {
    if !show_headers {
        return actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                json!({
                    "kind": "action",
                    "index": index,
                    "label": action.disabled.clone().unwrap_or_else(|| action.title.clone()),
                    "disabled": action.disabled.is_some(),
                    "disabledReason": action.disabled,
                    "groupTitle": "More Actions...",
                    "icon": Value::Null,
                    "canPreview": action.edit_count > 0,
                })
            })
            .collect();
    }
    let mut grouped: Vec<Vec<usize>> = GROUPS.iter().map(|_| Vec::new()).collect();
    for (index, action) in actions.iter().enumerate() {
        let action_kind = action
            .kind
            .as_deref()
            .map(HierarchicalKind::new)
            .unwrap_or_else(HierarchicalKind::none);
        for (group_index, group) in GROUPS.iter().enumerate() {
            if HierarchicalKind::new(group.kind).contains(&action_kind) {
                grouped[group_index].push(index);
                break;
            }
        }
    }
    let mut items = Vec::new();
    for (group_index, group) in GROUPS.iter().enumerate() {
        if grouped[group_index].is_empty() {
            continue;
        }
        items.push(json!({ "kind": "header", "title": group.title }));
        for &index in &grouped[group_index] {
            let action = &actions[index];
            items.push(json!({
                "kind": "action",
                "index": index,
                "label": action.title,
                "disabled": action.disabled.is_some(),
                "disabledReason": action.disabled,
                "groupTitle": group.title,
                "icon": if action.is_ai {
                    json!("codicon codicon-sparkle")
                } else {
                    match group.icon {
                        Some(icon) => json!(icon),
                        None => Value::Null,
                    }
                },
                "canPreview": action.edit_count > 0,
            }));
        }
    }
    items
}

/// `CodeActionKeybindingResolver.bestKeybindingForCodeAction` over
/// the candidate bindings `(kind, preferred, label)`: the label of
/// the most specific binding whose kind contains the action's.
pub fn keybinding_label(
    candidates: &[(String, bool, String)],
    action_kind: Option<&str>,
    is_preferred: bool,
) -> Option<String> {
    let action_kind = HierarchicalKind::new(action_kind?);
    let mut best: Option<&(String, bool, String)> = None;
    // `reduceRight`: later candidates win ties of specificity.
    for candidate in candidates.iter().rev() {
        let candidate_kind = HierarchicalKind::new(&candidate.0);
        if !candidate_kind.contains(&action_kind) {
            continue;
        }
        if candidate.1 && !is_preferred {
            continue;
        }
        match best {
            None => best = Some(candidate),
            Some(current) => {
                if HierarchicalKind::new(&current.0).contains(&candidate_kind) {
                    best = Some(candidate);
                }
            }
        }
    }
    best.map(|candidate| candidate.2.clone())
}

/// `tryGetValidActionToApply` / `getInvalidActionThatWouldHaveBeenApplied`
/// (`codeActionController.js`): whether the trigger auto-applies, and
/// whether a disabled action is the one that would have applied.
pub fn auto_apply_decision(
    auto_apply: Option<&str>,
    valid_count: usize,
    all_count: usize,
) -> (bool, bool) {
    let apply = match auto_apply {
        Some("first") => valid_count > 0,
        Some("ifSingle") => valid_count == 1,
        _ => false,
    };
    let invalid_would_apply = match auto_apply {
        Some("first") => valid_count == 0 && all_count > 0,
        Some("ifSingle") => all_count == 1,
        _ => false,
    };
    (apply, invalid_would_apply)
}

/// `Range.areIntersectingOrTouching` for the marker filter of the
/// standalone provider wrapper.
pub fn ranges_intersecting_or_touching(
    a: (i64, i64, i64, i64),
    b: (i64, i64, i64, i64),
) -> bool {
    // `areIntersectingOrTouching`: not strictly before or after.
    let before = a.2 < b.0 || (a.2 == b.0 && a.3 < b.1);
    let after = b.2 < a.0 || (b.2 == a.0 && b.3 < a.1);
    !before && !after
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(include: Option<&str>, source: bool) -> Filter {
        Filter {
            include: include.map(str::to_string),
            include_source_actions: source,
            ..Filter::default()
        }
    }

    #[test]
    fn hierarchical_kind() {
        let refactor = HierarchicalKind::new("refactor");
        assert!(refactor.contains(&HierarchicalKind::new("refactor.extract")));
        assert!(refactor.contains(&refactor.clone()));
        assert!(!refactor.contains(&HierarchicalKind::new("refactorx")));
        assert!(HierarchicalKind::empty().contains(&refactor));
        assert!(!HierarchicalKind::none().contains(&refactor));
        assert!(refactor.intersects(&HierarchicalKind::new("refactor.extract")));
        assert_eq!(refactor.append(&["extract"]).0, "refactor.extract");
        assert_eq!(HierarchicalKind::empty().append(&["a", "b"]).0, "a.b");
    }

    #[test]
    fn filtering() {
        // No filter: source actions are held back, the rest passes.
        assert!(filters_action(&filter(None, false), Some("quickfix"), false));
        assert!(filters_action(&filter(None, false), None, false));
        assert!(!filters_action(&filter(None, false), Some("source.organizeImports"), false));
        assert!(filters_action(&filter(None, true), Some("source"), false));
        // Include is hierarchical.
        assert!(filters_action(&filter(Some("refactor"), false), Some("refactor.extract"), false));
        assert!(!filters_action(&filter(Some("refactor.extract"), false), Some("refactor"), false));
        assert!(!filters_action(&filter(Some("quickfix"), false), None, false));
        // Excludes, with a more specific include winning.
        let mut excluded = filter(Some("refactor.extract"), false);
        excluded.excludes = vec!["refactor".to_string()];
        assert!(filters_action(&excluded, Some("refactor.extract"), false));
        let mut excluded = filter(None, false);
        excluded.excludes = vec!["notebook".to_string()];
        assert!(!filters_action(&excluded, Some("notebook.cell"), false));
        // Preferred only.
        let mut preferred = filter(None, false);
        preferred.only_include_preferred_actions = true;
        assert!(!filters_action(&preferred, Some("quickfix"), false));
        assert!(filters_action(&preferred, Some("quickfix"), true));
    }

    #[test]
    fn provider_filtering() {
        assert!(provider_may_be_asked(&filter(Some("quickfix"), false), None));
        assert!(!provider_may_be_asked(
            &filter(Some("quickfix"), false),
            Some(&["refactor".to_string()])
        ));
        assert!(provider_may_be_asked(
            &filter(Some("refactor.extract"), false),
            Some(&["refactor".to_string()])
        ));
        // Source providers are not asked without the source flag.
        assert!(!provider_may_be_asked(
            &filter(None, false),
            Some(&["source".to_string()])
        ));
        assert!(provider_may_be_asked(
            &filter(None, false),
            Some(&["source".to_string(), "quickfix".to_string()])
        ));
    }

    #[test]
    fn comparator() {
        let meta = |kind: &str, preferred: bool, ai: bool, diagnostics: bool| ActionMeta {
            kind: Some(kind.to_string()),
            is_preferred: preferred,
            is_ai: ai,
            has_diagnostics: diagnostics,
            disabled: false,
        };
        let metas = vec![
            meta("quickfix", false, false, false),
            meta("quickfix", true, false, false),
            meta("quickfix", false, false, true),
            meta("quickfix", true, true, true),
            meta("quickfix", false, false, true),
        ];
        // Diagnostics first (stable), then preferred, AI last.
        assert_eq!(sort_actions(&metas), vec![2, 4, 1, 0, 3]);
        assert_eq!(sort_nearby(&metas), vec![1, 3, 0, 2, 4]);
    }

    #[test]
    fn documentation_choice() {
        let entries = vec!["quickfix".to_string(), "source".to_string()];
        // By requested kind.
        assert_eq!(documentation_index(&entries, &[], Some("source.organizeImports")), Some(1));
        // Best match wins.
        let entries = vec!["".to_string(), "quickfix".to_string()];
        assert_eq!(documentation_index(&entries, &[], Some("quickfix")), Some(1));
        // By returned action kind.
        assert_eq!(
            documentation_index(&entries, &[Some("refactor".to_string())], None),
            Some(0)
        );
        assert_eq!(documentation_index(&[], &[], Some("quickfix")), None);
    }

    #[test]
    fn command_args_parsing() {
        assert_eq!(
            command_args(None, "refactor", "never"),
            ("refactor".to_string(), "never".to_string(), false)
        );
        let user = json!({ "kind": "refactor.extract", "apply": "First", "preferred": true });
        assert_eq!(
            command_args(Some(&user), "refactor", "never"),
            ("refactor.extract".to_string(), "first".to_string(), true)
        );
        let user = json!({ "kind": 3, "apply": "bogus", "preferred": "yes" });
        assert_eq!(
            command_args(Some(&user), "", "ifSingle"),
            (String::new(), "ifSingle".to_string(), false)
        );
    }

    #[test]
    fn supported_and_oracle() {
        assert!(supported_contains("quickfix refactor source", "refactor"));
        // The regex is `(\s|^)kind\b`, and `.` is a boundary.
        assert!(supported_contains("refactor.extract", "refactor"));
        assert!(supported_contains("refactor.extract", "refactor.extract"));
        assert!(!supported_contains("", "refactor"));
        assert!(!oracle_should_trigger("off", false, true, "code", 2, 5));
        assert!(oracle_should_trigger("off", true, true, "code", 2, 5));
        assert!(oracle_should_trigger("on", false, true, "", 1, 1));
        assert!(!oracle_should_trigger("onCode", false, true, "", 1, 1));
        assert!(oracle_should_trigger("onCode", false, false, "", 1, 1));
        assert!(!oracle_should_trigger("onCode", false, true, "  code", 1, 7));
        assert!(oracle_should_trigger("onCode", false, true, "code", 1, 5));
        assert!(!oracle_should_trigger("onCode", false, true, "code  ", 7, 7));
        assert!(!oracle_should_trigger("onCode", false, true, "a  b", 3, 5));
        assert!(oracle_should_trigger("onCode", false, true, "a b", 3, 4));
    }

    #[test]
    fn placement() {
        // Indented line: in the indent.
        assert_eq!(
            lightbulb_placement(2, 6, 3, 4, 8.4, Some("first"), "    alpha", Some("third"), false, false, false),
            LightBulbPlacement::Content { line: 2, column: 1 }
        );
        // No indent and both neighbours full: the gutter.
        assert_eq!(
            lightbulb_placement(2, 3, 3, 0, 8.4, Some("alpha"), "gamma", Some("epsilon"), false, false, false),
            LightBulbPlacement::Gutter
        );
        // Previous line empty: above.
        assert_eq!(
            lightbulb_placement(2, 3, 3, 0, 8.4, Some(""), "gamma", Some("epsilon"), false, false, false),
            LightBulbPlacement::Content { line: 1, column: 1 }
        );
        // First line, next full: the gutter.
        assert_eq!(
            lightbulb_placement(1, 3, 3, 0, 8.4, None, "alpha", Some("gamma"), false, false, false),
            LightBulbPlacement::Gutter
        );
        // Single-character effective line: column 2.
        assert_eq!(
            lightbulb_placement(2, 3, 3, 0, 8.4, Some("x"), "gamma", Some("epsilon"), false, false, false),
            LightBulbPlacement::Content { line: 1, column: 2 }
        );
    }

    #[test]
    fn menu_grouping() {
        let action = |title: &str, kind: Option<&str>| MenuAction {
            title: title.to_string(),
            kind: kind.map(str::to_string),
            ..MenuAction::default()
        };
        let items = menu_items(
            &[
                action("Fix", Some("quickfix")),
                action("Extract", Some("refactor.extract")),
                action("Other", Some("custom")),
                action("None", None),
                action("Source", Some("source.organizeImports")),
            ],
            true,
        );
        let titles: Vec<&str> = items
            .iter()
            .map(|item| {
                item.get("title")
                    .or_else(|| item.get("label"))
                    .and_then(Value::as_str)
                    .unwrap()
            })
            .collect();
        assert_eq!(
            titles,
            vec!["Quick Fix", "Fix", "Extract", "Extract", "Source Action", "Source", "More Actions...", "Other", "None"]
        );
        let mut disabled = action("Inline", Some("refactor.inline"));
        disabled.disabled = Some("Cannot inline".to_string());
        let items = menu_items(&[disabled], false);
        assert_eq!(items[0]["label"], "Cannot inline");
    }

    #[test]
    fn keybinding_and_apply() {
        let candidates = vec![
            ("source.organizeImports".to_string(), false, "Shift+Alt+O".to_string()),
            ("source".to_string(), false, "Ctrl+S".to_string()),
        ];
        assert_eq!(
            keybinding_label(&candidates, Some("source.organizeImports"), false).as_deref(),
            Some("Shift+Alt+O")
        );
        assert_eq!(keybinding_label(&candidates, Some("quickfix"), false), None);
        assert_eq!(auto_apply_decision(Some("first"), 2, 3), (true, false));
        assert_eq!(auto_apply_decision(Some("ifSingle"), 1, 2), (true, false));
        assert_eq!(auto_apply_decision(Some("ifSingle"), 0, 1), (false, true));
        assert_eq!(auto_apply_decision(Some("never"), 1, 1), (false, false));
        assert!(ranges_intersecting_or_touching((1, 1, 1, 5), (1, 5, 1, 9)));
        assert!(!ranges_intersecting_or_touching((1, 1, 1, 5), (1, 6, 1, 9)));
    }
}
