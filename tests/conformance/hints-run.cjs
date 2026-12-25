// Milestone 7 parameter hints / inlay hints / code lens conformance:
// Monaco vs Rustaco on one page (hints-page.html). Cases are labeled
// by feature; each registers the same providers, runs the same
// scripted steps and compares DOM, navigation, clicks, options,
// resolve behavior, decorations and provider trace after every step.
//
//   node tests/conformance/hints-run.cjs [filter]  # exit 1 on mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8799);
const FILTER = process.argv[2] || '';

const SIGS = [
  { label: 'foo(a: number, b: string): void', documentation: 'Foo docs',
    parameters: [
      { label: 'a: number', documentation: 'first param' },
      { label: 'b: string', documentation: { value: '**second** param' } },
    ] },
  { label: 'foo(a: number): void', documentation: { value: 'One arg *only*' },
    parameters: [{ label: [4, 13], documentation: 'only param' }] },
];
const signatureProvider = (extra = {}) => ({
  signatures: SIGS, activeSignature: 0, activeParameter: 0, ...extra,
});
const baseValue = 'foo(1, "x");\nconst value = compute(input);\nfunction compute(x) { return x; }';
const inlayHints = [
  { position: [2, 21], label: 'input:', kind: 2, paddingRight: true,
    tooltip: 'parameter name' },
  { position: [2, 7], label: ': number', kind: 1, tooltip: { value: 'inferred **type**' } },
  { position: [3, 18], label: [{ label: 'x: number', tooltip: 'part tip' }] },
];
const codelens = [
  { range: [1, 1, 1, 4], command: { id: 'test.refs', title: '2 references', tooltip: 'Show refs', arguments: [1] } },
  { range: [1, 5, 1, 6], command: { id: '', title: '$(check) done' } },
  { range: [3, 1, 3, 9], command: { id: 'test.run', title: 'Run $(play~spin) now' } },
];

const cases = [
  // Parameter hints.
  { name: 'parameter trigger char typing navigate escape',
    value: 'foo', selections: [[1, 4, 1, 4]],
    providers: { signature: [signatureProvider()] },
    steps: [{ type: '(' }, { key: 'ArrowDown' }, { key: 'ArrowDown' },
      { key: 'ArrowUp' }, { key: 'Escape' }] },
  { name: 'parameter manual invoke keybinding cycle off',
    value: baseValue, selections: [[1, 5, 1, 5]],
    options: { parameterHints: { enabled: true, cycle: false } },
    providers: { signature: [signatureProvider()] },
    steps: [{ key: 'Control+Shift+Space' }, { key: 'ArrowDown' },
      { key: 'ArrowDown' }] },
  { name: 'parameter retrigger comma and content change',
    value: 'foo(', selections: [[1, 5, 1, 5]],
    providers: { signature: [signatureProvider()] },
    steps: [{ trigger: ['editor.action.triggerParameterHints'] },
      { type: '1,' }, { type: ')' }, { key: 'Backspace' }] },
  { name: 'parameter enabled off manual still works',
    value: 'foo', selections: [[1, 4, 1, 4]],
    options: { parameterHints: { enabled: false, cycle: true } },
    providers: { signature: [signatureProvider()] },
    steps: [{ type: '(' }, { key: 'Control+Shift+Space' },
      { updateOptions: { parameterHints: { enabled: true, cycle: true } } },
      { type: ',' }] },
  { name: 'parameter empty throwing async selector dispose',
    value: 'foo(', selections: [[1, 5, 1, 5]],
    providers: { signature: [
      { selector: 'javascript', signatures: SIGS },
      { throws: 'nope' },
      { result: 'null' },
      signatureProvider({ delayMs: 80 }),
    ] },
    steps: [{ trigger: ['editor.action.triggerParameterHints'] },
      { eval: 'window.disposeProviders(window.__side)' },
      { key: 'Control+Shift+Space' }] },
  { name: 'parameter no signatures cancels',
    value: 'foo(', selections: [[1, 5, 1, 5]],
    providers: { signature: [{ signatures: [] }] },
    steps: [{ trigger: ['editor.action.triggerParameterHints'] }] },
  { name: 'parameter prev next buttons',
    value: 'foo(', selections: [[1, 5, 1, 5]],
    providers: { signature: [signatureProvider()] },
    steps: [{ trigger: ['editor.action.triggerParameterHints'] },
      { clickParameterButton: 'down' }, { clickParameterButton: 'up' }] },

  // Inlay hints.
  { name: 'inlay render kinds padding tooltip hover',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { inlay: [{ hints: inlayHints }] },
    steps: [{ hoverInlay: 'input:' }, { hoverInlay: ': number' }] },
  { name: 'inlay options off font padding maximum length',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { inlay: [{ hints: [
      { position: [2, 21], label: 'a-very-long-parameter-name:', kind: 2, paddingLeft: true, paddingRight: true },
      { position: [2, 7], label: ': number', kind: 1 },
    ] }] },
    steps: [
      { updateOptions: { inlayHints: { enabled: 'off' } } },
      { updateOptions: { inlayHints: { enabled: 'on', fontSize: 10, fontFamily: 'serif', padding: true, maximumLength: 12 } } },
    ] },
  { name: 'inlay pressed modes ctrl alt',
    value: baseValue, selections: [[1, 1, 1, 1]],
    options: { inlayHints: { enabled: 'offUnlessPressed' } },
    providers: { inlay: [{ hints: inlayHints }] },
    steps: [{ ctrlAltDown: true }, { ctrlAltDown: false },
      { updateOptions: { inlayHints: { enabled: 'onUnlessPressed' } } },
      { ctrlAltDown: true }, { ctrlAltDown: false }] },
  { name: 'inlay part command ctrl click and hover',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { inlay: [{ hints: [
      { position: [2, 21], label: [{ label: 'run:', command: { id: 'test.inlay', title: 'Run it', arguments: ['x'] } }] },
    ] }] },
    steps: [{ hoverInlay: 'run:' }, { ctrlClickInlay: 'run:' }] },
  { name: 'inlay part location ctrl click',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { inlay: [{ hints: [
      { position: [2, 21], label: [{ label: 'input:', location: { uri: 'main', range: [3, 18, 3, 19] } }] },
    ] }] },
    steps: [{ hoverInlay: 'input:' }, { ctrlClickInlay: 'input:' }] },
  { name: 'inlay resolve hover double click text edits',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { inlay: [{ hints: [
      { position: [2, 7], label: ': number', kind: 1,
        resolve: { tooltip: 'resolved tip',
          textEdits: [{ range: [2, 12, 2, 12], text: ': number' }] } },
    ] }] },
    steps: [{ hoverInlay: ': number' }, { doubleClickInlay: ': number' }] },
  { name: 'inlay on did change and content edit',
    value: baseValue, selections: [[2, 28, 2, 28]],
    providers: { inlay: [{ onDidChange: true, hints: inlayHints }] },
    steps: [{ eval: 'window.fireChange(window.__side)' },
      { type: ' + 1' }] },

  // Code lens.
  { name: 'codelens render separators icons click',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { codelens: [{ lenses: codelens }] },
    steps: [{ clickCodelens: '2 references' }, { clickCodelens: 'Run  now' }] },
  { name: 'codelens resolve in viewport',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { codelens: [{ lenses: [
      { range: [1, 1, 1, 4], resolveCommand: { id: 'test.resolved', title: 'Resolved lens' } },
      { range: [3, 1, 3, 9], command: { id: 'test.run', title: 'Run' } },
    ] }] },
    steps: [{ clickCodelens: 'Resolved lens' }] },
  { name: 'codelens option off and font options',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { codelens: [{ lenses: codelens }] },
    steps: [
      { updateOptions: { codeLens: false } },
      { updateOptions: { codeLens: true, codeLensFontSize: 11, codeLensFontFamily: 'serif' }, wait: 1400 },
    ] },
  { name: 'codelens current line picker accept escape',
    value: baseValue, selections: [[1, 2, 1, 2]],
    providers: { codelens: [{ lenses: codelens }] },
    steps: [{ trigger: ['codelens.showLensesInCurrentLine'], wait: 1400 },
      { key: 'Escape', wait: 1000 },
      { trigger: ['codelens.showLensesInCurrentLine'], wait: 1400 },
      { clickMenuItem: '2 references', wait: 1000 }] },
  { name: 'codelens provider change content change dispose',
    value: baseValue, selections: [[3, 40, 3, 40]],
    providers: { codelens: [{ onDidChange: true, lenses: codelens }] },
    steps: [{ eval: 'window.fireChange(window.__side)', wait: 1400 },
      { type: '\nfoo();', wait: 1400 },
      { eval: 'window.disposeProviders(window.__side)', wait: 1000 }] },
  { name: 'codelens empty and no commands',
    value: baseValue, selections: [[1, 1, 1, 1]],
    providers: { codelens: [{ lenses: [
      { range: [2, 1, 2, 6] },
    ], resolve: false }] },
    steps: [{ trigger: ['codelens.showLensesInCurrentLine'] }] },

  // Combined.
  { name: 'combined all three providers',
    value: baseValue, selections: [[1, 5, 1, 5]],
    providers: {
      signature: [signatureProvider()],
      inlay: [{ hints: inlayHints }],
      codelens: [{ lenses: codelens }],
    },
    steps: [{ trigger: ['editor.action.triggerParameterHints'] },
      { key: 'Escape' }, { hoverInlay: 'input:' }] },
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
    else if (step.updateOptions) {
      await page.evaluate(([s, options]) => window.editor(s).updateOptions(options),
        [side, step.updateOptions]);
    } else if (step.trigger) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
    } else if (step.eval) {
      await page.evaluate(([s, code]) => {
        window.__side = s;
        // eslint-disable-next-line no-eval
        eval(code);
      }, [side, step.eval]);
    } else if (step.hoverInlay || step.ctrlClickInlay || step.doubleClickInlay) {
      const text = step.hoverInlay ?? step.ctrlClickInlay ?? step.doubleClickInlay;
      const point = await page.evaluate(([s, t]) => window.inlayPoint(s, t), [side, text]);
      if (point) {
        if (step.ctrlClickInlay) await page.keyboard.down('Control');
        await page.mouse.move(point[0], point[1]);
        await page.waitForTimeout(250);
        if (step.ctrlClickInlay) {
          await page.mouse.click(point[0], point[1]);
          await page.keyboard.up('Control');
        } else if (step.doubleClickInlay) {
          await page.mouse.click(point[0], point[1], { clickCount: 2 });
        }
      }
    } else if (step.clickCodelens) {
      const point = await page.evaluate(([s, t]) => window.codelensPoint(s, t),
        [side, step.clickCodelens]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickParameterButton) {
      const point = await page.evaluate(([s, which]) => window.parameterButtonPoint(s, which),
        [side, step.clickParameterButton]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.clickMenuItem) {
      const point = await page.evaluate(([s, t]) => window.menuItemPoint(s, t),
        [side, step.clickMenuItem]);
      if (point) await page.mouse.click(point[0], point[1]);
    } else if (step.ctrlAltDown !== undefined) {
      if (step.ctrlAltDown) {
        await page.keyboard.down('Control');
        await page.keyboard.down('Alt');
      } else {
        await page.keyboard.up('Alt');
        await page.keyboard.up('Control');
      }
    }
    await page.waitForTimeout(step.wait ?? 650);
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/hints-page.html`);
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
        for (const line of out.slice(0, 40)) console.log(`  ${line}`);
      } else {
        console.log(`ok ${c.name}`);
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`hints: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
