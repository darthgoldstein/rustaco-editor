# Port plan: Monaco to Rust/WebAssembly, one-to-one

Status: milestones 0 to 5 are done; milestone 6 (view and input) is implemented with the recorded gaps in its entry (section 7) and section 10. This document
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
  DOM view is Rust via `web-sys` (`crates/rustaco-wasm/src/view.rs`); JavaScript is the thinnest shell that
  loads the WASM module and exposes the Monaco-shaped API. A rendering spike (50,000-line file) measured
  Rust DOM initial render 51.9ms against Monaco's 212.8ms, with canvas only about 0.5ms per scroll frame
  cheaper and every renderer at 60fps, so the DOM was chosen over canvas/GPU; the GPU renderer is dropped
  from milestone 6.
- **Monaco's editor CSS is copied verbatim** as pinned assets (`crates/rustaco-wasm/css/`, generated by
  `scripts/gen-monaco-css.cjs` from the pinned `monaco-editor` 0.58.0 package, MIT licence kept alongside).
- **Diff and multi-diff editors are deferred to milestone 8; folding stays in milestone 7.**
- Scroll, typing and initial-render benchmarks against Monaco are part of the milestone
  (`tests/bench/`, spike methodology).
- Pinned third-party code (language workers and the three dependencies) remains as tabled above.

## 4. Renderer parity

The DOM renderer must produce the same observable output as Monaco:

- Same ARIA and DOM structure for the text area, lines, selections, cursors and gutters, checked by
  comparing DOM snapshots for each conformance case.
- Same geometry for every glyph run, cursor, selection and decoration, checked against Monaco in the same
  Chromium build with pixel-exact screenshots of a fixed corpus.
- Same event sequence for keyboard, mouse, composition (IME), clipboard and drag-and-drop input.

Virtualisation changes the DOM, so it is only acceptable if the observable output stays the same. That
gate is part of milestone 6 and is implemented as `tests/conformance/view-run.cjs` (DOM snapshot, pixel
screenshot and event trace against the Monaco 0.58.0 oracle on one page). What is pinned there: the
`monaco-editor` package at 0.58.0, a 600x300 editor, font `monospace` 14px with line height 20px, device
scale factor 1 (`--force-device-scale-factor=1`), and the Playwright Chromium installed in the test
environment. What is not pinned: the Chromium build is not version-locked in the repository (Playwright
is an environment tool, not a devDependency), and the generic `monospace` family resolves to whatever
font the host provides. The snapshot compares the observable structure of the visible lines (root
theme/focus classes and role, line text and token span classes with adjacent equal-class spans merged
and NBSP/tab rendering normalised, margin line numbers, cursor and selection counts, textarea
aria-label, focus, value, selections and the editor event trace); screenshots are compared byte-wise
and the pixel-exact count is reported. As of milestone 6 the snapshot and event-trace cases match
(12 of 12) and no case is pixel-exact yet, so the pixel gate is reported, not yet enforced; closing it
is recorded as a milestone 6 gap below rather than hidden.

## 5. Divergence register

Current entries: **none open**. An open entry is a failing conformance case.

| ID | Area | Divergence | Status |
|---|---|---|---|
| D-1 | Text buffer | `getPositionAt` for an offset on the `\n` of a CRLF pair. Monaco returns a column one past the end of the line's content (`a\r\nb`, offset 2 gives (1,3)). | **Closed.** Rustaco now returns the same raw column, ported from `PieceTreeBase.getPositionAt`. Covered by the CRLF cases and the exhaustive probe. |
| D-2 | Undo and redo | Undo produced the same text and state as Monaco, but a different `changes` array: Monaco records `TextChange` entries and merges them. Four random cases failed. | **Closed.** `editStack.js` structure ported: `TextChange` records (`text_change.rs`), the compressor, and undo and redo as ordinary batches. Random and fixed cases match. |
| D-3 | Text storage | A JavaScript string may hold a lone surrogate. Previously the Rust `String` in the model replaced it with U+FFFD. | **Closed.** The model stores UTF-16 code units, and the WASM boundary reads and writes `JsString` by code unit (`fromCharCode` in chunks). Fixed case `lone high surrogate is kept as a code unit` matches. |
| D-4 | Text buffer | Inserting text that ends in a CR, into a CRLF document. Monaco drops the CR or merges it with the following `\r\n`. | **Closed.** Two causes, both ported: `TextModel._validateEditOperation` drops a trailing CR when the document is CRLF and the range ends at the end of its line (`validate_edit` in `model.rs`, applied by `applyEdits`, `pushEditOperations`, undo and redo); and the piece tree's CRLF repair across node boundaries (`piece_tree.rs`). All CR cases in the random suite match. |
| D-5 | Undo and redo | Monaco stores each undo entry as UTF-16 and reads it back with a `TextDecoder`, so a redo of a lone surrogate applies U+FFFD. | **Matched.** `history_text` in `model.rs` reproduces it (BOM-led texts keep their units, as `decodeUTF16LE` does). Stored changes stay exact. Found by the harness. |

The register also holds every API declaration and feature that is not yet implemented. Those are recorded
as **missing**, not as divergences, and each one blocks the milestone that owns it. The register must be
empty at the end of milestone 7 for the one-to-one claim to hold.

## 6. Conformance suite

`tests/conformance/` runs operations through Monaco and Rustaco and compares the results field by field:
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
| `snapshot-run.cjs` | snapshots and `getNearestChunk` | 614 of 614 steps |
| `tokens-run.cjs` | `monaco.editor.tokenize` | 2024 of 2024 tokenizations |
| `model-tokens-run.cjs` | the tokens of a model through edits | 29 of 29 steps |
| `theme-run.cjs` | `defineTheme`, `setTheme`, `colorize`, `colorizeModelLine`, `colorizeElement`, encoded line tokens, token CSS, drawn token spans | 57 of 57 cases |
| `model-run.cjs` | models shared by two editors: the API of the models, every event in order, bracket colours, background tokenization, scrolling | 88 of 88 cases, and 840 more random cases (seeds 540 to 1019 and 50000 to 50359, less those not compared) |
| `api-run.cjs` | the declarations of milestones 1 and 4: that they exist, enum values, numbers of arguments, members | 203 of 203 |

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

`model-run.cjs` runs each case in two pages, one with Monaco and one with Rustaco, and compares the whole logs. A random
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

Piece-tree consistency has a separate randomised Rust test, `crates/rustaco-core/tests/piece_tree_stress.rs`,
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
   - The parts of the view that these depend on, ahead of milestone 6 (`web/reveal.js`, `web/rustaco.js`): the vertical part of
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
   - Milestone 5 slice E, done (`colorize.rs`, `web/theme.js`, `web/rustaco.js`): `colorize`,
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
   Implemented (`crates/rustaco-core/src/view_model.rs`, `crates/rustaco-wasm/src/view.rs`,
   `crates/rustaco-wasm/css/`, `web/rustaco.js`, `web/editor-options.js`, `web/enums.js`): the Rust DOM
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
   scrolling with a virtualised window, word wrap (on, bounded, wordWrapColumn), sticky-scroll line
   numbers, and custom scrollbar sliders over a hidden native bar; keyboard commands and registered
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
   with no rendered content; sticky scroll shows line numbers only, not the sticky lines' text; view
   zones are stored but not rendered, and content/overlay/glyph-margin widgets are positioned
   approximately; the context menu is built by the JavaScript shell, not the Rust view, and several of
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
   hover, code actions, rename, formatting, and the rest of `esm/vs/editor/contrib`. Gates: per-feature
   cases and event traces identical.
8. **Pinned components wired in.** Language workers, markdown, sanitising, diff engine, codicons. Gates:
   each runs unchanged and produces the same output in the Rustaco page as in Monaco.
9. **Full API.** Every declaration in `editor.api.d.ts` covered; divergence register empty.
10. **VS Code-only platform code.** The `base` and `platform` services and utilities that only the full VS
    Code app uses (for example Electron and native-platform services) and that the editor never reaches. Ported
    last, once everything the editor needs is done. Gates: the file list recorded in milestone 0 is empty, and
    the editor's conformance suite still passes.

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
enforced), and the existing conformance suites green. Next is milestone 7, the contrib features,
starting with find and replace and folding; the milestone 6 gaps above (pixel parity, minimap
rendering, sticky-scroll text, view zones, whitespace/control rendering) remain open against
milestone 6 until closed.
