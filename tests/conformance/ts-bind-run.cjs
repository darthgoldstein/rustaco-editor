// Conformance of the Rust port of TypeScript's binder (crates/rustaco-ts-binder) with the pinned
// typescriptServices.js that Monaco's TypeScript worker runs: the symbol, locals and flow node of
// every node, every symbol and symbol table, the whole control flow graph, the node flags the binder
// writes and every bind diagnostic of the same source must be equal.
//
//   node tests/conformance/ts-bind-run.cjs                  # report, exit 1 on any mismatch
//   node tests/conformance/ts-bind-run.cjs --filter=snippet --show=5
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
const FILTER = option('filter', null);
const SHOW = Number(option('show', 10));
const MUTATIONS = Number(option('mutations', 6000));
const SEED = Number(option('seed', 20261226));

// The compiler options the binder reads: Monaco's defaults, then each of them the other way.
const OPTIONS = [
  { target: 99 },
  { target: 99, strict: true },
  { target: 1, alwaysStrict: true, allowUnreachableCode: false, allowUnusedLabels: false },
  { target: 99, allowUnreachableCode: true, allowUnusedLabels: true, noFallthroughCasesInSwitch: true },
  { target: 99, preserveConstEnums: true, noFallthroughCasesInSwitch: true },
  { target: 2, isolatedModules: true },
];

function optionsColumn(o) {
  const flag = (v) => (v === undefined ? -1 : v ? 1 : 0);
  const alwaysStrict = o.alwaysStrict ?? o.strict;
  return [o.target, alwaysStrict ? 1 : 0, flag(o.allowUnreachableCode), flag(o.allowUnusedLabels), o.preserveConstEnums || o.isolatedModules ? 1 : 0, o.noFallthroughCasesInSwitch ? 1 : 0].join(',');
}

function expectedDump(ts, file, options) {
  const sf = ts.createSourceFile(file.fileName, file.source, 99, true);
  ts.bindSourceFile(sf, { ...options });

  const order = [];
  const index = new Map();
  const stack = [sf];
  while (stack.length) {
    const n = stack.pop();
    if (index.has(n)) continue;
    index.set(n, order.length);
    order.push(n);
    const children = [...(n.jsDoc ?? [])];
    ts.forEachChild(n, (c) => void children.push(c), (list) => void children.push(...list));
    for (let i = children.length - 1; i >= 0; i--) stack.push(children[i]);
  }
  const node = (n) => (n === undefined ? null : (index.get(n) ?? 'detached'));

  const queue = () => {
    const items = [];
    const ids = new Map();
    const id = (item) => {
      if (item === undefined) return null;
      let i = ids.get(item);
      if (i === undefined) {
        i = items.length;
        ids.set(item, i);
        items.push(item);
      }
      return i;
    };
    return { items, id };
  };
  const symbols = queue();
  const flows = queue();
  const name = (s) => s.replace(/^__#\d+@/, '__#@');
  const table = (t) => (t === undefined ? null : [...t].map(([key, symbol]) => [name(key), symbols.id(symbol)]));

  const nodes = order.map((n) => [
    n.kind,
    n.flags,
    symbols.id(n.symbol),
    symbols.id(n.localSymbol),
    table(n.locals),
    flows.id(n.flowNode),
    flows.id(n.endFlowNode),
    flows.id(n.returnFlowNode),
    flows.id(n.fallthroughFlowNode),
    flows.id(n.flowNodeWhenTrue),
    flows.id(n.flowNodeWhenFalse),
    !!n.possiblyExhaustive,
    node(n.nextContainer),
  ]);
  const jsGlobalAugmentations = table(sf.jsGlobalAugmentations);
  const patternAmbientModules = (sf.patternAmbientModules ?? []).filter(Boolean).map((p) => [p.pattern.prefix, p.pattern.suffix, symbols.id(p.symbol)]);

  const symbolRows = [];
  const flowRows = [];
  let i = 0;
  let j = 0;
  while (i < symbols.items.length || j < flows.items.length) {
    if (i < symbols.items.length) {
      const s = symbols.items[i++];
      symbolRows.push([
        s.flags >>> 0,
        name(s.escapedName),
        (s.declarations ?? []).map(node),
        node(s.valueDeclaration),
        table(s.members),
        table(s.exports),
        table(s.globalExports),
        symbols.id(s.parent),
        symbols.id(s.exportSymbol),
        s.constEnumOnlyModule ?? null,
        !!s.isReplaceableByMethod,
        [...(s.assignmentDeclarationMembers?.values() ?? [])].map(node),
      ]);
    } else {
      const f = flows.items[j++];
      const flags = f.flags & 1 ? f.flags & ~(2048 | 4096) : f.flags;
      let data = null;
      const d = f.node;
      if (d !== undefined) {
        if (d.switchStatement) data = [node(d.switchStatement), d.clauseStart, d.clauseEnd];
        else if (d.target) data = [flows.id(d.target), d.antecedents.map(flows.id)];
        else data = node(d);
      }
      const antecedent = f.flags & 12 ? (f.antecedent ?? []).map(flows.id) : flows.id(f.antecedent);
      flowRows.push([flags, data, antecedent]);
    }
  }

  const diagnostic = (d) => [
    d.code,
    d.category,
    d.start,
    d.length,
    ts.flattenDiagnosticMessageText(d.messageText, '\n'),
    (d.relatedInformation ?? []).map(diagnostic),
  ];
  return {
    nodes,
    jsGlobalAugmentations,
    patternAmbientModules,
    symbols: symbolRows,
    flows: flowRows,
    symbolCount: sf.symbolCount,
    classifiableNames: [...sf.classifiableNames].map(name),
    commonJsModuleIndicator: node(sf.commonJsModuleIndicator),
    bindDiagnostics: sf.bindDiagnostics.map(diagnostic),
    bindSuggestionDiagnostics: (sf.bindSuggestionDiagnostics ?? []).map(diagnostic),
  };
}

function firstDifference(ts, expected, actual) {
  const nodeFields = ['kind', 'flags', 'symbol', 'localSymbol', 'locals', 'flowNode', 'endFlowNode', 'returnFlowNode', 'fallthroughFlowNode', 'whenTrue', 'whenFalse', 'possiblyExhaustive', 'nextContainer'];
  const symbolFields = ['flags', 'name', 'declarations', 'valueDeclaration', 'members', 'exports', 'globalExports', 'parent', 'exportSymbol', 'constEnumOnlyModule', 'isReplaceableByMethod', 'assignmentDeclarationMembers'];
  const show = (v) => JSON.stringify(v)?.slice(0, 160);
  const rows = (key, fields, label) => {
    const e = expected[key];
    const a = actual[key];
    for (let i = 0; i < Math.max(e.length, a.length); i++) {
      for (let f = 0; f < fields.length; f++) {
        if (show(e[i]?.[f]) !== show(a[i]?.[f]) || JSON.stringify(e[i]?.[f]) !== JSON.stringify(a[i]?.[f])) {
          return `${key}[${i}]${label(e[i], i)}.${fields[f]}: ts=${show(e[i]?.[f])} rust=${show(a[i]?.[f])}`;
        }
      }
    }
    return null;
  };
  const whole = ['bindDiagnostics', 'bindSuggestionDiagnostics', 'commonJsModuleIndicator', 'patternAmbientModules', 'jsGlobalAugmentations'];
  for (const key of whole) {
    if (JSON.stringify(expected[key]) !== JSON.stringify(actual[key])) return `${key}: ts=${JSON.stringify(expected[key])?.slice(0, 300)} rust=${JSON.stringify(actual[key])?.slice(0, 300)}`;
  }
  return (
    rows('nodes', nodeFields, (row) => ` (${ts.SyntaxKind[row?.[0]]})`) ??
    rows('symbols', symbolFields, (row) => ` (${row?.[1]})`) ??
    rows('flows', ['flags', 'data', 'antecedent'], () => '') ??
    `symbolCount ts=${expected.symbolCount} rust=${actual.symbolCount}; classifiableNames ts=${show(expected.classifiableNames)} rust=${show(actual.classifiableNames)}`
  );
}

async function main() {
  execFileSync('cargo', ['build', '--release', '-q', '-p', 'rustaco-ts-binder', '--bin', 'ts-bind-dump'], { cwd: ROOT, stdio: 'inherit' });
  const binary = path.join(process.env.CARGO_TARGET_DIR || path.join(ROOT, 'target'), 'release/ts-bind-dump');
  const ts = await load();

  const libs = libFiles();
  const monaco = monacoFiles();
  const own = require('./ts-bind-snippets.cjs').map(([ext, source], i) => ({ name: `bind:${i}.${ext}`, fileName: `/b${i}.${ext}`, source }));
  const hand = [...own, ...snippets()];
  const samples = [...own, ...own, ...own, ...snippets(), ...libs.slice(0, 20), ...monaco.slice(0, 2), ...monaco.filter((_, i) => i % 40 === 3)];
  // Every hand-written source runs with every set of options, the others take turns.
  let cases = [
    ...OPTIONS.flatMap((options, o) => hand.map((c) => ({ ...c, name: `${c.name} (options ${o})`, options }))),
    ...[...libs, ...monaco, ...compilerSource(), ...mutations(samples, SEED, MUTATIONS)].map((c, i) => ({ ...c, options: OPTIONS[i % OPTIONS.length] })),
  ];
  if (FILTER) cases = cases.filter((c) => c.name.includes(FILTER));
  const hanging = cases.filter((c) => hangsTypeScript(c.source));
  cases = cases.filter((c) => !hangsTypeScript(c.source));

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ts-bind-'));
  const lines = cases.map((c, i) => {
    const file = path.join(dir, `${i}`);
    fs.writeFileSync(file, Buffer.from(c.source, 'utf16le'));
    return `${c.fileName}\t${file}\t${optionsColumn(c.options)}\n`;
  });

  let matched = 0;
  let skipped = 0;
  const failures = [];
  let next = 0;
  while (next < cases.length) {
    const manifest = path.join(dir, 'manifest');
    fs.writeFileSync(manifest, lines.slice(next).join(''));
    const child = spawn(binary, [manifest], { stdio: ['ignore', 'pipe', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', (d) => (stderr = (stderr + d).slice(-2000)));
    const exit = new Promise((resolve) => child.on('close', (code, signal) => resolve(signal ?? code)));
    for await (const line of readline.createInterface({ input: child.stdout, crlfDelay: Infinity })) {
      const file = cases[next++];
      let expected;
      try {
        expected = expectedDump(ts, file, file.options);
      } catch (e) {
        skipped++;
        if (process.argv.includes('--skips')) console.log(`skipped ${file.name}: TypeScript itself threw: ${String(e.message).slice(0, 120)}`);
        continue;
      }
      if (JSON.stringify(expected) === line) matched++;
      else {
        const actual = JSON.parse(line);
        if (JSON.stringify(expected) === JSON.stringify(actual)) matched++;
        else failures.push({ file, difference: firstDifference(ts, expected, actual) });
      }
    }
    const status = await exit;
    if (status !== 0 && next < cases.length) {
      let tsThrows = false;
      try {
        expectedDump(ts, cases[next], cases[next].options);
      } catch {
        tsThrows = true;
      }
      if (tsThrows) skipped++;
      else failures.push({ file: cases[next], difference: `ts-bind-dump stopped (${status}): ${stderr.trim().split('\n').slice(0, 3).join(' | ')}` });
      next++;
    }
  }
  fs.rmSync(dir, { recursive: true, force: true });

  for (const { file, difference } of failures.slice(0, SHOW)) {
    console.log(`MISMATCH ${file.name}\n  ${difference}`);
    if (file.source.length < 300) console.log(`  source: ${JSON.stringify(file.source)}`);
  }
  if (failures.length > SHOW) console.log(`... and ${failures.length - SHOW} more`);
  console.log(`${matched} of ${cases.length - skipped} bind cases match TypeScript${skipped ? ` (${skipped} skipped: TypeScript itself throws)` : ''}${hanging.length ? ` (${hanging.length} left out: TypeScript never returns)` : ''}`);
  process.exit(failures.length ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
