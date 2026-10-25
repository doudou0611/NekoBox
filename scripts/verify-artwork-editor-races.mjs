// Isolated component with delayed native IPC; never accesses the user's library.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = 'http://127.0.0.1:1420';
const moduleText = await fetch(
  `${base}/src/components/ArtworkCompositionEditor.vue`,
).then((r) => r.text());
const vueUrl = moduleText.match(/from ["']([^"']*\/vue\.js[^"']*)["']/)[1];
const settingsUrl = moduleText.match(
  /from ["']([^"']*\/stores\/settings.ts[^"']*)["']/,
)[1];
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({
  viewport: { width: 1440, height: 1000 },
  reducedMotion: 'reduce',
});
const errors = [];
page.on('pageerror', (error) => errors.push(error.message));
await page.route('**/__artwork-review.html', (route) =>
  route.fulfill({
    contentType: 'text/html',
    body: '<!doctype html><html><head><link rel="stylesheet" href="/src/style.css"><link rel="stylesheet" href="/src/typography.css"></head><body><section class="showroom-scene" id="review-scene" style="position:relative;width:720px;height:540px;margin:24px"><div id="review-editor"></div></section></body></html>',
  }),
);
await page.addInitScript(() => {
  window.isTauri = true;
  window.reviewSaves = [];
  window.reviewDialogs = [];
  window.__TAURI_INTERNALS__ = {
    invoke: (command, args) => {
      if (command === 'save_app_settings')
        return new Promise((resolve) =>
          window.reviewSaves.push(() =>
            resolve({
              request_id: args.request.request_id,
              success: true,
              error_code: null,
              message: 'saved',
              data: args.request.payload,
            }),
          ),
        );
      if (command === 'plugin:dialog|open')
        return new Promise((resolve) =>
          window.reviewDialogs.push(() => resolve(null)),
        );
      throw Error(`Unexpected IPC: ${command}`);
    },
  };
});
const editor = () => page.locator('#review-editor .artwork-compose-button');
const dialog = () =>
  page.getByRole('dialog', { name: '调整背景构图', exact: true });
async function owner(id) {
  await page.evaluate((id) => {
    window.reviewProps.gameId = id;
    window.reviewProps.title = `Game ${id}`;
  }, id);
}
async function x(value) {
  await page
    .getByRole('slider', { name: '水平位置', exact: true })
    .evaluate((input, value) => {
      input.value = String(value);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }, value);
}
try {
  await page.goto(`${base}/__artwork-review.html`);
  await page.evaluate(
    async ({ vueUrl, settingsUrl }) => {
      const { createApp, h, reactive } = await import(vueUrl);
      const { default: Editor } =
        await import('/src/components/ArtworkCompositionEditor.vue');
      const { appSettings } = await import(settingsUrl);
      appSettings.loaded = true;
      window.reviewProps = reactive({
        gameId: 'a',
        title: 'Game a',
        source: '',
        aspect: 16 / 9,
      });
      createApp({ render: () => h(Editor, window.reviewProps) }).mount(
        '#review-editor',
      );
    },
    { vueUrl, settingsUrl },
  );
  await editor().click();
  for (const [width, height] of [
    [720, 540],
    [720, 360],
    [480, 600],
  ]) {
    await dialog().getByRole('button', { name: '取消', exact: true }).click();
    await page.locator('#review-scene').evaluate(
      (scene, size) => {
        scene.style.width = `${size[0]}px`;
        scene.style.height = `${size[1]}px`;
      },
      [width, height],
    );
    await editor().click();
    const box = await page.locator('.composition-preview').boundingBox();
    assert(
      Math.abs(box.width / box.height - width / height) < 0.01,
      JSON.stringify({ box, width, height }),
    );
    assert(box.height <= 281);
  }
  await mkdir('.tools/review-ui-evidence', { recursive: true });
  await page.screenshot({
    path: '.tools/review-ui-evidence/editor-portrait-preview.png',
  });
  await x(20);
  await dialog().getByRole('button', { name: '保存构图', exact: true }).click();
  await page.waitForFunction(() => window.reviewSaves.length === 1);
  await owner('b');
  await dialog().waitFor({ state: 'hidden' });
  await editor().click();
  await x(70);
  await dialog().getByRole('button', { name: '保存构图', exact: true }).click();
  await page.evaluate(() => window.reviewSaves[0]());
  await page.waitForFunction(() => window.reviewSaves.length === 2);
  assert(await dialog().isVisible());
  assert(
    await dialog()
      .getByRole('button', { name: '正在保存…', exact: true })
      .isDisabled(),
  );
  await page.evaluate(() => window.reviewSaves[1]());
  await dialog().waitFor({ state: 'hidden' });
  const values = await page.evaluate(
    async (url) => (await import(url)).appSettings.value.artwork_compositions,
    settingsUrl,
  );
  assert.equal(values.a.x, 20);
  assert.equal(values.b.x, 70);
  await editor().click();
  await dialog()
    .getByRole('button', { name: '导入背景图片', exact: true })
    .click();
  await page.waitForFunction(() => window.reviewDialogs.length === 1);
  await owner('c');
  await dialog().waitFor({ state: 'hidden' });
  await editor().click();
  await dialog()
    .getByRole('button', { name: '导入背景图片', exact: true })
    .click();
  await page.waitForFunction(() => window.reviewDialogs.length === 2);
  await page.evaluate(() => window.reviewDialogs[0]());
  await page.waitForTimeout(100);
  assert(
    await dialog()
      .getByRole('button', { name: '正在导入…', exact: true })
      .isDisabled(),
  );
  await page.evaluate(() => window.reviewDialogs[1]());
  await dialog()
    .getByRole('button', { name: '导入背景图片', exact: true })
    .waitFor();
  assert.equal(
    await dialog()
      .getByRole('button', { name: '导入背景图片', exact: true })
      .isDisabled(),
    false,
  );
  assert.deepEqual(errors, []);
  console.log(
    '通过：三种构图预览比例；跨游戏慢保存不关闭新弹窗；排队设置完整保存；旧导入完成不干扰新导入状态。',
  );
} finally {
  await browser.close();
}
