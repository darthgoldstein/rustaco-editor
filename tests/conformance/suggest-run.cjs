// Milestone 7 suggest conformance: Monaco vs Rustaco on one page
// (suggest-page.html). Each case registers the same completion provider
// (or none, for word-based suggestions), opens both editors with the same
// value, selections and options, runs the same scripted steps and
// compares the suggest widget DOM, the model, the selections, the
// actions and the provider/event trace after every step.
//
//   node tests/conformance/suggest-run.cjs [filter]   # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8795);
const FILTER = process.argv[2] || '';

const BASIC = [
  { label: 'alpha', kind: 1, detail: 'fn alpha', documentation: 'Docs for alpha', insertText: 'alpha' },
  { label: { label: 'beta', detail: '(x)', description: 'the beta' }, kind: 5, insertText: 'beta' },
  { label: 'alphabet', kind: 18, tags: [1], insertText: 'alphabet' },
];
const MANY = Array.from({ length: 20 }, (_, i) => ({
  label: `item${String(i).padStart(2, '0')}`, kind: 4, insertText: `item${String(i).padStart(2, '0')}`,
}));
const trigger = { key: 'Control+Space' };

const cases = [
  { name: 'manual trigger filter and accept enter', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'navigation wrap and accept tab', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'ArrowDown' }, { key: 'ArrowDown' }, { key: 'ArrowUp' },
      { key: 'Tab' }] },
  { name: 'cancel escape', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Escape' }] },
  { name: 'details toggle', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, trigger, trigger] },
  { name: 'details toggle focus', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Control+Alt+Space' }, { key: 'Control+Alt+Space' },
      { key: 'Escape' }] },
  { name: 'status bar', value: 'al',
    options: { suggest: { showStatusBar: true } },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, trigger] },
  { name: 'trigger character', value: 'obj',
    provider: { items: BASIC, triggerCharacters: ['.'] }, selections: [[1, 4, 1, 4]],
    steps: [{ type: '.' }, { key: 'Enter' }] },
  { name: 'trigger character off', value: 'obj',
    options: { suggestOnTriggerCharacters: false },
    provider: { items: BASIC, triggerCharacters: ['.'] }, selections: [[1, 4, 1, 4]],
    steps: [{ type: '.' }] },
  { name: 'quick suggest typing', value: '',
    provider: { items: BASIC }, selections: [[1, 1, 1, 1]],
    steps: [{ type: 'a' }, { type: 'l' }, { key: 'Enter' }] },
  { name: 'quick suggestions off', value: '',
    options: { quickSuggestions: false },
    provider: { items: BASIC }, selections: [[1, 1, 1, 1]],
    steps: [{ type: 'a' }, { type: 'l' }] },
  { name: 'quick suggestions in string off', value: 'const s = "";',
    language: 'javascript',
    provider: { items: BASIC }, selections: [[1, 12, 1, 12]],
    steps: [{ type: 'a' }] },
  { name: 'quick suggestions in string on', value: 'const s = "";',
    language: 'javascript',
    options: { quickSuggestions: { strings: true, other: false, comments: false } },
    provider: { items: BASIC }, selections: [[1, 12, 1, 12]],
    steps: [{ type: 'a' }] },
  { name: 'quick suggestions in comment off', value: '// ',
    language: 'javascript',
    provider: { items: BASIC }, selections: [[1, 4, 1, 4]],
    steps: [{ type: 'a' }] },
  { name: 'quick suggestions in comment on', value: '// ',
    language: 'javascript',
    options: { quickSuggestions: { comments: true, other: false, strings: false } },
    provider: { items: BASIC }, selections: [[1, 4, 1, 4]],
    steps: [{ type: 'a' }] },
  { name: 'word based current document', value: 'alpha alpine\nal',
    options: { wordBasedSuggestions: 'currentDocument' },
    selections: [[2, 3, 2, 3]],
    steps: [trigger, { key: 'ArrowDown' }, { key: 'Enter' }] },
  { name: 'word based off no suggestions', value: 'alpha alpine\nal',
    options: { wordBasedSuggestions: 'off' },
    selections: [[2, 3, 2, 3]],
    steps: [trigger] },
  { name: 'word based matching documents', value: 'al',
    options: { wordBasedSuggestions: 'matchingDocuments' },
    otherModel: { value: 'albatross algebra' },
    selections: [[1, 3, 1, 3]],
    steps: [trigger] },
  { name: 'preselect', value: 'a',
    provider: { items: [
      { label: 'apple', kind: 4, insertText: 'apple' },
      { label: 'apricot', kind: 4, insertText: 'apricot', preselect: true },
      { label: 'avocado', kind: 4, insertText: 'avocado' },
    ] },
    selections: [[1, 2, 1, 2]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'sort text and filter text', value: 'zz',
    provider: { items: [
      { label: 'banana', kind: 4, insertText: 'banana', sortText: '2', filterText: 'zzbanana' },
      { label: 'apple', kind: 4, insertText: 'apple', sortText: '1', filterText: 'zzapple' },
      { label: 'cherry', kind: 4, insertText: 'cherry', sortText: '3', filterText: 'zzcherry' },
    ] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { type: 'a' }] },
  { name: 'fuzzy scoring order', value: 'fb',
    provider: { items: [
      { label: 'foobar', kind: 4, insertText: 'foobar' },
      { label: 'fooBar', kind: 4, insertText: 'fooBar' },
      { label: 'f_b', kind: 4, insertText: 'f_b' },
      { label: 'xfb', kind: 4, insertText: 'xfb' },
    ] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger] },
  { name: 'page navigation', value: 'item',
    provider: { items: MANY }, selections: [[1, 5, 1, 5]],
    steps: [trigger, { key: 'PageDown' }, { key: 'PageDown' }, { key: 'PageUp' },
      { trigger: ['selectLastSuggestion'] }, { trigger: ['selectFirstSuggestion'] }] },
  { name: 'resolve details', value: 'al',
    provider: {
      items: [{ label: 'alpha', kind: 1, insertText: 'alpha' }],
      resolve: { detail: 'resolved detail', documentation: 'resolved docs' },
    },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, trigger] },
  { name: 'incomplete retrigger', value: 'a',
    provider: {
      items: [
        { label: 'apple', kind: 4, insertText: 'apple' },
        { label: 'apricot', kind: 4, insertText: 'apricot' },
      ],
      incompleteFirst: true, incompleteCount: 1,
    },
    selections: [[1, 2, 1, 2]],
    steps: [trigger, { type: 'p' }] },
  { name: 'snippet tabstops placeholders', value: 'fo',
    provider: { items: [{
      label: 'for loop', kind: 28, insertText: 'for (const ${1:item} of ${2:items}) {\n\t$0\n}',
      insertTextRules: 4,
    }] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }, { type: 'x' }, { key: 'Tab' }, { key: 'Tab' }] },
  { name: 'snippet choice', value: 'co',
    provider: { items: [{
      label: 'color', kind: 28, insertText: 'color: ${1|red,green,blue|};$0',
      insertTextRules: 4,
    }] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }, { key: 'ArrowDown' }, { key: 'Enter' }] },
  { name: 'snippet mirror', value: 'mi',
    provider: { items: [{
      label: 'mirror', kind: 28, insertText: '${1:name} = $1;$0', insertTextRules: 4,
    }] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }, { type: 'x' }, { key: 'Tab' }] },
  { name: 'additional text edits', value: 'al\n',
    provider: { items: [{
      label: 'alpha', kind: 1, insertText: 'alpha',
      additionalTextEdits: [{
        range: { startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 },
        text: 'import alpha;\n',
      }],
    }] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'insert vs replace range', value: 'alpha',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'accept alternative replaces', value: 'alpha',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Shift+Enter' }] },
  { name: 'insert mode replace', value: 'alpha',
    options: { suggest: { insertMode: 'replace' } },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'commit character', value: 'al',
    provider: { items: [{
      label: 'alpha', kind: 1, insertText: 'alpha', commitCharacters: ['.'],
    }] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { type: '.' }] },
  { name: 'accept on enter off', value: 'al',
    options: { acceptSuggestionOnEnter: 'off' },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'accept on enter smart', value: 'alpha',
    options: { acceptSuggestionOnEnter: 'smart' },
    provider: { items: BASIC }, selections: [[1, 6, 1, 6]],
    steps: [{ type: ' ' }, { key: 'Backspace' }, { key: 'Enter' }] },
  { name: 'deprecated hidden', value: 'al',
    options: { suggest: { showDeprecated: false } },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger] },
  { name: 'kind filter show functions off', value: 'al',
    options: { suggest: { showFunctions: false } },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger] },
  { name: 'snippet suggestions top bottom none', value: 'a',
    options: { snippetSuggestions: 'top' },
    provider: { items: [
      { label: 'apple', kind: 4, insertText: 'apple' },
      { label: 'avocado', kind: 28, insertText: 'avocado', insertTextRules: 4 },
    ] },
    selections: [[1, 2, 1, 2]],
    steps: [trigger,
      { eval: "editor.updateOptions({ snippetSuggestions: 'bottom' })" }, trigger,
      { eval: "editor.updateOptions({ snippetSuggestions: 'none' })" }, trigger] },
  { name: 'selection mode never', value: '',
    options: { suggest: { selectionMode: 'never' } },
    provider: { items: BASIC }, selections: [[1, 1, 1, 1]],
    steps: [{ type: 'a' }, { key: 'ArrowDown' }, { key: 'Enter' }] },
  { name: 'tab completion', value: 'al',
    options: { tabCompletion: 'on' },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [{ key: 'Tab' }, { key: 'Tab' }, { key: 'Shift+Tab' }] },
  { name: 'mouse click row', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { clickRow: 1 }] },
  { name: 'no suggestions message', value: 'zz',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger] },
  { name: 'frozen when filtered empty', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { type: 'z' }, { key: 'Backspace' }] },
  { name: 'filter as you type', value: '',
    provider: { items: BASIC }, selections: [[1, 1, 1, 1]],
    steps: [trigger, { type: 'a' }, { type: 'l' }, { type: 'p' }, { key: 'Backspace' }] },
  { name: 'command retrigger', value: 'al',
    provider: { items: [{
      label: 'alpha', kind: 1, insertText: 'alpha.',
      command: { id: 'editor.action.triggerSuggest' },
    }] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'Enter' }] },
  { name: 'color item', value: '#f',
    provider: { items: [
      { label: '#ff0000', kind: 19, insertText: '#ff0000' },
      { label: '#00ff00', kind: 22, insertText: '#00ff00' },
    ] },
    selections: [[1, 3, 1, 3]],
    steps: [trigger] },
  { name: 'reset suggest size action', value: 'al',
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { trigger: ['editor.action.resetSuggestSize'] }] },
  { name: 'overtyping capturer snippet selected text', value: 'hello',
    provider: { triggerCharacters: ['.'], items: [{
      label: 'wrap', kind: 28, insertText: '[$TM_SELECTED_TEXT]$0',
      insertTextRules: 4,
    }] },
    selections: [[1, 1, 1, 6]],
    steps: [{ type: '.' }, { key: 'Enter' }] },

  { name: 'suggest preview ghost', value: 'al',
    options: { suggest: { preview: true } },
    provider: { items: BASIC }, selections: [[1, 3, 1, 3]],
    steps: [trigger, { key: 'ArrowDown' }, { key: 'Escape' }] },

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
    else if (step.clickRow !== undefined) {
      const point = await page.evaluate(([s, i]) => window.rowPoint(s, i), [side, step.clickRow]);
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
    await page.waitForTimeout(step.wait ?? 300);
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/suggest-page.html`);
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
  console.log(`suggest: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
