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

// What Monaco's `FormatHelper._convertOptions` sends.
function monacoSettings(tabSize, insertSpaces) {
  return {
    ConvertTabsToSpaces: insertSpaces,
    TabSize: tabSize,
    IndentSize: tabSize,
    IndentStyle: 2,
    NewLineCharacter: '\n',
    InsertSpaceAfterCommaDelimiter: true,
    InsertSpaceAfterSemicolonInForStatements: true,
    InsertSpaceBeforeAndAfterBinaryOperators: true,
    InsertSpaceAfterKeywordsInControlFlowStatements: true,
    InsertSpaceAfterFunctionKeywordForAnonymousFunctions: true,
    InsertSpaceAfterOpeningAndBeforeClosingNonemptyParenthesis: false,
    InsertSpaceAfterOpeningAndBeforeClosingNonemptyBrackets: false,
    InsertSpaceAfterOpeningAndBeforeClosingTemplateStringBraces: false,
    PlaceOpenBraceOnNewLineForControlBlocks: false,
    PlaceOpenBraceOnNewLineForFunctions: false,
  };
}

const SWITCHES = [
  'insertSpaceAfterCommaDelimiter',
  'insertSpaceAfterSemicolonInForStatements',
  'insertSpaceBeforeAndAfterBinaryOperators',
  'insertSpaceAfterConstructor',
  'insertSpaceAfterKeywordsInControlFlowStatements',
  'insertSpaceAfterFunctionKeywordForAnonymousFunctions',
  'insertSpaceAfterOpeningAndBeforeClosingNonemptyParenthesis',
  'insertSpaceAfterOpeningAndBeforeClosingNonemptyBrackets',
  'insertSpaceAfterOpeningAndBeforeClosingNonemptyBraces',
  'insertSpaceAfterOpeningAndBeforeClosingEmptyBraces',
  'insertSpaceAfterOpeningAndBeforeClosingTemplateStringBraces',
  'insertSpaceAfterOpeningAndBeforeClosingJsxExpressionBraces',
  'insertSpaceAfterTypeAssertion',
  'insertSpaceBeforeFunctionParenthesis',
  'insertSpaceBeforeTypeAnnotation',
  'placeOpenBraceOnNewLineForFunctions',
  'placeOpenBraceOnNewLineForControlBlocks',
];

function settingSets() {
  const all = (value) => Object.fromEntries(SWITCHES.map((name) => [name, value]));
  const sizes = { convertTabsToSpaces: true, tabSize: 4, indentSize: 4 };
  return [
    monacoSettings(4, true),
    monacoSettings(2, true),
    monacoSettings(4, false),
    { ...sizes, ...all(true), semicolons: 'insert', indentSwitchCase: true },
    { ...sizes, indentSize: 3, ...all(false), semicolons: 'remove', indentSwitchCase: false, trimTrailingWhitespace: false },
    { convertTabsToSpaces: false, tabSize: 8, indentSize: 4, baseIndentSize: 2, newLineCharacter: '\r\n', insertSpaceAfterCommaDelimiter: true },
  ];
}

/** Moves the whitespace between a source's tokens about, so that the formatter has work to do. */
function scramble(ts, source, jsx, seed) {
  let state = seed >>> 0;
  const next = (n) => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return Math.floor((state / 4294967296) * n);
  };
  const scanner = ts.createScanner(99, false, jsx ? 1 : 0, source);
  const GAPS = ['', ' ', '  ', '\n', '\n\n', '\t', '\n      ', ' \t ', '\r\n'];
  let out = '';
  let previous = 0;
  const level = 1 + next(4);
  while (scanner.scan() !== 1) {
    let text = scanner.getTokenText();
    const token = scanner.getToken();
    if (token === 4 || token === 5) {
      if (next(5) < level) text = GAPS[next(GAPS.length)];
    } else if (next(14) < level && previous !== 4 && previous !== 5) {
      out += GAPS[next(GAPS.length)];
    }
    out += text;
    previous = token;
  }
  return out;
}

// Each source as written and scrambled, formatted whole, over a selection and after typed keys.
function formatCases({ ts, hand, libs, monaco, mutated }) {
  const sets = settingSets();
  let state = SEED >>> 0;
  const next = (n) => {
    state = (Math.imul(state, 22695477) + 1) >>> 0;
    return Math.floor((state / 4294967296) * n);
  };
  const clip = (c) => {
    if (c.source.length <= 3000) return c;
    const lines = c.source.split('\n');
    const from = next(Math.max(1, lines.length - 60));
    return { ...c, source: lines.slice(from, from + 60).join('\n').slice(0, 6000) };
  };
  const jsx = (c) => /\.(tsx|jsx|js|mjs|cjs)$/.test(c.fileName);
  const asJs = (c, i) => ({ ...c, name: `${c.name} as js`, fileName: `/j${i}.${c.fileName.endsWith('x') ? 'jsx' : 'js'}` });
  const base = [
    ...hand,
    ...hand.filter((_, i) => i % 3 === 0).map(asJs),
    ...libs.map(clip),
    ...libs.map(clip),
    ...monaco.map(clip),
    ...mutated.map(clip),
  ];
  const sources = [
    ...base,
    ...base.map((c, i) => ({ ...c, name: `${c.name} scrambled`, source: scramble(ts, c.source, jsx(c), SEED + i) })),
    ...[...hand, ...hand, ...hand, ...hand].map((c, i) => ({ ...c, name: `${c.name} scrambled ${i}`, source: scramble(ts, c.source, jsx(c), SEED * 7 + i) })),
  ];
  return sources.map((c, i) => {
    const call = { ...c, options: {}, settings: sets[next(4) === 0 ? next(sets.length) : i % 2 === 0 ? 0 : next(sets.length)], key: 'document', start: 0, end: 0 };
    const kind = next(10);
    if (kind < 4) {
      // The document.
    } else if (kind < 5) {
      call.key = 'selection';
      const a = next(c.source.length + 1);
      const b = next(c.source.length + 1);
      [call.start, call.end] = a < b ? [a, b] : [b, a];
    } else {
      const key = ['}', ';', 'enter', '{'][next(4)];
      const typed = key === 'enter' ? '\n' : key;
      const at = [];
      for (let p = c.source.indexOf(typed); p >= 0; p = c.source.indexOf(typed, p + 1)) at.push(p + 1);
      call.key = key;
      call.start = at.length && next(10) ? at[next(at.length)] : next(c.source.length + 1);
    }
    call.name = `${c.name} (${call.key} ${call.start} ${call.end})`;
    return call;
  });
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
  format: {
    cases: formatCases,
    arguments: (c) => FEATURES.syntactic.arguments(c),
    call: (c) => `${c.key}:${c.start}:${c.end}:${Object.entries(c.settings).map(([k, v]) => `${k}=${String(v).replace(/\r/g, '\\r').replace(/\n/g, '\\n')}`).join('&')}`,
    expected(ts, c) {
      const ls = service(ts, c);
      let edits;
      if (c.key === 'document') edits = ls.getFormattingEditsForDocument(c.fileName, { ...c.settings });
      else if (c.key === 'selection') edits = ls.getFormattingEditsForRange(c.fileName, c.start, c.end, { ...c.settings });
      else edits = ls.getFormattingEditsAfterKeystroke(c.fileName, c.start, c.key === 'enter' ? '\n' : c.key, { ...c.settings });
      return edits.map((e) => [e.span.start, e.span.length, e.newText]);
    },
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
    return `${name}\t${c.fileName}\t${file}\t${feature.arguments(c).join(',')}${feature.call ? `\t${feature.call(c)}` : ''}\n`;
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
    if (file.source.length < 300 || process.argv.includes("--sources")) console.log(`  source: ${JSON.stringify(file.source)}\n  options: ${JSON.stringify(file.options)}${file.settings ? ` settings: ${JSON.stringify(file.settings)}` : ""}`);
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
  const sources = { ts, hand, libs, monaco, compiler: compilerSource(), mutated: mutations(samples, SEED, MUTATIONS) };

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
