// Milestone 8 minimap/overview conformance: DOM structure, canvas
// painting, slider, decorations, section headers.
//
//   node tests/conformance/minimap-run.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8799);

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  try {
    const pages = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = await browser.newPage({ viewport: { width: 800, height: 500 } });
      page.on('pageerror', (e) => console.error(`${side} page error:`, e.message));
      await page.goto(`http://localhost:${PORT}/tests/conformance/minimap-page.html?side=${side}`);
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
        console.log('  monaco:  ' + JSON.stringify(expected).slice(0, 500));
        console.log('  rustaco: ' + JSON.stringify(actual).slice(0, 500));
      }
    }
    console.log(`minimap: ${compared - failed} of ${compared} cases match Monaco`);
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
