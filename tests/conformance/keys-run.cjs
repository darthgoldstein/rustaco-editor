// Default key conformance: every key Monaco binds on Linux, and every modifier of the editing
// keys, pressed in each editor from several cursor states.
//
//   node tests/conformance/keys-run.cjs [filter]     (keys such as `Control+ArrowUp,Enter`)
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8806);

// Monaco's key codes that the browser can press.
const NAMES = {
  1: 'Backspace', 2: 'Tab', 3: 'Enter', 9: 'Escape', 10: 'Space', 11: 'PageUp', 12: 'PageDown',
  13: 'End', 14: 'Home', 15: 'ArrowLeft', 16: 'ArrowUp', 17: 'ArrowRight', 18: 'ArrowDown',
  19: 'Insert', 20: 'Delete', 85: 'Semicolon', 86: 'Equal', 87: 'Comma', 88: 'Minus', 89: 'Period',
  90: 'Slash', 91: 'Backquote', 92: 'BracketLeft', 93: 'Backslash', 94: 'BracketRight', 95: 'Quote',
};
for (let i = 0; i < 10; i++) NAMES[21 + i] = `Digit${i}`;
for (let i = 0; i < 26; i++) NAMES[31 + i] = `Key${String.fromCharCode(65 + i)}`;
for (let i = 0; i < 12; i++) NAMES[59 + i] = `F${i + 1}`;

// The browser's own: reload, devtools, tabs and zoom.
const BROWSER = /^(Control\+(Shift\+)?(KeyR|KeyT|KeyW|KeyN|Tab)|F5|F11|F12)$/;

function keys() {
  const table = fs.readFileSync(path.join(ROOT, 'crates/ferroedit-core/src/keybindings/table.rs'), 'utf8');
  const linux = table.slice(table.indexOf('pub const LINUX'), table.indexOf('pub const MAC'));
  const out = new Set();
  const press = (chord) => {
    const name = NAMES[chord & 255];
    if (!name) return null;
    return [[0x100, 'Control'], [0x800, 'Meta'], [0x400, 'Alt'], [0x200, 'Shift']]
      .filter(([bit]) => chord & bit).map(([, n]) => `${n}+`).join('') + name;
  };
  for (const match of linux.matchAll(/chords: &\[([^\]]+)\]/g)) {
    const chords = match[1].split(',').map((c) => press(Number(c.trim())));
    if (chords.length === 1 && chords[0]) out.add(chords[0]);
  }
  for (const key of ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp',
    'PageDown', 'Backspace', 'Delete', 'Enter', 'Tab']) {
    for (const mods of ['', 'Shift+', 'Control+', 'Alt+', 'Control+Shift+', 'Alt+Shift+', 'Control+Alt+']) {
      out.add(mods + key);
    }
  }
  return [...out].filter((key) => !BROWSER.test(key)).sort();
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
    const url = `http://localhost:${PORT}/tests/conformance/keys-page.html`;
    const pages = {};
    for (const side of ['monaco', 'ferroedit']) {
      pages[side] = await browser.newPage();
      pages[side].on('pageerror', (e) => console.log(`${side} pageerror:`, e.message));
      await pages[side].goto(url);
      await pages[side].evaluate(() => window.ready);
    }
    const states = await pages.monaco.evaluate(() => window.stateNames);
    for (const key of keys()) {
      if (filter && !filter.split(',').includes(key)) continue;
      ran++;
      const differs = [];
      for (const state of states) {
        const results = [];
        for (const [side, page] of Object.entries(pages)) {
          await page.bringToFront();
          await page.evaluate(([s, n]) => window.open(s, n), [side, state]);
          await page.waitForTimeout(100);
          await page.keyboard.press(key);
          // Keys that ask the language worker take its answer a moment.
          await page.waitForTimeout(/F10|F12|KeyO|F2/.test(key) ? 1500 : 60);
          results.push(await page.evaluate(() => window.state()));
          // Close what the key opened: Monaco's quick input outlives its editor and would take
          // the next key.
          await page.keyboard.press('Escape');
        }
        const [monaco, ferroedit] = results;
        const parts = Object.keys(monaco)
          .filter((part) => JSON.stringify(monaco[part]) !== JSON.stringify(ferroedit[part]));
        if (parts.length) {
          differs.push(`  ${state}: ${parts.map((part) => `${part} monaco=${JSON.stringify(monaco[part]).slice(0, 120)} ferroedit=${JSON.stringify(ferroedit[part]).slice(0, 120)}`).join('; ')}`);
        }
      }
      if (differs.length) {
        failures++;
        console.log(`FAIL ${key}`);
        for (const line of differs.slice(0, Number(process.env.SHOW || 2))) console.log(line);
      }
    }
    await browser.close();
  } finally {
    server.kill();
  }
  console.log(`${ran} keys, ${failures} failing`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
