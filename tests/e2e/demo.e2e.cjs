// Browser check for the demo page. Serve web/ first (npm run serve), then:
//   NODE_PATH=$(npm root -g) node tests/e2e/demo.e2e.cjs
// Requires a Playwright install that can find Chromium (see the environment docs).
const { chromium } = require('playwright');
(async () => {
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 900, height: 520 }, deviceScaleFactor: 2 });
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  await page.goto(process.env.RUSTACO_URL || 'http://localhost:8765/index.html');
  await page.waitForFunction(() => window.editor);
  const results = {};

  // 1. Typing at the start of the document.
  await page.evaluate(() => editor.setPosition({ lineNumber: 1, column: 1 }));
  await page.locator('textarea.rustaco-input').focus();
  await page.keyboard.type('>> ');
  results.typed = await page.evaluate(() => editor.getModel().getLineContent(1));

  // 2. Enter splits a line.
  const before = await page.evaluate(() => editor.getModel().getLineCount());
  await page.keyboard.press('Enter');
  results.linesAfterEnter = [before, await page.evaluate(() => editor.getModel().getLineCount())];

  // 3. Undo the Enter.
  await page.keyboard.press('Control+z');
  results.linesAfterUndo = await page.evaluate(() => editor.getModel().getLineCount());

  // 4. Mouse click on the word "greeting" on line 5 (text node hit-test).
  const box = await page.locator('.rustaco-line[data-line="5"]').boundingBox();
  await page.mouse.click(box.x + 60, box.y + box.height / 2);
  results.clickPos = await page.evaluate(() => editor.getPosition());

  // 5. Double-click selects a word.
  await page.mouse.dblclick(box.x + 60, box.y + box.height / 2);
  results.dblSelection = await page.evaluate(() => editor.getSelectedText());

  // 6. Unicode columns: caret after the emoji lands on the right column.
  await page.evaluate(() => editor.setPosition({ lineNumber: 4, column: 40 }));
  results.caretCount = await page.locator('.rustaco-cursor').count();
  results.status = await page.textContent('#status');

  // 7. Ctrl+A then Backspace clears the document.
  await page.keyboard.press('Control+a');
  await page.keyboard.press('Backspace');
  results.afterClear = await page.evaluate(() => [editor.getValue(), editor.getModel().getVersionId()]);

  await page.keyboard.press('Control+z');
  results.afterUndo = await page.evaluate(() => editor.getModel().getLineCount());

  await page.evaluate(() => editor.setPosition({ lineNumber: 4, column: 22 }));
  await page.evaluate(() => editor.setSelection({ startLineNumber: 4, startColumn: 5, endLineNumber: 6, endColumn: 10 }));
  await page.screenshot({ path: process.env.RUSTACO_SHOT || 'demo.png' });

  console.log(JSON.stringify({ results, errors }, null, 2));
  await browser.close();
})().catch((e) => { console.error('FAILED', e); process.exit(1); });
