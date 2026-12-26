# Rustaco

A code editor core written in Rust and compiled to WebAssembly, with a JavaScript
API shaped after [Monaco](https://microsoft.github.io/monaco-editor/).

**Status: in progress, not yet a drop-in replacement for Monaco.** The goal is a one-to-one port of Monaco 0.58.0. The
text models with their API, cursors, typing, the line editing actions, themes, the DOM view with its
input, find and replace, folding, suggest (IntelliSense completion), hover, code actions, rename, linked editing, word highlighting, formatting, go to definition/declaration/type definition/implementation, references with the peek widget, document symbols with the quick outline, quick access (command palette, help, go to line/offset, go to symbol), parameter hints, inlay hints, code lens, links, the color picker, semantic tokens, inline completions, comment toggling, bracket matching, smart select, marker navigation and the other small contributions are ported and compared
with Monaco itself. Milestone 8's pinned components are wired in: codicon glyphs, Monaco's markdown renderer and sanitiser, the language workers (TypeScript, JSON, CSS and HTML services) with their providers and diagnostics, registered colour defaults, minimap and overview-ruler rendering, and the standalone command/keybinding/notification/dialog services. The diff editor is ported over Monaco's pinned diff computation. Milestone 9 (full API) is closed: 445 of 465 declarations ported with the remaining 20 evidence-noted, language provider registration from the pinned workers, editor-worker offload, drop/paste controllers, diff breadcrumbs and the structural-diff command, theming participants, layout/banner/glyph-lane/mouse-target/action-metadata parity, service overrides, the aggregate entry points (`web/index.js`, `web/register.all.js`), locale data, and the pixel gate enforced at 11 of 11 screenshot cases; the remaining gaps are recorded in the port plan. Milestone 10 slice 1: the base/platform audit finds no VS Code-only files in the Monaco package (all 319 base/platform JS files assigned to earlier milestones and reached from the editor entries), and the OUTSIDE_EDITOR drag target with drag scrolling and selection drag-and-drop is ported (446 of 465 declarations, `tests/conformance/mouse-run.cjs` 13 of 13 against Monaco); the comment-thread, tree-sitter and inline-completion model/provider-option types are evidence-closed as types-only with no standalone surface. The tables below give the state of each part, and
[docs/PORT_PLAN.md](docs/PORT_PLAN.md) has the plan.

## Layout

| Path | Purpose |
| --- | --- |
| `crates/rustaco-core` | Pure Rust text model, tokenizer, cursors, typing and editor actions. |
| `crates/rustaco-wasm` | `wasm-bindgen` layer exposing `RustacoEditor` to JavaScript, and the Rust DOM view (`src/view.rs`, via `web-sys`) with Monaco's CSS copied verbatim (`css/`). |
| `web/rustaco.js` | Thin browser shell: loads the WASM module, exposes the Monaco-shaped API and the `monaco` namespace, and orchestrates models and events. The DOM is Rust. |
| `web/model.js` | `ITextModel` and the model service. The other files of `web/` have the value classes, enums, events, markers and settings. |
| `web/index.html` | Demo page. |
| `scripts/build-wasm.sh` | Builds the wasm module and generates JS bindings. |
| `tests/js`, `tests/e2e` | Node tests for the bindings and a Chromium check for the demo. |
| `tests/conformance` | Runs the same cases in Monaco and in Rustaco, and compares the results. |

## Build and test

```sh
cargo test --workspace                 # Rust unit and integration tests
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
npm run build:wasm                     # -> web/pkg and target/pkg-node
npm run test:js                        # Node binding tests
node tests/conformance/run.cjs         # one of the comparisons with Monaco (*-run.cjs has the others)
npm run serve                          # demo at http://localhost:8080
```

The wasm-bindgen CLI version must match the `wasm-bindgen` crate version exactly.

## Design

- **Coordinates match Monaco.** Lines and columns are 1-based, and columns count
  UTF-16 code units. A position from Rust can go straight into a Monaco-shaped
  call with no conversion, and `getOffsetAt` matches Monaco's offsets.
- **Behaviour comes from Monaco's source.** Each Rust module names the Monaco files that it ports, and keeps their
  quirks. The conformance suite checks the result against the installed `monaco-editor` package.
- **Rust owns state and the DOM.** The view is Rust via `web-sys`
  (`crates/rustaco-wasm/src/view.rs`) with Monaco's editor CSS copied verbatim;
  JavaScript is the thinnest shell that loads the WASM module and exposes the
  Monaco-shaped API. Caret and selection geometry come from the browser's own
  `Range` APIs, so columns are exact even with proportional fonts and emoji.
  Hit-testing uses `caretPositionFromPoint` / `caretRangeFromPoint`.

## Monaco parity

Legend: ✅ implemented and tested · 🟡 partial · ❌ not started

### Editing model (Rust core)

| Feature | Status | Notes |
| --- | --- | --- |
| Line storage, LF and CRLF | ✅ | EOL detected from input and preserved. |
| UTF-16 positions, validation, offsets | ✅ | Round-trip tested, including surrogate pairs. |
| `executeEdits` (batched, non-overlapping) | ✅ | Overlaps are rejected and leave the model unchanged. |
| Content change events | ✅ | Monaco's `IModelContentChange` shape, with `rangeOffset` and `rangeLength`. |
| Multi-cursor (selections list) | ✅ | Monaco's `CursorCollection`, with its merge rules, column selection and "add selection to next find match". |
| Undo / redo with coalescing | ✅ | Monaco's undo stops and stored changes. The selections come back too. |
| Read-only mode | ✅ | |
| Cursor movement: character, word, word part, line, page, document | ✅ | With the remembered column of up and down. Word wrap, folding and viewport moves need the view. |
| Piece tree storage | ✅ | A port of Monaco's piece tree, over UTF-16 code units. |
| Markers and decorations that track edits | ✅ | Monaco's interval trees, drawn in the view. |
| Search in a model (`findMatches` and the like) | ✅ | |
| Several models, model registry | ✅ | Several editors can share a model, each with its own cursors. |
| Bracket pair colours | ✅ | As decorations of the model, from Monaco's incremental tree. |
| Auto-indent, auto-close, surround, overtype, Tab, outdent | ✅ | With the rules of every bundled language. |
| Line, indentation, case, transpose and word deletion actions | ✅ | The commands of ten contribution folders, and comment toggling. |
| Tokenizers (Monarch) | ✅ | Every bundled definition gives Monaco's tokens, classic and encoded. |

### Editor surface

| Feature | Status | Notes |
| --- | --- | --- |
| `create`, `getValue`, `setValue`, `getModel`, `setModel` | ✅ | |
| `ITextModel` | ✅ | Every member, with Monaco's events in Monaco's order. |
| `getPosition`, `setPosition`, `getSelection(s)`, `setSelection(s)` | ✅ | |
| `executeEdits`, `trigger`, `undo`, `redo` | 🟡 | `trigger` covers typing, compositions, the clipboard, the cursor commands and the editor actions listed above. |
| `onDidChangeModelContent`, `onDidChangeCursorPosition`, `onDidChangeCursorSelection`, `onDidCompositionStart`, `onDidCompositionEnd` | ✅ | |
| `updateOptions` | 🟡 | Typing, cursor, word, clipboard, font and the main display options (line numbers, glyph margin, minimap toggle, word wrap, whitespace, cursor style/blinking, context menu). The `EditorOption`/`EditorOptions` registry and `onDidChangeConfiguration` exist; not every option is honoured. |
| `revealPosition`, `revealLine`, and their `InCenter`, `InCenterIfOutsideViewport` and `NearTop` forms | ✅ | Without smooth scrolling. |
| `monaco.Position`, `monaco.Range`, `monaco.Selection`, `monaco.Uri`, `monaco.Token` | ✅ | |
| `monaco.Emitter`, `monaco.CancellationTokenSource`, `monaco.KeyMod`, `monaco.KeyCode` | ✅ | |
| Keyboard: typing, Enter, Tab, Backspace, Delete, arrows, Home, End, Ctrl+Z, Ctrl+Y, Ctrl+A | ✅ | |
| Clipboard: copy, cut, paste | ✅ | Whole lines, column selections and several cursors work as in Monaco, including `copyWithSyntaxHighlighting` HTML. |
| Mouse: click, drag selection, double-click word, triple-click line, Alt-click multi-cursor, context menu | 🟡 | Drag selection outside the editor autoscrolls with Monaco's OUTSIDE_EDITOR target, and a selection can be dragged and dropped (copy with the trigger modifier, Escape cancels), compared with Monaco in `mouse-run.cjs`. Several context-menu actions belong to later milestones. |
| IME / composition | 🟡 | The text goes into the document while it is composed. The input field does not follow the caret yet, so an input method may show its window in the wrong place. |
| Rendering | 🟡 | Rust DOM view with Monaco's skeleton, class names and CSS verbatim; only the lines near the viewport are in the DOM. DOM-snapshot and event-trace cases match Monaco; all 11 screenshot cases are pixel-exact and enforced in the view gate. |
| `addCommand`, `addAction`, keybinding registry | 🟡 | Registered commands/actions/keybindings run; the full keybinding service is not ported. |
| Scroll beyond last line | ✅ | |
| Word wrap, gutter, line numbers, glyph margin | 🟡 | Wrap breakpoints are approximated; the minimap renders token-coloured characters/blocks, decorations, section headers and the viewport slider. |
| Whitespace and control-character rendering | 🟡 | Whitespace segments are marked; per-character whitespace and control-character rendering are not ported. |
| Find / replace widget | 🟡 | Widget, actions, keybindings, history, in-selection scope, regex replace with captures and preserve case, compared with Monaco in `find-run.cjs`. Codicon glyphs and overview-ruler marks are drawn; the extra-space view zone is ported. |
| Folding, bracket matching and colorization, indent guides | 🟡 | Folding is ported (indent and marker regions, provider ranges, manual ranges, gutter controls, all folding actions) and compared with Monaco in `folding-run.cjs`; indent guides are drawn. Codicon glyphs are drawn; minimap fold marks are not drawn yet. |
| Themes (`defineTheme`, `setTheme`) | 🟡 | The four built-in themes and defined themes colour the tokens and the editor. Registered colour defaults are resolved and all fourteen theming participants' CSS rules are ported, so `.monaco-colors` matches Monaco rule for rule. |
| Syntax highlighting | ✅ | Drawn from the encoded tokens, in the theme's `mtk` classes. `colorize`, `colorizeModelLine` and `colorizeElement` give Monaco's HTML. |
| Suggest / IntelliSense completion | 🟡 | Provider API, fuzzy filtering/scoring, word-based suggestions, quick suggestions, trigger and commit characters, details pane, status bar, snippet tabstops/choices/mirrors and tab completion, compared with Monaco in `suggest-run.cjs`. Codicon glyphs are drawn and documentation renders through Monaco's pinned markdown renderer/sanitiser. |
| Hover | 🟡 | Provider API, marker and decoration hovers, glyph margin and line-number hovers, sticky/delayed mouse hover, keyboard show/focus/scroll, verbosity and the copy button, compared with Monaco in `hover-run.cjs`. Markdown renders through Monaco's pinned renderer and sanitiser; codicon glyphs are drawn. |
| Code actions | 🟡 | Provider API with provided-kinds filtering and documentation, the lightbulb (content and gutter), the grouped menu with disabled actions and documentation entries, resolve/edit/command applying with workspace text edits across models, and the Quick Fix/Refactor/Source Action/Organize Imports/Fix All/Auto Fix commands, compared with Monaco in `codeaction-run.cjs`. Codicon glyphs are drawn. Bulk-edit preview and file/custom edits match standalone Monaco: no preview handler, and file/custom edits throw Monaco's error. |
| Rename, linked editing, word highlighting | 🟡 | Provider APIs (`registerRenameProvider`, `registerNewSymbolNameProvider`, `registerDocumentHighlightProvider`, `registerLinkedEditingRangeProvider`), the rename input widget with name candidates, occurrence highlighting with the textual fallback, linked-editing mirrors and workspace text edits across models, compared with Monaco in `rename-run.cjs`. Codicon glyphs are drawn; bulk-edit matches standalone Monaco (no preview handler). |
| Formatting | 🟡 | Provider APIs (`registerDocumentFormattingEditProvider`, `registerDocumentRangeFormattingEditProvider`, `registerOnTypeFormattingEditProvider`), Format Document/Selection with Monaco's keybindings and context-menu entries, the first-ordered-provider choice with selector scoring, synthetic document formatters from range providers, minimal edits from Monaco's LCS diff, end-of-line edits, format on type and format on paste (including its disarmed-until-something-changes start), compared with Monaco in `format-run.cjs`. The minimal-edits computation runs in Monaco's pinned editor worker, racing the 1000ms timeout back to the raw edits. |
| Go to definition, references, document symbols | 🟡 | Provider APIs (`registerDefinitionProvider`, `registerDeclarationProvider`, `registerTypeDefinitionProvider`, `registerImplementationProvider`, `registerReferenceProvider`, `registerDocumentSymbolProvider`, `SymbolKind`, `SymbolTag`), the navigation commands with Monaco's ids and keybindings (F12, CtrlCmd+F12, Shift+F12, Alt+F12 / CtrlCmd+Shift+F10 on Linux, CtrlCmd+Shift+O) and conditional context-menu entries with the Peek submenu, single-result jumps through the standalone `openCodeEditor` semantics (registered editor openers first, otherwise only the attached model), the `gotoLocation` preferences (peek, goto, gotoAndPeek, alternative commands), the peek widget with its reference tree and preview editor, F4/Shift+F4 reference navigation, the Ctrl/Cmd definition link with its source preview, and the quick outline with filtering and by-kind grouping, compared with Monaco in `goto-run.cjs`. The peek widget runs on the generic ZoneWidget, reserving view-zone height below its anchor; breadcrumbs are not ported; codicon glyphs are drawn. |
| Quick access | 🟡 | The standalone providers (help, F1 command palette with MRU and tf-idf similar commands, go to line/offset, go to symbol by category), prefix switching, background accept, cancel/restore, the indentation tab-size picks and find go-to-match over the quick-input widget, compared with Monaco in `quickaccess-run.cjs`. No workspace-symbol provider exists standalone; codicon glyphs are drawn. |
| Parameter hints, inlay hints, code lens | 🟡 | Provider APIs (`registerSignatureHelpProvider`, `registerInlayHintsProvider`, `registerCodeLensProvider`, `SignatureHelpTriggerKind`, `InlayHintKind`), the parameter-hints widget with trigger/retrigger characters and signature navigation, inline inlay hints with padding, tooltips, resolve, modifier-click commands/locations and double-click text edits, and code-lens groups above their lines with viewport resolve and click commands, compared with Monaco in `hints-run.cjs`. Codicon glyphs are drawn, and the current-line picker is a simplified menu. |
| Links | 🟡 | `registerLinkProvider` with the default `http://`/`https://`/`file://` detection, detected-link decorations and hover messages, the ctrl/cmd-click (or alt, or middle-click) gesture, `resolveLink`, and opening through link openers, externally, as a command or in an editor, compared with Monaco in `links-run.cjs`. The adaptive debounce is approximated by Monaco's default delay and failed opens warn through the standalone notification service (console). |
| Color picker | 🟡 | `registerColorProvider` with the default hex/`rgb`/`hsl` detection and presentations, color decorator decorations, the hover picker (saturation/hue/opacity drags, presentation cycling, original reset) and the standalone picker (insert/replace), compared with Monaco in `color-run.cjs`. Codicon glyphs are drawn and the adaptive debounce is approximated by Monaco's default delay. |
| Semantic tokens | 🟡 | `registerDocumentSemanticTokensProvider` and `registerDocumentRangeSemanticTokensProvider` with highest-score-group selection, delta decoding and theme styling in the core, merging over Monarch tokens in the view and `colorizeModelLine`, document edits with result-id/release handling, the viewport range contribution, and `semanticHighlighting.enabled`, compared with Monaco in `semantic-run.cjs`. The adaptive debounce is approximated by Monaco's minimum delays. |
| Inline completions | 🟡 | `registerInlineCompletionsProvider` with ghost text (inline and multiline), Tab accept, partial accept word/line, next/previous/hide/trigger actions, the `inlineSuggest` options, the always-show toolbar with warnings, snippet/additional-edit/command acceptance, provider lifecycle reporting, and suggest-widget augmentation with `offWhenInlineCompletions` quick suggestions, compared with Monaco in `inline-run.cjs`. Inline edits (word/line/collapsed rendering, gutter indicator/menu, Tab jump-to, hint-only and jump-to items, cross-file items not shown standalone, `completeBracketPairs`), secondary-cursor and syntax-tokenised ghost text, and the hover toolbar are ported; codicon glyphs are drawn. |
| Comment, bracket matching, smart select, marker navigation and other small contribs | 🟡 | Toggle/add/remove line comment and block comment, go to/select to/remove brackets with match decorations, expand/shrink selection with `registerSelectionRangeProvider`, marker navigation (F8) with a marker widget, in-place number replace, font zoom, tab-focus toggle, placeholder text, read-only/message overlay, long-lines helper and unicode highlighting, compared with Monaco in `misc-run.cjs`. The marker widget is the peek-zone widget with related-information links, the unicode banner reserves layout height, and codicon glyphs are drawn. |
| Sticky scroll, view zones, middle scroll, section headers and other remaining contribs | 🟡 | Sticky lines render their text with outline/folding/indentation scope models, click-to-reveal and focused-line keyboard commands; generic view zones (`changeViewZones`) reserve height with content/margin DOM, callbacks and mouse targets; `scrollOnMiddleClick`, the unusual-line-terminators prompt, section-header decorations, symbol-icon colours and the floating-menu contribution match standalone Monaco, compared in `contrib2-run.cjs`. Minimap section headers render; the sticky context menu is not ported yet; the inline-progress paste/drop trigger is ported with the drop/paste controllers. |
| Language services | 🟡 | Monaco's pinned language workers back the registered providers for CSS/LESS/SCSS, HTML/Handlebars/Razor, JSON and TypeScript/JavaScript (completion, hover, symbols, definition, references, rename, formatting, colours, folding, selection ranges, links, signature help, code actions, inlay hints and diagnostics as each mode registers them), registering on first language encounter with Monaco's selector ordering, compared with Monaco in `workers-run.cjs`. The worker getters reject until the language is encountered, as Monaco's do. |
| `monaco.editor.createModel`, `getModel(s)`, `setModelLanguage`, `setModelMarkers`, `getModelMarkers`, `removeAllMarkers`, and their events | ✅ | |
| `monaco.languages` | 🟡 | The bundled languages are built in; `register`, `getLanguages`, `getEncodedLanguageId`, `score`, `onLanguage`, `onLanguageEncountered`, `setLanguageConfiguration`, `setColorMap`, `registerTokensProviderFactory`, `setTokensProvider`, `setMonarchTokensProvider` and `IndentAction` are ported (custom languages, configurations and classic/encoded/Monarch tokenizers, full selector scoring for every provider registry), compared with Monaco in `languages-run.cjs`; `registerFoldingRangeProvider`, `FoldingRangeKind`, `registerCompletionItemProvider`, the completion enums, `registerHoverProvider`, `HoverVerbosityAction`, `registerCodeActionProvider`, `CodeActionTriggerType`, `registerRenameProvider`, `registerNewSymbolNameProvider`, `registerDocumentHighlightProvider`, `registerLinkedEditingRangeProvider`, `registerDocumentFormattingEditProvider`, `registerDocumentRangeFormattingEditProvider`, `registerOnTypeFormattingEditProvider`, `registerDefinitionProvider`, `registerDeclarationProvider`, `registerTypeDefinitionProvider`, `registerImplementationProvider`, `registerReferenceProvider`, `registerDocumentSymbolProvider`, `SymbolKind`, `SymbolTag`, `registerSignatureHelpProvider`, `SignatureHelpTriggerKind`, `registerInlayHintsProvider`, `InlayHintKind`, `registerCodeLensProvider`, `registerLinkProvider`, `registerColorProvider`, `registerDocumentSemanticTokensProvider`, `registerDocumentRangeSemanticTokensProvider`, `registerInlineCompletionsProvider`, `registerSelectionRangeProvider` and their enums are ported; the language-worker namespaces (`languages.css`/`html`/`json`/`typescript`) answer their defaults and worker getters; workspace file/custom edits throw as standalone Monaco's do, and comment threads are not ported. |
| Diff editor | 🟡 | `createDiffEditor`, `getDiffEditors`, `onDidCreateDiffEditor` over two editors with Monaco's pinned diff computation vendored unchanged: side-by-side/inline, decorations, alignment and deleted-code zones, hide-unchanged regions, gutter revert, overview ruler, sash, moved blocks, accessible diff viewer, navigation and view state, compared with Monaco in `diff-run.cjs`. `createMultiFileDiffEditor` matches Monaco's standalone wrapper exactly (only `dispose`; the wrapper cannot set models). Diff computation runs in Monaco's pinned editor worker. Hide-unchanged breadcrumbs come from the document-symbol outline, and the internal structural-diff command is registered. Moved-block compare mode is not ported yet. |
| Accessibility (screen reader announcements, ARIA tree, high-contrast) | 🟡 | Monaco's editor/textarea ARIA attributes are present; screen-reader content and announcements are not ported. |
| Touch input, mobile | ❌ | |

### Not a drop-in replacement yet, because of these API differences

- `ready()` must resolve before `create`. Monaco's `create` is synchronous.
- There is no `monaco.*` global, no AMD loader, and no `vs/` asset path. Import
  `web/rustaco.js` as an ES module.
- Options use Monaco's names where they exist, but most options are not implemented.
- `RustacoEditor` in `web/pkg` is the raw wasm class. Its method names follow
  Monaco, but it is not the public API. The public API is `web/rustaco.js`.

## Roadmap

[docs/PORT_PLAN.md](docs/PORT_PLAN.md) lists the milestones and what each one has to match. The text model, the
models, themes, the view and the contributions are landed with the gaps recorded there; milestone 8's pinned components are wired in and milestone 9's full API is closed at 445 of 465 declarations with the gaps recorded there; milestone 10 slice 1 (base/platform audit: no VS Code-only files in the package; OUTSIDE_EDITOR drag target and selection drag-and-drop ported) is landed, and next is milestone 11 (a Rust TypeScript language service), with any pure platform layer beyond the package awaiting a decision.
