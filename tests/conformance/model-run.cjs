// Compares the model API with Monaco's: every case of model-cases.js runs in a page with Monaco and in one with Rustaco,
// and both have to log the same results and events.
//
//   NODE_PATH=$(npm root -g) node tests/conformance/model-run.cjs [part of a case name] [--show]
//
// `--show` prints the whole logs. `MODEL_SEED` gives other random cases: the first seed, and `MODEL_COUNT` their number.

const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');

const ROOT = path.join(__dirname, '../..');
const TYPES = { '.js': 'text/javascript', '.html': 'text/html', '.css': 'text/css', '.wasm': 'application/wasm' };
const args = process.argv.slice(2);
const show = args.includes('--show');
const wanted = args.find((a) => !a.startsWith('--')) ?? '';

const server = http.createServer((request, response) => {
  const file = path.join(ROOT, decodeURIComponent(new URL(request.url, 'http://x').pathname));
  fs.readFile(file, (error, data) => {
    if (error) {
      response.statusCode = 404;
      response.end();
      return;
    }
    response.setHeader('content-type', TYPES[path.extname(file)] ?? 'application/octet-stream');
    response.end(data);
  });
});

async function main() {
  await new Promise((resolve) => server.listen(0, resolve));
  const browser = await chromium.launch();
  try {
    const { MODEL_SEED, MODEL_COUNT } = process.env;
    const random = MODEL_SEED === undefined ? '' : `&seed=${MODEL_SEED}&count=${MODEL_COUNT ?? 24}`;
    const open = async (side) => {
      const page = await browser.newPage();
      page.on('pageerror', (e) => { if (show) console.error(`${side}: ${e.message}`); });
      await page.goto(`http://localhost:${server.address().port}/tests/conformance/model-page.html?side=${side}${random}`);
      await page.waitForFunction(() => window.runCase);
      return page;
    };
    const [monaco, rustaco] = await Promise.all([open('monaco'), open('rustaco')]);
    const names = await monaco.evaluate(() => window.caseNames);
    let same = 0;
    let total = 0;
    let failures = 0;
    for (let i = 0; i < names.length; i++) {
      // The random cases do not depend on the ones before them. The others may, by the numbers of the models.
      if (wanted.startsWith('random') && !names[i].startsWith(wanted)) continue;
      const [a, b] = await Promise.all([monaco, rustaco].map((page) => page.evaluate((n) => window.runCase(n), i)));
      if (!names[i].includes(wanted)) continue;
      if (names[i].startsWith('random') && a.some((l) => l.includes('Invalid array length'))) {
        console.log(`not compared, because Monaco's bracket parser fails: ${names[i]}`);
        failures++;
        continue;
      }
      total++;
      if (JSON.stringify(a) === JSON.stringify(b)) {
        same++;
        if (show) console.log(`ok ${names[i]}\n  ${a.join('\n  ')}`);
        continue;
      }
      console.log(`differs: ${names[i]}`);
      if (show) {
        console.log(JSON.stringify({ monaco: a, rustaco: b }));
        continue;
      }
      let shown = 0;
      for (let line = 0; line < Math.max(a.length, b.length) && shown < 4; line++) {
        if (a[line] === b[line]) continue;
        shown++;
        console.log(`  line ${line}\n    monaco:  ${(a[line] ?? '<end>').slice(0, 700)}\n    rustaco: ${(b[line] ?? '<end>').slice(0, 700)}`);
      }
    }
    console.log(`model: ${same}/${total} cases match`);
    if (same !== total || total + failures === 0) process.exitCode = 1;
  } finally {
    await browser.close();
    server.close();
  }
}

main();
