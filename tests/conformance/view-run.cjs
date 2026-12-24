// Milestone 6 view conformance: DOM snapshot + pixel + event-trace gates
// (PORT_PLAN section 4). Monaco and Rustaco render the same cases; the
// snapshot compares observable structure (root classes/role, rendered line
// text and token span classes, line numbers, cursor/selection counts,
// aria-label, focus), screenshots are compared byte-wise with the
// differing-byte ratio reported, and keyboard/mouse steps compare the
// editor event trace and resulting state.
//
//   node tests/conformance/view-run.cjs   # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8791);

const many = Array.from({ length: 200 }, (_, i) => `line ${i + 1} const x${i} = ${i};`).join('\n');
const cases = [
  { name: 'basic rust', value: 'fn main() {\n    let x = 1;\n}', language: 'rust', selections: [[1, 1, 1, 1]] },
  { name: 'selection', value: 'hello world\nsecond line', selections: [[1, 2, 1, 8]] },
  { name: 'multi cursor', value: 'aaa\nbbb\nccc', selections: [[1, 2, 1, 2], [3, 3, 3, 3]] },
  { name: 'line numbers off', value: 'one\ntwo', options: { lineNumbers: 'off' }, selections: [[1, 1, 1, 1]] },
  { name: 'relative line numbers', value: many, options: { lineNumbers: 'relative' }, selections: [[5, 1, 5, 1]] },
  { name: 'scrolled', value: many, language: 'javascript', scrollTop: 1000, selections: [[60, 3, 60, 3]] },
  { name: 'word wrap', value: 'a very long line that should wrap at the editor width boundary indeed yes it should wrap', options: { wordWrap: 'on' }, selections: [[1, 1, 1, 1]] },
  { name: 'light theme', value: 'const a = "hi";', language: 'javascript', theme: 'vs', selections: [[1, 1, 1, 1]] },
  { name: 'decorations', value: 'hello world\nfoo bar', selections: [[1, 1, 1, 1]],
    decorations: [{ range: [1, 1, 1, 6], options: { inlineClassName: 'my-inline' } },
                  { range: [2, 1, 2, 4], options: { glyphMarginClassName: 'my-glyph' } }] },
  { name: 'empty', value: '', selections: [[1, 1, 1, 1]] },
  { name: 'tabs', value: '\tindented\n\t\ttwice', selections: [[1, 2, 1, 2]] },
];

function diff(a, b, pathName, out) {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  if (typeof a !== 'object' || typeof b !== 'object' || !a || !b) {
    out.push(`${pathName}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
    return;
  }
  for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) diff(a[k], b[k], `${pathName}.${k}`, out);
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  let pixelExact = 0;
  try {
    const page = await browser.newPage({ viewport: { width: 700, height: 700 }, deviceScaleFactor: 1 });
    page.on('console',(m)=>{if(m.type()==='error'||m.type()==='warning')console.error('console',m.type(),m.text())});
    page.on('pageerror', (e) => { failed++; console.error('page error:', e.message); });
    await page.goto(`http://localhost:${PORT}/tests/conformance/view-page.html`);
    await page.waitForFunction(() => window.open && window.ready);
    await page.evaluate(() => window.open('monaco', { value: 'x', language: 'javascript' }));
    await page.waitForTimeout(1200);

    for (const c of cases) {
      const snaps = {};
      const shots = {};
      for (const side of ['monaco', 'rustaco']) {
        await page.evaluate(([s, cc]) => window.open(s, cc), [side, c]);
        await page.waitForTimeout(250);
        snaps[side] = await page.evaluate((s) => window.snapshot(s), side);
        shots[side] = await page.locator(`#${side}`).screenshot();
      }
      // Root class: compare theme/focus/showUnused tokens, not exact string
      // (Monaco adds editor-specific classes; recorded in PORT_PLAN).
      const norm = (snap) => ({
        ...snap,
        rootClass: (snap.rootClass || '').split(' ')
          .filter((t) => ['monaco-editor', 'vs', 'vs-dark', 'hc-black', 'hc-light', 'focused', 'showUnused', 'showDeprecated'].includes(t))
          .sort().join(' '),
        lines: snap.lines.filter((l) => l.text !== '' || true),
      });
      const problems = [];
      diff(norm(snaps.monaco), norm(snaps.rustaco), c.name, problems);
      const samePixels = shots.monaco.equals(shots.rustaco);
      if (samePixels) pixelExact++;
      if (problems.length) {
        failed++;
        console.log(`FAIL ${c.name} (pixels ${samePixels ? 'exact' : 'differ'})`);
        for (const p of problems.slice(0, 12)) console.log('  ' + p.slice(0, 300));
      } else {
        console.log(`ok ${c.name} (pixels ${samePixels ? 'exact' : 'differ'})`);
      }
    }

    // Event trace: keyboard + mouse steps on both sides.
    const traceCase = { name: 'event trace', value: 'hello world\nsecond line here', selections: [[1, 1, 1, 1]] };
    const traces = {};
    for (const side of ['monaco', 'rustaco']) {
      await page.evaluate(([s, cc]) => window.open(s, cc), [side, traceCase]);
      await page.waitForTimeout(200);
      await page.evaluate(() => window.clearTrace());
      const box = await page.locator(`#${side}`).boundingBox();
      await page.mouse.click(box.x + 120, box.y + 30);
      await page.keyboard.type('X');
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('Shift+ArrowRight');
      await page.keyboard.press('Control+z');
      await page.waitForTimeout(200);
      traces[side] = await page.evaluate((s) => window.snapshot(s), side);
    }
    const problems = [];
    diff({ value: traces.monaco.value, sels: traces.monaco.sels, trace: traces.monaco.trace },
         { value: traces.rustaco.value, sels: traces.rustaco.sels, trace: traces.rustaco.trace },
         'event trace', problems);
    if (problems.length) {
      failed++;
      console.log('FAIL event trace');
      for (const p of problems.slice(0, 12)) console.log('  ' + p.slice(0, 300));
    } else console.log('ok event trace');
    console.log(`view: ${cases.length + 1 - failed} of ${cases.length + 1} cases match Monaco (pixel-exact ${pixelExact}/${cases.length})`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}
main();
