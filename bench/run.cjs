// Benchmark runner: Rustaco vs Monaco in headless Chromium.
//
//   node bench/run.cjs [--reps 5] [--sizes 1000,10000,100000] [--out bench/results/x.json]
//
// Each measured run uses a fresh browser context, so caches and JIT state from
// earlier runs do not carry over. Editors alternate order between repetitions to
// cancel out drift. Raw values are saved; bench/report.cjs computes statistics.
//
// "Busy" means Chromium main-thread task time (script, style, layout, paint
// preparation) over a window of work, including deferred tasks. Each page's idle
// overhead is measured with a control and subtracted per window, using that window's
// own wall time, so harness waits do not count as editor work.
const { chromium } = require('playwright');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..');
const PORT = 8771;
const argv = Object.fromEntries(
  process.argv.slice(2).reduce((acc, a, i, all) => {
    if (a.startsWith('--')) acc.push([a.slice(2), all[i + 1]]);
    return acc;
  }, []),
);
const REPS = Number(argv.reps ?? 5);
const SIZES = (argv.sizes ?? '1000,10000,100000').split(',').map(Number);
const KEY_COUNT = 30;
const KEY_WARMUP = 3;
const SCROLL_TARGET_PX = 20000;
const JUMPS = 20;
const INSERT_CHARS = 100_000;
const LONG_LINE_CHARS = 20_000;
const LONG_KEYS = 20;

const stamp = new Date().toISOString().replace(/[:.]/g, '-');
const outPath = argv.out ?? path.join(ROOT, 'bench', 'results', `run-${stamp}.json`);

function startServer() {
  return spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], {
    stdio: 'ignore',
  });
}

async function waitForServer(url) {
  for (let i = 0; i < 50; i++) {
    try {
      if ((await fetch(url)).ok) return;
    } catch {
      /* not up yet */
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`server did not start at ${url}`);
}

function percentile(sorted, p) {
  if (sorted.length === 0) return NaN;
  const idx = (sorted.length - 1) * p;
  const lo = Math.floor(idx);
  const hi = Math.ceil(idx);
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo);
}

const sortedCopy = (xs) => [...xs].sort((a, b) => a - b);
const median = (xs) => percentile(sortedCopy(xs), 0.5);

// Deterministic PRNG for jump targets, so both editors get the same sequence.
function rng(seed) {
  let s = seed >>> 0;
  return () => (s = (s * 1664525 + 1013904223) >>> 0) / 4294967296;
}

async function busy(cdp) {
  const { metrics } = await cdp.send('Performance.getMetrics');
  const m = Object.fromEntries(metrics.map((x) => [x.name, x.value * 1000]));
  return m.TaskDuration;
}

async function heapUsed(cdp) {
  await cdp.send('HeapProfiler.collectGarbage');
  const { usedSize } = await cdp.send('Runtime.getHeapUsage');
  return usedSize;
}

/** Runs `fn` and returns its busy time, wall time and return value, in ms. */
async function timedWindow(cdp, fn) {
  const b0 = await busy(cdp);
  const t0 = performance.now();
  const value = await fn();
  const wall = performance.now() - t0;
  const b1 = await busy(cdp);
  return { busy: b1 - b0, wall, value };
}

/** Busy time with the page's idle overhead for this wall time removed. */
const net = (w, idlePerMs) => w.busy - idlePerMs * w.wall;

async function newPage(browser, name) {
  const context = await browser.newContext({ viewport: { width: 1000, height: 700 } });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(`console: ${m.text().slice(0, 200)}`);
  });
  await page.goto(`http://localhost:${PORT}/bench/${name}.html`);
  await page.waitForFunction(() => window.adapterReady === true, null, { timeout: 120_000 });
  const cdp = await context.newCDPSession(page);
  await cdp.send('Performance.enable');
  return { context, page, cdp, errors };
}

/** Idle overhead per ms of wall time, measured on this page with no editor activity. */
async function idleControl(page, cdp) {
  const samples = [];
  for (let i = 0; i < 10; i++) {
    const w = await timedWindow(cdp, () => page.waitForTimeout(100));
    samples.push(w.busy / w.wall);
  }
  return median(samples);
}

/** Creates the editor and returns the time until two frames have been painted. */
async function createEditor(page, text) {
  return page.evaluate(
    async (t) => {
      const t0 = performance.now();
      adapter.create(document.getElementById('editor'), t);
      await bench.nextFrames(2);
      return performance.now() - t0;
    },
    text,
  );
}

/** Presses keys one at a time and records each key's busy time, handler time and frame latency. */
async function keyOps(page, cdp, idlePerMs, count, warmup) {
  const letters = 'abcdefghijklmnopqrstuvwxyz';
  const busyNet = [];
  const work = [];
  const toFrame = [];
  let unpaired = 0;
  for (let i = 0; i < count + warmup; i++) {
    await page.evaluate(() => benchWorkReset());
    const w = await timedWindow(cdp, async () => {
      await page.keyboard.press(letters[i % letters.length]);
      return page.evaluate(() => bench.keyLatency(window.__lastKeydown));
    });
    const info = await page.evaluate(() => benchWorkRead());
    await page.waitForTimeout(100); // let deferred work land in this key's accounting
    if (i >= warmup) {
      busyNet.push(net(w, idlePerMs));
      work.push(info.total);
      toFrame.push(w.value);
      unpaired += info.started - info.completed;
    }
  }
  return {
    busyP50: median(busyNet),
    busyP95: percentile(sortedCopy(busyNet), 0.95),
    workP50: median(work),
    toFrameP50: median(toFrame),
    unpaired,
  };
}

async function measureMain(browser, name, size) {
  const { context, page, cdp, errors } = await newPage(browser, name);
  const baselineHeap = await heapUsed(cdp);
  const transferKb = await page.evaluate(
    () => performance.getEntriesByType('resource').reduce((sum, e) => sum + (e.transferSize || 0), 0) / 1024,
  );
  const fixture = await page.evaluate((n) => bench.makeFixture(n), size);
  const loadMs = await createEditor(page, fixture);
  const domNodes = await page.evaluate(() => document.getElementsByTagName('*').length);
  const heapDeltaMb = ((await heapUsed(cdp)) - baselineHeap) / 1048576;
  const lines = await page.evaluate(() => adapter.lineCount());
  const idlePerMs = await idleControl(page, cdp);

  // Typing at the top of the document.
  await page.evaluate(() => {
    adapter.setCursor(1, 1);
    adapter.focus();
  });
  const top = await keyOps(page, cdp, idlePerMs, KEY_COUNT, KEY_WARMUP);

  // Typing at the bottom, with the cursor on the last line and in view.
  await page.evaluate((n) => {
    adapter.setCursor(n, 1);
    adapter.revealLine(n);
    adapter.focus();
  }, lines);
  await page.waitForTimeout(300);
  const bottom = await keyOps(page, cdp, idlePerMs, KEY_COUNT, KEY_WARMUP);

  // Wheel scrolling until both editors have moved the same distance.
  await page.evaluate(() => adapter.revealLine(1));
  await page.waitForTimeout(300);
  const center = await page.evaluate(() => {
    const r = document.getElementById('editor').getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
  });
  await page.mouse.move(center.x, center.y);
  const top0 = await page.evaluate(() => adapter.scrollTop());
  // Never ask for more than half of the scrollable distance, so small documents can reach the target.
  const scrollTarget = Math.min(SCROLL_TARGET_PX, 0.5 * (lines * 19 - 520));
  const frameStart = await page.evaluate(() => window.__frames.length);
  let wheelEvents = 0;
  const scroll = await timedWindow(cdp, async () => {
    let moved = 0;
    while (moved < scrollTarget && wheelEvents < 5000) {
      await page.mouse.wheel(0, 120);
      wheelEvents++;
      moved = (await page.evaluate(() => adapter.scrollTop())) - top0;
    }
    return moved;
  });
  const scrolledPx = scroll.value;
  const frames = await page.evaluate((i) => window.__frames.slice(i), frameStart);
  const intervals = frames
    .slice(1)
    .map((t, i) => t - frames[i])
    .sort((a, b) => a - b);

  // Jumps to random lines across the whole document.
  const r = rng(7);
  const jumpBusy = [];
  for (let i = 0; i < JUMPS; i++) {
    const target = 1 + Math.floor(r() * lines);
    const w = await timedWindow(cdp, async () => {
      await page.evaluate((n) => adapter.revealLine(n), target);
      await page.evaluate(() => bench.nextFrames(2));
      await page.waitForTimeout(100);
    });
    jumpBusy.push(net(w, idlePerMs));
  }

  // Select everything and replace it with one character, then undo. Three times.
  const replaceBusy = [];
  const undoBusy = [];
  for (let i = 0; i < 3; i++) {
    await page.evaluate(() => adapter.revealLine(1));
    const rep = await timedWindow(cdp, async () => {
      await page.evaluate(() => {
        adapter.selectAll();
        adapter.insertText('x');
      });
      await page.evaluate(() => bench.nextFrames(2));
      await page.waitForTimeout(100);
    });
    replaceBusy.push(net(rep, idlePerMs));
    const und = await timedWindow(cdp, async () => {
      await page.evaluate(() => adapter.undo());
      await page.evaluate(() => bench.nextFrames(2));
      await page.waitForTimeout(100);
    });
    undoBusy.push(net(und, idlePerMs));
  }

  // Insert 100 KB at the top through the typing command path.
  const big = await page.evaluate((n) => bench.makeFixture(Math.ceil(n / 10)).slice(0, n), INSERT_CHARS);
  await page.evaluate(() => adapter.setCursor(1, 1));
  const insert = await timedWindow(cdp, async () => {
    await page.evaluate((t) => adapter.insertText(t), big);
    await page.evaluate(() => bench.nextFrames(2));
    await page.waitForTimeout(100);
  });

  const gpu = await page.evaluate(() => bench.webglRenderer());
  await context.close();

  return {
    scenario: 'main',
    editor: name,
    size,
    lines,
    loadMs,
    domNodes,
    heapDeltaMb,
    transferKb,
    idleBusyPerMs: idlePerMs,
    keyTopBusy: top.busyP50,
    keyTopBusyP95: top.busyP95,
    keyTopWork: top.workP50,
    keyTopToFrame: top.toFrameP50,
    keyTopUnpaired: top.unpaired,
    keyBottomBusy: bottom.busyP50,
    keyBottomBusyP95: bottom.busyP95,
    keyBottomWork: bottom.workP50,
    keyBottomUnpaired: bottom.unpaired,
    scrollTargetPx: scrollTarget,
    scrollPx: scrolledPx,
    scrollWheelEvents: wheelEvents,
    scrollBusyPer1000px: net(scroll, idlePerMs) / (scrolledPx / 1000),
    scrollFrameP95: percentile(intervals, 0.95),
    scrollDroppedFrames: intervals.filter((t) => t > 33.4).length,
    jumpBusy: median(jumpBusy),
    replaceBusy: median(replaceBusy),
    undoBusy: median(undoBusy),
    insertBusy: net(insert, idlePerMs),
    errors: errors.length,
    errorSample: errors.slice(0, 3),
    gpu,
  };
}

/** Separate page load: a 20k-character first line, then typing at its start. */
async function measureLongLine(browser, name, size) {
  const { context, page, cdp, errors } = await newPage(browser, name);
  const doc = await page.evaluate(
    ([n, chars]) => 'x'.repeat(chars) + '\n' + bench.makeFixture(n),
    [size, LONG_LINE_CHARS],
  );
  const loadMs = await createEditor(page, doc);
  const idlePerMs = await idleControl(page, cdp);
  await page.evaluate(() => {
    adapter.setCursor(1, 1);
    adapter.focus();
  });
  const keys = await keyOps(page, cdp, idlePerMs, LONG_KEYS, KEY_WARMUP);
  const gpu = await page.evaluate(() => bench.webglRenderer());
  await context.close();
  return {
    scenario: 'longline',
    editor: name,
    size,
    loadMs,
    longLineBusy: keys.busyP50,
    longLineWork: keys.workP50,
    errors: errors.length,
    errorSample: errors.slice(0, 3),
    gpu,
  };
}

(async () => {
  const server = startServer();
  await waitForServer(`http://localhost:${PORT}/bench/rustaco.html`);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const results = [];
  try {
    for (const name of ['rustaco', 'monaco']) {
      console.log(`warm-up ${name}`);
      await measureMain(browser, name, 1000);
    }

    for (const size of SIZES) {
      for (let rep = 0; rep < REPS; rep++) {
        const order = rep % 2 === 0 ? ['rustaco', 'monaco'] : ['monaco', 'rustaco'];
        for (const name of order) {
          const m = await measureMain(browser, name, size);
          m.rep = rep;
          results.push(m);
          console.log(
            `${name.padEnd(8)} ${String(size).padStart(7)} rep ${rep}  load ${m.loadMs.toFixed(0)} ms  ` +
              `key top ${m.keyTopBusy.toFixed(2)} / bottom ${m.keyBottomBusy.toFixed(2)} ms  ` +
              `scroll/1000px ${m.scrollBusyPer1000px.toFixed(2)} ms  jump ${m.jumpBusy.toFixed(1)}  ` +
              `replace ${m.replaceBusy.toFixed(1)}  undo ${m.undoBusy.toFixed(1)}  insert ${m.insertBusy.toFixed(1)} ms`,
          );

          const l = await measureLongLine(browser, name, size);
          l.rep = rep;
          results.push(l);
          console.log(
            `${name.padEnd(8)} ${String(size).padStart(7)} rep ${rep}  long line: load ${l.loadMs.toFixed(0)} ms  key ${l.longLineBusy.toFixed(2)} ms`,
          );
        }
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }

  const env = {
    date: new Date().toISOString(),
    node: process.version,
    platform: `${os.type()} ${os.release()} ${os.arch()}`,
    cpus: os.cpus().length,
    cpuModel: os.cpus()[0]?.model,
    memoryGb: Math.round(os.totalmem() / 1e9),
    reps: REPS,
    sizes: SIZES,
    keyCount: KEY_COUNT,
    scrollTargetPx: SCROLL_TARGET_PX,
    jumps: JUMPS,
    insertChars: INSERT_CHARS,
    longLineChars: LONG_LINE_CHARS,
    gpu: results[0]?.gpu,
  };
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, JSON.stringify({ env, results }, null, 2));
  console.log(`wrote ${outPath}`);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
