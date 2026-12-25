// Milestone 7 language registration/configuration conformance:
// scripted cases against Monaco, traces compared.
//
//   node tests/conformance/languages-run.cjs [filter]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8361);

function diff(a, b, at = '') {
  const out = [];
  if (JSON.stringify(a) === JSON.stringify(b)) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      out.push(...diff(a[key], b[key], at ? `${at}.${key}` : key));
    }
    return out;
  }
  out.push(`${at}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
  return out;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  const filter = process.argv[2] ?? '';
  let failures = 0;
  let ran = 0;
  try {
    await serverReady(PORT);
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/languages-page.html`);
    await page.evaluate(() => window.ready);
    const names = await page.evaluate(() => window.caseNames);
    for (const name of names) {
      if (filter && !name.includes(filter)) continue;
      ran++;
      const monaco = await page.evaluate((n) => window.runCase('monaco', n), name);
      const rustaco = await page.evaluate((n) => window.runCase('rustaco', n), name);
      const diffs = diff(monaco, rustaco);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${name}`);
        for (const d of diffs.slice(0, 16)) console.log(' ', d.slice(0, 500));
      } else {
        console.log(`ok ${name}`);
      }
    }
    await browser.close();
  } finally {
    server.kill();
  }
  console.log(`${ran} cases, ${failures} failing`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
