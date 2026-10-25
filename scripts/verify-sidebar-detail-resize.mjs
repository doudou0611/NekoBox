// Offline browser fixtures only: does not access the user's database or settings.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const evidence = '.tools/sidebar-detail-resize-evidence';
await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({
  viewport: { width: 1440, height: 900 },
  reducedMotion: 'reduce',
});
const errors = [],
  sidebar = [],
  details = [];
page.on('pageerror', (error) => errors.push(error.message));
page.setDefaultTimeout(7000);
const wide =
  'data:image/svg+xml;base64,' +
  Buffer.from(
    '<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900"><defs><linearGradient id="s"><stop stop-color="#394664"/><stop offset="1" stop-color="#a8c6dc"/></linearGradient></defs><path fill="url(#s)" d="M0 0H1600V900H0z"/><circle cx="1300" cy="300" r="150" fill="#edd2b9"/><path fill="#525575" d="M1110 900V640Q1300 400 1490 640V900Z"/></svg>',
  ).toString('base64');
async function resize(width, height) {
  await page.setViewportSize({ width, height });
  await page.waitForTimeout(160);
}
async function checkSidebar() {
  const value = await page.evaluate(() => {
    const nav = document.querySelector('.primary-navigation');
    const splitter = document
      .querySelector('.sidebar-divider')
      .getBoundingClientRect();
    const r = nav.getBoundingClientRect();
    return {
      width: innerWidth,
      height: innerHeight,
      expanded: document
        .querySelector('.exhibition-app')
        .classList.contains('rail-expanded'),
      navHeight: nav.clientHeight,
      scrollHeight: nav.scrollHeight,
      gap: parseFloat(getComputedStyle(nav).rowGap),
      navTop: r.top,
      overflowY: getComputedStyle(nav).overflowY,
      brandBottom: document
        .querySelector('.exhibition-mark')
        .getBoundingClientRect().bottom,
      iconHeight: document
        .querySelector('.app-brand-icon')
        .getBoundingClientRect().height,
      splitterTop: splitter.top,
      links: [...nav.children].map((el) => {
        const r = el.getBoundingClientRect();
        return { top: r.top, bottom: r.bottom, height: r.height };
      }),
      listHeight: document
        .querySelector('.sidebar-groups')
        .getBoundingClientRect().height,
    };
  });
  const message = JSON.stringify(value);
  assert.equal(value.links.length, 3, message);
  assert(value.scrollHeight <= value.navHeight + 1, message);
  assert(!['auto', 'scroll'].includes(value.overflowY), message);
  assert(value.navTop >= value.brandBottom + 4, message);
  assert(
    value.links.every(
      (link) => link.bottom <= value.splitterTop && link.height >= 36,
    ),
    message,
  );
  assert(value.splitterTop - value.links.at(-1).bottom <= 5, message);
  assert(value.gap <= 4 && value.listHeight >= 140, message);
  sidebar.push(value);
}
async function checkDetail(crop = { x: 100, y: 50, zoom: 1 }) {
  const value = await page.evaluate(() => {
    const hero = document
      .querySelector('.cover-story-hero')
      .getBoundingClientRect();
    const image = document.querySelector('.detail-cover-art .landscape-sharp');
    const art = image.getBoundingClientRect(),
      area = image.parentElement.getBoundingClientRect();
    const actions = document
      .querySelector('.detail-actions')
      .getBoundingClientRect();
    return {
      width: innerWidth,
      height: innerHeight,
      heroHeight: hero.height,
      artWidth: art.width,
      artHeight: art.height,
      areaWidth: area.width,
      areaHeight: area.height,
      x: art.x - area.x,
      y: art.y - area.y,
      aspect: image.naturalWidth / image.naturalHeight,
      overflow: document.documentElement.scrollWidth > innerWidth,
      actionsInside: actions.bottom <= hero.bottom - 12,
      sameImage: image === window.detailResizeImage,
    };
  });
  const message = JSON.stringify(value);
  assert(value.sameImage && !value.overflow && value.actionsInside, message);
  assert(Math.abs(value.artHeight - value.areaHeight * crop.zoom) < 1, message);
  assert(
    Math.abs(value.artWidth / value.artHeight - value.aspect) < 0.001,
    message,
  );
  assert(
    Math.abs(value.x - ((value.areaWidth - value.artWidth) * crop.x) / 100) < 1,
    message,
  );
  assert(
    Math.abs(value.y - ((value.areaHeight - value.artHeight) * crop.y) / 100) <
      1,
    message,
  );
  details.push(value);
  return value;
}
try {
  await page.goto(base);
  await page.locator('.home-v1').waitFor();
  for (const expanded of [true, false]) {
    if (!expanded)
      await page
        .getByRole('button', { name: '收起游戏总览侧栏', exact: true })
        .click();
    for (const scale of [1, 1.5]) {
      await page.evaluate(
        (scale) =>
          document.documentElement.style.setProperty(
            '--font-scale',
            String(scale),
          ),
        scale,
      );
      for (const height of [600, 720, 900, 1080]) {
        await resize(1280, height);
        await page.waitForTimeout(40);
        await checkSidebar();
      }
    }
  }
  assert(sidebar[0].iconHeight < sidebar[2].iconHeight);
  await page
    .getByRole('button', { name: '展开游戏总览侧栏', exact: true })
    .click();
  await page.evaluate(() =>
    document.documentElement.style.setProperty('--font-scale', '1'),
  );
  await resize(1440, 600);
  await page.screenshot({ path: `${evidence}/sidebar-short.png` });
  assert.equal(
    await page
      .getByRole('separator', { name: '导航与游戏列表占比', exact: true })
      .count(),
    0,
  );
  const divider = await page.locator('.sidebar-divider').boundingBox();
  await page.mouse.move(
    divider.x + divider.width / 2,
    divider.y + divider.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(divider.x + divider.width / 2, divider.y + 100, {
    steps: 6,
  });
  await page.mouse.up();
  assert.deepEqual(
    await page.locator('.sidebar-divider').boundingBox(),
    divider,
  );
  await checkSidebar();
  await page.evaluate(async (wide) => {
    const { preview } = await import('/src/stores/library.ts');
    (await import('/src/stores/settings.ts')).appSettings.value.detail_layout =
      'cover';
    preview.games.find((game) => game.game_id === 'demo-shore').cover_url =
      wide;
    location.hash = '/games/demo-shore';
  }, wide);
  await page.locator('.detail-cover-art.is-landscape').waitFor();
  await page.waitForTimeout(200);
  await page.evaluate(() => {
    window.detailResizeImage = document.querySelector(
      '.detail-cover-art .landscape-sharp',
    );
    window.removedBackgrounds = 0;
    new MutationObserver((records) => {
      for (const record of records)
        for (const node of record.removedNodes)
          if (node instanceof Element && node.matches('.detail-cover-art'))
            window.removedBackgrounds++;
    }).observe(document.querySelector('.detail-cover-backdrop'), {
      childList: true,
    });
  });
  for (let i = 0; i < 3; i++) {
    await page.evaluate(async () => {
      const { preview } = await import('/src/stores/library.ts');
      preview.games = preview.games.map((game) => ({
        ...game,
        duration_minutes: game.duration_minutes + 1,
      }));
    });
    await page.waitForTimeout(50);
    await checkDetail();
  }
  assert.equal(await page.evaluate(() => window.removedBackgrounds), 0);
  for (const [width, height] of [
    [1440, 600],
    [1440, 900],
    [1440, 1080],
    [800, 600],
    [800, 1000],
    [1920, 1080],
  ]) {
    await resize(width, height);
    await checkDetail();
    if (width === 1440 && [600, 1080].includes(height))
      await page.screenshot({ path: `${evidence}/detail-${height}.png` });
  }
  assert(details[4].heroHeight > details[3].heroHeight + 70);
  const crop = { x: 28, y: 72, zoom: 1.25 };
  await page.evaluate(async (crop) => {
    const { appSettings } = await import('/src/stores/settings.ts');
    appSettings.value.artwork_compositions['demo-shore'] = crop;
  }, crop);
  for (const [width, height] of [
    [1440, 600],
    [1440, 1000],
    [800, 600],
  ]) {
    await resize(width, height);
    await checkDetail(crop);
  }
  await page.evaluate(async () => {
    const { preview } = await import('/src/stores/library.ts');
    preview.games.find((game) => game.game_id === 'demo-shore').title =
      '直到星海尽头，与你重逢的那个漫长夏日';
    document.documentElement.style.setProperty('--font-scale', '1.5');
  });
  await page.waitForTimeout(100);
  await checkDetail(crop);
  assert.deepEqual(errors, []);
  await writeFile(
    `${evidence}/geometry.json`,
    JSON.stringify({ sidebar, details, errors }, null, 2),
  );
  console.log(
    `通过：${sidebar.length} 组侧栏分区与字体缩放，三个入口完整、无上部滚动条；${details.length} 组详情页尺寸、等比构图及刷新稳定性。`,
  );
} catch (error) {
  await page.screenshot({ path: `${evidence}/failure.png` });
  throw error;
} finally {
  await browser.close();
}
