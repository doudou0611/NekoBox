// Isolated preview files and settings; never opens the real library.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const editorModule = await fetch(
  'http://127.0.0.1:1420/src/components/ArtworkCompositionEditor.vue',
).then((r) => r.text());
const settingsUrl = editorModule.match(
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
page.on('pageerror', (e) => errors.push(e.message));
const dir = '.tools/custom-artwork-evidence';
await mkdir(dir, { recursive: true });
const current =
  '.showroom-art-layer:not(.showroom-art-leave-active) .landscape-sharp';
const edit = () =>
  page.getByRole('button', { name: '调整背景构图', exact: true });
const dialog = () =>
  page.getByRole('dialog', { name: '调整背景构图', exact: true });
const upload = (image) =>
  page.getByLabel('导入背景图片', { exact: true }).setInputFiles({
    name: 'landscape.png',
    mimeType: 'image/png',
    buffer: Buffer.from(image.split(',')[1], 'base64'),
  });
const setting = (id) =>
  page.evaluate(
    async ({ id, url }) =>
      (await import(url)).appSettings.value.artwork_compositions[id],
    { id, url: settingsUrl },
  );
async function slider(name, value) {
  await page
    .getByRole('slider', { name, exact: true })
    .evaluate((el, value) => {
      el.value = String(value);
      el.dispatchEvent(new Event('input', { bubbles: true }));
    }, value);
  await page.waitForTimeout(80);
}
try {
  await page.goto('http://127.0.0.1:1420');
  await page.locator('.showroom-tile').first().waitFor();
  const id = await page
    .locator('.showroom-tile.is-selected')
    .getAttribute('data-showroom-game');
  const cover = await page.evaluate(
    async (id) =>
      (await import('/src/stores/library.ts')).preview.games.find(
        (g) => g.game_id === id,
      ).cover_url,
    id,
  );
  const source = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    canvas.width = 1600;
    canvas.height = 900;
    const ctx = canvas.getContext('2d');
    const gradient = ctx.createLinearGradient(0, 0, 1600, 900);
    gradient.addColorStop(0, '#574976');
    gradient.addColorStop(1, '#abd5de');
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, 1600, 900);
    ctx.fillStyle = '#f2cfc4';
    ctx.beginPath();
    ctx.arc(1280, 310, 130, 0, Math.PI * 2);
    ctx.fill();
    return canvas.toDataURL('image/png');
  });
  await edit().click();
  await upload(source);
  await page.waitForFunction(
    (selector) => !!document.querySelector(selector),
    current,
  );
  assert.equal(
    await setting(id),
    undefined,
    'choosing an image is only a draft',
  );
  await page.getByRole('button', { name: '取消', exact: true }).click();
  await dialog().waitFor({ state: 'hidden' });
  await page.locator(current).waitFor({ state: 'detached' });
  await edit().click();
  await upload(source);
  await page.getByText('自定义图片 · 随软件保存', { exact: true }).waitFor();
  await slider('画面缩放', 1.25);
  await slider('水平位置', 25);
  await page.getByRole('button', { name: '保存构图', exact: true }).click();
  await dialog().waitFor({ state: 'hidden' });
  const saved = await setting(id);
  assert.equal(saved.image.path, source);
  assert.equal(saved.zoom, 1.25);
  assert.equal(saved.x, 25);
  assert.equal(
    await page.evaluate(
      async (id) =>
        (await import('/src/stores/library.ts')).preview.games.find(
          (g) => g.game_id === id,
        ).cover_url,
      id,
    ),
    cover,
  );
  await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
  await page
    .locator('.showroom-header-actions .artwork-compose-button')
    .waitFor();
  for (const width of [800, 1440, 1920])
    for (const scale of [100, 150]) {
      await page.setViewportSize({ width, height: 1000 });
      await page.evaluate(
        async ({ scale, url }) => {
          (await import(url)).appSettings.value.typography.text_scale = scale;
        },
        { scale, url: settingsUrl },
      );
      await page.waitForTimeout(100);
      const a = await edit().boundingBox(),
        b = await page
          .getByRole('button', { name: '退出沉浸', exact: false })
          .boundingBox();
      assert(
        Math.abs(a.width - a.height) < 1 && Math.abs(a.height - b.height) < 1,
        JSON.stringify({ a, b }),
      );
      assert(
        Math.min(a.x + a.width, b.x + b.width) <= Math.max(a.x, b.x) ||
          Math.min(a.y + a.height, b.y + b.height) <= Math.max(a.y, b.y),
      );
    }
  await page.setViewportSize({ width: 1440, height: 1000 });
  await edit().click();
  await page.getByLabel('导入背景图片', { exact: true }).setInputFiles({
    name: 'bad.png',
    mimeType: 'image/png',
    buffer: Buffer.from('invalid png'),
  });
  await dialog().getByRole('alert').waitFor();
  assert.equal((await setting(id)).image.path, source);
  await page.getByRole('button', { name: '恢复默认', exact: false }).click();
  await page.getByText('自定义图片 · 随软件保存', { exact: true }).waitFor();
  await page.getByRole('button', { name: '取消', exact: true }).click();
  await page.evaluate(async (url) => {
    (await import(url)).appSettings.value.detail_layout = 'cover';
  }, settingsUrl);
  await page.getByRole('button', { name: '走近这个故事', exact: true }).click();
  await page.locator('.detail-cover-art .landscape-sharp').waitFor();
  assert.equal(
    await page
      .locator('.detail-cover-art .landscape-sharp')
      .getAttribute('src'),
    source,
  );
  await edit().click();
  await page.screenshot({ path: `${dir}/editor.png` });
  await page.getByRole('button', { name: '恢复自动背景', exact: true }).click();
  await page.getByRole('button', { name: '取消', exact: true }).click();
  await page.locator('.detail-cover-art .landscape-sharp').waitFor();
  assert.equal((await setting(id)).image.path, source);
  await edit().click();
  await page.getByRole('button', { name: '恢复自动背景', exact: true }).click();
  await page.getByRole('button', { name: '保存构图', exact: true }).click();
  await dialog().waitFor({ state: 'hidden' });
  assert.equal(await setting(id), undefined);
  await page.locator('.detail-cover-keepsake').waitFor();
  assert.deepEqual(errors, []);
  console.log(
    'Passed: missing-background import entry; import/cancel/save; invalid-file recovery; shared custom art in home/immersion/detail; original cover unchanged; reset crop retains image; automatic-background rollback/removal; six identical-size/non-overlapping button layouts.',
  );
} finally {
  await browser.close();
}
