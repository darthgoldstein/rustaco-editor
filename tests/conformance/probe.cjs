const { spawn } = require('node:child_process'); const { chromium } = require('playwright'); const path = require('path');
const { runActionCase } = require('./action-side.cjs');
const { serverReady } = require('./server.cjs');
(async () => {
  const server = spawn('python3', ['-m', 'http.server', '8779', '--directory', path.resolve(__dirname, '../..')], { stdio: 'ignore' });
  await serverReady(8779);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  try {
    const page = await browser.newPage();
    page.on('console', (m) => { if (m.text().startsWith('error: ')) console.log(m.text().slice(0, 300)); });
    await page.goto('http://localhost:8779/tests/conformance/action-page.html');
    const list = require(process.argv[2]);
    await page.evaluate((ids) => window.warmUp(ids), [...new Set(list.map((c) => c.language))]);
    for (const [i, c] of list.entries()) {
      c.options = { ...require('./type-cases.cjs').DEFAULTS, ...c.options }; c.modelOptions = c.modelOptions || { tabSize: 4, indentSize: 4, insertSpaces: true }; c.resource = 'inmemory://probe/' + i;
      const m = (await page.evaluate((cc) => window.runActionCase(cc), c)).steps; const r = runActionCase(c);
      console.log(JSON.stringify(c.initial), JSON.stringify(c.steps));
      m.forEach((s, k) => console.log(JSON.stringify(s) === JSON.stringify(r[k]) ? '  same ' : '  DIFF ', JSON.stringify(s), JSON.stringify(s) === JSON.stringify(r[k]) ? '' : '\n        ' + JSON.stringify(r[k])));
    }
  } finally { await browser.close(); server.kill(); }
})();
