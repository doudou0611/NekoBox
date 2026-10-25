// Real startup/App lifecycle with isolated native IPC; no user database is opened.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const folder = '.tools/startup-loading-evidence';
await mkdir(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  for (const scenario of [
    { theme: 'light', failure: false, reduced: false },
    { theme: 'dark', failure: true, reduced: false },
    { theme: 'dark', failure: false, reduced: true },
    { theme: 'light', failure: false, reduced: true, slowSettings: true },
  ]) {
    const page = await browser.newPage({
      viewport: { width: 1280, height: 800 },
      reducedMotion: scenario.reduced ? 'reduce' : 'no-preference',
    });
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));
    await page.addInitScript(({ theme, failure, slowSettings }) => {
      window.isTauri = true;
      window.startupRequests = [];
      window.unexpectedStartup = [];
      let backendReads = 0,
        listReads = 0,
        callback = 0;
      const database = new Promise(
        (resolve) => (window.finishDatabase = resolve),
      );
      const library = new Promise(
        (resolve) => (window.finishLibrary = resolve),
      );
      localStorage.setItem(
        'galgame.appearance',
        JSON.stringify({ theme, palette: 'wisteria' }),
      );
      const game = {
        id: 'startup-test',
        title: '启动测试故事',
        title_ja: '启动测试故事',
        title_zh: null,
        title_en: null,
        developer: '测试制作组',
        publisher: null,
        release_date: null,
        source_rating: null,
        source_tags: [],
        tags: [],
        added_at: '2026-10-18T00:00:00Z',
        last_played_at: null,
        total_playtime_seconds: 0,
        favorite: false,
        hidden: false,
        status: 'not_started',
        cover_url: null,
        user_rating: null,
        metadata_status: 'matched',
        install_count: 0,
        launchable: false,
        has_save_backup: false,
      };
      window.__TAURI_INTERNALS__ = {
        transformCallback: () => ++callback,
        unregisterCallback: () => {},
        convertFileSrc: (name) => name,
        invoke: async (command, args) => {
          if (command.startsWith('plugin:event|')) return 1;
          window.startupRequests.push(command);
          let data;
          const response = (data, success = true) => ({
            request_id: args.request.request_id,
            success,
            error_code: success ? null : 'NETWORK_UNAVAILABLE',
            message: success ? 'fixture' : '隔离测试：游戏库暂时不可用',
            data: success ? data : null,
          });
          if (command === 'backend_status') {
            if (++backendReads === 1) await database;
            data = {
              data_directory: '/fixture',
              schema_version: 1,
              portable: true,
              last_scan_task_id: null,
            };
          } else if (command === 'get_app_settings' && slowSettings)
            return new Promise(() => {});
          else if (command === 'get_app_settings')
            data = {
              theme,
              palette: 'wisteria',
              startup_page: 'games',
              glass_enabled: true,
              primary_title_language: 'japanese',
              secondary_title_language: 'chinese',
            };
          else if (command === 'list_games') {
            listReads++;
            await library;
            if (failure && listReads === 1) return response(null, false);
            data = { items: [game], total: 1, page: 1, page_size: 50 };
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
              playing_count: 0,
              completed_count: 0,
              week_playtime_seconds: 0,
              pending_match_count: 0,
              save_issue_count: 0,
              continue_game_ids: [],
              recent_game_ids: [],
            };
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
            data = { status: 'idle', total: 0, processed: 0 };
          else if (command === 'get_application_backup_status')
            data = { running: false, phase: 'idle', cloud_status: 'idle' };
          else if (command === 'get_window_close_request') data = false;
          else if (
            ['get_app_update_status', 'check_app_update'].includes(command)
          )
            data = { phase: 'up_to_date', message: '', version: null };
          else if (command === 'save_app_settings') data = args.request.payload;
          else {
            window.unexpectedStartup.push(command);
            return response(null, false);
          }
          return response(data);
        },
      };
    }, scenario);
    await page.goto(`${base}/#/games`, { waitUntil: 'domcontentloaded' });
    const overlay = page.locator('.startup-loading');
    await overlay.waitFor();
    assert(await page.locator('#app').evaluate((e) => e.inert));
    assert.equal(await page.locator('.exhibition-app').count(), 0);
    await page.keyboard.press('Control+k');
    assert.equal(await page.locator('[data-library-search]').count(), 0);
    await page.evaluate(() => window.finishDatabase());
    await page.waitForFunction(() =>
      window.startupRequests.includes('list_games'),
    );
    await page
      .getByRole('status')
      .filter({ hasText: '正在读取你的游戏库' })
      .waitFor();
    assert(await overlay.isVisible());
    assert(await page.locator('#app').evaluate((e) => e.inert));
    assert.match(
      await overlay.evaluate((e) => getComputedStyle(e).backdropFilter),
      /blur\(24px\)/,
    );
    // Reproduce Windows native material and the optional rendering profile:
    // neither blanket rule may suppress this temporary startup backdrop.
    await page.evaluate(() => {
      document.documentElement.dataset.windowMaterial = 'windows-acrylic';
      document.documentElement.dataset.globalGlass = 'on';
    });
    assert.match(
      await overlay.evaluate((e) => getComputedStyle(e).backdropFilter),
      /blur\(24px\)/,
    );
    await page.evaluate(() => {
      document.documentElement.dataset.renderProfile = 'virtual-machine';
    });
    assert.match(
      await overlay.evaluate((e) => getComputedStyle(e).backdropFilter),
      /blur\(24px\)/,
    );
    await page.evaluate(() => {
      delete document.documentElement.dataset.renderProfile;
    });
    await page.screenshot({
      path: `${folder}/${scenario.theme}-${scenario.failure ? 'error-path' : 'loading'}${scenario.reduced ? '-reduced' : ''}.png`,
    });
    await page.evaluate(() => window.finishLibrary());
    if (scenario.failure) {
      await page
        .getByRole('alert')
        .filter({ hasText: '隔离测试：游戏库暂时不可用' })
        .first()
        .waitFor();
      assert(await page.locator('#app').evaluate((e) => e.inert));
      const retry = page.getByRole('button', {
        name: '重新读取游戏库',
        exact: true,
      });
      await retry.waitFor();
      await retry.click();
    }
    if (!scenario.reduced) {
      await page.waitForFunction(() =>
        document
          .querySelector('.startup-loading')
          ?.classList.contains('startup-reveal-leave-active'),
      );
      await page.waitForTimeout(150);
      const values = await overlay.evaluate((e) => ({
        opacity: parseFloat(getComputedStyle(e).opacity),
        blur: parseFloat(
          getComputedStyle(e).backdropFilter.match(/blur\(([\d.]+)/)?.[1] ||
            '0',
        ),
      }));
      assert(values.opacity > 0 && values.opacity < 1);
      assert(values.blur > 0 && values.blur < 24);
    }
    await overlay.waitFor({ state: 'detached' });
    assert.equal(await page.locator('#app').evaluate((e) => e.inert), false);
    await page.locator('[data-library-search]').fill('启动');
    const module = await page.request.get(`${base}/src/stores/library.ts`);
    assert(module.ok());
    await page.evaluate(async () => {
      const { refreshLibrary } = await import('/src/stores/library.ts');
      await refreshLibrary();
    });
    assert.equal(
      await overlay.count(),
      0,
      'routine refresh never reopens the startup cover',
    );
    assert.deepEqual(await page.evaluate(() => window.unexpectedStartup), []);
    assert.deepEqual(errors, []);
    await page.close();
  }
  console.log(
    '启动遮罩：数据库与首屏门控、主题、阻止交互、渐隐与模糊插值、读取失败重试、减少动效及后续静默刷新通过。',
  );
} finally {
  await browser.close();
}
