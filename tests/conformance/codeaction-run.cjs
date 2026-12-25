// Milestone 7 code-action conformance: Monaco vs Rustaco on one page
// (codeaction-page.html). Each case registers the same code action
// providers (metadata, documentation, resolve behaviour, test
// commands), markers and options, opens both editors with the same
// value and selections, runs the same scripted steps (cursor moves,
// commands and keybindings, menu keyboard/mouse, the lightbulb and
// gutter, the hover Quick Fix) and compares the lightbulb, menu and
// message DOM (classes, rows, ARIA, geometry), the gutter/highlight
// decorations, focus, the actions, the lightbulb option and the
// provider/event trace after every step.
//
//   node tests/conformance/codeaction-run.cjs [filter]  # exit 1 on mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8797);
const FILTER = process.argv[2] || '';

const range = (sl, sc, el, ec) => ({
  startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec,
});
const edit = (r, text, resource = '$model') => ({
  edits: [{ resource, textEdit: { range: r, text } }],
});
const VALUE = 'first line\n    alpha beta\nthird line';
const MARKER = [{ severity: 8, message: 'bad', ...range(2, 5, 2, 10) }];
const DIAG = [{ severity: 8, message: 'bad', ...range(2, 5, 2, 10) }];
const DEFAULT_ACTIONS = [
  { title: 'Fix alpha', kind: 'quickfix', isPreferred: true, diagnostics: DIAG,
    edit: edit(range(2, 5, 2, 10), 'ALPHA') },
  { title: 'Extract thing', kind: 'refactor.extract' },
  { title: 'Inline thing', kind: 'refactor.inline', disabled: 'Cannot inline here' },
  { title: 'Organize imports', kind: 'source.organizeImports' },
  { title: 'Source all', kind: 'source' },
  { title: 'Mystery', kind: 'custom.thing' },
  { title: 'No kind' },
];
const DEFAULT_PROVIDER = {
  actions: DEFAULT_ACTIONS,
  metadata: {
    providedCodeActionKinds: ['quickfix', 'refactor', 'source', 'custom'],
    documentation: [
      { kind: 'quickfix', command: { id: 'test.learnFixes', title: 'Learn fixes', tooltip: 'tip' } },
      { kind: 'source', command: { id: 'test.learnSource', title: 'Learn source' } },
    ],
  },
};
const base = {
  value: VALUE, markers: MARKER, selections: [[2, 6, 2, 6]],
  providers: [DEFAULT_PROVIDER],
};
const move = (line, column, wait = 650) => ({ setSelection: [line, column], wait });
const quickFix = { key: 'Control+.' };
const escape = { key: 'Escape' };

const cases = [
  { name: 'lightbulb appears after cursor move', ...base,
    steps: [move(2, 7), move(2, 8)] },
  { name: 'quick fix menu keyboard navigation', ...base,
    steps: [quickFix, { key: 'ArrowDown' }, { key: 'ArrowDown' },
      { key: 'ArrowDown' }, { key: 'ArrowUp' }, escape] },
  { name: 'apply edit with enter', ...base,
    steps: [quickFix, { key: 'Enter', wait: 1000 }] },
  { name: 'apply command by clicking row', ...base,
    providers: [{ actions: [
      { title: 'Run thing', kind: 'quickfix',
        command: { id: 'test.run', title: 'Run thing', arguments: [42, 'x'] } },
      ...DEFAULT_ACTIONS,
    ], metadata: DEFAULT_PROVIDER.metadata }],
    steps: [quickFix, { clickMenuRow: 2, wait: 1000 }] },
  { name: 'resolve lazy edit', ...base,
    providers: [{ actions: [
      { title: 'Lazy fix', kind: 'quickfix', isPreferred: true, diagnostics: DIAG },
    ], metadata: { providedCodeActionKinds: ['quickfix'] },
    resolveActions: {
      'Lazy fix': { title: 'Lazy fix', kind: 'quickfix',
        edit: edit(range(2, 5, 2, 10), 'LAZY') },
    } }],
    steps: [quickFix, { key: 'Enter', wait: 1000 }] },
  { name: 'resolve command is not copied', ...base,
    providers: [{ actions: [
      { title: 'Lazy command', kind: 'quickfix' },
    ], metadata: { providedCodeActionKinds: ['quickfix'] },
    resolveActions: {
      'Lazy command': { title: 'Lazy command', kind: 'quickfix',
        command: { id: 'test.run', title: 'Run' } },
    }, commands: ['test.run'] }],
    steps: [quickFix, { key: 'Enter', wait: 1000 }] },
  { name: 'refactor menu show disabled', ...base,
    steps: [
      { trigger: ['editor.action.refactor'] },
      { clickActionBar: 0 },
      { key: 'ArrowDown' },
      { clickMenuRow: 4 },
      { clickActionBar: 0 },
      escape,
    ] },
  { name: 'source action menu', ...base,
    steps: [{ trigger: ['editor.action.sourceAction'] }, escape] },
  { name: 'organize imports auto applies single', ...base,
    providers: [{ actions: [
      { title: 'Organize imports', kind: 'source.organizeImports',
        edit: edit(range(1, 1, 1, 6), 'FIRST') },
    ], metadata: { providedCodeActionKinds: ['source'] } }],
    steps: [{ key: 'Shift+Alt+o', wait: 1000 }] },
  { name: 'auto fix preferred only applies', ...base,
    providers: [{ actions: [
      { title: 'Plain fix', kind: 'quickfix', edit: edit(range(2, 5, 2, 10), 'PLAIN') },
      { title: 'Preferred fix', kind: 'quickfix', isPreferred: true,
        edit: edit(range(2, 5, 2, 10), 'PREF') },
    ], metadata: { providedCodeActionKinds: ['quickfix'] } }],
    steps: [{ key: 'Alt+Shift+.', wait: 1000 }] },
  { name: 'code action command arguments', ...base,
    steps: [
      { trigger: ['editor.action.codeAction', { kind: 'refactor.extract', apply: 'never' }] },
      escape,
      { trigger: ['editor.action.codeAction', { kind: 'quickfix', apply: 'first' }], wait: 1000 },
    ] },
  { name: 'provided kinds filtering', ...base,
    providers: [
      { actions: [{ title: 'Fix only', kind: 'quickfix' }],
        metadata: { providedCodeActionKinds: ['quickfix'] } },
      { actions: [{ title: 'Extract only', kind: 'refactor.extract' }],
        metadata: { providedCodeActionKinds: ['refactor'] } },
    ],
    steps: [
      { trigger: ['editor.action.refactor'] },
      escape,
      { trigger: ['editor.action.sourceAction'], wait: 650 },
      { key: 'Escape' },
    ] },
  { name: 'nearby quick fix on marker line', ...base,
    selections: [[2, 15, 2, 15]],
    providers: [{ actions: [
      { title: 'Fix alpha', kind: 'quickfix', isPreferred: true, diagnostics: DIAG,
        edit: edit(range(2, 5, 2, 10), 'ALPHA') },
    ], metadata: { providedCodeActionKinds: ['quickfix'] }, onlyWhenMarkers: true }],
    steps: [quickFix, escape] },
  { name: 'no actions message and cursor closes', ...base,
    providers: [{ empty: true, metadata: { providedCodeActionKinds: ['quickfix'] } }],
    steps: [quickFix, move(2, 7)] },
  { name: 'lightbulb off manual menu still shows', ...base,
    options: { lightbulb: { enabled: 'off' } },
    steps: [move(2, 7), quickFix, escape] },
  { name: 'lightbulb on empty line', value: 'alpha beta\n\ngamma delta',
    selections: [[2, 1, 2, 1]], options: { lightbulb: { enabled: 'on' }, glyphMargin: false },
    providers: [{ actions: [{ title: 'Fix', kind: 'quickfix' }],
      metadata: { providedCodeActionKinds: ['quickfix'] } }],
    steps: [move(3, 2), move(2, 1)] },
  { name: 'onCode whitespace enclosed hides', ...base,
    steps: [move(2, 7), move(2, 3), move(2, 7)] },
  { name: 'gutter lightbulb and click', value: 'first line\nalpha beta\nthird line',
    markers: [{ severity: 8, message: 'bad', ...range(2, 1, 2, 6) }],
    selections: [[2, 3, 2, 3]], options: { glyphMargin: true },
    providers: [{ actions: [
      { title: 'Fix alpha', kind: 'quickfix', isPreferred: true,
        diagnostics: [{ severity: 8, message: 'bad', ...range(2, 1, 2, 6) }],
        edit: edit(range(2, 1, 2, 6), 'ALPHA') },
      { title: 'Extract thing', kind: 'refactor.extract' },
    ], metadata: { providedCodeActionKinds: ['quickfix', 'refactor'] } }],
    steps: [move(2, 4), { clickGlyph: 2 }, escape] },
  { name: 'sorting preferred diagnostics ai', ...base,
    providers: [{ actions: [
      { title: 'Plain', kind: 'quickfix' },
      { title: 'Preferred', kind: 'quickfix', isPreferred: true },
      { title: 'Diag', kind: 'quickfix', diagnostics: DIAG },
      { title: 'Diag preferred', kind: 'quickfix', isPreferred: true, diagnostics: DIAG },
      { title: 'AI diag preferred', kind: 'quickfix', isPreferred: true,
        isAI: true, diagnostics: DIAG },
    ], metadata: { providedCodeActionKinds: ['quickfix'] } }],
    steps: [move(2, 7), quickFix, escape] },
  { name: 'documentation action bar command', ...base,
    steps: [quickFix, { clickActionBar: 0 }, escape] },
  { name: 'read only no lightbulb or menu', ...base,
    options: { readOnly: true },
    steps: [move(2, 7), quickFix] },
  { name: 'hover quick fix opens menu and applies', ...base,
    steps: [
      { trigger: ['editor.action.showHover'], wait: 800 },
      { clickStatus: 1 },
      { key: 'Enter', wait: 1000 },
    ] },
  { name: 'workspace edit across models', ...base,
    otherModel: { value: 'other alpha\nsecond line', uri: 'file:///other.txt' },
    providers: [{ actions: [
      { title: 'Fix both', kind: 'quickfix', isPreferred: true, diagnostics: DIAG,
        edit: { edits: [
          { resource: '$model', textEdit: { range: range(2, 5, 2, 10), text: 'ALPHA' } },
          { resource: '$other', textEdit: { range: range(1, 7, 1, 12), text: 'BETA' } },
        ] } },
    ], metadata: { providedCodeActionKinds: ['quickfix'] } }],
    steps: [quickFix, { key: 'Enter', wait: 1000 }] },
  { name: 'provider throws and async order', ...base,
    providers: [
      { throws: true, metadata: { providedCodeActionKinds: ['quickfix'] } },
      { delayMs: 200, actions: [{ title: 'Slow fix', kind: 'quickfix' }],
        metadata: { providedCodeActionKinds: ['quickfix'] } },
      { actions: [{ title: 'Fast fix', kind: 'quickfix' }],
        metadata: { providedCodeActionKinds: ['quickfix'] } },
    ],
    steps: [{ ...quickFix, wait: 900 }, escape] },
  { name: 'selection range passed to provider', ...base,
    selections: [[2, 5, 2, 10]],
    steps: [quickFix, escape, move(2, 7)] },
  { name: 'fix all auto applies', ...base,
    providers: [{ actions: [
      { title: 'Fix all things', kind: 'source.fixAll',
        edit: edit(range(2, 5, 2, 10), 'ALL') },
    ], metadata: { providedCodeActionKinds: ['source'] } }],
    steps: [{ trigger: ['editor.action.fixAll'], wait: 1000 }] },
  { name: 'notebook excluded from auto only', ...base,
    providers: [{ actions: [{ title: 'Notebook action', kind: 'notebook' }],
      metadata: { providedCodeActionKinds: ['notebook'] } }],
    steps: [move(2, 7), quickFix, escape] },
  { name: 'disabled only refactor menu', ...base,
    providers: [{ actions: [
      { title: 'Extract thing', kind: 'refactor.extract', disabled: 'Cannot extract' },
    ], metadata: { providedCodeActionKinds: ['refactor'] } }],
    steps: [
      { trigger: ['editor.action.refactor'] },
      { key: 'Enter' },
      escape,
    ] },
  { name: 'ai lightbulb auto runs single action', ...base,
    providers: [{ actions: [
      { title: 'AI fix', kind: 'quickfix', isAI: true,
        command: { id: 'test.ai', title: 'AI fix' } },
    ], metadata: { providedCodeActionKinds: ['quickfix'] } }],
    steps: [move(2, 7), { clickLightbulb: true, wait: 1000 }] },
  { name: 'disabled organize imports message', ...base,
    providers: [{ actions: [
      { title: 'Organize imports', kind: 'source.organizeImports',
        disabled: 'No imports to organize' },
    ], metadata: { providedCodeActionKinds: ['source'] } }],
    steps: [{ trigger: ['editor.action.organizeImports'] }, escape] },
  { name: 'lightbulb click menu has no action bar', ...base,
    steps: [move(2, 7), { clickLightbulb: true }, escape] },
  { name: 'menu mouse hover focuses row', ...base,
    steps: [quickFix, { hoverMenuRow: 3 }, { hoverMenuRow: 1 }, escape] },
  { name: 'marker change shows lightbulb', ...base,
    steps: [
      { setMarkers: [{ severity: 4, message: 'warn', ...range(2, 5, 2, 10) }], wait: 650 },
      { setMarkers: [], wait: 650 },
    ] },
  { name: 'refactor keybinding', ...base,
    steps: [{ key: 'Control+Shift+r' }, escape] },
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
    } else if (step.setMarkers) {
      await page.evaluate(([s, markers]) => {
        const editor = window.editor(s);
        // Both APIs expose setModelMarkers on the editor namespace
        // through the page's editor model owner.
        editor.getModel();
        window.setMarkers(s, markers);
      }, [side, step.setMarkers]);
    } else if (step.clickLightbulb) {
      const point = await page.evaluate((s) => window.lightbulbPoint(s), side);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickGlyph) {
      const point = await page.evaluate(
        ([s, line]) => window.glyphPoint(s, line), [side, step.clickGlyph]);
      await page.mouse.click(point[0], point[1]);
    } else if (step.clickMenuRow !== undefined) {
      const point = await page.evaluate(
        ([s, i]) => window.menuRowPoint(s, i), [side, step.clickMenuRow]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.hoverMenuRow !== undefined) {
      const point = await page.evaluate(
        ([s, i]) => window.menuRowPoint(s, i), [side, step.hoverMenuRow]);
      if (point) {
        await page.mouse.move(point[0] - 30, point[1]);
        await page.mouse.move(point[0], point[1], { steps: 3 });
      }
    } else if (step.clickActionBar !== undefined) {
      const point = await page.evaluate(
        ([s, i]) => window.actionBarPoint(s, i), [side, step.clickActionBar]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickStatus !== undefined) {
      const point = await page.evaluate(
        ([s, i]) => window.statusPoint(s, i), [side, step.clickStatus]);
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/codeaction-page.html`);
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
  console.log(`codeaction: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
