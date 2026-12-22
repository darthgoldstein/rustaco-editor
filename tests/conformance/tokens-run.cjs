// Tokens conformance runner: monaco.editor.tokenize (headless Chromium, real Monaco) against the Rustaco Monarch
// port (WASM, Node). Every Monarch language is tokenized over each corpus file, line by line: once before there is a
// JSON model, when Monaco has no JSON tokenizer yet, and once with one.
//
//   node tests/conformance/tokens-run.cjs              # exit 1 on any mismatch
//   node tests/conformance/tokens-run.cjs --filter=html
//
// Requires scripts/build-wasm.sh (target/pkg-node) and the monaco-editor devDependency.
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { shard } = require('./shard.cjs');
const { monarchTokenize, RustacoModelRegistry } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8774);
const MAX_LINES = 300;
const filterArg = process.argv.find((a) => a.startsWith('--filter='));
const filter = filterArg ? filterArg.slice('--filter='.length) : null;

// Real text in several syntaxes, all from this repository or its dependencies.
const CORPUS = [
  'node_modules/monaco-editor/esm/vs/editor/common/core/position.js',
  'node_modules/monaco-editor/esm/vs/editor/standalone/browser/standalone-tokens.css',
  'tests/conformance/cursor-page.html',
  'tests/conformance/tokens-page.html',
  'docs/PORT_PLAN.md',
  'crates/rustaco-core/src/monarch.rs',
  'Cargo.toml',
  'scripts/build-wasm.sh',
  'scripts/gen-monarch-definitions.cjs',
  'node_modules/monaco-editor/package.json',
  'node_modules/monaco-editor/esm/vs/editor/editor.api.d.ts',
];

const LANGUAGES = [
  ...JSON.parse(fs.readFileSync(path.join(ROOT, 'crates/rustaco-core/data/monarch-definitions.json'), 'utf8')).map((e) => e.id),
  'plaintext',
];

const samples = CORPUS.map((f) => ({
  file: f,
  text: fs.readFileSync(path.join(ROOT, f), 'utf8').split(/\r\n|\r|\n/).slice(0, MAX_LINES).join('\n'),
}));

// The same shape as monaco's Token objects: offset, type, language.
const normalizeTokens = (lines) => lines.map((line) => line.map((t) => ({ offset: t.offset, type: t.type, language: t.language })));

async function main() {
  const selectedLanguages = shard(LANGUAGES.filter((id) => !filter || id.includes(filter)));
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/tokens-page.html`);
    await page.evaluate(([ids]) => window.warmUp(ids, 3), [LANGUAGES]);
    for (const jsonModel of [false, true]) {
      if (jsonModel) {
        await page.evaluate(() => window.createJsonModel());
        new RustacoModelRegistry().createModel('inmemory://json', '1', 'json');
      }
      for (const languageId of selectedLanguages) {
        for (const sample of samples) {
          const monaco = await page.evaluate(([id, text]) => window.tokenizeCase(id, text), [languageId, sample.text]);
          compared++;
          let rustaco;
          try {
            rustaco = { lines: normalizeTokens(monarchTokenize(languageId, sample.text)) };
          } catch (e) {
            rustaco = { threw: true, message: String(e && e.message !== undefined ? e.message : e) };
          }
          if (monaco.threw || rustaco.threw) {
            if (monaco.threw !== rustaco.threw) {
              failed++;
              console.error(`${languageId} ${sample.file}: threw monaco=${monaco.threw ? monaco.message : 'no'} rustaco=${rustaco.threw ? rustaco.message : 'no'}`);
            }
            continue;
          }
          const a = JSON.stringify(monaco.lines);
          const b = JSON.stringify(rustaco.lines);
          if (a !== b) {
            failed++;
            if (failed <= 10) {
              const mLines = monaco.lines;
              const rLines = rustaco.lines;
              let line = 0;
              while (line < Math.max(mLines.length, rLines.length) && JSON.stringify(mLines[line]) === JSON.stringify(rLines[line])) line++;
              console.error(`${languageId} ${sample.file} line ${line + 1}:\n  monaco  ${JSON.stringify(mLines[line])}\n  rustaco ${JSON.stringify(rLines[line])}`);
            }
          }
        }
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`${compared - failed} of ${compared} tokenizations match Monaco`);
  process.exitCode = failed === 0 ? 0 : 1;
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
