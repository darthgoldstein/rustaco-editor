// Enter conformance runner: Monaco (headless Chromium, real editor) against Rustaco (WASM, Node).
//
//   node tests/conformance/enter-run.cjs              # exit 1 on any mismatch
//   node tests/conformance/enter-run.cjs --filter=css
//   ENTER_COUNT=1000 node tests/conformance/enter-run.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { shard } = require('./shard.cjs');
const { cases: allCases, LANGUAGES } = require('./enter-cases.cjs');
const { runEnterCase: runRustaco } = require('./enter-side.cjs');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8776);
const filterArg = process.argv.find((a) => a.startsWith('--filter='));
const filter = filterArg ? filterArg.slice('--filter='.length) : null;

async function main() {
  const selected = shard(allCases.filter((c) => !filter || c.name.includes(filter)));
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/enter-page.html`);
    await page.evaluate((ids) => window.warmUp(ids), LANGUAGES);
    selected.forEach((c, i) => { c.resource = `inmemory://enter/${i}`; });
    for (const c of selected) {
      const monaco = await page.evaluate((cc) => window.runEnterCase(cc), c);
      const rustaco = runRustaco(c);
      const same = monaco.value === rustaco.value && monaco.threw === rustaco.threw
        && JSON.stringify(monaco.selections) === JSON.stringify(rustaco.selections);
      if (!same) {
        failed++;
        console.log(`FAIL ${c.name} (${c.language}, autoIndent ${c.autoIndent})\n  doc: ${JSON.stringify(c.initial)} selections ${JSON.stringify(c.selections)}`
          + `\n  monaco:  ${JSON.stringify(monaco.value)} ${JSON.stringify(monaco.selections)}${monaco.threw ? ' threw' : ''}`
          + `\n  rustaco: ${JSON.stringify(rustaco.value)} ${JSON.stringify(rustaco.selections)}${rustaco.threw ? ' threw: ' + rustaco.error : ''}`);
      }
    }
    console.log(`${selected.length - failed} of ${selected.length} Enter cases match Monaco`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
