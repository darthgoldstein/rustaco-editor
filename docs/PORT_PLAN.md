# Port plan: Monaco to Rust/WebAssembly, one-to-one

Status: planning. This document defines what "one-to-one" means, which parts are ported and which are
reused unchanged, and what gates each milestone. It contains no approximations. Anything that would be an
approximation is either a gate that must close or a named decision for the owner.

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
| Text buffer (piece tree) | `editor/common/model/pieceTreeTextBuffer` | **Ported** | Core of the project. Replaces the current `Vec<String>`. |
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

Two decisions here need the owner's confirmation before milestone 6, because they change what the project
is:

- **Pinned third-party code.** This plan pins rather than ports the language workers and the three
  dependencies. The alternative is to port them to Rust, which is much more work and would introduce
  divergences.
- **DOM renderer.** This plan uses the DOM, not GPUI or a canvas renderer. A canvas or GPU renderer changes
  selection, IME, find-in-page, the ARIA tree and copy/paste, so it cannot be one-to-one with Monaco. The
  earlier open question (DOM or GPUI, decided by benchmark) is closed by this decision. The benchmark still
  measures performance, but it cannot change parity.

## 4. Renderer parity

The DOM renderer must produce the same observable output as Monaco:

- Same ARIA and DOM structure for the text area, lines, selections, cursors and gutters, checked by
  comparing DOM snapshots for each conformance case.
- Same geometry for every glyph run, cursor, selection and decoration, checked against Monaco in the same
  Chromium build with pixel-exact screenshots of a fixed corpus.
- Same event sequence for keyboard, mouse, composition (IME), clipboard and drag-and-drop input.

Virtualisation (already implemented in `web/rustaco.js`) changes the DOM, so it is only acceptable if the
observable output stays the same. That gate is part of milestone 6.

## 5. Divergence register

Current entries: **3 open, 1 closed**. Each open entry is a failing conformance case.

| ID | Area | Divergence | Status |
|---|---|---|---|
| D-1 | Text buffer | `getPositionAt` for an offset on the `\n` of a CRLF pair. Monaco returns a column one past the end of the line's content (`a\r\nb`, offset 2 gives (1,3)). | **Closed.** Rustaco now returns the same raw column, ported from `PieceTreeBase.getPositionAt`. Covered by the CRLF cases and the exhaustive probe. |
| D-2 | Undo and redo | Monaco keeps a delete and the insert after it as separate content changes, in its own order. Rustaco merges them. Five random cases fail. | Open. Closed by milestone 2 (`editStack.js` port). |
| D-3 | Text storage | A JavaScript string may hold a lone surrogate. The Rust `String` in the model replaces it with U+FFFD. Fixed case `lone high surrogate is kept as a code unit` fails. | Open. Closed by milestone 1 (UTF-16 storage). |
| D-4 | Text buffer | Inserting text that ends in a CR, into a CRLF document. Monaco drops the CR or merges it with the following `\r\n`. Of the 18 random failures, 5 are undo cases (D-2), so at most 13 are CR cases. A sample of those was checked, not all. | Open. Closed by milestone 1 (`pieceTreeBase.js` port). |

The register also holds every API declaration and feature that is not yet implemented. Those are recorded
as **missing**, not as divergences, and each one blocks the milestone that owns it. The register must be
empty at the end of milestone 7 for the one-to-one claim to hold.

## 6. Conformance suite

`tests/conformance/` runs operations through Monaco and Rustaco and compares the results field by field:
values, EOL, lines, offsets, positions, every `getValueInRange` pair over valid positions, and the content
changes of every step. The probe is exhaustive for each document: every offset, and every position including
invalid ones.

Current result: **312 of 331 cases match.** The 331 are 31 hand-written cases and 300 seeded random cases
(seed 20240601). The 19 failures map to the register: D-2 (5 random cases), D-3 (1 fixed case), D-4 (at most 13
random cases, not all checked individually). `npm test` fails until these close.

Additional gates to build, in order:

1. **Fuzzing.** Random edit sequences over generated documents, with a fixed seed, compared step by step.
   Gates milestones 1 and 2. Started: `randomCases` covers text edits, invalid positions, setValue and
   undo/redo over a small alphabet. Still to add: multi-cursor steps, documents longer than Monaco's buffer
   chunk, operation lists of 1,000 or more edits (the `_reduceOperations` path), lone surrogates, and
   cursor state after undo.
2. **API coverage.** One test for each declaration in `editor.api.d.ts`. The count of declarations with no
   test is reported, and must reach zero by milestone 7.
3. **DOM snapshots and pixel screenshots** for rendering (section 4). Gates milestone 6.
4. **Event trace comparison** for input and contrib features. Gates milestones 6 to 8.

## 7. Milestones

Each milestone closes when its gates pass with zero divergences. A milestone does not close with known
divergences.

0. **Measure.** Size of ported vs pinned code. Full list of declarations in `editor.api.d.ts` with coverage
   status. Done for the API count (430) and the compiled line count (472,224). Still to do: the
   ported/pinned split.
1. **Text buffer.** Piece tree ported. Gates: text-model cases and fuzzing identical; D-3 and D-4 closed.
   D-1 is already closed.
2. **Edits and undo.** `executeEdits`, `pushEditOperations`, undo/redo with cursor restoration, and undo
   coalescing. Gates: edit and undo cases and fuzzing identical, including coalescing of word characters.
   Includes `editStack.js` in full (`compressConsecutiveTextChanges`, `_applyUndoRedoEdits`) to close D-2,
   and the `_reduceOperations` path for 1,000 or more operations.
3. **Cursors and selections.** Multi-cursor, column selection, word and line movement, every `CursorMove`
   command. Gates: cursor cases identical, including selection state after each operation.
4. **Models and API.** Models, decorations, markers, model events, and the declarations of `editor.api.d.ts`
   that belong to models. Gates: API coverage for these declarations, zero divergences.
5. **Tokenisation and themes.** Monarch ported. Gates: token output identical for every bundled language
   definition on a fixed corpus.
6. **View and input.** DOM renderer, scrolling, wrapping, folding, line numbers, gutters, decorations,
   keyboard, mouse, IME, clipboard, drag-and-drop, ARIA tree. Gates: section 4 gates, zero divergences.
7. **Contrib features**, one at a time, in the order of their usage: find and replace, folding, suggest,
   hover, code actions, rename, formatting, and the rest of `esm/vs/editor/contrib`. Gates: per-feature
   cases and event traces identical.
8. **Pinned components wired in.** Language workers, markdown, sanitising, diff engine, codicons. Gates:
   each runs unchanged and produces the same output in the Rustaco page as in Monaco.
9. **Full API.** Every declaration in `editor.api.d.ts` covered; divergence register empty.

## 8. Timeline

Milestone 7 alone covers 260 compiled contrib files and about 60,000 compiled lines, and milestone 6 covers
145 browser files and about 36,000 lines. Each feature needs its own conformance cases. Two weeks cannot
close this plan. Two weeks can close milestones 0 and 1 and make a measurable start on milestone 2. That
is a judgement about scope, not a measured estimate. Each milestone gate records the actual progress.

## 9. What is done

- A text model with Monaco-shaped coordinates, batched edits, undo and redo, and multi-cursor editing,
  built on `Vec<String>`. This is not the final buffer. It will be replaced in milestone 1.
- Matched to Monaco's source, with conformance evidence: `getOffsetAt` relaxed validation;
  `validatePosition` and `validateRange` with surrogate-pair handling; caller ranges validated by endpoint
  role before ordering; `applyEdits` sort order, overlap rule, empty-operation skip and change order; EOL
  by majority of line breaks, re-detected by `setValue`; the single-CR builder quirk; `getPositionAt`
  inside a CRLF pair (D-1).
- A virtualised browser layer with a hidden textarea for input. Browser e2e checks pass.
- The conformance suite described in section 6: 312 of 331 cases matching, with the open items in
  section 5.
- Benchmarks in `bench/`, which measure performance and are not part of parity.

## 10. Next step

Milestone 1: port `pieceTreeBase.js`, `pieceTreeTextBufferBuilder.js`, `rbTreeBase.js` and `StringBuffer`
line for line, replacing `Vec<String>`. That closes D-3 and D-4. Then measure the ported/pinned split
(milestone 0), which needs no code changes.
