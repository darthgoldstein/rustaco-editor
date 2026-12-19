# Rustaco vs Monaco: benchmark results

Raw data: `bench/results/run-scenarios.json`

## Environment

- Date: 2026-12-19T05:22:16.719Z
- Node v22.23.5, Linux 6.18.44-fc-v3140 x64, 4 CPUs (Intel(R) Xeon(R) Processor @ 2.10GHz), 17 GB RAM
- Browser WebGL renderer: `ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero) (0x0000C0DE)), SwiftShader driver)`
- Repetitions per editor and size: 5 (plus one discarded warm-up each)
- Keystrokes per measurement: 30 (after warm-up); scroll target: 20000 px (capped at half the scrollable distance); jumps: 20; insert: 100000 chars; long line: 20000 chars

> The WebGL renderer above is software (SwiftShader). Nothing here measures GPU rendering.

## 1,000 lines

| Metric | Rustaco median [min–max] | Monaco median [min–max] | Monaco / Rustaco (95% CI) | Verdict |
|---|---|---|---|---|
| Create editor and paint two frames (ms) | 28 [16–32] | 90 [89–92] | 3.23 (2.81–5.73) | Rustaco lower |
| Busy per keystroke, typing at top (ms, idle removed) | 4.00 [3.86–4.16] | 4.59 [4.45–4.93] | 1.15 (1.10–1.23) | Rustaco lower |
| Busy per keystroke, typing at bottom (ms, idle removed) | 3.90 [3.76–3.99] | 4.10 [4.03–4.26] | 1.05 (1.03–1.11) | Rustaco lower |
| Keydown and input handler time, top (ms) | 1.60 [1.50–1.70] | 0.20 [0.10–0.20] | 0.12 (0.06–0.13) | Monaco lower |
| Scroll distance covered by wheel input (px, sanity check) | 9240 [9240–9240] | 9250 [9250–9250] | 1.00 (1.00–1.00) | sanity check only |
| Wheel events needed for that distance (count) | 78 [78–78] | 185 [185–185] | 2.37 (2.37–2.37) | Rustaco lower |
| Busy per 1000 px scrolled (ms, idle removed) | 9.15 [9.04–9.91] | 61.39 [59.58–63.17] | 6.71 (6.19–6.90) | Rustaco lower |
| Frame interval during scroll, p95 (ms) | 16.9 [16.8–16.9] | 17.2 [17.2–17.2] | 1.02 (1.02–1.02) | Rustaco lower |
| Frames over 33 ms during scroll (count) | 0 [0–0] | 0 [0–0] | n/a | no events in either editor |
| Busy per jump to a random line (ms, idle removed) | 2.97 [2.83–3.39] | 3.69 [3.53–3.87] | 1.24 (1.09–1.32) | Rustaco lower |
| Select all and replace, busy (ms, idle removed) | 3.5 [3.1–4.2] | 6.1 [5.4–6.9] | 1.74 (1.44–1.98) | Rustaco lower |
| Undo the whole-document replace, busy (ms, idle removed) | 8.4 [8.1–9.7] | 16.8 [14.1–18.7] | 2.00 (1.59–2.30) | Rustaco lower |
| Insert 100 KB at top, busy (ms, idle removed) | 8.7 [8.0–9.4] | 21.5 [13.9–28.4] | 2.47 (1.60–3.26) | Rustaco lower |
| JS heap added by the editor (MB) | 0.3 [0.3–0.3] | 2.8 [2.7–2.8] | 10.91 (10.65–11.05) | Rustaco lower |
| DOM nodes | 75 [75–75] | 223 [223–223] | 2.97 (2.97–2.97) | Rustaco lower |
| Bytes transferred to load the editor (KB) | 295 [295–295] | 4638 [4638–4638] | 15.72 (15.72–15.72) | Rustaco lower |
| Busy per keystroke, 20k-character line (ms, idle removed) | 6.21 [6.14–6.32] | 7.03 [6.86–7.39] | 1.13 (1.11–1.19) | Rustaco lower |

## 10,000 lines

| Metric | Rustaco median [min–max] | Monaco median [min–max] | Monaco / Rustaco (95% CI) | Verdict |
|---|---|---|---|---|
| Create editor and paint two frames (ms) | 18 [17–21] | 102 [101–105] | 5.63 (4.92–5.90) | Rustaco lower |
| Busy per keystroke, typing at top (ms, idle removed) | 3.83 [3.79–3.95] | 4.33 [4.21–4.66] | 1.13 (1.09–1.22) | Rustaco lower |
| Busy per keystroke, typing at bottom (ms, idle removed) | 4.91 [4.85–4.98] | 4.40 [4.21–4.45] | 0.90 (0.86–0.91) | Monaco lower |
| Keydown and input handler time, top (ms) | 1.55 [1.50–1.60] | 0.20 [0.20–0.20] | 0.13 (0.12–0.13) | Monaco lower |
| Scroll distance covered by wheel input (px, sanity check) | 20040 [20040–20040] | 20000 [20000–20000] | 1.00 (1.00–1.00) | sanity check only |
| Wheel events needed for that distance (count) | 168 [168–168] | 400 [400–400] | 2.38 (2.38–2.38) | Rustaco lower |
| Busy per 1000 px scrolled (ms, idle removed) | 8.96 [8.65–9.68] | 59.27 [56.72–60.55] | 6.61 (6.12–6.88) | Rustaco lower |
| Frame interval during scroll, p95 (ms) | 16.9 [16.8–16.9] | 17.1 [17.1–17.2] | 1.01 (1.01–1.02) | Rustaco lower |
| Frames over 33 ms during scroll (count) | 0 [0–0] | 0 [0–0] | n/a | no events in either editor |
| Busy per jump to a random line (ms, idle removed) | 2.83 [2.60–3.01] | 3.70 [3.45–4.04] | 1.31 (1.18–1.49) | Rustaco lower |
| Select all and replace, busy (ms, idle removed) | 4.9 [4.7–5.5] | 10.4 [9.2–13.7] | 2.10 (1.72–2.78) | Rustaco lower |
| Undo the whole-document replace, busy (ms, idle removed) | 10.7 [10.5–11.2] | 49.5 [40.7–53.9] | 4.61 (3.79–5.02) | Rustaco lower |
| Insert 100 KB at top, busy (ms, idle removed) | 8.2 [7.7–8.9] | 18.4 [15.5–29.6] | 2.25 (1.90–3.62) | Rustaco lower |
| JS heap added by the editor (MB) | 1.2 [1.2–1.2] | 3.8 [3.7–4.5] | 3.31 (3.24–3.91) | Rustaco lower |
| DOM nodes | 75 [75–75] | 223 [223–223] | 2.97 (2.97–2.97) | Rustaco lower |
| Bytes transferred to load the editor (KB) | 295 [295–295] | 4638 [4638–4638] | 15.72 (15.72–15.72) | Rustaco lower |
| Busy per keystroke, 20k-character line (ms, idle removed) | 6.07 [6.05–6.22] | 6.42 [6.29–6.67] | 1.06 (1.03–1.10) | Rustaco lower |

## 100,000 lines

| Metric | Rustaco median [min–max] | Monaco median [min–max] | Monaco / Rustaco (95% CI) | Verdict |
|---|---|---|---|---|
| Create editor and paint two frames (ms) | 58 [56–60] | 172 [162–176] | 2.99 (2.81–3.08) | Rustaco lower |
| Busy per keystroke, typing at top (ms, idle removed) | 3.82 [3.70–3.91] | 4.21 [4.17–4.37] | 1.10 (1.08–1.16) | Rustaco lower |
| Busy per keystroke, typing at bottom (ms, idle removed) | 16.26 [16.06–16.59] | 4.21 [4.10–4.24] | 0.26 (0.25–0.26) | Monaco lower |
| Keydown and input handler time, top (ms) | 1.50 [1.50–1.55] | 0.20 [0.15–0.20] | 0.13 (0.10–0.13) | Monaco lower |
| Scroll distance covered by wheel input (px, sanity check) | 20040 [20040–20040] | 20000 [20000–20000] | 1.00 (1.00–1.00) | sanity check only |
| Wheel events needed for that distance (count) | 168 [168–168] | 400 [400–400] | 2.38 (2.38–2.38) | Rustaco lower |
| Busy per 1000 px scrolled (ms, idle removed) | 8.57 [8.29–8.74] | 58.04 [57.09–62.31] | 6.77 (6.64–7.27) | Rustaco lower |
| Frame interval during scroll, p95 (ms) | 16.9 [16.8–16.9] | 17.1 [17.1–17.1] | 1.01 (1.01–1.02) | Rustaco lower |
| Frames over 33 ms during scroll (count) | 0 [0–0] | 0 [0–0] | n/a | no events in either editor |
| Busy per jump to a random line (ms, idle removed) | 2.97 [2.83–3.20] | 3.67 [3.49–3.93] | 1.23 (1.14–1.33) | Rustaco lower |
| Select all and replace, busy (ms, idle removed) | 14.4 [13.2–15.3] | 44.4 [43.6–45.1] | 3.08 (2.90–3.35) | Rustaco lower |
| Undo the whole-document replace, busy (ms, idle removed) | 35.6 [34.9–36.8] | 259.2 [257.4–260.7] | 7.29 (7.04–7.42) | Rustaco lower |
| Insert 100 KB at top, busy (ms, idle removed) | 8.4 [8.0–8.7] | 13.6 [13.0–29.2] | 1.63 (1.53–3.49) | Rustaco lower |
| JS heap added by the editor (MB) | 10.2 [10.2–10.2] | 14.4 [14.3–14.4] | 1.42 (1.41–1.42) | Rustaco lower |
| DOM nodes | 75 [75–75] | 223 [223–223] | 2.97 (2.97–2.97) | Rustaco lower |
| Bytes transferred to load the editor (KB) | 295 [295–295] | 4638 [4638–4638] | 15.72 (15.72–15.72) | Rustaco lower |
| Busy per keystroke, 20k-character line (ms, idle removed) | 6.21 [5.83–6.25] | 6.45 [6.20–6.63] | 1.04 (1.00–1.12) | no clear difference |

## How to read this

- Each cell is over independent fresh-browser runs. The bracketed range is min to max across them.
- The ratio is the median of one editor divided by the median of the other, so a value above 1 means Rustaco is lower on a "lower is better" metric.
- The confidence interval comes from a bootstrap over repetitions. With few repetitions it is wide. A verdict is given only when the whole interval is on one side of 1.
- "Busy" is Chromium main-thread task time over each window of work, including deferred tasks. The idle overhead measured on the same page is subtracted, using that window's own wall time.
- Scroll cost is normalised per 1000 px. Both editors are asked for the same distance, and the distance actually covered is reported so a mismatch is visible.
- Monaco stops rendering characters past 10,000 on one line by default (`stopRenderingLineAfter`). That is a feature users get, so it is left on. The long-line row therefore compares each editor's own default behaviour.
