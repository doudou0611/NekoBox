// Isolated Vue + IPC regression; no production library or remote provider requests.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
await mkdir('.tools/metadata-refresh-evidence', { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  for (const theme of ['dark', 'light']) {
    const page = await browser.newPage({
      viewport: { width: 1440, height: 1000 },
      reducedMotion: theme === 'light' ? 'reduce' : 'no-preference',
    });
    page.setDefaultTimeout(7000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.addInitScript(() => {
      window.isTauri = true;
      window.requests = [];
      window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
      const config = {
        sources: ['kun', 'hikarinagi', 'ymgal', 'vndb', 'bangumi'].map(
          (provider) => ({
            provider,
            enabled: ['kun', 'vndb', 'bangumi'].includes(provider),
          }),
        ),
        scraper: 'mixed',
        source_timeouts: {},
        field_orders: {},
        background_art: { cache_on_scrape: true, sources: ['steam', 'kun'] },
      };
      const rows = [
        '甜蜜女友2+',
        '逐光柠檬协奏曲',
        '尚未确认来源的作品',
        '手工锁定的收藏',
      ].map((title, index) => ({
        game_id: `game-${index}`,
        title,
        cover_url: [
          '/preview/shore.svg',
          '/preview/forest.svg',
          '/preview/sky.svg',
          '/preview/snow.svg',
        ][index],
        sources: index === 2 ? [] : ['bangumi', 'vndb'],
        status: index > 1 ? 'skipped' : 'queued',
        message:
          index === 2
            ? '尚未绑定作品来源，请先确认匹配'
            : index === 3
              ? '资料已锁定'
              : '等待更新',
        messages: [],
      }));
      const blank = () => ({
        task_id: '',
        status: '',
        total: 0,
        processed: 0,
        succeeded: 0,
        skipped: 0,
        failed: 0,
        current: null,
        messages: [],
        items: [],
        config: null,
      });
      window.task = blank();
      let sequence = 0;
      window.__TAURI_INTERNALS__ = {
        transformCallback: () => 1,
        unregisterCallback() {},
        convertFileSrc: (path) => path,
        invoke: async (command, args = {}) => {
          if (command.startsWith('plugin:')) return 1;
          const { request } = args;
          const payload = request?.payload ?? {};
          window.requests.push({ command, payload });
          let data;
          if (command === 'get_metadata_sources') data = config;
          else if (command === 'preview_metadata_refresh')
            data = {
              ...blank(),
              status: 'ready',
              total: rows.length,
              items: rows,
              config: payload.config,
            };
          else if (command === 'start_metadata_refresh') {
            window.task = {
              ...blank(),
              task_id: `task-${++sequence}`,
              status: 'running',
              total: payload.game_ids.length,
              items: rows
                .filter((row) => payload.game_ids.includes(row.game_id))
                .map((row) => ({ ...row })),
              config: payload.config,
              current: rows[0].title,
            };
            const row = window.task.items.find(
              (row) => row.status === 'queued',
            );
            if (row) row.status = 'running';
            data = window.task;
          } else if (command === 'get_metadata_refresh') data = window.task;
          else if (command === 'cancel_metadata_refresh') {
            window.task.status = 'cancelling';
            data = true;
          } else if (command === 'list_games')
            data = { items: [], total: 0, page: 1, page_size: 100 };
          else if (
            ['list_collections', 'get_recommendations'].includes(command)
          )
            data = [];
          else if (command === 'get_home_summary')
            data = { continue_game_ids: [], recent_game_ids: [] };
          else if (command === 'backend_status')
            data = { last_scan_task_id: null };
          else throw new Error('Unexpected IPC: ' + command);
          return {
            success: true,
            data: structuredClone(data),
            request_id: request.request_id,
            error_code: null,
            message: '',
          };
        },
      };
    });
    const component = await (
      await page.request.get(
        `${base}/src/components/MetadataRefreshWorkspace.vue`,
      )
    ).text();
    const vuePath = component.match(/from "([^"]*\/vue\.js[^"]*)"/)?.[1];
    const storePath = component.match(
      /from "([^"]*\/stores\/metadataRefresh\.ts[^"]*)"/,
    )?.[1];
    assert(vuePath && storePath);
    await page.route(`${base}/__metadata_refresh__`, (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: `<!doctype html><html data-theme="${theme}" data-motion="${theme === 'light' ? 'reduced' : 'full'}"><head><meta name="viewport" content="width=device-width,initial-scale=1"></head><body style="padding:48px"><div id="app"></div><script type="module">import '${base}/src/style.css'; import {createApp,h} from '${vuePath}'; import Workspace from '/src/components/MetadataRefreshWorkspace.vue'; import Entry from '/src/components/MetadataRefresh.vue'; import Operations from '/src/components/OperationCenter.vue'; import * as refresh from '${storePath}'; window.refreshStore=refresh; createApp({render:()=>h('div',[h(Entry),h(Operations),h(Workspace)])}).mount('#app'); window.ready=true;</script></body></html>`,
      }),
    );
    try {
      await page.goto(`${base}/__metadata_refresh__`);
      await page.waitForFunction(() => window.ready);
      await page.getByRole('button', { name: /更新已导入游戏/ }).click();
      await page
        .getByRole('button', { name: '更新全库元数据', exact: true })
        .click();
      const dialog = page.getByRole('dialog', {
        name: '更新游戏库',
        exact: true,
      });
      await dialog.waitFor();
      assert.equal(await page.locator('.refresh-row').count(), 4);
      assert.equal(
        await page.getByRole('button', { name: /^默认：/ }).count(),
        0,
      );
      assert(
        await page.locator('.refresh-plan-details').evaluate((el) => el.open),
      );
      await page.getByRole('button', { name: '作品信息', exact: true }).click();
      const background = page.locator('dialog[open] [data-background-policy]');
      assert.equal(
        await background.evaluate(
          (el) => el.previousElementSibling.querySelector('strong').textContent,
        ),
        '封面',
      );
      await background.locator('.background-field-heading').click();
      assert.deepEqual(
        await background
          .locator('.background-source-choice [data-order-provider]')
          .evaluateAll((rows) => rows.map((row) => row.dataset.orderProvider)),
        ['potatovn', 'steam', 'kun'],
      );
      await background
        .getByRole('button', { name: '横版封面：移除 Steam' })
        .click();
      await background
        .getByRole('button', { name: '横版封面：移除 鲲 Galgame' })
        .click();
      await page.screenshot({
        path: `.tools/metadata-refresh-evidence/${theme}-background-field.png`,
      });
      await page.getByRole('button', { name: '文字资料', exact: true }).click();

      await page.screenshot({
        path: `.tools/metadata-refresh-evidence/${theme}-setup.png`,
      });
      // Keyboard-accessible ordering changes the task draft, not global settings.
      await page.getByRole('button', { name: /^日文标题/ }).click();
      await page
        .getByRole('button', { name: '日文标题：鲲 Galgame 下移' })
        .click();
      await page
        .getByRole('checkbox', { name: '刮削简介', exact: true })
        .uncheck();
      await page.getByRole('button', { name: '开始更新 4 部' }).click();
      await page
        .getByRole('dialog', { name: '让收藏焕然一新', exact: true })
        .waitFor();
      const start = await page.evaluate(() =>
        window.requests.find(
          (request) => request.command === 'start_metadata_refresh',
        ),
      );
      assert.equal(start.payload.config.scraper, 'mixed');
      assert.deepEqual(start.payload.config.background_art.sources, [
        'potatovn',
      ]);
      assert.equal(start.payload.config.background_art.version, 2);
      assert.deepEqual(start.payload.config.field_orders.description, []);
      assert.deepEqual(start.payload.config.field_orders.title_ja, [
        'vndb',
        'kun',
        'bangumi',
      ]);
      assert.deepEqual(start.payload.config.field_orders.title_zh, [
        'kun',
        'vndb',
        'bangumi',
      ]);
      assert.deepEqual(
        start.payload.config.sources
          .filter((source) => source.enabled)
          .map((source) => source.provider),
        ['kun', 'vndb', 'bangumi'],
      );
      assert.equal(
        await page.evaluate(() =>
          window.requests.some(
            (request) => request.command === 'save_metadata_sources',
          ),
        ),
        false,
      );
      await page.waitForTimeout(650);
      await page.screenshot({
        path: `.tools/metadata-refresh-evidence/${theme}-running.png`,
      });
      const pollsBefore = await page.evaluate(
        () =>
          window.requests.filter(
            (request) => request.command === 'get_metadata_refresh',
          ).length,
      );
      await page.getByRole('button', { name: '后台运行', exact: true }).click();
      await page.waitForTimeout(1300);
      assert(
        (await page.evaluate(
          () =>
            window.requests.filter(
              (request) => request.command === 'get_metadata_refresh',
            ).length,
        )) > pollsBefore,
      );
      await page
        .getByRole('button', { name: '打开后台任务', exact: true })
        .click();
      await page
        .getByRole('button', { name: '打开更新总览', exact: true })
        .click();
      await page.getByRole('button', { name: '停止更新', exact: true }).click();
      await page
        .getByRole('button', { name: '正在停止…', exact: true })
        .waitFor();
      await page.evaluate(async () => {
        window.task.status = 'completed';
        window.task.current = null;
        window.task.processed = 4;
        window.task.succeeded = 1;
        window.task.failed = 1;
        window.task.skipped = 2;
        window.task.items[0].status = 'succeeded';
        window.task.items[0].message = '资料已更新';
        window.task.items[1].status = 'failed';
        window.task.items[1].message = '来源连接失败，原资料已保留。';
        await window.refreshStore.pollMetadataRefresh();
      });
      await page
        .getByRole('dialog', { name: '本轮更新已完成', exact: true })
        .waitFor();
      await page.getByRole('button', { name: '失败', exact: true }).click();
      assert.equal(await page.locator('.refresh-row').count(), 1);
      await page.screenshot({
        path: `.tools/metadata-refresh-evidence/${theme}-failed.png`,
      });
      await page
        .getByRole('button', { name: '重试 1 部', exact: true })
        .click();
      await page
        .getByRole('dialog', { name: '让收藏焕然一新', exact: true })
        .waitFor();
      const retry = await page.evaluate(() =>
        window.requests
          .filter((request) => request.command === 'start_metadata_refresh')
          .at(-1),
      );
      assert.deepEqual(retry.payload.game_ids, ['game-1']);
      assert.deepEqual(retry.payload.config, start.payload.config);
      // Narrow windows retain a scrollable body and reachable footer.
      await page.setViewportSize({ width: 620, height: 720 });
      await page.waitForTimeout(350);
      const bounds = await page
        .locator('.refresh-workspace')
        .evaluate((element) => ({
          width: element.getBoundingClientRect().width,
          client: element.clientWidth,
          scroll: element.scrollWidth,
          bottom: element.getBoundingClientRect().bottom,
        }));
      assert(
        bounds.width <= 620 &&
          bounds.scroll <= bounds.client + 1 &&
          bounds.bottom <= 720,
      );
      await page.screenshot({
        path: `.tools/metadata-refresh-evidence/${theme}-narrow.png`,
      });
      await page.keyboard.press('Escape');
      await page.waitForTimeout(280);
      assert.equal(
        await page
          .locator('.refresh-workspace')
          .evaluate((element) => element.open),
        false,
      );
      await page.evaluate(async () => {
        window.task.status = 'cancelled';
        window.task.current = null;
        window.task.items.forEach((row) => {
          row.status = 'cancelled';
        });
        await window.refreshStore.pollMetadataRefresh();
        await window.refreshStore.prepareMetadataRefresh();
      });
      await page
        .getByRole('dialog', { name: '更新游戏库', exact: true })
        .waitFor();
      await page
        .getByRole('combobox', { name: '刮削来源' })
        .selectOption('vndb');
      await page
        .getByRole('button', { name: '开始更新 4 部', exact: true })
        .click();
      await page
        .getByRole('dialog', { name: '让收藏焕然一新', exact: true })
        .waitFor();
      const single = await page.evaluate(() =>
        window.requests
          .filter((request) => request.command === 'start_metadata_refresh')
          .at(-1),
      );
      assert.equal(single.payload.config.scraper, 'vndb');
      assert.deepEqual(
        single.payload.config.sources
          .filter((source) => source.enabled)
          .map((source) => source.provider),
        ['vndb'],
      );
      await page.getByRole('button', { name: '后台运行', exact: true }).click();
      await page.waitForTimeout(280);
      assert.deepEqual(errors, []);
      console.log(
        `通过：${theme} 总览 / 单源与 Mixed 快照 / 排序与字段保留 / 后台重开 / 停止 / 失败重试 / 窄窗口 / Esc`,
      );
    } catch (error) {
      await page.screenshot({
        path: '.tools/metadata-refresh-evidence/failure.png',
      });
      console.error({ errors, text: await page.locator('body').innerText() });
      throw error;
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
}
