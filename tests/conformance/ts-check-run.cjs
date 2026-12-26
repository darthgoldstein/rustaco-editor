// Conformance of the Rust port of TypeScript's checker (crates/rustaco-ts-checker) with the pinned
// typescriptServices.js that Monaco's TypeScript worker runs: the same files and options are given
// to a language service that hosts them as the worker does, and to the port.
//
//   node tests/conformance/ts-check-run.cjs                        # report, exit 1 on any mismatch
//   node tests/conformance/ts-check-run.cjs --feature=files --filter=imports --show=5
//   node tests/conformance/ts-check-run.cjs --feature=diagnostics --show=0  # only the counts
//
// Requires: cargo.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const readline = require('node:readline');
const { spawn, execFileSync } = require('node:child_process');
const { load } = require('../../scripts/ts-pinned.cjs');
const { libFiles } = require('./ts-parse-cases.cjs');

const ROOT = path.resolve(__dirname, '../..');
const option = (name, fallback) => {
  const arg = process.argv.find((a) => a.startsWith(`--${name}=`));
  return arg ? arg.slice(name.length + 3) : fallback;
};
const ONLY = option('feature', null);
const FILTER = option('filter', null);
const SHOW = Number(option('show', 10));

const LIBS = Object.fromEntries(libFiles().map((f) => [f.fileName.slice(1), f.source]));

// `getDefaultLibFileName` of Monaco's worker.
function defaultLib(options) {
  switch (options.target) {
    case 99:
      if ('lib.esnext.full.d.ts' in LIBS) return 'lib.esnext.full.d.ts';
    // falls through
    default: {
      const es = `lib.es${2013 + (options.target || 99)}.full.d.ts`;
      return es in LIBS ? es : 'lib.es6.d.ts';
    }
    case 1:
    case 0:
      return 'lib.d.ts';
  }
}

function service(ts, c) {
  const options = { allowNonTsExtensions: true, target: 99, ...c.options };
  const files = new Map(c.files);
  const text = (name) => files.get(name) ?? (name in LIBS ? LIBS[name] : LIBS[`lib.${name}.d.ts`]);
  return ts.createLanguageService({
    getCompilationSettings: () => options,
    getScriptFileNames: () => c.files.map(([name]) => name),
    getScriptVersion: () => '1',
    getScriptSnapshot: (name) => (text(name) === undefined ? undefined : ts.ScriptSnapshot.fromString(text(name))),
    getScriptKind: (name) => ({ ts: 3, tsx: 4, js: 1, jsx: 2 })[name.slice(name.lastIndexOf('.') + 1)] ?? (options.allowJs ? 1 : 3),
    getCurrentDirectory: () => '',
    getDefaultLibFileName: defaultLib,
    fileExists: (name) => text(name) !== undefined,
    readFile: text,
  });
}

// `[code, category, start, length, message, related, file, unnecessary, deprecated]`.
function diagnostic(ts, d) {
  return [d.code, d.category, d.start ?? null, d.length ?? null, ts.flattenDiagnosticMessageText(d.messageText, '\n'),
    (d.relatedInformation ?? []).map((r) => diagnostic(ts, r)), d.file?.fileName ?? null,
    d.reportsUnnecessary ? 1 : 0, d.reportsDeprecated ? 1 : 0];
}

const FEATURES = {
  diagnostics: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      return JSON.stringify(c.files.map(([name]) => s.getSemanticDiagnostics(name).map((d) => diagnostic(ts, d))));
    },
  },
  suggestions: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      return JSON.stringify(c.files.map(([name]) => s.getSuggestionDiagnostics(name).map((d) => diagnostic(ts, d))));
    },
  },
  // What every name refers to and its type: the ground under hover, definitions and references.
  locations: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      const checker = program.getTypeChecker();
      return JSON.stringify(c.files.map(([name]) => {
        const file = program.getSourceFile(name);
        if (!file) return [];
        checker.getDiagnostics(file);
        const kinds = new Set([ts.SyntaxKind.Identifier, ts.SyntaxKind.PrivateIdentifier, ts.SyntaxKind.ThisKeyword,
          ts.SyntaxKind.SuperKeyword, ts.SyntaxKind.StringLiteral, ts.SyntaxKind.NumericLiteral,
          ts.SyntaxKind.PropertyAccessExpression, ts.SyntaxKind.Constructor, ts.SyntaxKind.ThisType]);
        const out = [];
        const visit = (node) => {
          if (kinds.has(node.kind)) {
            const symbol = checker.getSymbolAtLocation(node);
            const type = checker.getTypeAtLocation(node);
            let line = `${node.pos}:`;
            if (symbol) line += `${checker.symbolToString(symbol)}:${symbol.flags}:`;
            line += checker.typeToString(type);
            if (symbol && symbol.flags & ts.SymbolFlags.Value) line += `:${checker.typeToString(checker.getTypeOfSymbolAtLocation(symbol, node))}`;
            out.push(line);
          }
          ts.forEachChild(node, visit);
        };
        visit(file);
        return out;
      }));
    },
  },
  files: {
    expected: (ts, c) => service(ts, c).getProgram().getSourceFiles().map((f) => f.fileName).join(' '),
  },
  globals: {
    expected: (ts, c) => {
      const program = service(ts, c).getProgram();
      const file = [...program.getSourceFiles()].reverse().find((f) => !ts.isExternalModule(f));
      if (!file) throw new Error('no script');
      // The global scope, seen from the end of a script.
      const symbols = program.getTypeChecker().getSymbolsInScope(file.endOfFileToken, ts.SymbolFlags.All);
      return symbols.map((s) => `${ts.unescapeLeadingUnderscores(s.escapedName)}:${s.flags >>> 0}:${s.declarations?.length ?? 0}`).sort().join(' ');
    },
  },
};

// Wider sources, checked only when asked for by name: each gap in the port shows as a crash.
function corpus() {
  const { monacoFiles, snippets, mutations, hangsTypeScript } = require('./ts-parse-cases.cjs');
  const one = (name, ext, source) => ({ name, files: [[`file:///main.${ext}`, source]] });
  const checked = require('./ts-check-snippets.cjs')().filter((c) => c.files.length === 1);
  const samples = checked.map((c) => ({ name: c.name, fileName: '/main.ts', source: c.files[0][1] }));
  return [
    ...monacoFiles().filter((f) => f.fileName.endsWith('.d.ts')).map((f) => one(f.name, 'd.ts', f.source)),
    ...snippets().filter((s) => /\.tsx?$/.test(s.fileName)).map((s) => one(s.name, s.fileName.split('.').pop(), s.source)),
    ...mutations(samples, 11, Number(option('mutations', 600))).filter((m) => !hangsTypeScript(m.source) && m.source.isWellFormed()).map((m, i) => one(`${i}:${m.name}`, 'ts', m.source)),
  ];
}
FEATURES.corpus = { onDemand: true, cases: corpus, expected: FEATURES.diagnostics.expected };

function cases() {
  return require('./ts-check-cases.cjs')();
}

function manifest(dir, libDir, feature, c, i) {
  const roots = c.files.map(([name, source], j) => {
    const file = path.join(dir, `${i}-${j}`);
    fs.writeFileSync(file, source);
    return `${name}=${file}`;
  });
  const options = Object.entries(c.options ?? {}).map(([k, v]) => `${k}=${v}`).join('&');
  return `${feature}\t${options}\t${roots.join('&')}\t${libDir}\n`;
}

/** Runs the port over the cases, restarting it past a case that crashes it. */
async function runPort(binary, lines) {
  const results = [];
  let next = 0;
  while (next < lines.length) {
    const child = spawn(binary, [], { stdio: ['pipe', 'pipe', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', (d) => (stderr = (stderr + d).slice(-2000)));
    child.stdin.on('error', () => {});
    const out = readline.createInterface({ input: child.stdout });
    let pending = next;
    out.on('line', (line) => results.push(line) && pending++);
    const done = new Promise((resolve) => child.on('close', resolve));
    child.stdin.end(lines.slice(next).join(''));
    const code = await done;
    next = results.length;
    if (next < lines.length) {
      const panic = /panicked at [^\n]*\n([^\n]*)/.exec(stderr);
      results.push(`crash ${code}: ${panic ? panic[1] : stderr.split('\n')[0]}`);
      next++;
    }
  }
  return results;
}

async function main() {
  execFileSync('cargo', ['build', '--release', '-q', '-p', 'rustaco-ts-checker', '--bin', 'ts-check-dump'], { cwd: ROOT, stdio: 'inherit' });
  const binary = path.join(process.env.CARGO_TARGET_DIR || path.join(ROOT, 'target'), 'release/ts-check-dump');
  const ts = await load();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ts-check-'));
  const libDir = path.join(dir, 'lib');
  fs.mkdirSync(libDir);
  for (const [name, source] of Object.entries(LIBS)) fs.writeFileSync(path.join(libDir, name), source);

  let failed = 0;
  try {
    for (const [name, feature] of Object.entries(FEATURES)) {
      if (ONLY ? ONLY !== name : feature.onDemand) continue;
      const all = (feature.cases ?? cases)().filter((c) => !FILTER || c.name.includes(FILTER));
      const expected = [];
      const lines = [];
      const run = [];
      let skipped = 0;
      for (const c of all) {
        let value;
        try {
          value = feature.expected(ts, c);
        } catch {
          skipped++;
          continue;
        }
        lines.push(manifest(dir, libDir, name === 'corpus' ? 'diagnostics' : name, c, run.length));
        expected.push(value);
        run.push(c);
      }
      const got = await runPort(binary, lines);
      const bad = run.map((c, i) => [c, expected[i], got[i]]).filter(([, e, g]) => e !== g);
      for (const [c, e, g] of bad.slice(0, SHOW)) {
        console.log(`--- ${name} ${c.name}`);
        for (const [file, source] of c.files) console.log(`// ${file}\n${source.length > 600 ? `${source.slice(0, 600)}…` : source}`);
        if (name === 'locations' && g.startsWith('[')) {
          // Each place that differs, with what both sides say about it.
          const [a, b] = [JSON.parse(e).flat(), JSON.parse(g).flat()];
          let shown = 0;
          for (let n = 0; n < Math.max(a.length, b.length) && shown < 6; n++) {
            if (a[n] === b[n]) continue;
            const pos = parseInt(a[n] ?? b[n], 10);
            console.log(`at ${pos} ${JSON.stringify(c.files[0][1].slice(pos, pos + 40))}\n  ts   ${a[n]}\n  rust ${b[n]}`);
            shown++;
          }
          continue;
        }
        let at = 0;
        while (at < e.length && e[at] === g[at]) at++;
        console.log(`at ${at}\nexpected …${String(e).slice(Math.max(0, at - 200), at + 400)}\n     got …${String(g).slice(Math.max(0, at - 200), at + 400)}`);
      }
      const crashes = new Map();
      for (const [, , g] of bad) {
        if (g.startsWith('crash')) crashes.set(g, (crashes.get(g) ?? 0) + 1);
      }
      for (const [crash, count] of [...crashes].sort((a, b) => b[1] - a[1]).slice(0, SHOW)) console.log(`${count}× ${crash}`);
      console.log(`${name}: ${run.length - bad.length}/${run.length} match${skipped ? `, ${skipped} skipped` : ''}`);
      failed += bad.length;
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
