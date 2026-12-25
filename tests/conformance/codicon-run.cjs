// Milestone 8 codicon conformance: every generated `.codicon-*:before`
// rule, the :root icon variables and the loaded pinned font, Monaco against
// Rustaco in separate pages (so Monaco's stylesheet cannot mask Rustaco's).
//
//   node tests/conformance/codicon-run.cjs
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8794);
const css = fs.readFileSync(path.join(ROOT, 'crates/rustaco-wasm/css/codicons.css'), 'utf8');
const ids = [...css.matchAll(/^\.codicon-([a-z0-9-]+):before/gm)].map((m) => m[1]);

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  try {
    const measured = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = await browser.newPage({ viewport: { width: 700, height: 500 }, deviceScaleFactor: 1 });
      page.on('pageerror', (e) => { failed++; console.error('page error:', side, e.message); });
      await page.goto(`http://localhost:${PORT}/tests/conformance/codicon-page.html?side=${side}`);
      await page.waitForFunction(() => window.measure);
      measured[side] = await page.evaluate((iconIds) => window.measure(iconIds), ids);
      await page.close();
    }
    const problems = [];
    if (measured.monaco.__fontLoaded !== measured.rustaco.__fontLoaded) {
      problems.push(`font loaded: monaco=${measured.monaco.__fontLoaded} rustaco=${measured.rustaco.__fontLoaded}`);
    }
    for (const id of ids) {
      if (JSON.stringify(measured.monaco[id]) !== JSON.stringify(measured.rustaco[id])) {
        problems.push(`${id}: monaco=${JSON.stringify(measured.monaco[id])} rustaco=${JSON.stringify(measured.rustaco[id])}`);
      }
    }
    if (problems.length) {
      failed++;
      console.log(`FAIL codicons (${problems.length} differences)`);
      for (const problem of problems.slice(0, 20)) console.log('  ' + problem);
    } else {
      console.log(`ok codicons (${ids.length} icons, font loaded both sides)`);
    }
    console.log(`codicon: ${failed ? 0 : 1} of 1 cases match Monaco (${ids.length} icons)`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}
main();
