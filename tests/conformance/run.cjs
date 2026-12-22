// Conformance runner: runs every case through Monaco (headless Chromium) and Rustaco (WASM, Node),
// then compares the recorded results field by field.
//
//   node tests/conformance/run.cjs            # report, exit 1 on any mismatch
//   node tests/conformance/run.cjs --filter=undo
//
// Requires: scripts/build-wasm.sh (for target/pkg-node) and the npm devDependency monaco-editor.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { cases: fixedCases, randomCases } = require('./cases.cjs');

const RANDOM_SEED = 20240601;
const RANDOM_COUNT = 300;
const cases = [...fixedCases, ...randomCases(RANDOM_SEED, RANDOM_COUNT)];
const { runCase: runRustaco } = require('./rustaco-side.cjs');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8772);
const filterArg = process.argv.find((a) => a.startsWith('--filter='));
const filter = filterArg ? filterArg.slice('--filter='.length) : null;

const KEYS = ['threw', 'changes', 'state'];

function diffKeys(a, b) {
  return KEYS.filter((k) => JSON.stringify(a[k]) !== JSON.stringify(b[k]));
}

function describeStateDiff(a, b) {
  const out = [];
  for (const k of ['value', 'eol', 'lineCount', 'lines', 'offsets', 'positions', 'ranges', 'decorations', 'query', 'markers', 'events', 'options', 'modelOptions', 'registry']) {
    const x = a[k];
    const y = b[k];
    if (JSON.stringify(x) === JSON.stringify(y)) continue;
    if (Array.isArray(x) && Array.isArray(y) && x.length === y.length) {
      const bad = [];
      x.forEach((item, i) => {
        if (JSON.stringify(item) !== JSON.stringify(y[i])) bad.push(i);
      });
      const sample = bad.slice(0, 3).map((i) => `#${i}: monaco=${JSON.stringify(x[i])} rustaco=${JSON.stringify(y[i])}`);
      out.push(`${k}: ${bad.length}/${x.length} entries differ; ${sample.join(' | ')}`);
    } else {
      out.push(`${k}: monaco=${JSON.stringify(x).slice(0, 200)} rustaco=${JSON.stringify(y).slice(0, 200)}`);
    }
  }
  return out;
}

async function main() {
  const selected = cases.filter((c) => !filter || c.name.includes(filter));
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let unexpected = 0;
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/monaco.html`);
    // Each case has its own resource, so the global marker service of the page cannot mix cases.
    selected.forEach((c, i) => { c.resource = `inmemory://test/${i}`; });
    for (const c of selected) {
      const monaco = await page.evaluate((cc) => window.runCase(cc), c);
      const rustaco = runRustaco(c);
      const problems = [];
      if (JSON.stringify(monaco.initial) !== JSON.stringify(rustaco.initial)) {
        problems.push({ at: 'initial', detail: describeStateDiff(monaco.initial, rustaco.initial) });
      }
      for (let i = 0; i < monaco.steps.length; i++) {
        const a = monaco.steps[i];
        const b = rustaco.steps[i];
        const keys = diffKeys(a, b);
        if (keys.length) {
          const detail = [];
          if (keys.includes('threw')) detail.push(`threw: monaco=${a.threw} rustaco=${b.threw}`);
          if (keys.includes('changes')) {
            detail.push(`changes: monaco=${JSON.stringify(a.changes)} rustaco=${JSON.stringify(b.changes)}`);
          }
          if (keys.includes('state')) detail.push(...describeStateDiff(a.state, b.state));
          problems.push({ at: `step ${i + 1} (${a.step})`, detail });
        }
      }
      if (!problems.length) {
        console.log(`pass ${c.name}`);
        continue;
      }
      unexpected++;
      console.log(`FAIL ${c.name}`);
      if (process.env.SHOW_CASE) console.log(`  case ${JSON.stringify(c)}`);
      for (const p of problems) {
        console.log(`  at ${p.at}`);
        for (const line of p.detail) console.log(`    ${line}`);
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`\n${selected.length - unexpected} of ${selected.length} cases match`);
  process.exitCode = unexpected ? 1 : 0;
}

main().catch((e) => {
  console.error(e);
  process.exit(2);
});
