// Exercises viewport resizing against offline fixtures; never accesses user data.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';

const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const evidence = '.tools/showroom-resize-evidence';
await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({
  viewport: { width: 1440, height: 900 },
});
page.setDefaultTimeout(7000);
const errors = [];
const samples = [];
page.on('pageerror', (error) => errors.push(error.message));
const source =
  'data:image/svg+xml;base64,' +
  Buffer.from(
    '<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900"><defs><linearGradient id="sky"><stop stop-color="#343b65"/><stop offset="1" stop-color="#96cbd4"/></linearGradient></defs><path fill="url(#sky)" d="M0 0H1600V900H0z"/><circle cx="1320" cy="300" r="170" fill="#edcdb2"/><path d="M1100 900V650Q1320 400 1540 650V900Z" fill="#565b82"/></svg>',
  ).toString('base64');

async function resize(width, height) {
  await page.setViewportSize({ width, height });
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(resolve)),
      ),
  );
}
async function geometry(immersive = false, crop = { x: 100, y: 50, zoom: 1 }) {
  const sample = await page.evaluate(() => {
    const rect = (selector) => {
      const r = document.querySelector(selector).getBoundingClientRect();
      return {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
        bottom: r.bottom,
      };
    };
    const image = document.querySelector('.showroom-artwork .landscape-sharp');
    const area = image.parentElement.getBoundingClientRect();
    const artwork = image.getBoundingClientRect();
    return {
      viewport: { width: innerWidth, height: innerHeight },
      scene: rect('.showroom-scene'),
      copy: rect('.showroom-copy'),
      actions: rect('.showroom-actions'),
      shelf: rect('.showroom-shelf'),
      mount: rect('.showroom-mount'),
      artwork: {
        width: artwork.width,
        height: artwork.height,
        x: artwork.x - area.x,
        y: artwork.y - area.y,
        areaWidth: area.width,
        areaHeight: area.height,
        aspect: image.naturalWidth / image.naturalHeight,
      },
      overflow: document.documentElement.scrollWidth > innerWidth,
      sameImage: image === window.resizeImage,
      transition: getComputedStyle(document.querySelector('.showroom-copy'))
        .transitionDuration,
    };
  });
  const { scene, copy, actions, shelf, artwork: art } = sample;
  const message = JSON.stringify(sample);
  assert(!sample.overflow && sample.sameImage, message);
  assert(Math.abs(art.height - art.areaHeight * crop.zoom) < 1, message);
  assert(Math.abs(art.width / art.height - art.aspect) < 0.001, message);
  assert(
    Math.abs(art.x - ((art.areaWidth - art.width) * crop.x) / 100) < 1,
    message,
  );
  assert(
    Math.abs(art.y - ((art.areaHeight - art.height) * crop.y) / 100) < 1,
    message,
  );
  assert(copy.y >= scene.y + 16, message);
  assert(actions.bottom <= scene.bottom - 12, message);
  if (immersive) {
    assert(Math.abs(scene.x) < 1 && Math.abs(scene.y) < 1, message);
    assert(Math.abs(scene.width - sample.viewport.width) < 1, message);
    assert(Math.abs(scene.height - sample.viewport.height) < 1, message);
    assert(actions.bottom <= shelf.y - 8, message);
  } else {
    assert(shelf.y >= scene.bottom + 3, message);
  }
  samples.push(sample);
  return sample;
}
async function settled(immersive, timeout = 7000) {
  await page.waitForFunction(
    (immersive) => {
      const stage = document.querySelector('.showroom-page');
      return (
        !stage.classList.contains('is-morphing') &&
        stage.classList.contains('is-overlay') === immersive
      );
    },
    immersive,
    { timeout },
  );
}
try {
  await page.goto(base);
  await page.locator('.showroom-copy h2').waitFor();
  await page.evaluate(async (source) => {
    const { preview } = await import('/src/stores/library.ts');
    const id = document.querySelector('.showroom-tile.is-selected').dataset
      .showroomGame;
    const game = preview.games.find((g) => g.game_id === id);
    game.cover_url = source;
    game.title = '直到星海尽头，与你重逢的那个漫长夏日';
  }, source);
  await page.locator('.showroom-artwork .landscape-sharp').waitFor();
  await page.waitForTimeout(1000);
  await page.evaluate(() => {
    window.resizeImage = document.querySelector(
      '.showroom-artwork .landscape-sharp',
    );
  });
  for (const theme of ['light', 'dark']) {
    await page.evaluate(async (theme) => {
      const { preview } = await import('/src/stores/library.ts');
      preview.theme = theme;
    }, theme);
    for (const scale of [1, 1.5]) {
      await page.evaluate((scale) => {
        document.documentElement.style.setProperty(
          '--font-scale',
          String(scale),
        );
      }, scale);
      for (const [width, height] of [
        [1440, 600],
        [1440, 900],
        [1920, 1080],
        [800, 600],
        [800, 1000],
      ]) {
        await resize(width, height);
        await geometry();
      }
    }
  }
  assert(samples[1].scene.height > samples[0].scene.height + 80);
  assert(samples[4].scene.height > samples[3].scene.height + 50);
  await page.screenshot({ path: `${evidence}/home-tall.png` });
  await page.evaluate(() => {
    document.documentElement.style.setProperty('--font-scale', '1');
  });
  await resize(1440, 600);
  await page.screenshot({ path: `${evidence}/home-short.png` });

  // A saved crop must scale with its area instead of retaining stale pixel offsets.
  const crop = { x: 28, y: 72, zoom: 1.25 };
  await page.evaluate(async (crop) => {
    const { appSettings } = await import('/src/stores/settings.ts');
    const id = document.querySelector('.showroom-tile.is-selected').dataset
      .showroomGame;
    appSettings.value.artwork_compositions[id] = crop;
  }, crop);
  for (const [width, height] of [
    [1200, 760],
    [1600, 1000],
    [1440, 900],
  ]) {
    await resize(width, height);
    await geometry(false, crop);
  }
  await page.waitForTimeout(180);
  await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
  await page.waitForTimeout(100);
  await resize(1200, 700);
  await settled(true, 500);
  await geometry(true, crop);
  for (const [width, height] of [
    [1280, 600],
    [1600, 1000],
    [1024, 720],
    [1440, 900],
  ]) {
    await resize(width, height);
    await geometry(true, crop);
  }
  await page.screenshot({ path: `${evidence}/immersive.png` });
  await page.waitForTimeout(180);
  await page.keyboard.press('Escape');
  await page.waitForTimeout(100);
  await resize(1440, 660);
  await settled(false, 500);
  await geometry(false, crop);
  assert.equal(await page.evaluate(() => document.body.style.overflow), '');
  assert(
    await page
      .locator('[data-home-immersive]')
      .evaluate((el) => el === document.activeElement),
  );

  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
  await settled(true);
  await resize(1000, 600);
  await geometry(true, crop);
  await page.keyboard.press('Escape');
  await settled(false);
  await geometry(false, crop);
  assert.deepEqual(errors, []);
  await writeFile(
    `${evidence}/geometry.json`,
    JSON.stringify(samples, null, 2),
  );
  console.log(
    `通过：${samples.length} 组窗口尺寸、长标题、字体缩放、主题及构图检查；进出沉浸中途缩放、实时跟随、焦点恢复和减少动态效果。`,
  );
} catch (error) {
  await page.screenshot({ path: `${evidence}/failure.png` });
  throw error;
} finally {
  await browser.close();
}
