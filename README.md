# Rustaco

A code editor core written in Rust and compiled to WebAssembly, with a JavaScript
API shaped after [Monaco](https://microsoft.github.io/monaco-editor/).

**Status: in progress, not yet a drop-in replacement for Monaco.** The goal is a one-to-one port of Monaco 0.58.0. The
text models with their API, cursors, typing and the line editing actions are ported and compared with Monaco itself. Most
of the view, find and replace, folding and the language services are not started. The tables below give the state of each part, and
[docs/PORT_PLAN.md](docs/PORT_PLAN.md) has the plan.

## Layout

| Path | Purpose |
| --- | --- |
| `crates/rustaco-core` | Pure Rust text model, tokenizer, cursors, typing and editor actions. |
| `crates/rustaco-wasm` | `wasm-bindgen` layer exposing `RustacoEditor` to JavaScript. |
| `web/rustaco.js` | Browser layer: DOM rendering, keyboard/mouse/clipboard, event dispatch, and the `monaco` namespace. |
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
- **Rust owns state, JavaScript owns the DOM.** Caret and selection geometry come
  from the browser's own `Range` APIs, so columns are exact even with proportional
  fonts and emoji. Hit-testing uses `caretPositionFromPoint` / `caretRangeFromPoint`.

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
| Markers and decorations that track edits | ✅ | Monaco's interval trees. They are not drawn yet. |
| Search in a model (`findMatches` and the like) | ✅ | |
| Several models, model registry | ✅ | Several editors can share a model, each with its own cursors. |
| Bracket pair colours | ✅ | As decorations of the model, from Monaco's incremental tree. They are not drawn yet. |
| Auto-indent, auto-close, surround, overtype, Tab, outdent | ✅ | With the rules of every bundled language. |
| Line, indentation, case, transpose and word deletion actions | ✅ | The commands of ten contribution folders. Comment toggling is not ported. |
| Tokenizers (Monarch) | ✅ | Every bundled definition gives Monaco's tokens, classic and encoded. |

### Editor surface (JavaScript)

| Feature | Status | Notes |
| --- | --- | --- |
| `create`, `getValue`, `setValue`, `getModel`, `setModel` | ✅ | |
| `ITextModel` | ✅ | Every member, with Monaco's events in Monaco's order. |
| `getPosition`, `setPosition`, `getSelection(s)`, `setSelection(s)` | ✅ | |
| `executeEdits`, `trigger`, `undo`, `redo` | 🟡 | `trigger` covers typing, compositions, the clipboard, the cursor commands and the editor actions listed above. |
| `onDidChangeModelContent`, `onDidChangeCursorPosition`, `onDidChangeCursorSelection`, `onDidCompositionStart`, `onDidCompositionEnd` | ✅ | |
| `updateOptions` | 🟡 | The options for typing, the cursor, words and the clipboard, `readOnly`, and the font. Most display options are not implemented. |
| `revealPosition`, `revealLine`, and their `InCenter`, `InCenterIfOutsideViewport` and `NearTop` forms | ✅ | Without smooth scrolling. |
| `monaco.Position`, `monaco.Range`, `monaco.Selection`, `monaco.Uri`, `monaco.Token` | ✅ | |
| `monaco.Emitter`, `monaco.CancellationTokenSource`, `monaco.KeyMod`, `monaco.KeyCode` | ✅ | |
| Keyboard: typing, Enter, Tab, Backspace, Delete, arrows, Home, End, Ctrl+Z, Ctrl+Y, Ctrl+A | ✅ | |
| Clipboard: copy, cut, paste | 🟡 | Whole lines, column selections and several cursors work as in Monaco. A copy has no HTML text. |
| Mouse: click, drag selection, double-click word | ✅ | Triple-click line selection is not implemented. |
| IME / composition | 🟡 | The text goes into the document while it is composed. The input field does not follow the caret yet, so an input method may show its window in the wrong place. |
| Rendering | 🟡 | Only the lines near the viewport are in the DOM, drawn as token spans. |
| `addCommand`, keybinding registry | ❌ | |
| Scroll beyond last line | ✅ | |
| Word wrap, minimap, gutter, line numbers, glyph margin | ❌ | |
| Whitespace and control-character rendering | ❌ | |
| Find / replace widget | ❌ | |
| Folding, bracket matching and colorization, indent guides | ❌ | |
| Themes (`defineTheme`, `setTheme`) | 🟡 | The four built-in themes and defined themes colour the tokens and the editor. The registered colour defaults and the theming participants' CSS rules are not ported yet, so `.monaco-colors` holds only the colours a theme defines and the token classes. |
| Syntax highlighting | ✅ | Drawn from the encoded tokens, in the theme's `mtk` classes. `colorize`, `colorizeModelLine` and `colorizeElement` give Monaco's HTML. |
| Language services: hover, completion, signature help, diagnostics, formatting, definitions, references, rename, code actions | ❌ | The largest gap. Monaco's features come from language workers, which Rustaco has not started. |
| `monaco.editor.createModel`, `getModel(s)`, `setModelLanguage`, `setModelMarkers`, `getModelMarkers`, `removeAllMarkers`, and their events | ✅ | |
| `monaco.languages` | ❌ | The bundled languages are built in. |
| Diff editor | ❌ | |
| Accessibility (screen reader announcements, ARIA tree, high-contrast) | 🟡 | A `textarea` with `role=textbox` is focusable. Nothing beyond that. |
| Touch input, mobile | ❌ | |

### Not a drop-in replacement yet, because of these API differences

- `ready()` must resolve before `create`. Monaco's `create` is synchronous.
- There is no `monaco.*` global, no AMD loader, and no `vs/` asset path. Import
  `web/rustaco.js` as an ES module.
- Options use Monaco's names where they exist, but most options are not implemented.
- `RustacoEditor` in `web/pkg` is the raw wasm class. Its method names follow
  Monaco, but it is not the public API. The public API is `web/rustaco.js`.

## Roadmap

[docs/PORT_PLAN.md](docs/PORT_PLAN.md) lists the milestones and what each one has to match. After the text model and the
models come themes, the view and its input, the contributions (find, folding, suggestions and the rest),
and the language workers.
