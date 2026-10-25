import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';

const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const evidence = '.tools/showroom-evidence';
await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const errors = [];
const passed = [];
async function scenario(name, options, run) {
  if (
    process.env.SHOWROOM_SCENARIO &&
    !name.includes(process.env.SHOWROOM_SCENARIO)
  )
    return;
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    ...options,
  });
  const page = await context.newPage();
  page.on('pageerror', (error) =>
    errors.push(`${name}: ${error.stack ?? error.message}`),
  );
  page.on('console', (message) => {
    if (message.text().includes('Failed to resolve component'))
      errors.push(`${name}: ${message.text()}`);
  });
  page.setDefaultTimeout(7000);
  try {
    await run(page);
    passed.push(name);
    console.log('通过：' + name);
  } catch (error) {
    await page.screenshot({ path: `${evidence}/failure.png`, fullPage: true });
    console.error(
      JSON.stringify(
        {
          url: page.url(),
          errors,
          state: await page.evaluate(() => ({
            text: document.body.innerText.slice(0, 1800),
            commands: window.showroomCommands,
          })),
        },
        null,
        2,
      ),
    );
    throw error;
  } finally {
    await context.close();
  }
}
const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900"><defs><linearGradient id="sky" x2="1" y2="1"><stop stop-color="#383651"/><stop offset="1" stop-color="#b5a0c6"/></linearGradient></defs><path fill="url(#sky)" d="M0 0h1600v900H0Z"/><circle cx="1120" cy="270" r="95" fill="#f5e1cb"/><path d="M0 740Q400 500 800 700T1600 610V900H0Z" fill="#61647e"/><path d="M0 820Q400 650 900 780T1600 730V900H0Z" fill="#2a3449"/></svg>`;
const landscape =
  'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
try {
  await scenario('首页整合、清晰主体、展开动画和原位返回', {}, async (page) => {
    await page.goto(base);
    await page.locator('.showroom-copy h2').waitFor();
    assert.deepEqual(
      await page
        .locator('.home-welcome-actions button')
        .allTextContents()
        .then((labels) => labels.map((label) => label.trim())),
      ['搜索游戏', '沉浸模式', '添加游戏'],
    );
    await page.locator('.showroom-tile .preview-cover img').first().waitFor();
    assert.equal(
      await page.locator('.showroom-tile .preview-cover').count(),
      await page.locator('.showroom-tile').count(),
    );
    assert.equal(
      await page.getByRole('link', { name: '进入展厅', exact: true }).count(),
      0,
    );
    assert.equal(
      await page
        .getByRole('heading', { name: '最近游玩', exact: true })
        .count(),
      0,
    );
    assert.equal(await page.locator('.home-dashboard').count(), 1);
    assert.equal(await page.getByRole('heading', { level: 1 }).count(), 1);
    await page.evaluate(async (source) => {
      const { preview } = await import('/src/stores/library.ts');
      const id = document.querySelector('.showroom-tile.is-selected').dataset
        .showroomGame;
      preview.games.find((g) => g.game_id === id).cover_url = source;
    }, landscape);
    await page.locator('.showroom-scene.has-landscape').waitFor();
    await page.waitForTimeout(1000);
    const border = await page.locator('.showroom-scene').evaluate((el) => {
      const s = getComputedStyle(el);
      return {
        bottom: s.borderBottomStyle,
        width: parseFloat(s.borderBottomWidth),
        radius: parseFloat(s.borderBottomLeftRadius),
      };
    });
    assert.equal(border.bottom, 'solid');
    assert(border.width > 0 && border.radius > 0);
    assert.equal(await page.locator('.showroom-edge-blur').count(), 0);
    await page.evaluate(() => scrollTo(0, 40));
    const original = await page.locator('.showroom-page').boundingBox();
    const originalScene = await page.locator('.showroom-scene').boundingBox();
    const originalSidebar = await page
      .locator('#navigation-rail')
      .boundingBox();
    const scroll = await page.evaluate(() => scrollY);
    await page.evaluate(() => {
      window.showcaseImage = document.querySelector('.landscape-sharp');
    });
    await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
    await page.waitForTimeout(150);
    const between = await page.locator('.showroom-scene').boundingBox();
    assert.deepEqual(
      await page.locator('#navigation-rail').boundingBox(),
      originalSidebar,
      'sidebar must stay stationary',
    );
    assert(
      between.width > originalScene.width && between.width < 1440,
      'expansion must animate between the card and window',
    );
    await page.waitForTimeout(850);
    assert(
      await page.evaluate(
        () =>
          window.showcaseImage === document.querySelector('.landscape-sharp'),
      ),
      'image must survive the mode switch',
    );
    assert(await page.locator('.home-dashboard').evaluate((el) => el.inert));
    await page.keyboard.press('Escape');
    await page.waitForFunction(
      () =>
        !document
          .querySelector('.showroom-page')
          .classList.contains('is-overlay'),
    );
    const restored = await page.locator('.showroom-page').boundingBox();
    for (const key of ['x', 'y', 'width', 'height'])
      assert(Math.abs(restored[key] - original[key]) < 1, key);
    assert.equal(await page.evaluate(() => scrollY), scroll);
    assert.equal(
      await page.locator('.home-dashboard').evaluate((el) => el.inert),
      false,
    );
    assert(
      await page
        .locator('[data-home-immersive]')
        .evaluate((el) => el === document.activeElement),
    );
    // Escape during the expansion cancels cleanly and never leaves a teleported stage.
    await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
    await page.waitForTimeout(100);
    await page.keyboard.press('Escape');
    await page.waitForFunction(
      () =>
        !document
          .querySelector('.showroom-page')
          .classList.contains('is-overlay'),
    );
    assert.equal(await page.evaluate(() => document.body.style.overflow), '');
    await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
    await page.waitForTimeout(950);
    await page.setViewportSize({ width: 1024, height: 720 });
    await page.keyboard.press('Escape');
    await page.waitForFunction(
      () =>
        !document
          .querySelector('.showroom-page')
          .classList.contains('is-overlay'),
    );
    const afterResize = await page.locator('.showroom-page').boundingBox();
    const anchor = await page.locator('.showroom-mount').boundingBox();
    assert(
      Math.abs(afterResize.x - anchor.x) < 1 &&
        Math.abs(afterResize.width - anchor.width) < 1,
    );
  });
  await scenario(
    '首页入口、选中联动、键盘、沉浸切换与闲置唤醒',
    {},
    async (page) => {
      await page.goto(base);
      await page.locator('.showroom-copy h2').waitFor();
      await page.locator('.showroom-copy h2').waitFor();
      const first = await page.locator('.showroom-copy h2').innerText();
      await page.locator('.showroom-tile').nth(1).click();
      await page.waitForFunction(
        (title) =>
          document.querySelector('.showroom-copy h2')?.textContent !== title,
        first,
      );
      const selected = await page
        .locator('.showroom-tile.is-selected')
        .getAttribute('data-showroom-game');
      await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
      await page.waitForFunction(
        () =>
          document.querySelector('.showroom-page').getBoundingClientRect().x <
          1,
      );
      assert(await page.locator('#navigation-rail').evaluate((el) => el.inert));
      assert.equal(
        await page
          .locator('.showroom-tile.is-selected')
          .getAttribute('data-showroom-game'),
        selected,
      );
      await page.mouse.move(1250, 300);
      await page.waitForFunction(
        () =>
          document
            .querySelector('.showroom-page')
            .classList.contains('is-idle'),
        { timeout: 6500 },
      );
      await page.mouse.move(1240, 300);
      await page.waitForFunction(
        () =>
          !document
            .querySelector('.showroom-page')
            .classList.contains('is-idle'),
      );
      await page.keyboard.press('ArrowRight');
      await page.waitForFunction(
        (id) =>
          document.querySelector('.showroom-tile.is-selected').dataset
            .showroomGame !== id,
        selected,
      );
      assert(
        await page
          .locator('.showroom-tile.is-selected')
          .evaluate((el) => el === document.activeElement),
      );
      await page.keyboard.press('Escape');
      await page.waitForFunction(
        () =>
          !document
            .querySelector('.showroom-page')
            .classList.contains('is-overlay'),
      );
      assert.equal(
        await page.locator('#navigation-rail').evaluate((el) => el.inert),
        false,
      );
      assert.equal(await page.evaluate(() => document.body.style.overflow), '');
      await page.getByRole('button', { name: '心中珍藏', exact: true }).click();
      const expected = await page.evaluate(
        async () =>
          (await import('/src/stores/library.ts')).preview.games.filter(
            (g) => g.favorite,
          ).length,
      );
      assert.equal(await page.locator('.showroom-tile').count(), expected);
      await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
      await page
        .getByRole('button', { name: '走近这个故事', exact: true })
        .click();
      await page.locator('[data-detail-stage]').waitFor();
      assert.equal(await page.evaluate(() => document.body.style.overflow), '');
      assert.equal(await page.locator('.showroom-immersive').count(), 0);
    },
  );
  await scenario(
    '明暗主题、横图构图、窄窗口、长标题与缺图',
    {},
    async (page) => {
      await page.goto(`${base}/#/showroom`);
      await page.locator('.showroom-copy h2').waitFor();
      for (const theme of ['light', 'dark']) {
        await page.evaluate(async (theme) => {
          (await import('/src/stores/library.ts')).preview.theme = theme;
        }, theme);
        await page.waitForTimeout(900);
        await page.screenshot({ path: `${evidence}/normal-${theme}.png` });
        await page
          .getByRole('button', { name: '沉浸模式', exact: true })
          .click();
        await page.waitForTimeout(950);
        await page.screenshot({ path: `${evidence}/immersive-${theme}.png` });
        await page.keyboard.press('Escape');
        await page.waitForTimeout(900);
      }
      await page.evaluate(async (source) => {
        const { preview } = await import('/src/stores/library.ts');
        const id = document.querySelector('.showroom-tile.is-selected').dataset
          .showroomGame;
        preview.games.find((g) => g.game_id === id).cover_url = source;
      }, landscape);
      await page.locator('.showroom-scene.has-landscape').waitFor();
      await page.waitForTimeout(950);
      await page.screenshot({ path: `${evidence}/landscape-dark.png` });
      await page.evaluate(async () => {
        const { preview } = await import('/src/stores/library.ts');
        const id = document.querySelector('.showroom-tile.is-selected').dataset
          .showroomGame;
        const game = preview.games.find((g) => g.game_id === id);
        game.title = '在漫长的夏日尽头与你重逢的故事，以及尚未写完的最后一封信';
        preview.missing_cover = true;
      });
      for (const width of [1024, 800]) {
        await page.setViewportSize({ width, height: 720 });
        await page.waitForTimeout(950);
        assert(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= innerWidth,
          ),
        );
        const button = await page
          .locator('.showroom-actions .primary-button')
          .boundingBox();
        const shelf = await page.locator('.showroom-shelf').boundingBox();
        assert(
          button.y + button.height <= shelf.y,
          `launch overlaps shelf at ${width}`,
        );
        await page.screenshot({ path: `${evidence}/narrow-${width}.png` });
      }
      await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
      await page.setViewportSize({ width: 1024, height: 600 });
      await page.waitForTimeout(950);
      await page.screenshot({ path: `${evidence}/short-immersive.png` });
      assert(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= innerWidth,
        ),
      );
    },
  );
  await scenario(
    '空库、空分类与减弱动画',
    { reducedMotion: 'reduce' },
    async (page) => {
      await page.goto(`${base}/#/showroom`);
      await page.locator('.showroom-copy h2').waitFor();
      await page.evaluate(async () => {
        const { preview } = await import('/src/stores/library.ts');
        preview.games.forEach((g) => {
          g.favorite = false;
        });
      });
      await page.getByRole('button', { name: '心中珍藏', exact: true }).click();
      await page.locator('.showroom-empty').waitFor();
      await page
        .getByRole('button', { name: '浏览全部作品', exact: true })
        .click();
      await page.locator('.showroom-copy h2').waitFor();
      await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
      assert(
        await page
          .locator('.showroom-scene')
          .evaluate(
            (el) => parseFloat(getComputedStyle(el).transitionDuration) < 0.001,
          ),
      );
      assert.equal(
        await page
          .locator('.exhibition-main')
          .evaluate((el) => getComputedStyle(el).transitionDuration),
        '0s',
      );
      await page.keyboard.press('Escape');
      await page.evaluate(async () => {
        (await import('/src/stores/library.ts')).preview.show_empty = true;
      });
      await page
        .locator('.showroom-empty')
        .getByRole('button', { name: '添加游戏', exact: true })
        .waitFor();
      await page.screenshot({ path: `${evidence}/empty.png` });
    },
  );
  await scenario('作品摘句与沉浸阅读基线', {}, async (page) => {
    await page.goto(base);
    await page.locator('.showroom-tile').first().waitFor();
    await page.getByRole('button', { name: '全部作品', exact: true }).click();
    await page.evaluate(async () => {
      const { preview } = await import('/src/stores/library.ts');
      preview.theme = 'dark';
      preview.games.forEach((game, index) => {
        game.description =
          '「无论潮汐如何来去，我们都会在故事的第' + index + '站重逢。」';
      });
    });
    const verifyPassage = async () => {
      const id = await page
        .locator('.showroom-slide:not(.showroom-slide-leave-active)')
        .getAttribute('data-presentation-game');
      for (const parent of ['.home-welcome', '.showroom-header']) {
        const passage = page.locator(
          parent + ' figure:not(.game-passage-leave-active)',
        );
        await passage.waitFor({ state: 'attached' });
        assert.equal(await passage.getAttribute('data-passage-game'), id);
        assert.match(await passage.textContent(), /简介引文/);
        assert.match(
          await passage.locator('blockquote').textContent(),
          /无论潮汐如何来去/,
        );
      }
    };
    await page.waitForTimeout(650);
    await verifyPassage();
    assert.equal(
      await page
        .getByText('YOUR STORY, STILL UNFOLDING', { exact: true })
        .count(),
      0,
    );
    assert.equal(
      await page.getByText('让故事，继续发生。', { exact: true }).count(),
      0,
    );
    await page.evaluate(async () => {
      const { preview } = await import('/src/stores/library.ts');
      preview.games.forEach(
        (game) =>
          (game.description =
            '「无论潮汐如何来去，' +
            '我们仍会沿着故事的海岸寻找那道光，'.repeat(18) +
            '再度重逢。」'),
      );
    });
    await page.locator('.home-welcome blockquote.is-overflowing').waitFor();
    const line = await page
      .locator(
        '.home-welcome blockquote:not(.game-passage-leave-active blockquote)',
      )
      .last()
      .evaluate((el) => ({
        height: el.clientHeight,
        line: parseFloat(getComputedStyle(el).lineHeight),
        mask: getComputedStyle(el.querySelector('.game-passage-line'))
          .maskImage,
        haze: getComputedStyle(el.querySelector('.game-passage-haze')).filter,
      }));
    assert(
      Math.abs(line.height - line.line) < 2 &&
        line.mask !== 'none' &&
        line.haze.includes('blur'),
    );
    await page.waitForTimeout(350);
    await page.screenshot({ path: evidence + '/passage-home.png' });
    await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
    await page.waitForTimeout(900);
    for (const width of [800, 1280, 1920]) {
      await page.setViewportSize({ width, height: 900 });
      await page.waitForTimeout(900);
      const geometry = await page.evaluate(() => {
        const rect = (selector) =>
          document.querySelector(selector).getBoundingClientRect();
        const title = rect('.showroom-copy h2');
        const quote = rect('.showroom-header .game-passage');
        const filter = rect('.showroom-filters');
        const cover = rect('.showroom-tile-cover');
        const counter = rect('.showroom-edition');
        const mode = rect('.showroom-mode');
        return {
          lefts: [title.x, quote.x, filter.x, cover.x],
          quoteBottom: quote.bottom,
          counterTop: counter.top,
          quoteRight: quote.right,
          buttonLeft: mode.left,
          overflow: document.documentElement.scrollWidth > innerWidth,
        };
      });
      assert(
        Math.max(...geometry.lefts) - Math.min(...geometry.lefts) < 1,
        JSON.stringify(geometry),
      );
      assert(
        geometry.quoteBottom < geometry.counterTop &&
          geometry.quoteRight < geometry.buttonLeft &&
          !geometry.overflow,
        JSON.stringify(geometry),
      );
      await verifyPassage();
    }
    await page.mouse.move(400, 300);
    await page.waitForTimeout(550);
    await page.screenshot({ path: evidence + '/passage-immersive.png' });
    for (let i = 0; i < 6; i++) {
      await page
        .locator('.showroom-tile')
        .nth(i % 2)
        .click();
      await page.waitForTimeout(50);
    }
    await page.waitForTimeout(900);
    await verifyPassage();
    await page.evaluate(async () => {
      const { preview } = await import('/src/stores/library.ts');
      const id = document.querySelector('.showroom-tile.is-selected').dataset
        .showroomGame;
      preview.games.find((game) => game.game_id === id).description = '';
    });
    await page.waitForTimeout(400);
    assert.match(
      await page
        .locator('.showroom-header figure:not(.game-passage-leave-active)')
        .innerText(),
      /作品简介待补充/,
    );
    await page.evaluate(async () => {
      const { preview } = await import('/src/stores/library.ts');
      const id = document.querySelector('.showroom-tile.is-selected').dataset
        .showroomGame;
      preview.games.find((game) => game.game_id === id).description =
        '「这是刚刚更新的作品介绍中的独立引语。」';
    });
    await page
      .getByRole('button', { name: '走近这个故事', exact: true })
      .click();
    await page.locator('[data-detail-stage]').waitFor();
    const snapshot = page.locator('[data-showroom-detail-snapshot]');
    assert.equal(
      await snapshot.locator('.game-passage figure').count(),
      1,
      'navigation snapshot must not revive an outgoing passage',
    );
    await snapshot.waitFor({ state: 'detached' });
    await page.keyboard.press('Escape');
    await page.locator('.showroom-page.is-immersive').waitFor();
    await page.waitForTimeout(900);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(900);
  });
  for (const viewport of [
    { width: 1280, height: 900 },
    { width: 1920, height: 1080 },
    { width: 2560, height: 1080 },
  ]) {
    await scenario(
      `横图比例 · ${viewport.width}×${viewport.height}`,
      { viewport },
      async (page) => {
        await page.goto(base);
        await page.locator('.showroom-tile').first().waitFor();
        const verify = async () => {
          const frame = await page
            .locator('.showroom-art-layer:not(.showroom-art-leave-active)')
            .evaluate((layer) => {
              const image = layer.querySelector('.landscape-sharp');
              const backdrop = layer.querySelector('.landscape-ambient');
              const r = image.getBoundingClientRect();
              const area = layer.getBoundingClientRect();
              const b = backdrop.getBoundingClientRect();
              return {
                ratio: r.width / r.height,
                original: image.naturalWidth / image.naturalHeight,
                contained: r.top >= area.top - 1 && r.bottom <= area.bottom + 1,
                fills:
                  Math.abs(r.width - area.width) < 1 ||
                  Math.abs(r.height - area.height) < 1,
                rightAligned: Math.abs(r.right - area.right) < 1,
                centered:
                  Math.abs(
                    (r.top + r.bottom) / 2 - (area.top + area.bottom) / 2,
                  ) < 1,
                ambient:
                  b.left < area.left &&
                  b.right > area.right &&
                  b.top < area.top &&
                  b.bottom > area.bottom,
                mask: getComputedStyle(image).maskImage,
              };
            });
          assert(
            Math.abs(frame.ratio - frame.original) < 0.01,
            JSON.stringify(frame),
          );
          assert(
            frame.contained &&
              frame.fills &&
              frame.rightAligned &&
              frame.centered &&
              frame.ambient,
            JSON.stringify(frame),
          );
          assert.notEqual(frame.mask, 'none');
        };
        for (const [width, height] of [
          [1350, 1000],
          [1600, 900],
          [3000, 900],
        ]) {
          const source =
            'data:image/svg+xml;base64,' +
            Buffer.from(
              svg.replace(
                'width="1600" height="900"',
                `width="${width}" height="${height}" viewBox="0 0 1600 900" preserveAspectRatio="none"`,
              ),
            ).toString('base64');
          await page.evaluate(async (source) => {
            const { preview } = await import('/src/stores/library.ts');
            const id = document.querySelector('.showroom-tile.is-selected')
              .dataset.showroomGame;
            preview.games.find((game) => game.game_id === id).cover_url =
              source;
            preview.theme = 'dark';
          }, source);
          await page.waitForFunction(
            (source) =>
              document
                .querySelector(
                  '.showroom-art-layer:not(.showroom-art-leave-active) .landscape-sharp',
                )
                ?.getAttribute('src') === source,
            source,
          );
          await page.waitForTimeout(650);
          await verify();
          if (viewport.width === 1920 && width === 1600) {
            const area = await page.locator('.showroom-scene').boundingBox();
            const shelf = await page.locator('.showroom-shelf').boundingBox();
            assert(
              shelf.y >= area.y + area.height + 12,
              'filters must sit below the closed banner edge',
            );
            assert(
              area.width / area.height < 2.3,
              'home banner must not retain the old excessively wide ratio',
            );
            await page.screenshot({ path: `${evidence}/aspect-home.png` });
            await page.evaluate(async () => {
              (await import('/src/stores/library.ts')).preview.theme = 'light';
            });
            await page.waitForTimeout(400);
            await page.screenshot({
              path: `${evidence}/aspect-home-light.png`,
            });
            await page.evaluate(async () => {
              (await import('/src/stores/library.ts')).preview.theme = 'dark';
            });
          }
          await page
            .getByRole('button', { name: '沉浸模式', exact: true })
            .click();
          for (let i = 0; i < 5; i++) {
            await page.waitForTimeout(170);
            await verify();
          }
          if (viewport.width === 1920 && width === 1600)
            await page.screenshot({ path: `${evidence}/aspect-immersive.png` });
          await page.keyboard.press('Escape');
          for (let i = 0; i < 5; i++) {
            await page.waitForTimeout(170);
            await verify();
          }
          await page.waitForTimeout(50);
          await verify();
        }
      },
    );
  }
  for (const reduced of [false, true]) {
    await scenario(
      `沉浸到详情转场${reduced ? ' · 减少动态效果' : ' · 完整动画'}`,
      { reducedMotion: reduced ? 'reduce' : 'no-preference' },
      async (page) => {
        await page.goto(base);
        await page.locator('.showroom-tile').first().waitFor();
        await page
          .getByRole('button', { name: '全部作品', exact: true })
          .click();
        const gameId = await page
          .locator('.showroom-tile.is-selected')
          .getAttribute('data-showroom-game');
        await page.evaluate(async (source) => {
          const { preview } = await import('/src/stores/library.ts');
          const id = document.querySelector('.showroom-tile.is-selected')
            .dataset.showroomGame;
          preview.games.find((game) => game.game_id === id).cover_url = source;
          preview.theme = 'dark';
        }, landscape);
        await page.locator('.showroom-scene.has-landscape').waitFor();
        await page.waitForTimeout(reduced ? 50 : 650);
        await page
          .getByRole('button', { name: '沉浸模式', exact: true })
          .click();
        await page.waitForTimeout(reduced ? 100 : 900);
        const source = await page
          .locator('.showroom-page.is-immersive')
          .boundingBox();
        assert(source.width > 1400 && source.height > 850);
        await page
          .getByRole('button', { name: '走近这个故事', exact: true })
          .click();
        await page.locator('[data-detail-stage]').waitFor();
        const snapshot = page.locator('[data-showroom-detail-snapshot]');
        if (!reduced) {
          await snapshot.waitFor();
          await page.waitForTimeout(170);
          const frame = await snapshot.evaluate((el) => ({
            opacity: Number(getComputedStyle(el).opacity),
            sceneWidth: el
              .querySelector('.showroom-scene')
              .getBoundingClientRect().width,
            inert: el.inert,
            ids: el.querySelectorAll('[id]').length,
            animationCount: el.getAnimations({ subtree: true }).length,
          }));
          assert(frame.opacity > 0 && frame.opacity < 1);
          assert(
            frame.sceneWidth > 0 && frame.sceneWidth < source.width,
            'the cover must shrink toward the detail hero',
          );
          assert(frame.inert && frame.ids === 0 && frame.animationCount > 0);
          assert.equal(
            await page
              .locator('[data-detail-stage]')
              .evaluate((el) => el.inert),
            true,
          );
          await page.screenshot({
            path: `${evidence}/immersive-detail-mid.png`,
          });
        }
        await snapshot.waitFor({ state: 'detached', timeout: 1500 });
        assert.equal(
          await page.locator('[data-detail-stage]').evaluate((el) => el.inert),
          false,
        );
        assert.equal(
          await page.evaluate(
            () => document.documentElement.dataset.sharedTransition,
          ),
          'idle',
        );
        assert.equal(
          await page.evaluate(() =>
            document.activeElement?.hasAttribute('data-detail-heading'),
          ),
          true,
        );
        assert.equal(
          await page.evaluate(() => document.body.style.overflow),
          '',
        );
        await page.keyboard.press('Escape');
        await page
          .locator(
            '.showroom-page.is-immersive:not([data-showroom-detail-snapshot])',
          )
          .waitFor();
        await page.waitForTimeout(reduced ? 100 : 900);
        assert.equal(
          await page
            .locator('.showroom-tile.is-selected')
            .getAttribute('data-showroom-game'),
          gameId,
        );
        // Reverse the entry while its snapshot and destination animations are live.
        await page
          .getByRole('button', { name: '走近这个故事', exact: true })
          .click();
        await page.locator('[data-detail-stage]').waitFor();
        await page.keyboard.press('Escape');
        await page
          .locator(
            '.showroom-page.is-immersive:not([data-showroom-detail-snapshot])',
          )
          .waitFor();
        await page.waitForTimeout(reduced ? 100 : 900);
        assert.equal(await snapshot.count(), 0);
        assert.equal(await page.locator('[data-shared-overlay]').count(), 0);
        await page.keyboard.press('Escape');
        await page.waitForTimeout(reduced ? 100 : 900);
        assert.equal(
          await page.evaluate(() => document.body.style.overflow),
          '',
        );
        assert.equal(
          await page.locator('#navigation-rail').evaluate((el) => el.inert),
          false,
        );
      },
    );
  }
  await scenario(
    '桌面启动页、非剧透截图与真实启动命令边界',
    {},
    async (page) => {
      let delayedDecode = false;
      await page.route('**/__showroom_shot/**', async (route) => {
        if (route.request().url().includes('missing.png')) {
          await route.fulfill({ status: 404, body: '' });
          return;
        }
        if (route.request().url().includes('b'.repeat(64)) && !delayedDecode) {
          delayedDecode = true;
          await new Promise((resolve) => setTimeout(resolve, 650));
        }
        await route.fulfill({
          contentType: 'image/svg+xml',
          body: route.request().url().includes('portrait')
            ? svg.replace(
                'width="1600" height="900"',
                'width="600" height="900"',
              )
            : route.request().url().includes('b'.repeat(64))
              ? svg.replace(
                  'width="1600" height="900"',
                  'width="3200" height="900"',
                )
              : svg,
        });
      });
      await page.addInitScript(() => {
        window.isTauri = true;
        window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
        window.showroomCommands = [];
        let callback = 0;
        const game = {
          id: 'showroom-native',
          title: '隔离测试作品',
          title_ja: '隔离测试作品',
          title_zh: null,
          title_en: null,
          developer: '测试制作组',
          publisher: null,
          release_date: '2024-01-01',
          source_rating: null,
          source_tags: [],
          tags: [],
          added_at: '2026-10-18T00:00:00Z',
          last_played_at: '2026-10-18T01:00:00Z',
          total_playtime_seconds: 3600,
          favorite: true,
          hidden: false,
          status: 'playing',
          cover_url: '/preview/shore.svg',
          user_rating: null,
          metadata_status: 'matched',
          install_count: 0,
          installations: [],
          launchable: false,
          has_save_backup: false,
        };
        const games = [
          game,
          {
            ...game,
            id: 'showroom-second',
            title: '第二部作品',
            title_ja: '第二部作品',
          },
        ];
        window.__TAURI_INTERNALS__ = {
          transformCallback: () => ++callback,
          unregisterCallback: () => {},
          convertFileSrc: (name) =>
            name.startsWith('/')
              ? location.origin + name
              : location.origin + '/__showroom_shot/' + name,
          invoke: async (command, args) => {
            if (command.startsWith('plugin:event|')) return 1;
            const payload = args?.request?.payload ?? {};
            window.showroomCommands.push({ command, payload });
            let data;
            if (command === 'backend_status')
              data = {
                data_directory: '/fixture',
                schema_version: 1,
                portable: true,
                last_scan_task_id: null,
              };
            else if (command === 'get_release_calendar') {
              const date = new Date();
              date.setDate(date.getDate() + 1);
              const localDate = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
              data = {
                items: [
                  {
                    remote_id: 'v17',
                    title: '日历隔离新作',
                    date: localDate,
                    cover_url: '/preview/forest.svg',
                    source_url: 'https://vndb.org/v17',
                  },
                ],
                fetched_at: new Date().toISOString(),
                stale: false,
              };
            } else if (command === 'get_app_settings')
              data = {
                theme: 'dark',
                palette: 'wisteria',
                startup_page:
                  localStorage.getItem('showroom-test-startup') ?? 'showroom',
                glass_enabled: true,
              };
            else if (command === 'list_games')
              data = {
                items: localStorage.getItem('showroom-test-empty') ? [] : games,
                total: localStorage.getItem('showroom-test-empty') ? 0 : 2,
                page: 1,
                page_size: 50,
              };
            else if (command === 'get_game') {
              await new Promise((resolve) => setTimeout(resolve, 250));
              if (
                window.showroomPassageDelay &&
                payload.game_id === 'showroom-native'
              )
                await new Promise((resolve) =>
                  setTimeout(resolve, window.showroomPassageDelay),
                );
              data = {
                ...(games.find((g) => g.id === payload.game_id) ?? game),
                description:
                  window.showroomRefreshedPassage ??
                  (payload.game_id === 'showroom-second'
                    ? '「这段话只来自第二部作品的本地介绍。」'
                    : '「这段话只来自第一部作品的本地介绍。」'),
                metadata: [],
                installations: [],
                external_sources: [],
                metadata_fields: [],
                screenshots: [],
                save_paths: [],
              };
            } else if (
              [
                'list_collections',
                'get_recommendations',
                'list_hikarifield_downloads',
                'list_fonts',
                'list_recommendation_preferences',
              ].includes(command)
            )
              data = [];
            else if (command === 'get_home_summary')
              data = {
                game_count: 1,
                playing_count: 1,
                completed_count: 0,
                week_playtime_seconds: 3600,
                pending_match_count: 0,
                save_issue_count: 0,
                continue_game_ids: [game.id],
                recent_game_ids: [game.id],
                dashboard: {
                  status_counts: {
                    total: 1,
                    playing: 1,
                    not_started: 0,
                    paused: 0,
                    completed: 0,
                    dropped: 0,
                    pending_confirmation: 0,
                  },
                  active_game_ids: [],
                  recently_played_game_ids: games.map((g) => g.id),
                  today_seconds: 0,
                  week_seconds: 3600,
                  week_daily: [],
                  week_games: [],
                  other_seconds: 0,
                  memory_games: [],
                  queried_at: new Date().toISOString(),
                  window: payload.dashboard_window,
                },
              };
            else if (command === 'list_screenshots')
              data = window.showroomNoArt
                ? []
                : [
                    {
                      id: '11111111-1111-4111-8111-111111111111',
                      game_id: game.id,
                      image_url:
                        'screenshot://localhost/11111111-1111-4111-8111-111111111111',
                      is_spoiler: false,
                    },
                    {
                      id: '22222222-2222-4222-8222-222222222222',
                      game_id: game.id,
                      image_url:
                        'screenshot://localhost/22222222-2222-4222-8222-222222222222',
                      is_spoiler: true,
                    },
                  ];
            else if (command === 'cache_remote_image') {
              if (window.showroomSlowPortrait) await new Promise(() => {});
              data = 'covers/portrait.svg';
            } else if (command === 'get_showroom_art') {
              if (window.showroomArtDelay && !payload.cache_only)
                await new Promise((resolve) =>
                  setTimeout(resolve, window.showroomArtDelay),
                );
              data = {
                image: (
                  payload.cache_only
                    ? window.showroomCachedArt
                    : window.showroomRemoteArt
                )
                  ? {
                      path:
                        'covers/' +
                        (window.showroomBrokenArt
                          ? 'missing'
                          : (payload.game_id === game.id
                              ? (window.showroomRefreshedArt ?? 'a')
                              : 'b'
                            ).repeat(64)) +
                        '.png',
                      provider: 'steam',
                      source_url:
                        'https://shared.akamai.steamstatic.com/steam/apps/1044620/library_hero.jpg',
                    }
                  : null,
              };
            } else if (command === 'get_metadata_sources')
              data = JSON.parse(
                localStorage.getItem('showroom-test-policy') || 'null',
              ) ?? {
                sources: ['kun', 'hikarinagi', 'ymgal', 'vndb', 'bangumi'].map(
                  (provider) => ({
                    provider,
                    enabled: provider === 'hikarinagi',
                  }),
                ),
                scraper: 'mixed',
                field_orders: {},
                source_timeouts: {},
                background_art: {
                  cache_on_scrape: true,
                  sources: ['steam', 'kun'],
                },
              };
            else if (command === 'save_metadata_sources') {
              localStorage.setItem(
                'showroom-test-policy',
                JSON.stringify(payload),
              );
              data = payload;
            } else if (command === 'get_vndb_settings')
              data = { has_api_token: false };
            else if (
              [
                'bangumi_account',
                'hikarinagi_account',
                'hikarifield_account',
              ].includes(command)
            )
              data = { status: 'signed_out', profile: null, message: '未登录' };
            else if (command === 'get_hikarifield_settings')
              data = { root: null, uuid: '' };
            else if (command === 'get_metadata_refresh')
              data = {
                status: 'idle',
                total: 0,
                processed: 0,
                succeeded: 0,
                skipped: 0,
                failed: 0,
                current: null,
                messages: [],
              };
            else if (command === 'get_application_backup_status')
              data = { running: false, phase: 'idle', cloud_status: 'idle' };
            else if (command === 'get_window_close_request') data = false;
            else if (
              ['get_app_update_status', 'check_app_update'].includes(command)
            )
              data = { phase: 'up_to_date', message: '', version: null };
            else if (command === 'save_app_settings') {
              localStorage.setItem(
                'showroom-test-startup',
                payload.startup_page,
              );
              data = payload;
            } else
              return {
                request_id: args?.request?.request_id,
                success: false,
                error_code: 'NOT_IMPLEMENTED',
                message: '隔离测试未实现：' + command,
                data: null,
              };
            return {
              request_id: args?.request?.request_id,
              success: true,
              error_code: null,
              message: 'fixture',
              data,
            };
          },
        };
      });
      if (process.env.SHOWROOM_RESPONSIVE) {
        await page.addInitScript(() => {
          window.showroomSlowPortrait = true;
          window.showroomRemoteArt = true;
          window.showroomArtDelay = 6000;
        });
      }
      if (process.env.SHOWROOM_CACHE_ONLY) {
        await page.addInitScript(() => {
          window.showroomCachedArt = true;
          window.showroomSlowPortrait = true;
          window.showroomArtDelay = 10000;
        });
      }
      if (process.env.SHOWROOM_METADATA_REFRESH) {
        await page.addInitScript(() => {
          window.showroomCachedArt = true;
        });
      }
      await page.addInitScript(() => {
        window.passageFlashes = [];
        new MutationObserver(() => {
          for (const el of document.querySelectorAll('.game-passage'))
            if (/作品简介待补充|未获取简介/.test(el.textContent))
              window.passageFlashes.push(el.textContent);
        }).observe(document, {
          childList: true,
          subtree: true,
          characterData: true,
        });
      });
      await page.goto(base);
      if (process.env.SHOWROOM_METADATA_REFRESH) {
        const image =
          '.showroom-art-layer:not(.showroom-art-leave-active) .landscape-sharp';
        await page.waitForFunction(
          (selector) =>
            document
              .querySelector(selector)
              ?.getAttribute('src')
              ?.includes('a'.repeat(64)),
          image,
        );
        await page.waitForFunction(() =>
          document.body.innerText.includes('这段话只来自第一部作品的本地介绍'),
        );
        await page.evaluate(async () => {
          window.showroomRefreshedArt = 'c';
          window.showroomRefreshedPassage =
            '「这是重新刮削后更新的作品简介内容。」';
          await (
            await import('/src/stores/library.ts')
          ).refreshLibrary({ reloadDetails: true });
        });
        await page.waitForFunction(
          (selector) =>
            document
              .querySelector(selector)
              ?.getAttribute('src')
              ?.includes('c'.repeat(64)),
          image,
        );
        await page.waitForFunction(() =>
          document.body.innerText.includes('这是重新刮削后更新的作品简介内容'),
        );
        assert.deepEqual(await page.evaluate(() => window.passageFlashes), []);
        console.log(
          '重新刮削后，保持竖封面不变也会立即更新横图与简介，无需重启或切换页面。',
        );
        return;
      }
      if (process.env.SHOWROOM_RESPONSIVE) {
        await page
          .locator('#startup-loading-host')
          .waitFor({ state: 'detached' });
        const currentSlide =
          '.showroom-slide:not(.showroom-slide-leave-active)';
        await page
          .locator(`${currentSlide}[data-presentation-game="showroom-native"]`)
          .waitFor({ timeout: 1200 });
        const began = Date.now();
        await page.locator('[data-showroom-game="showroom-second"]').click();
        await page
          .locator(`${currentSlide}[data-presentation-game="showroom-second"]`)
          .waitFor({ timeout: 650 });
        const elapsed = Date.now() - began;
        assert(elapsed < 650, `cold switch took ${elapsed} ms`);
        assert.equal(
          await page
            .locator(`${currentSlide} .showroom-actions`)
            .getAttribute('data-action-game'),
          'showroom-second',
        );
        assert.equal(await page.locator('.showroom-portrait').count(), 0);
        await page.locator('[data-showroom-game="showroom-native"]').click();
        await page
          .locator(`${currentSlide}[data-presentation-game="showroom-native"]`)
          .waitFor({ timeout: 650 });
        await page.waitForTimeout(6600);
        assert.equal(
          await page
            .locator(`${currentSlide}`)
            .getAttribute('data-presentation-game'),
          'showroom-native',
        );
        await page.locator('[data-showroom-game="showroom-second"]').click();
        await page
          .locator(`${currentSlide}[data-presentation-game="showroom-second"]`)
          .waitFor({ timeout: 650 });
        await page.waitForTimeout(650);
        await page.screenshot({
          path: `${evidence}/responsive-cold-switch.png`,
        });
        const sources = await page
          .locator(
            `${currentSlide} .showroom-art-layer:not(.showroom-art-leave-active)`,
          )
          .getAttribute('data-artwork-game');
        assert.equal(sources, 'showroom-second');
        assert.equal(await page.locator('.showroom-portrait').count(), 0);
        {
          console.log(
            `冷切换 ${elapsed} ms；竖图请求持续挂起、横图延迟 6 秒时标题和操作仍及时切换，旧请求未覆盖当前作品`,
          );
        }
        return;
      }
      if (process.env.SHOWROOM_CACHE_ONLY) {
        await page
          .locator('#startup-loading-host')
          .waitFor({ state: 'detached' });
        await page
          .locator('.showroom-scene.has-landscape')
          .waitFor({ timeout: 1200 });
        assert(
          (await page.evaluate(() => window.showroomCommands))
            .filter((c) => c.command === 'get_showroom_art')
            .every((c) => c.payload.cache_only),
        );
        assert.equal(
          await page.locator('.showroom-tile .preview-cover img').count(),
          0,
          'a portrait that never finishes must not block the cached background',
        );
        const openPolicy = async () => {
          await page.goto(`${base}/#/settings?panel=metadata`);
          await page.reload();
          const toggle = page.getByRole('button', { name: /刮削器与混合策略/ });
          if ((await toggle.getAttribute('aria-expanded')) !== 'true')
            await toggle.click();
          const section = page.locator('#metadata-settings');
          await section
            .getByRole('button', { name: '作品信息', exact: true })
            .click();
          assert.equal(
            await section
              .locator('[data-background-policy]')
              .evaluate(
                (el) =>
                  el.previousElementSibling?.querySelector('strong')
                    ?.textContent,
              ),
            '封面',
          );
          await section
            .locator('[data-background-policy] .background-field-heading')
            .click();
          await section
            .locator('.background-source-choice [data-order-provider]')
            .first()
            .waitFor();
          await page.waitForTimeout(350);
        };
        await openPolicy();
        const backgroundSources = () =>
          page
            .locator('.background-source-choice [data-order-provider]')
            .evaluateAll((rows) =>
              rows.map((row) => row.dataset.orderProvider),
            );
        assert.deepEqual(await backgroundSources(), [
          'potatovn',
          'steam',
          'kun',
        ]);
        await page
          .getByRole('button', { name: '横版封面：移除 Steam' })
          .click();
        await page
          .getByRole('button', { name: '横版封面：移除 鲲 Galgame' })
          .click();
        await page.waitForFunction(
          () =>
            JSON.parse(
              localStorage.getItem('showroom-test-policy') || 'null',
            )?.background_art.sources.join(',') === 'potatovn',
        );
        await openPolicy();
        assert.deepEqual(await backgroundSources(), ['potatovn']);
        await page.locator('[data-background-policy]').scrollIntoViewIfNeeded();
        await page.screenshot({
          path: `${evidence}/potatovn-background-policy.png`,
        });
        await page.getByRole('button', { name: '添加备选 ＋ Steam' }).click();
        await page
          .getByRole('button', { name: '添加备选 ＋ 鲲 Galgame' })
          .click();
        await page.waitForFunction(
          () =>
            JSON.parse(
              localStorage.getItem('showroom-test-policy') || 'null',
            )?.background_art.sources.join(',') === 'kun,steam',
        );
        await page.getByLabel('刮削时缓存横版封面', { exact: true }).uncheck();
        await page.waitForFunction(
          () =>
            JSON.parse(localStorage.getItem('showroom-test-policy') || 'null')
              ?.background_art.cache_on_scrape === false,
        );
        const saved = await page.evaluate(() =>
          JSON.parse(localStorage.getItem('showroom-test-policy')),
        );
        assert.deepEqual(saved.field_orders, {});
        assert.deepEqual(
          saved.sources.filter((s) => s.enabled).map((s) => s.provider),
          ['hikarinagi'],
        );
        await openPolicy();
        assert.deepEqual(await backgroundSources(), ['kun', 'steam']);
        assert.equal(
          await page
            .getByLabel('刮削时缓存横版封面', { exact: true })
            .isChecked(),
          false,
        );
        await page.locator('[data-background-policy]').scrollIntoViewIfNeeded();
        await page.waitForTimeout(500);
        await page.screenshot({ path: `${evidence}/background-policy.png` });
        await page
          .getByRole('button', { name: '横版封面：移除 鲲 Galgame' })
          .click();
        await page
          .getByRole('button', { name: '横版封面：移除 Steam' })
          .click();
        await page.waitForFunction(
          () =>
            JSON.parse(localStorage.getItem('showroom-test-policy') || 'null')
              ?.background_art.sources.length === 0,
        );
        await page.goto(base);
        await page
          .locator('.showroom-scene.has-landscape')
          .waitFor({ timeout: 1200 });
        assert(
          (await page.evaluate(() => window.showroomCommands))
            .filter((c) => c.command === 'get_showroom_art')
            .every((c) => c.payload.cache_only),
        );
        return;
      }
      if (process.env.SHOWROOM_STARTUP_ONLY) {
        await page
          .locator('#startup-loading-host')
          .waitFor({ state: 'detached' });
        await page.locator('.showroom-copy h2').waitFor();
        assert.equal(
          await page.locator('.showroom-page.is-immersive').count(),
          0,
        );
        const settingsUrl = `${base}/#/settings?panel=appearance`;
        const openStartupSettings = async () => {
          await page.goto(settingsUrl);
          await page.getByRole('button', { name: /打开时的风景/ }).click();
        };
        await openStartupSettings();
        await page
          .getByRole('radio', { name: '启动页：沉浸模式', exact: true })
          .check();
        await page
          .getByRole('button', { name: '保存启动页', exact: true })
          .click();
        await page.waitForFunction(
          () => localStorage.getItem('showroom-test-startup') === 'immersive',
        );
        assert.equal(
          await page.locator('.showroom-page.is-immersive').count(),
          0,
        );
        await page.goto(base);
        await page
          .locator('#startup-loading-host')
          .waitFor({ state: 'detached' });
        const immersive = page.locator(
          '.showroom-page.is-immersive.is-overlay',
        );
        await immersive.waitFor();
        const bounds = await immersive.boundingBox();
        assert(
          Math.abs(bounds.width - 1440) < 1 &&
            Math.abs(bounds.height - 900) < 1,
          'the startup cover should reveal the fully expanded immersive scene',
        );
        assert(
          await page.locator('#navigation-rail').evaluate((el) => el.inert),
        );
        await page.screenshot({ path: `${evidence}/startup-immersive.png` });
        await page.keyboard.press('Escape');
        await page
          .locator('.showroom-page.is-overlay')
          .waitFor({ state: 'detached' });
        assert.equal(
          await page.evaluate(() => document.body.style.overflow),
          '',
        );
        await page
          .getByRole('link', { name: '游戏', exact: true })
          .first()
          .click();
        await page.locator('.showroom-page').waitFor({ state: 'detached' });
        await page
          .getByRole('link', { name: '首页', exact: true })
          .first()
          .click();
        await page.locator('.showroom-page').waitFor();
        assert.equal(
          await page.locator('.showroom-page.is-immersive').count(),
          0,
          'startup preferences must not re-enter immersion on ordinary home visits',
        );
        assert.deepEqual(
          await page
            .locator('.home-welcome-actions button')
            .allTextContents()
            .then((labels) => labels.map((label) => label.trim())),
          ['搜索游戏', '沉浸模式', '添加游戏'],
        );
        await openStartupSettings();
        assert(
          await page
            .getByRole('radio', { name: '启动页：沉浸模式', exact: true })
            .isChecked(),
        );
        assert.equal(
          await page.locator('.showroom-page.is-immersive').count(),
          0,
          'an explicit settings route must take priority over the startup preference',
        );
        await page.evaluate(() =>
          localStorage.setItem('showroom-test-empty', 'true'),
        );
        await page.goto(base);
        await page
          .locator('#startup-loading-host')
          .waitFor({ state: 'detached' });
        await page
          .locator('.showroom-page.is-immersive .showroom-empty')
          .waitFor();
        await page.keyboard.press('Escape');
        await page
          .locator('.showroom-page.is-overlay')
          .waitFor({ state: 'detached' });
        await openStartupSettings();
        await page
          .getByRole('radio', { name: '启动页：首页', exact: true })
          .check();
        await page
          .getByRole('button', { name: '保存启动页', exact: true })
          .click();
        await page.waitForFunction(
          () => localStorage.getItem('showroom-test-startup') === 'home',
        );
        await page.evaluate(() =>
          localStorage.removeItem('showroom-test-empty'),
        );
        await page.goto(base);
        await page
          .locator('#startup-loading-host')
          .waitFor({ state: 'detached' });
        await page.locator('.showroom-page').waitFor();
        assert.equal(
          await page.locator('.showroom-page.is-immersive').count(),
          0,
        );
        return;
      }
      await page
        .locator('#startup-loading-host')
        .waitFor({ state: 'detached' });
      await page.locator('.showroom-copy h2').waitFor();
      const upcoming = page
        .locator('.home-calendar-row')
        .filter({ hasText: '日历隔离新作' });
      await upcoming.scrollIntoViewIfNeeded();
      await upcoming.locator('.preview-cover img').waitFor();
      assert.match(await upcoming.innerText(), /预计发售/);
      assert.match(await upcoming.innerText(), /VNDB · v17/);
      assert(await upcoming.locator('time').getAttribute('datetime'));
      await page.screenshot({ path: `${evidence}/calendar-covers.png` });
      await page.evaluate(() => scrollTo(0, 0));
      assert.match(page.url(), /#\/$/);
      await page.locator('.showroom-scene.has-landscape').waitFor();
      assert.equal(await page.locator('.showroom-portrait').count(), 0);
      const shot = await page
        .locator('.showroom-art-layer.is-landscape .landscape-sharp')
        .getAttribute('src');
      assert.match(shot, /11111111-1111-4111-8111-111111111111/);
      const commands = await page.evaluate(() => window.showroomCommands);
      assert(
        commands
          .filter((c) => c.command === 'list_screenshots')
          .every((c) => c.payload.include_spoilers === false),
      );
      assert(!commands.some((c) => c.command === 'launch_game'));
      assert.equal(await page.locator('.showroom-bottom-blur').count(), 0);
      assert.equal(await page.locator('.showroom-bottom-fade').count(), 1);
      await page.waitForTimeout(1000);
      await page.screenshot({
        path: `${evidence}/native-fixture-landscape.png`,
      });
      await page.getByRole('button', { name: '继续游玩', exact: true }).click();
      await page.waitForTimeout(200);
      assert(
        !(await page.evaluate(() => window.showroomCommands)).some(
          (c) => c.command === 'launch_game',
        ),
      );
      await page.evaluate(() => {
        window.showroomRemoteArt = true;
      });
      await page
        .getByRole('link', { name: '游戏', exact: true })
        .first()
        .click();
      await page.locator('.showroom-page').waitFor({ state: 'detached' });
      await page
        .getByRole('link', { name: '首页', exact: true })
        .first()
        .click();
      await page.waitForFunction(() =>
        document
          .querySelector('.showroom-art-layer.is-landscape .landscape-sharp')
          ?.getAttribute('src')
          ?.includes('a'.repeat(64)),
      );
      assert.equal(
        (await page.evaluate(() => window.showroomCommands)).filter(
          (c) => c.command === 'list_screenshots',
        ).length,
        1,
        'official art must take priority over screenshots',
      );
      await page.waitForTimeout(1000);
      await page.evaluate(() => {
        window.showroomArtDelay = 900;
        window.showroomPortraitFlashes = 0;
        window.showroomPairingErrors = [];
        window.showroomPairingFrames = 0;
        const sample = () => {
          const slides = document.querySelectorAll('.showroom-slide');
          for (const slide of slides) {
            const id = slide.dataset.presentationGame;
            const copy = slide.querySelector('.showroom-copy');
            const actions = slide.querySelector('.showroom-actions');
            const art = slide.querySelector('.showroom-art-layer');
            const title = copy.querySelector('h2').textContent;
            if (
              copy.dataset.copyGame !== id ||
              actions.dataset.actionGame !== id ||
              (art && art.dataset.artworkGame !== id) ||
              title !==
                (id === 'showroom-native' ? '隔离测试作品' : '第二部作品') ||
              (slide.classList.contains('showroom-slide-leave-active') &&
                !slide.inert)
            )
              window.showroomPairingErrors.push({
                id,
                title,
                copy: copy.dataset.copyGame,
                art: art?.dataset.artworkGame,
              });
          }
          window.showroomPairingFrames++;
          window.showroomPairingFrame = requestAnimationFrame(sample);
        };
        sample();
        window.showroomObserver = new MutationObserver((records) => {
          for (const record of records)
            for (const node of record.addedNodes)
              if (
                node instanceof Element &&
                (node.matches('.showroom-portrait') ||
                  node.querySelector('.showroom-portrait'))
              )
                window.showroomPortraitFlashes++;
        });
        window.showroomObserver.observe(
          document.querySelector('.showroom-scene'),
          {
            childList: true,
            subtree: true,
          },
        );
      });
      const currentLayer =
        '.showroom-slide:not(.showroom-slide-leave-active) .showroom-art-layer:not(.showroom-art-leave-active)';
      const currentCopy =
        '.showroom-slide:not(.showroom-slide-leave-active) .showroom-copy';
      const first = page.locator('[data-showroom-game="showroom-native"]');
      const second = page.locator('[data-showroom-game="showroom-second"]');
      // Reverse an in-flight lookup. Its eventual response must not replace A.
      await second.click();
      await page.waitForTimeout(450);
      assert.equal(
        await page.locator('.showroom-scene').getAttribute('aria-busy'),
        'true',
      );
      assert.equal(
        await page.locator(currentLayer).getAttribute('data-artwork-game'),
        'showroom-second',
      );
      assert.equal(await page.locator('.showroom-portrait').count(), 0);
      assert.equal(
        await page.locator(`${currentCopy} h2`).innerText(),
        '第二部作品',
      );
      assert.equal(
        await page
          .locator(`${currentCopy} .showroom-actions`)
          .getAttribute('data-action-game'),
        'showroom-second',
      );
      await first.click();
      await page.waitForTimeout(1100);
      assert.equal(
        await page.locator(currentLayer).getAttribute('data-artwork-game'),
        'showroom-native',
      );
      // Complete a cold switch, then repeatedly use the decoded cache.
      await second.click();
      await page.waitForTimeout(1150);
      assert(
        delayedDecode,
        'exercise a slow image load after the provider response',
      );
      assert.equal(
        await page.locator(`${currentCopy} h2`).innerText(),
        '第二部作品',
      );
      assert.equal(
        await page.locator(currentLayer).getAttribute('data-artwork-game'),
        'showroom-second',
      );
      await page.waitForFunction(
        () =>
          document.querySelector(
            '.showroom-slide:not(.showroom-slide-leave-active) .showroom-art-layer',
          )?.dataset.artworkGame === 'showroom-second',
      );
      await page.waitForTimeout(1000);
      const requests = (
        await page.evaluate(() => window.showroomCommands)
      ).filter((c) => c.command === 'get_showroom_art').length;
      for (let i = 0; i < 12; i++) {
        await first.click();
        await page.waitForTimeout(40);
        await second.click();
        await page.waitForTimeout(40);
      }
      await page.waitForTimeout(1000);
      assert.equal(
        (await page.evaluate(() => window.showroomCommands)).filter(
          (c) => c.command === 'get_showroom_art',
        ).length,
        requests,
      );
      assert.equal(
        await page.evaluate(() => window.showroomPortraitFlashes),
        0,
      );
      assert.deepEqual(
        await page.evaluate(() => window.showroomPairingErrors),
        [],
      );
      assert((await page.evaluate(() => window.showroomPairingFrames)) > 50);
      // An old local database response must not replace the new game's passage.
      await page.evaluate(() => {
        window.showroomPassageDelay = 650;
      });
      await first.click();
      await page.waitForTimeout(240);
      await second.click();
      await page.waitForTimeout(1000);
      const currentPassage = page.locator(
        '.home-welcome figure:not(.game-passage-leave-active)',
      );
      assert.equal(
        await currentPassage.getAttribute('data-passage-game'),
        'showroom-second',
      );
      assert.match(await currentPassage.textContent(), /只来自第二部作品/);
      await page.evaluate(() => {
        window.showroomPassageDelay = 0;
      });
      assert.equal(
        await page.locator(`${currentCopy} h2`).innerText(),
        '第二部作品',
      );
      const fit = async () => {
        const image = await page
          .locator(`${currentLayer} .landscape-sharp`)
          .evaluate((el) => {
            const css = getComputedStyle(el);
            const rect = el.getBoundingClientRect();
            const frame = el.parentElement.getBoundingClientRect();
            return {
              fit: css.objectFit,
              position: css.objectPosition,
              transform: css.transform,
              width: el.naturalWidth,
              height: el.naturalHeight,
              renderedWidth: rect.width,
              renderedHeight: rect.height,
              frameWidth: frame.width,
              frameHeight: frame.height,
              contained:
                rect.top >= frame.top - 1 && rect.bottom <= frame.bottom + 1,
            };
          });
        assert.equal(image.fit, 'contain');
        assert.equal(image.position, '100% 50%');
        assert.equal(image.transform, 'none');
        assert(image.contained);
        assert(
          Math.abs(
            image.renderedWidth / image.renderedHeight -
              image.width / image.height,
          ) < 0.01 &&
            (Math.abs(image.renderedWidth - image.frameWidth) < 1 ||
              Math.abs(image.renderedHeight - image.frameHeight) < 1),
          'sharp art preserves its ratio and fills the display height; horizontal cropping is allowed',
        );
        assert.equal(
          await page.locator(`${currentLayer} .landscape-ambient`).count(),
          1,
        );
        return image;
      };
      assert((await fit()).width / (await fit()).height > 3);
      await page.screenshot({ path: `${evidence}/wide-art-fit.png` });
      await first.click();
      await page.waitForTimeout(1000);
      await fit();
      await page.screenshot({ path: `${evidence}/standard-art-fit.png` });
      await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
      await page.waitForTimeout(1000);
      await fit();
      await page.screenshot({ path: `${evidence}/immersive-art-fit.png` });
      await page.keyboard.press('Escape');
      await page.waitForTimeout(900);
      await page.evaluate(() => {
        cancelAnimationFrame(window.showroomPairingFrame);
        window.showroomObserver.disconnect();
        window.showroomRemoteArt = true;
        window.showroomBrokenArt = true;
        window.showroomNoArt = true;
        window.showroomArtDelay = 600;
      });
      await page
        .getByRole('link', { name: '游戏', exact: true })
        .first()
        .click();
      await page.locator('.showroom-page').waitFor({ state: 'detached' });
      await page
        .getByRole('link', { name: '首页', exact: true })
        .first()
        .click();
      await page.locator('.showroom-scene').waitFor();
      assert.equal(await page.locator('.showroom-portrait').count(), 0);
      await page.waitForFunction(
        () =>
          document
            .querySelector('.showroom-scene')
            ?.getAttribute('aria-busy') === 'false',
      );
      await page.locator('.showroom-portrait').waitFor();
      await page.waitForTimeout(700);
      assert.equal(await page.locator('.showroom-portrait').count(), 1);
      assert(
        await page
          .locator('.showroom-portrait img')
          .evaluate((img) => img.complete && img.naturalWidth > 0),
      );
      await page.screenshot({
        path: `${evidence}/native-no-landscape-frame.png`,
      });
      assert.equal(
        await page.locator('.showroom-scene').getAttribute('aria-busy'),
        'false',
      );
      assert.equal(
        await page.locator('.showroom-scene.has-landscape').count(),
        1,
      );
      assert.deepEqual(await page.evaluate(() => window.passageFlashes), []);
      // Actions must refer to the visible game even while the next one loads.
      await second.click();
      await page.waitForTimeout(250);
      await page.locator(`${currentCopy} .showroom-detail`).click();
      await page.waitForURL(/showroom-second/);
    },
  );
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({ passed, evidence, errors }, null, 2));
} finally {
  await browser.close();
}
