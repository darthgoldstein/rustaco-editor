// Snapshot conformance: Monaco's createSnapshot chunks and the piece tree's getNearestChunk (headless Chromium)
// against the Rustaco piece tree (WASM, Node), after each edit of a fixed-seed corpus. Exit 1 on any mismatch.
//
//   node tests/conformance/snapshot-run.cjs [cases]     # default 150 cases
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { RustacoModelRegistry } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8778);
const CASES = Number(process.argv[2] || 150);

function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

const PIECES = ['ab', 'é', '😀', 'x', ' ', '\t', 'foo', '日本', '\n', '\r\n'];

function randomText(r, maxPieces) {
  const n = Math.floor(r() * maxPieces);
  let s = '';
  for (let i = 0; i < n; i++) s += PIECES[Math.floor(r() * PIECES.length)];
  return s;
}

// Positions (1-based line and UTF-16 column) that do not fall inside a surrogate pair.
function positions(value) {
  const lines = value.split(/\r\n|\n/);
  const out = [];
  lines.forEach((line, i) => {
    for (let c = 0; c <= line.length; c++) {
      const low = c > 0 && c < line.length + 1 && line.charCodeAt(c - 1) >= 0xd800 && line.charCodeAt(c - 1) <= 0xdbff;
      const insidePair = c < line.length && line.charCodeAt(c) >= 0xdc00 && line.charCodeAt(c) <= 0xdfff;
      if (!low && !insidePair) out.push([i + 1, c + 1]);
    }
  });
  return out;
}

function makeCase(index, value) {
  const r = rng(0xc0de + index * 104729);
  const bom = r() < 0.3 ? '\uFEFF' : '';
  const text = bom + randomText(r, 12);
  return { name: `snapshot ${index}`, resource: `inmemory://snap/${index}`, text, r };
}

// The edits are chosen from the Rust side's value, which the harness checks against Monaco's at each step.
function makeEdits(r, value) {
  const edits = [];
  const steps = 1 + Math.floor(r() * 5);
  let current = value;
  for (let k = 0; k < steps; k++) {
    const pos = positions(current);
    const a = pos[Math.floor(r() * pos.length)];
    const b = pos[Math.floor(r() * pos.length)];
    const [s, e] = a[0] < b[0] || (a[0] === b[0] && a[1] <= b[1]) ? [a, b] : [b, a];
    const text = randomText(r, 4);
    edits.push({ range: [s[0], s[1], e[0], e[1]], text });
    // Apply the edit to the expected value, to choose the next position set from it.
    const lines = current.split(/\r\n|\n/);
    const offset = (p) => lines.slice(0, p[0] - 1).reduce((acc, l) => acc + l.length + 1, 0) + p[1] - 1;
    const so = offset(s);
    const eo = offset(e);
    current = current.slice(0, so) + text + current.slice(eo);
  }
  return edits;
}

function runRustCase(c, edits) {
  const reg = new RustacoModelRegistry();
  reg.createModel(c.resource, c.text, 'plaintext');
  const snapshot = (step) => {
    const value = reg.modelValue(c.resource);
    const chunks = [false, true].map((preserve) => Array.from(reg.createSnapshot(c.resource, preserve)));
    const nearest = [];
    for (let offset = 0; offset <= value.length; offset++) {
      try {
        nearest.push(reg.getNearestChunk(c.resource, offset));
      } catch (e) {
        nearest.push({ threw: true });
      }
    }
    return { step, value, chunks, nearest };
  };
  const results = [snapshot('initial')];
  for (const edit of edits) {
    reg.applyModelEdit(c.resource, ...edit.range, edit.text);
    results.push(snapshot('edit'));
  }
  reg.disposeModel(c.resource);
  return results;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/snapshot-page.html`);
    for (let index = 0; index < CASES; index++) {
      const base = makeCase(index, '');
      const edits = makeEdits(base.r, base.text.replace(/^\uFEFF/, ''));
      const c = { name: base.name, resource: base.resource, text: base.text, edits };
      const monaco = await page.evaluate((cc) => window.runSnapshotCase(cc), c);
      const rust = runRustCase(c, edits);
      for (let k = 0; k < monaco.length; k++) {
        compared++;
        const m = monaco[k];
        const r = rust[k];
        const problems = [];
        if (m.nearest.length !== r.nearest.length) problems.push(`nearest count ${m.nearest.length} vs ${r.nearest.length}`);
        else {
          for (let o = 0; o < m.nearest.length; o++) {
            if (JSON.stringify(m.nearest[o]) !== JSON.stringify(r.nearest[o])) {
              problems.push(`nearest(${o}) monaco=${JSON.stringify(m.nearest[o])} rustaco=${JSON.stringify(r.nearest[o])}`);
              break;
            }
          }
        }
        if (JSON.stringify(m.chunks) !== JSON.stringify(r.chunks)) problems.push(`chunks monaco=${JSON.stringify(m.chunks)} rustaco=${JSON.stringify(r.chunks)}`);
        if (problems.length) {
          failed++;
          if (failed <= 10) console.error(`${base.name} step ${k}: ${problems.join('; ')}\n  text ${JSON.stringify(c.text)} edits ${JSON.stringify(edits.slice(0, k))}`);
        }
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`${compared - failed} of ${compared} snapshot steps match Monaco`);
  process.exitCode = failed === 0 ? 0 : 1;
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
