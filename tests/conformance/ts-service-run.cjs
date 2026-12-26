// Conformance of the Rust port of TypeScript's language service (crates/rustaco-ts-services) with the
// pinned typescriptServices.js that Monaco's TypeScript worker runs: the same file is given to both
// and each feature's result must be equal.
//
//   node tests/conformance/ts-service-run.cjs                       # report, exit 1 on any mismatch
//   node tests/conformance/ts-service-run.cjs --feature=syntactic --filter=snippet --show=5
//
// Requires: cargo, and the npm devDependency monaco-editor.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const readline = require('node:readline');
const { spawn, execFileSync } = require('node:child_process');
const { load } = require('../../scripts/ts-pinned.cjs');
const { libFiles, monacoFiles, compilerSource, snippets, mutations, hangsTypeScript } = require('./ts-parse-cases.cjs');

const ROOT = path.resolve(__dirname, '../..');
const option = (name, fallback) => {
  const arg = process.argv.find((a) => a.startsWith(`--${name}=`));
  return arg ? arg.slice(name.length + 3) : fallback;
};
const ONLY = option('feature', null);
const FILTER = option('filter', null);
const SHOW = Number(option('show', 10));
const MUTATIONS = Number(option('mutations', 6000));
const SEED = Number(option('seed', 20261226));

// The argument that names how the options tell modules from scripts (ts-service-dump.rs).
function modules(o) {
  if (o.moduleDetection) return o.moduleDetection === 3 ? 3 : 1;
  return o.jsx === 4 || o.jsx === 5 ? 4 : 2;
}

// `getScriptKind` of Monaco's worker.
function scriptKind(fileName) {
  const suffix = fileName.substr(fileName.lastIndexOf('.') + 1);
  return { ts: 3, tsx: 4, js: 1, jsx: 2 }[suffix] ?? 1;
}

/** A language service over one file, as Monaco's worker hosts it, without the lib files. */
function service(ts, file) {
  const options = { allowNonTsExtensions: true, allowJs: true, target: 99, noLib: true, ...file.options };
  return ts.createLanguageService({
    getCompilationSettings: () => options,
    getScriptFileNames: () => [file.fileName],
    getScriptVersion: () => '1',
    getScriptSnapshot: (name) => (name === file.fileName ? ts.ScriptSnapshot.fromString(file.source) : undefined),
    getScriptKind: () => scriptKind(file.fileName),
    getCurrentDirectory: () => '',
    getDefaultLibFileName: () => 'lib.d.ts',
    fileExists: (name) => name === file.fileName,
    readFile: (name) => (name === file.fileName ? file.source : undefined),
  });
}

function diagnostic(ts, d) {
  return [d.code, d.category, d.start, d.length, ts.flattenDiagnosticMessageText(d.messageText, '\n'), (d.relatedInformation ?? []).map((r) => diagnostic(ts, r))];
}

const FEATURES = {
  syntactic: {
    // Every hand-written source as itself and as JavaScript, which checks for TypeScript syntax.
    cases({ hand, libs, monaco, compiler, mutated }) {
      const asJs = (c, i) => ({ ...c, name: `${c.name} as js`, fileName: `/j${i}.${c.fileName.endsWith('x') ? 'jsx' : 'js'}` });
      const sets = [{}, { experimentalDecorators: true }, { target: 1 }, { moduleDetection: 3 }, { jsx: 4 }, { moduleDetection: 1 }];
      return [
        ...sets.flatMap((options, o) => [...hand, ...hand.map(asJs)].map((c) => ({ ...c, name: `${c.name} (options ${o})`, options }))),
        ...[...libs, ...libs.slice(0, 40).map(asJs), ...monaco, ...compiler, ...mutated, ...mutated.filter((c) => /\.tsx?$/.test(c.fileName)).map(asJs)].map((c, i) => ({
          ...c,
          options: sets[i % sets.length],
        })),
      ];
    },
    arguments: (c) => [scriptKind(c.fileName), c.options.target ?? 99, c.options.experimentalDecorators ? 1 : 0, modules(c.options)],
    expected: (ts, file) => service(ts, file).getSyntacticDiagnostics(file.fileName).map((d) => diagnostic(ts, d)),
  },
  navigation: {
    cases(sources) {
      return FEATURES.syntactic.cases(sources);
    },
    arguments: (c) => FEATURES.syntactic.arguments(c),
    expected: (ts, file) => service(ts, file).getNavigationTree(file.fileName),
  },
};

function firstDifference(expected, actual, at = '') {
  if (expected && actual && typeof expected === 'object' && typeof actual === 'object') {
    for (const key of new Set([...Object.keys(expected), ...Object.keys(actual)])) {
      if (JSON.stringify(expected[key]) !== JSON.stringify(actual[key])) return firstDifference(expected[key], actual[key], `${at}[${key}]`);
    }
  }
  return `${at}: ts=${JSON.stringify(expected)?.slice(0, 300)} rust=${JSON.stringify(actual)?.slice(0, 300)}`;
}

async function runFeature(ts, binary, name, feature, sources) {
  let cases = feature.cases(sources);
  if (FILTER) cases = cases.filter((c) => c.name.includes(FILTER));
  const hanging = cases.filter((c) => hangsTypeScript(c.source));
  cases = cases.filter((c) => !hangsTypeScript(c.source));

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ts-service-'));
  const files = new Map();
  const lines = cases.map((c) => {
    let file = files.get(c.source);
    if (!file) {
      file = path.join(dir, `${files.size}`);
      fs.writeFileSync(file, Buffer.from(c.source, 'utf16le'));
      files.set(c.source, file);
    }
    return `${name}\t${c.fileName}\t${file}\t${feature.arguments(c).join(',')}\n`;
  });

  let matched = 0;
  let skipped = 0;
  const failures = [];
  let next = 0;
  while (next < cases.length) {
    const manifest = path.join(dir, 'manifest');
    fs.writeFileSync(manifest, lines.slice(next).join(''));
    const child = spawn(binary, [manifest], { stdio: ['pipe', 'pipe', 'pipe'] });
    child.stdin.on('error', () => {});
    let stderr = '';
    child.stderr.on('data', (d) => (stderr = (stderr + d).slice(-2000)));
    const exit = new Promise((resolve) => child.on('close', (code, signal) => resolve(signal ?? code)));
    for await (const line of readline.createInterface({ input: child.stdout, crlfDelay: Infinity })) {
      if (line.startsWith('?')) {
        const [a, b] = JSON.parse(line.slice(1));
        child.stdin.write(`${ts.compareStringsCaseSensitiveUI(a, b)}\n`);
        continue;
      }
      const file = cases[next++];
      let expected;
      try {
        expected = feature.expected(ts, file);
      } catch (e) {
        skipped++;
        if (process.argv.includes('--skips')) console.log(`skipped ${file.name}: TypeScript itself threw: ${String(e.message).slice(0, 120)}`);
        continue;
      }
      const text = JSON.stringify(expected);
      if (text === line || text === JSON.stringify(JSON.parse(line))) matched++;
      else failures.push({ file, difference: firstDifference(JSON.parse(text), JSON.parse(line)) });
    }
    const status = await exit;
    if (status !== 0 && next < cases.length) {
      let tsThrows = false;
      try {
        feature.expected(ts, cases[next]);
      } catch {
        tsThrows = true;
      }
      if (tsThrows) skipped++;
      else failures.push({ file: cases[next], difference: `ts-service-dump stopped (${status}): ${stderr.trim().split('\n').slice(0, 3).join(' | ')}` });
      next++;
    }
  }
  fs.rmSync(dir, { recursive: true, force: true });

  for (const { file, difference } of failures.slice(0, SHOW)) {
    console.log(`MISMATCH ${name} ${file.name}\n  ${difference}`);
    if (file.source.length < 300) console.log(`  source: ${JSON.stringify(file.source)} options: ${JSON.stringify(file.options)}`);
  }
  if (failures.length > SHOW) console.log(`... and ${failures.length - SHOW} more`);
  console.log(`${matched} of ${cases.length - skipped} ${name} cases match TypeScript${skipped ? ` (${skipped} skipped: TypeScript itself throws)` : ''}${hanging.length ? ` (${hanging.length} left out: TypeScript never returns)` : ''}`);
  return failures.length;
}

async function main() {
  execFileSync('cargo', ['build', '--release', '-q', '-p', 'rustaco-ts-services', '--bin', 'ts-service-dump'], { cwd: ROOT, stdio: 'inherit' });
  const binary = path.join(process.env.CARGO_TARGET_DIR || path.join(ROOT, 'target'), 'release/ts-service-dump');
  const ts = await load();

  const libs = libFiles();
  const monaco = monacoFiles();
  const own = require('./ts-service-snippets.cjs').map(([ext, source], i) => ({ name: `service:${i}.${ext}`, fileName: `/v${i}.${ext}`, source }));
  const bind = require('./ts-bind-snippets.cjs').map(([ext, source], i) => ({ name: `bind:${i}.${ext}`, fileName: `/b${i}.${ext}`, source }));
  const hand = [...own, ...bind, ...snippets()];
  const samples = [...own, ...own, ...own, ...bind, ...snippets(), ...libs.slice(0, 20), ...monaco.slice(0, 2), ...monaco.filter((_, i) => i % 40 === 3)];
  const sources = { hand, libs, monaco, compiler: compilerSource(), mutated: mutations(samples, SEED, MUTATIONS) };

  let failed = 0;
  for (const [name, feature] of Object.entries(FEATURES)) {
    if (!ONLY || ONLY === name) failed += await runFeature(ts, binary, name, feature, sources);
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
