// Keybinding conformance: the same keys in Monaco and Ferroedit, comparing the commands that
// run and what the text and selection become after each.
//
//   node tests/conformance/keybindings-run.cjs [filter]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8805);

const STEPS = {
  'function and arrow keys with modifiers': ['F9', 'Control+ArrowUp', 'Alt+Enter', 'Shift+F8', 'Control+Shift+Period', 'F8', 'ArrowUp'],
  'a pair of its own': ['Control+m', 'Control+n', 'Control+m', 'm', 'Control+m', 'x', 'Control+m', 'Shift', 'Control+n', 'n'],
  'a pair that shares Ctrl+K': ['Control+k', 'Control+o', 'Control+k', 'Control+c', 'Shift+ArrowRight', 'Control+k', 'Control+c', 'Control+k', 'Control+u'],
  'when expressions over context keys': ['F9', 'F7', 'F9', 'F6', 'F9', 'Shift+ArrowRight', 'F9', 'F5', 'F9'],
  'built-in commands on new keys': ['F9', 'Control+Slash', 'F9', 'F8', 'Control+m', 'd'],
  'a rule without a command disables a key': ['Control+Slash', 'Control+k', 'Control+c', 'x'],
  'an action with keys and a context': ['F9', 'F6', 'F9', 'Control+k', 'Control+y'],
  'another editor shares the rules': ['F9', 'F8'],
  'the default pairs': [
    'Control+k', 'Control+c', 'Control+k', 'Control+u', 'Control+k', 'Control+0', 'Control+k', 'Control+j',
    'ArrowDown', 'Control+k', 'Control+l', 'Control+k', 'Control+l', 'Control+k', 'Control+b', 'ArrowRight',
    'ArrowRight', 'Control+k', 'Control+k', 'Control+k', 'Control+x',
  ],
  'what a pair swallows': [
    'Control+k', 'z', 'z', 'Control+k', 'Shift', 'Control+c', 'Control+k', { wait: 6000 }, 'z',
    'Control+k', 'Enter', 'Control+k', 'Escape', 'y',
  ],
};

async function run(page, url, side, name) {
  await page.goto(url);
  await page.evaluate(() => window.ready);
  await page.evaluate(([s, n]) => window.open(s, n), [side, name]);
  const states = [];
  for (const step of STEPS[name]) {
    if (step.wait) await page.waitForTimeout(step.wait);
    else await page.keyboard.press(step);
    await page.waitForTimeout(80);
    states.push({ step: step.wait ? 'wait' : step, ...await page.evaluate(() => window.state()) });
  }
  return states;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  const filter = process.argv[2] ?? '';
  let failures = 0;
  let ran = 0;
  try {
    await serverReady(PORT);
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    const url = `http://localhost:${PORT}/tests/conformance/keybindings-page.html`;
    for (const name of Object.keys(STEPS)) {
      if (filter && !name.includes(filter)) continue;
      ran++;
      const monaco = await run(page, url, 'monaco', name);
      const ferroedit = await run(page, url, 'ferroedit', name);
      const at = monaco.findIndex((state, i) => JSON.stringify(state) !== JSON.stringify(ferroedit[i]));
      if (process.env.DUMP) console.log(JSON.stringify(monaco), '\n', JSON.stringify(ferroedit));
      if (at >= 0) {
        failures++;
        console.log(`FAIL ${name}: step ${at} (${monaco[at].step})`);
        console.log('  monaco    ', JSON.stringify(monaco[at]).slice(0, 400));
        console.log('  ferroedit ', JSON.stringify(ferroedit[at]).slice(0, 400));
      } else {
        console.log(`ok ${name}`);
      }
    }
    await browser.close();
  } finally {
    server.kill();
  }
  console.log(`${ran} cases, ${failures} failing`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
