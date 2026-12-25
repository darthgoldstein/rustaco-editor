// Milestone 8 diff editor conformance: Monaco against Rustaco in
// separate pages (DOM structure/classes/text, line changes, events).
//
//   node tests/conformance/diff-run.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8812);

function firstDiff(a, b, at = '') {
  if (JSON.stringify(a) === JSON.stringify(b)) return null;
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) {
    return `${at}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`;
  }
  const keys = [...new Set([...Object.keys(a), ...Object.keys(b)])];
  for (const key of keys) {
    const diff = firstDiff(a[key], b[key], at ? `${at}.${key}` : key);
    if (diff) return diff;
  }
  return `${at}: monaco=${JSON.stringify(a).slice(0, 200)} rustaco=${JSON.stringify(b).slice(0, 200)}`;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  let total = 0;
  try {
    const pages = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = await browser.newPage({ viewport: { width: 1200, height: 800 }, deviceScaleFactor: 1 });
      page.on('pageerror', (e) => { failed++; console.error('page error:', side, e.message); });
      await page.goto(`http://localhost:${PORT}/tests/conformance/diff-page.html?side=${side}`);
      await page.waitForFunction(() => window.ready);
      pages[side] = page;
    }
    const caseNames = await pages.monaco.evaluate(() => window.caseNames);
    for (const name of caseNames) {
      total++;
      const results = {};
      for (const side of ['monaco', 'rustaco']) {
        results[side] = await pages[side].evaluate((n) => window.runCase(n), name);
      }
      const diff = firstDiff(results.monaco, results.rustaco);
      if (!diff) {
        console.log(`ok ${name}`);
      } else {
        failed++;
        console.log(`FAIL ${name}`);
        console.log(`  ${diff.slice(0, 1200)}`);
      }
    }
    // Rustaco-only extension: multi-file content (Monaco's standalone
    // wrapper cannot set models).
    total++;
    const multi = await pages.rustaco.evaluate(() => window.multiFileContent());
    const multiOk = multi.entries === 2
      && multi.diffEditors === 2
      && multi.lineChanges[0]?.length === 1
      && multi.lineChanges[1]?.length === 1
      && multi.placeholderVisible === false
      && multi.afterDisposeHtmlLength === 0;
    if (multiOk) {
      console.log('ok multiFileContent (rustaco extension)');
    } else {
      failed++;
      console.log('FAIL multiFileContent (rustaco extension)');
      console.log('  ' + JSON.stringify(multi).slice(0, 600));
    }
    console.log(`diff: ${total - failed} of ${total} cases match Monaco`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}
main();
