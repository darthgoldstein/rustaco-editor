#!/usr/bin/env node
// Milestone 7 semantic tokens gate: same providers and scripted
// steps in Monaco and Rustaco (semantic-page.html); token spans and
// colours, colorizeModelLine and trace must match. Exit 1 on mismatch.
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');

const PORT = process.env.PORT || 8349;
const ROOT = path.resolve(__dirname, '..', '..');
const LEGEND = { tokenTypes: ['variable', 'keyword', 'type'], tokenModifiers: ['readonly', 'static'] };
const ENABLED = { 'semanticHighlighting.enabled': true };
// alpha beta / gamma delta tokens on two lines.
const DATA = [
  0, 0, 5, 0, 1, // alpha variable.readonly
  0, 6, 4, 1, 0, // beta keyword
  1, 0, 5, 2, 2, // gamma type.static
  0, 6, 5, 0, 0, // delta variable
];

const CASES = [
  {
    name: 'configuredByTheme off, toggle on and off',
    value: 'alpha beta\ngamma delta',
    providers: { document: [{ legend: LEGEND, data: DATA, resultId: 'r1' }] },
    steps: [
      { updateOptions: ENABLED, wait: 900 },
      { updateOptions: { 'semanticHighlighting.enabled': false }, wait: 700 },
      { updateOptions: { 'semanticHighlighting.enabled': 'configuredByTheme' }, wait: 700 },
    ],
  },
  {
    name: 'document tokens with custom theme rules',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    defineTheme: {
      name: 'semantic-custom',
      data: {
        base: 'vs-dark', inherit: true,
        rules: [
          { token: 'variable', foreground: 'ff0000' },
          { token: 'variable.readonly', foreground: '00ff00', fontStyle: 'italic' },
          { token: 'keyword', foreground: '0000ff', fontStyle: 'bold underline' },
          { token: 'type.static', foreground: 'ffff00', fontStyle: 'strikethrough' },
        ],
        colors: {},
      },
    },
    theme: 'semantic-custom',
    providers: { document: [{ legend: LEGEND, data: DATA, resultId: 'r1' }] },
  },
  {
    name: 'invalid overlapping and unknown tokens',
    value: 'alpha beta gamma',
    options: ENABLED,
    providers: { document: [{
      legend: LEGEND,
      data: [
        0, 0, 5, 0, 0,
        0, 3, 4, 1, 0, // overlaps alpha
        0, 6, 0, 1, 0, // invalid length
        0, 1, 5, 9, 0, // unknown type
        0, 6, 5, 2, 0,
      ],
    }] },
  },
  {
    name: 'provider groups and selector scoring',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    providers: { document: [
      { selector: '*', legend: LEGEND, data: [0, 0, 5, 1, 0] },
      { legend: LEGEND, results: ['null', { data: DATA, resultId: 'r2' }], onDidChange: true },
      { legend: LEGEND, data: [0, 0, 5, 2, 0] },
    ] },
    steps: [
      { fireChange: ['document', 1], wait: 700 },
    ],
  },
  {
    name: 'throwing provider in group',
    value: 'alpha beta',
    options: ENABLED,
    providers: { document: [
      { legend: LEGEND, results: [{ throws: 'boom' }] },
      { legend: LEGEND, data: DATA },
    ] },
  },
  {
    name: 'null async onDidChange and content edit',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    selections: [[1, 11, 1, 11]],
    providers: { document: [{
      legend: LEGEND, onDidChange: true, delay: 50,
      results: [
        'null',
        { data: DATA, resultId: 'r1' },
        { data: [0, 0, 5, 1, 0], resultId: 'r2' },
      ],
    }] },
    steps: [
      { fireChange: ['document', 0], wait: 800 },
      { type: 'x', wait: 1000 },
    ],
  },
  {
    name: 'semantic token edits',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    providers: { document: [{
      legend: LEGEND, onDidChange: true,
      results: [
        { data: DATA, resultId: 'r1' },
        // Replace beta keyword with type.
        { edits: [{ start: 5, deleteCount: 5, data: [0, 6, 4, 2, 0] }], resultId: 'r2' },
        { edits: [], resultId: 'r3' },
        { edits: [{ start: 99, deleteCount: 0, data: [0] }], resultId: 'r4' },
        { data: DATA, resultId: 'r5' },
        { edits: [{ start: 0, deleteCount: 999 }], resultId: 'r6' },
        { data: [0, 0, 5, 1, 0], resultId: 'r7' },
      ],
    }] },
    steps: [
      { fireChange: ['document', 0], wait: 700 },
      { fireChange: ['document', 0], wait: 700 },
      { fireChange: ['document', 0], wait: 900 },
      { fireChange: ['document', 0], wait: 700 },
      { fireChange: ['document', 0], wait: 900 },
    ],
  },
  {
    name: 'range provider viewport and scroll',
    value: Array.from({ length: 60 }, (_, i) => `line${i} alpha beta`).join('\n'),
    options: ENABLED,
    providers: { range: [{
      legend: LEGEND,
      data: [0, 6, 5, 0, 1, 0, 6, 4, 1, 0],
    }] },
    steps: [
      { scroll: 800, wait: 800 },
      { scroll: 0, wait: 800 },
    ],
  },
  {
    name: 'document complete suppresses range',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    providers: {
      document: [{ legend: LEGEND, data: DATA, resultId: 'r1' }],
      range: [{ legend: LEGEND, data: [0, 0, 5, 1, 0], onDidChange: true }],
    },
    steps: [
      { fireChange: ['range', 0], wait: 600 },
    ],
  },
  {
    name: 'theme change restyles and refetches',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    providers: { document: [{ legend: LEGEND, data: DATA, resultId: 'r1' }] },
    steps: [
      { setTheme: 'vs', wait: 1000 },
      { setTheme: 'vs-dark', wait: 1000 },
    ],
  },
  {
    name: 'language change and provider disposal',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    providers: { document: [{ legend: LEGEND, data: DATA, resultId: 'r1' }] },
    steps: [
      { setLanguage: 'typescript', wait: 900 },
      { setLanguage: 'plaintext', wait: 900 },
      { eval: 'disposeProviders', wait: 900 },
    ],
  },
  {
    name: 'selector mismatch and star',
    value: 'alpha beta',
    options: ENABLED,
    providers: { document: [
      { selector: 'typescript', legend: LEGEND, data: DATA },
      { selector: '*', legend: LEGEND, data: [0, 0, 5, 1, 0] },
    ] },
  },
  {
    name: 'provide commands',
    value: 'alpha beta\ngamma delta',
    options: ENABLED,
    providers: {
      document: [{ legend: LEGEND, data: DATA, resultId: 'r1' }],
      range: [{ legend: LEGEND, data: [0, 0, 5, 1, 0] }],
    },
    steps: [
      { command: ['_provideDocumentSemanticTokensLegend', ['uri']], wait: 400 },
      { command: ['_provideDocumentSemanticTokens', ['uri']], wait: 400 },
      { command: ['_provideDocumentRangeSemanticTokensLegend', ['uri']], wait: 400 },
      { command: ['_provideDocumentRangeSemanticTokens', ['uri', [1, 1, 1, 11]]], wait: 400 },
    ],
  },
  {
    name: 'range commands fallback without document provider',
    value: 'alpha beta',
    options: ENABLED,
    providers: { range: [{ legend: LEGEND, data: [0, 0, 5, 1, 0] }] },
    steps: [
      { command: ['_provideDocumentSemanticTokensLegend', ['uri']], wait: 400 },
      { command: ['_provideDocumentSemanticTokens', ['uri']], wait: 400 },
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
    } else if (step.updateOptions) {
      await page.evaluate(([s, o]) => window.editor(s).updateOptions(o), [side, step.updateOptions]);
    } else if (step.fireChange) {
      await page.evaluate(([s, kind, index]) => window.fireChange(s, kind, index),
        [side, step.fireChange[0], step.fireChange[1]]);
    } else if (step.scroll !== undefined) {
      await page.evaluate(([s, top]) => window.editor(s).setScrollTop(top), [side, step.scroll]);
    } else if (step.setTheme) {
      await page.evaluate(([s, name]) => window.setTheme(s, name), [side, step.setTheme]);
    } else if (step.setLanguage) {
      await page.evaluate(([s, language]) => window.setLanguage(s, language), [side, step.setLanguage]);
    } else if (step.command) {
      await page.evaluate(([s, id, args]) => window.triggerCommand(s, id, args),
        [side, step.command[0], step.command[1]]);
    } else if (step.eval === 'disposeProviders') {
      await page.evaluate((s) => window.disposeProviders(s), side);
    }
    await page.waitForTimeout(step.wait ?? 650);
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/semantic-page.html`);
    await page.evaluate(() => window.ready);
    let failures = 0;
    const only = process.argv[2];
    for (const c of CASES) {
      if (only && !c.name.includes(only)) continue;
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
    console.log(`${CASES.length} cases, ${failures} failing`);
    process.exit(failures ? 1 : 0);
  } finally {
    server.kill();
  }
}

main().catch((e) => { console.error(e); process.exit(1); });
