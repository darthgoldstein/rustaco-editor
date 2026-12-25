// Milestone 7 find/replace conformance: Monaco vs Rustaco on one page
// (find-page.html). Each case opens both editors with the same value,
// selections and options, runs the same scripted steps (keyboard, widget
// clicks, action triggers) and compares the widget DOM snapshot, model
// value, selections, find decorations and event trace after every step.
//
//   node tests/conformance/find-run.cjs [filter]   # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8793);
const FILTER = process.argv[2] || '';

const TEXT = 'foo bar foo\nFoo baz foo\nqux foo';
const cases = [
  { name: 'open seeded from word', value: TEXT, selections: [[1, 6, 1, 6]],
    steps: [{ key: 'Control+f' }] },
  { name: 'open seeded from selection', value: TEXT, selections: [[1, 1, 1, 4]],
    steps: [{ key: 'Control+f' }] },
  { name: 'typing search and next prev wrap', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { key: 'Enter' }, { key: 'Enter' },
      { key: 'Enter' }, { key: 'Enter' }, { key: 'Enter' }, { key: 'Shift+Enter' },
      { key: 'F3' }, { key: 'Shift+F3' }] },
  { name: 'no results', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'zzz' }, { key: 'Enter' }] },
  { name: 'match case toggle click and key', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { click: 'Match Case (Alt+C)' },
      { key: 'Alt+c' }, { key: 'Alt+c' }] },
  { name: 'whole word toggle', value: 'foo foobar foo\nbarfoo foo', selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { click: 'Match Whole Word (Alt+W)' },
      { key: 'Enter' }] },
  { name: 'regex toggle and invalid regex', value: 'a1 b22 c333', selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: '[0-9]+' }, { click: 'Use Regular Expression (Alt+R)' },
      { key: 'Enter' }, { selectAll: true }, { type: '(' }] },
  { name: 'close button and escape', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { click: 'Close (Escape)' },
      { key: 'Control+f' }, { key: 'Escape' }] },
  { name: 'replace open focus', value: TEXT, selections: [[1, 1, 1, 4]],
    steps: [{ key: 'Control+h' }, { type: 'quux' }, { key: 'Tab' }] },
  { name: 'replace one repeated', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs', { searchString: 'foo', replaceString: 'quux' }] },
      { click: 'Replace (Enter)' }, { click: 'Replace (Enter)' }, { key: 'Control+z' }] },
  { name: 'replace all plain', value: TEXT, selections: [[2, 2, 2, 2]],
    steps: [{ trigger: ['editor.actions.findWithArgs', { searchString: 'foo', replaceString: 'quux' }] },
      { click: 'Replace All (Ctrl+Alt+Enter)' }, { key: 'Control+z' }, { key: 'Control+Shift+z' }] },
  { name: 'replace regex captures', value: 'hello world\nfoo bar', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs',
        { searchString: '(\\w+) (\\w+)', replaceString: '$2 $1 $$ $&', isRegex: true }] },
      { trigger: ['editor.action.replaceAll'] }] },
  { name: 'replace regex escapes and case ops', value: 'foo bar', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs',
        { searchString: '(foo) (bar)', replaceString: '\\U$1\\E-$2\\n\\t$1', isRegex: true }] },
      { trigger: ['editor.action.replaceAll'] }] },
  { name: 'preserve case', value: 'Foo FOO foo fOo', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs',
        { searchString: 'foo', replaceString: 'bar', preserveCase: true }] },
      { trigger: ['editor.action.replaceAll'] }] },
  { name: 'preserve case hyphen underscore', value: 'foo-bar FOO-BAR foo_bar FOO_BAR', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs',
        { searchString: 'foo-bar', replaceString: 'qux-quux', preserveCase: true }] },
      { trigger: ['editor.action.replaceAll'] }] },
  { name: 'find in selection', value: TEXT, selections: [[1, 1, 2, 12]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { click: 'Find in Selection (Alt+L)' },
      { key: 'Enter' }, { click: 'Find in Selection (Alt+L)' }] },
  { name: 'auto find in selection multiline', value: TEXT, selections: [[1, 1, 2, 12]],
    options: { find: { autoFindInSelection: 'multiline' } },
    steps: [{ key: 'Control+f' }] },
  { name: 'select all matches', value: TEXT, selections: [[1, 9, 1, 12]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { key: 'Alt+Enter' }] },
  { name: 'find with args toggles', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs',
      { searchString: 'Foo', isCaseSensitive: true, matchWholeWord: true }] }] },
  { name: 'find with selection multiline', value: TEXT, selections: [[1, 1, 2, 4]],
    steps: [{ trigger: ['actions.findWithSelection'] }] },
  { name: 'next previous selection match', value: TEXT, selections: [[1, 1, 1, 4]],
    steps: [{ key: 'Control+F3' }, { key: 'Control+F3' }, { key: 'Control+Shift+F3' }] },
  { name: 'next match starts widget when closed', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.action.nextMatchFindAction'] }] },
  { name: 'loop off', value: TEXT, selections: [[3, 5, 3, 8]],
    options: { find: { loop: false } },
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { key: 'Enter' }, { key: 'Shift+Enter' }] },
  { name: 'seed never', value: TEXT, selections: [[1, 1, 1, 4]],
    options: { find: { seedSearchStringFromSelection: 'never' } },
    steps: [{ key: 'Control+f' }] },
  { name: 'seed selection only', value: TEXT, selections: [[1, 6, 1, 6]],
    options: { find: { seedSearchStringFromSelection: 'selection' } },
    steps: [{ key: 'Control+f' }] },
  { name: 'read only', value: TEXT, selections: [[1, 1, 1, 1]],
    options: { readOnly: true },
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { key: 'Control+h' }] },
  { name: 'toggle while hidden flashes options', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Alt+c' }, { wait: 2300 }] },
  { name: 'add selection to next find match in widget', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' }, { key: 'Escape' },
      { key: 'Control+d' }, { key: 'Control+d' }] },
  { name: 'empty regex matches', value: 'ab\ncd', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs', { searchString: 'x*', isRegex: true }] },
      { key: 'Enter' }, { key: 'Enter' }, { key: 'Shift+Enter' }] },
  { name: 'content edit researches', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' },
      { eval: "editor.setValue('foo foo foo')", wait: 250 }] },
  { name: 'history navigation', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'histone' }, { wait: 700 },
      { selectAll: true }, { type: 'histtwo' }, { wait: 700 },
      { key: 'ArrowUp' }, { key: 'ArrowDown' }, { key: 'ArrowDown' }] },
  { name: 'go to match', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+f' }, { type: 'foo' },
      { trigger: ['editor.action.goToMatchFindAction'] }, { type: '3' }, { key: 'Enter' }] },
  { name: 'tab through widget', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ key: 'Control+h' }, { type: 'foo' }, { key: 'Tab' }, { key: 'Tab' },
      { key: 'Tab' }, { key: 'Tab' }, { key: 'Tab' }, { key: 'Tab' }] },
  { name: 'replace enter and ctrl alt enter', value: TEXT, selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs', { searchString: 'foo', replaceString: 'quux' }] },
      { clickInput: 'replace' }, { key: 'Enter' }, { key: 'Control+Alt+Enter' }] },
  { name: 'multiline search', value: 'foo\nbar\nfoo\nbar', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs', { searchString: 'foo\nbar' }] },
      { key: 'Enter' }] },
  { name: 'crlf replace all', value: 'foo\r\nfoo', selections: [[1, 1, 1, 1]],
    steps: [{ trigger: ['editor.actions.findWithArgs', { searchString: 'foo', replaceString: 'bar' }] },
      { trigger: ['editor.action.replaceAll'] }] },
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
    else if (step.type) await page.keyboard.type(step.type);
    else if (step.click) {
      await page.locator(`#${side} .find-widget [aria-label="${step.click}"]`).first().click();
    } else if (step.clickInput) {
      await page.locator(`#${side} .find-widget .${step.clickInput}-part textarea`).click();
    } else if (step.selectAll) await page.keyboard.press('Control+a');
    else if (step.trigger) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
    } else if (step.eval) {
      await page.evaluate(([s, code]) => {
        const editor = window.editor(s);
        // eslint-disable-next-line no-eval
        eval(code);
      }, [side, step.eval]);
    }
    if (step.wait) await page.waitForTimeout(step.wait);
    await page.waitForTimeout(80);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
    await page.evaluate(() => window.clearTrace());
  }
  // Let the 500ms history delayer fire on both sides alike.
  await page.waitForTimeout(650);
  await page.evaluate((s) => window.editor(s)?.dispose(), side);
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/find-page.html`);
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
  console.log(`find: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
