// View benchmark: Rustaco milestone-9 editor vs Monaco 0.58.0, headless Chromium.
//
//   NODE_PATH="$HOME/workspace/tools/pw/node_modules" \
//   PLAYWRIGHT_BROWSERS_PATH="$HOME/workspace/tools/pw-browsers" \
//   node tests/bench/view-bench-run.cjs [--reps 5] [--lines 50000] [--keys 30]
//                                       [--scroll-steps 120] [--out tests/bench/RESULTS.md]
//
// Counts are modest because the editor is still slower than Monaco
// per keystroke/scroll step at 50k lines; raise them as it gets faster.
//
// Measures, on one large JavaScript document, same editor box (1000x640),
// font (monospace 14/20), theme (vs-dark) and minimap off for both:
//   1. initial render  - editor.create + two painted frames
//   2. scroll frames   - programmatic setScrollTop steps, one per rAF
//   3. typing          - real keyboard presses mid-document
// Editors run strictly sequentially in fresh browser contexts, alternating
// order per repetition; one warm-up repetition per editor is discarded.
// "Busy" is Chromium main-thread task time (CDP Performance.getMetrics
// TaskDuration) minus idle overhead measured on the same page, following
// bench/run.cjs. Writes RESULTS.md (and view-bench-results.json raw data
// next to it) unless --out says otherwise. Does not commit anything.
const { chromium } = require('playwright');
const { spawn, execSync } = require('node:child_process');
const fs = require('node:fs');
const crypto = require('node:crypto');
const os = require('node:os');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8793);
const argv = Object.fromEntries(
  process.argv.slice(2).reduce((acc, a, i, all) => {
    if (a.startsWith('--')) acc.push([a.slice(2), all[i + 1]]);
    return acc;
  }, []),
);
const REPS = Number(argv.reps ?? 5);
const LINES = Number(argv.lines ?? 50000);
const KEYS = Number(argv.keys ?? 30);
const KEY_WARMUP = 5;
const SCROLL_STEPS = Number(argv['scroll-steps'] ?? 120);
const SCROLL_STEP_PX = 400; // 20 lines per frame at lineHeight 20
const outPath = argv.out ? path.resolve(argv.out) : path.join(__dirname, 'RESULTS.md');
const jsonPath = outPath.replace(/\.md$/, '') + '-raw.json';

const sorted = (xs) => [...xs].sort((a, b) => a - b);
function percentile(xs, p) {
  const s = sorted(xs);
  if (!s.length) return NaN;
  const idx = (s.length - 1) * p;
  const lo = Math.floor(idx), hi = Math.ceil(idx);
  return s[lo] + (s[hi] - s[lo]) * (idx - lo);
}
const median = (xs) => percentile(xs, 0.5);
const p95 = (xs) => percentile(xs, 0.95);
const fmt = (x, d = 2) => (Number.isFinite(x) ? x.toFixed(d) : 'n/a');

async function busyMs(cdp) {
  const { metrics } = await cdp.send('Performance.getMetrics');
  const m = Object.fromEntries(metrics.map((x) => [x.name, x.value * 1000]));
  return m.TaskDuration;
}
async function timedWindow(cdp, fn) {
  const b0 = await busyMs(cdp);
  const t0 = performance.now();
  const value = await fn();
  const wall = performance.now() - t0;
  const b1 = await busyMs(cdp);
  return { busy: b1 - b0, wall, value };
}
const net = (w, idlePerMs) => w.busy - idlePerMs * w.wall;

async function idleControl(page, cdp) {
  const samples = [];
  for (let i = 0; i < 5; i++) {
    const w = await timedWindow(cdp, () => page.waitForTimeout(100));
    samples.push(w.busy / w.wall);
  }
  return median(samples);
}

async function measure(browser, side) {
  const context = await browser.newContext({
    viewport: { width: 1100, height: 760 },
    deviceScaleFactor: 1,
  });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(`console: ${m.text().slice(0, 200)}`); });
  try {
    await page.goto(`http://localhost:${PORT}/tests/bench/view-bench-page.html?side=${side}`);
    await page.waitForFunction(() => window.benchReady === true, null, { timeout: 120_000 });
    const cdp = await context.newCDPSession(page);
    await cdp.send('Performance.enable');
    const meta = await page.evaluate((lines) => ({
      loadMs: window.bench.loadMs,
      dpr: window.bench.dpr,
      renderer: window.bench.renderer,
      fixture: window.bench.prepare(lines),
    }), LINES);
    const idlePerMs = await idleControl(page, cdp);

    // 1. Initial render.
    const createWin = await timedWindow(cdp, () => page.evaluate(() => window.bench.create()));
    await page.waitForTimeout(300); // let deferred tokenization/layout land before scroll
    const info = await page.evaluate(() => window.bench.info());

    // 2. Scroll frames.
    const scrollWin = await timedWindow(cdp, () =>
      page.evaluate(([steps, px]) => window.bench.scroll(steps, px), [SCROLL_STEPS, SCROLL_STEP_PX]));
    const scroll = scrollWin.value;

    // 3. Typing mid-document with real keyboard events.
    const midLine = Math.floor(LINES / 2);
    await page.evaluate((line) => window.bench.gotoLine(line), midLine);
    await page.waitForTimeout(200);
    const letters = 'abcdefghijklmnopqrstuvwxyz';
    const keyBusy = [], keyWork = [], keyLatency = [];
    let unpaired = 0;
    for (let i = 0; i < KEYS + KEY_WARMUP; i++) {
      await page.evaluate(() => window.workReset());
      const w = await timedWindow(cdp, async () => {
        await page.keyboard.press(letters[i % letters.length]);
        return page.evaluate(() => window.keyLatency(window.__lastKeydown));
      });
      const work = await page.evaluate(() => window.workRead());
      await page.waitForTimeout(50); // deferred work lands before the next key
      if (i >= KEY_WARMUP) {
        keyBusy.push(net(w, idlePerMs));
        keyWork.push(work.total);
        keyLatency.push(w.value);
        unpaired += work.started - work.completed;
      }
    }
    const valueLength = await page.evaluate(() => window.bench.valueLength());

    return {
      side, errors, meta, info, valueLength, unpaired,
      createMs: createWin.value,
      createBusyNet: net(createWin, idlePerMs),
      scrollSyncMedian: median(scroll.sync),
      scrollSyncP95: p95(scroll.sync),
      scrollSyncMax: Math.max(...scroll.sync),
      scrollFrameMedian: median(scroll.intervals),
      scrollFrameP95: p95(scroll.intervals),
      scrollFramesOver33: scroll.intervals.filter((x) => x > 33).length,
      scrollBusyNetPerStep: net(scrollWin, idlePerMs) / SCROLL_STEPS,
      scrollTopEnd: scroll.scrollTop,
      keyBusyMedian: median(keyBusy), keyBusyP95: p95(keyBusy),
      keyWorkMedian: median(keyWork), keyWorkP95: p95(keyWork),
      keyLatencyMedian: median(keyLatency), keyLatencyP95: p95(keyLatency),
      raw: { scrollSync: scroll.sync, scrollIntervals: scroll.intervals, keyBusy, keyWork, keyLatency },
    };
  } finally {
    await context.close();
  }
}

function row(label, runs, key, digits = 2, unit = 'ms') {
  const get = (x) => key.split('.').reduce((o, k) => o[k], x);
  const r = runs.rustaco.map(get);
  const m = runs.monaco.map(get);
  const ratio = median(m) / median(r);
  return `| ${label} | ${fmt(median(r), digits)} [${fmt(Math.min(...r), digits)}–${fmt(Math.max(...r), digits)}] | ${fmt(median(m), digits)} [${fmt(Math.min(...m), digits)}–${fmt(Math.max(...m), digits)}] | ${fmt(ratio)}× |`;
}

function wasmHash() {
  try {
    const buf = fs.readFileSync(path.join(ROOT, 'web/pkg/rustaco_wasm_bg.wasm'));
    return `${crypto.createHash('sha256').update(buf).digest('hex').slice(0, 16)} (${buf.length} bytes)`;
  } catch { return 'missing'; }
}

async function main() {
  const wasmBefore = wasmHash();
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  try {
    for (let i = 0; i < 200; i++) {
      try { if ((await fetch(`http://localhost:${PORT}/package.json`)).ok) break; } catch { /* retry */ }
      if (i === 199) throw new Error(`no server at port ${PORT}`);
      await new Promise((r) => setTimeout(r, 50));
    }
    const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
    const runs = { rustaco: [], monaco: [] };
    try {
      // One discarded warm-up per editor, then REPS measured, alternating order.
      for (let rep = -1; rep < REPS; rep++) {
        const order = rep % 2 === 0 ? ['rustaco', 'monaco'] : ['monaco', 'rustaco'];
        for (const side of order) {
          const t0 = Date.now();
          const result = await measure(browser, side);
          console.log(`${rep < 0 ? 'warmup' : `rep ${rep + 1}/${REPS}`} ${side}: create ${fmt(result.createMs, 1)}ms, ` +
            `scroll sync p50 ${fmt(result.scrollSyncMedian)}ms, key busy p50 ${fmt(result.keyBusyMedian)}ms ` +
            `(${((Date.now() - t0) / 1000).toFixed(1)}s)${result.errors.length ? ' ERRORS: ' + result.errors.join('; ') : ''}`);
          if (rep >= 0) runs[side].push(result);
        }
      }
    } finally {
      await browser.close();
    }

    const git = (cmd) => { try { return execSync(cmd, { cwd: ROOT }).toString().trim(); } catch { return 'unknown'; } };
    const meta = runs.rustaco[0].meta;
    const infoR = runs.rustaco[0].info, infoM = runs.monaco[0].info;
    const errors = [...runs.rustaco, ...runs.monaco].flatMap((r) => r.errors.map((e) => `${r.side}: ${e}`));
    const md = `# View benchmark: Rustaco milestone 9 vs Monaco 0.58.0

Generated by \`tests/bench/view-bench-run.cjs\` on ${new Date().toISOString()}.
Raw per-repetition data: \`${path.basename(jsonPath)}\` next to this file.

## Setup

- Branch \`${git('git branch --show-current')}\` at \`${git('git rev-parse --short HEAD')}\` plus any uncommitted work (WASM as built in \`web/pkg\`, sha256 \`${wasmBefore}\`${wasmHash() === wasmBefore ? ', unchanged during the run' : `, WARNING: changed during the run to \`${wasmHash()}\``}).
- Document: ${LINES.toLocaleString('en-US')} lines of deterministic JavaScript (${meta.fixture.chars.toLocaleString('en-US')} chars), \`language: 'javascript'\`, identical bytes for both editors.
- Editor box 1000×640 px in an 1100×760 viewport, \`fontFamily: monospace\`, fontSize 14, lineHeight 20, theme \`vs-dark\`, minimap off, word wrap off, smooth scrolling off, \`scrollBeyondLastLine: false\` — same options both sides (Monaco additionally: \`editContext: false\`, suggestions off, as in \`tests/conformance/view-page.html\`).
- Headless Chromium (Playwright), devicePixelRatio ${meta.dpr} (forced), sequential runs only: fresh browser context per repetition, editors never on the page together, order alternated per repetition, 1 warm-up repetition per editor discarded, ${REPS} measured repetitions each.
- Node ${process.version}, ${os.platform()} ${os.release()} ${os.arch()}, ${os.cpus().length} CPUs (${os.cpus()[0]?.model ?? 'unknown'}), ${Math.round(os.totalmem() / 1073741824)} GB RAM.
- WebGL renderer: \`${meta.renderer}\` (software rendering; no GPU numbers here).
- "Busy" = Chromium main-thread task time (CDP \`TaskDuration\`) over the window, minus idle overhead measured on the same page (bench/ methodology). Raster/paint off the main thread is not counted.

## Results (median of ${REPS} reps [min–max]; ratio = Monaco ÷ Rustaco, >1 means Rustaco lower)

| Metric | Rustaco M9 | Monaco 0.58.0 | Monaco/Rustaco |
|---|---|---|---|
${row('Initial render: create + 2 painted frames (ms)', runs, 'createMs', 1)}
${row('Initial render main-thread busy, idle removed (ms)', runs, 'createBusyNet', 1)}
${row(`Scroll: sync setScrollTop per ${SCROLL_STEP_PX}px step, median of ${SCROLL_STEPS} steps (ms)`, runs, 'scrollSyncMedian')}
${row(`Scroll: sync setScrollTop per step, p95 of ${SCROLL_STEPS} steps (ms)`, runs, 'scrollSyncP95')}
${row('Scroll: frame interval median (ms)', runs, 'scrollFrameMedian')}
${row('Scroll: frame interval p95 (ms)', runs, 'scrollFrameP95')}
${row('Scroll: frames over 33 ms per run (count)', runs, 'scrollFramesOver33', 0)}
${row('Scroll: main-thread busy per step, idle removed (ms)', runs, 'scrollBusyNetPerStep')}
${row(`Typing: busy per keystroke, median of ${KEYS} keys (ms)`, runs, 'keyBusyMedian')}
${row(`Typing: busy per keystroke, p95 of ${KEYS} keys (ms)`, runs, 'keyBusyP95')}
${row('Typing: keydown+input handler time, median (ms)', runs, 'keyWorkMedian')}
${row('Typing: keydown+input handler time, p95 (ms)', runs, 'keyWorkP95')}
${row('Typing: keydown to painted frame, median (ms)', runs, 'keyLatencyMedian', 1)}
${row('Typing: keydown to painted frame, p95 (ms)', runs, 'keyLatencyP95', 1)}
${row('Module/WASM load before create, excluded above (ms)', runs, 'meta.loadMs', 1)}
${row('DOM nodes in editor subtree (count)', runs, 'info.domNodes', 0)}
${row('Rendered .view-line elements (count)', runs, 'info.viewLines', 0)}

Sanity checks (first measured rep): line count Rustaco ${infoR.lineCount} / Monaco ${infoM.lineCount}; first rendered line Rustaco \`${infoR.firstLineText}\` / Monaco \`${infoM.firstLineText}\`; scroll ended at ${runs.rustaco[0].scrollTopEnd}px / ${runs.monaco[0].scrollTopEnd}px (target ${SCROLL_STEPS * SCROLL_STEP_PX}px); document length after typing Rustaco ${runs.rustaco[0].valueLength} / Monaco ${runs.monaco[0].valueLength} chars (fixture ${meta.fixture.chars} + ${KEYS + KEY_WARMUP} typed); unpaired key handlers Rustaco ${runs.rustaco.reduce((a, r) => a + r.unpaired, 0)} / Monaco ${runs.monaco.reduce((a, r) => a + r.unpaired, 0)}.${errors.length ? `\n\nPage errors seen: ${errors.join('; ')}` : '\n\nNo page errors in any measured run.'}

## Caveats

- Headless Chromium with software rendering (SwiftShader) at DPR ${meta.dpr}: frame intervals are vsync-quantised (~16.7 ms), so scroll frame p95 mostly shows whether frames were dropped, not the cost inside a frame — read it together with sync setScrollTop time and busy-per-step. Nothing here measures GPU raster or a real display.
- Initial render excludes module load: Monaco's AMD bundle vs Rustaco's WASM init are reported separately in the table and neither is in the create number. Fixture generation is also excluded; the document string is handed to \`editor.create\` as \`value\`.
- Scroll is programmatic \`setScrollTop\` (${SCROLL_STEPS} steps × ${SCROLL_STEP_PX}px = ${(SCROLL_STEPS * SCROLL_STEP_PX).toLocaleString('en-US')}px, one per animation frame), not wheel input: wheel deltas are scaled differently by the two editors, so programmatic steps are the only way to give both the identical distance. It does not measure wheel/trackpad handling or scrollbar dragging.
- Typing is ${KEYS} real keyboard presses (after ${KEY_WARMUP} warm-up) at line ${Math.floor(LINES / 2).toLocaleString('en-US')}, one key per ~frame-plus-50ms settle, so it measures per-keystroke cost, not sustained fast typing or IME. Monaco suggestions are disabled for the typing run; Rustaco's suggestion widget is not separately disabled, so feature sets are not identical.
- Tokenization: both editors highlight JavaScript on the main thread (Monaco's editor worker has no tokenization method); language-service work differs, as Rustaco registers its pinned TypeScript/JavaScript providers synchronously while Monaco registers on language encounter. Conversely, only visible lines are rendered by both (see .view-line counts).
- Repetition/key/step counts (${REPS} reps, ${KEYS} keys, ${SCROLL_STEPS} scroll steps) are modest because the Rustaco view is still slower per keystroke/scroll step than Monaco at ${LINES.toLocaleString('en-US')} lines. Per-key and per-step medians/p95 are over the ${KEYS} keys / ${SCROLL_STEPS} steps within each rep; the table then takes the median of reps.\n- ${REPS} repetitions is small: medians are stable to the precision shown in the min–max ranges, but treat ratios within ~±10% of 1.00× as no clear difference. This is a shared VM and other work may have been running concurrently; alternating editor order mitigates drift but absolute numbers are inflated/variable and will differ on an idle machine. Sync handler/scroll gaps are far above that noise; busy-time and frame-interval gaps are closer to it, so read those with the min–max ranges.
- Rustaco numbers are for the working tree as built in \`web/pkg\` at run time, not a release build; if the view code changed since, rerun before quoting.

## Rerun

\`\`\`sh
NODE_PATH="$HOME/workspace/tools/pw/node_modules" \\
PLAYWRIGHT_BROWSERS_PATH="$HOME/workspace/tools/pw-browsers" \\
node tests/bench/view-bench-run.cjs            # --reps 5 --lines 50000 --keys 30 --scroll-steps 120
\`\`\`

Requires \`web/pkg\` WASM already built and \`node_modules/monaco-editor\` 0.58.0 installed. The runner starts its own static server on port ${PORT} (override with \`PORT\`).
`;
    fs.writeFileSync(outPath, md);
    fs.writeFileSync(jsonPath, JSON.stringify({ generatedAt: new Date().toISOString(), reps: REPS, lines: LINES, keys: KEYS, scrollSteps: SCROLL_STEPS, scrollStepPx: SCROLL_STEP_PX, runs }, null, 2));
    console.log(`\nwrote ${outPath}\nwrote ${jsonPath}`);
  } finally {
    server.kill();
  }
}
main().catch((e) => { console.error(e); process.exit(1); });
