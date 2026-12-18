# Rustaco

A code editor core written in Rust and compiled to WebAssembly, with a JavaScript
API shaped after [Monaco](https://microsoft.github.io/monaco-editor/).

**Status: early foundation, not yet a drop-in replacement for Monaco.** The editing
model is implemented and tested. Most of what makes Monaco a full IDE (syntax
highlighting, language services, find/replace, folding, and so on) is not started.
The matrix below is the honest accounting.

## Layout

| Path | Purpose |
| --- | --- |
| `crates/rustaco-core` | Pure Rust text model, selections, edits, undo/redo. No dependencies. |
| `crates/rustaco-wasm` | `wasm-bindgen` layer exposing `RustacoEditor` to JavaScript. |
| `web/rustaco.js` | Browser layer: DOM rendering, keyboard/mouse/clipboard, event dispatch. |
| `web/index.html` | Demo page. |
| `scripts/build-wasm.sh` | Builds the wasm module and generates JS bindings. |
| `tests/js`, `tests/e2e` | Node tests for the bindings and a Chromium check for the demo. |

## Build and test

```sh
cargo test --workspace                 # Rust unit and integration tests
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
npm run build:wasm                     # -> web/pkg and target/pkg-node
npm run test:js                        # Node binding tests
npm run serve                          # demo at http://localhost:8080
```

The wasm-bindgen CLI version must match the `wasm-bindgen` crate version exactly.

## Design

- **Coordinates match Monaco.** Lines and columns are 1-based, and columns count
  UTF-16 code units. A position from Rust can go straight into a Monaco-shaped
  call with no conversion, and `getOffsetAt` matches Monaco's offsets.
- **Edits are batches.** `executeEdits` applies a set of non-overlapping edits
  bottom-up. Each applied edit records its own inverse at the moment it is applied,
  so undo never has to re-map positions.
- **Cursors are re-mapped, not recomputed.** After an edit, every selection is
  mapped through the change list with `map_position`. Multi-cursor typing, Enter
  across several carets, and selections that span an edit all fall out of that one rule.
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
| Multi-cursor (selections list) | 🟡 | Typing, delete, and moves work on every cursor. No merging of overlapping selections yet. |
| Undo / redo with coalescing | ✅ | Word characters coalesce. Whitespace and `executeEdits` break groups. Cursor is restored. |
| Read-only mode | ✅ | |
| Cursor movement: char, line, document | ✅ | Left, right, up, down, home, end, document start and end. |
| Word movement (Ctrl+Left/Right) | ❌ | |
| Column memory for up/down | ❌ | Up and down clamp to the new line's length. |
| Piece table or rope storage | ❌ | Lines are a `Vec<String>`. Fine to a few tens of thousands of lines; `offset_at` is O(lines). |
| Markers and decorations that track edits | ❌ | |
| Multiple models per editor | ❌ | |
| Indentation, auto-close, auto-indent, comment toggling | ❌ | Enter does not auto-indent yet. |
| Tab / outdent, sorting, transpose, case changes | ❌ | |

### Editor surface (JavaScript)

| Feature | Status | Notes |
| --- | --- | --- |
| `create`, `getValue`, `setValue`, `getModel` | ✅ | |
| `getPosition`, `setPosition`, `getSelection(s)`, `setSelection(s)` | ✅ | |
| `executeEdits`, `trigger` (subset), `undo`, `redo` | 🟡 | `trigger` covers type, delete, undo, redo, select-all, and basic cursor commands. |
| `onDidChangeModelContent`, `onDidChangeCursorPosition`, `onDidChangeCursorSelection` | ✅ | |
| `updateOptions` | 🟡 | `readOnly`, `fontSize`, `lineHeight`, `fontFamily`, `tabSize`. Most options are not implemented. |
| `revealPosition`, `revealLine`, `revealLineInCenter` | ✅ | |
| `monaco.Position`, `monaco.Range`, `monaco.Selection` | ✅ | Plain value classes. `Range` lacks many helper methods. |
| Keyboard: typing, Enter, Tab, Backspace, Delete, arrows, Home, End, Ctrl+Z, Ctrl+Y, Ctrl+A | ✅ | |
| Clipboard: copy, cut, paste | ✅ | Plain text only. |
| Mouse: click, drag selection, double-click word | ✅ | Triple-click line selection is not implemented. |
| IME / composition | 🟡 | Committed composition text is inserted. The in-progress composition is not drawn in place. |
| Rendering | 🟡 | Every line is rendered on each change. No virtualization, so very large files will be slow. |
| `addCommand`, keybinding registry, `KeyMod` / `KeyCode` | ❌ | |
| Scroll beyond last line, word wrap, minimap, gutter, line numbers, glyph margin | ❌ | |
| Whitespace and control-character rendering | ❌ | |
| Find / replace widget | ❌ | |
| Folding, bracket matching and colorization, indent guides | ❌ | |
| Themes (`defineTheme`, `setTheme`) | ❌ | Styling is via CSS on `.rustaco-editor`. |
| Syntax highlighting (Monarch-compatible tokenizers) | ❌ | |
| Language services: hover, completion, signature help, diagnostics, formatting, definitions, references, rename, code actions | ❌ | The largest gap. Monaco's features come from language workers, which Rustaco has not started. |
| `monaco.languages`, `monaco.editor.setModelMarkers`, `monaco.Uri`, models registry | ❌ | |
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

The remaining work splits into four parts. Each one is large on its own.

1. **Rendering and input.** Virtualized line rendering, gutter and line numbers,
   word wrap, scroll-beyond-last-line, full IME, column memory, word and line
   movement, tab and whitespace rendering. This is the foundation for everything else.
2. **Text model.** Replace `Vec<String>` with a piece table or rope. Add markers and
   decorations that track edits, and multiple models.
3. **Commands and keybindings.** `addCommand`, a keybinding registry with Monaco's
   `KeyMod` and `KeyCode` values, and an action registry.
4. **Language features.** Monarch-compatible tokenizers for highlighting, then a
   language-service protocol for completion, diagnostics, hover, and formatting.
   Monaco's TypeScript and JSON features are built on web workers and cannot be ported
   quickly, so these will be built as separate Rust services that speak the same protocol.

Full parity with Monaco means finishing all four, and it is a multi-year effort.
