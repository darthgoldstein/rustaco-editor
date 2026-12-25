// Milestone 7 folding conformance: Monaco vs Rustaco on one page
// (folding-page.html). Each case opens both editors with the same value,
// selections and options, waits out the folding debounce, runs the same
// scripted steps (action triggers, keys, gutter and line-end clicks, edits)
// and compares the visible lines and line numbers, gutter controls,
// folding decorations, visible ranges, scroll, selections, actions and
// event trace after every step.
//
//   node tests/conformance/folding-run.cjs [filter]   # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8794);
const FILTER = process.argv[2] || '';

const NESTED = [
  'function outer() {',
  '  if (x) {',
  '    one();',
  '    two();',
  '  }',
  '  three();',
  '}',
  'after();',
].join('\n');
const MARKERS = [
  '// #region first',
  'alpha();',
  '// #region inner',
  'beta();',
  '// #endregion',
  'gamma();',
  '// #endregion',
  'delta();',
].join('\n');
const COMMENTS = [
  '/*',
  ' * block',
  ' * comment',
  ' */',
  'code();',
  '/* second',
  '   comment */',
  'more();',
].join('\n');
const PYTHON = [
  'def f():',
  '    if x:',
  '        one()',
  '',
  '        two()',
  '    three()',
  'after()',
].join('\n');

const cases = [
  { name: 'nested indent fold unfold', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }, { trigger: ['editor.unfold'] },
      { trigger: ['editor.toggleFold'] }, { trigger: ['editor.toggleFold'] }] },
  { name: 'fold from inside and cursor out of hidden', value: NESTED, language: 'javascript',
    selections: [[3, 5, 3, 5]],
    steps: [{ trigger: ['editor.fold'] }, { trigger: ['editor.fold'] },
      { trigger: ['editor.unfold'] }] },
  { name: 'fold all unfold all', value: NESTED, language: 'javascript',
    steps: [{ trigger: ['editor.foldAll'] }, { trigger: ['editor.unfoldAll'] }] },
  { name: 'fold recursively and level', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.foldRecursively'] },
      { trigger: ['editor.unfoldRecursively'] },
      { trigger: ['editor.foldLevel1'] }, { trigger: ['editor.unfoldAll'] },
      { trigger: ['editor.foldLevel2'] }] },
  { name: 'fold all except', value: `${NESTED}\nfunction other() {\n  x();\n}`, language: 'javascript',
    selections: [[3, 5, 3, 5]],
    steps: [{ trigger: ['editor.foldAllExcept'] },
      { trigger: ['editor.unfoldAllExcept'] }] },
  { name: 'markers', value: MARKERS, language: 'javascript',
    steps: [{ trigger: ['editor.foldAllMarkerRegions'] },
      { trigger: ['editor.unfoldAllMarkerRegions'] },
      { trigger: ['editor.foldAll'] }] },
  { name: 'block comments', value: COMMENTS, language: 'javascript',
    steps: [{ trigger: ['editor.foldAllBlockComments'] },
      { trigger: ['editor.unfoldAll'] }] },
  { name: 'python offside blank lines', value: PYTHON, language: 'python',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }, { trigger: ['editor.unfold'] }] },
  { name: 'goto folds', value: NESTED, language: 'javascript',
    selections: [[3, 5, 3, 5]],
    steps: [{ trigger: ['editor.gotoParentFold'] },
      { trigger: ['editor.gotoNextFold'] },
      { trigger: ['editor.gotoPreviousFold'] },
      { trigger: ['editor.gotoNextFold'] }] },
  { name: 'manual range from selection', value: NESTED, language: 'javascript',
    selections: [[2, 1, 5, 4]],
    steps: [{ trigger: ['editor.createFoldingRangeFromSelection'] },
      { trigger: ['editor.unfoldAll'] },
      { trigger: ['editor.foldAll'] },
      { trigger: ['editor.removeManualFoldingRanges'] }] },
  { name: 'cursor movement across hidden lines', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] },
      { eval: 'editor.setPosition({ lineNumber: 1, column: 1 })' },
      { key: 'ArrowDown' }, { key: 'ArrowUp' }, { key: 'ArrowRight' },
      { eval: 'editor.setPosition({ lineNumber: 8, column: 1 })' },
      { key: 'ArrowLeft' },
      { trigger: ['cursorMove', { to: 'down', by: 'foldedLine', value: 1 }] },
      { trigger: ['cursorMove', { to: 'up', by: 'wrappedLine', value: 1 }] },
      { trigger: ['cursorMove', { to: 'down', by: 'line', value: 2 }] }] },
  { name: 'edit inside and around fold', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] },
      { eval: "editor.executeEdits('test', [{ range: { startLineNumber: 3, startColumn: 5, endLineNumber: 3, endColumn: 8 }, text: 'uno' }])" },
      { eval: "editor.executeEdits('test', [{ range: { startLineNumber: 8, startColumn: 1, endLineNumber: 8, endColumn: 1 }, text: 'before();\\n' }])" },
      { trigger: ['editor.unfoldAll'] }] },
  { name: 'folding off', value: NESTED, language: 'javascript',
    options: { folding: false }, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }, { trigger: ['editor.foldAll'] }] },
  { name: 'controls never and always', value: NESTED, language: 'javascript',
    options: { showFoldingControls: 'never' }, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] },
      { eval: "editor.updateOptions({ showFoldingControls: 'always' })" },
      { eval: "editor.updateOptions({ showFoldingControls: 'mouseover', foldingHighlight: false })" }] },
  { name: 'plaintext indent folding', value: 'head\n  a\n  b\ntail',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }, { trigger: ['editor.unfold'] }] },
  { name: 'provider ranges with kinds', value: 'a\nb\nc\nd\ne\nf\ng\nh',
    language: 'javascript',
    provider: { ranges: [[1, 3, 'imports'], [4, 6, 'comment'], [2, 2]] },
    steps: [{ trigger: ['editor.toggleImportFold'] },
      { trigger: ['editor.toggleImportFold'] },
      { trigger: ['editor.foldAllBlockComments'] },
      { trigger: ['editor.foldAll'] }] },
  { name: 'imports folded by default', value: 'a\nb\nc\nd\ne\nf',
    language: 'javascript', options: { foldingImportsByDefault: true },
    provider: { ranges: [[1, 3, 'imports'], [4, 6]] },
    steps: [{ trigger: ['editor.toggleImportFold'] }] },
  { name: 'indentation strategy ignores provider', value: NESTED,
    language: 'javascript', options: { foldingStrategy: 'indentation' },
    provider: { ranges: [[1, 2]] }, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }] },
  { name: 'gutter icon click', value: NESTED, language: 'javascript',
    steps: [{ clickIcon: 0 }, { clickIcon: 0 }] },
  { name: 'line end click unfolds', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }, { clickLineEnd: 0 }] },
  { name: 'unfold on click after end of line', value: NESTED, language: 'javascript',
    options: { unfoldOnClickAfterEndOfLine: true }, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] }, { clickLinePastEnd: 0 }] },
  { name: 'keybindings and chord', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+Shift+[' }, { key: 'Control+Shift+]' },
      { key: 'Control+k' }, { key: 'Control+0' },
      { key: 'Control+k' }, { key: 'Control+j' }] },
  { name: 'fold args levels direction selectionLines', value: NESTED,
    language: 'javascript', selections: [[3, 5, 3, 5]],
    steps: [{ trigger: ['editor.fold', { levels: 2, direction: 'up' }] },
      { trigger: ['editor.unfold', { levels: 1, direction: 'down' }] },
      { trigger: ['editor.fold', { selectionLines: [0] }] }] },
  { name: 'save restore view state', value: NESTED, language: 'javascript',
    selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.fold'] },
      { eval: 'window.__state = editor.saveViewState()' },
      { trigger: ['editor.unfoldAll'] },
      { eval: 'editor.restoreViewState(window.__state)' }] },
  { name: 'maximum regions', value: NESTED, language: 'javascript',
    options: { foldingMaximumRegions: 1 },
    steps: [{ trigger: ['editor.foldAll'] }] },
];

function diff(a, b, pathName, out) {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  if (typeof a !== 'object' || typeof b !== 'object' || !a || !b) {
    out.push(`${pathName}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
    return;
  }
  for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) diff(a[k], b[k], `${pathName}.${k}`, out);
}

async function runCase(page, side, c) {
  await page.evaluate(([s, cc]) => window.open(s, cc), [side, c]);
  await page.mouse.move(0, 0);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps) {
    if (step.key) await page.keyboard.press(step.key);
    else if (step.clickIcon !== undefined) {
      const point = await page.evaluate(([s, i]) => window.iconPoint(s, i), [side, step.clickIcon]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickLineEnd !== undefined || step.clickLinePastEnd !== undefined) {
      const index = step.clickLineEnd ?? step.clickLinePastEnd;
      const past = step.clickLinePastEnd !== undefined ? 60 : 8;
      const point = await page.evaluate(([s, i, p]) => window.linePoint(s, i, p), [side, index, past]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.trigger) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
    } else if (step.eval) {
      await page.evaluate(([s, code]) => {
        const editor = window.editor(s);
        // eslint-disable-next-line no-eval
        eval(code);
      }, [side, step.eval]);
    }
    await page.waitForTimeout(step.wait ?? 400);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
    await page.evaluate(() => window.clearTrace());
  }
  await page.evaluate((s) => window.close(s), side);
  return snapshots;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  let ran = 0;
  try {
    const page = await browser.newPage({ viewport: { width: 700, height: 700 } });
    page.on('console', (m) => { if (m.type() === 'error') console.log('console:', m.text()); });
    page.on('pageerror', (e) => console.log('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/folding-page.html`);
    await page.evaluate(() => window.ready);
    for (const c of cases) {
      if (FILTER && !c.name.includes(FILTER)) continue;
      ran++;
      const monaco = await runCase(page, 'monaco', c);
      const rustaco = await runCase(page, 'rustaco', c);
      const out = [];
      monaco.forEach((snap, i) => diff(snap, rustaco[i], `step${i}`, out));
      if (out.length) {
        failed++;
        console.log(`FAIL ${c.name}`);
        for (const line of out.slice(0, 30)) console.log(`  ${line}`);
      } else {
        console.log(`ok ${c.name}`);
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`folding: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
