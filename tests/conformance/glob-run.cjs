// Glob patterns of a document selector: `languages.score` on generated patterns and paths, in
// Monaco and in Ferroedit.
//
//   node tests/conformance/glob-run.cjs [count] [seed]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8807);

function cases(count, seed) {
  let state = seed;
  const below = (n) => {
    state = (state * 48271) % 2147483647;
    return state % n;
  };
  const pick = (list) => list[below(list.length)];
  const join = (list, max) => Array.from({ length: 1 + below(max) }, () => pick(list)).join('');
  const word = () => pick(['a', 'b', 'ab', 'a.ts', 'b.js', '.ts', 'x-y', 'A', 'a_b', 'é', '.']);
  const piece = () => pick(['a', 'b', '.ts', '.js', '*', '**', '?', '*', '.', '-', ' ', 'A',
    '{a,b}', '{*.ts,*.js}', '{a', '}', ',', '[ab]', '[!a]', '[^b]', '[a-c]', '[', ']', '\\', '+',
    '(', '|', '$', '^', 'é']);
  const segment = () => (below(4) === 0 ? '**' : Array.from({ length: 1 + below(3) }, piece).join(''));
  const pattern = () => {
    const kind = below(8);
    if (kind === 0) return `**/*${pick(['.ts', '.js', '.a-b', '.d.ts'])}`;
    if (kind === 1) return `**/${join([word(), '/'], 4)}`;
    if (kind === 2) return `{**/*.ts,**/${word()},${segment()}}`;
    if (kind === 3) return join(['a', 'b', '/', '.ts'], 5);
    const body = Array.from({ length: 1 + below(4) }, segment).join('/');
    return `${below(3) === 0 ? '/' : ''}${body}${below(8) === 0 ? '/' : ''}`;
  };
  const filePath = () => `/${Array.from({ length: 1 + below(4) }, () => join([word(), 'a', 'b'], 2)).join('/')}${below(10) === 0 ? '/' : ''}`;
  return Array.from({ length: count }, () => {
    const uri = filePath();
    // Half of the paths are built to be near the pattern.
    const glob = pattern();
    const near = `/${glob.replace(/\*\*/g, 'a/b').replace(/[*?]/g, 'a').replace(/\{([^,}]*)[^}]*\}/g, '$1').replace(/\[[!^]?(.)[^\]]*\]/g, '$1').replace(/^\//, '')}`;
    const relative = below(6) === 0;
    return {
      path: below(2) === 0 ? near : uri,
      pattern: relative ? { base: pick(['/a', '/A', '/a/b', '/', '/a/', '/a/../b']), pattern: glob } : glob,
    };
  });
}

async function main() {
  const count = Number(process.argv[2] || 60000);
  const seed = Number(process.argv[3] || 1);
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], { cwd: ROOT, stdio: 'ignore' });
  let failures = 0;
  let matched = 0;
  try {
    await serverReady(PORT);
    const browser = await chromium.launch({ args: ['--no-sandbox'] });
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/keys-page.html`);
    await page.evaluate(() => window.ready);
    const all = cases(count, seed);
    const found = await page.evaluate(async (list) => {
      const { monaco: ferroedit } = await import('../../web/ferroedit.js');
      const ask = (api, c) => {
        try {
          return api.languages.score({ pattern: c.pattern }, api.Uri.file(c.path), 'typescript');
        } catch (error) {
          return 'throws';
        }
      };
      let matched = 0;
      const differs = [];
      for (const c of list) {
        const monaco = ask(window.monaco, c);
        const ours = ask(ferroedit, c);
        if (monaco) matched++;
        if (monaco !== ours) differs.push({ ...c, monaco, ferroedit: ours });
      }
      return { matched, differs };
    }, all);
    matched = found.matched;
    failures = found.differs.length;
    for (const d of found.differs.slice(0, 25)) console.log(JSON.stringify(d));
    await browser.close();
  } finally {
    server.kill();
  }
  console.log(`${count} cases (${matched} match), ${failures} failing`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
