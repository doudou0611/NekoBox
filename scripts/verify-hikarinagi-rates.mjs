// Isolated desktop IPC fixture. Never accesses the user's database or account.
import assert from 'node:assert/strict';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const evidence = resolve('.tools/hikarinagi-rates-evidence');
mkdirSync(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  const page = await browser.newPage({
    viewport: { width: 1440, height: 1000 },
  });
  page.setDefaultTimeout(12000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const source = await (
    await page.request.get(`${base}/src/views/PreviewDetail.vue`)
  ).text();
  const modulePath = (name) =>
    source.match(
      new RegExp(`from "(${name.replaceAll('.', '\\.')}[^" ]*)"`),
    )?.[1];
  const vue = modulePath('/node_modules/.vite/deps/vue.js');
  const router = modulePath('/node_modules/.vite/deps/vue-router.js');
  const library = modulePath('/src/stores/library.ts');
  assert(vue && router && library);
  await page.addInitScript(() => {
    window.isTauri = true;
    window.ratesMode = 'normal';
    window.ratesRequests = [];
    window.reviewAccount = {
      status: 'signed_out',
      profile: null,
      message: '尚未登录',
    };
    window.myReview = null;
    window.submitMode = 'normal';
    window.ratesFixture = {
      remote_id: '897',
      source_url: 'https://www.hikarinagi.org/galgames/897/rates',
      average: 8.2,
      rated_count: 9,
      distribution: [
        { score: 6, count: 2 },
        { score: 7, count: 0 },
        { score: 8, count: 3 },
        { score: 9, count: 2 },
        { score: 10, count: 2 },
      ],
      status_counts: { completed: 18, going: 1, on_hold: 1, dropped: 2 },
      keywords: [
        { word: 'CG', count: 4 },
        { word: '妹妹', count: 3 },
        { word: '体力', count: 2 },
        { word: '剧情', count: 2 },
        { word: '玩法', count: 2 },
        { word: '画风', count: 2 },
      ],
      fetched_at: '2026-10-03T01:00:00Z',
      cached: false,
      stale: false,
      message: null,
    };
    window.ratesGame = {
      id: 'rates-test',
      title: '安利墙隔离测试',
      title_ja: null,
      developer: null,
      publisher: null,
      release_date: null,
      source_rating: null,
      source_tags: [],
      tags: [],
      added_at: '2026-10-03T00:00:00Z',
      last_played_at: null,
      total_playtime_seconds: 0,
      favorite: false,
      hidden: false,
      status: 'not_started',
      cover_url: null,
      user_rating: null,
      metadata_status: 'matched',
      description: '作品简介。\n社区评分显示在右侧，数据与本地用户评分分开。',
      metadata: [
        {
          field: 'title',
          value: '作品',
          provider: 'hikarinagi',
          remote_id: '897',
          fetched_at: '2026-10-03T01:00:00Z',
          cached: false,
          manually_edited: false,
        },
      ],
      installations: [],
    };
    window.ratesGame.metadata.push({
      provider: 'kun',
      remote_id: '517',
      field: 'title',
      value: '"アマカノ２＋"',
      fetched_at: '2026-10-03T01:00:00Z',
      manually_edited: false,
      cached: true,
    });
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, { request }) => {
        window.ratesRequests.push({ command, payload: request.payload });
        let data;
        if (command === 'get_game') data = window.ratesGame;
        else if (command === 'get_catalog_reviews') data = { snapshot: null };
        else if (command === 'get_catalog_story') data = { snapshot: null };
        else if (command === 'get_kun_ratings') {
          if (window.kunMode === 'pending')
            await new Promise((resolve) => (window.finishKunRead = resolve));
          if (window.kunMode === 'error')
            return {
              success: false,
              error_code: 'NETWORK_UNAVAILABLE',
              message: '鲲 Galgame 暂时不可用',
              request_id: request.request_id,
              data: null,
            };
          data = {
            snapshot: window.kunMode === 'unbound' ? null : window.kunFixture,
          };
        } else if (command === 'get_hikarinagi_rates') {
          if (window.ratesMode === 'pending')
            await new Promise((resolve) => (window.finishRatesRead = resolve));
          if (window.ratesMode === 'error')
            return {
              success: false,
              error_code: 'NETWORK_UNAVAILABLE',
              message: 'Hikarinagi 安利墙暂时无法获取，请稍后重试。',
              request_id: request.request_id,
              data: null,
            };
          data = {
            wall: window.ratesMode === 'unbound' ? null : window.ratesFixture,
          };
        } else if (command === 'hikarinagi_account')
          data = window.reviewAccount;
        else if (command === 'get_hikarinagi_review') {
          if (window.deferNextReview) {
            window.deferNextReview = false;
            await new Promise((resolve) => (window.finishReviewRead = resolve));
            data = {
              remote_id: '897',
              review: {
                score: 1,
                comment: '过期的加载结果',
                updated_at: '2020-01-01T00:00:00Z',
              },
            };
          } else data = { remote_id: '897', review: window.myReview };
        } else if (command === 'submit_hikarinagi_review') {
          if (window.submitMode === 'failure')
            return {
              success: false,
              error_code: 'NETWORK_UNAVAILABLE',
              message: '未能确认评论是否提交，输入已保留。',
              request_id: request.request_id,
              data: null,
            };
          if (window.submitMode === 'pending')
            await new Promise(
              (resolve) => (window.finishReviewSubmit = resolve),
            );
          window.myReview = {
            score: request.payload.score,
            comment: request.payload.comment.trim(),
            updated_at: '2026-10-03T02:00:00Z',
          };
          data = { review: window.myReview, cache_warning: null };
        } else throw Error(`Unexpected fixture command: ${command}`);
        return {
          success: true,
          error_code: null,
          request_id: request.request_id,
          message: 'isolated fixture',
          data,
        };
      },
    };
  });
  await page.route('**/__rates_detail_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<html><head><meta charset="utf-8"></head><body><div id="test-root"></div><script type="module">
  import {createApp} from '${vue}'; import {createRouter,createMemoryHistory,RouterView} from '${router}';
  import Detail from '/src/views/PreviewDetail.vue'; import {local,preview,displayGame} from '${library}';
  import '/src/style.css'; import '/src/appearance.css';
  import {usePreviewAppearance} from '/src/composables/usePreviewAppearance.ts'; usePreviewAppearance();
  local.records['rates-test']=window.ratesGame; preview.games=[displayGame(window.ratesGame,window.ratesGame)];
  window.setRatesTheme=theme=>{preview.theme=theme;document.documentElement.dataset.theme=theme;}; window.setRatesTheme('dark');
  window.setRatesPalette=palette=>{preview.palette=palette;};
  window.rebindRates=()=>{local.records['rates-test']={...local.records['rates-test'],metadata:[]};};
  window.saveLocalRates=()=>{local.records['rates-test']={...local.records['rates-test'],favorite:true,status:'completed'};};
  window.stripRatesMetadata=()=>{const {metadata,...summary}=local.records['rates-test']; local.records['rates-test']=summary;};
  window.setRatesMetadata=metadata=>{local.records['rates-test']={...local.records['rates-test'],metadata};};
  window.setLocalScore=source_rating=>{local.records['rates-test']={...local.records['rates-test'],source_rating,user_rating:9.9};};
  const router=createRouter({history:createMemoryHistory(),routes:[{path:'/games/:game_id',component:Detail}]}); await router.push('/games/rates-test'); await router.isReady();
  createApp(RouterView).use(router).mount('#test-root');
  </script></body></html>`,
    }),
  );

  const live = JSON.parse(
    readFileSync(
      resolve('src-tauri/src/backend/fixtures/kun-517-ratings.json'),
      'utf8',
    ),
  );
  await page.addInitScript((work) => {
    window.kunMode = 'normal';
    window.kunFixture = {
      remote_id: work.id,
      ratings: work.ratings,
      refs: work.refs,
      fetched_at: '2026-10-18T00:00:00Z',
      cached: true,
      stale: false,
      message: null,
    };
  }, live);
  await page.goto(`${base}/__rates_detail_test`);
  await page.getByRole('tab', { name: '评分', exact: true }).click();
  const wall = page.locator('.hikarinagi-wall');
  const card = (source) =>
    wall.locator(`.wall-score-card[data-source="${source}"]`);
  await card('nextmoe').waitFor();
  assert.equal(await wall.locator('.wall-score-card').count(), 5);
  assert.equal(
    await wall.locator('.score-summary-number strong').innerText(),
    '8.18',
  );
  await wall.locator('.score-summary-method summary').click();
  assert.equal(await wall.locator('.score-method-weights > div').count(), 5);
  await wall.locator('.score-summary-method summary').click();
  assert.equal(await card('nextmoe').locator('strong').innerText(), '8.1');
  assert.equal(await card('vndb').locator('strong').innerText(), '8.68');
  assert.equal(await card('erogamescape').locator('strong').innerText(), '87');
  assert.match(await card('erogamescape').innerText(), /314 人评分/);
  assert.equal(await wall.locator('.wall-details').count(), 1);
  assert.equal(await wall.locator('.overview-score-row').count(), 5);
  assert.equal(await wall.locator('.overview-sample-row').count(), 5);
  await card('hikarinagi').click();
  await wall.locator('.wall-details').waitFor();
  assert.equal(await wall.locator('.wall-bar-column').count(), 10);
  assert.equal(await wall.locator('.wall-keywords li').count(), 6);
  const readCount = () =>
    page.evaluate(
      () =>
        window.ratesRequests.filter((r) => r.command === 'get_hikarinagi_rates')
          .length,
    );
  const counts = () =>
    page.evaluate(
      () =>
        window.ratesRequests.filter((r) =>
          ['get_hikarinagi_rates', 'get_kun_ratings'].includes(r.command),
        ).length,
    );
  const beforeSave = await readCount();
  const beforeAll = await counts();
  await page.evaluate(() => {
    window.saveLocalRates();
    window.stripRatesMetadata();
  });
  await page.waitForTimeout(100);
  assert.equal(await counts(), beforeAll);
  await wall
    .getByRole('button', { name: '在 Hikarinagi 评分', exact: true })
    .click();
  const dialog = page.getByRole('dialog', { name: '为这部作品评分' });
  await dialog.getByText(/尚未登录 Hikarinagi/).waitFor();
  await dialog.evaluate(async (element) => {
    await Promise.all(
      element.getAnimations().map((animation) => animation.finished),
    );
  });
  const center = await dialog.boundingBox();
  assert(Math.abs(center.x + center.width / 2 - 720) < 2);
  assert(Math.abs(center.y + center.height / 2 - 500) < 2);
  assert.equal(
    await dialog
      .getByRole('button', { name: '评论', exact: true })
      .isDisabled(),
    true,
  );
  assert.equal(await dialog.getByRole('radio').count(), 10);
  assert.equal(
    await dialog.getByLabel('评论', { exact: true }).isDisabled(),
    true,
  );
  await dialog.getByRole('button', { name: '关闭评分窗口' }).click();
  await page.evaluate(() => {
    window.reviewAccount = {
      status: 'authenticated',
      profile: {
        id: 7,
        username: 'fixture',
        nickname: '测试用户',
        avatar_url: null,
      },
      message: '已登录',
    };
  });
  await wall
    .getByRole('button', { name: '在 Hikarinagi 评分', exact: true })
    .click();
  await dialog.getByText('评论账号：测试用户').waitFor();
  await dialog.getByRole('radio', { name: '8 颗星', exact: true }).click();
  await page.mouse.move(0, 0);
  assert.equal(await dialog.locator('.review-stars .filled').count(), 8);
  await dialog
    .getByRole('radio', { name: '8 颗星', exact: true })
    .press('ArrowRight');
  assert.equal(
    await dialog
      .getByRole('radio', { name: '9 颗星', exact: true })
      .getAttribute('aria-checked'),
    'true',
  );
  await dialog.getByRole('radio', { name: '9 颗星', exact: true }).press('End');
  assert.equal(await dialog.locator('.review-stars .filled').count(), 10);
  await dialog
    .getByRole('radio', { name: '10 颗星', exact: true })
    .press('Home');
  assert.equal(await dialog.locator('.review-stars .filled').count(), 1);
  await dialog.getByRole('radio', { name: '8 颗星', exact: true }).click();
  await dialog
    .getByLabel('评论', { exact: true })
    .fill('这是隔离测试评论，不会发布到网站。');
  for (const theme of ['dark', 'light']) {
    await page.evaluate((theme) => window.setRatesTheme(theme), theme);
    assert.equal(
      await dialog
        .getByRole('button', { name: '评论', exact: true })
        .isDisabled(),
      false,
    );
    await page.waitForTimeout(350);
    await dialog.screenshot({
      path: resolve(evidence, `${theme}-review-dialog.png`),
    });
  }
  await page.evaluate(() => (window.submitMode = 'failure'));
  await dialog.getByRole('button', { name: '评论', exact: true }).click();
  await dialog
    .getByRole('alert')
    .getByText(/输入已保留/)
    .waitFor();
  assert.equal(
    await dialog.getByLabel('评论', { exact: true }).inputValue(),
    '这是隔离测试评论，不会发布到网站。',
  );
  assert.equal(
    await dialog
      .getByRole('radio', { name: '8 颗星', exact: true })
      .getAttribute('aria-checked'),
    'true',
  );
  await page.evaluate(() => (window.submitMode = 'pending'));
  await dialog.getByRole('button', { name: '评论', exact: true }).click();
  const close = dialog.getByRole('button', { name: '关闭评分窗口' });
  assert.equal(await close.isDisabled(), true);
  await page.keyboard.press('Escape');
  assert.equal(await dialog.isVisible(), true);
  assert.equal(
    await page.evaluate(
      () =>
        window.ratesRequests.filter(
          (r) => r.command === 'submit_hikarinagi_review',
        ).length,
    ),
    2,
  );
  await page.waitForFunction(
    () => typeof window.finishReviewSubmit === 'function',
  );
  await page.evaluate(() => window.finishReviewSubmit());
  await dialog.waitFor({ state: 'hidden' });
  assert.equal(await readCount(), beforeSave);
  await card('hikarinagi').getByText('9 人评分', { exact: true }).waitFor();
  assert.deepEqual(
    await page.evaluate(
      () =>
        window.ratesRequests.filter(
          (r) => r.command === 'submit_hikarinagi_review',
        )[0].payload,
    ),
    {
      game_id: 'rates-test',
      remote_id: '897',
      account_id: 7,
      score: 8,
      comment: '这是隔离测试评论，不会发布到网站。',
      expected_updated_at: null,
    },
  );
  await wall
    .getByRole('button', { name: '在 Hikarinagi 评分', exact: true })
    .click();
  await dialog.getByText(/已载入你在该作品下的评分/).waitFor();
  assert.equal(
    await dialog.getByLabel('评论', { exact: true }).inputValue(),
    '这是隔离测试评论，不会发布到网站。',
  );
  assert.equal(
    await dialog
      .getByRole('radio', { name: '8 颗星', exact: true })
      .getAttribute('aria-checked'),
    'true',
  );
  await dialog.getByRole('button', { name: '关闭评分窗口' }).click();
  // Changing the selected palette updates the histogram immediately.
  await page.evaluate(() => (window.deferNextReview = true));
  await wall
    .getByRole('button', { name: '在 Hikarinagi 评分', exact: true })
    .click();
  await page.waitForFunction(
    () => typeof window.finishReviewRead === 'function',
  );
  await page.evaluate(() => {
    document.querySelector('[aria-label="关闭评分窗口"]').click();
    document.querySelector('.wall-rating-action').click();
  });
  await dialog.getByText(/已载入你在该作品下的评分/).waitFor();
  await page.evaluate(() => window.finishReviewRead());
  await page.waitForTimeout(100);
  assert.equal(
    await dialog.getByLabel('评论', { exact: true }).inputValue(),
    '这是隔离测试评论，不会发布到网站。',
  );
  assert.equal(
    await dialog
      .getByRole('button', { name: '评论', exact: true })
      .isDisabled(),
    false,
  );
  await dialog.getByRole('button', { name: '关闭评分窗口' }).click();

  const colors = [];
  for (const palette of ['wisteria', 'forest', 'black', 'white']) {
    await page.evaluate((palette) => window.setRatesPalette(palette), palette);
    await page.waitForTimeout(80);
    const color = await wall
      .locator('.wall-bar-column.peak .wall-bar')
      .evaluate((el) => ({
        actual: getComputedStyle(el).backgroundColor,
        expected: getComputedStyle(document.documentElement)
          .getPropertyValue('--accent-ink')
          .trim(),
      }));
    const expected = await page.evaluate((hex) => {
      const el = document.createElement('span');
      el.style.color = hex;
      document.body.append(el);
      const c = getComputedStyle(el).color;
      el.remove();
      return c;
    }, color.expected);
    assert.equal(color.actual, expected);
    colors.push(color.actual);
  }
  assert.notEqual(colors[0], colors[1]);
  await page.evaluate(() => window.setRatesPalette('wisteria'));
  await card('erogamescape').click();
  await wall.getByRole('heading', { name: /批评空间.*评分分布/ }).waitFor();
  assert.equal(await wall.locator('.wall-bar-column').count(), 11);
  await wall.getByText('321 票样本', { exact: true }).waitFor();
  await wall
    .getByText('分布来自评论样本，与总评分人数可能不同。', { exact: true })
    .waitFor();
  assert.equal(await wall.locator('.wall-rating-action').count(), 0);
  await card('vndb').focus();
  await page.keyboard.press('Enter');
  await wall
    .getByText('分布仅包含公开投票，可能少于总评分人数。', { exact: true })
    .waitFor();
  assert.equal(await card('vndb').getAttribute('aria-expanded'), 'true');
  await card('hikarinagi').click();
  await wall.locator('.wall-rating-action').waitFor();
  await wall.getByRole('button', { name: '收起来源详情' }).click();
  await wall.locator('.wall-details').waitFor({ state: 'hidden' });
  const layouts = [];
  for (const theme of ['dark', 'light']) {
    await page.evaluate((theme) => window.setRatesTheme(theme), theme);
    for (const width of [1440, 1100, 900, 720, 480]) {
      await page.setViewportSize({ width, height: 1100 });
      await page.waitForTimeout(100);
      const layout = await page.evaluate(() => {
        const box = document
          .querySelector('.hikarinagi-wall')
          .getBoundingClientRect();
        const intro = document
          .querySelector('.detail-tabs-row')
          .getBoundingClientRect();
        const cards = [...document.querySelectorAll('.wall-score-card')].map(
          (el) => ({
            width: el.clientWidth,
            overflow: el.scrollWidth > el.clientWidth + 1,
          }),
        );
        return {
          wall: { x: box.x, y: box.y, right: box.right, width: box.width },
          introBottom: intro.bottom,
          overflow: document.documentElement.scrollWidth > innerWidth + 1,
          cards,
        };
      });
      assert(layout.wall.y >= layout.introBottom - 1, JSON.stringify(layout));
      assert(layout.wall.right <= width + 1, JSON.stringify(layout));
      assert(!layout.overflow, JSON.stringify(layout));
      assert(
        layout.cards.every((c) => !c.overflow),
        JSON.stringify(layout),
      );
      layouts.push({ theme, width, ...layout });
      await wall.screenshot({
        path: resolve(evidence, `${theme}-${width}-wall.png`),
      });
    }
  }
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.evaluate(() => {
    window.ratesMode = 'pending';
    window.kunMode = 'pending';
  });
  await wall.getByRole('button', { name: '刷新安利墙评分' }).click();
  await page.waitForFunction(
    () =>
      typeof window.finishRatesRead === 'function' &&
      typeof window.finishKunRead === 'function',
  );
  assert.equal(
    await wall.locator('.wall-score-card').count(),
    5,
    'refresh must retain existing scores',
  );
  await card('bangumi').click();
  await page.evaluate(() => {
    window.finishRatesRead();
    window.finishKunRead();
    window.ratesMode = 'normal';
    window.kunMode = 'normal';
  });
  await page.waitForFunction(
    () =>
      document.querySelector('.hikarinagi-wall').getAttribute('aria-busy') ===
      'false',
  );
  assert.equal(await card('bangumi').getAttribute('aria-expanded'), 'true');
  await page.evaluate(() => {
    window.ratesMode = 'error';
    window.kunMode = 'error';
  });
  await wall.getByRole('button', { name: '刷新安利墙评分' }).click();
  await wall.getByText(/鲲 Galgame 暂时不可用/).waitFor();
  assert.equal(await wall.locator('.wall-score-card').count(), 5);
  // Same-site direct data and transported data must never create duplicate cards.
  await page.evaluate(() => {
    window.ratesMode = 'normal';
    window.kunMode = 'normal';
    window.setRatesMetadata([
      {
        provider: 'hikarinagi',
        remote_id: '897',
        field: 'title',
        value: '"fixture"',
        manually_edited: false,
        cached: true,
      },
      {
        provider: 'kun',
        remote_id: '517',
        field: 'title',
        value: '"fixture"',
        manually_edited: false,
        cached: true,
      },
      {
        provider: 'vndb',
        remote_id: 'v31813',
        field: 'source_rating',
        value: '"7.0"',
        fetched_at: '2026-10-01T00:00:00Z',
        manually_edited: false,
        cached: true,
      },
    ]);
  });
  await page.waitForFunction(
    () =>
      document.querySelector('.hikarinagi-wall').getAttribute('aria-busy') ===
      'false',
  );
  assert.equal(await card('vndb').count(), 1);
  assert.equal(await card('vndb').locator('strong').innerText(), '8.68');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await card('nextmoe').click();
  await wall.getByRole('heading', { name: /鲲 Galgame.*评分分布/ }).waitFor();
  assert.equal(
    await card('nextmoe').evaluate(
      (el) => getComputedStyle(el).transitionDuration,
    ),
    '0s',
  );
  await wall.getByRole('button', { name: '收起来源详情' }).click();
  await wall.locator('.wall-details').waitFor({ state: 'hidden' });
  // Capture only the four original communities from the real public API fixture.
  await page.evaluate(() => {
    window.ratesMode = 'unbound';
    window.kunMode = 'normal';
    window.setRatesMetadata([
      {
        provider: 'kun',
        remote_id: '517',
        field: 'title',
        value: '"アマカノ２＋"',
        manually_edited: false,
        cached: true,
      },
    ]);
  });
  await page.waitForFunction(
    () => document.querySelectorAll('.wall-score-card').length === 4,
  );
  for (const theme of ['dark', 'light']) {
    await page.evaluate((theme) => window.setRatesTheme(theme), theme);
    await wall.screenshot({
      path: resolve(evidence, `${theme}-multisource-wall.png`),
    });
  }
  await page.evaluate(() => {
    window.ratesMode = 'normal';
    window.ratesFixture = {
      ...window.ratesFixture,
      average: null,
      rated_count: 0,
      distribution: [],
      keywords: [],
    };
    window.setRatesMetadata([
      {
        provider: 'hikarinagi',
        remote_id: '897',
        field: 'title',
        value: '"fixture"',
        manually_edited: false,
        cached: true,
      },
      {
        provider: 'kun',
        remote_id: '517',
        field: 'title',
        value: '"fixture"',
        manually_edited: false,
        cached: true,
      },
    ]);
  });
  await page.waitForFunction(
    () =>
      document.querySelector('.hikarinagi-wall').getAttribute('aria-busy') ===
      'false',
  );
  assert.equal(
    await card('hikarinagi').count(),
    0,
    'unrated source must not leave an empty card',
  );
  assert.equal(await wall.locator('.wall-score-card').count(), 4);
  assert.equal(
    await wall.locator('.score-summary-number strong').innerText(),
    '8.18',
  );
  await wall.locator('.wall-review-shortcut').waitFor();
  await page.evaluate(() => {
    window.ratesMode = 'unbound';
    window.kunMode = 'unbound';
    window.setRatesMetadata([]);
  });
  await wall.getByText(/暂无社区评分/).waitFor();
  assert.equal(await wall.locator('.wall-score-card').count(), 0);
  assert.equal(await wall.locator('.community-score-summary').count(), 0);
  assert.deepEqual(errors, []);
  const preview = await browser.newPage();
  await preview.goto(`${base}/#/games/demo-shore`);
  await preview
    .locator('.hikarinagi-wall')
    .getByText(/浏览器预览不获取社区评分/)
    .waitFor();
  assert.equal(await preview.locator('.wall-score-card').count(), 0);
  writeFileSync(
    resolve(evidence, 'result.json'),
    JSON.stringify(
      { layouts, colors, errors, previewNoStatistics: true },
      null,
      2,
    ),
  );
  console.log(
    `Community ratings, review dialog and responsive layout passed; evidence: ${evidence}`,
  );
} finally {
  await browser.close();
}
