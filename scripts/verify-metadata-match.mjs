// Detail-page Mixed scraping picker with isolated IPC; never reads the user's database.
import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const folder = resolve('.tools/metadata-match-evidence');
mkdirSync(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  for (const width of [1280, 520]) {
    const page = await browser.newPage({ viewport: { width, height: 900 } });
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));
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
        sources: ['hikarinagi', 'bangumi', 'vndb', 'ymgal'].map((provider) => ({
          provider,
          enabled: true,
        })),
        scraper: 'mixed',
        field_orders: {
          description: ['ymgal', 'bangumi', 'vndb', 'hikarinagi'],
          title: ['bangumi', 'vndb', 'ymgal', 'hikarinagi'],
        },
        source_timeouts: { hikarinagi: 8, bangumi: 10, vndb: 15, ymgal: 12 },
      };
      window.__TAURI_INTERNALS__ = {
        transformCallback: () => 1,
        unregisterCallback: () => {},
        convertFileSrc: (path) => path,
        invoke: async (command, args = {}) => {
          const request = args.request;
          if (!request) return null;
          window.calls.push({
            command,
            payload: JSON.parse(JSON.stringify(request.payload)),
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
            const provider =
              request.payload.field_orders.title?.[0] ?? 'hikarinagi';
            return ok([
              {
                provider,
                remote_id: '31147',
                title: `${provider} 作品`,
                subtitle: 'Mixed fixture',
                cover_url: null,
                confidence: 1,
                matched_fields: ['title'],
                explanation: '',
                fetched_at: '',
                cached: false,
              },
            ]);
          }
          if (command === 'confirm_metadata_selection')
            return ok({
              game_id: 'fixture-game',
              provider: request.payload.provider,
              remote_id: request.payload.remote_id,
              matched_at: '',
              cover_message: '封面已缓存。',
              supplementation_message: null,
            });
          if (command === 'get_game_detail')
            return ok({
              id: 'fixture-game',
              title: '测试作品',
              metadata: [],
              installations: [],
              tags: [],
              source_tags: [],
              total_playtime_seconds: 0,
              metadata_status: 'synced',
            });
          if (command === 'cancel_metadata_search') return ok(true);
          throw Error(`Unexpected IPC: ${command}`);
        },
      };
    });
    await page.route('**/__metadata_match_test', (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: `<!doctype html><html><head><meta charset="utf-8"></head><body><div id="root"></div><script type="module">
        import { createApp, h } from '${vue}';
        import MetadataMatch from '/src/components/MetadataMatch.vue';
        import '/src/style.css'; import '/src/appearance.css'; import '/src/ui-foundation.css';
        createApp({ render: () => h('main', { style: 'max-width:1000px;margin:32px auto;padding:24px' }, [
          h(MetadataMatch, { gameId: 'fixture-game', title: '测试作品', metadataStatus: 'synced', compact: true }),
        ]) }).mount('#root');
      </script></body></html>`,
      }),
    );
    await page.goto(`${base}/__metadata_match_test`);
    const globalBefore = await page.evaluate(() =>
      JSON.stringify(window.savedConfig),
    );
    await page
      .getByRole('button', { name: '重新刮削 · Mixed', exact: true })
      .click();
    const dialog = page.locator('dialog[open]');
    await dialog.waitFor();
    assert.equal(await page.evaluate(() => window.calls.length), 1);
    assert.equal(await dialog.getByRole('combobox').inputValue(), 'mixed');
    // Single source preset fills every field with one source, still task-local.
    await dialog.getByRole('combobox').selectOption('vndb');
    await dialog
      .getByRole('button', { name: '搜索候选作品', exact: true })
      .click();
    await dialog
      .getByRole('button', { name: '开始 Mixed 刮削', exact: true })
      .waitFor();
    assert.equal(
      await dialog.evaluate((node) => node.scrollWidth <= node.clientWidth + 1),
      true,
    );
    let search = await page.evaluate(() =>
      window.calls.findLast((c) => c.command === 'search_metadata_selection'),
    );
    assert(
      Object.values(search.payload.field_orders).every(
        (order) => order.length === 1 && order[0] === 'vndb',
      ),
    );
    assert.equal(
      await page.evaluate(() => JSON.stringify(window.savedConfig)),
      globalBefore,
    );
    await dialog
      .getByRole('button', { name: '开始 Mixed 刮削', exact: true })
      .click();
    await dialog.waitFor({ state: 'hidden' });
    const confirm = await page.evaluate(() =>
      window.calls.findLast((c) => c.command === 'confirm_metadata_selection'),
    );
    assert.equal(confirm.payload.provider, 'vndb');
    assert.equal(confirm.payload.game_id, 'fixture-game');
    assert.equal(
      await page.evaluate(() => JSON.stringify(window.savedConfig)),
      globalBefore,
    );
    assert.deepEqual(errors, []);
    await page.screenshot({
      path: `${folder}/metadata-match-${width}.png`,
      fullPage: false,
    });
    await page.close();
  }
  writeFileSync(
    `${folder}/result.json`,
    JSON.stringify(
      {
        passed: [
          'one Mixed entry point',
          'settings order seeded into the dialog',
          'single-source preset',
          'task-local order isolation',
          'confirmation payload',
          'wide and narrow layouts',
        ],
        errors: [],
      },
      null,
      2,
    ),
  );
  console.log(
    `资料搜索弹窗回归：2 种窗口宽度通过；Mixed 单入口、单源预设与任务内隔离有效（隔离 IPC，非原生真机验收）。证据：${folder}`,
  );
} finally {
  await browser.close();
}
