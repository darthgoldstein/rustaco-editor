// Model tokens conformance: Monaco models (headless Chromium) against the Rustaco model token store (WASM, Node).
// After every step, the Rust model's tokens for every line must equal monaco.editor.tokenize over the whole text,
// and the language-change events must match.
//
//   node tests/conformance/model-tokens-run.cjs     # exit 1 on any mismatch
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { RustacoModelRegistry } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));
const { modelTokenCases } = require('./model-tokens-cases.cjs');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8775);
const LANGUAGES = [
  ...JSON.parse(fs.readFileSync(path.join(ROOT, 'crates/rustaco-core/data/monarch-definitions.json'), 'utf8')).map((e) => e.id),
  'plaintext',
];

// The Rust side of one case: the same steps, on a model in the registry.
function runRustCase(c, resource) {
  const reg = new RustacoModelRegistry();
  reg.createModel(resource, c.text, c.language);
  const events = [];
  const snapshot = (step) => {
    const value = reg.modelValue(resource);
    const language = reg.modelLanguage(resource);
    const lineCount = value.split(/\r\n|\r|\n/).length;
    const lines = [];
    for (let n = 1; n <= lineCount; n++) lines.push(reg.modelLineTokens(resource, n));
    const evs = reg.takeRegistryEvents().filter((e) => e.kind === 'languageChanged').map((e) => ({ kind: 'languageChanged', uri: e.uri, oldLanguage: e.oldLanguage }));
    events.push(...evs);
    return { step, value, language, lines, events: evs };
  };
  const results = [snapshot('initial')];
  for (const step of c.steps) {
    try {
      if (step.type === 'setLanguage') reg.setModelLanguage(resource, step.language);
      else if (step.type === 'setValue') reg.setModelValue(resource, step.text);
      else if (step.type === 'edit') reg.applyModelEdit(resource, ...step.range, step.text);
    } catch (e) {
      results.push({ step: step.type, threw: true, message: String(e) });
      break;
    }
    results.push(snapshot(step.type));
  }
  reg.disposeModel(resource);
  return results;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/model-tokens-page.html`);
    await page.evaluate(([ids]) => window.warmUp(ids, 3), [LANGUAGES]);
    new RustacoModelRegistry().createModel('inmemory://json', '1', 'json');
    for (let index = 0; index < modelTokenCases.length; index++) {
      const c = { ...modelTokenCases[index], resource: `inmemory://tokens/${index}` };
      const monaco = await page.evaluate((cc) => window.runModelCase(cc), c);
      const rust = runRustCase(c, c.resource);
      for (let k = 0; k < Math.min(monaco.length, rust.length); k++) {
        compared++;
        const m = monaco[k];
        const r = rust[k];
        const problems = [];
        if (r.threw || m.lines.threw) {
          problems.push(`threw: monaco=${JSON.stringify(m.lines.threw ? m.lines.message : null)} rustaco=${r.threw ? r.message : null}`);
        } else {
          if (m.value !== r.value) problems.push(`value differs`);
          if (m.language !== r.language) problems.push(`language monaco=${m.language} rustaco=${r.language}`);
          if (JSON.stringify(m.events) !== JSON.stringify(r.events)) problems.push(`events monaco=${JSON.stringify(m.events)} rustaco=${JSON.stringify(r.events)}`);
          for (let line = 0; line < Math.max(m.lines.length, r.lines.length); line++) {
            if (JSON.stringify(m.lines[line]) !== JSON.stringify(r.lines[line])) {
              problems.push(`line ${line + 1}:\n    monaco  ${JSON.stringify(m.lines[line])}\n    rustaco ${JSON.stringify(r.lines[line])}`);
              break;
            }
          }
        }
        if (problems.length) {
          failed++;
          console.error(`${c.name} / step ${k} (${m.step}): ${problems.join('; ')}`);
        }
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`${compared - failed} of ${compared} model steps match Monaco`);
  process.exitCode = failed === 0 ? 0 : 1;
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
