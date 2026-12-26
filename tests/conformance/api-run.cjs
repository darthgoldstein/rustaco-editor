// Compares the declarations of milestones 1 and 4 (docs/api-declarations.json) with Monaco's: whether they are there, the
// values of the enums, the number of arguments of the functions of `monaco.editor`, and the members of the classes and the models.
//
//   NODE_PATH=$(npm root -g) node tests/conformance/api-run.cjs

const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');

const ROOT = path.join(__dirname, '../..');
const TYPES = { '.js': 'text/javascript', '.html': 'text/html', '.css': 'text/css', '.wasm': 'application/wasm' };
const { declarations } = require('../../docs/api-declarations.json');
const { describeFull } = require('./api-full.cjs');

const server = http.createServer((request, response) => {
  fs.readFile(path.join(ROOT, decodeURIComponent(new URL(request.url, 'http://x').pathname)), (error, data) => {
    if (error) response.statusCode = 404;
    else response.setHeader('content-type', TYPES[path.extname(request.url.split('?')[0])] ?? 'application/octet-stream');
    response.end(data);
  });
});

/** Runs in the page. Returns a text for every declaration that exists when the program runs. */
function describe(list) {
  const { api } = window;
  const model = api.editor.createModel('text');
  const [match] = model.findMatches('t', false, false, false, null, false);
  const instances = { 'editor.ITextModel': model, 'editor.FindMatch': match, 'editor.TextModelResolvedOptions': model.getOptions() };
  const result = {};
  // Not the number of arguments: some methods of Monaco take more than their declarations have.
  const member = (of, name) => (of && name in of ? typeof of[name] : 'missing');
  for (const { path: name, kind, members } of list) {
    const value = name.split('.').reduce((at, part) => at?.[part], api);
    const instance = instances[name];
    if (kind === 'enum') {
      result[name] = JSON.stringify(value && Object.entries(value).sort());
    } else if (kind === 'function' || kind === 'class') {
      result[name] = typeof value;
      if (kind === 'function' && value) result[name] += `(${value.length})`;
    }
    if (kind !== 'class' && !instance) continue;
    for (const m of members?.split(' ') ?? []) {
      const isStatic = m.startsWith('static:');
      if (!isStatic && !instance && !(m in (value?.prototype ?? {}))) {
        // A field of an instance, or missing in both.
        result[`${name}.${m}`] = 'not in the prototype';
        continue;
      }
      if (isStatic) {
        result[`${name}.${m}`] = member(value, m.slice('static:'.length));
        continue;
      }
      if (instance) result[`${name}.${m}`] = member(instance, m);
      else result[`${name}.${m}`] = 'in the prototype';
    }
  }
  model.dispose();
  return result;
}

async function main() {
  await new Promise((resolve) => server.listen(0, resolve));
  const browser = await chromium.launch();
  try {
    const [monaco, rustaco] = await Promise.all(['monaco', 'rustaco'].map(async (side) => {
      const page = await browser.newPage();
      await page.goto(`http://localhost:${server.address().port}/tests/conformance/model-page.html?side=${side}`);
      await page.waitForFunction(() => window.runCase);
      return page.evaluate(describe, declarations.filter((d) => d.owner === 1 || d.owner === 4));
    }));
    const known = new Set(declarations.filter((d) => [1, 4].includes(d.owner) && d.status !== 'ported').map((d) => d.path));
    let same = 0;
    let open = 0;
    for (const [name, value] of Object.entries(monaco)) {
      if (rustaco[name] === value) same++;
      else if ([...known].some((k) => name === k || name.startsWith(`${k}.`))) open++;
      else {
        process.exitCode = 1;
        console.log(`differs: ${name}\n  monaco:  ${value}\n  rustaco: ${rustaco[name]}`);
      }
    }
    console.log(`api: ${same}/${Object.keys(monaco).length} declarations and members match, ${open} of those that are not ported yet differ`);
    // The full-API audit (milestone 9): the remaining declarations
    // exercised against the oracle, compared key by key.
    const full = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = await browser.newPage();
      await page.addInitScript(() => {
        window.MonacoEnvironment = { globalAPI: true };
      });
      await page.goto(`http://localhost:${server.address().port}/tests/conformance/model-page.html?side=${side}`);
      await page.waitForFunction(() => window.runCase);
      full[side] = await page.evaluate(describeFull);
      await page.close();
    }
    // Recorded divergences that are not declaration shapes: the
    // minimap width inside layout info, and event counts that depend
    // on internal batching.
    const knownFull = new Set(['eventCounts']);
    const canonical = (v) => JSON.stringify(v, (key, value) => (
      value && typeof value === 'object' && !Array.isArray(value)
        ? Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)))
        : value));
    let fullSame = 0;
    for (const name of Object.keys(full.monaco)) {
      const a = canonical(full.monaco[name]);
      const b = canonical(full.rustaco[name]);
      if (a === b) fullSame++;
      else if (knownFull.has(name)) {
        console.log(`known difference: ${name}`);
      } else {
        process.exitCode = 1;
        console.log(`full differs: ${name}\n  monaco:  ${a}\n  rustaco: ${b}`);
      }
    }
    console.log(`api full: ${fullSame}/${Object.keys(full.monaco).length} audit cases match`);
  } finally {
    await browser.close();
    server.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
