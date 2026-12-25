// Milestone 7 rename conformance: Monaco vs Rustaco on one page
// (rename-page.html). Each case registers the same rename, new-name,
// document-highlight and linked-editing providers, opens both
// editors with the same value and selections, runs the same
// scripted steps (F2, typing in the rename input, accept/cancel,
// candidate navigation, word-highlight navigation, linked typing,
// the context menu) and compares the rename widget DOM (classes,
// input, button, candidate list, label, geometry), the overlay
// message, the word/linked/selection highlight decorations, focus,
// the actions, the options and the provider/event trace after every
// step.
//
//   node tests/conformance/rename-run.cjs [filter]  # exit 1 on mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8798);
const FILTER = process.argv[2] || '';

const range = (sl, sc, el, ec) => ({
  startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec,
});
const VALUE = 'const alpha = alpha + beta;\nalpha(alpha);\n  alpha  ';
const base = {
  value: VALUE,
  selections: [[1, 8, 1, 8]],
  renameProviders: [{}],
};
const f2 = { key: 'F2' };
const escape = { key: 'Escape' };
const enter = { key: 'Enter', wait: 700 };
const move = (line, column, wait = 650) => ({ setSelection: [line, column], wait });
const LINKED_RANGES = [range(1, 7, 1, 12), range(2, 1, 2, 6), range(2, 7, 2, 12)];

const cases = [
  { name: 'accept renames across models undo redo', ...base,
    steps: [f2, { type: 'gamma' }, enter,
      { trigger: ['undo'] }, { trigger: ['redo'] }] },
  { name: 'cancel with escape', ...base,
    steps: [f2, { type: 'gamma' }, escape] },
  { name: 'same name and whitespace cancel', ...base,
    steps: [f2, enter, f2, { key: 'Control+a' }, { type: '  ' }, enter] },
  { name: 'no provider', ...base, renameProviders: [],
    steps: [f2, { trigger: ['editor.action.rename'] }] },
  { name: 'selector mismatch and star selector', ...base,
    renameProviders: [{ selector: 'javascript' }],
    steps: [f2, escape],
  },
  { name: 'star selector provider', ...base,
    renameProviders: [{ selector: '*' }],
    steps: [f2, escape] },
  { name: 'read only', ...base, options: { readOnly: true },
    steps: [f2, { trigger: ['editor.action.rename'] }] },
  { name: 'resolve rejection message', ...base,
    renameProviders: [{ resolveReject: 'Cannot rename this' }],
    steps: [f2, move(1, 9)] },
  { name: 'resolve custom range and text', ...base,
    renameProviders: [{ resolveRange: range(1, 7, 1, 10), resolveText: 'alp' }],
    steps: [f2, { type: 'xyz' }, enter] },
  { name: 'no resolve word fallback', ...base,
    renameProviders: [{ noResolve: true }],
    steps: [f2, escape] },
  { name: 'no word empty input', ...base, selections: [[3, 1, 3, 1]],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'partial selection input selection', ...base,
    selections: [[1, 8, 1, 11]],
    steps: [f2, escape] },
  { name: 'resolve iteration null reject location', ...base,
    renameProviders: [
      { resolve: null },
      { resolveReject: 'not here' },
      { resolveRange: range(1, 7, 1, 12), resolveText: 'alpha' },
    ],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'provide iteration null reject success', ...base,
    renameProviders: [
      { noResolve: true, provide: null },
      { noResolve: true, provideReject: 'nope' },
      { noResolve: true },
    ],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'provide rejects all', ...base,
    renameProviders: [{ provideReject: 'Cannot rename' }],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'provide throws', ...base,
    renameProviders: [{ provideThrows: 'boom' }],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'resolve throws string', ...base,
    renameProviders: [{ resolveThrows: 'Resolve failed here' }],
    steps: [f2, escape] },
  { name: 'async resolve and provide', ...base,
    renameProviders: [{ resolveDelayMs: 200, delayMs: 200 }],
    steps: [{ ...f2, wait: 800 }, { type: 'gamma' }, { ...enter, wait: 900 }] },
  { name: 'accept with ctrl enter no preview', ...base,
    steps: [f2, { type: 'gamma' }, { key: 'Control+Enter', wait: 700 }] },
  { name: 'selection collapses before apply', ...base,
    selections: [[1, 7, 1, 12]],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'stale version edit not applied', ...base,
    renameProviders: [{ provideEdits: [
      { resource: '$model', versionId: 999,
        textEdit: { range: range(1, 7, 1, 12), text: 'gamma' } },
    ] }],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'file edit not applied', ...base,
    renameProviders: [{ provideEdits: [
      { resource: '$model', textEdit: { range: range(1, 7, 1, 12), text: 'gamma' } },
      { oldResource: 'file:///other.txt', newResource: 'file:///renamed.txt' },
    ] }],
    steps: [f2, { type: 'gamma' }, enter] },
  { name: 'names automatic arrow navigation', ...base,
    namesProviders: [{ supportsAutomatic: true, names: [
      { newSymbolName: 'beta2' },
      { newSymbolName: 'gamma', tags: [1] },
      { newSymbolName: 'alpha' },
    ] }],
    steps: [{ ...f2, wait: 800 }, { key: 'ArrowDown' }, { key: 'ArrowDown' },
      { key: 'ArrowDown' }, { key: 'ArrowUp' }, enter] },
  { name: 'names manual button', ...base,
    namesProviders: [{ supportsAutomatic: false, names: [
      { newSymbolName: 'beta2' }, { newSymbolName: 'gamma' },
    ] }],
    steps: [{ ...f2, wait: 800 }, { clickRenameButton: true, wait: 700 },
      { key: 'ArrowDown' }, escape] },
  { name: 'names filtering dedupe blank current', ...base,
    namesProviders: [{ supportsAutomatic: true, names: [
      { newSymbolName: 'beta2' }, { newSymbolName: 'beta2' },
      { newSymbolName: ' ' }, { newSymbolName: 'alpha' },
      { newSymbolName: 'gamma' },
    ] }],
    steps: [{ ...f2, wait: 800 }, { key: 'ArrowDown' }, { key: 'ArrowDown' },
      { key: 'ArrowDown' }, escape] },
  { name: 'word highlight textual and navigation', ...base,
    steps: [move(1, 9), { key: 'F7' }, { key: 'F7' }, { key: 'Shift+F7' },
      move(1, 22), move(3, 1)] },
  { name: 'highlight provider kinds', ...base,
    highlightProviders: [{ highlights: [
      { range: range(1, 7, 1, 12), kind: 2 },
      { range: range(1, 15, 1, 20), kind: 1 },
      { range: range(2, 1, 2, 6) },
    ] }],
    steps: [move(1, 9), { key: 'F7' }, { key: 'Shift+F7' }] },
  { name: 'highlight provider null falls back textual', ...base,
    highlightProviders: [{ highlights: null }],
    steps: [move(1, 9)] },
  { name: 'highlight provider empty stops fallback', ...base,
    highlightProviders: [{ highlights: [] }],
    steps: [move(1, 9)] },
  { name: 'occurrences off and on', ...base,
    options: { occurrencesHighlight: 'off' },
    steps: [move(1, 9),
      { updateOptions: { occurrencesHighlight: 'singleFile' }, wait: 700 },
      { updateOptions: { occurrencesHighlight: 'off' }, wait: 700 }] },
  { name: 'occurrences delay', ...base,
    options: { occurrencesHighlightDelay: 400 },
    steps: [move(2, 3, 150), { wait: 800 }] },
  { name: 'occurrences from all providers merge', ...base,
    options: { occurrencesHighlightFromAllProviders: true },
    highlightProviders: [
      { highlights: [{ range: range(1, 7, 1, 12), kind: 2 }] },
      { highlights: [
        { range: range(1, 7, 1, 12), kind: 1 },
        { range: range(2, 1, 2, 6), kind: 1 },
      ] },
    ],
    steps: [move(1, 9)] },
  { name: 'multi file occurrences second editor', ...base,
    options: { occurrencesHighlight: 'multiFile' }, secondEditor: true,
    steps: [move(1, 9), move(1, 22)] },
  { name: 'linked editing typing mirrors', ...base,
    options: { linkedEditing: true },
    linkedProviders: [{ ranges: LINKED_RANGES }],
    steps: [move(1, 9), { type: 'X', wait: 700 }, { key: 'Backspace', wait: 700 },
      escape, { type: 'Y', wait: 700 }] },
  { name: 'linked action without option no mirror', ...base,
    linkedProviders: [{ ranges: LINKED_RANGES.slice(0, 2) }],
    steps: [{ key: 'Control+Shift+F2', wait: 700 }, { type: 'Z', wait: 700 }] },
  { name: 'rename on type enables linked', ...base,
    options: { renameOnType: true },
    linkedProviders: [{ ranges: LINKED_RANGES }],
    steps: [move(1, 9), { type: 'X', wait: 700 }] },
  { name: 'linked word pattern clears', ...base,
    options: { linkedEditing: true },
    linkedProviders: [{ ranges: LINKED_RANGES, wordPattern: '[a-z]+' }],
    steps: [move(1, 12), { type: ' ', wait: 700 }] },
  { name: 'linked ranges not at cursor', ...base,
    options: { linkedEditing: true },
    linkedProviders: [{ ranges: [range(2, 1, 2, 6), range(2, 7, 2, 12)] }],
    steps: [move(1, 9), { type: 'X', wait: 700 }] },
  { name: 'context menu rename entry', ...base,
    steps: [{ contextMenuAt: [1, 9], wait: 700 },
      { clickMenuItem: 'Rename Symbol', wait: 800 }, escape] },
  { name: 'context menu no provider no entry', ...base, renameProviders: [],
    steps: [{ contextMenuAt: [1, 9], wait: 700 }, escape] },
  { name: 'trigger with uri position args', ...base,
    steps: [
      { eval: `editor.trigger('test', 'editor.action.rename', [api.Uri.parse('file:///other.txt'), { lineNumber: 1, column: 8 }])`, wait: 800 },
      escape,
    ] },
  { name: 'click outside cancels rename', ...base,
    steps: [f2, { clickAt: [3, 3], wait: 700 }] },
  { name: 'word highlight during rename', ...base,
    highlightProviders: [{ highlights: [
      { range: range(1, 7, 1, 12), kind: 2 },
      { range: range(2, 1, 2, 6), kind: 1 },
    ] }],
    steps: [move(1, 9), f2, escape] },
];

function diff(a, b, where, out) {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const key of keys) diff(a[key], b[key], `${where}.${key}`, out);
    return;
  }
  out.push(`${where}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
}

async function runCase(page, side, c) {
  await page.evaluate(([s, cc]) => window.open(s, cc), [side, c]);
  await page.mouse.move(0, 0);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps) {
    if (step.key) await page.keyboard.press(step.key);
    else if (step.type) await page.keyboard.type(step.type);
    else if (step.setSelection) {
      await page.evaluate(([s, [line, column]]) => {
        window.editor(s).setPosition({ lineNumber: line, column });
      }, [side, step.setSelection]);
    } else if (step.updateOptions) {
      await page.evaluate(([s, options]) => {
        window.editor(s).updateOptions(options);
      }, [side, step.updateOptions]);
    } else if (step.clickRenameButton) {
      const point = await page.evaluate((s) => window.renameButtonPoint(s), side);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.contextMenuAt) {
      const point = await page.evaluate(
        ([s, [line, column]]) => window.pointAt(s, line, column),
        [side, step.contextMenuAt]);
      await page.mouse.click(point[0], point[1], { button: 'right' });
    } else if (step.clickMenuItem) {
      const point = await page.evaluate(
        ([s, text]) => window.menuItemPoint(s, text), [side, step.clickMenuItem]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickAt) {
      const point = await page.evaluate(
        ([s, [line, column]]) => window.pointAt(s, line, column),
        [side, step.clickAt]);
      await page.mouse.click(point[0], point[1]);
    } else if (step.trigger) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
    } else if (step.eval) {
      await page.evaluate(([s, code]) => {
        const editor = window.editor(s);
        const api = window.api(s);
        // eslint-disable-next-line no-eval
        eval(code);
      }, [side, step.eval]);
    }
    await page.waitForTimeout(step.wait ?? 450);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
    await page.evaluate(() => window.clearTrace());
  }
  await page.evaluate((s) => window.close(s), side);
  return snapshots;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT],
    { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  let ran = 0;
  try {
    const context = await browser.newContext({ viewport: { width: 700, height: 700 } });
    const page = await context.newPage();
    page.on('console', (m) => { if (m.type() === 'error') console.log('console:', m.text()); });
    page.on('pageerror', (e) => console.log('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/rename-page.html`);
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
  console.log(`rename: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
