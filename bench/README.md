# Benchmark: Rustaco vs Monaco

Headless Chromium, same fixtures and the same input for both editors.

```sh
npm install                          # installs monaco-editor 0.58.0 (dev dependency)
NODE_PATH=$(npm root -g) node bench/run.cjs --reps 5 --sizes 1000,10000,100000 --out bench/results/run.json
node bench/report.cjs bench/results/run.json > bench/RESULTS.md
```

`NODE_PATH` must point at a global install that has `playwright` with a working Chromium.
The runner starts its own static server on port 8771.

## Files

- `shared.js`: deterministic fixture generator, frame recorder, key timing. Loaded by both pages.
- `rustaco.html`, `monaco.html`: the two editors, each exposing the same `adapter` interface.
- `run.cjs`: runs every scenario, alternating editor order between repetitions. Writes raw JSON.
- `report.cjs`: medians, min-max ranges, and bootstrap 95% CIs for Monaco/Rustaco ratios.
- `results/`: raw data. `RESULTS.md`: the generated report.

## What is measured

Each measurement uses a fresh browser context. "Busy" is Chromium main-thread task time over
a window of work, minus the idle overhead measured on the same page for that window's wall time.

| Scenario | Work |
|---|---|
| Create | Editor created with the document, plus two painted frames |
| Typing top/bottom | 30 key presses at line 1, then at the last line (after 3 warm-up keys) |
| Scroll | Wheel input until both editors have moved the same distance; busy time per 1000 px |
| Jumps | 20 programmatic jumps to random lines |
| Replace, undo | Select all, replace with one character, undo; 3 times |
| Insert | 100 KB inserted at the top through the typing command |
| Long line | Separate page: a 20,000-character first line, 20 key presses at its start |

Memory: JS heap delta measured after forced GC. DOM: element count. Transfer: encoded bytes of
resources loaded for the editor.

## Limits

- Software rendering only (SwiftShader). Raster work happens off the main thread and is not
  counted in busy time, so frame-drop counts can hide raster cost.
- Plain text, with Monaco's extra features turned off. Rustaco has fewer features, so this compares
  editor cores under the same workload, not feature sets.
- Monaco's default `stopRenderingLineAfter` (10,000 characters) is left on.
