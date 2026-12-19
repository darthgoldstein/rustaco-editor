// Turns raw benchmark results into a statistical report.
//
//   node bench/report.cjs bench/results/run-main.json > bench/RESULTS.md
//
// For each metric and size it reports the median and range over repetitions, and
// the ratio Monaco / Rustaco of the medians with a bootstrap 95% confidence interval.
// A verdict is given only when the whole interval falls on one side of 1.
const fs = require('node:fs');

const file = process.argv[2];
if (!file) {
  console.error('usage: node bench/report.cjs <results.json>');
  process.exit(1);
}
const { env, results } = JSON.parse(fs.readFileSync(file, 'utf8'));
const runs = results.filter((r) => r.rep !== 'warmup');

const B = 10_000;

// Deterministic PRNG so the report is reproducible from the same JSON.
function rng(seed) {
  let s = seed >>> 0;
  return () => (s = (s * 1664525 + 1013904223) >>> 0) / 4294967296;
}

function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

function bootstrapRatio(a, b, seed) {
  const r = rng(seed);
  const pick = (xs) => xs[Math.floor(r() * xs.length)];
  const ratios = new Array(B);
  for (let i = 0; i < B; i++) {
    const sa = Array.from({ length: a.length }, () => pick(a));
    const sb = Array.from({ length: b.length }, () => pick(b));
    ratios[i] = median(sb) / median(sa);
  }
  ratios.sort((x, y) => x - y);
  return [ratios[Math.floor(B * 0.025)], ratios[Math.floor(B * 0.975)]];
}

const METRICS = [
  { key: 'loadMs', label: 'Create editor and paint two frames (ms)', better: 'lower', fmt: 0 },
  { key: 'keyTopBusy', label: 'Busy per keystroke, typing at top (ms, idle removed)', better: 'lower', fmt: 2 },
  { key: 'keyBottomBusy', label: 'Busy per keystroke, typing at bottom (ms, idle removed)', better: 'lower', fmt: 2 },
  { key: 'keyTopWork', label: 'Keydown and input handler time, top (ms)', better: 'lower', fmt: 2 },
  { key: 'scrollPx', label: 'Scroll distance covered by wheel input (px, sanity check)', better: 'none', fmt: 0 },
  { key: 'scrollWheelEvents', label: 'Wheel events needed for that distance (count)', better: 'lower', fmt: 0 },
  { key: 'scrollBusyPer1000px', label: 'Busy per 1000 px scrolled (ms, idle removed)', better: 'lower', fmt: 2 },
  { key: 'scrollFrameP95', label: 'Frame interval during scroll, p95 (ms)', better: 'lower', fmt: 1 },
  { key: 'scrollDroppedFrames', label: 'Frames over 33 ms during scroll (count)', better: 'lower', fmt: 0 },
  { key: 'jumpBusy', label: 'Busy per jump to a random line (ms, idle removed)', better: 'lower', fmt: 2 },
  { key: 'replaceBusy', label: 'Select all and replace, busy (ms, idle removed)', better: 'lower', fmt: 1 },
  { key: 'undoBusy', label: 'Undo the whole-document replace, busy (ms, idle removed)', better: 'lower', fmt: 1 },
  { key: 'insertBusy', label: 'Insert 100 KB at top, busy (ms, idle removed)', better: 'lower', fmt: 1 },
  { key: 'heapDeltaMb', label: 'JS heap added by the editor (MB)', better: 'lower', fmt: 1 },
  { key: 'domNodes', label: 'DOM nodes', better: 'lower', fmt: 0 },
  { key: 'transferKb', label: 'Bytes transferred to load the editor (KB)', better: 'lower', fmt: 0 },
  { key: 'longLineBusy', label: 'Busy per keystroke, 20k-character line (ms, idle removed)', better: 'lower', fmt: 2, scenario: 'longline' },
];

function stats(xs) {
  return { med: median(xs), min: Math.min(...xs), max: Math.max(...xs) };
}

function verdict(ratioCi, better) {
  if (better === 'none') return 'sanity check only';
  if (Number.isNaN(ratioCi[0])) return 'no events';
  const [lo, hi] = ratioCi;
  // ratio = Monaco / Rustaco. Above 1 means Rustaco is lower (better for "lower").
  if (lo > 1) return better === 'lower' ? 'Rustaco lower' : 'Rustaco higher';
  if (hi < 1) return better === 'lower' ? 'Monaco lower' : 'Monaco higher';
  return 'no clear difference';
}

const out = [];
out.push('# Rustaco vs Monaco: benchmark results');
out.push('');
out.push(`Raw data: \`${file}\``);
out.push('');
out.push('## Environment');
out.push('');
out.push(`- Date: ${env.date}`);
out.push(`- Node ${env.node}, ${env.platform}, ${env.cpus} CPUs (${env.cpuModel}), ${env.memoryGb} GB RAM`);
out.push(`- Browser WebGL renderer: \`${env.gpu}\``);
out.push(`- Repetitions per editor and size: ${env.reps} (plus one discarded warm-up each)`);
out.push(`- Keystrokes per measurement: ${env.keyCount} (after warm-up); scroll target: ${env.scrollTargetPx ?? env.scrollTargetPx} px (capped at half the scrollable distance); jumps: ${env.jumps}; insert: ${env.insertChars} chars; long line: ${env.longLineChars} chars`);
out.push('');
out.push('> The WebGL renderer above is software (SwiftShader). Nothing here measures GPU rendering.');
out.push('');

for (const size of env.sizes) {
  out.push(`## ${size.toLocaleString('en-US')} lines`);
  out.push('');
  out.push('| Metric | Rustaco median [min–max] | Monaco median [min–max] | Monaco / Rustaco (95% CI) | Verdict |');
  out.push('|---|---|---|---|---|');
  for (const m of METRICS) {
    const scenario = m.scenario ?? 'main';
    const pick = (editor) =>
      runs
        .filter((r) => r.editor === editor && r.size === size && r.scenario === scenario && r[m.key] !== undefined)
        .map((r) => r[m.key]);
    const rs = pick('rustaco');
    const ms = pick('monaco');
    if (rs.length === 0 || ms.length === 0) continue;
    const a = stats(rs);
    const b = stats(ms);
    const f = (x) => x.toFixed(m.fmt);
    // A ratio is undefined when a median is zero (for example, no dropped frames).
    const ratioOk = a.med > 0 && b.med > 0;
    const ratio = ratioOk ? b.med / a.med : NaN;
    const ci = ratioOk ? bootstrapRatio(rs, ms, 1234 + size + m.key.length) : [NaN, NaN];
    const ratioCell = ratioOk
      ? `${ratio.toFixed(2)} (${ci[0].toFixed(2)}–${ci[1].toFixed(2)})`
      : 'n/a';
    out.push(
      `| ${m.label} | ${f(a.med)} [${f(a.min)}–${f(a.max)}] | ${f(b.med)} [${f(b.min)}–${f(b.max)}] | ` +
        `${ratioCell} | ${ratioOk ? verdict(ci, m.better) : 'no events in either editor'} |`,
    );
  }
  out.push('');
}

out.push('## How to read this');
out.push('');
out.push('- Each cell is over independent fresh-browser runs. The bracketed range is min to max across them.');
out.push('- The ratio is the median of one editor divided by the median of the other, so a value above 1 means Rustaco is lower on a "lower is better" metric.');
out.push('- The confidence interval comes from a bootstrap over repetitions. With few repetitions it is wide. A verdict is given only when the whole interval is on one side of 1.');
out.push('- "Busy" is Chromium main-thread task time over each window of work, including deferred tasks. The idle overhead measured on the same page is subtracted, using that window\'s own wall time.');
out.push('- Scroll cost is normalised per 1000 px. Both editors are asked for the same distance, and the distance actually covered is reported so a mismatch is visible.');
out.push('- Monaco stops rendering characters past 10,000 on one line by default (`stopRenderingLineAfter`). That is a feature users get, so it is left on. The long-line row therefore compares each editor\'s own default behaviour.');

console.log(out.join('\n'));
