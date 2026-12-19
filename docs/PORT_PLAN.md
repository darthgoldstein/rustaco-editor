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

## What is done now

- Milestone 1 is partly covered by `crates/rustaco-core`: line storage, UTF-16 positions, batched edits,
  undo and redo, and multi-cursor editing. It uses a `Vec<String>` and not a piece table, and it lacks
  most of the model's behaviour.
- The conformance suite (milestone 1 test) does not exist yet. Building it is the next concrete step,
  because without it "one-to-one" has no meaning.

## Next step

Build the conformance harness: a set of operation scripts, run in Monaco (in the browser, via the
benchmark pages) and in Rustaco, with the resulting text, ranges and change events compared. Its results
define what "parity" means for each milestone.
