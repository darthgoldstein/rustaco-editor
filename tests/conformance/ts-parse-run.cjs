// Conformance of the Rust port of TypeScript's parser (crates/rustaco-ts-syntax) with the pinned
// typescriptServices.js that Monaco's TypeScript worker runs: every node (kind, range, flags, text,
// properties and doc comments), every node array, and every diagnostic of the same source must be
// equal.
//
//   node tests/conformance/ts-parse-run.cjs                  # report, exit 1 on any mismatch
//   node tests/conformance/ts-parse-run.cjs --filter=mutation --show=5
//
// Requires: cargo, and the npm devDependency monaco-editor.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const readline = require('node:readline');
const { spawn, execFileSync } = require('node:child_process');
const { load, source: pinnedSource, childSchema } = require('../../scripts/ts-pinned.cjs');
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

function expectedDump(ts, schema, file) {
  const sf = ts.createSourceFile(file.fileName, file.source, 99, false);
  const K = ts.SyntaxKind;
  const list = (array, pos = array.pos ?? -1, end = array.end ?? -1) => ({
    p: pos,
    e: end,
    t: !!array.hasTrailingComma,
    n: array.map(node),
  });
  const textOf = (n) => {
    if (n.escapedText !== undefined) return n.escapedText;
    if (n.kind >= K.FirstJSDocNode && typeof n.comment === 'string') return n.comment;
    if (n.kind === K.SourceFile) return null;
    return typeof n.text === 'string' ? n.text : null;
  };
  const auxOf = (n) => {
    switch (n.kind) {
      case K.NoSubstitutionTemplateLiteral:
      case K.TemplateHead:
      case K.TemplateMiddle:
      case K.TemplateTail:
        return n.templateFlags ?? 0;
      case K.NumericLiteral:
        return n.numericLiteralFlags ?? 0;
      case K.PrefixUnaryExpression:
      case K.PostfixUnaryExpression:
      case K.TypeOperator:
        return n.operator;
      case K.MetaProperty:
        return n.keywordToken;
      case K.HeritageClause:
      case K.ImportAttributes:
        return n.token;
      case K.ImportClause:
        return n.phaseModifier ?? 0;
      default:
        return 0;
    }
  };
  const bitsOf = (n) =>
    (n.multiLine ? 1 : 0) |
    (n.isTypeOnly ? 2 : 0) |
    (n.isExportEquals ? 4 : 0) |
    (n.isTypeOf ? 8 : 0) |
    (n.isNameFirst ? 16 : 0) |
    (n.isBracketed ? 32 : 0) |
    (n.isArrayType ? 64 : 0) |
    (n.postfix ? 128 : 0) |
    (n.containsOnlyTriviaWhiteSpaces ? 256 : 0) |
    (n.hasExtendedUnicodeEscape ? 512 : 0) |
    (n.isUnterminated ? 1024 : 0);
  function node(n) {
    const properties = (schema.get(n.kind) ?? []).map((entry) => {
      const name = entry.startsWith('L:') ? entry.slice(2) : entry;
      const value = n[name];
      if (value === undefined || value === null || typeof value === 'string') return null;
      return Array.isArray(value) ? list(value) : node(value);
    });
    return [n.kind, n.pos, n.end, n.flags, textOf(n), n.rawText ?? null, auxOf(n), bitsOf(n), properties, n.jsDoc ? list(n.jsDoc, -1, -1) : null];
  }
  const diagnostic = (d) => [
    d.code,
    d.start,
    d.length,
    ts.flattenDiagnosticMessageText(d.messageText, '\n'),
    (d.relatedInformation ?? []).map(diagnostic),
  ];
  const reference = (r) => [r.pos, r.end, r.fileName, r.resolutionMode ?? null, !!r.preserve];
  const indicator = sf.externalModuleIndicator;
  const check = sf.checkJsDirective;
  return {
    root: node(sf),
    parseDiagnostics: sf.parseDiagnostics.map(diagnostic),
    jsDocDiagnostics: (sf.jsDocDiagnostics ?? []).map(diagnostic),
    commentDirectives: (sf.commentDirectives ?? []).map((c) => [c.range.pos, c.range.end, c.type]),
    referencedFiles: sf.referencedFiles.map(reference),
    typeReferenceDirectives: sf.typeReferenceDirectives.map(reference),
    libReferenceDirectives: sf.libReferenceDirectives.map(reference),
    amdDependencies: sf.amdDependencies.map((a) => [a.name ?? null, a.path ?? null]),
    moduleName: sf.moduleName ?? null,
    hasNoDefaultLib: sf.hasNoDefaultLib,
    checkJsDirective: check ? [check.enabled, check.pos, check.end] : null,
    externalModuleIndicator: indicator ? [indicator.kind, indicator.pos] : null,
    isDeclarationFile: sf.isDeclarationFile,
    scriptKind: sf.scriptKind,
  };
}

// The first place the two dumps differ, as a path through node kinds and properties.
function firstDifference(ts, schema, expected, actual) {
  const kindName = (k) => ts.SyntaxKind[k];
  const show = (v) => JSON.stringify(v)?.slice(0, 160);
  const isNode = (v) => Array.isArray(v) && v.length === 10 && typeof v[0] === 'number' && Array.isArray(v[8]);
  function walk(e, a, at) {
    if (JSON.stringify(e) === JSON.stringify(a)) return null;
    if (isNode(e) && isNode(a)) {
      const here = `${at}/${kindName(e[0])}@${e[1]}`;
      if (e[0] !== a[0]) return `${here}: kind ts=${kindName(e[0])} rust=${kindName(a[0])}`;
      const fields = ['kind', 'pos', 'end', 'flags', 'text', 'raw', 'aux', 'bits'];
      for (let i = 1; i < 8; i++) if (e[i] !== a[i]) return `${here}: ${fields[i]} ts=${show(e[i])} rust=${show(a[i])}`;
      const names = schema.get(e[0]) ?? [];
      for (let i = 0; i < Math.max(e[8].length, a[8].length); i++) {
        const found = walk(e[8][i], a[8][i], `${here}.${names[i]}`);
        if (found) return found;
      }
      return walk(e[9], a[9], `${here}.jsDoc`);
    }
    if (e && a && e.n && a.n) {
      for (const key of ['p', 'e', 't']) if (e[key] !== a[key]) return `${at}: array ${key} ts=${e[key]} rust=${a[key]}`;
      if (e.n.length !== a.n.length) return `${at}: ${e.n.length} nodes in ts, ${a.n.length} in rust (ts=${e.n.map((n) => kindName(n[0]))} rust=${a.n.map((n) => kindName(n[0]))})`.slice(0, 400);
      for (let i = 0; i < e.n.length; i++) {
        const found = walk(e.n[i], a.n[i], `${at}[${i}]`);
        if (found) return found;
      }
    }
    return `${at}: ts=${show(e)} rust=${show(a)}`;
  }
  for (const key of Object.keys(expected)) {
    const found = walk(expected[key], actual[key], key);
    if (found) return found;
  }
  return 'key sets differ';
}

async function main() {
  execFileSync('cargo', ['build', '--release', '-q', '-p', 'rustaco-ts-syntax', '--bin', 'ts-dump'], { cwd: ROOT, stdio: 'inherit' });
  const binary = path.join(process.env.CARGO_TARGET_DIR || path.join(ROOT, 'target'), 'release/ts-dump');
  const ts = await load();
  const schema = childSchema(pinnedSource());

  const libs = libFiles();
  const monaco = monacoFiles();
  const hand = snippets();
  const samples = [...hand, ...hand, ...libs.slice(0, 20), ...monaco.slice(0, 2), ...monaco.filter((_, i) => i % 40 === 3)];
  let cases = [...hand, ...libs, ...monaco, ...compilerSource(), ...mutations(samples, SEED, MUTATIONS)];
  if (FILTER) cases = cases.filter((c) => c.name.includes(FILTER));
  const hanging = cases.filter((c) => hangsTypeScript(c.source));
  cases = cases.filter((c) => !hangsTypeScript(c.source));

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ts-parse-'));
  const lines = cases.map((c, i) => {
    const file = path.join(dir, `${i}`);
    fs.writeFileSync(file, Buffer.from(c.source, 'utf16le'));
    return `${c.fileName}\t${file}\n`;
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
        expected = expectedDump(ts, schema, file);
      } catch (e) {
        skipped++;
        console.log(`skipped ${file.name}: TypeScript itself threw: ${String(e.message).slice(0, 120)}`);
        continue;
      }
      const actual = JSON.parse(line);
      if (JSON.stringify(expected) === JSON.stringify(actual)) matched++;
      else failures.push({ file, difference: firstDifference(ts, schema, expected, actual) });
    }
    const status = await exit;
    if (status !== 0 && next < cases.length) {
      failures.push({ file: cases[next], difference: `ts-dump stopped (${status}): ${stderr.trim().split('\n').slice(0, 3).join(' | ')}` });
      next++;
    }
  }
  fs.rmSync(dir, { recursive: true, force: true });

  for (const { file, difference } of failures.slice(0, SHOW)) {
    console.log(`MISMATCH ${file.name}\n  ${difference}`);
    if (file.source.length < 300) console.log(`  source: ${JSON.stringify(file.source)}`);
  }
  if (failures.length > SHOW) console.log(`... and ${failures.length - SHOW} more`);
  console.log(`${matched} of ${cases.length - skipped} parse cases match TypeScript${skipped ? ` (${skipped} skipped)` : ''}${hanging.length ? ` (${hanging.length} left out: TypeScript never returns)` : ''}`);
  process.exit(failures.length ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
