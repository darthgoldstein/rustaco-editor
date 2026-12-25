// Milestone 7 formatting conformance: Monaco vs Rustaco on one page
// (format-page.html). Each case registers the same document, range
// and on-type formatting providers, opens both editors with the
// same value and selections, runs the same scripted steps (the
// format actions and keybindings, typing trigger characters,
// pasting, the context menu, undo/redo) and compares the value,
// selections, undo state, options, actions, context-menu entries
// and the provider/event trace after every step.
//
//   node tests/conformance/format-run.cjs [filter]  # exit 1 on mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8799);
const FILTER = process.argv[2] || '';

const range = (sl, sc, el, ec) => ({
  startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec,
});
const VALUE = 'aaa bbb\nccc ddd\neee fff';
const base = {
  value: VALUE,
  selections: [[1, 5, 1, 5]],
  docProviders: [{}],
};
const formatDoc = { trigger: ['editor.action.formatDocument'] };
const formatSel = { trigger: ['editor.action.formatSelection'] };
const undo = { trigger: ['undo'] };
const redo = { trigger: ['redo'] };

const cases = [
  { name: 'document format minimal edits undo redo', ...base,
    steps: [formatDoc, undo, redo] },
  { name: 'document format keybinding shift alt f', ...base,
    steps: [{ key: 'Shift+Alt+F' }] },
  { name: 'document format keybinding linux ctrl shift i', ...base,
    steps: [{ key: 'Control+Shift+I' }] },
  { name: 'document format small edits cursor selection', ...base,
    selections: [[2, 2, 2, 6]],
    docProviders: [{ edits: [
      { range: range(1, 1, 1, 4), text: 'AAA' },
      { range: range(3, 5, 3, 8), text: 'FFF' },
    ] }],
    steps: [formatDoc, undo] },
  { name: 'document format insert before cursor', ...base,
    selections: [[1, 8, 1, 8]],
    docProviders: [{ text: '  aaa bbb\nccc ddd\neee fff' }],
    steps: [formatDoc, undo] },
  { name: 'no provider actions unsupported', ...base, docProviders: [],
    steps: [formatDoc, formatSel, { key: 'Shift+Alt+F' },
      { actionRun: 'editor.action.formatDocument' }] },
  { name: 'multiple document providers later wins', ...base,
    docProviders: [{ text: 'FIRST' }, { text: 'SECOND' }],
    steps: [formatDoc] },
  { name: 'star selector loses to language', ...base,
    docProviders: [{ selector: '*', text: 'STAR' }, { text: 'LANGUAGE' }],
    steps: [formatDoc] },
  { name: 'language selector beats earlier star reversed', ...base,
    docProviders: [{ text: 'LANGUAGE' }, { selector: '*', text: 'STAR' }],
    steps: [formatDoc] },
  { name: 'exclusive selector wins', ...base,
    docProviders: [{ text: 'LANGUAGE' },
      { selector: { language: '*', exclusive: true }, text: 'EXCLUSIVE' }],
    steps: [formatDoc] },
  { name: 'scheme and pattern selectors', ...base,
    docProviders: [
      { selector: { scheme: 'file' }, text: 'SCHEME' },
      { selector: { pattern: '**/model/*' }, text: 'PATTERN' },
    ],
    steps: [formatDoc] },
  { name: 'selector mismatch no provider', ...base,
    docProviders: [{ selector: 'javascript' }],
    steps: [formatDoc, { key: 'Shift+Alt+F' }] },
  { name: 'empty document result no fallback to range', ...base,
    docProviders: [{ result: 'empty' }],
    rangeProviders: [{}],
    steps: [formatDoc] },
  { name: 'null and undefined document results', ...base,
    docProviders: [{ result: 'null' }],
    steps: [formatDoc,
      { eval: `window.disposeProviders(window.__side)` }] },
  { name: 'range provider formats document synthetically', ...base,
    docProviders: [], rangeProviders: [{ text: 'WHOLE' }],
    steps: [formatDoc] },
  { name: 'document provider wins over range', ...base,
    rangeProviders: [{ text: 'RANGE' }],
    steps: [formatDoc] },
  { name: 'same extension range provider skipped', ...base,
    docProviders: [{ result: 'empty', extensionId: 'ext.a' }],
    rangeProviders: [{ text: 'RANGE', extensionId: 'ext.a' }],
    steps: [formatDoc] },
  { name: 'format selection partial range as-is', ...base,
    docProviders: [], rangeProviders: [{}],
    selections: [[2, 2, 2, 6]],
    steps: [formatSel, undo] },
  { name: 'format selection empty expands to line', ...base,
    docProviders: [], rangeProviders: [{}],
    selections: [[2, 4, 2, 4]],
    steps: [formatSel] },
  { name: 'format selection chord', ...base,
    docProviders: [], rangeProviders: [{}],
    selections: [[2, 1, 2, 8]],
    steps: [{ key: 'Control+k' }, { key: 'Control+f' }] },
  { name: 'format selection multiple selections merged touching', ...base,
    docProviders: [], rangeProviders: [{}],
    selections: [[1, 1, 1, 4], [1, 4, 1, 8], [3, 1, 3, 4]],
    steps: [formatSel] },
  { name: 'format selection ranges provider', ...base,
    docProviders: [], rangeProviders: [{ rangesEdits: [
      { range: range(1, 1, 1, 4), text: 'AAA' },
      { range: range(3, 1, 3, 4), text: 'EEE' },
    ] }],
    selections: [[1, 1, 1, 4], [3, 1, 3, 4]],
    steps: [formatSel] },
  { name: 'intersecting edits merge ranges and re-ask', ...base,
    docProviders: [],
    rangeProviders: [{ edits: [{ range: range(1, 1, 3, 8), text: 'ALL' }] }],
    selections: [[1, 1, 1, 4], [3, 1, 3, 4]],
    steps: [formatSel] },
  { name: 'format selection without range provider', ...base,
    selections: [[2, 1, 2, 8]],
    steps: [formatSel, { actionRun: 'editor.action.formatSelection' }] },
  { name: 'old format command empty and non-empty selection', ...base,
    rangeProviders: [{ text: 'RANGE' }],
    steps: [{ trigger: ['editor.action.format'] }, undo,
      { setSelections: [[2, 1, 2, 8]] },
      { trigger: ['editor.action.format'] }] },
  { name: 'read only trigger key and action run', ...base,
    options: { readOnly: true }, rangeProviders: [{}],
    selections: [[2, 1, 2, 8]],
    steps: [formatDoc, formatSel, { key: 'Shift+Alt+F' },
      { actionRun: 'editor.action.formatDocument' },
      { contextMenuAt: [2, 4], wait: 700 }, { key: 'Escape' }] },
  { name: 'options tab size indent size insert spaces', ...base,
    options: { tabSize: 8, indentSize: 2, insertSpaces: false },
    steps: [formatDoc] },
  { name: 'options detect indentation from content', ...base,
    value: 'if (x) {\n  y();\n    z();\n}',
    selections: [[1, 1, 1, 1]],
    steps: [formatDoc] },
  { name: 'options update then format', ...base,
    steps: [{ updateOptions: { tabSize: 2, insertSpaces: false } }, formatDoc] },
  { name: 'provider throws document', ...base,
    docProviders: [{ throws: 'boom-doc' }],
    steps: [{ actionRun: 'editor.action.formatDocument' }] },
  { name: 'async provider cursor move cancels', ...base,
    docProviders: [{ delayMs: 300 }],
    steps: [{ ...formatDoc, wait: 80 },
      { setSelections: [[3, 3, 3, 3]], wait: 700 }] },
  { name: 'async provider model edit cancels', ...base,
    docProviders: [{ delayMs: 300 }],
    steps: [{ ...formatDoc, wait: 80 },
      { eval: `editor.getModel().applyEdits([{ range: { startLineNumber: 3, startColumn: 8, endLineNumber: 3, endColumn: 8 }, text: '!' }])`, wait: 700 }] },
  { name: 'async provider slow progress none', ...base,
    docProviders: [{ delayMs: 600 }],
    steps: [{ ...formatDoc, wait: 350 }, { waitOnly: 700 }] },
  { name: 'eol edit crlf', ...base, value: 'aaa\nbbb',
    selections: [[1, 2, 1, 2]],
    docProviders: [{ edits: [{ range: range(1, 1, 1, 1), text: '', eol: 1 }] }],
    steps: [formatDoc, undo] },
  { name: 'edit text line breaks normalized to model eol', ...base,
    value: 'aaa\r\nbbb', selections: [[1, 2, 1, 2]],
    docProviders: [{ edits: [{ range: range(1, 1, 2, 4), text: 'xxx\nyyy' }] }],
    steps: [formatDoc] },
  { name: 'noop edits no undo', ...base,
    docProviders: [{ text: VALUE }],
    steps: [formatDoc] },
  { name: 'adjacent edits merged minimal', ...base,
    docProviders: [{ edits: [
      { range: range(1, 1, 1, 4), text: 'AAA' },
      { range: range(1, 4, 1, 8), text: ' BBB' },
    ] }],
    steps: [formatDoc] },
  { name: 'full replace cursor inside', ...base,
    selections: [[2, 4, 2, 4]],
    docProviders: [{ text: 'one\ntwo three\nfour' }],
    steps: [formatDoc, undo] },
  { name: 'reversed selection preserved', ...base,
    selections: [[2, 6, 2, 2]],
    docProviders: [{ edits: [{ range: range(1, 1, 1, 4), text: 'AAA' }] }],
    steps: [formatDoc] },
  { name: 'dispose provider then format', ...base,
    steps: [{ eval: `window.disposeProviders(window.__side)` }, formatDoc] },
  { name: 'context menu entries and click document', ...base,
    rangeProviders: [{}], selections: [[2, 1, 2, 8]],
    steps: [{ contextMenuAt: [2, 4], wait: 700 },
      { clickMenuItem: 'Format Document', wait: 700 }] },
  { name: 'context menu click selection', ...base,
    docProviders: [], rangeProviders: [{}], selections: [[2, 1, 2, 8]],
    steps: [{ contextMenuAt: [2, 4], wait: 700 },
      { clickMenuItem: 'Format Selection', wait: 700 }] },
  { name: 'context menu no provider no entries', ...base, docProviders: [],
    selections: [[2, 1, 2, 8]],
    steps: [{ contextMenuAt: [2, 4], wait: 700 }, { key: 'Escape' }] },
  // Format on type.
  { name: 'on type trigger character', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{}], selections: [[1, 8, 1, 8]],
    steps: [{ type: ';' }, undo, undo] },
  { name: 'on type off by default', ...base, docProviders: [],
    onTypeProviders: [{}], selections: [[1, 8, 1, 8]],
    steps: [{ type: ';' }] },
  { name: 'on type non trigger character', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{}], selections: [[1, 8, 1, 8]],
    steps: [{ type: 'x' }] },
  { name: 'on type only first provider triggers', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [
      { triggerCharacters: ['}'], text: 'FIRST' },
      { triggerCharacters: [';'], text: 'SECOND' },
    ],
    selections: [[1, 8, 1, 8]],
    steps: [{ type: ';' }, { type: '}' }] },
  { name: 'on type multiple cursors no format', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{}],
    selections: [[1, 8, 1, 8], [2, 8, 2, 8]],
    steps: [{ type: ';' }] },
  { name: 'on type enter trigger', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{ triggerCharacters: ['\n'], text: 'ENTERED' }],
    selections: [[1, 8, 1, 8]],
    steps: [{ key: 'Enter' }] },
  { name: 'on type provider throws', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{ throws: 'boom-type' }],
    selections: [[1, 8, 1, 8]],
    steps: [{ type: ';' }] },
  { name: 'on type async edit above cancels', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{ delayMs: 300 }],
    selections: [[2, 8, 2, 8]],
    steps: [{ type: ';', wait: 80 },
      { eval: `editor.getModel().applyEdits([{ range: { startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 }, text: '!' }])`, wait: 700 }] },
  { name: 'on type async edit below applies', ...base,
    options: { formatOnType: true }, docProviders: [],
    onTypeProviders: [{ delayMs: 300 }],
    selections: [[1, 8, 1, 8]],
    steps: [{ type: ';', wait: 80 },
      { eval: `editor.getModel().applyEdits([{ range: { startLineNumber: 3, startColumn: 1, endLineNumber: 3, endColumn: 1 }, text: '!' }])`, wait: 700 }] },
  { name: 'on type read only provider called no edit', ...base,
    options: { formatOnType: true, readOnly: true }, docProviders: [],
    onTypeProviders: [{}], selections: [[1, 8, 1, 8]],
    steps: [{ type: ';' }] },
  { name: 'on type enabled by update options', ...base, docProviders: [],
    onTypeProviders: [{}], selections: [[1, 8, 1, 8]],
    steps: [{ updateOptions: { formatOnType: true } }, { type: ';' }] },
  // Format on paste.
  { name: 'on paste formats pasted range', ...base,
    options: { formatOnPaste: true }, docProviders: [],
    rangeProviders: [{}], selections: [[1, 5, 1, 5]],
    steps: [{ updateOptions: { fontSize: 15 } }, { pasteText: 'XYZ' }, undo] },
  { name: 'on paste provider after creation idle disarmed', ...base,
    options: { formatOnPaste: true }, docProviders: [],
    rangeProviders: [{}], selections: [[1, 5, 1, 5]],
    steps: [{ pasteText: 'XYZ' }] },
  { name: 'on paste off by default', ...base, docProviders: [],
    rangeProviders: [{}], selections: [[1, 5, 1, 5]],
    steps: [{ pasteText: 'XYZ' }] },
  { name: 'on paste provider before creation disarmed', ...base,
    options: { formatOnPaste: true }, docProviders: [],
    rangeProviders: [{}], selections: [[1, 5, 1, 5]],
    registerBefore: true,
    steps: [{ pasteText: 'XYZ' },
      { updateOptions: { fontSize: 15 } },
      { pasteText: '123' }] },
  { name: 'on paste document provider only no format', ...base,
    options: { formatOnPaste: true }, selections: [[1, 5, 1, 5]],
    steps: [{ updateOptions: { fontSize: 15 } }, { pasteText: 'XYZ' }] },
  { name: 'on paste trigger keyboard paste', ...base,
    options: { formatOnPaste: true }, docProviders: [],
    rangeProviders: [{}], selections: [[1, 5, 1, 5]],
    steps: [{ updateOptions: { fontSize: 15 } },
      { eval: `editor.trigger('keyboard', 'paste', { text: 'XYZ' })` }] },
  { name: 'on paste api paste no format', ...base,
    options: { formatOnPaste: true }, docProviders: [],
    rangeProviders: [{}], selections: [[1, 5, 1, 5]],
    steps: [{ updateOptions: { fontSize: 15 } },
      { eval: `editor.trigger('api', 'paste', { text: 'XYZ' })` }] },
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
  await page.evaluate(([s, cc]) => { window.__side = s; return window.open(s, cc); }, [side, c]);
  await page.mouse.move(0, 0);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps) {
    if (step.key) await page.keyboard.press(step.key);
    else if (step.type) await page.keyboard.type(step.type);
    else if (step.pasteText) {
      await page.evaluate((text) => navigator.clipboard.writeText(text), step.pasteText);
      await page.keyboard.press('Control+v');
    } else if (step.setSelections) {
      await page.evaluate(([s, sels]) => {
        const api = window.api(s);
        window.editor(s).setSelections(
          sels.map(([al, ac, pl, pc]) => new api.Selection(al, ac, pl, pc)));
      }, [side, step.setSelections]);
    } else if (step.updateOptions) {
      await page.evaluate(([s, options]) => {
        window.editor(s).updateOptions(options);
      }, [side, step.updateOptions]);
    } else if (step.contextMenuAt) {
      const point = await page.evaluate(
        ([s, [line, column]]) => window.pointAt(s, line, column),
        [side, step.contextMenuAt]);
      await page.mouse.click(point[0], point[1], { button: 'right' });
    } else if (step.clickMenuItem) {
      const point = await page.evaluate(
        ([s, text]) => window.menuItemPoint(s, text), [side, step.clickMenuItem]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.actionRun) {
      await page.evaluate(([s, id]) => window.editor(s).getAction(id).run()
        .then(() => {}, (e) => { window.__actionError = e.message; }),
      [side, step.actionRun]);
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
    const context = await browser.newContext({
      viewport: { width: 700, height: 700 },
      permissions: ['clipboard-read', 'clipboard-write'],
    });
    const page = await context.newPage();
    page.on('console', (m) => { if (m.type() === 'error') console.log('console:', m.text()); });
    page.on('pageerror', (e) => console.log('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/format-page.html`);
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
  console.log(`format: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
