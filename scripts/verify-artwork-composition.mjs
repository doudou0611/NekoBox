// Uses preview fixtures only; never reads or writes the user's application data.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const directory = '.tools/artwork-composition-evidence';
await mkdir(directory, { recursive: true });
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
const source = (aspect) =>
  'data:image/svg+xml;base64,' +
  Buffer.from(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${Math.round(aspect * 1000)}" height="1000"><defs><linearGradient id="sky"><stop stop-color="#555578"/><stop offset="1" stop-color="#a8c9dc"/></linearGradient></defs><path fill="url(#sky)" d="M0 0H4000V1000H0z"/><circle cx="${aspect * 850}" cy="350" r="150" fill="#eacebb"/><path d="M${aspect * 850 - 180} 1000V650Q${aspect * 850} 400 ${aspect * 850 + 180} 650V1000Z" fill="#555273"/><text x="100" y="140" font-size="55" fill="#fff">NekoBox · composition preview</text></svg>`,
  ).toString('base64');
let scenarios = 0;
const scene =
  '.showroom-art-layer:not(.showroom-art-leave-active) .landscape-sharp';
async function geometry(
  selector,
  { x = 100, y = 50, zoom = 1, fit = 'height' } = {},
) {
  await page.waitForTimeout(120);
  const value = await page.locator(selector).evaluate((el) => {
    const rect = el.getBoundingClientRect(),
      area = el.parentElement.getBoundingClientRect();
    return {
      width: rect.width,
      height: rect.height,
      x: rect.x - area.x,
      y: rect.y - area.y,
      areaWidth: area.width,
      areaHeight: area.height,
      aspect: el.naturalWidth / el.naturalHeight,
      filter: getComputedStyle(el).filter,
      left: getComputedStyle(el).left,
      top: getComputedStyle(el).top,
      vars: el.parentElement.getAttribute('style'),
      transform: getComputedStyle(el).transform,
      overflow: document.documentElement.scrollWidth > innerWidth,
    };
  });
  const widthHeight = value.areaWidth / value.aspect;
  const baseHeight =
    fit === 'width'
      ? widthHeight
      : fit === 'contain'
        ? Math.min(value.areaHeight, widthHeight)
        : fit === 'cover'
          ? Math.max(value.areaHeight, widthHeight)
          : value.areaHeight;
  const expectedWidth =
    (fit === 'stretch' ? value.areaWidth : baseHeight * value.aspect) * zoom;
  assert(
    Math.abs(value.height - baseHeight * zoom) < 1 &&
      Math.abs(value.width - expectedWidth) < 1,
    JSON.stringify({ fit, ...value }),
  );
  assert(
    Math.abs(value.x - ((value.areaWidth - value.width) * x) / 100) < 1,
    JSON.stringify(value),
  );
  assert(
    Math.abs(value.y - ((value.areaHeight - value.height) * y) / 100) < 1,
    JSON.stringify(value),
  );
  assert.equal(value.filter, 'none');
  assert(!value.overflow);
  scenarios++;
}
async function range(name, value) {
  await page
    .getByRole('slider', { name, exact: true })
    .evaluate((el, value) => {
      el.value = String(value);
      el.dispatchEvent(new Event('input', { bubbles: true }));
    }, value);
}
try {
  await page.goto(base);
  await page.locator('.showroom-tile').first().waitFor();
  const id = await page
    .locator('.showroom-tile.is-selected')
    .getAttribute('data-showroom-game');
  await page.evaluate(async () => {
    const { showroom } = await import('/src/stores/showroom.ts');
    showroom.collection = 'all';
  }, null);
  for (const theme of ['dark', 'light']) {
    for (const [width, height] of [
      [800, 1000],
      [1440, 1000],
      [2560, 1080],
    ]) {
      await page.setViewportSize({ width, height });
      for (const aspect of [1.42, 16 / 9, 3.1]) {
        const url = source(aspect);
        await page.evaluate(
          async ({ id, url, theme }) => {
            const { preview } = await import('/src/stores/library.ts');
            preview.theme = theme;
            preview.games.find((g) => g.game_id === id).cover_url = url;
          },
          { id, url, theme },
        );
        await page.waitForFunction(
          ({ selector, url }) =>
            document.querySelector(selector)?.getAttribute('src') === url,
          { selector: scene, url },
        );
        await geometry(scene);
        assert.equal(
          await page.locator('.showroom-edge-blur,.showroom-edge-wash').count(),
          0,
        );
        await page
          .getByRole('button', { name: '沉浸模式', exact: true })
          .click();
        await page.locator('.showroom-page.is-immersive').waitFor();
        await page.waitForTimeout(100);
        await geometry(scene);
        await page.keyboard.press('Escape');
        await page.waitForFunction(
          () =>
            !document
              .querySelector('.showroom-page')
              .classList.contains('is-immersive'),
        );
      }
    }
  }
  console.log('通过：36 组普通/沉浸、横图比例、窗口尺寸与主题构图');
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.getByRole('button', { name: '调整背景构图', exact: true }).click();
  const dialog = page.getByRole('dialog', {
    name: '调整背景构图',
    exact: true,
  });
  await dialog.waitFor();
  await range('画面缩放', 1.4);
  await range('水平位置', 25);
  await range('垂直位置', 75);
  await geometry(scene, { x: 25, y: 75, zoom: 1.4 });
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  await geometry(scene);
  assert(
    await page
      .getByRole('button', { name: '调整背景构图', exact: true })
      .evaluate((el) => el === document.activeElement),
  );
  await page.getByRole('button', { name: '调整背景构图', exact: true }).click();
  await range('画面缩放', 1.4);
  await range('水平位置', 25);
  await range('垂直位置', 75);
  await page.getByRole('button', { name: '保存构图', exact: true }).click();
  await dialog.waitFor({ state: 'hidden' });
  const saved = await page.evaluate(
    async (id) =>
      (await import('/src/stores/settings.ts')).appSettings.value
        .artwork_compositions[id],
    id,
  );
  assert.deepEqual(saved, { x: 25, y: 75, zoom: 1.4, fit: 'height' });
  await geometry(scene, saved);
  await page.evaluate(async () => {
    (await import('/src/stores/settings.ts')).appSettings.value.detail_layout =
      'cover';
  });
  await page.getByRole('button', { name: '走近这个故事', exact: true }).click();
  await page.locator('.detail-cover-art .landscape-sharp').waitFor();
  await page.waitForTimeout(200);
  await geometry('.detail-cover-art .landscape-sharp', saved);
  await page.screenshot({ path: `${directory}/detail-dark.png` });
  await page.getByRole('button', { name: '调整背景构图', exact: true }).click();
  await page.getByRole('button', { name: '恢复默认', exact: true }).click();
  await page.getByRole('button', { name: '保存构图', exact: true }).click();
  await dialog.waitFor({ state: 'hidden' });
  assert.equal(
    await page.evaluate(
      async (id) =>
        (await import('/src/stores/settings.ts')).appSettings.value
          .artwork_compositions[id],
      id,
    ),
    undefined,
  );
  await geometry('.detail-cover-art .landscape-sharp');
  await page.keyboard.press('Escape');
  await page.locator(scene).waitFor();
  await geometry(scene);
  await page.screenshot({ path: `${directory}/home-right-aligned.png` });
  for (const aspect of [1.42, 3.1]) {
    await page.setViewportSize({ width: 1440, height: 900 });
    const url = source(aspect);
    await page.evaluate(
      async ({ id, url }) => {
        const { preview } = await import('/src/stores/library.ts');
        preview.games.find((g) => g.game_id === id).cover_url = url;
      },
      { id, url },
    );
    await page.waitForFunction(
      ({ scene, url }) =>
        document.querySelector(scene)?.getAttribute('src') === url,
      { scene, url },
    );
    for (const [fit, label] of [
      ['width', '按宽度缩放'],
      ['contain', '完整显示'],
      ['cover', '全屏铺满'],
      ['stretch', '拉伸铺满'],
      ['height', '按高度缩放'],
    ]) {
      const opener = page.getByRole('button', {
        name: '调整背景构图',
        exact: true,
      });
      const circle = await opener.boundingBox();
      assert(Math.abs(circle.width - circle.height) < 1 && circle.width <= 42);
      await opener.click();
      await page.getByRole('radio', { name: label, exact: true }).check();
      await geometry(scene, { fit });
      await geometry('.composition-preview .landscape-sharp', { fit });
      await page.screenshot({ path: `${directory}/fit-${fit}-editor.png` });
      await page.getByRole('button', { name: '保存构图', exact: true }).click();
      await dialog.waitFor({ state: 'hidden' });
      assert.equal(
        await page.evaluate(
          async (id) =>
            (await import('/src/stores/settings.ts')).appSettings.value
              .artwork_compositions[id]?.fit ?? 'height',
          id,
        ),
        fit,
      );
      await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
      await page.waitForTimeout(100);
      await geometry(scene, { fit });
      if (aspect === 1.42) {
        await page
          .getByRole('button', { name: '走近这个故事', exact: true })
          .click();
        await page.locator('.detail-cover-art .landscape-sharp').waitFor();
        await geometry('.detail-cover-art .landscape-sharp', { fit });
        await page.keyboard.press('Escape');
        await page.locator('.showroom-page.is-immersive').waitFor();
        await page.waitForTimeout(150);
      }
      await page.keyboard.press('Escape');
      await page.waitForFunction(
        () =>
          !document
            .querySelector('.showroom-page')
            .classList.contains('is-overlay'),
      );
      await page.setViewportSize({ width: 800, height: 600 });
      await geometry(scene, { fit });
      await page.setViewportSize({ width: 1440, height: 900 });
    }
  }
  console.log(
    '通过：五种展示方式的实时预览、保存、跨页面复用、窄/宽横图及窗口缩放；构图入口为圆形',
  );
  const other = page
    .locator(`.showroom-tile:not([data-showroom-game="${id}"])`)
    .first();
  await other.click();
  await page.waitForTimeout(250);
  await page.locator('.showroom-portrait').waitFor();
  assert.equal(
    await page
      .getByRole('button', { name: '调整背景构图', exact: true })
      .count(),
    1,
  );
  console.log(
    '通过：实时预览、取消回滚、焦点恢复、保存、跨页面复用、恢复默认、无横图相框',
  );
  assert.deepEqual(errors, []);
  await writeFile(
    `${directory}/result.json`,
    JSON.stringify({ scenarios, errors }, null, 2) + '\n',
  );
} finally {
  await browser.close();
}
