// Milestone 7 go-to conformance: Monaco vs Rustaco on one page
// (goto-page.html). Each case registers the same definition,
// declaration, type-definition, implementation, reference and
// document-symbol providers over the same two models, opens both
// editors with the same selections, runs the same scripted steps
// (the navigation commands and keybindings, the peek widget, the
// quick outline, the definition link, the context menu) and
// compares the model, selections, actions, options, peek and
// outline DOM, decorations, menu entries and the provider/event
// trace after every step.
//
//   node tests/conformance/goto-run.cjs [filter]  # exit 1 on mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8799);
const FILTER = process.argv[2] || '';

const MAIN = 'function foo() {}\nconst x = foo();\nfoo();\nclass Bar { method() { return foo();}}';
const OTHER = 'export function foo() {}\nfoo();';
const loc = (uri, sl, sc, el, ec, extra = {}) => ({
  uri, range: [sl, sc, el, ec], ...extra,
});
const DEFS = [
  loc('main', 1, 10, 1, 13),
  loc('other', 1, 17, 1, 20),
  loc('main', 4, 7, 4, 10),
];
const REFS = [
  loc('main', 1, 10, 1, 13),
  loc('main', 2, 11, 2, 14),
  loc('other', 2, 1, 2, 4),
];
const SYMBOLS = [
  { name: 'foo', kind: 11, range: [1, 1, 1, 18], selectionRange: [1, 10, 1, 13] },
  { name: 'Bar', kind: 4, tags: [1], range: [4, 1, 4, 45], selectionRange: [4, 7, 4, 10],
    children: [
      { name: 'method', kind: 5, range: [4, 13, 4, 43], selectionRange: [4, 13, 4, 19] },
    ] },
  { name: 'x', kind: 12, range: [2, 1, 2, 17], selectionRange: [2, 7, 2, 8] },
];
const base = {
  value: MAIN,
  otherValue: OTHER,
  selections: [[2, 12, 2, 12]],
  providers: {
    definition: [{ locations: DEFS }],
    references: [{ locations: REFS }],
    symbols: [{ symbols: SYMBOLS }],
  },
};
const only = (providers) => ({ ...base, providers });

const cases = [
  { name: 'single definition jump f12',
    ...only({ definition: [{ locations: [loc('main', 1, 10, 1, 13)] }] }),
    steps: [{ key: 'F12' }] },
  { name: 'single definition other model no opener',
    ...only({ definition: [{ locations: [loc('other', 1, 17, 1, 20)] }] }),
    steps: [{ key: 'F12' }] },
  { name: 'single definition other model with opener',
    ...only({ definition: [{ locations: [loc('other', 1, 17, 1, 20)] }] }),
    opener: true,
    steps: [{ key: 'F12' }] },
  { name: 'multiple definitions peek navigate escape', ...base,
    steps: [{ key: 'F12' }, { key: 'ArrowDown' }, { key: 'F4' },
      { key: 'Shift+F4' }, { key: 'Enter' }, { key: 'Escape' }] },
  { name: 'peek definition single enter escape',
    ...only({ definition: [{ locations: [loc('main', 1, 10, 1, 13)] }] }),
    steps: [{ trigger: ['editor.action.peekDefinition'] },
      { key: 'Enter' }, { key: 'Escape' }] },
  { name: 'peek references trigger row click double click', ...base,
    steps: [{ trigger: ['editor.action.referenceSearch.trigger'] },
      { clickPeekRow: 2 }, { clickPeekRow: 2, detail: 2 }] },
  { name: 'references shift f12 compact single jump',
    ...only({ references: [{ byIncludeDeclaration: {
      true: [loc('main', 1, 10, 1, 13), loc('main', 2, 11, 2, 14)],
      false: [loc('main', 2, 11, 2, 14)],
    } }] }),
    selections: [[1, 11, 1, 11]],
    steps: [{ key: 'Shift+F12' }] },
  { name: 'references compact keeps pair peek',
    ...only({ references: [{ byIncludeDeclaration: {
      true: [loc('main', 1, 10, 1, 13), loc('main', 3, 1, 3, 4)],
      false: [loc('main', 2, 11, 2, 14), loc('main', 3, 1, 3, 4)],
    } }] }),
    steps: [{ key: 'Shift+F12' }, { key: 'Escape' }] },
  { name: 'no provider keys and context menu',
    ...only({}),
    steps: [{ key: 'F12' }, { key: 'Shift+F12' }, { key: 'Control+F12' },
      { contextMenuAt: [2, 12] }, { key: 'Escape' }] },
  { name: 'empty definition message escape',
    ...only({ definition: [{ result: 'empty' }] }),
    steps: [{ key: 'F12' }, { key: 'Escape' }] },
  { name: 'null declaration message',
    ...only({ declaration: [{ result: 'null' }] }),
    steps: [{ trigger: ['editor.action.revealDeclaration'] },
      { key: 'ArrowRight' }] },
  { name: 'alternative command at definition',
    ...only({
      definition: [{ locations: [loc('main', 1, 10, 1, 13)] }],
      references: [{ locations: REFS }],
    }),
    selections: [[1, 11, 1, 11]],
    steps: [{ key: 'F12' }, { key: 'Escape' }] },
  { name: 'multiple definitions goto mode next symbol',
    ...base, options: { gotoLocation: { multipleDefinitions: 'goto' } },
    steps: [{ key: 'F12' }, { key: 'F12' }, { key: 'F12' }, { key: 'Escape' }] },
  { name: 'multiple definitions goto and peek',
    ...base, options: { gotoLocation: { multipleDefinitions: 'gotoAndPeek' } },
    steps: [{ key: 'F12' }, { key: 'Escape' }] },
  { name: 'implementation ctrl f12 and peek implementation',
    ...only({ implementation: [{ locations: [loc('main', 4, 7, 4, 10)] }] }),
    steps: [{ key: 'Control+F12' },
      { setSelections: [[2, 12, 2, 12]] },
      { key: 'Control+Shift+F12' }, { key: 'Escape' }] },
  { name: 'type definition and declaration triggers',
    ...only({
      typeDefinition: [{ locations: [loc('main', 4, 7, 4, 10)] }],
      declaration: [{ locations: [loc('main', 1, 10, 1, 13)] }],
    }),
    steps: [{ trigger: ['editor.action.goToTypeDefinition'] },
      { setSelections: [[2, 12, 2, 12]] },
      { trigger: ['editor.action.revealDeclaration'] }] },
  { name: 'quick outline open filter accept', ...base,
    selections: [[4, 15, 4, 15]],
    steps: [{ key: 'Control+Shift+O' }, { type: 'met' }, { key: 'Enter' }] },
  { name: 'quick outline category mode escape', ...base,
    steps: [{ key: 'Control+Shift+O' }, { type: ':' }, { key: 'Escape' }] },
  { name: 'quick outline no provider',
    ...only({}),
    steps: [{ key: 'Control+Shift+O' },
      { trigger: ['editor.action.quickOutline'] }] },
  { name: 'quick outline empty symbols',
    ...only({ symbols: [{ symbols: [] }] }),
    steps: [{ key: 'Control+Shift+O' }, { type: 'zzz' }, { key: 'Escape' }] },
  { name: 'definition link ctrl hover click peek', ...base,
    steps: [{ ctrlHover: [2, 12] }, { ctrlClick: [2, 12] }, { key: 'Escape' }] },
  { name: 'definition link single click jump',
    ...only({ definition: [{ locations: [loc('main', 1, 10, 1, 13)] }] }),
    steps: [{ ctrlHover: [2, 12] }, { ctrlClick: [2, 12] }] },
  { name: 'definition link opens in peek option',
    ...only({ definition: [{ locations: [loc('main', 1, 10, 1, 13)] }] }),
    options: { definitionLinkOpensInPeek: true },
    steps: [{ ctrlClick: [2, 12] }, { key: 'Escape' }] },
  { name: 'context menu entries peek submenu click definition', ...base,
    steps: [{ contextMenuAt: [2, 12] }, { hoverMenuItem: 'Peek' },
      { clickMenuItem: 'Go to Definition' }, { key: 'Escape' }] },
  { name: 'duplicate unsorted definitions dedupe peek',
    ...only({ definition: [{ locations: [
      loc('other', 2, 1, 2, 4),
      loc('main', 4, 7, 4, 10),
      loc('main', 1, 10, 1, 13),
      loc('main', 1, 10, 1, 13),
    ] }] }),
    steps: [{ key: 'F12' }, { key: 'Escape' }] },
  { name: 'location link target and origin ranges',
    ...only({ definition: [{ locations: [
      loc('main', 1, 1, 1, 18, {
        targetSelectionRange: [1, 10, 1, 13],
        originSelectionRange: [2, 11, 2, 14],
      }),
    ] }] }),
    steps: [{ ctrlHover: [2, 12] }, { key: 'F12' }] },
  { name: 'async provider cancelled by cursor move',
    ...only({ definition: [{ locations: [loc('main', 1, 10, 1, 13)], delayMs: 200 }] }),
    steps: [{ key: 'F12', wait: 60 }, { key: 'ArrowRight', wait: 500 }] },
  { name: 'peek widget default focus editor', ...base,
    options: { peekWidgetDefaultFocus: 'editor' },
    steps: [{ key: 'F12' }, { key: 'F4' }, { key: 'Escape' }] },
  { name: 'peek definition linux ctrl shift f10', ...base,
    steps: [{ key: 'Control+Shift+F10' }, { key: 'Escape' },
      { key: 'Alt+F12' }] },
  { name: 'provider selector mismatch and star',
    ...only({ definition: [
      { selector: 'javascript', locations: [loc('main', 4, 7, 4, 10)] },
      { selector: '*', locations: [loc('main', 1, 10, 1, 13)] },
    ] }),
    steps: [{ key: 'F12' }] },
  { name: 'dispose providers then f12', ...base,
    steps: [{ eval: 'window.disposeProviders(window.__side)' },
      { key: 'F12' }] },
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
  let ctrlHeld = false;
  for (const step of c.steps) {
    if (step.key) await page.keyboard.press(step.key);
    else if (step.type) await page.keyboard.type(step.type);
    else if (step.setSelections) {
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
    } else if (step.hoverMenuItem) {
      const point = await page.evaluate(
        ([s, text]) => window.menuItemPoint(s, text), [side, step.hoverMenuItem]);
      if (point) await page.mouse.move(point[0], point[1]);
      await page.waitForTimeout(350);
    } else if (step.clickMenuItem) {
      const point = await page.evaluate(
        ([s, text]) => window.menuItemPoint(s, text), [side, step.clickMenuItem]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickPeekRow !== undefined) {
      const point = await page.evaluate(
        ([s, index]) => window.peekRowPoint(s, index), [side, step.clickPeekRow]);
      if (point) {
        await page.mouse.click(point[0], point[1],
          { clickCount: step.detail ?? 1 });
      }
    } else if (step.clickOutlineRow !== undefined) {
      const point = await page.evaluate(
        ([s, index]) => window.outlineRowPoint(s, index),
        [side, step.clickOutlineRow]);
      if (point) {
        await page.mouse.click(point[0], point[1],
          { clickCount: step.detail ?? 1 });
      }
    } else if (step.ctrlHover || step.ctrlClick || step.ctrlAltClick) {
      const [line, column] = step.ctrlHover ?? step.ctrlClick ?? step.ctrlAltClick;
      const point = await page.evaluate(
        ([s, [l, col]]) => window.pointAt(s, l, col), [side, [line, column]]);
      if (!ctrlHeld) await page.keyboard.down('Control');
      ctrlHeld = true;
      if (step.ctrlAltClick) await page.keyboard.down('Alt');
      await page.mouse.move(point[0], point[1]);
      await page.waitForTimeout(250);
      if (!step.ctrlHover) {
        await page.mouse.click(point[0], point[1]);
        if (step.ctrlAltClick) await page.keyboard.up('Alt');
        await page.keyboard.up('Control');
        ctrlHeld = false;
      }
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
    if (ctrlHeld && !c.steps[c.steps.indexOf(step) + 1]?.ctrlClick
      && !c.steps[c.steps.indexOf(step) + 1]?.ctrlAltClick) {
      await page.keyboard.up('Control');
      ctrlHeld = false;
    }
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/goto-page.html`);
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
  console.log(`goto: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
