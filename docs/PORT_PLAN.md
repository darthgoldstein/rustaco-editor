# Port plan: a one-to-one port of Monaco to Rust/WebAssembly

## What one-to-one means here

A port is one-to-one when, for every behaviour in its scope, the output is identical to Monaco's:
the same text, the same positions and ranges, the same content-change events in the same order, the same
DOM, and the same accessibility tree. There is no tolerance band and no "close enough". Each behaviour is
either proven identical by the conformance harness (`tests/conformance/`) or it is an open item with a
failing test. A behaviour is never recorded as a difference that is accepted.

Two rules follow from that:

1. **No approximations.** Where Monaco implements an algorithm, the port implements that algorithm,
   line for line, with the same data structure where the data structure affects observable behaviour.
   A reimplementation that merely passes the tests written so far is not a port.
2. **Where Monaco uses a library, the port uses the same code.** Replacing a library with a different
   implementation changes output in edge cases, so that counts as a divergence.

## Current state of the Rust code

The Rust model (`crates/rustaco-core`) is **not yet a port**. It is a reimplementation that stores lines in
a `Vec<String>`. It agrees with Monaco on the cases the harness covers, but it differs in the ways
listed under "Open items". Those open items are the work of milestones 1 and 2. The model will be
replaced, not patched.

## Scope and size

The scope is Monaco's public API (`monaco-editor` 0.58.0, `editor.api`) and the DOM it produces. The
compiled source the port is measured against is 1,254 ESM files and 472,224 lines under `esm/vs`:

| Area (`esm/vs/...`) | Files | Lines (compiled JS) |
|---|---|---|
| `base` (utilities, DOM helpers, event emitters, etc.) | 193 | 51,215 |
| `editor/common` (text model, tokens, cursors, edits, decorations) | 216 | 48,231 |
| `editor/browser` (view, rendering, input, DOM) | 145 | 35,675 |
| `editor/contrib` (find, folding, suggest, hover, and so on) | 260 | 59,823 |
| `platform` and `languages` (config, language registries, Monarch) | varies | varies |
| Language workers (TypeScript, JSON, CSS, HTML) | separate packages | not in the editor core |
| Total `esm/vs` | 1,254 | 472,224 |

Completing all of this one-to-one is a multi-stage project. The plan is organised so that every stage is
proven by tests as it lands, and anything not yet proven is listed below rather than omitted.

## Decision required: rendering target

A DOM-identical port needs a DOM renderer. Monaco's DOM, its classes, its ARIA attributes and its
selection and caret geometry are observable behaviour, and themes and CSS depend on them. A GPUI renderer
draws to a canvas, so it cannot produce Monaco's DOM or accessibility tree. Therefore GPUI is **excluded**
from the one-to-one target. If a GPUI build is wanted, it is a different product, and it would need its
own conformance definition. The benchmark measured the DOM renderer's performance, not GPUI's. **Please
confirm this choice.**

## Runtime dependencies: same code, not replacements

| Dependency | Where Monaco uses it | Requirement |
|---|---|---|
| `marked` 14.0.0 (Markdown) | `base/browser/markdownRenderer.js`, `base/common/htmlContent.js` | Ship the same `marked` code. Do not use `pulldown-cmark`: its output differs from `marked` on edge cases. |
| `dompurify` 3.4.17 (HTML sanitiser) | `base/browser/domSanitize.js`, `base/browser/markdownRenderer.js` | Ship the same DOMPurify code. Do not use `ammonia`: sanitised output differs. |
| `@vscode/diff` 0.0.2-145 (diff, WASM) | `editor/common/diff/externalLinesDiffComputer.js`, `linesDiffWithFallback.js` | Ship the same WASM binary and JS wrapper. Do not port it: the heuristics must match exactly. |
| `vscode-languageserver-textdocument` (bundled, undeclared) | JSON, HTML and CSS language workers, `editor.api.js` | Ship the same code. Its offset conversion is part of the protocol, and the Rust text model must not replace it. |

Licences for these four are not yet checked. Checking them is an open item before any of them is shipped.

## Milestones and acceptance

Each milestone is accepted only when every conformance case for it passes, and the cases are extended to
cover the milestone's full scope.

1. **Text buffer.** Port `editor/common/model/pieceTreeTextBuffer/pieceTreeBase.js`,
   `pieceTreeTextBufferBuilder.js`, `rbTreeBase.js` and `StringBuffer` line for line, with the same
   piece-tree structure, so that chunk boundaries and CR/LF handling are identical. Storage is UTF-16
   code units, so lone surrogates are kept. Acceptance: all text-model cases pass, plus cases covering
   chunk boundaries and CR/LF splits across pieces.
2. **Edits and undo.** Port `model/textModel.js` `applyEdits` (including the 1,000-operation reduction in
   `_reduceOperations`), and `model/editStack.js` in full, including `compressConsecutiveTextChanges` and
   `_applyUndoRedoEdits`. Acceptance: undo and redo produce the same change events in the same order, and
   the same text and selections.
3. **Cursors and selections.** Port `cursor/` (multi-cursor, column selection, word and line movement,
   `executeEdits` with `selectionsAfter`). Acceptance: cursor cases pass.
4. **Tokenisation.** Port Monarch and the token pipeline. Acceptance: token output matches for every
   built-in language in the distribution.
5. **Rendering.** Port the DOM view (`editor/browser/view`) so that the generated DOM matches Monaco's for
   the same model and options. Acceptance: DOM snapshot cases pass.
6. **Input and accessibility.** Port keyboard, mouse, IME, clipboard and the accessibility tree.
   Acceptance: input cases pass in each browser that Monaco supports.
7. **Contrib features**, one at a time, in order of usage. Each one is accepted on its own cases.
8. **Language services**, with the same worker protocol as Monaco.

## Open items (each one is a failing test today)

Current result: **312 of 331 conformance cases match.** `npm test` fails until these are closed.

- **Undo and redo event structure (milestone 2).** Five random cases fail. Monaco keeps a delete and the
  insert that follows it as separate changes, and it orders them differently. Rustaco merges them. This
  needs the full `editStack.js` port.
- **Lone surrogates (milestone 1).** The fixed case `lone high surrogate is kept as a code unit` fails.
  A JavaScript string can hold a lone surrogate, and the Rust `String` in the model replaces it with
  U+FFFD. This needs UTF-16 storage.
- **CR at the end of inserted text (milestone 1).** About 13 of the random cases fail, and I have checked
  a sample of them, not all. In a CRLF document, inserting text that ends with `\r` gives a different result
  from Monaco: Monaco drops the CR or merges it with the following `\r\n`. This is piece-tree behaviour
  and needs the `pieceTreeBase.js` port.
- **Performance of offsets.** The Rust model computes offsets in O(lines). The piece tree removes this.
  The benchmark result that shows it (the bottom-of-document typing gap) is not a parity result.

## Harness coverage that must still be added

The harness must cover, before any milestone is accepted:

- Documents longer than Monaco's internal chunk size, and edits that straddle piece boundaries.
- Operations lists of 1,000 or more edits (the `_reduceOperations` path).
- Every EOL combination, including mixed and lone-CR text.
- Lone surrogates in every position.
- Cursor and selection state, and the selection state after undo.
- DOM output for each renderer milestone.

The random generator in `tests/conformance/cases.cjs` covers a small alphabet. It must be widened to match
this list.

## Immediate next step

Milestone 1: port `pieceTreeBase.js` and `pieceTreeTextBufferBuilder.js` line for line, replacing the
`Vec<String>` model. Then close the CR-at-end and lone-surrogate open items, which both depend on that port.
