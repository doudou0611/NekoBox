import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
const folder = '.tools/font-evidence';
await mkdir(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({ viewport: { width: 1440, height: 1050 } });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
await page.route('https://**/*', (r) => r.abort());
try {
  await page.goto(`${base}/#/settings`, { waitUntil: 'networkidle' });
  const source = await (
    await page.request.get(`${base}/src/components/settings/FontSettings.vue`)
  ).text();
  const settingsURL = source.match(
    /from "([^"]*\/src\/stores\/settings\.ts[^"]*)"/,
  )[1];
  const fontsURL = source.match(
    /from "([^"]*\/src\/stores\/fonts\.ts[^"]*)"/,
  )[1];
  const panel = page.locator('.font-settings');
  await panel.scrollIntoViewIfNeeded();
  const baseline = await page.evaluate(() => ({
    body: parseFloat(getComputedStyle(document.body).fontSize),
    nav: parseFloat(
      getComputedStyle(document.querySelector('.navigation-rail nav a'))
        .fontSize,
    ),
  }));
  await panel.screenshot({ path: `${folder}/empty-light.png` });
  await panel
    .getByLabel('导入字体文件')
    .setInputFiles([
      '/System/Library/Fonts/Supplemental/Arial.ttf',
      '/System/Library/Fonts/Supplemental/Times New Roman.ttf',
    ]);
  await page.waitForFunction(
    async (url) => (await import(url)).fontLibrary.fonts.length === 2,
    fontsURL,
  );
  await panel.getByRole('combobox', { name: '正文字体', exact: true }).click();
  await page.getByRole('option', { name: /^Arial/ }).click();
  await panel.getByRole('combobox', { name: '标题字体', exact: true }).click();
  await page.getByRole('option', { name: /Times New Roman/ }).click();
  await panel.getByRole('button', { name: /宽松/ }).click();
  const setRange = async (label, value) =>
    panel
      .getByRole('slider', { name: label, exact: true })
      .evaluate((input, v) => {
        input.value = String(v);
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }, value);
  await setRange('正文粗细', 600);
  await setRange('标题粗细', 700);
  await page.waitForFunction(
    () =>
      parseFloat(
        getComputedStyle(document.querySelector('.font-preview-title'))
          .fontSize,
      ) === 39,
  );
  assert.equal(
    await page.evaluate(() =>
      parseFloat(getComputedStyle(document.body).fontSize),
    ),
    baseline.body,
  );
  await panel
    .getByRole('button', { name: '保存字体设置', exact: true })
    .click();
  await page.waitForFunction(
    () =>
      document.documentElement.style.getPropertyValue('--font-scale') === '1.3',
  );
  const applied = await page.evaluate(() => ({
    body: parseFloat(getComputedStyle(document.body).fontSize),
    nav: parseFloat(
      getComputedStyle(document.querySelector('.navigation-rail nav a'))
        .fontSize,
    ),
    family: getComputedStyle(document.body).fontFamily,
    weight: getComputedStyle(document.body).fontWeight,
  }));
  assert(Math.abs(applied.body / baseline.body - 1.3) < 0.01);
  assert(Math.abs(applied.nav / baseline.nav - 1.3) < 0.01);
  assert(applied.family.includes('NekoFont_'));
  assert.equal(applied.weight, '600');
  await panel.screenshot({ path: `${folder}/custom-light.png` });
  await page.evaluate(async (url) => {
    const settings = (await import(url)).appSettings.value.typography;
    if (
      !settings.body_font_id ||
      !settings.title_font_id ||
      settings.body_font_id === settings.title_font_id
    )
      throw new Error('font roles not independent');
  }, settingsURL);
  await panel.getByRole('button', { name: '恢复默认', exact: true }).click();
  await page.waitForFunction(
    () =>
      document.documentElement.style.getPropertyValue('--font-scale') === '1',
  );
  assert.equal(
    await page.evaluate(() =>
      parseFloat(getComputedStyle(document.body).fontSize),
    ),
    baseline.body,
  );
  assert.equal(
    await page.evaluate(
      async (url) => (await import(url)).fontLibrary.fonts.length,
      fontsURL,
    ),
    2,
  );
  // Deleting the selected body face must not change the chosen title face.
  await panel.getByRole('combobox', { name: '正文字体', exact: true }).click();
  await page.getByRole('option', { name: /^Arial/ }).click();
  await panel.getByRole('combobox', { name: '标题字体', exact: true }).click();
  await page.getByRole('option', { name: /Times New Roman/ }).click();
  await panel
    .getByRole('button', { name: '保存字体设置', exact: true })
    .click();
  await page.waitForFunction(() =>
    getComputedStyle(document.body).fontFamily.includes('NekoFont_'),
  );
  await panel
    .getByRole('button', { name: '删除字体 Arial', exact: true })
    .click();
  await panel
    .locator('.font-delete-confirm')
    .getByRole('button', { name: '删除', exact: true })
    .click();
  await page.waitForFunction(
    async (url) => (await import(url)).fontLibrary.fonts.length === 1,
    fontsURL,
  );
  const after = await page.evaluate(
    async (url) => (await import(url)).appSettings.value.typography,
    settingsURL,
  );
  assert.equal(after.body_font_id, null);
  assert(after.title_font_id);
  await panel.getByLabel('导入字体文件').setInputFiles({
    name: 'broken.ttf',
    mimeType: 'font/ttf',
    buffer: Buffer.from('not a font'),
  });
  await panel.getByRole('alert').waitFor();
  assert.equal(
    await page.evaluate(
      async (url) => (await import(url)).fontLibrary.fonts.length,
      fontsURL,
    ),
    1,
  );
  await panel.getByRole('button', { name: '恢复默认', exact: true }).click();
  await page
    .getByRole('radio', { name: '主题：深色展厅', exact: true })
    .check();
  await panel.screenshot({ path: `${folder}/dark.png` });
  await page.setViewportSize({ width: 800, height: 900 });
  await panel.scrollIntoViewIfNeeded();
  const rect = await panel.boundingBox();
  assert(rect.x >= 0 && rect.x + rect.width <= 800);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await panel.screenshot({ path: `${folder}/narrow-dark.png` });
  assert.deepEqual(errors, []);
  await writeFile(
    `${folder}/browser.json`,
    JSON.stringify(
      {
        passed: [
          'real TTF import',
          'independent font roles',
          'local preview before save',
          'global text scaling',
          'independent weights',
          'restore retains library',
          'selected-font deletion fallback',
          'broken font recovery',
          'dark theme',
          'narrow layout',
          'reduced motion',
        ],
        baseline,
        applied,
        errors,
      },
      null,
      2,
    ),
  );
  console.log('Font settings UI checks passed');
} finally {
  await browser.close();
}
