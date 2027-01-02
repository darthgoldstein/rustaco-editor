# Port plan: Monaco to Rust/WebAssembly, one-to-one

Status: milestones 0 to 5 are done; milestone 6 (view and input) is implemented with the recorded gaps in its entry (section 7) and section 10; milestone 7's contrib scope is complete except the explicitly ruled milestone 8/9 items; milestone 8's pinned components are wired in with the recorded gaps in its entry (section 7) and section 10; milestone 9 (full API) is closed at 445 of 465 declarations ported, the pixel gate enforced at 11 of 11, and the remaining 20 declarations evidence-noted and ruled below (section 10). Milestone 10 slice 1 is landed: the base/platform audit finds no VS Code-only files in the package (319 of 319 assigned to milestones 1/4/6/7/8 and reached from the editor entries), the OUTSIDE_EDITOR drag target and selection drag-and-drop are ported (446 of 465 declarations), and the other ruled declarations are evidence-closed as types-only with no standalone surface; whether any pure platform layer beyond the package is wanted is the owner's decision. Milestone 11 (a Rust TypeScript language service replacing the pinned one) is done (2027-01-01), without threading, which the owner dropped; next is milestone 12. This document
defines what "one-to-one" means, which parts are ported and which are reused unchanged, and what gates each milestone.
Anything that would be an approximation is either a gate that must
close or a named decision for the owner.

## 1. Definition

The port is one-to-one when all three hold:

1. **API parity.** Every declaration in Monaco's public typings (`esm/vs/editor/editor.api.d.ts`, 8,859
   lines, 430 top-level exports, pinned to `monaco-editor` 0.58.0) exists with the same signature and the
   same observable behaviour.
2. **Behaviour parity.** Every editor feature shipped in `esm/vs/editor` (`common`, `browser`, `contrib`)
   and every language service it loads produces the same results as Monaco 0.58.0 for the same inputs and
   the same event sequence.
3. **Zero divergences.** The divergence register (section 5) is empty. The conformance suite fails on any
   mismatch, and a known divergence is a failing test, not an accepted exception.

"Observable" means: document text, offsets and positions, content change events, cursor and selection
state, undo/redo results, DOM and ARIA structure of the rendered editor, pixel output in a fixed Chromium
build, and the sequence of DOM and keyboard events the editor emits or handles.

Performance is a separate goal, measured by `bench/`. It is not part of the one-to-one definition, and a
faster result never counts as parity.

## 2. Specification sources

- **Typings** (`editor.api.d.ts`): the API surface. Machine-readable, and the list of declarations to cover.
- **Compiled ESM** (`esm/vs`, 1,254 files, 472,224 compiled lines): the implementation to match. The npm
  package does not include the TypeScript source, so the compiled JavaScript is the closest available
  specification.
- **Running Monaco 0.58.0**: the reference for behaviour. Where the compiled JavaScript is hard to read,
  the expected behaviour is whatever the running Monaco does, captured by a conformance case.

The source of truth is therefore a pinned Monaco build plus its compiled code. If Monaco is upgraded, the
pin, the typings and the conformance results are all regenerated.

## 3. Component decisions

Each component is either **ported** (rewritten in Rust, with conformance gates) or **pinned** (the identical
upstream artifact is shipped, so it is identical by construction). Pinned components are not
reimplemented: rewriting them would introduce divergences with no benefit to parity.

| Component | Upstream | Decision | Reason |
|---|---|---|---|
| Text buffer (piece tree) | `editor/common/model/pieceTreeTextBuffer` | **Ported** | Core of the project. `piece_tree.rs` ports `pieceTreeBase.js`, `rbTreeBase.js` and the builder; text is UTF-16. |
| Cursor, selection, edit operations | `editor/common/cursor`, `editor/common/model/editStack` | **Ported** | Core of the project. |
| Undo/redo stack | `editor/common/model/editStack` | **Ported** | Core of the project. |
| Decorations, markers, models, events | `editor/common/model/*` | **Ported** | Part of the public API. |
| Tokenisation (Monarch) and themes | `editor/common/languages`, `languages/monarch` | **Ported** | Part of the public API. |
| Language definitions (`basic-languages`) | `esm/vs/basic-languages` | **Pinned** | Data files. Loading them unchanged is exact. |
| All `contrib` features | `esm/vs/editor/contrib/*` | **Ported**, one feature at a time | Observable behaviour (find, folding, suggest, hover, and so on). |
| Rendering and input (view) | `editor/browser` | **Ported**, to the DOM | See section 4. |
| Markdown rendering | `marked` 14.0.0 | **Pinned** | Third-party. Reimplementing it would diverge. |
| HTML sanitising | `dompurify` 3.4.17 | **Pinned** | Security boundary. Reimplementing it would diverge. |
| Diff engine | `@vscode/diff` 0.0.2-145 (WASM) | **Pinned** | The WASM binary is shipped unchanged. |
| Language workers (TypeScript, JSON, CSS, HTML) | `esm/vs/language/*` | **Pinned** | Large third-party-derived services. They run unchanged in workers. |
| `vscode-languageserver-textdocument` | bundled | **Pinned** | Bundled dependency. |
| Codicon font, CSS | `esm/vs/base/browser/ui/codicons` and stylesheets | **Pinned** | Assets. |

Consequence: the Rust share is the editor itself. The pinned share is third-party code and assets. The
exact size of each share has not been measured yet; measuring it is milestone 0.

Owner rulings (2026-12-24) for milestone 6:

- **The view is Rust.** The experiment is whether a fully ported Rust Monaco editor is performant, so the
  DOM view is Rust via `web-sys` (`crates/ferroedit-wasm/src/view.rs`); JavaScript is the thinnest shell that
  loads the WASM module and exposes the Monaco-shaped API. A rendering spike (50,000-line file) measured
  Rust DOM initial render 51.9ms against Monaco's 212.8ms, with canvas only about 0.5ms per scroll frame
  cheaper and every renderer at 60fps, so the DOM was chosen over canvas/GPU; the GPU renderer is dropped
  from milestone 6.
- **Monaco's editor CSS is copied verbatim** as pinned assets (`crates/ferroedit-wasm/css/`, generated by
  `scripts/gen-monaco-css.cjs` from the pinned `monaco-editor` 0.58.0 package, MIT licence kept alongside).
- **Diff and multi-diff editors are deferred to milestone 8; folding stays in milestone 7.**
- Scroll, typing and initial-render benchmarks against Monaco are part of the milestone
  (`tests/bench/`, spike methodology).
- Pinned third-party code (language workers and the three dependencies) remains as tabled above.
- Later ruling (2027-01-02): all of the editor's own code is to be Rust, which replaces the "thinnest shell"
  wording above (milestone 16).

## 4. Renderer parity

The DOM renderer must produce the same observable output as Monaco:

- Same ARIA and DOM structure for the text area, lines, selections, cursors and gutters, checked by
  comparing DOM snapshots for each conformance case.
- Same geometry for every glyph run, cursor, selection and decoration, checked against Monaco in the same
  Chromium build with pixel-exact screenshots of a fixed corpus.
- Same event sequence for keyboard, mouse, composition (IME), clipboard and drag-and-drop input.

Virtualisation changes the DOM, so it is only acceptable if the observable output stays the same. That
gate is part of milestone 6 and is implemented as `tests/conformance/view-run.cjs` (DOM snapshot, pixel
screenshot and event trace against the Monaco 0.58.0 oracle, each side on its own page: both inject
`.monaco-colors` variables, so a shared page contaminates the theme comparison). What is pinned there: the
`monaco-editor` package at 0.58.0, a 600x300 editor, font `monospace` 14px with line height 20px, device
scale factor 1 (`--force-device-scale-factor=1`), and the Playwright Chromium installed in the test
environment. What is not pinned: the Chromium build is not version-locked in the repository (Playwright
is an environment tool, not a devDependency), and the generic `monospace` family resolves to whatever
font the host provides. The snapshot compares the observable structure of the visible lines (root
theme/focus classes and role, line text and token span classes with adjacent equal-class spans merged
and NBSP/tab rendering normalised, margin line numbers, cursor and selection counts, textarea
aria-label, focus, value, selections and the editor event trace); screenshots are compared pixel by
pixel with the differing-pixel count reported per case. As of milestone 9 slice 4 all 11 screenshot
cases are pixel-exact and enforced (`PIXEL_EXACT_CASES` in the runner; a differing pixel fails the
gate). The screenshot is taken at a settled phase — scrollbars finished fading, cursor at the start
of its visible blink phase — because both sides blink and fade on timers and comparing mid-phase
would measure the clock, not the painting. Differing pixels before slice 4 (of 180,000) and after:
basic rust 10,932 to 0, selection 2,340 to 0, multi cursor 12,998 to 0, line numbers off 11,780 to
0, relative line numbers 148,975 to 0, scrolled 18,768 to 0, word wrap 22,268 to 0, light theme
180,000 to 0, decorations 180,000 to 0, empty 326 to 0, tabs 10,140 to 0. The light-theme and
decorations counts were the shared-page `.monaco-colors` contamination above; the rest were
painting: decoration `className` now renders as Monaco's `cdr` overlay boxes over the decoration
range (deduplicated at render, as Monaco renders one box for its duplicate word-highlight
decorations) instead of a whole-line class, current-line margin/content classes follow
`renderLineHighlight` and selection emptiness per cursor, the overview ruler uses Monaco's lane
geometry, y/height scaling, same-lane colour merging, cursor markers for every cursor and
two-decimal-alpha border colour, selection boxes use rounded integral geometry with Monaco's
rounded-corner cut-outs and focused overlay classes, cursor geometry and blinking match, the
scrollbar and overview ruler stay fixed to the viewport inside the native scroller with integral
slider geometry and Monaco's show/fade timing, the scroll decoration shadow is rendered, relative
line numbers wrap the current number in `relative-current-line-number`, only the primary cursor's
line number is active, the active indent guide follows the primary cursor, and wrapped lines count
toward content height. Antialiasing and platform did not prevent exactness in this environment;
the unpinned Chromium build and generic `monospace` font above remain the caveat, so exactness is
claimed for the pinned corpus in this environment, not for every host.

## 5. Divergence register

Current entries: **none open in this register**. An open entry is a failing conformance case.
That does not mean no divergence is known: the entries of milestones 3 and 5 to 9 (section 7) record
known gaps and approximations in prose that were never entered here and have no failing case (found
2026-12-30). Some have since been closed without the note being updated. Milestone 13 goes through them.

### Gap list (milestone 13)

Every gap the milestone entries record in prose, gathered so that each one is checked and closed here.
An item gets its failing case and a register entry when work on it starts. "Check" means not yet
compared with the current build. Items that repeat across features are listed once.

| ID | Gap | Noted under | State |
|---|---|---|---|
| G-1 | Soft wrapping: break points, wrapping column, continuation indent and the positions of wrapped lines | 6, folding | Closed for what `wrap-run.cjs` (12 cases) and `linebreaks-run.cjs` compare: drawing, selections, clicks, positions, scrolling. Still open: injected text does not count towards breaks, `wrappingStrategy: 'advanced'`, view zones inside a wrapped line (done as G-3) |
| G-2 | With wrapping on, cursor movement, Home/End and selections go by model lines, not view lines (found 2027-01-02) | none | Closed 2027-01-02 (`wrapcursor-run.cjs`, 24 cases): cursor keys, paging, Home/End, clicks past a row end and column selection go by view lines. Still open: folded lines without wrapping do not shape column selection |
| G-3 | A view zone's `afterColumn` does not place it after a wrapped segment | 6, sticky | Closed 2027-01-02 (`wrap-run.cjs`, three zone cases), including `afterColumnAffinity` on the left |
| G-4 | Whitespace rendering marked whole segments, not each character; control characters were not rendered specially; tabs are drawn as tab characters where Monaco writes spaces (same look) | 6 | Closed 2027-01-02 (`whitespace-run.cjs`, 13 cases) for the marks and the control characters. Tabs stay tab characters. Still open: line breaking counts a directional formatting character as one column, not the eight its label takes |
| G-5 | Content, overlay and glyph-margin widgets were positioned approximately; glyph lane count comes from the rendered window | 6 | Closed 2027-01-02 (`widgets-run.cjs`, 13 cases): placement, preferences, overflow, `afterRender`, overlay stacking and glyph z-order. Lanes are counted over the whole model. Still open: overlay widgets with `allowEditorOverflow`, `useDisplayNone` on glyph widgets |
| G-6 | Smooth scrolling, the EditContext input path, touch input | 6 | Check |
| G-7 | Screen-reader content, accessibility announcements, the accessibility help dialog and accessible views | 6, most of 7 | Check |
| G-8 | Context menu and pickers are a simplified shell menu, not Monaco's menu and quick-input widgets | 7 | Check |
| G-9 | Notification, progress and dialog services: failures are silent | 7 | Check |
| G-10 | No command service: internal `_execute*` commands and `trigger` of some actions differ | 7 | Check. `editorScroll`, the eight scroll commands and `revealLine` added 2027-01-02 |
| G-11 | No keybinding or context-key service: chords, chord timeout, some platform keys | 7 | Partly closed 2027-01-02 (`keybindings-run.cjs`, 10 cases; `keys-run.cjs`, 153 keys): Monaco's keybinding resolver in Rust (`keybindings`), with its default keybinding table for the three platforms, `when` expressions, key pairs and their 5 s timeout, and every rule a page adds (`addCommand`, `addKeybindingRule(s)`, `addAction`). Every key pressed in the editor now runs what the table says; `keys-run.cjs` presses the Linux table and the modifiers of the editing keys from four cursor states. Still open: widgets' own inputs do not read the page's rules, the Mac and Windows tables have no browser run, and of the keys a text area handles by itself only Enter and Ctrl+Shift+Backspace are done |
| G-12 | Dynamic CSS rules are not garbage-collected | 7 | Check |
| G-13 | Lists are not virtualised; no type-to-filter or drag-and-drop in the reference tree and quick input | 7 | Check |
| G-14 | Breadcrumbs in the peek view; the peek preview is a full editor and does not track reference ranges | goto | Check |
| G-15 | Markdown renderer subset in places that still use the core renderer | hover, code lens | Check |
| G-16 | Suggest: snippet variables, nested snippet merging, overtyping capturer, word definition for locality, too-large models | suggest | Partly closed 2027-01-02 (`variables-run.cjs`, 23 cases): every snippet variable, whitespace of the template apart from its variables' values, and tabstops at every cursor, of which only the current ones grow. Still open: nested snippet merging, overtyping capturer, word definition for locality, too-large models, placeholder transforms on leaving a tabstop |
| G-17 | Code actions: bulk-edit preview, file and workspace edits, snippet edits, version conflicts, fix-all special case | code actions | Check |
| G-18 | Rename and word highlight: adaptive debounce, multi-editor highlight state, too-large exclusion | rename | Check |
| G-19 | Formatting: glob matching is a subset, surrogate adjustment of invalid ranges, stable scroll | format | Partly closed 2027-01-02 (`glob-run.cjs`, 60,000 generated patterns and paths): selector patterns match as Monaco's `glob.js` does; a path with a non-ASCII letter threw, now fixed. Still open: surrogate adjustment, stable scroll |
| G-20 | Inline completions: `fontFamily` on the inline text, provider options, partial-accept word definitions, summary fields | inline | Check |
| G-21 | Semantic tokens: pending edits reschedule instead of adjusting; span edit adjustment is an outline | semantic | Check |
| G-22 | Sticky scroll context menu and modifier-click on sticky text; zone-widget marker, `setCssClass`, smooth reveal | sticky | Check |
| G-23 | Copy with syntax highlighting, `globalFindClipboard`, `editor.remeasureFonts` | 4, 5, find | Closed 2027-01-02 (`copy-run.cjs`, 19 cases; `find-run.cjs`, 6 cases; `fonts-run.cjs`, 5 cases) |
| G-24 | Tokenization: lazy loading order, refused function actions, `getLanguages` copies, theme data read leniently | 3, 5 | Check |
| G-25 | Layout info's minimap width differs; `setBanner` reserves no height; service overrides are not honoured | 9 | Closed in milestone 9 (the row was out of date): layout info is Monaco's computer ported whole, `setBanner` reserves its height, and service overrides are honoured (`services-run.cjs`, `api-run.cjs`) |
| G-26 | Diff editor: breadcrumbs, structural diff, worker offload, moved-block compare, syntax tokens in deleted lines, word wrap | 8 | Moves to milestone 14 |
| G-27 | Workers: provider registration beyond diagnostics, some computations run in the core | 8, 9 | Check |
| G-28 | Pixel parity is not gated for any widget | most of 7 | Check |
| G-29 | Sticky lines from a folding provider come from the folding model; Monaco asks the providers again for them (also with folding off or the indentation strategy) | sticky | Closed 2027-01-02 (`contrib2-run.cjs`, 4 cases) |
| G-30 | Mouse column selection (Shift+Alt drag, the `columnSelection` option) was not wired up; a press with the multi-cursor modifier did not remove a cursor, its drag replaced the wrong one, and the empty space past a line's end was reported as text (found 2027-01-02) | none | Closed 2027-01-02 (`wrapcursor-run.cjs`, `mouse-run.cjs`). Still open: the middle-button column selection on platforms without a selection clipboard |
| G-31 | `fontWeight`, `fontLigatures`, `fontVariations` and the fallback font family were not applied to the text, and fonts were measured by ten letters, not by Monaco's probes (found 2027-01-02) | none | Closed 2027-01-02 (`fonts-run.cjs`). Still open: the popups that take the family from the option alone |

Already closed, with the notes still standing in the milestone entries: codicon glyphs, the painted
minimap, overview ruler and section headers, the registered colour defaults, `FontInfo` and `EditorZoom`,
view screenshots (11 of 11 pixel cases now match), diff editors not throwing.

| ID | Area | Divergence | Status |
|---|---|---|---|
| D-1 | Text buffer | `getPositionAt` for an offset on the `\n` of a CRLF pair. Monaco returns a column one past the end of the line's content (`a\r\nb`, offset 2 gives (1,3)). | **Closed.** Ferroedit now returns the same raw column, ported from `PieceTreeBase.getPositionAt`. Covered by the CRLF cases and the exhaustive probe. |
| D-2 | Undo and redo | Undo produced the same text and state as Monaco, but a different `changes` array: Monaco records `TextChange` entries and merges them. Four random cases failed. | **Closed.** `editStack.js` structure ported: `TextChange` records (`text_change.rs`), the compressor, and undo and redo as ordinary batches. Random and fixed cases match. |
| D-3 | Text storage | A JavaScript string may hold a lone surrogate. Previously the Rust `String` in the model replaced it with U+FFFD. | **Closed.** The model stores UTF-16 code units, and the WASM boundary reads and writes `JsString` by code unit (`fromCharCode` in chunks). Fixed case `lone high surrogate is kept as a code unit` matches. |
| D-4 | Text buffer | Inserting text that ends in a CR, into a CRLF document. Monaco drops the CR or merges it with the following `\r\n`. | **Closed.** Two causes, both ported: `TextModel._validateEditOperation` drops a trailing CR when the document is CRLF and the range ends at the end of its line (`validate_edit` in `model.rs`, applied by `applyEdits`, `pushEditOperations`, undo and redo); and the piece tree's CRLF repair across node boundaries (`piece_tree.rs`). All CR cases in the random suite match. |
| D-5 | Undo and redo | Monaco stores each undo entry as UTF-16 and reads it back with a `TextDecoder`, so a redo of a lone surrogate applies U+FFFD. | **Matched.** `history_text` in `model.rs` reproduces it (BOM-led texts keep their units, as `decodeUTF16LE` does). Stored changes stay exact. Found by the harness. |

The register also holds every API declaration and feature that is not yet implemented. Those are recorded
as **missing**, not as divergences, and each one blocks the milestone that owns it. At the milestone 9
close the register has no open divergence entries; 20 of 465 declarations remain `not ported` in
`docs/api-declarations.json`, each with an evidence `note` (no standalone runtime surface, accepted but
not rendered by Monaco standalone itself, or ruled to milestone 10), as summarised in section 10. That is
short of the milestone 9 gate as worded ("every declaration covered"), and is recorded as such rather
than claimed as met.

## 6. Conformance suite

`tests/conformance/` runs operations through Monaco and Ferroedit and compares the results field by field:
values, EOL, lines, offsets, positions, every `getValueInRange` pair over valid positions, and the content
changes of every step. The probe is exhaustive for each document: every offset, and every position including
invalid ones.

Current results. Each runner takes its random cases from a fixed seed, and has environment variables for another
seed and count (see the head of each file).

| Runner (`tests/conformance/`) | What it compares | Result |
|---|---|---|
| `run.cjs` | text, edits, undo, decorations, markers, model options and events | 392 of 392 cases |
| `cursor-run.cjs` | cursor commands, typing without interceptors, paste, cut, copied text, words of `Intl.Segmenter` | 705 of 705 cases, 1605 of 1605 with `CURSOR_COUNT=1000` |
| `type-run.cjs` | typing, deletion, Tab and compositions in 46 languages, with every setting of the typing options | 1264 of 1264 cases, 5064 of 5064 with seed 91 |
| `enter-run.cjs` | Enter, in every `autoIndent` mode | 332 of 332 cases |
| `action-run.cjs` | the editor actions of the milestone 3 contributions | 1881 of 1881 cases |
| `input-run.cjs` | real keyboard, input-method and clipboard events in the browser layer | 19 of 19 cases |
| `search-run.cjs` | find in a model | 1402 of 1402 operations |
| `find-run.cjs` | find and replace widget: DOM snapshot, decorations, selections, event trace after scripted steps | 36 of 36 cases |
| `folding-run.cjs` | folding: visible lines and line numbers, gutter controls, decorations, visible ranges, selections, event trace after scripted steps | 25 of 25 cases |
| `suggest-run.cjs` | suggest: widget DOM snapshot, details pane, status bar, selections/model after accept, provider and event trace after scripted steps | 48 of 48 cases |
| `hover-run.cjs` | hover: widget DOM snapshot, rows and status bar, geometry, highlight decoration, focus, actions, provider/event trace after scripted steps | 35 of 35 cases |
| `codeaction-run.cjs` | code actions: lightbulb, menu and message DOM snapshot, gutter/highlight decorations, focus, actions, lightbulb option, provider/event trace after scripted steps | 34 of 34 cases |
| `rename-run.cjs` | rename: input widget, candidate list and message DOM snapshot, word/linked highlight decorations, focus, actions, options, provider/event trace after scripted steps | 43 of 43 cases |
| `format-run.cjs` | formatting: document/range/on-type/on-paste providers, minimal edits, actions and provider/event trace after scripted steps | 61 of 61 cases |
| `goto-run.cjs` | go to definition/declaration/type definition/implementation, references peek widget, document symbols quick outline, provider/event trace after scripted steps | 31 of 31 cases |
| `quickaccess-run.cjs` | quick access: command palette, help, go to line/offset, go to symbol, prefix switching, indentation picks, find go-to-match, actions and supported state, provider/event trace after scripted steps | 29 of 29 cases |
| `hints-run.cjs` | parameter hints, inlay hints and code lens: widget DOM snapshot, decorations, resolve and provider/event trace after scripted steps | 21 of 21 cases |
| `links-run.cjs` | links: detection, decorations, hover, click gestures, opening and provider/event trace after scripted steps | 13 of 13 cases |
| `color-run.cjs` | color picker: decorators, hover and standalone picker DOM snapshot, presentations and provider/event trace after scripted steps | 14 of 14 cases |
| `semantic-run.cjs` | semantic tokens: provider selection, delta decoding, styling over Monarch tokens, edits and provider/event trace after scripted steps | 14 of 14 cases |
| `inline-run.cjs` | inline completions: ghost text, accept/partial accept, toolbar, suggest augmentation and provider/event trace after scripted steps | 26 of 26 cases |
| `misc-run.cjs` | comment, bracket matching, smart select, marker navigation and the other small contribs, compared after scripted steps | 14 of 14 cases |
| `contrib2-run.cjs` | remaining contribs: floating menu, middle scroll, symbol icons, unusual line terminators, section headers, inline progress, view zones/ZoneWidget, sticky scroll, compared after scripted steps | 15 of 15 cases |
| `diff-run.cjs` | diff editor: DOM structure/classes/geometry, line changes, decorations, view zones, gutter/overview/sash, hide-unchanged regions with outline breadcrumbs, structural-diff command, accessible diff viewer, events and view state in separate Monaco/Ferroedit pages, plus the multi-file wrapper surface (Monaco's standalone wrapper cannot set models) | 28 of 28 cases |
| `gaps-run.cjs` | workspace edits, EditDeltaInfo, doc comments, language defaults and the other remaining-gap surfaces, compared by trace | 20 of 20 cases |
| `languages-run.cjs` | language registration/configuration, selector scoring, custom tokens providers and factories, compared by trace | 16 of 16 cases |
| `glob-run.cjs` | `languages.score` with generated glob patterns, plain and relative, and paths | 60,000 of 60,000 |
| `view-run.cjs` | view: DOM snapshot, pixel screenshot and event trace against the Monaco oracle, plus JavaScript code-action supported state/order and aggregate/locale entry points | 14 of 14 cases, pixel-exact 11 of 11 (enforced) |
| `snapshot-run.cjs` | snapshots and `getNearestChunk` | 614 of 614 steps |
| `tokens-run.cjs` | `monaco.editor.tokenize` | 2024 of 2024 tokenizations |
| `model-tokens-run.cjs` | the tokens of a model through edits | 29 of 29 steps |
| `theme-run.cjs` | `defineTheme`, `setTheme`, `colorize`, `colorizeModelLine`, `colorizeElement`, encoded line tokens, token CSS, drawn token spans | 66 of 66 cases |
| `model-run.cjs` | models shared by two editors: the API of the models, every event in order, bracket colours, background tokenization, scrolling | 88 of 88 cases, and 840 more random cases (seeds 540 to 1019 and 50000 to 50359, less those not compared) |
| `api-run.cjs` | the declarations of milestones 1 and 4: that they exist, enum values, numbers of arguments, members; plus the milestone 9 full-API audit cases | 203 of 203, audit 49 of 49 |
| `codicon-run.cjs` | codicon glyphs | 1 of 1 cases, 823 icons |
| `markdown-run.cjs` | pinned markdown renderer and sanitiser | 16 of 16 cases |
| `minimap-run.cjs` | minimap and overview-ruler rendering | 10 of 10 cases |
| `services-run.cjs` | standalone command/keybinding/notification/dialog services and service overrides | 12 of 12 cases |
| `workers-run.cjs` | pinned language workers, provider registration, diagnostics, editor-worker offload, drop/paste controllers | 67 of 67 cases |

Cursor cases (`cursor-cases.cjs`, `cursor-page.html`, `cursor-side.cjs`) use a real `monaco.editor` instance as
the oracle. Each step runs `editor.trigger` with a Monaco command id, or `setSelections`, and the recorded
result is `getSelections()` as anchor and active position, in cursor order. The cases cover every
`cursorXxx` and `cursorXxxSelect` move in slice A, `selectAll`, `cancelSelection`, `removeSecondaryCursors`,
`insertCursorAbove` and `insertCursorBelow`, with 1 to 3 cursors, merges (overlapping, touching collapsed,
touching non-empty), direction after a merge, CRLF documents, tabs, surrogate pairs, and full-width
characters. Random cases contain 960 multi-cursor steps and 401 cursor-count drops from merging, measured over
the 400-case seed. Every register item is closed. The hand-written cases added in milestone 2 cover batches of
1,100 operations (the `_reduceOperations` path, insertions and touching replacements), a document beyond one
chunk with an insert that crosses the chunk size, and lone surrogates at line ends, between units, in
`setValue`, and in undo and redo.

`model-run.cjs` runs each case in two pages, one with Monaco and one with Ferroedit, and compares the whole logs. A random
case has two models, two editors and 40 steps out of edits, undo and redo, `setValue`, `setEOL`, language changes,
decorations, cursor moves, typing, pasting and `setModel`. By default it runs seeds 0 to 23 and the seeds that once found
a difference; `MODEL_SEED` and `MODEL_COUNT` choose others. The page takes chance out of three things: idle work runs after
the pending frames and the 50 ms timers, the clock stands still in it, and Monaco's highlights of the word at the cursor
are off. In about 1 case of 40 Monaco's own bracket parser fails with `RangeError: Invalid array length` (after an edit it
reads tokens that end before the text of the last line does, and never gets to the end). Those cases are printed as not
compared.

Probe limits: for documents over 2,000 units, the probe samples ranges and positions with a fixed rule that
both sides share. Columns use the edges and midpoint of each line, so one very long line does not multiply the
work. Cases this large are checked less exhaustively than small ones, and the sample is recorded here so that
the limit is visible.

Typing and deletion are covered twice. The cursor cases switch the typing interceptors off and use plain text, to
compare edits and undo stops on their own. `type-run.cjs` compares the whole path, in real languages. Both drive
Monaco's keyboard `type`, which types one grapheme cluster at a time, with a line break as Enter. The harness does not
drive the non-keyboard `type` path, which Monaco sends as one command for the whole text; the bindings tests check its
shape. Undo and redo are covered with the selections after each, and with the undo stops that each command sets.
The harness does not call `pushStackElement` between steps, so the merging of consecutive edits is compared too.

Not covered: the reveal that Monaco runs after each cursor move, which needs the view (milestone 6). The segmenter
cases have no single dot or colon between letters, because the ICU builds of Node and Chromium do not agree on it.

Piece-tree consistency has a separate randomised Rust test, `crates/ferroedit-core/tests/piece_tree_stress.rs`,
that compares the model against a naive reference document over many edits, including inserts above the
65,535-unit chunk size and CRLF documents. It passes 400 seeds locally (`STRESS_SEEDS=400`). It does not
compare with Monaco; the harness does.

Additional gates to build, in order:

1. **Fuzzing.** Random edit sequences over generated documents, with a fixed seed, compared step by step.
   Gates milestones 1 and 2. Started: `randomCases` covers text edits, invalid positions, setValue and
   undo/redo over a small alphabet. Still to add: documents longer than Monaco's buffer
   chunk, operation lists of 1,000 or more edits (the `_reduceOperations` path), and lone surrogates.
   Multi-cursor steps and cursor state after undo are covered by the cursor harness.
2. **API coverage.** One test for each declaration in `editor.api.d.ts`. The count of declarations with no
   test is reported, and must reach zero by milestone 7.
3. **DOM snapshots and pixel screenshots** for rendering (section 4). Gates milestone 6.
4. **Event trace comparison** for input and contrib features. Gates milestones 6 to 8.

## 7. Milestones

Each milestone closes when its gates pass with zero divergences. A milestone does not close with known
divergences.

0. **Measure.** Size of ported vs pinned code. Full list of declarations in `editor.api.d.ts` with coverage
   status. Done. The declarations are listed in `docs/api-declarations.json` by `scripts/api-declarations.cjs`,
   which walks the TypeScript AST: 465 in total, 433 inside the `editor`, `languages` and `worker` namespaces,
   and 31 top-level or global. Each has its owning milestone and its status: the 48 of milestones 1 and 4 are
   `ported`, and the other 417 are `not ported`, although parts of some exist. The earlier figure of 430 was an approximation of the
   namespace members. The compiled line count is 472,224. The ported/pinned split is measured below (from the
   installed `monaco-editor` 0.58.0 `esm/vs` tree, JavaScript lines unless marked).

   | Bucket | What it is | Files | Lines |
   |---|---|---|---|
   | Ported | `vs/editor` (common, browser, contrib) | 650 | 149,558 |
   | Ported | `vs/languages`, Monarch and shared code outside the two folders below | 1 | 89 |
   | Pinned | `vs/languages/definitions` (language definitions, the `basic-languages` data) | 164 | 29,443 |
   | Pinned | `vs/languages/features` (language services and workers: typescript, json, css, html) | 28 | 215,381 |
   | Pinned | `vs/basic-languages`, `vs/language` (entry-point stubs that re-export the two folders above) | 9 | 94 |
   | Pinned | Codicon assets (`base/browser/ui/codicons`, `features/codicon`: CSS and font) | 5 | 156,414 bytes |
   | Pinned | Third-party packages (`marked` 14.0.0, `dompurify`, `@vscode/diff`), size in bytes of their JS, CSS and WASM | 3 | 236,737 + 849,216 + 316,242 bytes |
   | Pinned | `vscode-languageserver-textdocument` (bundled at `esm/external/vscode-languageserver-textdocument`, 1 file) | 1 | 251 lines, 9,742 bytes |
   | Assigned | `vs/base` and `vs/platform` reached from the editor and worker entries, assigned per file in `docs/base-platform-assignments.json` | 319 | (per file) |
   | Assigned | `vs/features` (minus pinned `codicon`), `vs/index.js`, `vs/nls`, assigned in the list below | 78 | (the 77,659 lines cover all 402; per-file split not measured) |

   Not yet classified means the plan has no decision for it. `base` and `platform` are Monaco's own support
   code, not third-party code, so the component table in section 3 does not cover them. Decided by the owner:
   they are **ported to Rust**, not pinned, so the port has no runtime dependency on Monaco's JavaScript for
   them. Browser-facing parts (DOM, events, clipboard) are ported against `web-sys`. Code that only the full
   VS Code app uses is not part of this port's early milestones and is moved to milestone 10. Every file in the 402 is now assigned. `vscode-languageserver-textdocument` is measured in the table above; it
   is bundled inside `monaco-editor` and needs no separate install. The `vs/languages/definitions` path is the
   current name of the `basic-languages` data that section 3 names.
   Second pass, from the import graph of `esm/vs` (static `import` and `export ... from` only): all 319 `base`
   and `platform` files are reached from the editor entry points `editor.api.js`, `editor.main.js` and the two
   worker entries (`editor.worker.js`, `editor.worker.start.js`). None is reached only from `vs/index.js` or
   `vs/features`, so by static reachability milestone 10 has no `base` or `platform` files yet. Static
   reachability can over-count (an imported service may never run in the editor), so this is an upper bound.
   Assignment of the 78 remaining `.js` files (`vs/features` minus `codicon`, which is pinned, plus `vs/index.js`
   and `vs/nls`). Each goes to the milestone that owns its behaviour:
   - Milestone 3 (cursors, selections, edits, typing): 10 files, `anchorSelect`, `caretOperations`, `cursorUndo`,
     `indentation`, `insertFinalNewLine`, `lineSelection`, `linesOperations`, `multicursor`, `wordOperations`,
     `wordPartOperations`.
   - Milestone 5 (tokenisation): `tokenization`.
   - Milestone 6 (view and input): 18 files, including `clipboard`, `codeEditor`, `contextmenu`, `dnd`,
     `dropOrPasteInto`, `gpu`, `stickyScroll`, `toggleTabFocusMode`, `placeholderText`.
   - Milestone 7 (contrib features): 34 files, including `find`, `folding`, `hover`, `suggest`, `rename`,
     `snippet`, `format`, `diffEditor`, `semanticTokens`.
   - Milestone 9 (API and aggregate): `register.all.js`, `register.all.d.ts`, `index.js`.
   - Locale data (`vs/nls/lang`, 13 files): assigned to milestone 9 and ported as data, following the
     decision to port everything that is not VS Code-only (no runtime dependence on Monaco's JavaScript).
1. **Text buffer.** Piece tree ported. Gates: text-model cases and fuzzing identical; D-3 and D-4 closed.
   D-1 is already closed. **Status: gates met** for the cases and fuzzing listed in section 6; D-3 and D-4
   are closed. `setEOL` is reachable from the API (`TextModel.setEOL`, with the change it emits and the undo
   stack left alone) and is covered by four value cases. `normalizeEOL` is the piece tree's internal rewrite
   that `setEOL` calls, so it is covered through `setEOL`. Search
   (`findMatches*`), snapshots and `getNearestChunk` are ported too (section 10).
2. **Edits and undo.** `executeEdits`, `pushEditOperations`, undo/redo with cursor restoration, and undo
   coalescing. Gates: edit and undo cases and fuzzing identical, including coalescing of word characters.
   Includes `editStack.js` in full (`compressConsecutiveTextChanges`, `_applyUndoRedoEdits`) to close D-2,
   and the `_reduceOperations` path for 1,000 or more operations.
   **Status: gates met.** D-2 is closed. The reduction path (1,000 or more operations) has its own value cases.
   Word-character coalescing is covered by the cursor suite's typing and undo cases, and the no-stop cases cover
   `pushEditOperations` joining the open undo element.
3. **Cursors and selections.** Multi-cursor, column selection, word and line movement, every `CursorMove`
   command. Gates: cursor cases identical, including selection state after each operation.
   **Status: done**, with the moves that need a view model moved to milestone 6 (section 10). What each part covers:
   - `cursorMove`, done (`cursor_move.rs`, `cursor.rs`, `editor.rs`, the wasm `cursorMove(args)` binding):
     `CursorMove.parse` (an absent or unknown `to` does nothing and records no undo stop; `value` defaults to 1
     when absent or zero), the `CursorMoveImpl._runCursorMove` undo stop, and `simpleMove` for left, right, up,
     down, the blank-line moves, and the five wrapped-line column directions. Counted left and right clip the
     shifted column to the line, then take one step, as `MoveOperations.moveLeft` and `moveRight` do. Half-line
     moves use `Math.round(length / 2)`. The folded-line unit moves by the delta from the folded-line target, and
     a zero delta returns the cursor unchanged, keeping its selection, as Monaco does. Monaco's view state is kept
     as well: `CursorState.view` holds the raw view coordinates when the model had to validate them, which is a
     column inside a surrogate pair (the wrapped-line centre column can land there). The view-coordinate commands
     (`cursorLeft`, `cursorRight`, `cursorUp`, `cursorDown`, the page moves, `cursorHome`, `cursorEnd`, the wrapped
     directions, and the column-select default rectangle) read that view state, and the model-coordinate commands
     read the model. Found by the harness at seed 20242839. Viewport directions (`viewPortTop`, `viewPortCenter`,
     `viewPortBottom`, `viewPortIfOutside`) are parsed and refused, because they need the scroll position; the
     wasm binding throws for them.
   - Slice B (done, `word.rs`): the `cursorWordStartLeft`, `cursorWordEndLeft`, `cursorWordLeft`,
     `cursorWordAccessibilityLeft` and `Right` forms with their select forms, and `cursorWordPartLeft` and
     `cursorWordPartRight`. Ported from `WordOperations` and `WordPartOperations`, with the default
     `wordSeparators` option. With `wordSegmenterLocales` the words come from the platform's `Intl.Segmenter`, which the
     wasm layer calls (`WordSegmenter`), as Monaco does. `wordSeparators` is configurable (`setWordSeparators`); the
     accessibility variants (`cursorWordAccessibilityLeft/Right` and their `Select` forms) always use the default
     set, as Monaco's `wordOperations.js` does, so the option does not reach them.
   - Slice C, done (`edit_ops.rs`, and the push path in `model.rs`): keyboard `type` with the typing
     interceptors off (`TypeOperations.typeWithInterceptors`), `ReplaceCommand` cursor placement with the
     `CommandExecutor` loser rule, `deleteLeft` and `deleteRight` with indentation tab stops (`getDeleteLeftRange`,
     `getDeleteRightRange`), Enter with `autoIndent` none, and the
     `trimAutoWhitespace` trim that `_pushEditOperations` applies before each pushed batch. The non-keyboard
     `type` (`typeWithoutInterceptors`) is `typeText`, one command for the whole text.
   - Tab and outdent, done (`indent.rs`, `tracking.rs`): `TabOperation`, `ShiftCommand` with and without tab
     stops, the stickiness rules of tracked selections (`nodeAcceptEdit`), and `_selectionStartColumnStaysPut`.
     A batch with a tracked operation is not reduced, as `_isTracked` requires.
   - Undo grouping and undo and redo cursor state, done (`editor.rs`, `edit_ops.rs`): `_prevEditOperationType`
     is kept by the editor, and each keystroke, typed string and delete gets the undo stop Monaco gives it
     (`shouldPushStackElementBetween`, `DeleteLeft` and `DeleteRight`). Tab and outdent push an undo stop
     before and after, whether or not they change text. An outside change to the document (`setValue`, undo,
     redo) resets the previous operation type.
   - Paste, done (`paste.rs`): `TypeOperations.paste` and `PasteOperation` (spread over cursors, shared
     `pasteOnNewLine` flag, `_distributePasteToCursors`), `ReplaceCommandThatPreservesSelection` with
     `forceMoveMarkers`, and `ColumnSelectionPasteCommand` for a block paste. Every `ReplaceCommand` batch is
     tracked, as Monaco's `addTrackedEditOperation` makes it, so it is not reduced.
     `multiCursorPaste: 'full'` is covered. `overtypeOnPaste` has no effect in Monaco 0.58: it needs the overtype input
     mode, and nothing in the package can turn that mode on (`common/inputMode.js` has a getter and no setter).
   - Column selection and page moves, done (`column_select.rs`, `editor.rs`): `ColumnSelection.columnSelect`
     and its left, right, up and down moves, the mouse `ColumnSelect` form, the rectangle kept between moves and
     cleared by any cursor change (but not by `setValue`, as Monaco's flush branch does not clear it). Page moves
     are `_moveUpByViewLines` and `_moveDownByViewLines` with the page size; `setLayout` takes the editor height
     and line height, as `CursorConfiguration` does. With word wrap and folding off, view lines are model lines.
   - Typing interceptors and Enter, done (`typing.rs`, `auto_indent.rs`, `brackets.rs`, `language_config.rs`,
     `language_support.rs`): auto indent, overtyping, auto closing, surrounding, electric characters, and Enter with the
     enter rules and indentation rules of every bundled language.
   - Composition, done (`typing.rs`, `editor.rs`): `compositionStart`, `compositionType`, `replacePreviousChar` and
     `compositionEnd`, with the interceptors that run when a composition ends. The browser layer sends them as
     `textAreaEditContextInput.js` does, without its cases for Android and for long-press accents on macOS, which
     belong to milestone 6 with the rest of the input layer (the native `EditContext`, the visible text area, and the
     content for screen readers).
   - Cut and copy, done (`clipboard.rs`): `DeleteOperations.cut`, `getPlainTextToCopy` with `emptySelectionClipboard`, and
     the metadata of a copy (`isBlock`, `multicursorText`, `isFromEmptySelection`). The HTML text of a copy
     (`copyWithSyntaxHighlighting`) needs themes, and is not ported.
   - Editor actions, done (`actions.rs`, `lines.rs`, `move_lines.rs`, and the other modules they use): the commands of
     `anchorSelect`, `caretOperations`, `cursorUndo`, `indentation`, `insertFinalNewLine`, `lineSelection`,
     `linesOperations`, `multicursor`, `wordOperations` and `wordPartOperations`, with the marks of the other
     occurrences of the selection and `autoIndentOnPaste`.
     Known gaps: `indentUsingTabs`, `indentUsingSpaces` and `changeTabDisplaySize` are not ported, because they
     need the quick-pick list (milestone 7); the state of the find widget is not read (milestone 7); the marks use the
     colours of the default light theme; and the actions have no default keys until the keybinding service is ported.
     There is no registry of the editor options yet (milestone 6), so two things differ from Monaco: an option that is
     set to its default value counts as a changed option, and a change of the layout does not. This only matters for the
     first change of the options after the editor opens, which is when Monaco's `AutoIndentOnPaste` starts to listen.
   - `wordSeparators`, done (`word.rs`, `cursor.rs`, `editor.rs`, the wasm `setWordSeparators`): the option is
     read per command, and the accessibility word moves use the default set. Verified by fixed cases and the random
     cases where a custom set is used for every fifth case.
   - `trimWhitespaceOnDelete`, done (`edit_ops.rs`, `cursor.rs`, `editor.rs`, the wasm `setTrimWhitespaceOnDelete`):
     at a line end, delete right removes up to the first non-whitespace column of the next line, when the current
     line has content and the next line has some, as Monaco's `getDeleteRightRange` does. Verified by four fixed
     cases and the random cases where it is on for every third case.
   - Sticky tab stops, done (`cursor.rs`, `edit_ops.rs`): `AtomicTabMoveOperations.atomicPosition` for the left
     and right directions, `leftPositionAtomicSoftTabs` and `rightPositionAtomicSoftTabs`, and the `stickyTabStops`
     option (`setStickyTabStops` in the wasm API). Left and right moves and delete right honour it, as Monaco's
     `MoveOperations.left` and `right` and `getDeleteRightRange` do. The `Nearest` direction is the mouse path and
     is ported with the mouse (milestone 6). Verified by four fixed cases and the random cases where
     `stickyTabStops` is on for every third case. Porting this found an existing gap: delete right ignored the
     config.
   - Grapheme clusters, done (`grapheme.rs`, `grapheme_table.rs` generated by
     `scripts/generate-grapheme-table.cjs` from Monaco's `base/common/strings.js` break table): `GraphemeBreakTree`
     lookups, `breakBetweenGraphemeBreakType` with Monaco's simplified rules (no regional-indicator pairing, so three
     indicators in a row form one cluster, as in Monaco), `nextCharLength`, `prevCharLength`, and the visible-column
     widths that `CursorColumns` uses. Verified by the cursor harness, which now samples combining marks, ZWJ
     families, flags and Hangul or Devanagari sequences in its random documents.
   - Moved to milestone 6: wrapped-line moves with word wrap on, folded-line moves with folding on, and the viewport
     moves (`viewPortTop`, `viewPortCenter`, `viewPortBottom`, `viewPortIfOutside`). With wrapping and folding off the first
     two are model-line moves, and those are ported.
4. **Models and API.** Models, decorations, markers, model events, and the declarations of `editor.api.d.ts`
   that belong to models. Gates: API coverage for these declarations, zero divergences.
   **Status: gates met.** `api-run.cjs` and `model-run.cjs` (section 6) are the gates. What each part covers:
   - Milestone 4 slice A, done: the interval tree (`interval_tree.rs`), a port of Monaco's `intervalTree.js`
     (`IntervalNode`, `IntervalTree`, the red-black insert and delete, `acceptReplace`, `nodeAcceptEdit`, the
     searches, `normalizeDelta`). It is verified on its own by replaying 9,120 operations generated by
     `scripts/gen-interval-tree-fixture.cjs` from Monaco's real module, in `tests/conformance`-style fixtures under
     `tests/fixtures/interval-tree/` and the Rust test `tests/interval_tree_conformance.rs`. The fixture covers
     stickiness, owner filters, validation and margin filters, collapse on replace, and deletion from the start of
     the document; two deliberate mutations are caught. The `range` cache that Monaco
     keeps on each node is left out, because it changes no result.
   - Milestone 4 slice B, done (`decorations.rs`, `web/decorations.js`): the model keeps decorations in three interval trees as
     Monaco's `DecorationsTrees` does (normal, overview ruler, injected text), routed by options, and searches
     concatenate them in that order. Ported: `deltaDecorations` (id reuse), `changeDecoration` range and options
     (a node moves tree only when Monaco would move it), `removeDecoration`, `removeAllDecorationsWithOwnerId`,
     `getDecorationRange`, `getDecorationOptions`, `getDecorationsInRange` with its owner, validation and font
     filters, `ModelDecorationOptions` normalisation (empty strings absent, class names cleaned), the derived node
     flags (validation class names, glyph margin, font), and the `AlwaysGrows` default for missing stickiness.
     Verified by `tests/decorations.rs` (8 tests) and by the browser oracle: 356/356 value cases, of which ten
     cover decorations (`delta`, `query`, `changeOptions` steps). The options that only the
     view uses are kept and given back with Monaco's defaults, and the change events (with the parts of the editor that a
     change affects) come in Monaco's order.
   - Milestone 4 markers, done (`markers.rs`): the `MarkerService` of `markerService.js`:
     `changeOne` (an empty list removes the entry), `changeAll`, `removeAllMarkers`, and `read` with owner,
     resource, severity mask and take, in Monaco's iteration order. `_toMarker` sanitising is ported (a marker
     without a message is dropped; positions are made consistent). Verified by four browser-oracle cases (360/360
     value cases). Not ported: `_filteredResources` (nothing in this build sets it) and the owner-only read,
     which the oracle does not cover because the page's marker service is global; the cases use one resource each.
   - Milestone 4 model options, done (`indentation.rs`, `model_options.rs`): Monaco's `indentationGuesser.js`
     (`guessIndentation` over the first 10,000 lines, `spacesDiff`, alignment rules, the 2-over-4 rule) and
     `TextModelResolvedOptions` (`tabSize` and `indentSize` clamped to at least 1, the `'tabSize'` link,
     `insertSpaces`, `defaultEOL`, `trimAutoWhitespace`, `bracketPairColorizationOptions`). Creation applies the
     standalone `createModel` defaults, including `detectIndentation`; `updateOptions` keeps absent fields and
     fires `onDidChangeOptions` only when the resolved options change (Monaco's `equals`, which also compares the
     link flag); `detectIndentation` applies the guess with the numeric indent size. Verified by 16 browser-oracle
     cases and the `modelOptions` and `events.options` state, so 392/392 value cases.
   - Editor follows the model's options, done (`editor.rs`): the cursor configuration's `tabSize`, `indentSize`
     and `insertSpaces` are copied from the model after creation, `updateOptions` and `detectIndentation`, as
     Monaco's cursor configuration reads them. Verified by four cursor cases (two detect the indentation from
     the text, two set explicit sizes) and the cursor suite at 503/503.
   - Marker change events, done (`markers.rs`, the wasm `takeMarkerChanges`): `onDidChangeMarkers` reports the
     changed resources, merged per tick as Monaco's `MicrotaskEmitter` merges them. Verified by three oracle cases
     (392/392 value cases); the oracle reads the event after one macrotask.
   - Model registry and creation options, done (`model_registry.rs`, `model_options.rs`, `web/model.js`): creation by URI
     with the duplicate-URI refusal, `getModel`, `getModels` in creation order, `dispose` with `onWillDisposeModel` before
     removal, `onDidCreateModel`, and the language of a model from its argument, its URI or its first line
     (`language_detection.rs`). The creation options of a model follow its language and the global settings, as
     `ModelService` does.
   - Attach lifecycle, done (`model.rs`, `editor.rs`, the wasm `attachModel(uri)`, `detachModel`,
     `isAttachedToEditor`, `disposeModel`, `takeModelChanges`): `onDidChangeAttached` fires when the first editor
     attaches and when the last detaches, `onWillDispose` fires on dispose, and the editor's `onDidChangeModel`
     reports (old URI, new URI). An attach starts with fresh cursors, as Monaco builds a new view model on each
     `setModel`. Verified by the cursor suite (505/505) with attach, detach and dispose steps. The Monaco page creates
     its editor with `model: null`, so the first `setModel` has no old model.
   - Shared models, done (`shared_model.rs`, `web/model.js`, `web/outgoing.js`): a model with several editors, each with its
     own cursors, and with none. The events of the models and the editors come in Monaco's order, also when a listener
     changes the model. An undo or redo that no longer fits the text (after `applyEdits`) is reported to the error handler
     and the history is dropped, as `UndoRedoService._onError` does.
   - Bracket pairs, done (`bracket_tree.rs`, `bracket_colors.rs`): a port of `bracketPairsTree/*`. The tree is kept and
     changed with each edit, as Monaco's is, because the colours right after an edit depend on the nodes that it reuses.
   - Background tokenization, done (`model_tokens.rs`, `web/model.js`): the idle work of `DefaultBackgroundTokenizer`, the
     lines that come into view after 50 ms, and the guessed tokens of lines whose earlier lines have none
     (`tokenizeHeuristically`).
   - The parts of the view that these depend on, ahead of milestone 6 (`web/reveal.js`, `web/ferroedit.js`): the vertical part of
     every `revealLine` and `revealPosition` function, `scrollBeyondLastLine`, the scroll position that a short text cannot
     reach, and the position that an editor keeps when another one edits the text.
   - Recorded limits. A listener that runs inside a call of several operations sees the text after all of them. The
     cursor events of editor actions have the id of the action as their source, and Monaco has other sources for a few.
     A column selection reveals all its cursors, and Monaco the last one. Decorations that Monaco's own
     contributions add (matching brackets, occurrences of a word, folding) come with those contributions in milestone 7.
     Where Monaco fails with an error of its own in the bracket parser, the port reads the rest of the line as text.
5. **Tokenisation and themes.** Monarch ported. Gates: token output identical for every bundled language
   definition on a fixed corpus.
   - Milestone 5 slice A, done (`js_regex.rs`): a JavaScript `RegExp` engine over UTF-16 code units, following
     ECMA-262 22.2 and the Annex B rules for non-unicode patterns. Monarch's rules are JavaScript regular
     expressions, so their match results have to be JavaScript's, not those of another engine. Supported:
     alternation, capturing, non-capturing and named groups, greedy and lazy quantifiers, classes and class
     escapes, `\b \B`, control, hex, unicode and identity escapes, numbered and named back references, lookahead
     and lookbehind (matched backwards, as the spec does), and the flags `i m s u`. Verified by
     `tests/js_regex_conformance.rs` against Node's `RegExp` on 20,000 generated cases per seed (the committed
     fixture is seed 20260101; five seeds, about 100,000 cases, matched during development). Generated by
     `scripts/gen-js-regex-fixture.cjs`.
     Two known differences, recorded rather than hidden: V8 does not always back up a search that starts inside a
     surrogate pair, and it treats positions inside a pair inconsistently across constructs. The spec defines
     neither case precisely and Monarch never reaches them (every rule is anchored at the start of a substring),
     so the fixture keeps unicode cases with astral characters anchored at index 0 and records no start inside a
     pair. Unicode-mode case-insensitive matching uses Rust's `char` case mapping, not the spec's simple case
     folding table (see the module note).
   - Milestone 5 slice B, done (`monarch.rs`, `model_tokens.rs`, `unicode_props.rs`, `scripts/gen-monarch-definitions.cjs`,
     `scripts/gen-js-unicode-properties.cjs`): the Monarch compiler and classic lexer, with embedded languages
     (`nextEmbedded`, nested tokenizers, `@pop` leaving), the language registry (every id Monaco registers, aliases and
     MIME types resolved as `languagesRegistry` does), `monarchTokenize` for `monaco.editor.tokenize`, the model's
     language and its cached line tokens (`line_tokens`, invalidated from the first changed line on), `\p{...}` in
     `js_regex`, and the wasm model bindings (`createModel` with a language, `setModelLanguage`, `setModelValue`,
     `applyModelEdit`, `modelLineTokens`). Verified by:
     `tests/conformance/tokens-run.cjs`: 2024 of 2024 tokenizations match `monaco.editor.tokenize` (92 registered
     languages, including `plaintext` and `json`, over 11 corpus files of real source, before and after the first
     JSON model); and
     `tests/conformance/model-tokens-run.cjs`: 29 of 29 model steps match, where each step's tokens for every line
     equal the Monaco oracle over the whole text, and the language-change events match.
     Known gaps, recorded: the corpus has no sample for most languages' less common constructs, so a difference in
     one of them would not show; `\p{Script=...}` and other properties outside the general categories and the
     listed binary properties are rejected; `\p` under `i` does not canonicalise members; log actions produce no
     output (Monaco writes them to the console); and the model comparison uses the classic tokens of the whole
     text, which is what Monaco's lazy tokenization must equal.
   - Milestone 5 slice C, done (`token_theme.rs`, `data/themes.json`, `scripts/gen-themes.cjs`): the token
     theme (rule parsing, the trie, the colour map, standard token types), the four built-in themes extracted
     from Monaco's `themes.js` with their colour ids resolved, and the standalone theme service: `defineTheme`
     and `setTheme` with Monaco's validation, unknown-name fallback, refresh on redefining the current theme,
     inheritance, `encodedTokensColors`, the injected `editor.foreground`/`editor.background` rule (including
     Monaco's write into a base theme's rules), and high-contrast auto-detection from `forced-colors`.
   - Milestone 5 slice D, done (`monarch.rs`, `line_tokens.rs`, `model_tokens.rs`): the modern encoded token
     collector and `LineTokens`. Encoded metadata carries the language id (`LanguageIdCodec`: `plaintext` 1,
     `json` 2, then the Monarch definitions in registration order), the standard token type, the
     balanced-brackets bit per token, the font style and the colour-map indices. A model's encoded tokens are
     derived from its classic tokens with the seams an embedded region leaves, the default metadata for a
     blank or untokenized line, and the null tokenization of a too-long line. A change of theme resets every
     model's tokenization, as Monaco's colour-map change does.
   - Milestone 5 slice E, done (`colorize.rs`, `web/theme.js`, `web/ferroedit.js`): `colorize`,
     `colorizeModelLine` and `colorizeElement` with Monaco's line renderer (tab expansion, escaping, RTL
     isolation, splitting long tokens), the `.monaco-colors` stylesheet, the editor `theme` and
     `autoDetectHighContrast` options, and drawing the visible lines as `mtk` token spans. The demo opens in
     `vs-dark` with the `rust` language. Verified by `tests/conformance/theme-run.cjs`: 57 of 57 cases match
     Monaco, covering the built-in and defined themes, illegal names, bases and token colours, redefining the
     current theme, `encodedTokensColors`, colorize over edge-case text, encoded line tokens of JavaScript,
     HTML, Rust, JSON, plaintext and a too-long line, a theme change resetting a model's tokens, the token
     CSS, and the drawn spans and root class of an editor before and after `updateOptions({theme})`.
     Known gaps, recorded: the registered colour defaults (439 colours in the full `editor.main` graph) and
     the theming participants' CSS rules are not ported, so `.monaco-colors` holds only the colours a theme
     defines, as `--vscode-…` variables, and the token classes; a colour only a default would give (selection
     and cursor colours among them) falls back to a fixed value in the browser layer. The codicon stylesheet
     that prefixes Monaco's `.monaco-colors` is milestone 8. `editor.remeasureFonts` (owner 5 in
     `docs/api-declarations.json`) is not ported; it belongs with the view's font measurement in milestone 6.
     The HTML text of a copy (`copyWithSyntaxHighlighting`) is still not ported: its generation needs the
     encoded tokens and colour map, which now exist, and its clipboard write path is milestone 6. A theme
     data object whose `rules` hold a non-object entry, or whose `colors` hold a non-string value, is read
     leniently where Monaco throws.
6. **View and input.** DOM renderer, scrolling, wrapping, line numbers, gutters, decorations, keyboard,
   mouse, IME, clipboard, drag-and-drop, ARIA tree. Folding is milestone 7, diff/multi-diff milestone 8,
   and the GPU renderer is dropped (owner rulings above). Gates: section 4 gates, zero divergences.
   Implemented (`crates/ferroedit-core/src/view_model.rs`, `crates/ferroedit-wasm/src/view.rs`,
   `crates/ferroedit-wasm/css/`, `web/ferroedit.js`, `web/editor-options.js`, `web/enums.js`): the Rust DOM
   view via `web-sys` with Monaco's skeleton and class names (`.monaco-editor` role `code`,
   `.overflow-guard`, textarea `.inputarea` with Monaco's ARIA attributes, `.margin` with glyph margin,
   margin view zones/overlays and glyph-margin widgets, `.monaco-scrollable-element` with
   `.lines-content`, view overlays, rulers container, view lines, cursors layer, custom scrollbar
   sliders and overview-ruler canvas, overlay widgets with the sticky-scroll widget) and Monaco's CSS
   verbatim; view model and layout arithmetic in the core (options and defaults, font-size validation,
   line-height derivation, wrapping, layout widths, visible range, reveal scrolling); font measurement
   with a DOM probe and `editor.remeasureFonts`; lines as `mtk` token spans with inline/line/glyph/lines
   decorations, line numbers (on, off, relative, interval) with active-line highlighting, current-line
   overlay, indent guides, selections and cursors (line, block, underline, line-thin; blink styles);
   scrolling with a virtualised window, word wrap (on, bounded, wordWrapColumn), sticky-scroll lines
   with their text, generic view zones with reserved height, and custom scrollbar sliders over a
   hidden native bar; keyboard commands and registered
   keybindings/commands/actions, mouse click/drag/double/triple-click, Alt-click multi-cursor, shift
   extend, margin line selection, context menu, wheel zoom; IME composition through the textarea,
   clipboard copy/cut/paste including `copyWithSyntaxHighlighting` HTML and `vscode-editor-data`
   metadata, and drag-and-drop text insertion; the options registry (`EditorOption` ids and
   `EditorOptions` generated from Monaco's typings and settings, `getOption(id)`,
   `onDidChangeConfiguration` with `ConfigurationChangedEvent`); the milestone 6 enums; and editor API
   additions (focus/blur/mouse/context-menu/scroll/paste/configuration events, `getLayoutInfo`,
   `getVisibleRanges`, `getScrolledVisiblePosition`, `saveViewState`/`restoreViewState`, `addCommand`,
   `addAction`/`getAction(s)`, `getContribution`, `createDecorationsCollection`, `changeViewZones`,
   content/overlay/glyph-margin widgets, `getFontInfo`, `getTargetAtClientPoint`, scroll getters and
   setters) plus the global command/action/keybinding/link-opener/editor-opener registries. Of the 184
   milestone 6 declarations in `docs/api-declarations.json`, 38 are now recorded ported (the enums,
   `EditorOption`/`EditorOptions`, `ConfigurationChangedEvent`, `ApplyUpdateResult`, `create`,
   `getEditors`, `onDidCreateEditor`, and the global registries); the rest are interfaces and types
   whose behaviour is only partly covered, or the deferred diff/worker declarations, and stay recorded
   not ported. Verified by `tests/conformance/view-run.cjs` (12 of 12 snapshot/event-trace cases) with
   the existing suites green (see section 10).
   Known gaps, recorded: screenshots are not yet pixel-exact (0 of 11 in the view gate; the remaining
   difference is scrollbar/overview-ruler painting, current-line and selection colours that only the
   registered colour defaults would give, and text antialiasing); the minimap is a placeholder element
   with no rendered content, so minimap section headers are computed as decorations but not drawn;
   a view zone's `afterColumn` does not place it after a wrapped segment of its line, and
   content/overlay/glyph-margin widgets are positioned approximately; the context menu is built by
   the JavaScript shell, not the Rust view, and several of
   its actions belong to milestone 7; whitespace rendering marks whole whitespace segments with `mtkw`
   rather than Monaco's per-character rendering, and control characters are not rendered specially;
   wrapping breakpoints and the wrapping column are approximated from the measured character width
   rather than Monaco's full break-opportunity computation; the glyph-margin lane count is taken from
   the rendered window's decorations; smooth scrolling, the EditContext input path, screen-reader
   content beyond the textarea ARIA attributes, and touch input are not ported; `FontInfo`,
   `BareFontInfo` and `EditorZoom` are not exported as Monaco's classes (`getFontInfo` returns a plain
   object); diff/multi-diff editors and `createWebWorker` throw or return empty, deferred to
   milestone 8.
   Performance, measured (`tests/bench/RESULTS.md`, 50,000-line JavaScript document, 5 reps, medians;
   before is the milestone 6 run, after is `muse/large-file-perf` at `056ffa8`): the large-file fixes
   (brackets scanned directly instead of through the bracket regex; the bracket-tree flush split so
   reading the shown tree no longer flushes the tree with tokens while the initial tree is shown;
   post-edit renders coalesced into one shared frame with encoded tokens cached per line; token-store
   allocations dropped on the typing path; the tokenization a multi-character type forces bounded to
   the lines typing reaches in large documents, with whole-document tokenization kept for documents of
   at most 16K units) moved initial render from 845.9 ms to 215.4 ms (Monaco 190.6 ms in the after
   run, 193.2 ms before), typing busy per keystroke from 47.12 ms to 36.83 ms median and 56.71 ms to
   44.83 ms p95 (Monaco 15.14 ms and 64.46 ms after), and keydown-to-painted from 35.1 ms to 28.3 ms
   median and 39.5 ms to 33.0 ms p95 (Monaco 24.9 ms and 60.2 ms after); module/WASM load stayed
   104.5 ms against Monaco's 344.3 ms. Scroll did not improve: sync `setScrollTop` is 4.80 ms median
   and 8.51 ms p95 per 400px step (4.70 ms and 6.86 ms before) against Monaco's 0.20 ms and 0.60 ms,
   while frame-interval p95 (24.24 ms against 80.21 ms), frames over 33 ms (0 against 41) and
   main-thread busy per step (17.60 ms against 33.57 ms) remain better than Monaco's; the sync
   keydown+input handler is likewise still slower (8.40 ms median against 3.55 ms), and DOM nodes in
   the editor subtree rose from 547 to 683 against Monaco's 392 at the same 37 rendered `.view-line`
   elements. An adaptive background-tokenization batch (scheduling time-box) was tried and reverted:
   smaller `tokenizeSome` batches split the token-change notification into more
   `onDidChangeDecorations` events, so the batch size is observable in the event stream and the fixed
   twenty-line batch stays until the event granularity can be preserved. Remaining performance gaps,
   recorded: tokenization still runs on the main thread where Monaco's runs in its editor worker
   (worker tokenization not done), which is behind the typing-busy and sync scroll/handler costs
   above; and the pixel gate above (0 of 11 pixel-exact) is unchanged by these fixes.
7. **Contrib features**, one at a time, in the order of their usage: find and replace, folding, suggest,
   hover, code actions, rename, formatting, go to definition/references/document symbols, and the
   rest of `esm/vs/editor/contrib`. Gates: per-feature
   cases and event traces identical.
   Find and replace is landed: the state machine, search, decorations and replace semantics in
   `crates/ferroedit-core/src/find.rs` (a port of `findModel.js`, `findState.js`, `findDecorations.js` and
   `replacePattern.js`, including the 19999-match limit, the overview-ruler approximation decorations,
   regex capture substitution with case operations, preserve case, in-selection scoping, the large
   replace-all path and the multi-cursor session overrides), the widget DOM in
   `crates/ferroedit-wasm/src/find_widget.rs` (Monaco's structure, classes and ARIA, with its CSS copied
   verbatim), and the controller glue in `web/ferroedit.js` (actions and keybindings with Monaco's ids,
   seeding, history, persisted toggles, the find-options flash, go-to-match). `find-run.cjs` compares
   36 scripted cases against Monaco step by step: widget DOM, inputs and focus, toggles and buttons,
   matches count, model value, selections, find decorations and the event trace. Recorded gaps:
   codicon glyphs are not drawn (the font is milestone 8; the classes match); the overview ruler is
   not painted (milestone 6 gap), although the decorations carry Monaco's overview and minimap
   options; `globalFindClipboard` (macOS) is not read; the
   go-to-match runs over the quick-input service's input box (see quick access below); research is
   synchronous where Monaco delays it for models too large for syncing, and
   replace-all has no too-large-for-heap warning; the accessibility help dialog and screen-reader labels
   beyond the matches-count alert are not ported; narrow-editor responsive classes and the sash are
   implemented but not oracle-verified, and pixel parity of the widget is not gated.
   Folding is landed: the regions, hidden areas, decorations and action semantics in
   `crates/ferroedit-core/src/folding.rs` (a port of `foldingRanges.js`, `foldingModel.js`,
   `indentRangeProvider.js`, `syntaxRangeProvider.js`, `foldingDecorations.js` and
   `hiddenRangeModel.js`, including the sanitize-and-merge rules that keep collapsed and manual
   ranges across recomputations, the marker and offSide indent provider, the region limit, and
   Monaco's go-to-next-fold quirk at the last region), the controller glue in `web/ferroedit.js`
   (the debounced recomputation that folding actions wait for, `registerFoldingRangeProvider`
   with selector matching and `FoldingRangeKind`, the actions and CtrlCmd+K chords with Monaco's
   ids and labels, gutter and line-end mouse clicks, reveal-cursor unfolding, and the view-state
   memento), and the hidden-line view mapping (rendering, scrolling, line numbers, reveal,
   `getVisibleRanges`, mouse hit-testing and cursor movement skip hidden lines; the collapsed
   ellipsis and gutter controls render with Monaco's classes and `folding.css` verbatim).
   `folding-run.cjs` compares 25 scripted cases against Monaco step by step: visible lines and
   line numbers, gutter controls, folding decorations, visible ranges and scroll, selections,
   actions and the event trace, covering nested indent folding, markers, block comments, imports
   by default, manual ranges, fold/unfold all/except/recursive/levels, go-to folds, edits inside
   and around folds, cursor movement across hidden lines, the options off/always/never cases,
   provider ranges and the keybindings. Recorded gaps: codicon glyphs are not drawn (the font is
   milestone 8; the classes match); the minimap and overview ruler are not painted (milestone 6
   gaps), although the decorations carry Monaco's minimap options; a superseded provider
   collection is discarded rather than cancelled through the token; the chord handling covers the
   folding chords only, with no chord timeout (the keybinding service is a milestone 6 gap);
   wrap breakpoints keep their milestone 6 gap where they meet hidden lines; and pixel parity of
   the gutter controls is not gated.
   Suggest is landed: the fuzzy scoring, filtering, sorting and snippet expansion in
   `crates/ferroedit-core/src/suggest.rs` (a port of `filters.js` fuzzy scoring with the graceful
   typo permutations, `completionModel.js` filtering with `filterText`/`sortText`, the snippet
   comparator and preselect-in-top-score-group selection, the `wordDistance` locality bonus, the
   word-based `$textualSuggest` word collection, and `snippetParser.js` tabstops, placeholders,
   choices, variables and transforms), the widget DOM in
   `crates/ferroedit-wasm/src/suggest_widget.rs` (Monaco's list, icon label, status bar, details
   overlay, sashes and scrollbars with `suggest.css` and `snippetSession.css` verbatim), and the
   controller glue in `web/ferroedit.js` (`registerCompletionItemProvider` with selector matching,
   trigger characters, resolve, incomplete retriggering, quick suggestions by token type,
   word-based suggestions in all modes, commit characters, accept on Enter/Tab/alternative,
   insert/replace ranges, `additionalTextEdits`, tab completion with alternatives, selection
   memory, the details toggle/focus and explain mode, and a snippet session with mirrored
   placeholders, choices and variables). `suggest-run.cjs` compares 48 scripted cases against
   Monaco step by step: widget classes, geometry, rows with highlights, icons, signatures,
   details labels, focus and ARIA labels, the status bar, the details pane, the model value,
   selections, actions and the provider/event trace, covering manual and trigger-character
   triggering, quick suggestions on/off and in strings/comments, word-based on/off/matching
   documents, preselect, sort/filter text, fuzzy order, page navigation, resolve, incomplete
   retrigger, snippet tabstops/choices/mirrors, additional edits, insert/replace, commit
   characters, accept-on-Enter modes, deprecated and kind filters, snippet suggestion ordering,
   selection mode, tab completion, mouse accept, the empty and frozen states and filtering as
   you type. Recorded gaps: codicon glyphs are not drawn (the font is milestone 8; the classes
   match); markdown documentation is shown as plain text (the markdown renderer is milestone 8);
   the locality bonus scans words with the default word definition rather than the language's
   `wordPattern`; the overtyping capturer is not ported (`onlySnippets` tab completion needs no
   special case standalone: Monaco's tab-completion precondition requires the config to equal
   `on`, so it is inert there and here); inline-completion interaction is landed with inline
   completions below; file/folder icon-theme classes, the generated list colour style and pixel parity
   are not gated; widget size and selection memory persist only in memory; unknown snippet
   variables expand to their default or empty text instead of becoming placeholders, nested
   snippet merging is limited to the trivial-insert case, and comment/workspace/clipboard
   variables are approximate; models too large for syncing are not excluded from word-based
   suggestions; accessibility announcements beyond the ARIA labels and active descendant are not
   ported.
   Hover is landed: the option validation, anchor and line-decoration filtering, marker ordering,
   hover positions, the operation timing (async providers at half the delay, the sync computation at
   the full delay, the loading message at three times the delay) and a markdown subset (paragraphs,
   headings, lists, blockquotes, fenced code, inline code/emphasis/links/images-as-alt-text, the
   `isTrusted` command-link rules and the `supportHtml`/`supportThemeIcons` flags) in
   `crates/ferroedit-core/src/hover.rs`, the content and glyph widget DOM in
   `crates/ferroedit-wasm/src/hover_widget.rs` (Monaco's resizable node, sashes, rows, marker rows,
   status bar, copy and verbosity buttons, with `hoverWidget.css`, `hover.css`,
   `renderedMarkdown.css`, `severityIcon.css` and `standalone-tokens.css` verbatim), and the
   controller glue in `web/ferroedit.js` (`registerHoverProvider` with selector scoring and
   later-registration-first ties, `HoverVerbosityAction`, the marker and decoration participants,
   long-line warnings, sticky and hiding-delay mouse behaviour, `onKeyboardModifier`, the glyph
   margin and line-number hovers, and the thirteen hover actions with Monaco's ids, labels and
   keybindings, including CtrlCmd+K CtrlCmd+I, focus, scroll and verbosity). `hover-run.cjs`
   compares 35 scripted cases against Monaco step by step: widget DOM, rows, text and geometry,
   the highlight decoration, focus, actions, the validated hover option and the provider/event
   trace, covering keyboard show/focus/scroll/escape, the chord, code blocks, the word-range
   default, multiple/empty/throwing/async providers, selectors, decoration and marker hovers with
   the status bar (including read-only validation filtering), mouse dwell, delay and loading
   timing, disabled and keyboard-modifier modes, sticky and non-sticky movement, above/below
   placement, glyph and line-number hovers, trusted command links, `supportHtml`, verbosity,
   definition preview, option validation, typing/mouse-down dismissal and the copy button.
   Recorded gaps: codicon glyphs are not drawn (the font is milestone 8; the classes match); the
   markdown renderer is the subset above, not Monaco's pinned renderer (milestone 8): no tables,
   nested lists, reference links, images/media, alert syntax, `baseUri`/`uris` resolution or
   syntax-highlighted code spans, and `supportHtml` renders an allowlist of tags without the full
   sanitizer; the inline-completion hover participant (the hints toolbar in the hover for
   `showToolbar: 'onHover'`) is not ported; the accessible view
   and screen-reader announcements beyond ARIA roles/labels and the copy status are not ported;
   the widget is clipped to the editor (no `fixedOverflowWidgets`), its scrollbar is the native
   content scroll rather than Monaco's custom scrollbar DOM, sash resizing is basic, and pixel
   parity is not gated beyond the geometry snapshots.
   Code actions are landed: the hierarchical-kind filtering (include/exclude, source and
   preferred-only, the notebook exclusion of auto triggers), the preferred/diagnostics/AI
   comparator and nearby-quick-fix order, documentation choice, command-argument parsing, the
   lightbulb oracle's whitespace rule, placement arithmetic and icon/title computation, menu
   grouping, keybinding-label choice and auto-apply decisions in
   `crates/ferroedit-core/src/code_action.rs`; the lightbulb, action-widget menu and overlay
   message DOM in `crates/ferroedit-wasm/src/code_action_widget.rs` (Monaco's context view, list
   rows, headers, action bar and ARIA, with `lightBulbWidget.css`, `actionWidget.css` and
   `messageController.css` verbatim); and the controller glue in `web/ferroedit.js`
   (`registerCodeActionProvider` with selector scoring, provided-kinds filtering and
   documentation, marker filtering, the 250ms oracle debounce, nearby quick fixes, the
   manual-to-auto delay, the missed first auto set, resolve-then-edit-then-command applying
   with workspace text edits across models, the seven commands with Monaco's ids, labels and
   keybindings, Refactor/Source Action context-menu entries, and the marker hover's Quick Fix
   and AI status actions). `codeaction-run.cjs` compares 34 scripted cases against Monaco step
   by step: lightbulb/menu/message DOM and geometry, gutter and highlight decorations, focus,
   actions, the validated lightbulb option and the provider/event trace, covering the
   lightbulb's appearance, gutter form and click, menu grouping/filtering/keyboard/mouse,
   applying edits and commands, lazy resolve, disabled actions and Show Disabled, source
   actions, organize-imports/fix-all/auto-fix auto-apply, command arguments, provided-kinds
   filtering, nearby quick fixes, the no-actions and disabled messages, the lightbulb
   off/on/onCode options, sorting, documentation commands, read-only, the hover Quick Fix,
   workspace edits across models, throwing/async providers, selection ranges, notebook
   exclusion and the AI lightbulb. Recorded gaps: codicon glyphs are not drawn (the font is
   milestone 8; the classes match); bulk-edit preview, file and custom workspace edits,
   snippet text edits, version-id conflicts and edit metadata are not ported, and an edit
   containing them is not applied; the `editor.codeActionWidget.showHeaders` and
   `includeNearbyQuickFixes` configuration settings have no standalone surface, so headers
   and nearby quick fixes are always on; the menu keybinding label covers the built-in
   organize-imports binding, not user keybinding rules with command arguments; provider
   the slow-provider progress indicator, accessibility announcements, telemetry and sounds,
   and command-error notifications are not ported; the context menu remains the simplified
   shell menu with Refactor/Source Action entries, not Monaco's menu widget; the TypeScript
   fix-all diagnostics special case and the inline-chat AI argument mutation are not ported;
   and pixel parity is not gated beyond the geometry snapshots.
   Rename is landed, with the word highlighter and linked editing it depends on: the
   resolve/provide skeleton iteration (provider order, rejection collection, the word
   fallback), accept-cancels validation, input geometry, candidate filtering/focus/list
   sizing, linked reference choice and mirror-edit trimming, highlight decoration options,
   merge-from-all-providers, occurrence-query validation, highlight navigation and the
   standalone bulk-edit plan (validation, grouping, totals) in
   `crates/ferroedit-core/src/rename.rs`; the rename input widget DOM in
   `crates/ferroedit-wasm/src/rename_widget.rs` (Monaco's `.rename-box` overflowing content
   widget, input-with-button, candidate list and preview label, with `renameWidget.css`,
   `linkedEditing.css` and `highlightDecorations.css` verbatim); and the controller glue in
   `web/ferroedit.js` (`registerRenameProvider` with `resolveRenameLocation` — Monaco 0.58 has
   no `prepareRename` — and `provideRenameEdits`, rejection messages, new-symbol-name
   candidates with the automatic/manual triggers, `registerDocumentHighlightProvider` with
   the textual word fallback, `registerLinkedEditingRangeProvider`, workspace text edits
   applied across models with per-model undo stops, and the rename/linked-editing/
   word-highlight commands with Monaco's ids, labels, keybindings, preconditions and the
   Rename Symbol context-menu entry). `rename-run.cjs` compares 43 scripted cases against
   Monaco step by step: widget DOM and geometry, decorations (including Monaco's duplicated
   word-highlight decorations), focus, actions, options and the provider/event trace,
   covering accept across models with undo/redo, cancel, same-name/whitespace cancel, no
   provider, selector mismatch and `*`, read-only, resolve rejection/custom range/no-word,
   partial selection, resolve/provide iteration, provide rejection/throwing, async
   providers, Ctrl+Enter, stale-version and file edits not applied, name candidates
   (automatic, manual button, filtering, arrow navigation), word highlighting (textual,
   provider kinds, null/empty providers, off/on, delay, from-all-providers merge, multi-file
   second editor, F7/Shift+F7), linked editing (typing mirror, action without the option,
   `renameOnType`, word-pattern clearing, ranges not at the cursor), the context menu with
   and without a provider, trigger arguments, click-outside cancel and highlighting during
   rename. Recorded gaps: codicon glyphs are not drawn (the font is milestone 8; the classes
   match); there is no `rename.showPreview` editor option in 0.58 — preview is the
   `editor.rename.enablePreview` configuration plus a bulk-edit preview handler, which the
   standalone editor does not have, so Ctrl+Enter accepts like Enter and the preview label
   never shows; provide/apply failure notifications are not shown (no notification widget);
   the aria summary wording is assumed, not verified against a standalone surface; provider
   the linked-editing debounce is a fixed 75ms against Monaco's adaptive 50-200ms; the
   candidate list is not virtualised beyond the visible rows and `list_id` numbering is
   approximate; multi-editor word-highlight state is simplified and the
   too-large-for-tokenization exclusion is not ported; the slow-provider progress indicator,
   telemetry and stats are not ported; command arguments `[uri, position]` only rename in
   the attached model, as the standalone code-editor service does, and a trigger payload
   array renames at the current position, as in Monaco; the context menu remains the
   simplified shell menu with a conditional Rename Symbol entry; and pixel parity is not
   gated beyond the geometry snapshots.
   Formatting is landed: the provider ordering and selector scoring (language, scheme and pattern
   scores, exclusive selectors, built-in de-prioritization, later registration first), the synthetic
   document formatters built from range providers with extension-id de-duplication, the selection
   ranges (an empty selection expands to its line), range merging, the intersecting-edits
   merge-and-re-ask loop, the end-of-line edit plan, the format-on-type trigger and cancellation
   rules, and the editor worker's `computeMoreMinimalEdits` over a port of `stringDiff` (Monaco's
   Myers LCS diff, code-point sequences for surrogate pairs, the 100000-character diff limit,
   adjacent-edit merging, no-op dropping and line-break normalization) in
   `crates/ferroedit-core/src/format.rs`; and the controller glue in `web/ferroedit.js`
   (`registerDocumentFormattingEditProvider`, `registerDocumentRangeFormattingEditProvider` and
   `registerOnTypeFormattingEditProvider`, the Format Document/Selection actions with Monaco's ids,
   labels, keybindings — Shift+Alt+F, CtrlCmd+Shift+I on Linux instead, CtrlCmd+K CtrlCmd+F — and
   conditional context-menu entries, the old `editor.action.format` command, the standalone
   first-ordered-formatter choice with no fallback when it returns nothing, editor-state
   cancellation, `FormattingEdit` application with undo stops and marker movement, format on type
   from the first provider's trigger characters only, and format on paste with Monaco's
   disarmed-until-a-configuration/model/language/provider change after the contribution's idle or
   first-interaction instantiation). `format-run.cjs` compares 61 scripted cases against Monaco
   step by step: value, selections, undo state, model and formatting options, the actions with
   their supported state, context-menu entries and the provider/event trace, covering document and
   selection formatting, minimal edits and cursor preservation, multiple/star/exclusive/scheme/
   pattern selectors, synthetic formatters, empty/null/throwing/async providers with cancellation,
   intersecting edits, the ranges provider, read-only, `tabSize`/`indentSize`/`insertSpaces` and
   detected indentation reaching the provider, end-of-line edits, format on type (trigger
   characters, Enter, multiple cursors, cancellation by edits above, read-only) and format on
   paste (armed, disarmed, document-provider-only, keyboard versus api paste). Recorded gaps: the
   minimal-edits computation is synchronous on the main thread where Monaco's runs in the editor
   worker with a 1000ms timeout that falls back to the raw edits, and a model too large for syncing
   is approximated by its length; an end-of-line edit without a range and text, which makes
   Monaco's worker throw and fall back after the timeout, is dropped; invalid provider edit ranges
   are clamped without the surrogate-endpoint adjustment; selector pattern matching is a glob
   subset (`**`, `*`, `?`, braces, brackets) and relative patterns are approximate; the internal
   `_executeFormatDocumentProvider`/`_executeFormatRangeProvider`/`_executeFormatOnTypeProvider`
   commands are not ported; the accessibility format signal, telemetry and log lines are not
   ported (the standalone progress service shows nothing, which matches); the stable-scroll
   restoration approximates Monaco's top-for-position arithmetic by the cursor's line delta; and
   the context menu remains the simplified shell menu with conditional Format Document/Selection
   entries.
   Go to definition, references and document symbols are landed: the references model (sorting,
   grouping, adjacent de-duplication, provider-first, nearest/reference-at/next/previous, the aria
   messages and one-line previews), the navigation decision (message, alternative command, peek,
   goto, gotoAndPeek) and no-result messages, the internal-scheme filter and compact-references
   re-ask, the definition-link range and source preview, the outline model (provider groups,
   single-group compaction, flattened symbols with container names) and the quick-outline picks
   (fuzzy filtering, container queries, by-kind grouping and separators, deprecated symbols) in
   `crates/ferroedit-core/src/goto.rs`; the peek zone widget, quick-input widget and inline message
   DOM in `crates/ferroedit-wasm/src/goto_widget.rs` (Monaco's structure, classes and ARIA, with the
   peek, zone-widget, tree, split-view, quick-input and definition-link CSS copied verbatim); and
   the controller glue in `web/ferroedit.js` (`registerDefinitionProvider`,
   `registerDeclarationProvider`, `registerTypeDefinitionProvider`,
   `registerImplementationProvider`, `registerReferenceProvider` and
   `registerDocumentSymbolProvider` with selector scoring, `SymbolKind`/`SymbolTag`, the navigation
   commands with Monaco's ids — none of them an editor action, as in Monaco, only
   `editor.action.quickOutline` is — and keybindings F12, CtrlCmd+F12 (implementations when their
   provider exists, definition otherwise, as on the web), Shift+F12, Alt+F12 with CtrlCmd+Shift+F10
   on Linux, CtrlCmd+Shift+F12, CtrlCmd+Shift+O, the CtrlCmd+K chords, conditional context-menu
   entries with the Peek submenu, editor-state cancellation, the standalone `openCodeEditor`
   semantics for jumps — registered editor openers first, otherwise only the attached model opens
   and another model is a no-op — the `gotoLocation` preferences with peek-less symbol navigation,
   the peek widget with its reference tree (focus/selection separation, expand/collapse, Enter to
   show, double-click to go, CtrlCmd+Enter to the side), preview editor with `reference-decoration`
   decorations, F4/Shift+F4 and F12/Shift+F12 reference navigation, `peekWidgetDefaultFocus` and
   `stablePeek`, the Ctrl/Cmd definition link with its hover preview and click gesture including
   `definitionLinkOpensInPeek` and CtrlCmd+Alt to the side, the definition-preview hover, the quick
   outline with enclosing-symbol activation and `rangeHighlight`, and sticky scroll's document-symbol
   requests on attach, provider change and debounced content change, so provider traces match).
   `goto-run.cjs` compares 31 scripted cases against Monaco step by step: model and selections,
   actions and supported state, options, context-menu entries, peek and quick-outline DOM with rows,
   aria labels, focus and preview lines/decorations, inline messages, definition-link spans and
   decorations, and the provider/event trace, covering single and multiple results in every
   preference, other-model jumps with and without an editor opener, compact references, the
   alternative command, no provider and no result, cancellation, selector matching and disposal,
   peek navigation and focus modes, the definition link, and quick-outline filtering, category mode
   and acceptance. Recorded gaps: the preview is a full Ferroedit editor rather than Monaco's embedded
   widget, so its contributions and some options differ, and editing the preview does not track
   reference ranges; the reference tree and quick-input list are not virtualised and have no
   type-to-filter, drag-and-drop or accessibility announcements beyond the aria labels; the
   breadcrumbs are not
   ported; the generic `editor.action.goToLocations`/`peekLocations` commands take an
   array payload where Monaco's `trigger` throws (the command service is not ported); the
   screen-reader result alert, progress and notification services are not ported; codicon glyphs are
   not drawn (the font is milestone 8; the classes match); the context menu remains the simplified
   shell menu, with the Peek submenu approximated; and pixel parity is not gated.
   Quick access is landed: the provider registry and prefix resolution, the help picks, go-to
   line/offset parsing (line/column forms, negative and clipped values, visible-column conversion,
   the zero-based offset toggle), the quick-pick filtering and sorting (`matchesFuzzy`,
   `matchesWords`, icon-aware labels, separator attachment), the command palette picks (word
   filter, tf-idf similar commands, MRU recently-used with its remove button, duplicate-label
   descriptions), the indentation tab-size picks, find go-to-match indexing, list focus navigation
   (looping, paging, separator sections) and keybinding labels in
   `crates/ferroedit-core/src/quick_access.rs`; the full quick-input widget DOM (title bar, header,
   filter input with counts and validation message, progress, list rows with separators, keybinding
   chips, item buttons and the input-box toggle) in `crates/ferroedit-wasm/src/goto_widget.rs`; and
   the controller glue in `web/ferroedit.js` (the standalone providers — help as the default provider,
   commands on `>`/F1, go to line/offset on `:`/`::`/CtrlCmd+G, go to symbol on `@`/`@:`/
   CtrlCmd+Shift+O; no workspace-symbol provider is registered standalone — with prefix switching
   by typing and by help accept, filter carry-over, background accept on RightArrow, cancel
   restoring the view state, range-highlight decorations with the overview ruler, the
   `editor.controller.quickInput` contribution, the indentation quick-pick actions
   `indentUsingTabs`/`indentUsingSpaces`/`changeTabDisplaySize`, find go-to-match over the
   input box, and the core line/word/multi-cursor actions the palette lists, registered with
   Monaco's labels, keybindings and writable/visibility preconditions so `getSupportedActions`
   matches). `quickaccess-run.cjs` compares 29 scripted cases against Monaco step by step: model
   and selections, scroll, focus, model options, the quick-access actions, the full supported-action
   list, quick-input DOM (value, selection, placeholder, aria labels, counts, message, input
   buttons, visible rows with separators, icons, highlights, keybindings and item buttons),
   range-highlight decorations and the provider/event trace, covering palette filtering, MRU and
   removal, tf-idf similar commands, read-only supported state, help and `?` switching, go-to
   line/offset forms and the zero-based toggle, background accept, cancel/restore, prefix
   switching, outline enclosing/category/no-provider/no-match, hover and click, the indentation
   picks, find go-to-match and blur. Recorded gaps: no can-select-many/check-all/OK/custom-button
   or multi-step/back-button surface (no standalone provider uses them; the DOM structure is
   present), no quick-navigate, attach or open-to-side item buttons, no separator-as-element
   rendering, row hover tooltips are not shown, the widget cannot be dragged and its position is
   not persisted, command errors have no dialog (the notification/dialog services are not ported),
   paste-as/copy-with-syntax-highlighting/inspect-tokens/force-retokenize/debug-GPU actions are
   registered but inert, command history and the zero-based toggle are per-editor in memory,
   Korean alternate-character matching, full NFKD normalisation and the `Intl` collator are
   approximated in the core, codicon glyphs are not drawn (milestone 8), the list is not
   virtualised, and pixel parity is not gated.
   Parameter hints, inlay hints and code lens are landed: the option validation, trigger-context
   merging, active-signature navigation, parameter-label offsets and widget render plan (overloads,
   before/active/after spans, documentation parts and the aria announcement), the inlay anchor,
   visible-range expansion, layout, colours, fixed-length-while-typing lengths (including Monaco's
   dropped leftover-length bug), decoration plan (label parts, whitespace padding, truncation to
   `maximumLength`, padding and active-link styling) and hover parts, and the code-lens sort,
   grouping, layout, children (links, spans, separators, `$(icon)` labels and the no-commands
   span) in `crates/ferroedit-core/src/hints.rs`; the parameter-hints and code-lens widget DOM in
   `crates/ferroedit-wasm/src/hints_widget.rs` (Monaco's structure, classes and ARIA, with the
   parameter-hints and code-lens CSS copied verbatim) and injected-text rendering plus internal
   code-lens zone heights in the Rust view; and the controller glue in `web/ferroedit.js`
   (`registerSignatureHelpProvider`, `registerInlayHintsProvider` and `registerCodeLensProvider`
   with selector scoring, `SignatureHelpTriggerKind` and `InlayHintKind`,
   `editor.action.triggerParameterHints` on CtrlCmd+Shift+Space with Escape/Up/Down navigation and
   trigger/retrigger characters, the `parameterHints.enabled`/`cycle` options, inlay hints as real
   injected-text decorations with dynamic CSS rules, pressed modes, resolve, tooltip hover,
   modifier-click commands and locations, double-click text edits and the context menu, code-lens
   groups above their lines with viewport resolve, click commands and
   `codelens.showLensesInCurrentLine`, and the `inlayHints` and `codeLens`/`codeLensFontFamily`/
   `codeLensFontSize` options). There is no `editor.action.showOrFocusHover` in Monaco 0.58.0; the
   hover action remains `editor.action.showHover`. `hints-run.cjs` compares 21 scripted cases
   against Monaco step by step (7 parameter, 7 inlay, 6 code lens, 1 combined): model and
   selections, actions and supported state, options, widget DOM and geometry, inlay spans and
   decorations, code-lens children, hover and menu contents, and the provider/event trace, covering
   navigation, cycle off, retriggering, empty/throwing/async providers and disposal, kinds, padding,
   maximum length, pressed modes, command/location clicks, resolve and text edits, separators,
   icons, viewport resolve, the current-line picker, and options off. Recorded gaps: codicon
   glyphs are not drawn (the font is milestone 8; the classes match); markdown documentation uses
   the core subset renderer; dynamic CSS rules are not garbage-collected; code-lens
   storage persistence and the notification service are not ported; the generic view-zone API
   remains a milestone 6 gap, so code-lens zones are internal reserved height and scroll/reveal
   arithmetic around them is approximate; the context menu and current-line picker are the
   simplified shell menu, not Monaco's menu/quick-input widgets; inlay location navigation and
   location hover contents are complete only for the attached model (another model falls back to a
   direct jump); hover participant ordering is simplified; hidden-area handling in
   `getVisibleRangesPlusViewportAboveBelow` is simplified; the internal
   `_executeSignatureHelpProvider`/`_executeInlayHintProvider`/`_executeCodeLensProvider` commands
   take an array payload where Monaco's `trigger` throws (the command service is not ported);
   macOS WinCtrl+P/N parameter-hint navigation and a full context-key service are not ported; and
   pixel parity is not gated.
   Links are landed: the `LinksList._union` merge, `getHoverMessage` (tooltip, command and
   follow-link labels, modifier keybinding text and markdown escaping), the click-link gesture
   modifiers, the opener scheme decision, relative `file://./…` handling and the default link
   provider's `LinkComputer` state machine (`http://`/`https://`/`file://` with Monaco's
   termination classes) in `crates/ferroedit-core/src/links.rs`, with `links.css` copied verbatim;
   and the controller glue in `web/ferroedit.js` (`registerLinkProvider` with selector scoring and
   the worker-service default provider registered first, debounced recomputation,
   `detected-link`/`detected-link-active` decorations with hover messages, the trigger-modifier
   and middle-click gesture with `multiCursorModifier`/`mouseMiddleClickAction`, `resolveLink`,
   opening through contributed link openers then externally, as a command, or in an editor with
   `#L<line>,<column>` selection extraction, `editor.action.openLink`, the `editor.linkDetector`
   contribution and the `links` option). `links-run.cjs` compares 13 scripted cases against
   Monaco step by step: model and selections, options, the action and contribution, detected-link
   decorations and spans, hover contents, and the provider/opener/command/`window.open` trace,
   covering hover and ctrl-click, union overlap/touch with selector scoring, resolve and missing
   targets, the option toggling, content-edit recomputation, provider disposal,
   throwing/empty/null/async providers, link/editor openers and relative files, the `ctrlCmd`
   trigger change, middle-click opening, built-in detection and internal schemes. Recorded gaps:
   the notification service is not ported, so a failed open records its message instead of warning;
   the internal `_executeLinkProvider` command takes an array payload where Monaco's `trigger`
   throws (the command service is not ported); and pixel parity is not gated.
   The color picker is landed: Monaco's `Color`/`RGBA`/`HSLA`/`HSVA` arithmetic and CSS
   formatting, the default document color provider's detection (hex and `rgb`/`rgba`/`hsl`/`hsla`
   in comma and CSS Level 4 space/slash forms, with Monaco's context and delimiter rules), its
   rgb/hsl/hex presentations and the presentation guess in
   `crates/ferroedit-core/src/color_picker.rs`; the picker widget DOM (header presentation toggle
   and original-color reset, saturation canvas and selection, opacity and hue strips, standalone
   close/insert controls, pointer drags with unrounded paint positions) in
   `crates/ferroedit-wasm/src/color_widget.rs`, with `colorPicker.css` copied verbatim; and the
   controller glue in `web/ferroedit.js` (`registerColorProvider` with selector scoring and the
   default provider's auto/always/never enablement, tracking and `colorDetector` decorator
   decorations with dynamic CSS rules and the `colorDecorators`/`colorDecoratorsLimit`/
   `colorDecoratorsActivatedOn`/`defaultColorDecorators` options, the hover participant with
   click/hover/keyboard activation and flush-applies-edit, and the standalone color picker with
   show-or-focus, insert/replace, hide and their actions). Monaco 0.58's picker has no text
   inputs. `color-run.cjs` compares 14 scripted cases against Monaco step by step: model and
   selections, options, actions and contributions, decorator decorations and spans, hover and
   standalone picker DOM and geometry, focus, and the provider trace, covering default detection
   varieties, custom-provider suppression and enablement toggling, empty/throwing providers, the
   limit and decorators off/on, hover cycling and original reset, click/hover-only/click-only
   activation, saturation/hue/opacity drags, custom presentations with additional edits,
   standalone insert/replace/Enter/Escape, content-edit recomputation, provider disposal,
   keyboard hover and selector matching. Recorded gaps: the adaptive provider debounce is
   approximated by Monaco's default delay (1500ms); the deprecated per-language
   `[languageId].colorDecorators.enable` setting is not ported; dynamic CSS rules are not
   garbage-collected; the internal `_executeDocumentColorProvider`/
   `_executeColorPresentationProvider` commands take an array payload where Monaco's `trigger`
   throws (the command service is not ported); codicon glyphs are not drawn (the font is
   milestone 8; the classes match); standalone picker width feedback differs by a few pixels
   from Monaco's header-sizing relayout; and pixel parity is not gated beyond the geometry
   snapshots.
   Semantic tokens are landed: the delta decoding with invalid-length, overlapping and
   unknown-type skipping, the standalone theme's token-style metadata (type and modifiers joined
   and matched against the token theme, every style field used), the sparse merge over classic
   encoded tokens, partial-range replacement and the document edits validation in
   `crates/ferroedit-core/src/semantic_tokens.rs`, with the spans stored in the model's token store
   (`model_tokens.rs`) so the view, encoded line tokens and `colorizeModelLine` all see them and
   content edits move them; and the controller glue in `web/ferroedit.js`
   (`registerDocumentSemanticTokensProvider` and `registerDocumentRangeSemanticTokensProvider`
   with highest-score-group selection, one document watcher per model with last-result-id and
   release handling, provider `onDidChange`, the viewport range contribution
   `editor.contrib.viewportSemanticTokens`, `semanticHighlighting.enabled` with
   `configuredByTheme` resolving to the standalone theme's always-false
   `semanticHighlighting`, theme/setting/language/registry changes, and the
   `_provide…SemanticTokens…` commands with DTO encoding). `semantic-run.cjs` compares 14
   scripted cases against Monaco step by step: value and selections, the contribution, semantic
   spans and classes, `colorizeModelLine`, and the provider/legend/release/command trace,
   covering `configuredByTheme` toggling, custom theme rules for types and modifiers, invalid
   tokens, provider groups and selector scoring, throwing/null/async providers, `onDidChange`,
   content edits, valid/empty/invalid semantic token edits, range viewport and scroll, document
   completeness suppressing range requests, theme and language changes, provider disposal,
   selector mismatch and the provide commands with range fallback. Recorded gaps: pending content changes during a document request reschedule instead of adjusting the
   incoming tokens area by area; edit adjustment of stored spans is the outline of
   `SparseMultilineTokens.acceptEdit`, not its storage-level detail; the range-token command
   cannot take its range through `trigger` (the command service is not ported); and pixel
   parity is not gated beyond the span snapshots.
   Inline completions (ghost text) are landed: the option validation, common-prefix removal,
   edit augmentation, the bracket-aware LCS diff, ghost-text computation in the `prefix`,
   `subword` and `subwordSmart` modes, visibility, partial-accept indices, indentation info and
   the additional-lines view data in `crates/ferroedit-core/src/inline_completions.rs`; the
   additional-lines zone and hints toolbar DOM in
   `crates/ferroedit-wasm/src/inline_widget.rs`; and the controller glue in `web/ferroedit.js`
   (`registerInlineCompletionsProvider` with group suppression, `excludesGroupIds` and
   `yieldsToGroupIds`, the 50ms debounce, request-satisfies reuse, taken-items filtering with
   `empty`/`notTaken` disposal, automatic triggering on type/paste/delete/Tab/accept, explicit
   trigger/next/previous/hide, Tab accept, partial accept word/line, snippet and additional-edit
   acceptance, commands and shown commands, `handleItemDidShow`/partial-accept/rejection/
   end-of-lifetime reporting, the `inlineSuggest` options including `showToolbar: 'always'` and
   warnings, and the suggest-widget interaction: augmentation preview, selected-suggestion info,
   `offWhenInlineCompletions` quick suggestions and `suppressSuggestions`).
   `inline-run.cjs` compares 26 scripted cases against Monaco step by step: value and
   selections, ghost decorations, additional lines, toolbar text, suggest visibility, the
   validated options, actions, the contribution, and the provider trace (provide/shown/partial/
   end-of-life/dispose/command), covering automatic and explicit triggering, cycling, multiline
   ghost text, partial accept, subword/prefix modes, disabled/toolbar/font-family/warning,
   command/additional edits/snippet, default range and invisible items, provider change,
   selector/groups/yields-to, cursor-move stop, suggest augmentation, quick-suggestion waiting,
   suppression, provider disposal and read-only, and inline edits (word/line/side-by-side/
   collapsed rendering with the gutter indicator and menu, Tab jump-to when the edit is
   elsewhere, hint-only and jump-to items, cross-file items not shown standalone,
   `completeBracketPairs`, edits disabled, secondary-cursor ghost text and syntax-tokenised
   ghost text; the edit plan — inner changes, word growth, view kind and Tab action — is
   computed in `crates/ferroedit-core/src/inline_completions.rs`, the DOM in the Rust view, with
   Monaco's `inlineEdits/view.css` verbatim). The toolbar also shows for
   `showToolbar: 'onHover'` through the hover participant. Recorded gaps: `fontFamily` applies
   to the additional-lines widget but not the inline decoration; the accessible view,
   snooze actions (no snooze command is registered standalone; the gutter menu's Snooze and
   Settings entries are inert, as Monaco's are without a command service), provider
   `modelInfo`/`providerOptions`/`setModelId`/`setProviderOption`, and
   language-specific word definitions for partial accept are not ported; the end-of-lifetime
   summary's performance-marker deltas and typing-interval fields are approximated, and its
   edit-kind is computed from untrimmed text; codicon glyphs are not drawn
   (the font is milestone 8; the classes match).
   The remaining small contribs are landed as one batch: `comment` (toggle/add/remove line
   comment and toggle block comment, with the block fallback when a language has no line
   comment), `bracketMatching` (go to/select to/remove brackets and the match decorations),
   `smartSelect` (expand/shrink with `registerSelectionRangeProvider`, the builtin word and
   bracket providers, subwords and leading/trailing-whitespace trivia), `gotoError` (marker
   navigation in file and across files, severity-ordered, with a marker widget),
   `inPlaceReplace` (number navigation), `fontZoom` (the global `EditorZoom` level scaling
   font size and line height), `toggleTabFocusMode`, `placeholderText`, `message` and
   `readOnlyMessage` (the overlay message on attempted read-only edits), `longLinesHelper`,
   `unicodeHighlighter` (invisible/ambiguous/non-basic-ASCII decorations), the
   `editorState` snapshot used by in-place replace, and the snippet commands
   (`jumpToNextSnippetPlaceholder`, `jumpToPrevSnippetPlaceholder`, `leaveSnippet`,
   `acceptSnippet`; Monaco 0.58 has no `insertSnippet` editor command). The computations are
   in `crates/ferroedit-core/src/misc.rs`. `misc-run.cjs` compares 14 scripted cases against
   Monaco step by step: value and selections, the actions and contributions, bracket-match
   and unicode-highlight decoration counts, placeholder, message and marker widget text, and
   the zoom/tab-focus/comments/smart-select/match-brackets options, the marker widget's
   detail/aria-label/role/related links, and the unicode banner reserving layout height.
   The marker widget is Monaco's peek-zone widget (severity header, "N of M problems",
   message with source/code and related-information links, stale on content change, Escape
   closes) with its DOM in the Rust view; the unicode banner reserves 26px above the first
   line (`setBanner`) with `bannerController.css` verbatim, and its disable action is inert
   standalone as Monaco's is. Recorded gaps: codicon glyphs
   are not drawn (the font is milestone 8; the classes match).
   The remaining contrib directories are landed or ruled: `floatingMenu`
   (`editor.contrib.floatingToolbar`), `middleScroll` (`editor.contrib.middleScroll`,
   `scrollOnMiddleClick` with Monaco's dot, direction attribute, threshold and frame scaling),
   `symbolIcons` (the 33 registered `symbolIcon.*Foreground` colour defaults in every theme
   scheme), `unusualLineTerminators` (the detector, the buffer flag, auto-removal, and the
   standalone native-confirm prompt with Monaco's exact text and per-URI ignore state), and
   `sectionHeaders` (the region/MARK computation in the core with Monaco's chunking, comment
   filtering and decoration shape; the detector does not gate on `minimap.enabled`) are ported,
   with their computations in `crates/ferroedit-core/src/contrib2.rs`, their DOM in the Rust view,
   and verbatim CSS through the generator. In standalone Monaco no action is registered into
   `MenuId.EditorContent`, so the floating menu renders no DOM, matching Monaco exactly; the
   generic non-empty toolbar DOM is simplified. `inlineProgress` has no standalone contribution:
   its manager and widget are ported, but its only standalone callers are the document
   paste/drop edit controllers, which are not ported, so nothing triggers it yet. Generic view
   zones render for real (`changeViewZones`: reserved height, content and margin DOM, ordinal
   order, hidden-area behaviour, callbacks, mouse targets, scroll/reveal arithmetic), the generic
   ZoneWidget (arrow, frame, resizable sash, layout clamps) is ported, and the peek widget runs
   on it, reserving height below its anchor. Sticky scroll renders the sticky lines' text with
   Monaco's DOM and classes, scope selection from the outline, syntax-folding and indentation
   models with Monaco's fallthrough and provider choice, partial last line, click-to-reveal,
   folding-icon toggle, shift-hover end line, and the focused-line keyboard commands; the
   Action2 sticky commands are not editor actions in standalone Monaco and triggering them is
   inert, matching Monaco. `contrib2-run.cjs` compares 15 scripted cases against Monaco step by
   step. Recorded gaps: minimap section-header rendering waits for the minimap; the sticky
   context menu and modifier-click definition link on sticky text are not ported; a view zone's
   `afterColumn` does not place it after a wrapped segment; the ZoneWidget position marker and
   `setCssClass` are not ported, and its reveal is instant where Monaco's is smooth.
   `diffEditorBreadcrumbs` and `structuralDiff` are ruled to milestone 8 with evidence: in a
   normal standalone editor neither registers a contribution, action or DOM —
   `diffEditorBreadcrumbs` only installs the breadcrumbs source factory the diff editor's
   hide-unchanged-regions feature consumes, and `structuralDiff` only registers the internal
   `_executeStructuralDiffProvider` command over diff/provider infrastructure — so both land
   with the diff editor, and no fake contribution is registered for them here.
   The language registration and configuration API is landed: `languages.register`,
   `getLanguages`, `getEncodedLanguageId`, `score`, `onLanguage`, `onLanguageEncountered`,
   `setLanguageConfiguration`, `setColorMap`, `registerTokensProviderFactory`,
   `setTokensProvider` (classic and encoded) and `setMonarchTokensProvider`, with
   `IndentAction`. The registry is the core's (`monarch.rs`: registration order and duplicate
   merging, encoded ids, filename/filename-pattern/extension/first-line associations with
   Monaco's priorities, configuration composition by priority and registration order with the
   bundled configuration inserted on first encounter, basic/rich encounter tracking, tokenizer
   and factory state), selector scoring and provider ordering are the core's
   (`language_selector.rs`: language/scheme/glob-pattern scores including relative patterns,
   exclusive selectors, built-in de-prioritization, later-registration ties), and every
   provider registry (folding, suggest with group stopping and the word-based provider in the
   score-5 group, hover, code actions, rename/highlight/linked-editing/selection ranges, go
   to, hints, links, color, semantic tokens, inline completions, formatting) orders through
   the one `LanguageFeatureRegistry` in `web/languages.js`. A model's language is a selection
   (by id or by filepath/first-line guess) that re-evaluates when a language is registered, as
   Monaco's does. `languages-run.cjs` compares 16 scripted cases against Monaco by trace:
   the bundled list and encoded ids, registration fields and detection, model re-evaluation
   events, encounter callbacks (including embedded), `score` values, provider selection by
   score (completion groups, exclusive, hover order), configuration effects (comment toggle,
   word pattern, bracket matching, auto-closing, on-enter indentation, folding markers) and
   bundled-configuration priority/disposal, unknown-language errors, custom Monarch and
   classic/encoded tokens providers, factory laziness and thenable providers, `setColorMap`,
   and overriding a bundled tokenizer. The 44 declarations flipped to `ported` are the eleven
   functions, `IndentAction`, and the interfaces/types whose shape is accepted and honoured
   (selector, token/provider, configuration and Monarch types); `IDocComment` stays not
   ported, as only the internal `__electricCharacterSupport` carries it and doc-comment
   electric behaviour is not consumed. Recorded gaps: the bundled tokenizers and
   configurations are synchronous where Monaco loads the basic languages lazily, so a first
   `editor.tokenize` of a bundled language answers real tokens where Monaco answers one empty
   token until the load lands (the configuration priority that laziness creates is reproduced);
   a function-valued Monarch action (not in the public types) is refused rather than called;
   an embedded language's encounter callback fires when the core's event queue is drained
   after tokenization, not inside it, and a provider installed from it then resets the models;
   notebook selectors never match (no notebook candidate in the standalone editor, as in
   Monaco's standalone); relative-pattern matching assumes Linux path case rules;
   `getLanguages` answers copies of the extension points, not the registered objects
   themselves, so mutating one does not reach the registry.
   Contrib-directory audit (final slice): all 60 directories of
   `node_modules/monaco-editor/esm/vs/editor/contrib` are accounted for.
   | Disposition | Count | Directories |
   |---|---|---|
   | Milestone 3 (cursors/edits/actions) | 10 | `anchorSelect`, `caretOperations`, `cursorUndo`, `indentation`, `insertFinalNewLine`, `lineSelection`, `linesOperations`, `multicursor`, `wordOperations`, `wordPartOperations` |
   | Milestone 5 (tokenisation) | 1 | `tokenization` |
   | Milestone 6 (view/input) | 3 | `clipboard`, `contextmenu`, `dnd` |
   | Dropped by owner ruling (section 3) | 1 | `gpu` (the DOM renderer was chosen; the debug action is registered inert) |
   | Milestone 7 landed | 42 | `bracketMatching`, `codeAction`, `codelens`, `colorPicker`, `comment`, `documentSymbols`, `editorState`, `find`, `floatingMenu`, `folding`, `fontZoom`, `format`, `gotoError`, `gotoSymbol`, `hover`, `inPlaceReplace`, `inlayHints`, `inlineCompletions`, `inlineProgress`, `linkedEditing`, `links`, `longLinesHelper`, `message`, `middleScroll`, `parameterHints`, `peekView`, `placeholderText`, `quickAccess`, `readOnlyMessage`, `rename`, `sectionHeaders`, `semanticTokens`, `smartSelect`, `snippet`, `stickyScroll`, `suggest`, `symbolIcons`, `toggleTabFocusMode`, `unicodeHighlighter`, `unusualLineTerminators`, `wordHighlighter`, `zoneWidget` |
   | Ruled to milestone 8 with evidence | 3 | `diffEditorBreadcrumbs` and `structuralDiff` (neither registers a contribution, action or DOM in a normal standalone editor; both land with the diff editor, above), and `dropOrPasteInto` (its copy-paste/drop controllers are not ported: the `pasteAs`/`pasteAsText` actions are registered inert, the conformance pages disable `pasteAs`, and its post-edit widget is also the missing trigger path for `inlineProgress`, whose manager and widget are ported) |
   `inlineProgress` is counted landed with that recorded gap: nothing standalone
   triggers it until the `dropOrPasteInto` controllers land in milestone 8.
   Milestone 7 conclusion: the milestone 7 scope is complete except the
   explicitly ruled milestone 8/9 items: the three directories above, codicon
   glyphs and the markdown renderer/sanitiser, the language workers (and the
   `languages.css`/`html`/`json`/`typescript` getters behind them), the diff and
   multi-diff editors, minimap rendering (including section-header rendering),
   bulk-edit preview and file/custom workspace edits, and the command/keybinding,
   notification and dialog services (milestone 8, with the pinned components);
   and the 12 types-only/no-standalone-surface declarations of the 199 milestone 7
   owns (187 ported; section 10) with the rest of the full API (298 of 465
   declarations ported overall) in milestone 9. The per-feature recorded gaps in
   this entry stand as named; they are not hidden by this conclusion.
8. **Pinned components wired in.** Language workers, markdown, sanitising, diff engine, codicons. Gates:
   each runs unchanged and produces the same output in the Ferroedit page as in Monaco.
   The diff-editor slice is implemented: `createDiffEditor`, `getDiffEditors` and
   `onDidCreateDiffEditor` over two Ferroedit editors, with Monaco's pinned diff
   computation vendored unchanged (`linesDiffComputers`, `linesDiffWithFallback`,
   `rangeMapping` and the `@vscode/diff` closure under `web/pinned`), side-by-side
   and inline rendering, diff decorations, alignment/deleted-code view zones,
   hide-unchanged regions, gutter revert, overview ruler, sash, moved-block lines,
   the accessible diff viewer, `goToDiff`/`revealFirstDiff`, view-model and
   view-state handling, and the multi-file editor's initial DOM. Recorded gaps:
   `diffEditorBreadcrumbs` (no document-symbol outline model feeds the
   hide-unchanged widget, so it shows the hidden-lines label only) and
   `structuralDiff` (no structural-diff provider registry or internal command;
   not faked); multi-file content is a Ferroedit extension API
   (`setViewModel`/`setModel` with model pairs) because Monaco's standalone
   wrapper exposes no way to set models, and its virtualised scrolling, header
   actions and binary-file handling are basic; diff computation runs on the main
   thread after a lazy pinned load rather than in Monaco's worker, and
   `maxFileSize` is not enforced; moved-block compare mode, accessibility
   signals, screen-reader-mode breakpoint behaviour and the global
   command/keybinding/menu services behind the diff commands are approximated
   (the command ids are honoured through `trigger`); deleted-code and
   accessible-viewer lines render plain `mtk1` spans rather than syntax tokens;
   `diffWordWrap` drives the inner editors' `wordWrap` for rendering where
   Monaco keeps the computed `wordWrap` and wraps through `wordWrapOverride1`;
   Monaco's standalone global-configuration
   pollution between editors is not replicated.
   The other pinned components are wired in unchanged: codicon font and icon
   rules generated from the pinned package (823 icons, lazy colour-picker
   alias); Monaco's markdown renderer and DOMPurify sanitiser vendored under
   `web/pinned` (hover/suggest/hints render pinned HTML); the language
   workers (editor/css/html/json/typescript) vendored unchanged with
   `createWebWorker`, model sync and the `languages.*` worker getters, and
   diagnostics markers published from the pinned workers; registered colour
   defaults (439 colours resolved into `.monaco-colors` for every theme);
   minimap and overview-ruler painting including section headers,
   decorations, selection and the viewport slider; standalone command,
   keybinding, context-key, notification and dialog services; and the
   paste-as actions over the default paste providers. Bulk-edit preview and
   file/custom edits match standalone Monaco exactly (no preview handler;
   file/custom edits throw Monaco's error) — building preview UI would
   diverge from the oracle. Recorded gaps ruled to milestone 9: language
   provider registration from the workers (completion/hover/symbols beyond
   diagnostics), worker offload of editor computations (word suggestions,
   links, diff), the drop/paste post-edit widget and `inlineProgress`
   trigger, `diffEditorBreadcrumbs`, `structuralDiff`, theming participants'
   extra CSS rules, pixel-exact minimap/overview/scrollbar painting, and the
   remaining API declarations (316 of 465 ported).
9. **Full API.** Every declaration in `editor.api.d.ts` covered; divergence register empty.
   Slice 1 (declaration audit, branch `muse/milestone-9-api`): all 149
   declarations that were not ported (316 of 465 ported) were audited
   against Monaco's runtime behaviour — exports, keys, arities and
   prototypes enumerated on both sides, and each interface/type
   exercised where the editor accepts, honours or produces its shape.
   Missing runtime surface was implemented: the `FontInfo` and
   `BareFontInfo` classes and the real `EditorZoom` const (its
   `onDidChangeZoomLevel` is an `IEvent` that fires; editors
   subscribe), `applyFontInfo(target)`, platform font defaults and
   golden line-height ratio, Monaco's `EditorOptions` registry shape
   (generated from Monaco's editorOptions module) with
   `ApplyUpdateResult`/`ConfigurationChangedEvent` fields, computed
   option values for all 180 `EditorOption` ids through
   `getOption(id)`/`getOptions()`, raw options with Monaco's injected
   `ariaLabel`/`markdownImages`, the full
   `EditorLayoutInfo`/`EditorMinimapLayoutInfo` shape, the missing
   `ICodeEditor` methods (`onKeyDown`/`onKeyUp` with
   `StandardKeyboardEvent`, `onMouseLeave`, `onDidLayoutChange`,
   `onBeginUpdate`/`onEndUpdate`, `inComposition`,
   `hasPendingScrollAnimation`, `handleInitialized`, `renderAsync`,
   `revealAllCursors`, `getVisibleColumnFromPosition`,
   `getTopForPosition`, `getLineHeightForPosition`,
   `getFontSizeAtPosition`, `getOffsetForColumn`, `getWidthOfLine`,
   `setBanner`, `executeCommand`/`executeCommands` over `ICommand`),
   `EditorMouseEvent` payloads and mouse targets with
   element/mouseColumn/detail, scroll/content-size event shapes,
   `MonacoEnvironment.globalAPI` and `createTrustedTypesPolicy`
   routing, and Monaco's function arities. The audit cases are
   `tests/conformance/api-full.cjs`, run by `api-run.cjs`: 46 of 46
   match Monaco, beside the existing 203 of 203. 122 declarations
   flipped to `ported` (milestone 9: 19, milestone 6: 101,
   milestone 5: 2), for 438 of 465. The 27 that stay not ported each
   carry a `note` in `docs/api-declarations.json` (preserved by
   `scripts/api-declarations.cjs` on regeneration): the 12 milestone
   7 types-only/no-standalone-surface declarations, `ThemeIcon` and
   `IconPath` (accepted as a warning icon, id/color not rendered),
   `IGlyphMarginLanesModel` (internal), `IEditorOverrideServices`
   (third `create` argument accepted, overrides not honoured),
   `ICommandMetadata`/`ILocalizedString` (no standalone registration
   accepts metadata), four pure mapped/conditional option types, and
   six mouse-target variants Monaco does not produce through the
   standalone public surface (`UNKNOWN`, `TEXTAREA`,
   `CONTENT_WIDGET`, `OVERLAY_WIDGET`, `OVERVIEW_RULER`,
   `OUTSIDE_EDITOR`; `getTargetAtClientPoint` answers null there,
   matching Monaco). The `worker` namespace flips on the same
   evidence: Monaco exports no `worker` object at runtime (types
   only), and neither does Ferroedit. Recorded gaps from the audit:
   minimap width inside layout info still differs from Monaco's,
   `setBanner` reserves no layout height in rendering, and service
   overrides remain unhonoured.
   Slice 2, language providers: Monaco's mode setup for
   css/less/scss, html/handlebars/razor, json and
   typescript/javascript is ported as shell glue
   (`web/language-providers.js`) over the pinned workers:
   providers register on first language encounter with the
   language id as selector in Monaco's registration order
   (completion, hover, highlights, definition, references,
   symbols, rename, colours, folding, selection ranges,
   formatting, links, signature help, on-type formatting, code
   actions and inlay hints as each mode registers them), the
   LSP and TypeScript adapters convert worker results exactly
   as Monaco's do, worker managers stop on defaults change and
   after two idle minutes (TypeScript keeps idle models, honours
   eager sync and pushes extra-lib changes), diagnostics follow
   Monaco's adapters (including suggestion diagnostics,
   `onlyVisible`, ignored codes, tags and related information;
   HTML registers no diagnostics adapter in Monaco, so neither
   does Ferroedit), and the worker getters reject until the
   language is encountered. JSON's rich edit configuration is
   installed on setup; its tokenization is the core's ported
   tokenizer, so `modeConfiguration.tokens` toggling off is the
   recorded remainder. `workers-run.cjs` covers 51 cases.
   Slice 2, worker offload: Monaco's editor worker service is
   ported as shell glue (`web/editor-worker.js`) over the pinned
   editor worker: word-based suggestions (`$textualSuggest`, with
   Monaco's model selection, too-large-for-syncing guard and the
   core's composed word pattern), the default link provider
   (`$computeLinks`), diff computation (`$computeDiff`, with the
   empty-original special case and Monaco's ten-entry cache) and
   minimal format edits (`$computeMoreMinimalEdits`, racing
   Monaco's 1000ms timeout back to the raw edits) all run in the
   worker, which stops after five idle minutes or when no models
   remain. Monaco's editor worker has no tokenization method —
   tokenization is main-thread in Monaco too, so the earlier
   record that Monaco tokenizes in its worker was wrong and
   there is nothing to offload; likewise `maxFileSize` is never
   enforced by Monaco's diff provider. The remaining worker
   computations (default colours, section headers, unicode
   highlights, value-set navigation, word ranges) still run in
   the core. First word-based suggest, worker startup included,
   measured ~450ms in the conformance page; repeat ~20ms.
   Slice 2, drop/paste: the `dropOrPasteInto` controllers are
   ported over the default providers (plain text, absolute path,
   relative path, HTML): a real paste runs the providers (a
   uri-list paste inserts paths, text+HTML pastes plain text
   because the HTML provider only runs for paste-as and yields
   to text), drop inserts text or paths at the drop position,
   copy writes `application/vnd.code.copymetadata`, the
   post-edit widget and its selector, change/hide commands and
   context keys are Monaco's, and both controllers trigger the
   inline-progress manager while providers run. On the web,
   paste-as reads clipboard text only and triggers the paste
   handler directly, so no pick shows, matching Monaco. With
   only the default providers standalone (no public provider
   registration exists) no paste or drop yields more than one
   edit — relative paths need a workspace folder — so the
   post-edit widget, its selector and the resolve-edit progress
   are not reachable through the public API; that is recorded
   evidence, not a fake. `workers-run.cjs` covers 67 cases.
10. **VS Code-only platform code.** The `base` and `platform` services and utilities that only the full VS
    Code app uses (for example Electron and native-platform services) and that the editor never reaches. Ported
    last, once everything the editor needs is done. Gates: the file list recorded in milestone 0 is empty, and
    the editor's conformance suite still passes.
    Slice 1 (sizing audit first, branch `muse/milestone-10-platform`): the audit is
    `scripts/base-platform-audit.cjs`, run against the installed `monaco-editor` 0.58.0 `esm/vs` tree in
    `node_modules` (the tree conformance uses). Method: enumerate every file under `vs/base` and
    `vs/platform`, compare with `docs/base-platform-assignments.json` both ways, and compute static
    reachability (static `import`/`export ... from` only) from `editor.api.js`, `editor.main.js`,
    `editor.worker.js` and `editor.worker.start.js`. Result: the tree holds 353 files — 193 `base` JS
    (51,215 lines), 126 `platform` JS (25,760 lines), 33 CSS and the codicon font — and all 319 JS files
    (76,975 lines) are assigned, none to milestone 9 or 10: milestone 1: 70 files/16,047 lines,
    milestone 4: 124/16,102, milestone 6: 79/23,000, milestone 7: 35/13,926, milestone 8 (pinned):
    11/7,900. No file is in the tree but unassigned, none assigned but absent, regenerating the assignments
    with `scripts/assign-base-platform.cjs` reproduces the committed file byte for byte, and static
    reachability reaches 319 of 319 from the editor/worker entries (dynamic `import()` included, the same
    319). So the milestone 10 file list is empty not merely by the milestone 0 measure: the Monaco package
    ships no unreachable `base`/`platform` JavaScript at all — the VS Code-only platform code this milestone
    was scoped for (Electron and native services) is not in the package, so there is nothing of it to port
    for one-to-one Monaco parity. A literal re-port of the 319 files/76,975 lines as a Rust platform layer
    under the shell would be a different, much larger undertaking (the behaviour is already ported or
    pinned milestone by milestone; for scale, milestone 8 was about 20 commits/2 hours and milestone 9
    about 16 commits/6 hours including verification, and a line-for-line platform layer would run to
    several milestone 9s), and is not started: it needs the owner's decision, since it changes no
    observable behaviour.
    The milestone 9-ruled declarations (11 of the 20 not ported) sized and closed as follows. The
    OUTSIDE_EDITOR mouse target is real standalone surface, contrary to the milestone 9 note's implication:
    Monaco creates it while a selection is dragged outside the editor and delivers it on the runtime
    `onMouseDrag` event (with `onMouseDrop`/`onMouseDropCanceled`; none is in the typings, all are on the
    editor widget), and drag selection autoscrolls (`dragScrolling.js`). None of that existed in Ferroedit —
    no drag-and-drop of a selection at all, no autoscroll, and `onMouseMove` fired during drags and outside
    the editor where Monaco fires neither. Slice 1 ports `MouseDownOperation`, `dragScrolling` and the
    `DragAndDropController`/`DragAndDropCommand` behaviour into the shell (about 976 lines of Monaco
    behaviour; `mouseTarget.js` hit-testing was already ported), including the dnd decoration, `mouseStyle`
    transitions, copy with the trigger modifier, Escape cancellation, mouse-up/leave sequencing under
    pointer capture, and the geometric bottom-edge hit test. `tests/conformance/mouse-run.cjs` drives a real
    mouse on both sides: 13 of 13 cases match (drag below/above/left/right held to the document edge,
    plain leave/enter, gutter drag, dnd targets on all four sides, Escape cancel, move/copy/undo, click on
    a selection). `IMouseTargetOutsideEditor` flips to `ported`: 446 of 465. The other ten are
    evidence-closed types-only, with the evidence strengthened and recorded in
    `docs/api-declarations.json` and exercised by the api-full `m10RuledDeclarations` case (api full 50 of
    50): tree-sitter (`SyntaxNode`/`QueryCapture`; standalone's library service supports no language and
    throws for the parser class, so the 1,307-line backend is unreachable standalone), comment threads
    (four types; the only comment-thread code in the package is four `MenuId` constants, no registration
    surface), and the inline-completion model/provider-option types (four; the provider fields are accepted
    but never consumed in 0.58.0 — the gutter menu's model options are a hardcoded empty list,
    `modelInfo`/`setModelId` are stored and never read, and `providerOptions`/`setProviderOption` are read
    nowhere in the package). `ThemeIcon`/`IconPath` stay accepted-not-rendered, as ruled. Remaining gaps
    recorded from the slice: the outside target does not jump view zones or handle RTL lines, drag-scroll
    timing is Monaco's formula but frame delivery differs (held end states match), and the whole
    conformance suite has not been rerun for the milestone 10 gate (mouse 13/13, api 203/203 with full
    50/50, view 14/14 pixel-exact 11/11, input 19/19, contrib2 15/15 are green).
11. **Rust TypeScript language service.** Replace the pinned
    `typescriptServices.js` (9,075,748 bytes; stored split into three
    byte-slice parts with a reassembly loader since milestone 8, because
    the single file exceeds the GitHub connector's 7,657,983-byte
    per-file push limit) with a Rust port of the TypeScript compiler's
    language-service subset, so the whole editor is Rust instead of
    carrying a 9MB JavaScript compiler in the worker. Rationale: the
    experiment is whether a fully Rust Monaco is performant, and the
    pinned worker is the largest remaining JavaScript component; a Rust
    service also removes the 9MB parse/JIT startup cost Monaco pays when
    the TypeScript worker first loads. Exactness is non-negotiable, as
    everywhere else: diagnostics, completions, hover, rename and the
    rest must match the pinned JS worker, oracle-tested the same way as
    every other feature, with divergence treated as a failing test.
    Ruled out: oxc (no full type checking, so diagnostics and
    completions would diverge — a different implementation, not the
    same behaviour) and the TypeScript 7 WASM build for now (~51MB
    `tsc.wasm`, experimental API, and a different TypeScript version
    than Monaco 0.58 pins, so outputs would drift; the pinned worker is
    the JavaScript TypeScript 5.9.3, and that is the version this port
    matches). Desk-spike size estimate (2026-12-25, no
    build): Ferroedit's ~104k lines of Rust compile to 6.18MB of WASM
    (~59 bytes/line); the TypeScript compiler is ~300k lines, so a
    naive port is ~17MB and the language-service subset Monaco needs
    (parser, binder, checker, services) roughly 9–12MB raw, 3–5MB
    gzipped, against the JS bundle's 9.1MB raw / 1.59MB gzipped — so
    the win is startup and steady-state performance, not bytes, and
    splitting stays necessary regardless. Design: lazy modules at
    feature boundaries rather than one monolithic WASM — parser first
    (~1.4MB by the oxc parser anchor) for highlighting and basic
    editing, binder+checker deferred until diagnostics or completions
    are first requested, `lib.*.d.ts` data loaded on demand per
    target/lib settings, and per-feature service modules, so sessions
    that never ask for type checking never pay for it. Sequencing:
    after milestones 9 and 10, so the editor itself is finished first;
    the first slice is parser+binder with oracle tests, to measure
    whether the compiler port's pace resembles the editor port's
    before committing to the checker. Gates: per-feature oracle
    conformance against the pinned JS worker, startup/latency/memory
    benchmarks against it on large TypeScript files, and the pinned
    file removed only when the Rust service matches it.
    Threading (owner decision 2026-12-26, dropped 2027-01-01, see below): internal only, no Monaco
    API addition. Design the checker for parallel per-file checking
    from the start (hard to retrofit); ship single-threaded first for
    exactness; then enable WASM threads only when SharedArrayBuffer is
    available at runtime (cross-origin isolation), with automatic
    single-threaded fallback. Output must be identical either way,
    including deterministic diagnostic ordering. Parser stays
    sequential per file; parallel across files on load. (Native tsgo
    parallelizes its checker, but Go's WASM target is single-threaded,
    so this is an advantage a Rust port can have in the browser.)
    Slice 1, parser and binder (2026-12-26), done and not yet wired
    into the worker. `crates/ferroedit-ts-syntax` ports the scanner,
    parser, JSDoc parser and pragmas; `tests/conformance/ts-parse-run.cjs`
    compares every node, node array and parse diagnostic with the pinned
    compiler: 7,678 of 7,678 cases (lib files, Monaco's sources, the
    pinned compiler's own 9MB, snippets and seeded mutations; 1 more
    where TypeScript itself throws), and 6 further seeds of 40,000
    mutations each. `crates/ferroedit-ts-binder` ports the binder;
    `ts-bind-run.cjs` compares every node's symbol, locals and flow
    node, every symbol table, the whole flow graph, the node flags the
    binder writes and every bind diagnostic, under six sets of compiler
    options: 9,165 of 9,165 cases (1 more where TypeScript throws), and
    6 further seeds of 30,000 mutations.
    One deliberate difference, decided by the owner (2027-01-01: keep
    it): TypeScript 5.9.3 never returns from a JSDoc tag name that ends
    with `-` where its comment ends (`/** @ts-*/`), because
    `scanJsDocToken` tests
    `pos < end && isIdentifierPart(char) || char === '-'`. The port
    stops at the comment's end; the two oracle runs leave such inputs
    out and count them.
    The checker reports a regular expression's syntax errors as TypeScript does
    (`scanner/regular_expression.rs`, cases in `ts-check-regex.cjs`).
    Gaps: JSON parsing (`parseJsonText`) is not ported, as the
    worker never gives a file the JSON script kind; JSDoc parsing modes
    other than `ParseAll` are not ported, as the worker uses only that;
    a private name's symbol carries the file's symbol index where
    TypeScript has its global symbol id; parser and binder recurse as
    deeply as the source nests, so the worker's WASM stack must be sized
    for it when they are wired in. No incremental parser is needed: the
    worker's `getChangeRange` returns undefined, so TypeScript reparses
    whole files.
    Slice 2, checker and language services (2026-12-27).
    `crates/ferroedit-ts-checker` ports program, module resolution, the
    checker, suggestion diagnostics, quick info, definition, signature
    help, completions, references, rename, highlights and inlay hints.
    `tests/conformance/ts-check-run.cjs` compares each with the pinned
    compiler. Cases that match, by `--feature` (2027-01-01): diagnostics 753 of 753,
    suggestions and locations 485 of 485 each, files and globals 27 of 27 each, corpus 782 of
    782, quickinfo 496 of 496, definition 495 of 495 (1 skipped), signaturehelp 493 of 493,
    completions 503 of 503 (2 skipped), references, rename and highlights 510 of 510 each,
    inlayhints 501 of 501, codefixes 618 of 618 (5 skipped), options 44 of 44, emit 2,436 of 2,436
    (6 skipped) and declarations 618 of 618. That is 10,293
    of 10,293 cases. All 779 broken-code quick fix cases (`WIDE=1`, 3 skipped) match too. A
    skipped case is one where the pinned compiler itself throws.
    Slice 3, the worker (2026-12-27; the default since 2027-01-01). `web/rust-ts.worker.js`
    serves Monaco's worker methods from two modules: `ferroedit-ts-wasm-syntax` (612KB, 201KB
    gzipped) loads with the worker, and `ferroedit-ts-wasm` (5.26MB, 1.59MB gzipped) on the first
    request that needs types; `lib.js`, the library declarations, is the pinned one.
    `web/workers.js` starts this worker for `typescript` and `javascript`, and the compiler it
    replaces (`ts.worker.js`, `tsWorker.js`, `typescriptServices.js` and its three parts) is no
    longer shipped: the tests read the copy in `node_modules/monaco-editor` and check its SHA-256
    (`scripts/ts-pinned.cjs`). `customWorkerPath` behaves as it does in Monaco, where loading it
    throws in a module worker. `ts-worker-run.cjs` compares the two workers through Monaco's
    worker API: 1,986 of 1,986 answers match, deeply nested code included. Speed and memory on a
    5,000-line file are in `tests/bench/TS_RESULTS.md`: first syntax errors 325ms against
    Monaco's 1,413ms, first type errors 1,125ms against 1,415ms, type errors after an edit 353ms
    against 543ms, completions after an edit 90ms against 87ms, hover 3.7ms against 3.0ms, and
    184MB of renderer memory against 467MB. The Rust service makes a new checker on every change
    and reuses unchanged parses, bindings and interned names; copying the library symbols and
    merging globals is what is left of the edit cost. Completions, hover, definition, references,
    rename, highlights and signature help answer without checking the whole file first, as
    TypeScript does, and match it in both orders (`FRESH=1` on `ts-check-run.cjs` asks before the
    diagnostics).
    Quick fixes (2026-12-27): `checker/code_fixes.rs` answers
    spelling, unused declarations, missing `const`, missing `this.`,
    unreachable code, unused labels, missing call parentheses, `NaN`
    comparisons, `extends` to `implements`, `=` to `:`, bigint,
    accidental call parentheses, unnecessary `await`, `const` to
    `let`, missing `await` (both forms), missing `async`, ignoring
    errors in checked JavaScript, class property initialization,
    `override`, conversion to `unknown`, `declare` properties,
    decorator calls and parentheses, parameter names, indexed access
    types, element access, named tuple members, missing `new` and
    `typeof`, expected commas, and auto-import of named and default
    exports (a new import, a name added to an existing one with its
    ordering and `type` rules, or qualifying by a namespace import;
    `checker/import_fixes.rs`), and the missing property, method, index
    signature, enum member, function declaration and object-literal
    properties (`checker/member_fixes.rs`), and inferring types from
    usage, with JSDoc comments in JavaScript files
    (`checker/infer_fixes.rs`), an empty export, a missing `super`
    call, an async function's return type, `void` in a resolved
    `Promise`, JSDoc types in TypeScript and missing constraints
    (`checker/misc_fixes.rs`), and the members a class lacks of an
    interface it implements or an abstract class it extends
    (`checker/class_fixes.rs`), missing
    parameters and annotating from JSDoc (`checker/param_fixes.rs`), `require` to `import`, a JSDoc typedef to a type and
    `undefined` on an optional property (`checker/conversion_fixes.rs`), and
    missing JSX attributes, wrapping in a JSX fragment, invalid JSX
    characters, converting to a default import and the type-only import
    and export fixes, and exporting a member another file imports.
    Text the printer writes is formatted
    in place as `formatNodeGivenIndentation` would.
    Also ported (2026-12-28): conversion to an ES module, to a class and
    to an `async` function, unmatched JSDoc `@param` tags, merging
    inferred JSDoc tags, auto-import with `require` and of `export =`
    modules, and missing parameters of functions in other files.
    `ts-check-run.cjs --feature=codefixes` compares all of these; it
    also lists the pinned compiler's other fixes by how often it offered
    them. All of them match, also those offered in the 13 real packages given as extra cases
    (`MORE_CASES`, 2027-01-01), with their 504 hover cases.
    Also ported: the return-value, implicit-`this`,
    literal-type-to-mapped-type and invalid-import-syntax fixes, and
    members added to a file other than the one with the error.
    Module resolution (`resolution.rs`: classic, node10, node16 and
    bundler, with `package.json` exports) and the module, JavaScript
    and JSDoc rules that had stopped the checker are ported. Also
    ported since: import fixes that drop `type`, that bring in a JSX
    namespace or a UMD global, and that name a module by `baseUrl` or
    `paths`.
    Gaps: of the 65 quick-fix names a text scan of the pinned
    file finds, `fixEnableJsxFlag`, `fixModuleOption` and
    `fixTargetOption` are not ported: all three return nothing without
    a config file, which the worker has none of. Hover also matches
    at every name of the 15 real packages given as extra cases
    (`MORE_CASES`, 2026-12-30). Emit: `getEmitOutput` writes JavaScript for
    ECMAScript, CommonJS, AMD, UMD, System and Node-format modules (and
    `preserve`) of targets ES5 to ESNext, with
    types removed; `enum`, `namespace`, parameter properties, JSX and
    `experimentalDecorators` (with `emitDecoratorMetadata`)
    transformed; and standard decorators, class fields, private names, `accessor`, `static` blocks, `super` in static
    members, optional
    chains, `??`, logical assignment, `**`, object spread, `catch`
    without a binding, `using` declarations and `async` functions lowered for older targets,
    and classes, arrows, block scoping, destructuring, spread, `for...of`, template literals and
    generators for ES5;
    helpers from `tslib` under `importHelpers`
    (`crates/ferroedit-ts-emit`). `ts-emit-run.cjs` compares the printer
    (7,678 of 7,678 files) and `ts-check-run.cjs --feature=emit` the
    output (2,436 of 2,436 cases, 6 more skipped). A target of ES3, which TypeScript no
    longer has, gets ES5 output as it does there. Declaration files of TypeScript sources are written, also as one file under
    `outFile`, with their maps and preserved `<reference>` comments, and the errors they report
    (names that cannot be used, and those of `isolatedDeclarations`) come with the output and with
    the semantic errors (`ts-check-run.cjs --feature=declarations`: 618 of 618 cases match). Declaration files of
    JavaScript sources are written from their symbols as TypeScript does
    (`checker/js_declarations.rs`).
    The quick fix for the `isolatedDeclarations` errors (`fixMissingTypeAnnotationOnExports`) is
    ported and compared with the other quick fixes. Source maps are written beside the source or
    inline. Where
    TypeScript overflows its stack (`typeof` an unexported generic
    reused across modules) the port prints the type structurally.
    Done (2027-01-01), without threading (below), with these differences and gaps recorded above: a JSDoc tag name ending
    in `-` where its comment ends (TypeScript never returns; the owner decided on 2027-01-01 to keep the difference), the
    structural print where TypeScript overflows its stack, a private name's symbol id, no
    `parseJsonText` and only the `ParseAll` JSDoc mode (neither reached by the worker), and the
    three quick fixes that need a config file.
    Threading: left out (owner decision 2027-01-01, replacing that of 2026-12-26). Every request of Monaco's worker names one
    file, so checking files in parallel would speed no request up, and separate checkers would not
    give Monaco's text: TypeScript orders union members by when each type was first made, so after
    another file has used `"y"` Monaco prints `'"y" | "x"'` where a checker of the one file prints
    `'"x" | "y"'`. Parsing and binding, which could run in parallel on load, take about 28ms
    natively for the benchmark's program. `Program` shares its files through `Rc`, so it is not
    `Sync` yet, and threads in WASM would need a nightly Rust build and a cross-origin isolated
    page. Modules are split in two, not per feature: every type-based service shares the checker,
    and `lib.js` loads whole, as in Monaco.
12. **Thin JavaScript shell.** Move the editor logic in `web/ferroedit.js` to Rust, so that the shell
    matches the milestone 6 ruling (section 7 item 6: "the thinnest shell"). In progress: suggest, inline completions, hover, code actions, go to and peek, hints, rename, find,
    folding, formatting, code lens, links, colors, quick input, the popup menus and sticky scroll's
    decisions, snippets, the editor's keybindings, the mouse's decisions, line wrapping, the minimap's text and the screen's lines are moved.
    - State (2026-12-30, at 83c257e): the file is about 24,600 lines. `StandaloneEditor` is about 21,500
      of them, with 821 methods and 134 private fields. Rust already makes many of the decisions (148
      imported WebAssembly functions), but JavaScript holds the features' state, orders their
      asynchronous work, does position arithmetic and builds some widgets itself (menus, the banner,
      peek and zone widgets). No ruling keeps that logic in JavaScript.
    - Rust gets: each feature's state, its ordering, cancellation and stale-result rules, its range and
      position arithmetic, and the widgets JavaScript builds now (into the Rust view).
    - JavaScript keeps only: the Monaco API, calls to provider callbacks, and firing events.
    - Order: one feature at a time (suggest, inline completions, hover, code actions, go to and peek,
      parameter and inlay hints, rename and linked editing, find, folding, formatting, code lens, links
      and colors, then input and rendering).
    - Gates, per feature: its conformance suites against Monaco 0.58.0 still pass, no divergence is added,
      and the benchmarks (`tests/bench`) are run before and after.
    - Its order against milestone 11 is the owner's decision.
    - Suggest (2027-01-01): its state and rules are in `ferroedit-core` (`suggest_session.rs`, unit
      tests), and Rust draws the widget (`ferroedit-wasm` `suggest_session.rs`). JavaScript keeps the
      provider calls, the completion objects, cancellation tokens, timers, applying edits and events.
      `web/ferroedit.js` went from 24,595 to 23,918 lines. The editor suites and `cargo test` (220)
      pass, with one case added (suggesting after the editor gets another model). The view benchmark
      shows no slowdown: typing is a median 54.4ms of main-thread work per keystroke (56.9 before),
      and the first render 319ms (327 before). Monaco's are 7.5ms and 120ms, a gap the move does
      not change.
    - Inline completions (2027-01-01): their state and rules, the ghost text and inline edit
      decorations and the widget's layout are in Rust (`inline_session.rs` in both crates).
      JavaScript keeps the provider calls, lists and item objects, timers, edits and callbacks.
      `web/ferroedit.js` is 23,208 lines. The editor suites and `cargo test` (226) pass, and the view
      benchmark shows no change (typing 55.0ms a keystroke, first render 319ms).
    - Hover (2027-01-01): the content hover's controller (when a computation starts, what stays while
      the mouse moves, when a result is shown, the keys) and the warning texts are in Rust
      (`hover_session.rs` in both crates). JavaScript keeps the providers, part objects, timers and
      the rows it hands to the view; the glyph margin hover stays JavaScript. `web/ferroedit.js` is
      23,027 lines. The 9 suites that use hover pass (`cargo test`: 231), with those that
      use the mouse and text warnings, and the view benchmark shows no change.
    - Code actions (2027-01-01): the controller and menu state (the seven commands, what a finished
      collection does, the lightbulb's look and place, the menu's rows, keys, mouse and scroll, the
      nearby quick fix merge) are in Rust (`code_action_session.rs` in both crates). JavaScript keeps
      the providers and their actions, timers, decorations and edits. `web/ferroedit.js` is
      22,704 lines. The code action suite passes 34 of 34 (`cargo test`: 236).
    - Go to and peek (2027-01-01): the references peek (selection, tree rows, focus, clicks, keys,
      how a reference opens, the frame and rows the view draws) and the go-to keys are in Rust
      (`goto_session.rs` in both crates). JavaScript keeps the providers, zone widget, preview editor,
      command dispatch and definition link. The quick input is not moved yet. `web/ferroedit.js` is
      22,427 lines. The go to (31 of 31) and quick access (29 of 29) suites pass (`cargo test`: 239).
    - Parameter and inlay hints (2027-01-01): the parameter hints controller (queued triggers,
      states, typed characters, keys, what a change does to the widget) and the inlay hints decisions
      (when they show, which lengths hold while typing, mouse gestures, the part menu) are in Rust
      (`hints_session.rs` in both crates). JavaScript keeps the providers, their results, timers and
      decorations; code lens is not moved yet. `web/ferroedit.js` is 22,353 lines. The hints suite
      passes 21 of 21 (`cargo test`: 242), and the view benchmark shows no change.
    - Rename and linked editing (2027-01-01): the rename input (selection, keys, suggested names,
      the button, what accepting does, what the view draws) and when linked ranges are asked for or
      mirrored are in Rust (`rename_session.rs` in both crates). Word highlighting keeps its request
      bookkeeping in JavaScript (its rules were already in the core). `web/ferroedit.js` is 22,237
      lines. The rename suite passes 43 of 43 (`cargo test`: 244), and the view benchmark shows no
      change.
    - Find (2027-01-01): the search was already Rust; now the find keys, the search and replace
      histories, the history hint, what is read out and the widget's height are too
      (`find_session.rs` in both crates). JavaScript runs the actions and places the extra space above
      the text. `web/ferroedit.js` is 22,024 lines. The find suite passes 36 of 36 (`cargo test`: 247).
    - Folding (2027-01-01): the model and commands were already Rust; now the folding click, the
      merge of folded and host-hidden lines and the command argument check are too. The model-to-view
      line arithmetic stays with the rendering, which moves with input. `web/ferroedit.js` is
      21,985 lines. The folding suite passes 25 of 25 (`cargo test`: 248).
    - Formatting and code lens (2027-01-01): formatting's decisions were already Rust; JavaScript
      keeps the provider calls and applying the edits. For code lens, how the lens widgets follow
      their lines after a refresh or an edit and the menu labels are now Rust. Fetching, resolving
      and placing them stay JavaScript. `web/ferroedit.js` is 21,968 lines. The hints and code lens
      suite passes 21 of 21 (`cargo test`: 249).
    - Links and colors (2027-01-01): the click-link gesture, its keys and an editor target's
      fragment are now Rust, as are the color picker's model (`color_session.rs`) and when a
      hover or click shows it. Provider calls, decorations and edits stay JavaScript.
      `web/ferroedit.js` is 21,893 lines. The links suite (13 cases) and color suite (14 cases)
      pass (`cargo test`: 251).
    - Quick input (2027-01-01): the value and selection, the active row and scroll, focus moves,
      the input's keys and the command history are now Rust (`quick_input_session.rs`). Providers,
      rows and what accepting does stay JavaScript. This also fixed Ctrl+Home, which did nothing
      in the port and focuses the first row in Monaco (now a quickaccess case).
      `web/ferroedit.js` is 21,800 lines. The quickaccess suite passes 30 of 30 (`cargo test`: 253).
    - All 41 editor suites passed after the quick input move (2027-01-01, at 660007c).
    - Menus and small widgets (2027-01-01): the context menu's entries (`context_menu.rs`), the
      menus' DOM, the unicode banner and its text, the exclude options and the post-paste button
      and list are now Rust (`menu_widget.rs`). The post-paste widgets have no suite: the default
      providers never offer two edits, so the public API cannot show them.
      `web/ferroedit.js` is 21,577 lines. The gaps, misc, codeaction, goto, format, rename, hints,
      quickaccess, contrib2 and view suites pass (`cargo test`: 255).
    - Sticky scroll (2027-01-01): which model the lines come from, the indentation regions' cache,
      each line's number and folding icon, the focus commands and the scroll after a fold are now
      Rust (`sticky_session.rs`). The lines' spans and decorations are still gathered in
      JavaScript, and the render loop now shares that span code.
      `web/ferroedit.js` is 21,490 lines. The contrib2, hover, folding, view, minimap and gaps suites
      pass (`cargo test`: 257).
    - Snippets (2027-01-01): variables, indentation, the edits, the tabstops and the walk through
      them are now Rust (`snippet_session.rs`). JavaScript gathers the clock and random values,
      applies the edits and decorations, and registers the choice list.
      `web/ferroedit.js` is 21,338 lines. The suggest, inline, gaps, contrib2 and input suites pass
      (`cargo test`: 260).
    - Keybindings (2027-01-01): the editor's own shortcuts, the `CtrlCmd+K` chords and the default
      keys are now Rust (`keymap.rs`). The features' widgets still take their keys through their
      JavaScript handlers. `web/ferroedit.js` is 21,268 lines. The input, type, enter, find,
      folding, goto, hover, codeaction, rename, suggest, inline, hints, quickaccess, format, view
      and neighbouring suites pass (`cargo test`: 262).
    - Mouse (2027-01-01): what a press starts, what a drag selects, the scroll speed outside the
      editor and where a dragged selection lands are now Rust (`mouse_session.rs`). Hit testing's
      Monaco targets and the drag's animation frames stay JavaScript. `web/ferroedit.js` is
      21,173 lines. The mouse, input, folding, links, view, hover, goto, codeaction, hints, color,
      inline, diff and neighbouring suites pass (`cargo test`: 264).
    - Wrapping (2027-01-01): the wrapping column, where lines break and the wrapped document's height
      are now Rust (`wrapping.rs`), still the approximation section 7 records. `web/ferroedit.js` is
      21,156 lines. The view, api, diff, folding, minimap and neighbouring suites pass
      (`cargo test`: 265).
    - The minimap's text (2027-01-01): JavaScript built the token runs of every line on each edit and
      sent them to the view as JSON on each frame. The view now reads the lines it draws from the
      model. With the minimap on, the default, on the benchmark's 50,000-line document, typing went
      from 514 ms to 70 ms per keystroke (Monaco 10 ms), the synchronous part of a scroll step from
      103 ms to 6.5 ms, and the first render from 1,055 ms to 359 ms (one run each, medians).
      `tests/bench` runs with the minimap off, which hid this. A surrogate pair across the minimap's
      last column also made the view drop the frame; a minimap case covers it. `web/ferroedit.js` is
      21,133 lines. Minimap 12/12, view, gaps, contrib2, diff, api and neighbouring suites pass.
    - Sticky scroll's outline (2027-01-01): it was sent from JavaScript and rebuilt for every sticky
      state, on each keystroke. Rust now keeps it until the next outline arrives. Typing in the
      50,000-line document with the minimap off went from about 62 ms to 34 ms per keystroke
      (Monaco 9 ms). The contrib2, folding, view, hover and neighbouring suites pass.
    - Still open: typing in that document is about 4 times slower than Monaco. A profile of the
      rest shows bracket matching reading the document after each edit, the caret's position
      measured from the DOM, and occurrence highlighting and inlay hint ranges.
    - The screen's lines (2027-01-01): token spans, decoration boxes and classes, injected text,
      the current line and wrapped pieces are now built in Rust (`view_lines.rs`) from the model,
      and no longer cross from JavaScript as JSON text per line. `web/ferroedit.js` is 20,951
      lines. Typing and scrolling speed did not change. 22 editor suite groups pass, view's
      pixel comparison among them (`cargo test`: 266).
    - The message over the cursor and the empty editor's placeholder are built in Rust
      (`overlay_widgets.rs`). `web/ferroedit.js` is 20,928 lines.
    - All editor suites passed after the screen-lines move (2027-01-02). Several runners did not
      wait for their HTTP server and failed at startup in a run of all suites; they wait now.
    - The layout info (2027-01-02): `EditorLayoutInfoComputer` and the minimap's layout are Rust
      (`layout.rs`). The new code matched the old JavaScript on 100,000 random layouts. That found
      that numbers crossing to Rust as JSON could be off in the last bit; `serde_json` now parses
      them exactly. `web/ferroedit.js` is 20,715 lines. The suites the layout touches pass
      (`cargo test`: 267), and the view benchmark shows no change. A suite now and then fails at
      startup when run after others, and passes alone.
    - Where it stands (2027-01-02): each feature's main state and rules are in Rust, with the widgets.
      Still in JavaScript: the Monaco API; provider calls, with their timers, cancellation tokens and
      latest-request counters (folding, hints, code lens, links, colors, word highlighting, semantic
      tokens); building the objects that providers and events take (hover parts, quick input rows,
      hit-test targets); and routing the view's events. The counters and builders fall short of the
      definition above. Whether to move them too is the owner's call; milestone 13 starts meanwhile.
    - Still to move for the features listed as moved: their timers, cancellation tokens and
      generation counters are mostly still JavaScript (links, colors and code lens among them),
      and this item gives Rust their ordering and stale-result rules. The zone and peek widgets'
      DOM is also still JavaScript.
    - The owner chose to finish the leftovers before milestone 13 (2027-01-01).
    - Request ordering and cancellation (2027-01-02): which request is current and which token is
      cancelled are Rust (`requests.rs`, `code_action_session.rs`) for folding, code lens, inlay
      hints, links, colors, word highlighting and code actions. A new comparison
      (`cancel-run.cjs`, 68 cases over 17 provider kinds) records when each provider's token is
      cancelled against Monaco. It found, and this closed: tokens never cancelled when a request
      was overtaken; tokens cancelled after their answer (hover, completion, signature help, code
      actions); rename and quick outline requests surviving a model swap; linked editing asking
      before the first render; quick fix not collecting once on its own first, or asking again
      when there are no markers; inline completion tokens left open. All 68 match.
    - The builders (2027-01-02): hover parts, quick input rows and `getTargetAtClientPoint`'s
      answer are built in Rust. A new comparison (`target-run.cjs`, 10 cases over a grid of
      points) found, and this closed: the cursor, the scrollbars, the overview ruler, view zones,
      wrapped line widths, mouse columns with tabs, and tabs on wrapped lines drawn with the wrong
      width (a wrapped `wrap-run.cjs` case holds that). Cursor elements are now in the page,
      hidden, without focus, as in Monaco.
    - Event routing (2027-01-02): which features hear a key, press, move, release, wheel, context
      menu or resize event, in what order, and what ends it there are Rust (`view_events.rs`).
    - The zone widget's arrow style rule and sash resize arithmetic are Rust (`contrib2.rs`); the
      peek view's DOM was already `goto_widget.rs`.
    - **Leftovers finished (2027-01-02).** Still in JavaScript, by the definition: the Monaco API,
      provider calls, event firing, timers (`setTimeout` calls whose delays Rust computes), and the
      bare containers those need (a view zone's node, the content widgets' layer, the ARIA alert
      regions, dynamic CSS rules). The owner then ruled that these move to Rust as well
      (milestone 16).
13. **Recorded gaps.** Make the divergence register true (section 5). Started 2027-01-02: the gap list is
    in section 5.
    - Go through every "recorded gaps" or "known gaps" note in milestones 3 and 5 to 9 (about 30
      notes) and check each item against the current build and Monaco 0.58.0.
    - Remove what is closed. For each item still open, add a failing conformance case and a register
      entry, then close it. An item that cannot or should not match goes to the owner as a decision.
    - Gates: no divergence is recorded only in prose, and the register has no open entry.
14. **Diff editor view in Rust.** `web/diff.js` (about 3,500 lines, about 90 `createElement` calls)
    builds the diff editor's DOM in JavaScript, against the milestone 6 ruling that the view is Rust.
    Not started.
    - Rust gets the view (side by side and inline, decorations, alignment and deleted-code zones,
      overview ruler, accessible viewer, multi-file editor) and its state. JavaScript keeps the Monaco
      API and events until milestone 16.
    - Gates: the diff editor's conformance cases still pass, no divergence is added, and benchmarks are
      run before and after.
15. **Monaco's own JavaScript on the page.** Outside the workers, the page still loads about 26,000
    lines of Monaco's code from `web/pinned` (87 files by static import, mostly `vs/base`): the
    markdown renderer (`base/browser/markdownRenderer.js`) with what it imports, and the diff result
    classes (`linesDiffComputer.js`, `rangeMapping.js`, `lineRange.js`, `range.js`). Milestone 8
    vendored them, although milestone 0 records the owner's decision that `base` and `platform` are
    ported to Rust with no runtime dependency on Monaco's JavaScript. Not started.
    - Port them to Rust. `marked`, `dompurify` and `@vscode/diff` stay pinned (section 3).
    - Monaco's editor worker (also its own code) is ported too, under the owner's 2027-01-02 ruling
      that everything is to be in Rust.
    - Gates: the markdown and diff conformance cases are identical, and the main thread loads nothing
      from `web/pinned` but third-party packages, language definitions and assets.

16. **No hand-written JavaScript.** Move all the editor's remaining hand-written JavaScript to Rust
    (the owner, 2027-01-02: "I really want everything to be in rust though"). Not started.
    - This replaces the milestone 12 definition, under which JavaScript kept the Monaco API,
      provider calls, event firing, timers and bare containers. All of those move too. New behaviour
      is written in Rust from now on.
    - Size (2027-01-02): about 33,000 hand-written lines in `web/*.js`, mostly `ferroedit.js`
      (21,000) and `diff.js` (3,500), then the types, model, language provider, service, theme,
      language and worker files, `rust-ts.worker.js` among them. About 4,300 more lines are written
      as JavaScript by scripts (`editor-options.js`, `settings.js`, the message table): their
      generators write Rust instead.
    - First, a names and types check, so that the move cannot change the public API (the owner,
      2027-01-02): a run compares the shipped `.d.ts` and the exported names with `monaco.d.ts` of
      monaco-editor 0.58.0 and fails on any difference. It runs in CI. The package ships no `.d.ts`
      today, so one has to be added.
    - Then one module at a time, with every suite passing unchanged.
    - What is expected to stay JavaScript. Each row is to be confirmed by trial before the move, and
      anything found later is added here with its reason:

      | What | Why it cannot be Rust |
      |---|---|
      | The WebAssembly glue, `web/pkg/*.js` (generated) | A browser starts WebAssembly from JavaScript, and WebAssembly reaches the DOM through JavaScript functions. |
      | The package entry module (to be generated) | A page imports the editor from a JavaScript module, and a module's export names are fixed in its text. |
      | The files that workers start from (to be generated) | A worker is started from a script URL, and that script loads the WebAssembly. |
      | A few one-line helpers: hand `this` to a Rust function (`new monaco.Range` and the like), `import()` a file on demand, read `import.meta.url` | wasm-bindgen has no Rust form for them. The other way, building code from strings, is forbidden by strict content security policies. |

    - Unchanged, because it is not the editor's own code: the pinned third-party packages (marked,
      DOMPurify, `@vscode/diff`, the CSS, HTML and JSON language services; the ruling of 2026-12-24
      in section 3) and the language definitions. Porting them is not planned unless the owner asks.
    - The test suites (`tests/`) stay in JavaScript (the owner, 2027-01-02: "Keep them in JS").
      The move leaves them alone.
    - Not covered: the build scripts, benchmark pages and demo page (`scripts/`, `bench/`,
      `web/index.html`), which are tools around the editor.
    - Gates: every conformance suite passes, the names and types check passes, benchmarks are run
      before and after, and `web/` holds no hand-written `.js` outside the rows above and
      `web/pinned`.

17. **Architecture and design review.** Go over the whole project and make sure it has a clean
    architecture and design (the owner's request, 2026-12-31). Not started.
    - Cover the Rust crates and how they depend on each other, the public API and its
      WebAssembly interface, the tests and build scripts, and the documentation.
    - Record what is unclear, duplicated or in the wrong place, then fix it without changing behaviour.
    - Gates: every conformance suite passes as before, and nothing is added to the divergence register.

18. **Release as an npm package.** Publish the editor so that another project can install and use it.
    - Name: `ferroedit`, chosen by the owner.
    - `package.json`: remove `"private": true`, choose the first published version (now 0.1.0), and declare
      the entry points and package contents, including the built WebAssembly.
    - License: add a root `LICENSE` file (`package.json` and `Cargo.toml` declare MIT), and ship the
      Monaco and third-party notices of the pinned files with it.
    - Publishing: a publish step in CI, run from a version tag (there are no tags or publish step yet).
    - Optional: a hosted demo of `web/index.html`.
    - Gates: the packed tarball installs into an empty project, and an editor renders there. The names
      and types check of milestone 16 passes. Publishing itself waits for the owner's go-ahead.

## 8. Timeline

This section records measured progress. The earlier two-week estimate was a judgement made before any port work,
and it is superseded by the measurements below.

Measured from commit timestamps (`git log`, UTC):

- The first commit, the Rust/WASM core with the Monaco-shaped API, is 2026-12-18 19:03.
- The plan was redefined as a zero-divergence target at 2026-12-19 07:25, and the first port commit (the piece
  tree) followed at 08:15.
- Milestones 0 to 2 and milestone 3 slices A to C, and the `cursorMove` command, were committed by 2026-12-19
  18:37. That is about 11.5 hours of port work across one calendar day, and about 23.5 hours from the first
  commit to the latest.

Commit timestamps record when work was pushed, not the hours spent on it, so these figures bound the pace
rather than measure effort.

Estimates for the remaining work are not given here. Milestones 4 to 9 are different kinds of work from
milestones 0 to 3: rendering, DOM and input events, and about 260 contrib files, 60,000 compiled lines of which
each feature needs its own cases and event traces. The pace of the text, cursor and edit ports does not carry
over to them, and a figure extrapolated from it would not be a measurement. Each milestone gate records its
actual progress, and a milestone's estimate is written once its first slice is measured.

## 9. What is done

- A text model with Monaco-shaped coordinates, batched edits, undo and redo, and multi-cursor editing,
  built on a port of Monaco's piece tree (milestone 1). Undo and redo follow Monaco's `editStack.js`
  structure: recorded `TextChange` entries, the compressor, and batches applied through `applyEdits`
  (milestone 2). Batches of 1,000 or more operations collapse as `_reduceOperations` does.
- Matched to Monaco's source, with conformance evidence: `getOffsetAt` relaxed validation;
  `validatePosition` and `validateRange` with surrogate-pair handling; caller ranges validated by endpoint
  role before ordering; `applyEdits` sort order, overlap rule, empty-operation skip and change order; EOL
  by majority of line breaks, re-detected by `setValue`; the single-CR builder quirk; `getPositionAt`
  inside a CRLF pair (D-1).
- A virtualised browser layer with a hidden textarea for input. Browser e2e checks pass.
- The conformance suite described in section 6.
- The `cursorMove` command (milestone 3): `cursor_move.rs`, with the view-coordinate state in `cursor.rs`, and its
  harness step and cases (`cursor-cases.cjs`, `cursor-page.html`, `cursor-side.cjs`). Viewport directions are not ported.
- Paste, column selection and page moves (milestone 3, slice C): `paste.rs`, `column_select.rs`, and the page and column commands in `editor.rs`.
- Undo grouping for typing, deletion, Tab and outdent, and undo and redo cursor state (milestone 3, slice C): the
  operation-type rules of `cursorTypeEditOperations.js` and `cursorDeleteOperations.js`, in `edit_ops.rs` and `editor.rs`.
- Word movement (milestone 3, slice B): `word.rs`, with the word and word-part commands.
- Typing, deletion, Enter and the auto-whitespace trim (milestone 3, slice C): `edit_ops.rs` and the push path
  in `model.rs`, with the cursor placement of each edit.
- Tab and outdent (milestone 3, slice C): `indent.rs` and the tracked selections in `tracking.rs`.
- Cursors (milestone 3, slice A): `cursor.rs` ports `SingleCursorState`, `CursorCollection` (`setStates`,
  `normalize`, merge rules, `lastAddedCursorIndex`, the multi-cursor limit), the left, right, up, down, line
  and buffer moves with leftover visible columns, `CursorColumns` for tabs, full-width characters and
  surrogate pairs, select and collapse forms, select all, cancel selection, remove secondary cursors, and
  add cursor above and below.
- Benchmarks in `bench/`, which measure performance and are not part of parity.

Deliberate differences in `piece_tree.rs`, each of which does not change any result:

- Tree nodes live in an arena and refer to each other by index; index 0 is Monaco's shared sentinel.
- The `containsRTL`, `containsUnusualLineTerminators` and `isBasicASCII` flags are not kept; they are only
  inputs to search and rendering, which belong to later milestones.

## 10. Next step

Search is ported: `findMatches`, `findNextMatch` and `findPreviousMatch` in `text_search.rs`, with the piece tree's
line-by-line walk (`findMatchesLineByLine`, `findMatchesInNode`) in `piece_tree.rs`. `tests/conformance/search-run.cjs`
compares them with Monaco on a fixed-seed corpus: 1402 of 1402 operations on the default corpus and 10,544 of 10,544
on a 3000-case run, including CRLF models, surrogate pairs, scoped ranges, captures and word separators. Two Monaco
behaviours are reproduced and not approximated: the piece tree searches the raw buffer inside one node (so a plain
`\r` matches across a CRLF break), and `findNextMatch` and `findPreviousMatch` first validate the start position,
moving it out of a surrogate pair.

Snapshots and `getNearestChunk` are ported too (`Snapshot` in `piece_tree.rs`, `tests/conformance/snapshot-run.cjs`:
614 of 614 steps match over the default cases with BOMs, CRLF, surrogate pairs and edits). Matching them needed the piece
tree's search cache (`PieceTreeSearchCache` with limit 1), which decides the node an insert at a piece boundary
joins, and the `_lastVisitedLine` cache of `getLineContent`; both are ported with their validate and reset points.
Still open in `js_regex`: ignore-case property classes use the single-character case variants and a small table of
multi-character simple folds (`ß`/`ẞ`, `s`/`ſ`), not the full case-folding table; the harness does not exercise that gap.

Moved with the owner's approval: the cursor moves that depend on the view (wrapped lines, folded lines and the
viewport) belong to milestone 6, which owns the view model they need.

Milestones 0 to 5 are done, apart from the gaps recorded in their entries above. Milestone 6, the view
and its input, is implemented as recorded in its entry: the Rust DOM view with Monaco's CSS verbatim,
the section 4 view gate at 12 of 12 snapshot/event-trace cases (pixel-exact 0 of 11, reported not
enforced), and the existing conformance suites green; its gaps above (pixel
parity, minimap rendering, whitespace/control rendering) remain open
against milestone 6 until closed. Sticky-scroll text and generic view zones, formerly recorded
there, are landed with milestone 7's remaining contribs.

Milestone 7's contrib features are landed, each with the recorded gaps in its entry above: find and
replace, folding, suggest, hover, code actions, rename with linked editing and word highlighting,
formatting, go to definition/declaration/type definition/implementation with references and document
symbols, parameter hints, inlay hints, code lens, links, the color picker, semantic tokens, inline
completions, the small contribs (comment, bracket matching, smart select, marker navigation,
in-place replace, font zoom, tab-focus toggle, placeholder text, message and read-only message,
long-lines helper and unicode highlighting), the remaining contribs (floating menu, middle
scroll, symbol icons, unusual line terminators, section-header computation, inline progress,
generic view zones and ZoneWidget with peek migrated onto it, and sticky-scroll text), and the
language registration and configuration
API with full selector scoring, the standalone bulk-edit service (workspace text edits applied
exactly as Monaco's does, file and custom edits throwing `bad edit - only text edits are
supported`, snippet edits literal, metadata and preview ignored for want of a preview handler),
`EditDeltaInfo` and the end-of-lifetime summary, doc-comment electric pairs, multi-file word
highlighting, and the `languages.css`/`html`/`json`/`typescript` namespace objects with their
defaults (the workers behind them are milestone 8; the getters reject until then). The
language-feature debounce service is ported with Monaco's standalone behaviour: the environment
service reports `isBuilt: false`, so every feature gets the fixed `min * 1.5` delay and nothing
adapts standalone. Of the 465 API declarations, 298 are now `ported` in
`docs/api-declarations.json` (94 at the start of milestone 7); of the 199 milestone 7 owns, 187 are
ported and 12 are not, each with an evidence-based ruling: the tree-sitter
`SyntaxNode`/`QueryCapture` types (standalone's tree-sitter service supports no languages and
throws for the parser class; types-only until the full API), the comment-thread types
(`CommentThreadRevealOptions`, `CommentAuthorInformation`, `PendingCommentThread`,
`PendingComment`; no comments contribution or `createCommentThread` surface standalone), the
inline-completion model-info and provider-option types (`IInlineCompletionModelInfo`,
`IInlineCompletionModel`, `IInlineCompletionProviderOption` and its value; the provider fields
are accepted but nothing standalone consumes them outside the unported inline-edit gutter menu),
`IconPath` (an alias of the milestone 6 `editor.ThemeIcon`, accepted as a warning icon but not
rendered standalone), and `MultiDocumentHighlight` (the provider returns a map standalone; the
shape is neither produced nor accepted).

Milestone 7's scope is complete except the explicitly ruled milestone 8/9
items. The contrib-directory audit in the milestone 7 entry accounts for all
60 directories: 10 milestone 3, 1 milestone 5, 3 milestone 6, 1 dropped by
owner ruling (`gpu`), 42 landed in milestone 7, and 3 ruled to milestone 8
(`diffEditorBreadcrumbs`, `structuralDiff`, `dropOrPasteInto`, the last also
being the missing `inlineProgress` trigger path). Also ruled to milestone 8:
codicon glyphs, the markdown renderer and sanitiser, the language workers,
the diff and multi-diff editors, minimap rendering including section-header
rendering, bulk-edit preview and file/custom workspace edits, and the
command/keybinding, notification and dialog services. Ruled to milestone 9:
the 12 unported milestone 7 declarations above (all types-only or with no
standalone surface; 187 of the 199 milestone 7 owns are ported, and 298 of
465 declarations overall) and the rest of the full API. The per-feature gaps
recorded in the milestone 7 entry stand as named there. Inline edits, the
marker peek widget and the unicode banner's reserved layout height are
landed; the suggest overtyping capturer (`$TM_SELECTED_TEXT` after
overtyping a selection) is ported with them. Next is milestone 8, the pinned
components (language workers, markdown, sanitising, the diff engine and
codicons) with the diff editor.

Performance at the milestone 7 close (`tests/bench/RESULTS.md`, 50,000-line
JavaScript document, 3 reps, medians): the first run after the remaining
contrib slices had regressed against the recorded milestone 7 numbers
(initial 306.8ms, typing busy 43.9ms, scroll frames over 33ms 1, against
Monaco 197.4ms, 15.5ms and 40) to initial 489.3ms, typing busy 139.7ms and
119 such frames (Monaco 217.5ms, 16.0ms, 41), with sync `setScrollTop`
38.8ms a step. Profiling found three main-thread scans Monaco does not do
synchronously: sticky scroll rescanning the document's indentation regions
on every scroll step and keystroke, quick suggest forcing tokenization to
the cursor line instead of Monaco's `tokenizeIfCheap`, and word-based
suggestions collecting every word of the document through the regex engine
(Monaco computes them in its editor worker). The fixes are prefiltering and
caching with no behaviour change beyond Monaco's own timing: indentation
regions cached and refreshed when the folding recomputation settles,
`tokenizeIfCheap` plus current tokens for suggest/inlay token types, a
streaming word scan with a direct scanner for the default word pattern that
stops at the 10000-word cap, section-header needle prefiltering without
copying the text, and no view-zone sync (or margin layout read) when there
are no zones. The rerun, on a more heavily loaded VM (Monaco's own initial
render 370.7ms and typing busy 23.2ms in the same run, against 197.4ms and
15.5ms recorded), measured initial 864.0ms, typing busy 124.9ms with the
sync keydown+input handler back to 18.9ms, sync `setScrollTop` 10.9ms a
step, and 20 scroll frames over 33ms against Monaco's 53. The remaining
typing-busy gap is the asynchronous work Monaco offloads to workers
(word-based suggestions, tokenization) plus the per-feature computations
recorded above; the WASM module is 5,683,402 bytes.

Milestone 8's pinned components are wired in (branch
`muse/milestone-8-pinned`): codicons, pinned markdown/sanitiser, pinned
language workers with `createWebWorker` and diagnostics, registered colour
defaults, minimap/overview rendering, standalone services, paste-as, and
the diff editor over the pinned diff computation. Conformance at the close:
codicon 1/1 (823 icons), markdown 16/16, theme 61/61, workers 7/7,
services 11/11, minimap 10/10, diff 27/27, hover 35/35, hints 21/21,
view 12/12 (pixel-exact 0/11, recorded), api 203/203; suggest 46/47 with
the same Monaco-side null-widget flake recorded at the milestone 7 close.
316 of 465 API declarations are ported. The gaps ruled to milestone 9 are
named in the milestone 8 entry; next is milestone 9, the full API.

Milestone 9 slice 1 (branch `muse/milestone-9-api`) audited all 149
remaining declarations against the Monaco oracle, implemented the
missing runtime surface named in the milestone 9 entry, and flipped
122 declarations to `ported` (438 of 465) with 46 of 46 new audit
conformance cases matching Monaco beside api 203 of 203. The 27
declarations that stay not ported carry their reasons as `note`
fields in `docs/api-declarations.json` and in the milestone 9 entry.
Slice 2 then wired language provider registration from the pinned
workers, moved word suggestions, links, diff and minimal format
edits into the pinned editor worker, and ported the drop/paste
controllers with the post-edit widget and inline-progress
trigger (see the milestone 9 entry): workers conformance grew
from 7 to 67 cases, all matching Monaco.

Slice 3 closed the remaining recorded gaps. The hide-unchanged
widget now shows outline breadcrumbs from the modified model's
document-symbol outline (`diffEditorBreadcrumbs`); the internal
`_executeStructuralDiffProvider` command is registered with
Monaco's argument checks (no public provider registration exists
standalone, so two model URIs answer undefined); and
`createMultiFileDiffEditor` matches Monaco's standalone wrapper
exactly — only `dispose`, the loading placeholder, no content API
(the Ferroedit extension was removed). All fourteen theming
participants' CSS rules are ported in registration order, so
`.monaco-colors` matches Monaco rule for rule in every built-in
theme and in a custom theme defining the conditional colours
(theme 66 of 66). Layout info is Monaco's
`EditorLayoutInfoComputer` ported whole, minimap fill/fit/sampling
included, and the view places margin, content and minimap by it;
`setBanner` prepends to the container and reserves its height;
the glyph-margin lane model feeds layout, widget/decoration
placement and mouse-target lanes; content/overlay widget and
foreign-element mouse targets are produced as Monaco produces
them; built-in actions carry Monaco's registered
`ICommandMetadata`; and service overrides are honoured with
first-create semantics (dialog/notification). Seven more
declarations flipped to `ported` (445 of 465); the 20 that stay
not ported are the four pure mapped/conditional option types,
`ThemeIcon`/`IconPath` (Monaco standalone itself does not render
the supplied icon), the TEXTAREA/OVERVIEW_RULER/OUTSIDE_EDITOR
mouse-target variants Monaco standalone does not produce through
the public surface, and the milestone 7 types-only declarations,
each with its evidence as a `note` in
`docs/api-declarations.json`. Conformance: diff 28 of 28, theme
66 of 66, api 203 of 203 with 48 of 48 audit cases, services 12
of 12, minimap 10 of 10, view 12 of 12 (pixel-exact 0/11,
recorded), find 36 of 36, gaps 20 cases 0 failing.

Slice 4 closed the pixel gate and the slice 3 noticed
divergences, and landed the aggregate and locale assignments.
Pixel-exact painting is section 4 above: 11 of 11 screenshot
cases exact and enforced, with the before/after counts recorded
there. `getActions()` and `getSupportedActions()` now return
Monaco's registration order for the 167 built-in actions
(measured from the oracle; user actions keep insertion order
after them); `editor.action.refactor` and
`editor.action.sourceAction` are supported whenever a
code-action provider exists for the model, as in Monaco, while
organizeImports/autoFix/fixAll follow the asynchronously
refreshed supported-kind set; and the banner probe's
first-line/margin geometry matches Monaco before, with and
after a banner (the one remaining geometry difference is
Monaco's internal `lines-content` size of 16777216x16777216,
where Ferroedit's native scroller carries the real content size).
The aggregate entry points landed as `web/index.js` and
`web/register.all.js` over the shell, which is the aggregate
(language definitions, css/html/json/typescript features and
contributions register there); the view gate compares their
shape with Monaco's `vs/index.js` (minus the AMD-only `lsp`
extra) and the registered language count. Locale data landed
as data: the 13 `vs/nls/lang/*.js` tables are vendored
byte-identically under `web/pinned/vs/nls/lang/` with manifest
hashes, `web/nls.js` ports Monaco's `vs/nls.js` lookup,
formatting and pseudo-localisation, and
`scripts/gen-nls.cjs` generates the English message table
(2,163 of 2,170 indices have an ESM call site) that
`localizeString` uses to localize the shell's hardcoded
strings; installing the German table localizes all 167
built-in action labels, verified in the view gate. Remaining
recorded evidence: JavaScript provider registration is
synchronous in Ferroedit where Monaco registers on language
encounter/focus, so immediately after opening a JavaScript
editor the supported-action set is ahead of Monaco's (it
matches once Monaco's registration lands, which the view gate
checks); cursor-layer blinking class state beyond the default
blink mode is not oracle-verified; padding is not included in
content height and public `getScrollHeight()` can return less
than the viewport height; and the minimap-disabled element
geometry differs (`display:none` against Monaco's zero-width
element). Declarations stay 445 of 465. Conformance: view 14
of 14 (pixel-exact 11/11), api 203 of 203 with 49 of 49 audit
cases.

Milestone 9 is closed. The final verification ran the whole suite
sequentially: cargo workspace 213 passed, bindings 11 passed, the
action suite 1881 of 1881 in 12 shards, and every conformance runner
green — run 392/392, cursor 705/705, type 1264/1264, enter 332/332,
input 19/19, search 1402/1402 operations, find 36/36, folding
25/25, suggest 47/47, hover 35/35, codeaction 34/34, rename 43/43,
format 61/61, goto 31/31, quickaccess 29/29, hints 21/21, links
13/13, color 14/14, semantic 14/14, inline 26/26, misc 14/14,
contrib2 15/15, diff 28/28, gaps 20/20, languages 16/16, view
14/14 with pixel-exact 11/11 enforced, snapshot 614/614 steps,
tokens 2024/2024, model-tokens 29/29, theme 66/66, model 88/88,
api 203/203 with the full-API audit 49/49, codicon 1/1 (823 icons),
markdown 16/16, minimap 10/10, services 12/12, workers 67/67. Two
deterministic regressions were found and fixed on the way: the model
suite (45/88 before the fix) needed the harness to disable
language-service mode configuration on the Ferroedit side as it already
did on the Monaco side, glyph lanes to read margin decorations as
Monaco does instead of requesting bracket decorations during render,
and decoration reads during an edit to merge into the edit's deferred
event; and the color suite (8/14) needed the caret box at a color
decorator column to sit half a character into the decorator width as
Monaco's does, instead of after the injected text.

The benchmark spot-check (`tests/bench/RESULTS.md`, 50,000 lines, 3
measured reps) first exposed two whole-document costs the language
providers had made reachable: the sticky outline built a full outline
model through core on every edit and discarded it (sticky scroll
reads only the compact symbol rows), and bracket match sent the whole
text and every comment/string skip range through JSON from the shell
on each update. Both are fixed — sticky keeps the compact rows, and
bracket match runs on the model in core over UTF-16 units
(jump-to-bracket on the fixture: about 172 ms to about 41 ms). Final
medians against Monaco: initial render 471.1 vs 200.9 ms, typing busy
155.1 vs 16.3 ms per key, scroll frames over 33 ms 53 vs 38. Against
the milestone 8 figures (initial 490.6 vs 215.7, typing busy 43.1 vs
14.0, scroll frames over 33 ms 4 vs 41) initial render is comparable,
but typing and scroll are worse than milestone 8 recorded; the
milestone 8 run was a single rep and its typing settle raced the
50 ms bracket-match/sticky timers that the milestone 9 providers now
make expensive, so the milestone 9 numbers are the honest baseline.
Remaining per-keystroke and per-scroll-step costs are diffuse render
and provider work, recorded here as the performance gap; performance
is measured, not part of the one-to-one definition.

Declarations close at 445 of 465 ported. The 20 not ported, each with
its evidence as a `note` in `docs/api-declarations.json`, are ruled
as follows. Evidence-closed, no standalone runtime surface to port:
the four pure mapped/conditional option types (`RequiredRecursive`,
`FindEditorOptionsKeyById`, `ComputedEditorOptionValue`,
`FindComputedEditorOptionValueById`), `MultiDocumentHighlight`
(neither produced nor accepted standalone), and the TEXTAREA and
OVERVIEW_RULER mouse-target variants (Monaco standalone's hit test
answers content-text and SCROLLBAR there, and Ferroedit matches).
Accepted but not rendered by Monaco standalone itself, so rendering
them would diverge: `ThemeIcon` and `IconPath`. Ruled to milestone
10, the VS Code-only platform code where these surfaces exist:
tree-sitter (`SyntaxNode`, `QueryCapture`), comment threads
(`CommentThreadRevealOptions`, `CommentAuthorInformation`,
`PendingCommentThread`, `PendingComment`), the inline-completion
model/provider-option types consumed by the inline-edit gutter menu
(`IInlineCompletionModelInfo`, `IInlineCompletionModel`,
`IInlineCompletionProviderOption`,
`IInlineCompletionProviderOptionValue`), and the OUTSIDE_EDITOR mouse
target Monaco creates only for drag-selection events outside the
editor. Milestone 11 replaced the pinned `typescriptServices.js` with
a Rust TypeScript language service; no remaining declaration belonged
to it. The other recorded gaps above
(synchronous JavaScript provider registration, cursor-layer blinking
beyond the default mode, padding outside content height,
minimap-disabled geometry, editor-worker computations still in core,
JSON `modeConfiguration.tokens` toggling, drop/paste post-edit
surfaces unreachable standalone) carry forward as recorded.

Milestone 10 slice 1 (branch `muse/milestone-10-platform`) ran the
sizing audit first: `scripts/base-platform-audit.cjs` verifies
`docs/base-platform-assignments.json` against the installed
monaco-editor 0.58.0 `esm/vs` tree — 353 files under `vs/base` and
`vs/platform` (193 + 126 JS files, 51,215 + 25,760 lines, 33 CSS,
the codicon font), all 319 JS files (76,975 lines) assigned to
milestones 1/4/6/7/8 and statically reached from the editor/worker
entries, none left for milestone 10, and the assignments regenerate
byte-identically. The VS Code-only platform code is not in the
Monaco package, so the milestone 10 file list is empty; a literal
Rust platform layer under the shell (319 files/76,975 lines, several
milestone 9s of work for no observable change) awaits the owner's
decision and is not started. Of the milestone 9-ruled declarations,
OUTSIDE_EDITOR turned out to be real surface — Monaco delivers it on
the runtime `onMouseDrag` event while a selection is dragged
outside the editor — so slice 1 ported the mouse-down operation,
drag scrolling and selection drag-and-drop, with
`tests/conformance/mouse-run.cjs` at 13 of 13 against Monaco and
`IMouseTargetOutsideEditor` flipped to ported (446 of 465). The
tree-sitter, comment-thread and inline-completion
model/provider-option types are evidence-closed as types-only with
no standalone surface (notes in `docs/api-declarations.json`,
api-full `m10RuledDeclarations` case, api full 50 of 50); ThemeIcon
and IconPath stay accepted-not-rendered. Conformance for the slice:
mouse 13/13, api 203/203, view 14/14 (pixel-exact 11/11), input
19/19, contrib2 15/15; the full suite rerun for the milestone 10
gate and the pure-platform decision remain open.

Milestone 10 gate (2026-12-26): every conformance suite run one at a
time passes: api 203/203 and api-full 50/50, run 392/392, action
1,881/1,881, codeaction 34/34, contrib2 15/15, cursor 705/705, diff
28/28, enter 332/332, find 36/36, folding 25/25, format 61/61, goto
31/31, hints 21/21, hover 35/35, input 19/19, mouse 13/13,
quickaccess 29/29, rename 43/43, suggest 47/47, type 1,264/1,264,
view 14/14 (pixel-exact 11/11), workers 67/67 and the rest.
The browser was Chromium 153 from `@sparticuz/chromium`, because the
run's network blocked Playwright's download. That browser and its
fonts showed three differences the earlier runs had not: the message
box was 2px taller (a hardcoded 22px line height, where Monaco's is
`normal`), the hover sat a fraction of a pixel left (Monaco rounds a
content widget's horizontal position), both fixed; and contrib2's
middle-click case pasted the other editor's selection, a fault of the
suite, which now gives both editors the same X primary selection.
The view benchmark was rerun on this build (`tests/bench/RESULTS.md`,
50,000 lines, 5 repetitions, a different machine from the milestone 9
run): initial render 361ms against Monaco's 119ms, keystroke
main-thread time (median) 67ms against 8.9ms, scroll frames over 33ms
3 against 0. The performance gap stays open.
