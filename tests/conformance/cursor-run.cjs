// Cursor conformance runner: Monaco (headless Chromium, real editor) against Rustaco (WASM, Node).
//
//   node tests/conformance/cursor-run.cjs              # exit 1 on any mismatch
//   node tests/conformance/cursor-run.cjs --filter=left
//
// Requires scripts/build-wasm.sh (target/pkg-node) and the monaco-editor devDependency.
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { cursorCases, randomCursorCases, randomSegmenterCases } = require('./cursor-cases.cjs');
const { runCursorCase: runRustaco } = require('./cursor-side.cjs');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8773);
const CURSOR_SEED = Number(process.env.CURSOR_SEED || 20240701);
const CURSOR_COUNT = Number(process.env.CURSOR_COUNT || 400);
const filterArg = process.argv.find((a) => a.startsWith('--filter='));
const filter = filterArg ? filterArg.slice('--filter='.length) : null;

const cases = [...cursorCases, ...randomCursorCases(CURSOR_SEED, CURSOR_COUNT),
  ...randomSegmenterCases(CURSOR_SEED, Math.ceil(CURSOR_COUNT / 2))];

async function main() {
  const selected = cases.filter((c) => !filter || c.name.includes(filter));
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/cursor-page.html`);
    for (const c of selected) {
      c.resource = `inmemory://cursor/${cases.indexOf(c)}`;
      const monaco = await page.evaluate((cc) => window.runCursorCase(cc), c);
      const rustaco = runRustaco(c);
      const problems = [];
      if (JSON.stringify(monaco.initial) !== JSON.stringify(rustaco.initial)) {
        problems.push(`initial: monaco=${JSON.stringify(monaco.initial)} rustaco=${JSON.stringify(rustaco.initial)}`);
      }
      if (monaco.willDispose !== rustaco.willDispose) {
        problems.push(`willDispose: monaco=${monaco.willDispose} rustaco=${rustaco.willDispose}`);
      }
      for (let i = 0; i < monaco.steps.length; i++) {
        const a = monaco.steps[i];
        const b = rustaco.steps[i];
        const same = JSON.stringify(a.selections) === JSON.stringify(b.selections) && a.threw === b.threw
          && a.value === b.value && JSON.stringify(a.attachEvents) === JSON.stringify(b.attachEvents) && a.attached === b.attached
          && JSON.stringify(a.copy) === JSON.stringify(b.copy)
          && JSON.stringify(a.modelChanges) === JSON.stringify(b.modelChanges);
        if (!same) {
          const what = a.value !== b.value ? `value: monaco=${JSON.stringify(a.value)} rustaco=${JSON.stringify(b.value)}` : '';
          if (JSON.stringify(a.copy) !== JSON.stringify(b.copy)) problems.push(`copy: monaco=${JSON.stringify(a.copy)} rustaco=${JSON.stringify(b.copy)}`);
          problems.push(`step ${i + 1} (${a.step}): monaco=${JSON.stringify(a.selections)} rustaco=${JSON.stringify(b.selections)} ${what}${a.threw || b.threw ? ` threw monaco=${a.threw} rustaco=${b.threw}` : ''}`);
          break;
        }
      }
      if (problems.length) {
        failed++;
        console.log(`FAIL ${c.name}\n  doc: ${JSON.stringify(c.initial)}\n  ${problems.join('\n  ')}`);
        if (process.env.SHOW_CASE) console.log(JSON.stringify(c));
      } else if (process.env.VERBOSE) {
        console.log(`pass ${c.name}`);
      }
    }
    console.log(`${selected.length - failed} of ${selected.length} cursor cases match`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(2);
});
