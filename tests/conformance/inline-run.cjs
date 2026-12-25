#!/usr/bin/env node
// Milestone 7 inline completions gate: same providers and scripted
// steps in Monaco and Rustaco (inline-page.html); value, selections,
// ghost text, additional lines, toolbar, suggest state and provider
// trace must match. Exit 1 on mismatch.
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');

const PORT = process.env.PORT || 8351;
const ROOT = path.resolve(__dirname, '..', '..');

const CASES = [
  {
    name: 'automatic ghost text on type and Tab accept',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    providers: [{ results: [
      { items: [{ insertText: 'console.log', range: [1, 1, 1, 4] }] },
      { items: [{ insertText: 'console.log', range: [1, 1, 1, 5] }] },
      { items: [] },
    ] }],
    steps: [
      { type: 's', wait: 400 },
      { key: 'Tab', wait: 400 },
    ],
  },
  {
    name: 'explicit trigger, next and previous, hide',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    providers: [{ items: [
      { insertText: 'console', range: [1, 1, 1, 4] },
      { insertText: 'const', range: [1, 1, 1, 4] },
      { insertText: 'continue', range: [1, 1, 1, 4] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { trigger: 'editor.action.inlineSuggest.showNext', wait: 300 },
      { key: 'Alt+]', wait: 300 },
      { key: 'Alt+[', wait: 300 },
      { key: 'Escape', wait: 300 },
    ],
  },
  {
    name: 'multiline ghost text and accept',
    value: 'function f() {',
    selections: [[1, 15, 1, 15]],
    providers: [{ items: [{
      insertText: '\n  return 1;\n}',
      range: [1, 15, 1, 15],
    }] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { trigger: 'editor.action.inlineSuggest.commit', wait: 400 },
    ],
  },
  {
    name: 'partial accept word and line',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    providers: [{ results: [
      { items: [{ insertText: 'console.log(value)\nnext line', range: [1, 1, 1, 4] }] },
      { items: [{ insertText: 'console.log(value)\nnext line', range: [1, 1, 1, 8] }] },
      { items: [{ insertText: 'console.log(value)\nnext line', range: [1, 1, 1, 12] }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { trigger: 'editor.action.inlineSuggest.acceptNextWord', wait: 400 },
      { trigger: 'editor.action.inlineSuggest.acceptNextLine', wait: 400 },
    ],
  },
  {
    name: 'subword ghost around existing text, prefix mode',
    value: 'if ()',
    selections: [[1, 5, 1, 5]],
    providers: [{ items: [{ insertText: 'if (x) {}', range: [1, 1, 1, 6] }] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { updateOptions: { inlineSuggest: { mode: 'prefix' } }, wait: 300 },
      { updateOptions: { inlineSuggest: { mode: 'subword' } }, wait: 300 },
    ],
  },
  {
    name: 'enabled off, showToolbar always, fontFamily and warning',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    options: { inlineSuggest: { enabled: false } },
    providers: [{ items: [{
      insertText: 'console', range: [1, 1, 1, 4], warning: 'Careful',
    }, {
      insertText: 'const', range: [1, 1, 1, 4],
    }] }],
    steps: [
      { type: 's', wait: 300 },
      { updateOptions: { inlineSuggest: { enabled: true, showToolbar: 'always', fontFamily: 'Menlo' } }, wait: 300 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 400 },
      { updateOptions: { inlineSuggest: { showToolbar: 'never' } }, wait: 300 },
    ],
  },
  {
    name: 'command, additional edits and snippet',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    commands: ['test.inlineCommand'],
    providers: [{ results: [
      { items: [{
        insertText: 'console',
        range: [1, 1, 1, 4],
        command: { id: 'test.inlineCommand', title: 'Run', arguments: ['x'] },
        additionalTextEdits: [{ range: [1, 4, 1, 4], text: ';' }],
      }] },
      { items: [{ snippet: 'log($1)$0', range: [1, 1, 1, 8] }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { key: 'Tab', wait: 400 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { key: 'Tab', wait: 400 },
    ],
  },
  {
    name: 'default range, invisible and invalid items',
    value: 'hello world',
    selections: [[1, 6, 1, 6]],
    providers: [{ items: [
      { insertText: 'hello' },
      { insertText: 'hello there' },
      { insertText: 'xyz', range: [1, 1, 1, 6] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { trigger: 'editor.action.inlineSuggest.showNext', wait: 300 },
    ],
  },
  {
    name: 'provider change and change hint trigger',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    providers: [{ onDidChange: true, results: [
      { items: [{ insertText: 'console', range: [1, 1, 1, 4] }] },
      { items: [{ insertText: 'const', range: [1, 1, 1, 4] }] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { fireChange: [0, 'hint-data'], wait: 300 },
      { setSelections: [[1, 3, 1, 3]], wait: 400 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 400 },
    ],
  },
  {
    name: 'selector mismatch, star, groups and yieldsTo',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    providers: [
      { selector: 'typescript', items: [{ insertText: 'console', range: [1, 1, 1, 4] }] },
      { selector: '*', groupId: 'b', yieldsToGroupIds: ['a'],
        items: [{ insertText: 'const', range: [1, 1, 1, 4] }] },
      { groupId: 'a', items: [{ insertText: 'console', range: [1, 1, 1, 4] }] },
    ],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { trigger: 'editor.action.inlineSuggest.showNext', wait: 300 },
    ],
  },
  {
    name: 'cursor move stops, typing disagreeing hides',
    value: 'con\nsecond',
    selections: [[1, 4, 1, 4]],
    providers: [{ results: [
      { items: [{ insertText: 'console', range: [1, 1, 1, 4] }] },
      { items: [] },
      { items: [{ insertText: 'console', range: [1, 1, 1, 4] }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { setSelections: [[2, 3, 2, 3]], wait: 300 },
      { setSelections: [[1, 4, 1, 4]], wait: 200 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { type: 'x', wait: 500 },
    ],
  },
  {
    name: 'suggest augmentation preview',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    suggestItems: ['console'],
    providers: [{ items: [{ insertText: 'console.log', range: [1, 1, 1, 4] }] }],
    steps: [
      { trigger: 'editor.action.triggerSuggest', wait: 600 },
      { key: 'Tab', wait: 500 },
    ],
  },
  {
    name: 'quick suggestions wait for inline completions',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    options: { quickSuggestionsDelay: 200 },
    suggestItems: ['console', 'const'],
    providers: [{ results: [
      { items: [{ insertText: 'console.log', range: [1, 1, 1, 4] }] },
      { items: [] },
    ] }],
    steps: [
      { type: 's', wait: 700 },
      { key: 'Escape', wait: 300 },
      { type: 'x', wait: 900 },
    ],
  },
  {
    name: 'suppressSuggestions option',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    options: {
      inlineSuggest: { suppressSuggestions: true },
      quickSuggestions: { other: 'on', comments: 'off', strings: 'off' },
    },
    suggestItems: ['console'],
    providers: [{ items: [{ insertText: 'console.log', range: [1, 1, 1, 4] }] }],
    steps: [
      { type: 's', wait: 700 },
    ],
  },
  {
    name: 'dispose providers and readOnly',
    value: 'con',
    selections: [[1, 4, 1, 4]],
    providers: [{ items: [{ insertText: 'console', range: [1, 1, 1, 4] }] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
      { eval: 'disposeProviders', wait: 300 },
      { updateOptions: { readOnly: true }, wait: 200 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 300 },
    ],
  },
  {
    name: 'inline edit word replacement accept and reject',
    value: 'const x = foo;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ results: [
      { items: [{ insertText: 'bar', range: [1, 11, 1, 14], isInlineEdit: true }] },
      { items: [] },
      { items: [{ insertText: 'baz', range: [1, 11, 1, 14], isInlineEdit: true }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Tab', wait: 500 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Escape', wait: 400 },
    ],
  },
  {
    name: 'inline edit far away Tab jumps then accepts',
    value: 'a\nb\nc\nd\nconst x = foo;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ results: [
      { items: [{ insertText: 'bar', range: [5, 11, 5, 14], isInlineEdit: true }] },
      { items: [] },
    ] }],
    steps: [
      { type: ' ', wait: 200 },
      { key: 'Backspace', wait: 600 },
      { key: 'Tab', wait: 500 },
      { key: 'Tab', wait: 500 },
    ],
  },
  {
    name: 'inline edit deletion and insertion',
    value: 'const x = foo + 0;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ results: [
      { items: [{ insertText: '', range: [1, 14, 1, 18], isInlineEdit: true }] },
      { items: [{ insertText: ' + 1', range: [1, 14, 1, 14], isInlineEdit: true }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Tab', wait: 500 },
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Tab', wait: 500 },
    ],
  },
  {
    name: 'inline edit line replacement',
    value: 'a();\nb();\nc();',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ results: [
      { items: [{ insertText: 'x();\ny();', range: [2, 1, 2, 5], isInlineEdit: true }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 600 },
      { key: 'Tab', wait: 600 },
    ],
  },
  {
    name: 'inline edit collapsed jumps then accepts',
    value: 'const x = foo;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    options: { inlineSuggest: { edits: { showCollapsed: true } } },
    providers: [{ results: [
      { items: [{ insertText: 'bar', range: [1, 11, 1, 14], isInlineEdit: true }] },
      { items: [] },
    ] }],
    steps: [
      { type: ' ', wait: 200 },
      { key: 'Backspace', wait: 600 },
      { key: 'Tab', wait: 500 },
      { key: 'Tab', wait: 500 },
    ],
  },
  {
    name: 'jump to position item',
    value: 'a\nb\nc\nd\ne',
    selections: [[1, 1, 1, 1]],
    providers: [{ results: [
      { items: [{ jumpToPosition: [4, 1] }] },
      { items: [] },
    ] }],
    steps: [
      { type: ' ', wait: 200 },
      { key: 'Backspace', wait: 600 },
      { key: 'Tab', wait: 500 },
    ],
  },
  {
    name: 'hint only item',
    value: 'const x = 1;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ items: [{
      hintOnly: true,
      hint: { content: 'hint text', style: 1, range: [1, 1, 1, 6] },
    }] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Tab', wait: 400 },
      { key: 'Escape', wait: 400 },
    ],
  },
  {
    name: 'cross file inline edit is not shown standalone',
    value: 'const x = 1;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ items: [{
      insertText: 'bar', range: [1, 1, 1, 6], isInlineEdit: true,
      uri: 'file:///other.txt',
    }] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
    ],
  },
  {
    name: 'completeBracketPairs',
    value: '',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    providers: [{ results: [
      { items: [{ insertText: 'foo(', completeBracketPairs: true }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Tab', wait: 500 },
    ],
  },
  {
    name: 'inline edits disabled',
    value: 'const x = foo;',
    language: 'javascript',
    selections: [[1, 1, 1, 1]],
    options: { inlineSuggest: { edits: { enabled: false } } },
    providers: [{ items: [{
      insertText: 'bar', range: [1, 11, 1, 14], isInlineEdit: true,
    }] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
    ],
  },
  {
    name: 'secondary cursor ghost text',
    value: 'con\ncon',
    selections: [[1, 4, 1, 4], [2, 4, 2, 4]],
    providers: [{ results: [
      { items: [{ insertText: 'console', range: [1, 1, 1, 4] }] },
      { items: [] },
    ] }],
    steps: [
      { trigger: 'editor.action.inlineSuggest.trigger', wait: 500 },
      { key: 'Tab', wait: 500 },
    ],
  },

];

function diff(a, b, at = '') {
  const out = [];
  if (JSON.stringify(a) === JSON.stringify(b)) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      out.push(...diff(a[key], b[key], at ? `${at}.${key}` : key));
    }
    return out;
  }
  out.push(`${at}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
  return out;
}

async function runCase(page, side, c) {
  await page.evaluate(([s, cc]) => window.openCase(s, cc), [side, c]);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps ?? []) {
    await page.evaluate(() => window.clearTrace());
    if (step.type) {
      await page.keyboard.type(step.type);
    } else if (step.key) {
      await page.keyboard.press(step.key);
    } else if (step.trigger) {
      const [id, payload] = Array.isArray(step.trigger)
        ? step.trigger : [step.trigger, undefined];
      await page.evaluate(([s, i, pl]) => window.editor(s).trigger('test', i, pl),
        [side, id, payload]);
    } else if (step.updateOptions) {
      await page.evaluate(([s, o]) => window.editor(s).updateOptions(o),
        [side, step.updateOptions]);
    } else if (step.setSelections) {
      await page.evaluate(([s, sels]) => {
        const editor = window.editor(s);
        editor.focus();
        editor.setSelections(sels.map(([al, ac, pl, pc]) => ({
          selectionStartLineNumber: al, selectionStartColumn: ac,
          positionLineNumber: pl, positionColumn: pc,
        })));
      }, [side, step.setSelections]);
    } else if (step.fireChange) {
      await page.evaluate(([s, index, data]) => window.fireChange(s, index, data),
        [side, step.fireChange[0], step.fireChange[1]]);
    } else if (step.eval === 'disposeProviders') {
      await page.evaluate((s) => window.disposeProviders(s), side);
    }
    await page.waitForTimeout(step.wait ?? 400);
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
  }
  await page.evaluate((s) => window.close(s), side);
  return snapshots;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  try {
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage({ viewport: { width: 900, height: 700 } });
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/inline-page.html`);
    await page.evaluate(() => window.ready);
    let failures = 0;
    const only = process.argv[2];
    let ran = 0;
    for (const c of CASES) {
      if (only && !c.name.includes(only)) continue;
      ran++;
      const monaco = await runCase(page, 'monaco', c);
      const rustaco = await runCase(page, 'rustaco', c);
      const diffs = diff(monaco, rustaco);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${c.name}`);
        for (const d of diffs.slice(0, 16)) console.log(' ', d.slice(0, 2000));
      } else {
        console.log(`ok ${c.name}`);
      }
    }
    await browser.close();
    console.log(`${ran} cases, ${failures} failing`);
    process.exit(failures ? 1 : 0);
  } finally {
    server.kill();
  }
}

main().catch((e) => { console.error(e); process.exit(1); });
