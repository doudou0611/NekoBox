// Real Vue components with isolated IPC; never writes the user's library.
import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const folder = resolve('.tools/mixed-scraping-evidence');
mkdirSync(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({ viewport: { width: 1280, height: 1000 } });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
try {
  const source = await (
    await page.request.get(`${base}/src/components/MetadataMatch.vue`)
  ).text();
  const vue = source.match(
    /from ["'](\/node_modules\/\.vite\/deps\/vue\.js[^"']*)["']/,
  )?.[1];
  assert(vue);
  await page.addInitScript(() => {
    window.isTauri = true;
    window.calls = [];
    window.savedConfig = {
      sources: ['hikarinagi', 'bangumi', 'vndb', 'ymgal', 'kun'].map(
        (provider) => ({
          provider,
          enabled: true,
        }),
      ),
      scraper: 'mixed',
      field_orders: {
        description: ['ymgal', 'bangumi', 'vndb', 'hikarinagi'],
        title_ja: ['bangumi'],
        title_zh: ['vndb'],
        title_en: ['hikarinagi'],
      },
      source_timeouts: {
        hikarinagi: 8,
        bangumi: 10,
        vndb: 15,
        ymgal: 12,
        kun: 15,
      },
    };
    window.delaySearch = false;
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      unregisterCallback: () => {},
      convertFileSrc: (p) => p,
      invoke: async (command, args = {}) => {
        const request = args.request;
        if (!request) return null;
        window.calls.push({
          command,
          payload: JSON.parse(JSON.stringify(request.payload)),
          id: request.request_id,
        });
        const ok = (data) => ({
          success: true,
          error_code: null,
          message: '',
          data,
          request_id: request.request_id,
        });
        if (command === 'get_metadata_sources') return ok(window.savedConfig);
        if (command === 'save_metadata_sources') {
          window.savedConfig = request.payload;
          return ok(window.savedConfig);
        }
        if (command === 'get_vndb_settings')
          return ok({ has_api_token: false });
        if (command === 'search_metadata_selection') {
          const data = [
            {
              provider: 'ymgal',
              remote_id: '31147',
              title: '测试作品',
              subtitle: 'Mixed fixture',
              cover_url: null,
              confidence: 1,
              matched_fields: ['title'],
              explanation: '',
              fetched_at: '',
              cached: false,
            },
          ];
          if (window.delaySearch)
            return new Promise((resolve) => {
              window.finishSearch = () => resolve(ok(data));
            });
          return ok({
            candidates: data,
            warnings: ['Hikarinagi：来源等待超时，已跳过该源。'],
          });
        }
        if (command === 'confirm_metadata_selection')
          return ok({
            game_id: 'fixture',
            provider: 'ymgal',
            remote_id: '31147',
            matched_at: '',
            cover_message: '封面已缓存。',
            supplementation_message: 'Hikarinagi：来源等待超时，已跳过该源。',
          });
        if (command === 'get_game_detail')
          return ok({
            id: 'fixture',
            title: '测试作品',
            metadata: [],
            installations: [],
            tags: [],
            source_tags: [],
            total_playtime_seconds: 0,
            metadata_status: 'synced',
          });
        if (command === 'cancel_metadata_search') return ok(true);
        throw Error('Unexpected IPC: ' + command);
      },
    };
  });
  await page.route('**/__mixed_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><html><head><meta charset="utf-8"></head><body><div id="app"></div><script type="module">
    import {createApp,h} from '${vue}';
    import MetadataSettings from '/src/components/MetadataSettings.vue';
    import MetadataMatch from '/src/components/MetadataMatch.vue';
    import '/src/style.css';import '/src/appearance.css';import '/src/ui-foundation.css';
    createApp({render:()=>h('main',{style:'max-width:1000px;margin:32px auto;padding:24px'},[h(MetadataMatch,{gameId:'fixture',title:'测试作品',compact:true}),h(MetadataSettings)])}).mount('#app');
  </script></body></html>`,
    }),
  );
  await page.goto(`${base}/__mixed_test`);
  await page.getByRole('heading', { name: '刮削器与混合策略' }).waitFor();
  const settings = page.locator('#metadata-settings');
  await page.locator('.settings-section-toggle').click();
  await settings.getByLabel('默认刮削器', { exact: true }).selectOption('kun');
  await page.waitForFunction(() => window.savedConfig.scraper === 'kun');
  await settings
    .getByText('鲲 Galgame 使用 NextMoe 公共目录', { exact: false })
    .waitFor();
  await settings
    .getByLabel('默认刮削器', { exact: true })
    .selectOption('mixed');
  await page.waitForFunction(() => window.savedConfig.scraper === 'mixed');
  assert.equal(await settings.locator('.provider-card').count(), 0);
  await settings
    .getByLabel('每个来源最长等待', { exact: true })
    .selectOption('30');
  await page.waitForFunction(() =>
    Object.values(window.savedConfig.source_timeouts).every(
      (seconds) => seconds === 30,
    ),
  );
  await settings
    .locator('.field-row')
    .filter({ hasText: '简介' })
    .locator('.field-open')
    .click();
  await settings
    .getByRole('button', { name: '简介：月幕 Galgame 下移', exact: true })
    .click();
  await page.waitForFunction(
    () => window.savedConfig.field_orders.description[0] === 'bangumi',
  );
  for (const name of ['Bangumi', '月幕 Galgame', 'VNDB', 'Hikarinagi']) {
    await settings
      .getByRole('button', { name: `简介：移除 ${name}`, exact: true })
      .click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('#metadata-settings .policy-saved')
          ?.textContent.trim() === '已保存',
    );
  }
  assert.deepEqual(
    await page.evaluate(() => window.savedConfig.field_orders.description),
    [],
  );
  for (const name of ['Bangumi', '月幕 Galgame', 'VNDB', 'Hikarinagi']) {
    await settings
      .getByRole('button', { name: `＋ ${name}`, exact: true })
      .click();
    await page.waitForFunction(
      () =>
        document
          .querySelector('#metadata-settings .policy-saved')
          ?.textContent.trim() === '已保存',
    );
  }
  await settings
    .getByRole('button', { name: '＋ 鲲 Galgame', exact: true })
    .click();
  await page.waitForFunction(() =>
    window.savedConfig.field_orders.description.includes('kun'),
  );
  await settings
    .getByRole('button', { name: '简介：鲲 Galgame 上移', exact: true })
    .click();
  await page.waitForFunction(
    () => window.savedConfig.field_orders.description.at(-2) === 'kun',
  );
  await settings
    .getByRole('button', { name: '简介：移除 鲲 Galgame', exact: true })
    .click();
  await page.waitForFunction(
    () => !window.savedConfig.field_orders.description.includes('kun'),
  );
  assert.equal(await settings.locator('.dormant').count(), 0);
  await page.screenshot({
    path: `${folder}/settings-wide.png`,
    fullPage: true,
  });
  const globalBefore = await page.evaluate(() =>
    JSON.stringify(window.savedConfig),
  );
  await page
    .getByRole('button', { name: '重新刮削 · Mixed', exact: true })
    .click();
  const modal = page.locator('dialog[open]');
  await modal.waitFor();
  assert.equal(await modal.locator('[data-source-choice]').count(), 0);
  await modal
    .locator('.field-row')
    .filter({ hasText: '简介' })
    .locator('.field-open')
    .click();
  await modal
    .getByRole('button', { name: '简介：Bangumi 下移', exact: true })
    .click();
  await modal
    .getByRole('button', { name: '搜索候选作品', exact: true })
    .click();
  await modal
    .getByRole('button', { name: '开始 Mixed 刮削', exact: true })
    .waitFor();
  let request = await page.evaluate(() =>
    window.calls.findLast((c) => c.command === 'search_metadata_selection'),
  );
  await modal
    .getByRole('status')
    .filter({ hasText: 'Hikarinagi：来源等待超时，已跳过该源。' })
    .waitFor();
  assert.equal(await modal.locator('.metadata-error').count(), 1);
  assert.equal(request.payload.field_orders.description[0], 'ymgal');
  assert.equal(
    await page.evaluate(() => JSON.stringify(window.savedConfig)),
    globalBefore,
  );
  await modal.getByRole('combobox').selectOption('vndb');
  await modal.getByLabel('刮削简介', { exact: true }).uncheck();
  await modal
    .getByRole('button', { name: '搜索候选作品', exact: true })
    .click();
  await modal
    .getByRole('button', { name: '开始 Mixed 刮削', exact: true })
    .click();
  await modal.waitFor({ state: 'hidden' });
  await page
    .getByRole('status')
    .filter({ hasText: 'Hikarinagi：来源等待超时，已跳过该源。' })
    .waitFor();
  request = await page.evaluate(() =>
    window.calls.findLast((c) => c.command === 'confirm_metadata_selection'),
  );
  assert.equal(request.payload.field_orders.description, undefined);
  assert.equal(Object.keys(request.payload.field_orders).length, 13);
  assert(
    Object.values(request.payload.field_orders).every(
      (o) => o.length === 1 && o[0] === 'vndb',
    ),
  );
  assert.equal(
    await page.evaluate(() => JSON.stringify(window.savedConfig)),
    globalBefore,
  );
  for (const width of [1280, 520]) {
    await page.setViewportSize({ width, height: 900 });
    await page
      .getByRole('button', { name: '重新刮削 · Mixed', exact: true })
      .click();
    await modal.waitFor();
    await modal.getByRole('button', { name: '作品信息', exact: true }).click();
    const coverRow = modal.locator('.field-row').filter({ hasText: '封面' });
    await coverRow.locator('.field-open').click();
    await page.waitForTimeout(350);
    assert.equal(
      await coverRow
        .getByRole('button', { name: '封面：Hikarinagi 下移', exact: true })
        .isVisible(),
      true,
    );
    await page.screenshot({
      path: `${folder}/mixed-${width}.png`,
      fullPage: false,
    });
    assert.equal(
      await modal.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
      true,
    );
    await modal
      .getByRole('button', { name: '关闭资料搜索', exact: true })
      .click();
    await modal.waitFor({ state: 'hidden' });
    assert.equal(
      await page
        .getByRole('button', { name: '重新刮削 · Mixed', exact: true })
        .evaluate((el) => el === document.activeElement),
      true,
    );
  }
  await page.evaluate(() => {
    window.delaySearch = true;
  });
  await page
    .getByRole('button', { name: '重新刮削 · Mixed', exact: true })
    .click();
  await modal
    .getByRole('button', { name: '搜索候选作品', exact: true })
    .click();
  await page.waitForFunction(() => !!window.finishSearch);
  await modal.getByRole('combobox').selectOption('ymgal');
  await page.waitForFunction(() =>
    window.calls.some((c) => c.command === 'cancel_metadata_search'),
  );
  await page.evaluate(() => window.finishSearch());
  assert.equal(await modal.locator('.metadata-candidates li').count(), 0);
  assert.deepEqual(errors, []);
  writeFileSync(
    `${folder}/result.json`,
    JSON.stringify(
      {
        passed: [
          'Kun single-source selection and Mixed add/reorder/remove',
          'timeout persistence',
          'global field reordering',
          'one Mixed entry',
          'local order isolation',
          'single-source preset',
          'unselected fields omitted',
          'confirmation payload',
          'wide and narrow layouts',
          'focus restore',
          'cancellation and stale response',
        ],
        errors,
      },
      null,
      2,
    ),
  );
  console.log(`Mixed browser checks passed; evidence: ${folder}`);
} finally {
  await browser.close();
}
