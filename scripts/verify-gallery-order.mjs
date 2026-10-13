import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const output = new URL('../.tools/gallery-order-evidence/', import.meta.url)
  .pathname;
mkdirSync(output, { recursive: true });
try {
  const page = await browser.newPage({
    viewport: { width: 1440, height: 1000 },
  });
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto('http://127.0.0.1:1420/#/games');
  await page.locator('.gallery-stage').waitFor();
  const tabs = page.locator('.gallery-tabs');
  assert.equal(await tabs.locator('button span').count(), 6);
  await page.evaluate(async () => {
    const { preview } = await import('/src/stores/library.ts');
    preview.games.slice(0, 4).forEach((game) => {
      game.title += ' · 很长的游戏标题用于验证拖动封面尺寸保持稳定'.repeat(5);
    });
    preview.groups.push({
      group_id: 'order-test',
      name: '排序测试',
      game_ids: preview.games.slice(0, 4).map((g) => g.game_id),
    });
  });
  await tabs.getByRole('button', { name: '排序测试', exact: true }).click();
  assert.equal(
    await tabs
      .getByRole('button', { name: '排序测试', exact: true })
      .locator('span')
      .textContent(),
    '4',
  );
  const checkTabs = async () => {
    const boxes = await tabs.locator('button').evaluateAll((nodes) =>
      nodes.map((node) => {
        const b = node.getBoundingClientRect();
        const badge = node.querySelector('span').getBoundingClientRect();
        return {
          top: b.top,
          height: b.height,
          center: badge.top + badge.height / 2,
        };
      }),
    );
    assert(
      boxes.every(
        (box) =>
          Math.abs(box.top - boxes[0].top) < 0.5 &&
          Math.abs(box.height - boxes[0].height) < 0.5 &&
          Math.abs(box.center - boxes[0].center) < 0.5,
      ),
    );
  };
  await checkTabs();
  const sortButton = page.getByRole('button', { name: '排序', exact: true });
  await sortButton.click();
  const dialog = page.getByRole('dialog', { name: '为故事安排位置' });
  assert.equal(await dialog.getByRole('radio').count(), 7);
  await page.screenshot({
    path: output + 'sort-light.png',
    animations: 'disabled',
  });
  await dialog.getByRole('radio', { name: /作品名称/ }).check();
  await dialog.getByRole('button', { name: '应用排序' }).click();
  await dialog.waitFor({ state: 'hidden' });
  const cards = page.locator('.gallery-stage .cover-card');
  await page.waitForFunction(
    () =>
      !document
        .getAnimations()
        .some(
          (a) =>
            a.playState === 'running' &&
            a.effect?.getTiming().iterations !== Infinity,
        ),
  );
  const before = await cards.evaluateAll((nodes) =>
    nodes.map((n) => n.dataset.gameId),
  );
  await page.waitForFunction(
    () => !document.querySelector('.gallery-move,.gallery-leave-active'),
  );
  const source = await cards.nth(3).locator('.card-art').boundingBox();
  const target = await cards.nth(0).locator('.card-art').boundingBox();
  await page.mouse.move(
    source.x + source.width / 2,
    source.y + source.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(target.x + 12, target.y + target.height / 2, {
    steps: 12,
  });
  await page.locator('.insert-before').waitFor();
  await page.locator('.game-drag-overlay.drag-cover').waitFor();
  const overlay = await page
    .locator('.game-drag-overlay.drag-cover')
    .evaluate((node) => {
      return {
        width: node.offsetWidth,
        height: node.offsetHeight,
        expectedWidth: parseFloat(node.style.width),
        expectedHeight: parseFloat(node.style.height),
        text: !!node.querySelector(':scope > strong, :scope > span'),
        lift: getComputedStyle(node).animationName,
      };
    });
  assert(Math.abs(overlay.width - overlay.expectedWidth) < 1);
  assert(Math.abs(overlay.height - overlay.expectedHeight) < 1);
  assert(Math.abs(overlay.width - source.width) < 5);
  assert(Math.abs(overlay.height - source.height) < 5);
  assert.equal(overlay.text, false);
  assert.equal(overlay.lift, 'drag-cover-lift');
  await page.screenshot({ path: output + 'drag-insertion.png' });
  await page.mouse.up();
  await page.waitForFunction(
    (id) =>
      document.querySelector('.gallery-stage .cover-card')?.dataset.gameId ===
      id,
    before[3],
  );
  assert(!page.url().includes(before[3]));
  const sorted = await cards.evaluateAll((nodes) =>
    nodes.map((n) => n.dataset.gameId),
  );
  assert.deepEqual(sorted, [before[3], ...before.slice(0, 3)]);
  await tabs.getByRole('button', { name: '全部作品', exact: true }).click();
  await tabs.getByRole('button', { name: '排序测试', exact: true }).click();
  await page.waitForFunction(
    () => document.querySelectorAll('.gallery-stage .cover-card').length === 4,
  );
  assert.deepEqual(
    await cards.evaluateAll((nodes) => nodes.map((n) => n.dataset.gameId)),
    sorted,
  );
  await page.waitForFunction(
    () =>
      !document
        .getAnimations()
        .some(
          (a) =>
            a.playState === 'running' &&
            a.effect?.getTiming().iterations !== Infinity,
        ),
  );
  const escapeSource = await cards.nth(3).locator('.card-art').boundingBox();
  const escapeTarget = await cards.nth(0).locator('.card-art').boundingBox();
  await page.mouse.move(escapeSource.x + 40, escapeSource.y + 80);
  await page.mouse.down();
  await page.mouse.move(escapeTarget.x + 12, escapeTarget.y + 80, { steps: 8 });
  await page.locator('.insert-before').waitFor();
  await page.keyboard.press('Escape');
  await page.mouse.up();
  assert.deepEqual(
    await cards.evaluateAll((nodes) => nodes.map((n) => n.dataset.gameId)),
    sorted,
  );
  await sortButton.click();
  assert.equal(
    await dialog.getByRole('radio', { name: /自由排列/ }).isChecked(),
    true,
  );
  await dialog.getByRole('radio', { name: /最早添加/ }).check();
  await page.keyboard.press('Escape');
  await sortButton.click();
  assert.equal(
    await dialog.getByRole('radio', { name: /自由排列/ }).isChecked(),
    true,
  );
  await page.evaluate(async () => {
    const { preview } = await import('/src/stores/library.ts');
    preview.theme = 'dark';
  });
  await page.screenshot({
    path: output + 'sort-dark.png',
    animations: 'disabled',
  });
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: '批量选择', exact: true }).click();
  await cards.first().locator('.cover-open').click();
  assert.equal(
    await page.locator('.selection-count').textContent(),
    '已选择 1 部作品',
  );
  assert.equal(
    await page.getByText('正在读取游戏库…', { exact: true }).count(),
    0,
  );
  await page.setViewportSize({ width: 800, height: 800 });
  await checkTabs();
  assert.deepEqual(errors, []);
  console.log(
    '通过：分类/分组数量、排序选项、跟随封面、插入线、拖动顺序、分组独立保存、取消回退、批量选择、明暗主题、长标题纯封面尺寸、横栏对齐和窄窗口；无页面异常',
  );
} finally {
  await browser.close();
}
