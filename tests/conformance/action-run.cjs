// Editor action conformance runner: Monaco (headless Chromium, real editor) against Rustaco (WASM, Node).
//
//   node tests/conformance/action-run.cjs              # exit 1 on any mismatch
//   node tests/conformance/action-run.cjs --filter=hand
//   ACTION_COUNT=5000 ACTION_SEED=7 node tests/conformance/action-run.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { shard } = require('./shard.cjs');
const { cases: allCases, LANGUAGES } = require('./action-cases.cjs');
const { runActionCase: runRustaco } = require('./action-side.cjs');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8778);
const filterArg = process.argv.find((a) => a.startsWith('--filter='));
const filter = filterArg ? filterArg.slice('--filter='.length) : null;

const label = (s) => s.id ?? (s.do === 'type' ? s.text : [s.do, s.text ?? s.selections ?? s.options ?? s.language]);

async function main() {
  const selected = shard(allCases.filter((c) => !filter || c.name.includes(filter) || c.language === filter));
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  try {
    const page = await browser.newPage();
    const messages = [];
    page.on('console', (m) => { if (m.text().startsWith('error: ')) messages.push(m.text()); });
    await page.goto(`http://localhost:${PORT}/tests/conformance/action-page.html`);
    await page.evaluate((ids) => window.warmUp(ids), LANGUAGES);
    // JSON inside another language has tokens once a JSON model was used, as in the warmed-up page.
    runRustaco({ initial: '1', modelOptions: {}, language: 'json', options: {}, selections: [[1, 1, 1, 1]], steps: [{ do: 'type', text: '1' }] });
    selected.forEach((c, i) => { c.resource = `inmemory://action/${i}`; });
    for (const c of selected) {
      const { steps: monaco, language } = await page.evaluate((cc) => window.runActionCase(cc), c);
      if (language !== c.language) throw new Error(`${c.language} is not a registered language`);
      const rustaco = runRustaco(c);
      const at = monaco.findIndex((m, i) => JSON.stringify(m) !== JSON.stringify(rustaco[i]));
      const errors = messages.splice(0);
      if (at < 0) continue;
      failed++;
      const before = at ? monaco[at - 1] : { value: c.initial, selections: c.selections };
      console.log(`FAIL ${c.name} (${c.language}, ${JSON.stringify(c.options)} ${JSON.stringify(c.modelOptions)})`
        + `\n  steps so far: ${JSON.stringify(c.steps.slice(0, at).map(label))}`
        + `\n  before:  ${JSON.stringify(before.value)} ${JSON.stringify(before.selections)}`
        + `\n  step:    ${JSON.stringify(label(c.steps[at]))}`
        + `\n  monaco:  ${JSON.stringify(monaco[at])}\n  rustaco: ${JSON.stringify(rustaco[at])}${errors.length ? `\n  errors: ${JSON.stringify(errors)}` : ''}`);
    }
    console.log(`${selected.length - failed} of ${selected.length} action cases match Monaco`);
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
