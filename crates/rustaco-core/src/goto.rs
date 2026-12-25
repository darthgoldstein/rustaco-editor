//! Go to definition/declaration/type definition/implementation,
//! references, peek and document symbols (`editor/contrib/gotoSymbol`,
//! `editor/contrib/peekView`, `editor/contrib/documentSymbols` and the
//! standalone quick-outline provider of `editor/contrib/quickAccess`):
//! the computation Monaco puts in `referencesModel.js` (grouping,
//! sorting, de-duplication, nearest/next/previous, the aria messages
//! and the one-line previews), `goToCommands.js` (which of message,
//! alternative command, peek, go-to or go-to-and-peek a result set
//! gets, and the no-result messages), `goToSymbol.js` (the internal
//! scheme filter and the compact-references re-ask), `symbolNavigation.js`
//! (peek-less navigation), `link/goToDefinitionAtPosition.js` (the
//! link range and its source preview), `outlineModel.js` (provider
//! groups, compaction, the flattened symbol list) and
//! `gotoSymbolQuickAccess.js` (filtering, scoring, grouping by kind).
//!
//! Provider collection, the asynchronous calls, cancellation tokens,
//! opening editors and the widget DOM are the shell's and the view's
//! glue, as with hover, code actions, rename and formatting. The
//! standalone editor's `openCodeEditor` only opens the attached model
//! (or an `http(s)` resource in a new window, or whatever a registered
//! editor opener handles), which the shell reproduces.

use serde_json::{json, Value};
use std::cmp::Ordering;

/// A range as `[startLine, startColumn, endLine, endColumn]`.
pub type Range4 = [i64; 4];

pub fn range4(value: &Value) -> Range4 {
    let get = |key: &str| value.get(key).and_then(Value::as_i64).unwrap_or(0);
    [
        get("startLineNumber"),
        get("startColumn"),
        get("endLineNumber"),
        get("endColumn"),
    ]
}

pub fn range_json(range: Range4) -> Value {
    json!({
        "startLineNumber": range[0],
        "startColumn": range[1],
        "endLineNumber": range[2],
        "endColumn": range[3],
    })
}

/// `Range.compareRangesUsingStarts`.
fn compare_ranges_using_starts(a: &Range4, b: &Range4) -> Ordering {
    (a[0], a[1], a[2], a[3]).cmp(&(b[0], b[1], b[2], b[3]))
}

/// `Range.containsPosition`.
fn contains_position(range: &Range4, line: i64, column: i64) -> bool {
    (range[0], range[1]) <= (line, column) && (line, column) <= (range[2], range[3])
}

/// `Range.plusRange`.
fn plus_range(a: Range4, b: Range4) -> Range4 {
    let start = (a[0], a[1]).min((b[0], b[1]));
    let end = (a[2], a[3]).max((b[2], b[3]));
    [start.0, start.1, end.0, end.1]
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

// -- editorOptions.js: EditorGoToLocation.validate ---------------------------

fn string_set(value: Option<&Value>, default: &str, allowed: &[&str]) -> String {
    match value.and_then(Value::as_str) {
        Some(candidate) if allowed.contains(&candidate) => candidate.to_string(),
        _ => default.to_string(),
    }
}

fn string_option(value: Option<&Value>, default: &str) -> String {
    match value.and_then(Value::as_str) {
        Some(candidate) => candidate.to_string(),
        None => default.to_string(),
    }
}

/// The validated `gotoLocation` option (`EditorGoToLocation.validate`):
/// a non-object gives the defaults; each `multiple*` is one of
/// `peek`/`gotoAndPeek`/`goto` (anything else is `peek`, except
/// `multiple` itself, whose fallback is the default `peek` too), and
/// the alternative commands are strings with their defaults.
pub fn validate_goto_location(input: &Value) -> Value {
    let defaults = json!({
        "multiple": "peek",
        "multipleDefinitions": "peek",
        "multipleTypeDefinitions": "peek",
        "multipleDeclarations": "peek",
        "multipleImplementations": "peek",
        "multipleReferences": "peek",
        "multipleTests": "peek",
        "alternativeDefinitionCommand": "editor.action.goToReferences",
        "alternativeTypeDefinitionCommand": "editor.action.goToReferences",
        "alternativeDeclarationCommand": "editor.action.goToReferences",
        "alternativeImplementationCommand": "",
        "alternativeReferenceCommand": "",
        "alternativeTestsCommand": "",
    });
    if !input.is_object() {
        return defaults;
    }
    let multiple = |key: &str| {
        string_set(
            input.get(key),
            "peek",
            &["peek", "gotoAndPeek", "goto"],
        )
    };
    json!({
        "multiple": multiple("multiple"),
        "multipleDefinitions": multiple("multipleDefinitions"),
        "multipleTypeDefinitions": multiple("multipleTypeDefinitions"),
        "multipleDeclarations": multiple("multipleDeclarations"),
        "multipleImplementations": multiple("multipleImplementations"),
        "multipleReferences": multiple("multipleReferences"),
        "multipleTests": multiple("multipleTests"),
        "alternativeDefinitionCommand": string_option(
            input.get("alternativeDefinitionCommand"), "editor.action.goToReferences"),
        "alternativeTypeDefinitionCommand": string_option(
            input.get("alternativeTypeDefinitionCommand"), "editor.action.goToReferences"),
        "alternativeDeclarationCommand": string_option(
            input.get("alternativeDeclarationCommand"), "editor.action.goToReferences"),
        "alternativeImplementationCommand": string_option(
            input.get("alternativeImplementationCommand"), ""),
        "alternativeReferenceCommand": string_option(
            input.get("alternativeReferenceCommand"), ""),
        "alternativeTestsCommand": string_option(
            input.get("alternativeTestsCommand"), ""),
    })
}

/// The `multiple*` preference and the alternative command of one
/// navigation kind (`definition`, `declaration`, `typeDefinition`,
/// `implementation`, `references`) in a validated option.
pub fn preference_for(options: &Value, kind: &str) -> (String, String) {
    let (multiple, alternative) = match kind {
        "declaration" => ("multipleDeclarations", "alternativeDeclarationCommand"),
        "typeDefinition" => (
            "multipleTypeDefinitions",
            "alternativeTypeDefinitionCommand",
        ),
        "implementation" => (
            "multipleImplementations",
            "alternativeImplementationCommand",
        ),
        "references" => ("multipleReferences", "alternativeReferenceCommand"),
        _ => ("multipleDefinitions", "alternativeDefinitionCommand"),
    };
    (
        text(options, multiple),
        text(options, alternative),
    )
}

// -- goToSymbol.js -----------------------------------------------------------

/// `shouldIncludeLocationLink`: a location in the source model's own
/// scheme always counts; otherwise the internal schemes are filtered.
pub fn should_include_location(source_scheme: &str, scheme: &str) -> bool {
    if scheme == source_scheme {
        return true;
    }
    !matches!(
        scheme,
        "walkThroughSnippet" | "vscodeChatCodeBlock" | "vscodeChatCodeCompareBlock"
    )
}

/// The compact-references rule of `getReferencesAtPosition`: with
/// `compact`, a provider that answered exactly two references
/// (declaration plus one use) is asked again without the declaration,
/// and a single answer then replaces the pair.
pub fn compact_asks_again(compact: bool, count: usize) -> bool {
    compact && count == 2
}

pub fn compact_keeps_without_declaration(count_without: Option<usize>) -> bool {
    count_without == Some(1)
}

// -- goToCommands.js ---------------------------------------------------------

/// The peek title of one navigation kind (the `ReferencesModel`
/// title each action passes).
pub fn title_for(kind: &str) -> &'static str {
    match kind {
        "declaration" => "Declarations",
        "typeDefinition" => "Type Definitions",
        "implementation" => "Implementations",
        "references" => "References",
        "locations" => "Locations",
        _ => "Definitions",
    }
}

/// The message shown when a navigation finds nothing
/// (`_getNoResultFoundMessage` of each action). `word` is the word at
/// the position, if any; the references action only needs the word
/// object, the others its text.
pub fn no_result_message(kind: &str, word: Option<&str>) -> String {
    let (with_word, without) = match kind {
        "declaration" => (
            "No declaration found for '{0}'",
            "No declaration found",
        ),
        "typeDefinition" => (
            "No type definition found for '{0}'",
            "No type definition found",
        ),
        "implementation" => (
            "No implementation found for '{0}'",
            "No implementation found",
        ),
        "references" => ("No references found for '{0}'", "No references found"),
        "locations" => ("No results for '{0}'", ""),
        _ => ("No definition found for '{0}'", "No definition found"),
    };
    match word {
        Some(word) if !word.is_empty() || kind == "references" => {
            with_word.replace("{0}", word)
        }
        _ => without.to_string(),
    }
}

/// What a finished navigation does (`SymbolNavigationAction.run` and
/// `_onResult`): no results show the message (unless muted, which the
/// shell decides), a single result the cursor is already on runs the
/// alternative command, peek actions and the `peek` preference with
/// several results open the peek widget, `gotoAndPeek` with several
/// results goes to the first and peeks there, and everything else
/// goes to the first (provider-first) result. `goto` with several
/// results also arms peek-less navigation, which the shell reads
/// from the preference.
pub fn goto_decision(
    count: usize,
    open_in_peek: bool,
    preference: &str,
    at_result: bool,
    has_alternative: bool,
) -> &'static str {
    if count == 0 {
        return "message";
    }
    if count == 1 && at_result && has_alternative {
        return "alternative";
    }
    if open_in_peek || (preference == "peek" && count > 1) {
        return "peek";
    }
    if count > 1 && preference == "gotoAndPeek" {
        return "gotoAndPeek";
    }
    "goto"
}

// -- referencesModel.js ------------------------------------------------------

/// One link as the shell hands it over: `{uri, scheme, authority,
/// path, query, fragment, fsPath, range, targetSelectionRange?,
/// originSelectionRange?}`. `uri` is the string form.
fn uri_parts(link: &Value) -> (String, String, String, String, String) {
    (
        text(link, "scheme"),
        text(link, "authority"),
        text(link, "path"),
        text(link, "query"),
        text(link, "fragment"),
    )
}

/// `extUri.compare` (the non-Windows form): scheme, authority, path,
/// query, fragment, each compared as strings.
fn compare_uris(a: &Value, b: &Value) -> Ordering {
    uri_parts(a).cmp(&uri_parts(b))
}

/// `extUri.isEqual(a, b, true)`: equal ignoring the fragment.
fn uris_equal_ignoring_fragment(a: &Value, b: &Value) -> bool {
    let (a, b) = (uri_parts(a), uri_parts(b));
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3 == b.3
}

/// `ReferencesModel._compareReferences`.
fn compare_references(a: &Value, b: &Value) -> Ordering {
    compare_uris(a, b).then_with(|| {
        compare_ranges_using_starts(
            &range4(a.get("range").unwrap_or(&Value::Null)),
            &range4(b.get("range").unwrap_or(&Value::Null)),
        )
    })
}

/// The range a reference selects (`OneReference.range`): the target
/// selection range when the link has one, else its range.
fn reference_range(link: &Value) -> Range4 {
    match link.get("targetSelectionRange") {
        Some(range) if range.is_object() => range4(range),
        _ => range4(link.get("range").unwrap_or(&Value::Null)),
    }
}

/// `basename(uri)` of `base/common/resources.js` over the path (or
/// the authority when the path is empty).
pub fn basename(path: &str, authority: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(index) if index + 1 < trimmed.len() => trimmed[index + 1..].to_string(),
        _ if !trimmed.is_empty() && !trimmed.starts_with('/') => trimmed.to_string(),
        _ => authority.to_string(),
    }
}

/// `dirname(uri)`'s path.
pub fn dirname_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(index) => trimmed[..index].to_string(),
        None => String::new(),
    }
}

/// `FileReferences.ariaMessage`.
pub fn file_aria_message(count: usize, base: &str, fs_path: &str) -> String {
    if count == 1 {
        format!("1 symbol in {base}, full path {fs_path}")
    } else {
        format!("{count} symbols in {base}, full path {fs_path}")
    }
}

/// `OneReference.ariaMessage`.
pub fn reference_aria_message(
    preview: Option<&str>,
    base: &str,
    range: Range4,
) -> String {
    match preview {
        Some(preview) => format!(
            "{preview} in {base} on line {} at column {}",
            range[0], range[1]
        ),
        None => format!(
            "in {base} on line {} at column {}",
            range[0], range[1]
        ),
    }
}

/// `ReferencesModel.ariaMessage`.
pub fn model_aria_message(
    reference_count: usize,
    group_count: usize,
    first_fs_path: &str,
    group_fs_path: &str,
) -> String {
    if reference_count == 0 {
        "No results found".to_string()
    } else if reference_count == 1 {
        format!("Found 1 symbol in {first_fs_path}")
    } else if group_count == 1 {
        format!("Found {reference_count} symbols in {group_fs_path}")
    } else {
        format!("Found {reference_count} symbols in {group_count} files")
    }
}

/// `FilePreview.preview`: the text before the range on its start
/// line (from the word `n` columns back, leading whitespace
/// stripped), the range's own text, and the rest of its end line
/// (trailing whitespace stripped), with the highlight span of the
/// middle part. The shell reads the three pieces from the model;
/// lengths count UTF-16 code units, as Monaco's string lengths do.
pub fn preview_text(before: &str, inside: &str, after: &str) -> Value {
    let before = before.trim_start();
    let after = after.trim_end();
    let start = before.encode_utf16().count();
    let end = start + inside.encode_utf16().count();
    json!({
        "value": format!("{before}{inside}{after}"),
        "highlight": { "start": start, "end": end },
    })
}

/// The `ReferencesModel` of a link list: sorted, grouped by resource
/// (ignoring fragments), adjacent duplicates dropped, the provider's
/// first link remembered. The answer indexes back into `links`:
/// `{references: [{link, group, range, isProviderFirst}], groups:
/// [{uri, children: [reference indexes]}], first, ariaMessage}`.
pub fn references_model(links: &[Value]) -> Value {
    let provider_first = if links.is_empty() { None } else { Some(0) };
    let mut order: Vec<usize> = (0..links.len()).collect();
    // Monaco sorts the links in place with a stable sort.
    order.sort_by(|&a, &b| compare_references(&links[a], &links[b]));

    let mut references: Vec<Value> = Vec::new();
    let mut groups: Vec<Value> = Vec::new();
    let mut group_link: Option<usize> = None;
    for &index in &order {
        let link = &links[index];
        let new_group = match group_link {
            Some(current) => !uris_equal_ignoring_fragment(&links[current], link),
            None => true,
        };
        if new_group {
            groups.push(json!({
                "uri": text(link, "uri"),
                "children": [],
            }));
            group_link = Some(index);
        }
        let duplicate = references.last().is_some_and(|last: &Value| {
            let last_link = last["link"].as_u64().unwrap_or(0) as usize;
            !new_group
                && compare_references(link, &links[last_link]) == Ordering::Equal
        });
        if duplicate {
            continue;
        }
        let reference_index = references.len();
        references.push(json!({
            "link": index,
            "group": groups.len() - 1,
            "range": range_json(reference_range(link)),
            "isProviderFirst": provider_first == Some(index),
        }));
        if let Some(children) = groups
            .last_mut()
            .and_then(|group| group["children"].as_array_mut())
        {
            children.push(json!(reference_index));
        }
    }
    let first = references
        .iter()
        .position(|reference| reference["isProviderFirst"].as_bool() == Some(true))
        .or(if references.is_empty() { None } else { Some(0) });
    let fs_path_of = |reference: &Value| {
        let link = reference["link"].as_u64().unwrap_or(0) as usize;
        text(&links[link], "fsPath")
    };
    let first_fs_path = first
        .and_then(|index| references.get(index))
        .map(&fs_path_of)
        .unwrap_or_default();
    let group_fs_path = references.first().map(&fs_path_of).unwrap_or_default();
    let aria = model_aria_message(
        references.len(),
        groups.len(),
        &first_fs_path,
        &group_fs_path,
    );
    json!({
        "references": references,
        "groups": groups,
        "first": first,
        "ariaMessage": aria,
    })
}

/// `ReferencesModel.nearestReference`: the longest common URI prefix
/// wins, then the smallest line/column distance (lines weigh 100).
pub fn nearest_reference(
    references: &[(String, Range4)],
    uri: &str,
    line: i64,
    column: i64,
) -> Option<usize> {
    let mut best: Option<(usize, usize, i64)> = None;
    for (index, (reference_uri, range)) in references.iter().enumerate() {
        let prefix = reference_uri
            .chars()
            .zip(uri.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let distance =
            (range[0] - line).abs() * 100 + (range[1] - column).abs();
        let better = match best {
            None => true,
            Some((_, best_prefix, best_distance)) => {
                prefix > best_prefix
                    || (prefix == best_prefix && distance < best_distance)
            }
        };
        if better {
            best = Some((index, prefix, distance));
        }
    }
    best.map(|(index, _, _)| index)
}

/// `ReferencesModel.referenceAt`: the reference whose range contains
/// the position in the same resource.
pub fn reference_at(
    references: &[(String, Range4)],
    uri: &str,
    line: i64,
    column: i64,
) -> Option<usize> {
    references.iter().position(|(reference_uri, range)| {
        reference_uri == uri && contains_position(range, line, column)
    })
}

/// `ReferencesModel.nextOrPreviousReference` over the group
/// structure: cycle within the file, then across files.
pub fn next_or_previous_reference(
    groups: &[Vec<usize>],
    reference: usize,
    next: bool,
) -> Option<usize> {
    let group_index = groups
        .iter()
        .position(|children| children.contains(&reference))?;
    let children = &groups[group_index];
    let index = children.iter().position(|&child| child == reference)?;
    let child_count = children.len();
    let group_count = groups.len();
    if group_count == 1 || (next && index + 1 < child_count) || (!next && index > 0) {
        let index = if next {
            (index + 1) % child_count
        } else {
            (index + child_count - 1) % child_count
        };
        return Some(children[index]);
    }
    if next {
        let group = &groups[(group_index + 1) % group_count];
        group.first().copied()
    } else {
        let group = &groups[(group_index + group_count - 1) % group_count];
        group.last().copied()
    }
}

// -- symbolNavigation.js -----------------------------------------------------

/// The peek-less navigation status message (`_showMessage`): the
/// keybinding label is the shell's (F12 in the standalone editor).
pub fn symbol_navigation_message(
    index: usize,
    count: usize,
    keybinding_label: Option<&str>,
) -> String {
    match keybinding_label {
        Some(label) => format!(
            "Symbol {} of {count}, {label} for next",
            index + 1
        ),
        None => format!("Symbol {} of {count}", index + 1),
    }
}

/// Whether peek-less navigation resets when the editor moves
/// (`SymbolNavigationService.put`'s listener): the cursor left every
/// reference of the file it is in, or left the referenced files.
pub fn symbol_navigation_resets(
    references: &[(String, Range4)],
    uri: &str,
    line: i64,
    column: i64,
) -> bool {
    let mut seen_uri = false;
    let mut seen_position = false;
    for (reference_uri, range) in references {
        if reference_uri == uri {
            seen_uri = true;
            seen_position = seen_position || contains_position(range, line, column);
        } else if seen_uri {
            break;
        }
    }
    !seen_uri || !seen_position
}

// -- link/goToDefinitionAtPosition.js ----------------------------------------

/// The definition-link decoration range: the first result's origin
/// selection range (or the word), widened over every result's origin
/// range when there are several.
pub fn link_range(
    word_range: Range4,
    origin_ranges: &[Option<Range4>],
) -> Range4 {
    let mut combined = origin_ranges
        .first()
        .copied()
        .flatten()
        .unwrap_or(word_range);
    if origin_ranges.len() > 1 {
        for origin in origin_ranges.iter().flatten() {
            combined = plus_range(combined, *origin);
        }
    }
    combined
}

/// The hover text of a multi-result definition link
/// (`MarkdownString.appendText` escapes the spaces).
pub fn link_hover_text(count: usize) -> String {
    format!("Click&nbsp;to&nbsp;show&nbsp;{count}&nbsp;definitions.")
}

/// `getPreviewRangeBasedOnIndentation`: from the definition line,
/// at most eight lines, stopping at the next line with the same
/// first-non-whitespace column. `first_non_whitespace` holds that
/// column per line from `start_line` on.
pub fn preview_range_by_indentation(
    start_line: i64,
    line_count: i64,
    first_non_whitespace: &[i64],
) -> Range4 {
    let start_indent = first_non_whitespace.first().copied().unwrap_or(1);
    let max_line = line_count.min(start_line + 8);
    let mut end_line = start_line + 1;
    while end_line < max_line {
        let indent = first_non_whitespace
            .get((end_line - start_line) as usize)
            .copied()
            .unwrap_or(1);
        if start_indent == indent {
            break;
        }
        end_line += 1;
    }
    [start_line, 1, end_line + 1, 1]
}

/// `stripIndentationFromPreviewRange`: strip the smallest indent of
/// the preview's lines (the last line excluded) from every line,
/// then trim.
pub fn strip_preview_indentation(
    value: &str,
    start_indent: i64,
    line_indents: &[i64],
) -> String {
    let mut min_indent = start_indent;
    for indent in line_indents {
        min_indent = min_indent.min(*indent);
    }
    let strip = (min_indent - 1).max(0) as usize;
    let stripped: Vec<String> = value
        .split('\n')
        .map(|line| {
            let mut rest = line;
            let mut removed = 0;
            while removed < strip
                && rest.starts_with(|c: char| c.is_whitespace() && c != '\n')
            {
                rest = &rest[rest.chars().next().map_or(1, |c| c.len_utf8())..];
                removed += 1;
            }
            rest.to_string()
        })
        .collect();
    stripped.join("\n").trim().to_string()
}

/// Whether the definition-link gesture is enabled for a mouse event
/// (`isEnabled`): content text, left button, no or single mouse
/// down, the trigger modifier (or the trigger key just pressed), and
/// a definition provider for the model.
pub fn link_enabled(
    has_model: bool,
    is_left_click: bool,
    is_none_or_single_mouse_down: bool,
    target_is_content_text: bool,
    has_trigger_modifier: bool,
    trigger_key: bool,
    has_provider: bool,
) -> bool {
    has_model
        && is_left_click
        && is_none_or_single_mouse_down
        && target_is_content_text
        && (has_trigger_modifier || trigger_key)
        && has_provider
}

// -- documentSymbols/outlineModel.js -----------------------------------------

/// `TreeElement.findId`: the container path plus the symbol name,
/// with the range appended on a name collision and `_i` suffixes
/// after that.
pub fn outline_element_id(
    container_id: &str,
    name: &str,
    range: Option<Range4>,
    existing: &[String],
) -> String {
    let mut candidate = format!("{container_id}/{name}");
    if let Some(range) = range {
        if existing.contains(&candidate) {
            candidate = format!("{container_id}/{name}_{}_{}", range[0], range[1]);
        }
    }
    let mut id = candidate.clone();
    let mut i = 0;
    while existing.contains(&id) {
        id = format!("{candidate}_{i}");
        i += 1;
    }
    id
}

fn flatten_symbols(
    bucket: &mut Vec<Value>,
    entries: &[Value],
    override_container: &str,
) {
    for entry in entries {
        let container = match entry.get("containerName").and_then(Value::as_str) {
            Some(container) if !container.is_empty() => container.to_string(),
            _ => override_container.to_string(),
        };
        bucket.push(json!({
            "kind": entry.get("kind").cloned().unwrap_or(json!(0)),
            "tags": entry.get("tags").cloned().unwrap_or(json!([])),
            "name": text(entry, "name"),
            "detail": text(entry, "detail"),
            "containerName": container,
            "range": entry.get("range").cloned().unwrap_or(Value::Null),
            "selectionRange": entry.get("selectionRange").cloned().unwrap_or(Value::Null),
        }));
        if let Some(children) = entry.get("children").and_then(Value::as_array) {
            flatten_symbols(bucket, children, &text(entry, "name"));
        }
    }
}

/// The outline model of one document: provider groups in order,
/// empty groups dropped, a single group compacted away
/// (`OutlineModel._compact`), the top-level symbols sorted by range
/// start (`getTopLevelSymbols`) and the flattened list sorted by
/// range start then end descending (`asListOfDocumentSymbols`).
/// `providers` holds `{displayName, symbols}` per provider.
pub fn outline_model(providers: &[Value]) -> Value {
    let mut groups: Vec<Value> = Vec::new();
    for (index, provider) in providers.iter().enumerate() {
        let symbols = provider
            .get("symbols")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if symbols.is_empty() {
            continue;
        }
        groups.push(json!({
            "id": format!("root/provider_{index}"),
            "label": provider.get("displayName").and_then(Value::as_str)
                .unwrap_or("Unknown Outline Provider"),
            "order": index,
            "symbols": symbols,
        }));
    }
    let mut top_level: Vec<Value> = Vec::new();
    for group in &groups {
        if let Some(symbols) = group["symbols"].as_array() {
            top_level.extend(symbols.iter().cloned());
        }
    }
    top_level.sort_by(|a, b| {
        compare_ranges_using_starts(
            &range4(a.get("range").unwrap_or(&Value::Null)),
            &range4(b.get("range").unwrap_or(&Value::Null)),
        )
    });
    let mut flat: Vec<Value> = Vec::new();
    flatten_symbols(&mut flat, &top_level, "");
    flat.sort_by(|a, b| {
        let (a, b) = (
            range4(a.get("range").unwrap_or(&Value::Null)),
            range4(b.get("range").unwrap_or(&Value::Null)),
        );
        (a[0], a[1])
            .cmp(&(b[0], b[1]))
            .then_with(|| (b[2], b[3]).cmp(&(a[2], a[3])))
    });
    json!({
        "groups": groups,
        "compacted": groups.len() == 1,
        "topLevel": top_level,
        "flat": flat,
    })
}

// -- languages.js: SymbolKind ------------------------------------------------

/// The name, aria word and codicon of a `SymbolKind`
/// (`symbolKindNames`, `SymbolKinds.toIcon`); an unknown kind gets
/// the property icon, as Monaco's does.
pub fn symbol_kind_info(kind: i64) -> Value {
    let (name, word, icon) = match kind {
        0 => ("File", "file", "symbol-file"),
        1 => ("Module", "module", "symbol-module"),
        2 => ("Namespace", "namespace", "symbol-namespace"),
        3 => ("Package", "package", "symbol-package"),
        4 => ("Class", "class", "symbol-class"),
        5 => ("Method", "method", "symbol-method"),
        6 => ("Property", "property", "symbol-property"),
        7 => ("Field", "field", "symbol-field"),
        8 => ("Constructor", "constructor", "symbol-constructor"),
        9 => ("Enum", "enumeration", "symbol-enum"),
        10 => ("Interface", "interface", "symbol-interface"),
        11 => ("Function", "function", "symbol-function"),
        12 => ("Variable", "variable", "symbol-variable"),
        13 => ("Constant", "constant", "symbol-constant"),
        14 => ("String", "string", "symbol-string"),
        15 => ("Number", "number", "symbol-number"),
        16 => ("Boolean", "boolean", "symbol-boolean"),
        17 => ("Array", "array", "symbol-array"),
        18 => ("Object", "object", "symbol-object"),
        19 => ("Key", "key", "symbol-key"),
        20 => ("Null", "null", "symbol-null"),
        21 => ("EnumMember", "enumeration member", "symbol-enum-member"),
        22 => ("Struct", "struct", "symbol-struct"),
        23 => ("Event", "event", "symbol-event"),
        24 => ("Operator", "operator", "symbol-operator"),
        25 => ("TypeParameter", "type parameter", "symbol-type-parameter"),
        _ => ("", "undefined", "symbol-property"),
    };
    json!({ "name": name, "word": word, "icon": icon })
}

/// `getAriaLabelForSymbol`.
pub fn symbol_aria_label(name: &str, kind: i64) -> String {
    format!("{name} ({})", text(&symbol_kind_info(kind), "word"))
}

// -- quickAccess/gotoSymbolQuickAccess.js ------------------------------------

/// The separator label of the by-category grouping
/// (`NLS_SYMBOL_KIND_CACHE`), with its count.
pub fn symbol_kind_separator(kind: i64, count: usize) -> String {
    let label = match kind {
        5 => "methods",
        11 => "functions",
        8 => "constructors",
        12 => "variables",
        4 => "classes",
        22 => "structs",
        23 => "events",
        24 => "operators",
        10 => "interfaces",
        2 => "namespaces",
        3 => "packages",
        25 => "type parameters",
        1 => "modules",
        6 => "properties",
        9 => "enumerations",
        21 => "enumeration members",
        14 => "strings",
        0 => "files",
        17 => "arrays",
        15 => "numbers",
        16 => "booleans",
        18 => "objects",
        19 => "keys",
        7 => "fields",
        13 => "constants",
        _ => "properties",
    };
    format!("{label} ({count})")
}

/// A fuzzy subsequence match of `query` in `target` (the
/// `scoreFuzzy2` shape the quick outline needs): the score and the
/// matched spans, or `None`. Contiguous, word-start and exact-case
/// matches score higher; the first character must match after
/// `filter_pos` in the query (the `:` of a by-category query).
fn fuzzy_match(query: &str, target: &str) -> Option<(i64, Vec<(usize, usize)>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let query_chars: Vec<char> = query.chars().collect();
    let target_chars: Vec<char> = target.chars().collect();
    // Greedy earliest match, then score it.
    let mut positions: Vec<usize> = Vec::new();
    let mut at = 0;
    for wanted in &query_chars {
        let mut found = None;
        while at < target_chars.len() {
            let candidate = target_chars[at];
            at += 1;
            if candidate.to_lowercase().eq(wanted.to_lowercase()) {
                found = Some(at - 1);
                break;
            }
        }
        positions.push(found?);
    }
    let mut score: i64 = 0;
    for (i, &position) in positions.iter().enumerate() {
        score += 1;
        if target_chars[position] == query_chars[i] {
            score += 1;
        }
        if i > 0 && positions[i - 1] + 1 == position {
            score += 5;
        }
        if position == 0
            || !target_chars[position - 1].is_alphanumeric()
            || (target_chars[position - 1].is_lowercase()
                && target_chars[position].is_uppercase())
        {
            score += 3;
        }
    }
    if positions.first() == Some(&0) {
        score += 8;
    }
    if query_chars.len() == target_chars.len() {
        score += 8;
    }
    // Coalesce into spans (UTF-16 offsets).
    let utf16_offset = |char_index: usize| -> usize {
        target_chars[..char_index]
            .iter()
            .map(|c| c.len_utf16())
            .sum()
    };
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for &position in &positions {
        let start = utf16_offset(position);
        let end = start + target_chars[position].len_utf16();
        match spans.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => spans.push((start, end)),
        }
    }
    Some((score, spans))
}

/// The quick-outline picks for a query (`doGetSymbolPicks`): the
/// query after the `@` prefix, a leading `:` grouping by kind, a
/// space splitting symbol and container queries, fuzzy filtering
/// and scoring, deprecated symbols struck through without
/// highlights, and the separator labels. `symbols` is the flattened
/// outline list; each pick indexes back into it.
pub fn symbol_picks(symbols: &[Value], raw_query: &str) -> Value {
    let query = raw_query.trim();
    let by_kind = query.starts_with(':');
    let filter_pos = if by_kind { 1 } else { 0 };
    let effective = &query[filter_pos.min(query.len())..];
    // Split between symbol and container query on the first space
    // (`prepareQuery`'s values), unless the whole query matches.
    let (symbol_query, container_query) = match effective.find(' ') {
        Some(at) => (
            effective[..at].trim().to_string(),
            Some(effective[at..].trim().to_string()),
        ),
        None => (effective.to_string(), None),
    };

    let mut picks: Vec<Value> = Vec::new();
    for (index, symbol) in symbols.iter().enumerate() {
        let name = text(symbol, "name").trim().to_string();
        let container = text(symbol, "containerName");
        let kind = symbol.get("kind").and_then(Value::as_i64).unwrap_or(0);
        let deprecated = symbol
            .get("tags")
            .and_then(Value::as_array)
            .is_some_and(|tags| tags.iter().any(|tag| tag.as_i64() == Some(1)));
        let mut score: Option<i64> = None;
        let mut matches: Vec<(usize, usize)> = Vec::new();
        let mut container_matches: Vec<(usize, usize)> = Vec::new();
        if !effective.is_empty() {
            let mut skip_container = false;
            if container_query.is_some() {
                if let Some((whole_score, whole_matches)) =
                    fuzzy_match(effective, &name)
                {
                    score = Some(whole_score);
                    matches = whole_matches;
                    skip_container = true;
                }
            }
            if score.is_none() {
                match fuzzy_match(&symbol_query, &name) {
                    Some((symbol_score, symbol_matches)) => {
                        score = Some(symbol_score);
                        matches = symbol_matches;
                    }
                    None => continue,
                }
            }
            if !skip_container {
                if let Some(container_query) = &container_query {
                    if container_query.is_empty() {
                        continue;
                    }
                    match fuzzy_match(container_query, &container) {
                        Some((container_score, found)) => {
                            score = score.map(|score| score + container_score);
                            container_matches = found;
                        }
                        None => continue,
                    }
                }
            }
        }
        let spans = |spans: &[(usize, usize)]| {
            spans
                .iter()
                .map(|(start, end)| json!({ "start": start, "end": end }))
                .collect::<Vec<_>>()
        };
        picks.push(json!({
            "index": index,
            "kind": kind,
            "score": score,
            "label": name,
            "ariaLabel": symbol_aria_label(&name, kind),
            "description": if container.is_empty() { Value::Null } else { json!(container) },
            "deprecated": deprecated,
            "highlights": if deprecated { Value::Null } else { json!({
                "label": spans(&matches),
                "description": spans(&container_matches),
            })},
            "range": symbol.get("range").cloned().unwrap_or(Value::Null),
            "selectionRange": symbol.get("selectionRange").cloned().unwrap_or(Value::Null),
        }));
    }

    let compare_by_score = |a: &Value, b: &Value| {
        let (a_score, b_score) = (a["score"].as_i64(), b["score"].as_i64());
        match (a_score, b_score) {
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a_score), Some(b_score)) if a_score != b_score => {
                b_score.cmp(&a_score)
            }
            _ => a["index"]
                .as_u64()
                .unwrap_or(0)
                .cmp(&b["index"].as_u64().unwrap_or(0)),
        }
    };
    if by_kind {
        picks.sort_by(|a, b| {
            let kind_label = |pick: &Value| {
                symbol_kind_separator(pick["kind"].as_i64().unwrap_or(0), 0)
            };
            kind_label(a)
                .cmp(&kind_label(b))
                .then_with(|| compare_by_score(a, b))
        });
    } else {
        picks.sort_by(compare_by_score);
    }

    // Separators: one `symbols (n)` header, or one per kind.
    let mut separators: Vec<Value> = Vec::new();
    if by_kind {
        let mut at = 0;
        while at < picks.len() {
            let kind = picks[at]["kind"].as_i64().unwrap_or(0);
            let mut count = 0;
            while at + count < picks.len()
                && picks[at + count]["kind"].as_i64() == Some(kind)
            {
                count += 1;
            }
            separators.push(json!({
                "at": at,
                "label": symbol_kind_separator(kind, count),
            }));
            at += count;
        }
    } else if !picks.is_empty() {
        separators.push(json!({
            "at": 0,
            "label": format!("symbols ({})", picks.len()),
        }));
    }
    json!({ "picks": picks, "separators": separators, "byKind": by_kind })
}

/// The label pick shown instead of symbols (`provideLabelPick` and
/// the empty cases of `updatePickerItems`).
pub fn outline_label(query: &str, has_provider: bool, has_editor: bool) -> Option<&'static str> {
    if !has_editor {
        return Some(
            "To go to a symbol, first open a text editor with symbol information.",
        );
    }
    if !has_provider {
        return Some("The active text editor does not provide symbol information.");
    }
    if query.trim().is_empty() {
        Some("No editor symbols")
    } else {
        Some("No matching editor symbols")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(uri: &str, range: Range4) -> Value {
        let path = uri.split("://").nth(1).unwrap_or(uri);
        json!({
            "uri": uri, "scheme": "file", "authority": "",
            "path": format!("/{path}"), "query": "", "fragment": "",
            "fsPath": format!("/{path}"),
            "range": range_json(range),
        })
    }

    #[test]
    fn goto_location_validation() {
        let validated = validate_goto_location(&json!({
            "multipleDefinitions": "goto",
            "multipleReferences": "bogus",
            "alternativeDefinitionCommand": "",
            "alternativeImplementationCommand": 3,
        }));
        assert_eq!(validated["multipleDefinitions"], "goto");
        assert_eq!(validated["multipleReferences"], "peek");
        assert_eq!(validated["alternativeDefinitionCommand"], "");
        assert_eq!(validated["alternativeImplementationCommand"], "");
        assert_eq!(
            validate_goto_location(&json!(null))["multiple"],
            "peek"
        );
        assert_eq!(
            preference_for(&validated, "references"),
            ("peek".to_string(), "".to_string())
        );
    }

    #[test]
    fn decisions() {
        assert_eq!(goto_decision(0, false, "peek", false, true), "message");
        assert_eq!(
            goto_decision(1, false, "peek", true, true),
            "alternative"
        );
        assert_eq!(goto_decision(1, false, "peek", true, false), "goto");
        assert_eq!(goto_decision(3, false, "peek", false, true), "peek");
        assert_eq!(
            goto_decision(3, false, "gotoAndPeek", false, true),
            "gotoAndPeek"
        );
        assert_eq!(goto_decision(3, false, "goto", false, true), "goto");
        assert_eq!(goto_decision(1, true, "goto", false, true), "peek");
        assert_eq!(
            no_result_message("definition", Some("foo")),
            "No definition found for 'foo'"
        );
        assert_eq!(no_result_message("references", None), "No references found");
        assert_eq!(
            no_result_message("references", Some("")),
            "No references found for ''"
        );
    }

    #[test]
    fn references_group_sort_dedupe() {
        let links = vec![
            link("file://b.ts", [2, 1, 2, 4]),
            link("file://a.ts", [3, 1, 3, 4]),
            link("file://a.ts", [1, 10, 1, 13]),
            link("file://a.ts", [1, 10, 1, 13]),
        ];
        let model = references_model(&links);
        assert_eq!(model["references"].as_array().unwrap().len(), 3);
        assert_eq!(model["groups"].as_array().unwrap().len(), 2);
        // Provider-first is the b.ts link, wherever it sorts.
        assert_eq!(model["first"], 2);
        assert_eq!(model["ariaMessage"], "Found 3 symbols in 2 files");
        let groups: Vec<Vec<usize>> = model["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| {
                group["children"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|child| child.as_u64().unwrap() as usize)
                    .collect()
            })
            .collect();
        assert_eq!(groups, vec![vec![0, 1], vec![2]]);
        assert_eq!(next_or_previous_reference(&groups, 1, true), Some(2));
        assert_eq!(next_or_previous_reference(&groups, 2, true), Some(0));
        assert_eq!(next_or_previous_reference(&groups, 0, false), Some(2));
    }

    #[test]
    fn nearest_and_at() {
        let references = vec![
            ("file:///a.ts".to_string(), [1, 10, 1, 13]),
            ("file:///a.ts".to_string(), [4, 7, 4, 10]),
            ("file:///b.ts".to_string(), [1, 1, 1, 4]),
        ];
        assert_eq!(
            nearest_reference(&references, "file:///a.ts", 2, 12),
            Some(0)
        );
        assert_eq!(
            reference_at(&references, "file:///a.ts", 4, 8),
            Some(1)
        );
        assert!(symbol_navigation_resets(
            &references,
            "file:///a.ts",
            2,
            1
        ));
        assert!(!symbol_navigation_resets(
            &references,
            "file:///a.ts",
            1,
            11
        ));
    }

    #[test]
    fn previews_and_link() {
        let preview = preview_text("  const x = ", "foo", "();  ");
        assert_eq!(preview["value"], "const x = foo();");
        assert_eq!(preview["highlight"]["start"], 10);
        assert_eq!(
            link_range([2, 11, 2, 14], &[Some([2, 11, 2, 14]), Some([2, 5, 2, 8])]),
            [2, 5, 2, 14]
        );
        assert_eq!(
            preview_range_by_indentation(1, 20, &[1, 5, 5, 1, 1]),
            [1, 1, 5, 1]
        );
        assert_eq!(
            strip_preview_indentation("  if (x) {\n    y();\n  }", 3, &[5]),
            "if (x) {\n  y();\n}"
        );
    }

    #[test]
    fn outline_flatten_and_picks() {
        let providers = vec![json!({
            "displayName": "TS",
            "symbols": [
                { "name": "Bar", "detail": "", "kind": 4, "tags": [1],
                  "range": range_json([4, 1, 4, 45]),
                  "selectionRange": range_json([4, 7, 4, 10]),
                  "children": [
                    { "name": "method", "detail": "", "kind": 5, "tags": [],
                      "range": range_json([4, 13, 4, 43]),
                      "selectionRange": range_json([4, 13, 4, 19]) }
                  ] },
                { "name": "foo", "detail": "", "kind": 11, "tags": [],
                  "range": range_json([1, 1, 1, 18]),
                  "selectionRange": range_json([1, 10, 1, 13]) },
            ],
        })];
        let outline = outline_model(&providers);
        assert_eq!(outline["compacted"], true);
        let flat = outline["flat"].as_array().unwrap();
        assert_eq!(flat.len(), 3);
        assert_eq!(flat[0]["name"], "foo");
        assert_eq!(flat[2]["containerName"], "Bar");
        let picks = symbol_picks(flat, "met");
        assert_eq!(picks["picks"].as_array().unwrap().len(), 1);
        assert_eq!(picks["separators"][0]["label"], "symbols (1)");
        let by_kind = symbol_picks(flat, ":");
        assert_eq!(by_kind["byKind"], true);
        assert_eq!(by_kind["picks"].as_array().unwrap().len(), 3);
        assert_eq!(symbol_aria_label("foo", 11), "foo (function)");
    }
}
