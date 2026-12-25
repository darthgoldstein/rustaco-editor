// Milestone 7 quick-access conformance: Monaco vs Rustaco on one
// page (quickaccess-page.html). Each case opens both editors over
// the same model with the same document-symbol provider, runs the
// same scripted steps (the F1 command palette, help, go to
// line/offset, go to symbol, prefix switching, background accept,
// cancel/restore, the indentation picks, find go-to-match) and
// compares the model, selections, options, actions, supported
// actions, quick-input DOM, decorations and the event trace after
// every step.
//
//   node tests/conformance/quickaccess-run.cjs [filter]
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8811);
const FILTER = process.argv[2] || '';

const LINES = [
  'function foo() {}',
  'const x = foo();',
  'foo();',
  'class Bar { method() { return foo(); } }',
];
for (let i = 5; i <= 30; i++) LINES.push(`const line${i} = ${i};`);
const MAIN = LINES.join('\n');
const SYMBOLS = [
  { name: 'foo', kind: 11, range: [1, 1, 1, 18], selectionRange: [1, 10, 1, 13] },
  { name: 'x', kind: 12, range: [2, 1, 2, 17], selectionRange: [2, 7, 2, 8] },
  { name: 'Bar', kind: 4, tags: [1], range: [4, 1, 4, 42], selectionRange: [4, 7, 4, 10],
    children: [
      { name: 'method', kind: 5, containerName: 'Bar',
        range: [4, 13, 4, 40], selectionRange: [4, 13, 4, 19] },
    ] },
];
const base = { value: MAIN, symbols: SYMBOLS, selections: [[2, 3, 2, 3]] };

const cases = [
  { name: 'palette filter accept goto line', ...base,
    steps: [{ key: 'F1' }, { type: 'go to line' }, { key: 'Enter' },
      { type: '5' }, { key: 'Enter' }] },
  { name: 'palette navigation loop page escape', ...base,
    steps: [{ key: 'F1' }, { key: 'ArrowUp' }, { key: 'ArrowDown' },
      { key: 'PageDown' }, { key: 'PageUp' }, { key: 'Escape' }] },
  { name: 'palette recently used remove', ...base,
    steps: [{ key: 'F1' }, { type: 'trim trailing' }, { key: 'Enter' },
      { key: 'F1' }, { clickItemButton: 0 }, { key: 'Escape' }] },
  { name: 'palette similar commands', ...base,
    steps: [{ key: 'F1' }, { type: 'remove line' }, { key: 'Escape' }] },
  { name: 'palette readonly supported', ...base,
    options: { readOnly: true },
    steps: [{ key: 'F1' }, { key: 'Escape' }] },
  { name: 'help accept goto line escape restores', ...base,
    steps: [{ key: 'F1' }, { key: 'Backspace' }, { key: 'ArrowDown' },
      { key: 'Enter' }, { type: '3' }, { key: 'Escape' }] },
  { name: 'help question then outline', ...base,
    steps: [{ key: 'F1' }, { key: 'Backspace' }, { type: '?' },
      { key: 'Backspace' }, { type: '?@' }, { key: 'Escape' }] },
  { name: 'help accept commands', ...base,
    steps: [{ key: 'F1' }, { key: 'Backspace' }, { key: 'ArrowUp' },
      { key: 'Enter' }, { key: 'Escape' }] },
  { name: 'goto line column accept', ...base,
    steps: [{ key: 'Control+g' }, { type: '12:3' }, { key: 'Enter' }] },
  { name: 'goto line invalid negative clip', ...base,
    steps: [{ key: 'Control+g' }, { type: 'x' }, { key: 'Control+a' },
      { type: '-2' }, { key: 'Enter' }] },
  { name: 'goto line comma column', ...base,
    steps: [{ trigger: ['editor.action.gotoLine'] }, { type: '4,20' },
      { key: 'Enter' }] },
  { name: 'goto offset toggle zero based', ...base,
    steps: [{ trigger: ['editor.action.gotoOffset'] }, { type: '12' },
      { clickInputButton: true }, { key: 'Enter' }] },
  { name: 'goto offset negative', ...base,
    steps: [{ trigger: ['editor.action.gotoOffset'] }, { type: '-1' },
      { key: 'Enter' }] },
  { name: 'goto line background accept escape', ...base,
    steps: [{ key: 'Control+g' }, { type: '10' }, { key: 'ArrowRight' },
      { key: 'Escape' }] },
  { name: 'goto line escape restores', ...base,
    selections: [[3, 2, 3, 2]],
    steps: [{ key: 'Control+g' }, { type: '20' }, { key: 'Escape' }] },
  { name: 'prefix switch outline to goto line', ...base,
    steps: [{ key: 'Control+Shift+o' }, { key: 'Control+a' },
      { type: ':7' }, { key: 'Enter' }] },
  { name: 'prefix switch commands to outline', ...base,
    steps: [{ key: 'F1' }, { key: 'Control+a' }, { type: '@fo' },
      { key: 'Enter' }] },
  { name: 'outline enclosing category accept', ...base,
    selections: [[4, 20, 4, 20]],
    steps: [{ key: 'Control+Shift+o' }, { type: ':' },
      { key: 'ArrowDown' }, { key: 'Enter' }] },
  { name: 'outline no provider label', value: MAIN,
    selections: [[2, 3, 2, 3]],
    steps: [{ key: 'F1' }, { key: 'Backspace' }, { type: '@' },
      { key: 'Enter' }, { key: 'Escape' }] },
  { name: 'outline no match label', ...base,
    steps: [{ key: 'Control+Shift+o' }, { type: 'zzz' },
      { key: 'Enter' }, { key: 'Escape' }] },
  { name: 'outline background accept escape', ...base,
    steps: [{ key: 'Control+Shift+o' }, { key: 'ArrowDown' },
      { key: 'ArrowRight' }, { key: 'Escape' }] },
  { name: 'outline hover and click row', ...base,
    steps: [{ key: 'Control+Shift+o' }, { hoverRow: 1 },
      { clickRow: 1 }] },
  { name: 'palette click row goto symbol', ...base,
    steps: [{ key: 'F1' }, { type: 'go to symbol' }, { clickRow: 0 },
      { key: 'Escape' }] },
  { name: 'indentation spaces pick', ...base,
    steps: [{ trigger: ['editor.action.indentUsingSpaces'], wait: 700 },
      { type: '2' }, { key: 'Enter' }] },
  { name: 'indentation tabs pick', ...base,
    steps: [{ trigger: ['editor.action.indentUsingTabs'], wait: 700 },
      { key: 'ArrowDown' }, { key: 'ArrowDown' }, { key: 'ArrowDown' },
      { key: 'ArrowDown' }, { key: 'Enter' }] },
  { name: 'change tab display size escape', ...base,
    steps: [{ trigger: ['editor.action.changeTabDisplaySize'], wait: 700 },
      { key: 'Escape' }] },
  { name: 'find go to match', ...base,
    selections: [[10, 3, 10, 3]],
    steps: [{ trigger: ['actions.find'], type: 'foo' },
      { trigger: ['editor.action.goToMatchFindAction'] },
      { type: '2' }, { key: 'Backspace' }, { type: '9' },
      { key: 'Backspace' }, { type: '3' }, { key: 'Enter' },
      { key: 'Escape' }] },
  { name: 'blur hides and restores', ...base,
    steps: [{ key: 'Control+g' }, { type: '5' }, { clickEditor: true, wait: 1200 }] },
  { name: 'commands separator navigation', ...base,
    steps: [{ key: 'F1' }, { key: 'Alt+ArrowDown' },
      { key: 'Alt+ArrowUp' }, { key: 'Escape' }] },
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
    if (step.trigger && step.type) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
      await page.keyboard.type(step.type);
    } else if (step.type && !step.trigger) await page.keyboard.type(step.type);
    else if (step.trigger) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
    } else if (step.clickRow !== undefined) {
      const point = await page.evaluate(
        ([s, index]) => window.rowPoint(s, index), [side, step.clickRow]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.hoverRow !== undefined) {
      const point = await page.evaluate(
        ([s, index]) => window.rowPoint(s, index), [side, step.hoverRow]);
      if (point) await page.mouse.move(point[0], point[1]);
    } else if (step.clickInputButton) {
      const point = await page.evaluate(
        (s) => window.inputButtonPoint(s), side);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickItemButton !== undefined) {
      const point = await page.evaluate(
        ([s, index]) => window.itemButtonPoint(s, index),
        [side, step.clickItemButton]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickEditor) {
      const point = await page.evaluate((s) => window.editorPoint(s), side);
      await page.mouse.click(point[0], point[1]);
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
    const context = await browser.newContext({
      viewport: { width: 900, height: 700 },
      permissions: ['clipboard-read', 'clipboard-write'],
    });
    const page = await context.newPage();
    page.on('console', (m) => { if (m.type() === 'error') console.log('console:', m.text()); });
    page.on('pageerror', (e) => console.log('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/quickaccess-page.html`);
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
  console.log(`quickaccess: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
