// Search conformance: Monaco's findMatches, findNextMatch and findPreviousMatch (headless Chromium) against the
// Rustaco search (WASM, Node) on the same models, for a fixed-seed fuzz corpus. Exit 1 on any mismatch.
//
//   node tests/conformance/search-run.cjs [cases]     # default 400 cases
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { RustacoModelRegistry } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8776);
const CASES = Number(process.argv[2] || 400);
const SEPARATORS = '`~!@#$%^&*()-=+[{]}\\|;:\'",.<>/?';

// A seeded generator, so the corpus is the same on every run.
function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

const WORDS = ['foo', 'Foo', 'bar', 'fooBar', 'a.b', 'é', '😀', 'x', 'ab', 'o', '', '\t', ' ', '  ', 'foo_bar', 'ÉCOLE', 'straße', '日本'];
const PATTERNS = [
  { search: 'foo', isRegex: false }, { search: 'o', isRegex: false }, { search: 'é', isRegex: false },
  { search: '😀', isRegex: false }, { search: 'a.b', isRegex: false }, { search: 'FOO', isRegex: false },
  { search: 'foo\nbar', isRegex: false }, { search: '\n', isRegex: false }, { search: 'o\r', isRegex: false },
  { search: 'foo\\s+bar', isRegex: true }, { search: '\\bfoo\\b', isRegex: true }, { search: '[a-z]+', isRegex: true },
  { search: 'x*', isRegex: true }, { search: '(f)(o)?', isRegex: true }, { search: '^f', isRegex: true },
  { search: 'o$', isRegex: true }, { search: '\\n', isRegex: true }, { search: 'a\\W', isRegex: true },
  { search: '\\p{Lu}', isRegex: true }, { search: '(', isRegex: true }, { search: '[', isRegex: true },
  { search: '', isRegex: false }, { search: 'ß', isRegex: false }, { search: '.', isRegex: true },
];

function makeText(r) {
  const eol = r() < 0.3 ? '\r\n' : '\n';
  const lines = 1 + Math.floor(r() * 8);
  const out = [];
  for (let l = 0; l < lines; l++) {
    const n = Math.floor(r() * 7);
    let line = '';
    for (let w = 0; w < n; w++) line += WORDS[Math.floor(r() * WORDS.length)] + (r() < 0.5 ? ' ' : '');
    out.push(line);
  }
  return out.join(eol);
}

function makeCase(index) {
  const r = rng(0x5eed + index * 7919);
  const text = makeText(r);
  const lines = text.split(/\r\n|\n/);
  const pos = () => {
    const line = 1 + Math.floor(r() * lines.length);
    const column = 1 + Math.floor(r() * (lines[line - 1].length + 1));
    return { line, column };
  };
  const ops = [];
  const count = 2 + Math.floor(r() * 4);
  for (let k = 0; k < count; k++) {
    const p = PATTERNS[Math.floor(r() * PATTERNS.length)];
    const base = {
      search: p.search,
      isRegex: p.isRegex,
      matchCase: r() < 0.4,
      wordSeparators: r() < 0.35 ? SEPARATORS : null,
      capture: r() < 0.4,
    };
    const kind = r();
    if (kind < 0.5) {
      let scopes = null;
      if (r() < 0.3) {
        scopes = [];
        const n = 1 + Math.floor(r() * 2);
        for (let s = 0; s < n; s++) {
          const a = pos();
          const b = pos();
          const [st, en] = a.line < b.line || (a.line === b.line && a.column <= b.column) ? [a, b] : [b, a];
          scopes.push([st.line, st.column, en.line, en.column]);
        }
      }
      ops.push({ op: 'findMatches', ...base, scopes, limit: [1, 3, 999][Math.floor(r() * 3)] });
    } else {
      ops.push({ op: kind < 0.75 ? 'next' : 'previous', ...base, ...pos() });
    }
  }
  return { name: `fuzz ${index}`, resource: `inmemory://search/${index}`, text, ops };
}

// The Rust side of one case: the same operations on a model in the registry.
function runRustCase(c) {
  const reg = new RustacoModelRegistry();
  reg.createModel(c.resource, c.text, 'plaintext');
  const results = [];
  try {
    for (const op of c.ops) {
      const sep = op.wordSeparators ?? undefined;
      if (op.op === 'findMatches') {
        const scopes = op.scopes ? op.scopes.flat() : [];
        results.push(reg.findMatches(c.resource, op.search, op.isRegex, op.matchCase, sep, scopes, op.capture, op.limit));
      } else if (op.op === 'next') {
        results.push(reg.findNextMatch(c.resource, op.search, op.line, op.column, op.isRegex, op.matchCase, sep, op.capture));
      } else {
        results.push(reg.findPreviousMatch(c.resource, op.search, op.line, op.column, op.isRegex, op.matchCase, sep, op.capture));
      }
    }
  } finally {
    reg.disposeModel(c.resource);
  }
  return results;
}

async function main() {
  const cases = Array.from({ length: CASES }, (_, i) => makeCase(i));
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  const failingBy = new Map();
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/search-page.html`);
    for (const c of cases) {
      const monaco = await page.evaluate((cc) => window.runSearchCase(cc), c);
      const rust = runRustCase(c);
      for (let k = 0; k < c.ops.length; k++) {
        compared++;
        const m = JSON.stringify(monaco[k]);
        const r = JSON.stringify(rust[k] ?? null);
        if (m !== r) {
          failed++;
          const key = `${c.ops[k].op} ${JSON.stringify(c.ops[k].search)} regex=${c.ops[k].isRegex} eol=${c.text.includes('\r\n') ? 'CRLF' : 'LF'}`;
          failingBy.set(key, (failingBy.get(key) || 0) + 1);
          if (failed <= 10) {
            console.error(`${c.name} op ${k} ${JSON.stringify(c.ops[k])}\n  text ${JSON.stringify(c.text)}\n  monaco  ${m}\n  rustaco ${r}`);
          }
        }
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  for (const [key, n] of [...failingBy].sort((a, b) => b[1] - a[1])) console.error(`  ${n} mismatches: ${key}`);
  console.log(`${compared - failed} of ${compared} search operations match Monaco`);
  process.exitCode = failed === 0 ? 0 : 1;
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
