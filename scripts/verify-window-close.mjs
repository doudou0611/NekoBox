import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';

const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
const folder = '.tools/tray-evidence';
await mkdir(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
await page.route('https://**/*', (r) => r.abort());
await page.route('**/src/components/WindowCloseDialog.vue*', async (route) => {
  const response = await route.fetch();
  let body = await response.text();
  body = body.replace(
    'import { api, desktop, errorText, notify } from "/src/stores/library.ts";',
    'import { errorText, notify } from "/src/stores/library.ts"; const desktop = true; const api = async (command,payload) => { window.__closeCalls.push({command,payload}); if(window.__closeFail) throw new Error("模拟收起失败"); return true; };',
  );
  await route.fulfill({ response, body });
});
await page.addInitScript(() => {
  window.__closeCalls = [];
});
try {
  await page.goto(`${base}/#/settings`, { waitUntil: 'networkidle' });
  const trigger = async () =>
    page.evaluate(async () => {
      const { requestWindowClose } = await import('/src/stores/windowClose.ts');
      requestWindowClose();
    });
  const dialog = page.locator('.window-close-dialog');
  await page.getByRole('button', { name: '保存关闭行为', exact: true }).focus();
  await trigger();
  await dialog.waitFor({ state: 'visible' });
  await page.waitForTimeout(350);
  assert.equal(
    await dialog
      .getByRole('radio', { name: '最小化到托盘', exact: true })
      .isChecked(),
    true,
  );
  assert.equal(
    await dialog
      .getByRole('checkbox', { name: '记住我的选择', exact: true })
      .isChecked(),
    true,
  );
  await page.screenshot({ path: `${folder}/light.png` });
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  assert.equal(
    await page.evaluate(() => document.activeElement?.textContent?.trim()),
    '保存关闭行为',
  );
  assert.equal(
    await page.evaluate(() => window.__closeCalls.at(-1).payload.action),
    'cancel',
  );
  assert.equal(
    await page.evaluate(
      async () =>
        (await import('/src/stores/settings.ts')).appSettings.value
          .close_behavior,
    ),
    'ask',
  );
  await trigger();
  await dialog.getByRole('button', { name: '收起到托盘', exact: true }).click();
  await dialog.waitFor({ state: 'hidden' });
  assert.equal(
    await page.evaluate(
      async () =>
        (await import('/src/stores/settings.ts')).appSettings.value
          .close_behavior,
    ),
    'tray',
  );
  assert.equal(
    await page.evaluate(() => window.__closeCalls.at(-1).payload.action),
    'tray',
  );
  await page
    .getByRole('radio', { name: '关闭窗口时：每次询问', exact: true })
    .check();
  await page.getByRole('button', { name: '保存关闭行为', exact: true }).click();
  await trigger();
  await dialog
    .getByRole('checkbox', { name: '记住我的选择', exact: true })
    .uncheck();
  await dialog.getByRole('radio', { name: '退出软件', exact: true }).check();
  await dialog
    .getByRole('button', { name: '退出 NekoBox', exact: true })
    .click();
  await dialog.waitFor({ state: 'hidden' });
  assert.equal(
    await page.evaluate(
      async () =>
        (await import('/src/stores/settings.ts')).appSettings.value
          .close_behavior,
    ),
    'ask',
  );
  assert.equal(
    await page.evaluate(() => window.__closeCalls.at(-1).payload.action),
    'exit',
  );
  await page.evaluate(async () => {
    (await import('/src/preview/store.ts')).preview.theme = 'dark';
  });
  await trigger();
  await page.waitForTimeout(350);
  await page.screenshot({ path: `${folder}/dark.png` });
  await page.setViewportSize({ width: 480, height: 800 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  const box = await dialog.boundingBox();
  assert(
    box.x >= 0 &&
      box.x + box.width <= 480 &&
      box.y >= 0 &&
      box.y + box.height <= 800,
  );
  await page.screenshot({ path: `${folder}/narrow.png` });
  await page.evaluate(() => {
    window.__closeFail = true;
  });
  await dialog.getByRole('button', { name: '收起到托盘', exact: true }).click();
  await dialog.getByRole('alert').waitFor();
  assert(
    (await dialog.getByRole('alert').textContent()).includes('模拟收起失败'),
  );
  assert.deepEqual(errors, []);
  await writeFile(
    `${folder}/browser.json`,
    JSON.stringify(
      {
        passed: [
          'initial selection',
          'escape/cancel/focus',
          'remember preference',
          'settings changes',
          'one-time exit',
          'dark theme',
          'narrow layout',
          'failed native action keeps window usable',
        ],
        errors,
      },
      null,
      2,
    ),
  );
  console.log('Window close UI checks passed');
} finally {
  await browser.close();
}
