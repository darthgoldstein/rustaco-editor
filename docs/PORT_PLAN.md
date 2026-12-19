# Port plan: Monaco to Rust/WebAssembly

Status: planning. This document separates what can be done now from what cannot.

## Scope, stated plainly

A 100% one-to-one port of Monaco is not feasible as a single step. The numbers below come from
the `monaco-editor` 0.58.0 npm package, which ships compiled JavaScript, not the TypeScript source.
Line counts are therefore compiled-output lines, and they overstate the source in some places and
understate it in others.

| Area (`esm/vs/...`) | Files | Lines (compiled JS) | Port difficulty |
|---|---|---|---|
| `base` (utilities, DOM helpers, event emitters, etc.) | 193 | 51,215 | Low to medium; much of it is replaced by Rust std or a UI layer |
| `editor/common` (text model, tokens, cursors, edits, decorations) | 216 | 48,231 | High; core of the port |
| `editor/browser` (view, rendering, input, DOM) | 145 | 35,675 | Replaced by the renderer and input layer, not ported line by line |
| `editor/contrib` (find, folding, suggest, hover, and so on) | 260 | 59,823 | Large; one feature at a time |
| `platform` and `languages` (config, language registries, Monarch) | varies | varies | Medium |
| Language workers (TypeScript, JSON, CSS, HTML) | separate packages | not in the editor core | Separate projects, not part of the core port |
| Total `esm/vs` | 1,254 | 472,224 | Multi-year |

## What "one-to-one" would require

1. Behavioural parity with Monaco's public API (`monaco.editor.*`, models, events, options, commands).
2. Equal results for every editing operation, including edge cases: surrogate pairs, bidi text, tabs, EOL
   variants, undo grouping, multi-cursor merging, and so on.
3. Feature parity for each `contrib` module: find and replace, folding, suggestions, hovers, code actions.
4. Parity for the language-service protocol, which Monaco speaks to its workers.
5. Accessibility, IME, and platform input on every supported browser.

Items 2 to 5 are where most of the effort sits, and they are what users notice when they differ.

## Milestones (each one testable against Monaco)

1. **Text model.** Piece table or rope, UTF-16 coordinates, line starts, offsets, validation, EOL handling.
   Reference: `editor/common/model/pieceTreeTextBuffer`. Test: a conformance suite that runs the same operation
   sequences through Monaco and Rustaco and compares the resulting text, ranges and change events.
2. **Edits and undo.** `executeEdits`, undo stack grouping, cursor state restoration.
   Reference: `model/editStack.js`, `cursor`. Test: the same conformance suite, with undo and redo.
3. **Cursors and selections.** Multi-cursor, column selection, word and line movement.
4. **Tokenization.** Monarch-compatible tokenizers and the token-to-colour pipeline.
5. **Rendering.** The renderer choice (DOM or GPUI) is still open. It's decided by the benchmark, not by this plan.
6. **Input and accessibility.** Keyboard, mouse, IME, clipboard, and the accessibility tree.
7. **Contrib features**, one at a time, in order of usage.
8. **Language services**, as a separate protocol and worker design.

## Monaco's runtime dependencies

`monaco-editor` 0.58.0 declares three runtime dependencies. A fourth library is bundled into the ESM
output without being declared. Where each one is used, and how hard it is to replace:

| Dependency | Used by (`esm/vs`) | Replacement |
|---|---|---|
| `vscode-languageserver-textdocument` (bundled, undeclared) | JSON, HTML and CSS language workers; `editor.api.js` | Trivial. About 150 lines of offset/position conversion, which the Rust text model already does. |
| `marked` 14.0.0 | `base/browser/markdownRenderer.js`, `base/common/htmlContent.js` | Moderate. Use `pulldown-cmark` in Rust. The effort is in matching Monaco's renderer hooks and link handling. |
| `dompurify` 3.4.17 | `base/browser/domSanitize.js`, `base/browser/markdownRenderer.js` | Keep it, or use the `ammonia` crate. Do not hand-roll a sanitiser: it is a security boundary. |
| `@vscode/diff` 0.0.2-145 | `editor/common/diff/externalLinesDiffComputer.js`, `linesDiffWithFallback.js` | Hard to match exactly. The package already ships as a WASM binary, so reuse it unchanged. A from-scratch port has to reproduce VS Code's heuristics or diff output will differ. |

None of these block the text model or the editing core. They affect markdown rendering, HTML sanitising
and the diff editor only. Licences for `@vscode/diff` and `vscode-languageserver-textdocument` are not yet
checked.

## Conformance harness

`tests/conformance/` runs one set of operation scripts through Monaco and Rustaco and compares the
results field by field:

- `cases.cjs`: 30 cases covering text model reads, single and multiple edits, Unicode and surrogate pairs,
  EOL handling, out-of-range input, overlapping edits, and undo/redo.
- `monaco.html`: Monaco 0.58.0 (AMD build) in headless Chromium. Edits go through `pushEditOperations`,
  which is what the editor's `executeEdits` uses, and each edit step closes an undo element.
- `rustaco-side.cjs`: the WASM build in Node.
- `run.cjs`: runs both sides and reports the first mismatching field of every differing step.

Each step is compared on: emitted content changes, document value, EOL, line count, every line's content
and max column, offsets for every position, positions for every offset, and invalid-position clamping.

Run it with `npm run test:conformance` (after `scripts/build-wasm.sh`).

**Current result: 28 of 30 cases match. Two cases are marked as known divergences.**

Divergences found and resolved while building the harness:

1. `validate_position` clamped an out-of-range line to the nearest valid line. Monaco instead maps a line
   before the document to (1,1) and a line after it to the document end. An edit past the end of a
   document landed at the start in Rustaco. Fixed in `crates/rustaco-core/src/model.rs`, with tests in
   `crates/rustaco-core/tests/validation.rs`.

Known divergence (recorded, not yet matched):

2. `getPositionAt` for an offset that falls on the `\n` of a CRLF pair. Monaco returns a column one past the
   end of the line's content (for `a\r\nb`, offset 2 gives (1,3)). Rustaco returns (1,2). The two cases
   that cover this are `CRLF detected from first break` and `insert text with LF into CRLF document`.
   Matching Monaco here means reproducing a quirk, so it is left for a deliberate decision.

## Milestone status

- Milestone 1 (text model): partly covered. Conformance covers reads, offsets and clamping, and edits.
  Still missing: the piece table and large-document cost (the O(lines) offset computation noted in the
  benchmark), and Monaco's CRLF offset behaviour.
- Milestone 2 (edits and undo): covered for the cases in the harness. Missing: cursor restoration after undo,
  and Monaco's undo grouping for typing (Rustaco coalesces word characters; the harness does not test this yet).

## Next step

Extend the harness to cursors and selections (milestone 3): `executeEdits` with `selectionsAfter`, typing and
deletion with multiple cursors, and selection state after undo. Then fix the O(lines) offset computation in
`model.rs` and rerun the bottom-of-document benchmark.
