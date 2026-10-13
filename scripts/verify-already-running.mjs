import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';

const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const folder = '.tools/already-running-evidence';
await mkdir(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  for (const theme of ['light', 'dark']) {
    const page = await browser.newPage({
      viewport: { width: 1280, height: 800 },
    });
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.addInitScript((theme) => {
      localStorage.setItem(
        'galgame.appearance',
        JSON.stringify({ theme, palette: 'wisteria' }),
      );
      window.__instanceCalls = [];
      window.__failExit = false;
      window.isTauri = true;
      window.__TAURI_INTERNALS__ = {
        invoke: async (command, args) => {
          window.__instanceCalls.push({
            command,
            payload: args.request.payload,
          });
          const response = {
            request_id: args.request.request_id,
            success: false,
            error_code: 'CONFLICT',
            message: 'NekoBox 已在运行。',
            data: null,
          };
          if (command === 'backend_status') return response;
          if (command === 'resolve_window_close') {
            if (window.__failExit) throw new Error('mock exit failure');
            return { ...response, success: true, error_code: null, data: true };
          }
          throw new Error(`Unexpected background command: ${command}`);
        },
      };
    }, theme);
    await page.goto(`${base}/#/games`);
    const dialog = page.getByRole('dialog');
    await dialog.waitFor();
    const exit = page.getByRole('button', { name: '退出当前窗口' });
    assert.equal(
      await exit.evaluate((el) => el === document.activeElement),
      true,
    );
    await page.keyboard.press('Tab');
    await page.keyboard.press('Tab');
    assert.equal(
      await exit.evaluate((el) => el === document.activeElement),
      true,
    );
    await page.keyboard.press('Escape');
    assert.equal(await dialog.isVisible(), true);
    await page.keyboard.press('Control+k');
    assert.equal(await page.locator('[data-library-search]').count(), 0);
    await page.waitForTimeout(1700);
    assert.deepEqual(
      await page.evaluate(() => window.__instanceCalls.map((c) => c.command)),
      ['backend_status'],
    );
    const layout = await dialog.boundingBox();
    assert.equal(layout.width, 1280);
    assert.equal(layout.height, 800);
    assert.match(
      await dialog.evaluate((el) => getComputedStyle(el).backdropFilter),
      /blur\(24px\)/,
    );
    await page.screenshot({ path: `${folder}/${theme}.png` });
    await page.evaluate(() => {
      window.__failExit = true;
    });
    await exit.click();
    await page.getByRole('alert').waitFor();
    assert.equal(await exit.isEnabled(), true);
    await page.evaluate(() => {
      window.__failExit = false;
    });
    await exit.click();
    const calls = await page.evaluate(() => window.__instanceCalls);
    assert.deepEqual(calls.at(-1), {
      command: 'resolve_window_close',
      payload: { action: 'exit' },
    });
    assert.equal(
      await page.getByRole('button', { name: '正在退出…' }).isDisabled(),
      true,
    );
    assert.deepEqual(errors, []);
    await page.close();
  }
  const reduced = await browser.newPage({
    reducedMotion: 'reduce',
    viewport: { width: 800, height: 600 },
  });
  await reduced.route('**/src/main.ts*', async (route) => {
    const response = await route.fetch();
    const body = await response.text();
    await route.fulfill({
      response,
      body: body.replace(
        'void start();',
        'createApp(AlreadyRunning).mount("#app");',
      ),
    });
  });
  await reduced.goto(base);
  await reduced.getByRole('dialog').waitFor();
  for (const selector of [
    '.instance-overlay',
    '.instance-card',
    '.instance-glow',
  ])
    assert.equal(
      await reduced
        .locator(selector)
        .evaluate((el) => getComputedStyle(el).animationName),
      'none',
    );
  assert.equal(
    await reduced.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
    true,
  );
  await reduced.close();
  const normal = await browser.newPage();
  await normal.goto(`${base}/#/games`);
  await normal.locator('[data-library-search]').waitFor();
  assert.equal(await normal.locator('.instance-overlay').count(), 0);
  await normal.close();
  console.log(
    '通过：明暗主题、全窗口模糊、焦点限制、Esc 保持遮罩、阻止后台任务、退出及失败重试、减少动效、正常启动。',
  );
} finally {
  await browser.close();
}
