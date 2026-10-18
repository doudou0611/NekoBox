// Isolated browser verification: no production database, game, save, or account access.
import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const evidence = resolve('.tools/library-tools-evidence');
mkdirSync(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const errors = [];
let page;
try {
  page = await browser.newPage({
    viewport: { width: 1180, height: 1000 },
  });
  page.setDefaultTimeout(10000);
  page.on('pageerror', (error) => {
    errors.push(error.message);
    console.error(error.message);
  });
  const source = await (
    await page.request.get(`${base}/src/components/PlaytimePanel.vue`)
  ).text();
  const vue = source.match(
    /from "(\/node_modules\/\.vite\/deps\/vue\.js[^"]*)"/,
  )?.[1];
  const library = source.match(/from "(\/src\/stores\/library\.ts[^"]*)"/)?.[1];
  assert(vue && library);
  await page.addInitScript(() => {
    window.isTauri = true;
    window.requests = [];
    window.pending = null;
    window.sessions = [];
    window.failManual = false;
    window.failRepair = false;
    window.game = {
      id: 'g',
      title: '搬家后的故事',
      title_zh: null,
      title_ja: null,
      title_en: null,
      cover_url: null,
      developer: null,
      publisher: null,
      release_date: null,
      source_rating: null,
      source_tags: [],
      status: 'not_started',
      favorite: false,
      hidden: false,
      user_rating: null,
      total_playtime_seconds: 0,
      last_played_at: null,
      added_at: '2020-01-01T00:00:00Z',
      metadata_status: 'local_only',
      tags: [],
      description: '',
      metadata: [],
      installations: [
        {
          id: 'i',
          game_id: 'g',
          absolute_path: 'C:/Old/A',
          executable_path: 'C:/Old/A/game.exe',
          source: 'local',
          steam_app_id: null,
          path_valid: false,
        },
      ],
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      unregisterCallback: () => {},
      convertFileSrc: (p) => `http://asset.localhost/${p}`,
      invoke: async (command, args = {}) => {
        if (command === 'plugin:event|listen') return 1;
        if (command === 'plugin:event|unlisten') return;
        if (command === 'plugin:dialog|open') return 'E:/Games/A';
        const request = args.request;
        if (!request) throw Error(`Unexpected native command ${command}`);
        const q = request.payload;
        window.requests.push({ command, payload: q });
        const ok = (data) => ({
          success: true,
          error_code: null,
          message: 'fixture',
          request_id: request.request_id,
          data,
        });
        const fail = (message) => ({
          success: false,
          error_code: 'CONFLICT',
          message,
          request_id: request.request_id,
          data: null,
        });
        if (command === 'add_play_session') {
          if (window.failManual) return fail('这段时间与已有游玩记录重叠');
          return new Promise((resolve) => {
            window.pending = () => {
              const session = {
                id: q.entry_id,
                game_id: q.game_id,
                game_title: '搬家后的故事',
                install_id: null,
                started_at: q.started_at,
                ended_at: new Date(
                  Date.parse(q.started_at) + q.duration_minutes * 60000,
                ).toISOString(),
                duration_seconds: q.duration_minutes * 60,
                process_name: null,
                end_reason: 'manual_entry',
                corrected: false,
                correction_reason: null,
              };
              window.sessions.push(session);
              window.game.total_playtime_seconds += session.duration_seconds;
              window.pending = null;
              resolve(ok(session));
            };
          });
        }
        if (command === 'list_play_sessions')
          return ok({
            items: window.sessions,
            page: 1,
            page_size: 20,
            total: window.sessions.length,
          });
        if (command === 'get_playtime_stats')
          return ok({
            total_seconds: window.game.total_playtime_seconds,
            period_seconds: window.game.total_playtime_seconds,
            session_count: window.sessions.length,
            active_session_count: 0,
            daily: [],
            games: [],
          });
        if (command === 'preview_relocation')
          return ok({
            fingerprint: 'fixture-revision',
            items: [
              {
                install_id: 'i',
                title: '搬家后的故事',
                old_path: 'C:/Old/A',
                new_path: q.directory,
                ready: true,
                message: '保留原安装版本、游玩记录和存档关联',
              },
            ],
          });
        if (command === 'confirm_relocation') {
          if (window.failRepair) return fail('路径或配置已变化，请重新预览');
          window.game.installations[0].absolute_path = q.request.directory;
          window.game.installations[0].path_valid = true;
          return ok(1);
        }
        if (command === 'get_installation')
          return ok({
            ...window.game.installations[0],
            arguments: [],
            working_directory: null,
            environment: {},
            candidates: [],
            main_process_name: null,
            track_after_launcher_exit: true,
            idle_timeout_minutes: null,
            use_locale_emulator: null,
            use_magpie: null,
          });
        if (command === 'backend_status')
          return ok({
            data_directory: 'C:/fixture',
            schema_version: 2,
            portable: true,
            last_scan_task_id: null,
          });
        if (command === 'list_games')
          return ok({
            items: [window.game],
            page: 1,
            page_size: 100,
            total: 1,
          });
        if (command === 'get_game') return ok(window.game);
        if (command === 'list_collections' || command === 'get_recommendations')
          return ok([]);
        if (command === 'get_home_summary') return ok({});
        throw Error(`Unexpected isolated command ${command}`);
      },
    };
  });
  await page.route('**/__library_tools_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"></head><body><div id="test-root"></div><script type="module">
import {createApp,h} from '${vue}';
import {local} from '${library}';
import Panel from '/src/components/PlaytimePanel.vue';
import Installation from '/src/components/LocalInstallation.vue';
import {usePreviewAppearance} from '/src/composables/usePreviewAppearance.ts';
import {useMotionPolicy} from '/src/composables/useMotionPolicy.ts';
import {preview} from '/src/preview/store.ts';
import '/src/style.css';import '/src/appearance.css';import '/src/content-cards.css';import '/src/detail-workspace.css';import '/src/settings.css';import '/src/ui-foundation.css';
window.fixturePreview=preview;local.records={g:window.game};
createApp({setup(){usePreviewAppearance();useMotionPolicy();return()=>h('main',{style:'max-width:1000px;margin:24px auto;padding:16px;'},[h(Panel,{gameId:'g'}),h(Installation,{game_id:'g'})]);}}).mount('#test-root');
</script></body></html>`,
    }),
  );
  await page.goto(`${base}/__library_tools_test`);
  console.log('Mounted fixture');
  await page.getByRole('button', { name: '新增游玩记录', exact: true }).click();
  await page.getByLabel('补录开始时间').fill('2020-01-02T10:30');
  await page.getByLabel('补录游玩分钟数').fill('0');
  assert(
    await page
      .getByRole('button', { name: '保存游玩记录', exact: true })
      .isDisabled(),
  );
  await page.getByLabel('补录游玩分钟数').fill('90');
  await page.evaluate(() => (window.failManual = true));
  await page.getByRole('button', { name: '保存游玩记录', exact: true }).click();
  await page.getByRole('alert').filter({ hasText: '重叠' }).waitFor();
  assert.equal(await page.getByLabel('补录游玩分钟数').inputValue(), '90');
  await page.evaluate(() => (window.failManual = false));
  await page.getByRole('button', { name: '保存游玩记录', exact: true }).click();
  await page.waitForFunction(() => !!window.pending);
  assert(await page.getByLabel('补录开始时间').isDisabled());
  const before = await page.evaluate(
    () =>
      window.requests.filter((r) => r.command === 'add_play_session').length,
  );
  await page
    .getByRole('button', { name: '正在保存…', exact: true })
    .dispatchEvent('click');
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((r) => r.command === 'add_play_session').length,
    ),
    before,
  );
  await page.evaluate(() => window.pending());
  await page.locator('.playtime-sessions li').waitFor();
  assert.match(
    await page.locator('.playtime-sessions').innerText(),
    /手动补录/,
  );
  assert.equal(
    await page
      .locator('.playtime-panel > section')
      .last()
      .getAttribute('aria-label'),
    '补录游玩记录',
  );
  const manual = await page.evaluate(
    () => window.requests.find((r) => r.command === 'add_play_session').payload,
  );
  assert.equal(manual.duration_minutes, 90);
  assert.equal(manual.game_id, 'g');
  assert.equal(new Date(manual.started_at).getHours(), 10);
  // Existing per-session correction stays available; no cumulative-total editor is added.
  assert.equal(
    await page.getByRole('button', { name: '修正时长', exact: true }).count(),
    1,
  );
  assert.equal(
    await page.getByText('修改累计时长', { exact: true }).count(),
    0,
  );
  console.log('Manual-entry workflow passed');
  assert.equal(
    await page
      .getByRole('button', { name: '批量修复路径', exact: true })
      .count(),
    0,
  );
  const single = page.locator('section[aria-label="重新定位游戏版本"]');
  await single
    .getByRole('button', { name: '重新定位此版本', exact: true })
    .click();
  assert(
    (await single.getByLabel('原游戏目录').getAttribute('readonly')) !== null,
  );
  await single.getByRole('button', { name: '选择目录', exact: true }).click();
  await single
    .getByRole('button', { name: '预览路径修改', exact: true })
    .click();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((r) => r.command === 'confirm_relocation')
          .length,
    ),
    0,
  );
  await single.getByLabel('新游戏目录').fill('E:/Changed');
  assert.equal(await single.locator('.path-repair-results').count(), 0);
  await single
    .getByRole('button', { name: '预览路径修改', exact: true })
    .click();
  await page.evaluate(() => (window.failRepair = true));
  await single
    .getByRole('button', { name: '确认修复 1 项', exact: true })
    .click();
  await single.getByRole('alert').filter({ hasText: '重新预览' }).waitFor();
  assert.equal(await single.locator('.path-repair-results').count(), 0);
  await page.evaluate(() => (window.failRepair = false));
  await single.getByLabel('新游戏目录').fill('E:/Games/A');

  await single
    .getByRole('button', { name: '预览路径修改', exact: true })
    .click();
  await single
    .getByRole('button', { name: '确认修复 1 项', exact: true })
    .click();
  await single
    .getByRole('button', { name: '重新定位此版本', exact: true })
    .waitFor();
  const repair = await page.evaluate(
    () =>
      window.requests.filter((r) => r.command === 'confirm_relocation').at(-1)
        .payload,
  );
  assert.equal(repair.request.install_id, 'i');
  assert.equal(repair.confirmed, true);
  assert.equal(repair.fingerprint, 'fixture-revision');
  // Leave the new forms open for theme/layout review.
  await page.getByRole('button', { name: '新增游玩记录', exact: true }).click();
  await single
    .getByRole('button', { name: '重新定位此版本', exact: true })
    .click();
  await page.waitForFunction(
    () =>
      document.querySelector('input[aria-label="原游戏目录"]')?.value ===
      'E:/Games/A',
  );
  await single.getByLabel('新游戏目录').fill('E:/Games/NewA');
  await single
    .getByRole('button', { name: '预览路径修改', exact: true })
    .click();
  for (const theme of ['light', 'dark']) {
    await page.evaluate((theme) => {
      window.fixturePreview.theme = theme;
    }, theme);
    await page.screenshot({
      path: resolve(evidence, `${theme}.png`),
      fullPage: true,
      animations: 'disabled',
    });
  }
  await page.setViewportSize({ width: 390, height: 844 });
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth > innerWidth,
    ),
    false,
  );
  await page.screenshot({
    path: resolve(evidence, 'narrow.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  assert.equal(
    await page.evaluate(
      () => matchMedia('(prefers-reduced-motion: reduce)').matches,
    ),
    true,
  );
  await page.getByRole('button', { name: '收起', exact: true }).first().click();
  await page.getByRole('button', { name: '新增游玩记录', exact: true }).click();
  await page.getByLabel('补录开始时间').waitFor();
  assert.equal(
    await page
      .locator('.record-tool-form')
      .evaluate((e) => getComputedStyle(e).transitionDuration),
    '0s',
  );
  assert.deepEqual(errors, []);
  console.log(
    'PASS: manual-entry validation/retry/idempotent pending, bottom placement, existing correction, single repair and absent batch controls preview/confirm/stale errors, light/dark/narrow/reduced motion; ' +
      evidence,
  );
} catch (error) {
  console.error('Page errors:', errors);
  if (page)
    console.error(
      await page.evaluate(() => ({
        requests: window.requests.filter((r) =>
          r.command.includes('relocation'),
        ),
        game: window.game,
        inputs: [...document.querySelectorAll('.path-repair input')].map(
          (i) => i.value,
        ),
      })),
    );
  if (page) {
    await page
      .screenshot({ path: resolve(evidence, 'failure.png'), fullPage: true })
      .catch(() => {});
    console.error((await page.locator('body').innerText()).slice(-3500));
  }
  throw error;
} finally {
  await browser.close();
}
