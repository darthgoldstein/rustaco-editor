// Milestone 8 workers conformance: pinned language workers and
// createWebWorker, Monaco against Rustaco in separate pages.
//
//   node tests/conformance/workers-run.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8796);

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  try {
    const pages = {};
    const context = await browser.newContext({
      permissions: ['clipboard-read', 'clipboard-write'],
    });
    for (const side of ['monaco', 'rustaco']) {
      const page = await context.newPage();
      page.on('pageerror', (e) => console.error(`${side} page error:`, e.message, (e.stack || '').slice(0, 300)));
      page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') console.error(`${side} console:`, m.text().slice(0,300)); });
      await page.goto(`http://localhost:${PORT}/tests/conformance/workers-page.html?side=${side}`);
      await page.waitForFunction(() => window.run, null, { timeout: 30000 });
      pages[side] = await page.evaluate(() => window.run());
      await page.close();
    }
    const rustaco = new Map(pages.rustaco);
    for (const [name, expected] of pages.monaco) {
      compared++;
      const actual = rustaco.get(name);
      if (JSON.stringify(actual) === JSON.stringify(expected)) {
        console.log(`ok ${name}`);
      } else {
        failed++;
        console.log(`FAIL ${name}`);
        console.log('  monaco:  ' + JSON.stringify(expected).slice(0, 800));
        console.log('  rustaco: ' + JSON.stringify(actual).slice(0, 800));
      }
    }
    console.log(`workers: ${compared - failed} of ${compared} cases match Monaco`);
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
