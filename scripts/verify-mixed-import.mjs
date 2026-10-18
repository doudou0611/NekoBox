// Isolated Vue/IPC regression. Does not access the user's library or remote APIs.
import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1425';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const evidence = resolve('.tools/mixed-import-evidence');
mkdirSync(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const errors = [];
try {
  for (const mode of [
    'mixed-confirm',
    'mixed-double',
    'single-source',
    'retry',
    'single-local',
    'batch-mixed',
    'batch-local',
    'batch-switch',
    'batch-retry',
  ]) {
    const page = await browser.newPage({
      viewport: { width: 1280, height: 1000 },
    });
    page.setDefaultTimeout(12000);
    page.on('pageerror', (error) => errors.push(error.message));
    const source = await (
      await page.request.get(`${base}/src/components/LocalImport.vue`)
    ).text();
    const vue = source.match(
      /from ["'](\/node_modules\/\.vite\/deps\/vue\.js[^"']*)["']/,
    )?.[1];
    const library = source.match(
      /from ["'](\/src\/stores\/library\.ts[^"']*)["']/,
    )?.[1];
    assert(vue && library);
    await page.addInitScript(
      ({ mode }) => {
        window.isTauri = true;
        window.calls = [];
        window.config = {
          scraper: 'mixed',
          sources: ['hikarinagi', 'bangumi', 'vndb', 'ymgal'].map(
            (provider) => ({ provider, enabled: true }),
          ),
          field_orders: {
            title_ja: ['ymgal'],
            description: ['vndb'],
            cover: ['vndb'],
          },
          source_timeouts: { hikarinagi: 30, bangumi: 30, vndb: 30, ymgal: 30 },
        };
        window.__TAURI_INTERNALS__ = {
          transformCallback: () => 1,
          unregisterCallback: () => {},
          convertFileSrc: (path) => path,
          invoke: async (command, args = {}) => {
            if (command === 'plugin:event|listen') return 1;
            if (command === 'plugin:event|unlisten') return;
            if (command === 'plugin:dialog|open') return 'C:/fixture';
            const q = args.request;
            if (!q) throw Error(`Unexpected isolated IPC: ${command}`);
            window.calls.push({ command, payload: q.payload });
            const ok = (data) => ({
              success: true,
              request_id: q.request_id,
              error_code: null,
              message: '',
              data,
            });
            if (command === 'get_metadata_sources') return ok(window.config);
            if (command === 'begin_import_batch')
              return ok({ batch_id: 'batch', sources: window.config });
            if (command === 'preview_import')
              return ok({
                items: Array.from(
                  { length: mode.startsWith('batch') ? 3 : 1 },
                  (_, index) => {
                    const directory = mode.startsWith('batch')
                      ? `C:/fixture/game${index}`
                      : 'C:/fixture';
                    return {
                      directory,
                      folder_name: `测试作品${index}`,
                      search_name: `测试作品${index}`,
                      executables: ['game.exe', 'engine.exe'].map((name) => ({
                        path: `${directory}/${name}`,
                        fingerprint: 'fixture',
                        title_evidence: [],
                      })),
                      selected_executable: mode.startsWith('batch')
                        ? `${directory}/game.exe`
                        : null,
                      existing_game_id:
                        mode.startsWith('batch') && index === 2
                          ? 'existing'
                          : null,
                      duplicate_reason: null,
                    };
                  },
                ),
                issue_count: 0,
                issues: [],
                scanned_directories: 1,
                skipped_directories: 0,
              });
            if (
              ['search_metadata', 'search_import_metadata'].includes(command)
            ) {
              const response = ok({
                candidates: [
                  {
                    provider:
                      q.payload.providers[0] ??
                      (command === 'search_import_metadata' ? 'kun' : 'ymgal'),
                    remote_id: q.payload.providers[0] === 'vndb' ? 'v1' : '1',
                    title: q.payload.query,
                    subtitle: 'Fixture',
                    confidence: 1,
                    cover_url:
                      command === 'search_import_metadata'
                        ? 'data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22300%22 height=%22400%22%3E%3Crect width=%22300%22 height=%22400%22 fill=%22%237b8fa8%22/%3E%3C/svg%3E'
                        : null,
                    matched_fields: ['title'],
                    explanation: '',
                    cached: false,
                    fetched_at: '',
                  },
                ],
                warnings: [],
              });
              if (mode === 'single-local')
                return new Promise((resolve) => {
                  window.finishSearch = () => resolve(response);
                });
              return response;
            }
            if (command === 'prepare_import_metadata') {
              if (mode === 'retry' && !window.failedOnce) {
                window.failedOnce = true;
                return {
                  success: false,
                  request_id: q.request_id,
                  error_code: 'NETWORK_UNAVAILABLE',
                  message: '隔离测试：请重试',
                  data: null,
                };
              }
              return new Promise((resolve) => {
                window.finishPreparation = () =>
                  resolve(
                    ok({
                      preparation_id: 'prepared',
                      title: '测试作品',
                      subtitle: null,
                      cover_path: 'covers/fixture.png',
                      provider: q.payload.provider,
                      remote_id: q.payload.remote_id,
                      translation_message: null,
                    }),
                  );
              });
            }
            if (command === 'import_prepared_game') {
              if (
                mode === 'batch-retry' &&
                q.payload.directory.endsWith('game1') &&
                !window.commitFailed
              ) {
                window.commitFailed = true;
                return {
                  success: false,
                  request_id: q.request_id,
                  error_code: 'PERMISSION_DENIED',
                  message: '隔离测试：写入失败，可重试',
                  data: null,
                };
              }
              return ok({ id: q.payload.directory });
            }
            if (command === 'backend_status')
              return ok({
                data_directory: 'fixture',
                schema_version: 2,
                portable: true,
              });
            if (command === 'list_games')
              return ok({ items: [], total: 0, page: 1, page_size: 100 });
            if (['list_collections', 'get_recommendations'].includes(command))
              return ok([]);
            if (command === 'get_home_summary') return ok({});
            if (
              [
                'cancel_metadata_search',
                'cancel_import_batch',
                'discard_import_metadata',
              ].includes(command)
            )
              return ok(true);
            throw Error(`Unexpected isolated command: ${command}`);
          },
        };
      },
      { mode },
    );
    await page.route('**/__mixed_import', (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: `<html><head><meta charset="utf-8"></head><body><div id="root"></div><script type="module">
      import {createApp, h, nextTick} from '${vue}'; import LocalImport from '/src/components/LocalImport.vue';
      import {local} from '${library}'; import '/src/style.css'; import '/src/appearance.css';
      createApp({render:()=>h(LocalImport)}).mount('#root'); await nextTick(); local.import_open=true;
    </script></body></html>`,
      }),
    );
    await page.goto(`${base}/__mixed_import`);
    if (mode.startsWith('batch')) {
      await page
        .getByRole('button', { name: '导入游戏目录 · 批量导入', exact: true })
        .click();
      const dialog = page.getByRole('dialog', {
        name: '添加本地游戏',
        exact: true,
      });
      const rows = dialog.locator('.review-card');
      await rows.nth(2).waitFor();
      await page.waitForFunction(
        () =>
          document.querySelectorAll('.review-candidate-preview').length === 2,
      );
      assert.match(
        await rows.nth(0).locator('.review-candidate-preview').textContent(),
        /Catalog/,
      );
      assert.equal(
        await rows.nth(0).locator('.review-candidate-preview img').count(),
        1,
      );
      assert(
        !(await page.evaluate(() => window.calls)).some(
          (c) => c.command === 'prepare_import_metadata',
        ),
      );

      await rows
        .nth(0)
        .getByRole('textbox', { name: '测试作品0的搜索名称' })
        .waitFor({ state: 'hidden' });
      const bounds = await rows.nth(0).evaluate((row) => {
        const cover = row
          .querySelector('.review-candidate-preview')
          .getBoundingClientRect();
        const mode = row.querySelector('.review-mode').getBoundingClientRect();
        return {
          coverRight: cover.right,
          modeLeft: mode.left,
          coverTop: cover.top,
          modeBottom: mode.bottom,
        };
      });
      assert(bounds.coverRight <= bounds.modeLeft);
      assert(bounds.coverTop < bounds.modeBottom);
      if (mode === 'batch-mixed') {
        await rows
          .nth(0)
          .getByRole('button', { name: '修改测试作品0的搜索名称' })
          .click();
        const edit = rows
          .nth(0)
          .getByRole('textbox', { name: '测试作品0的搜索名称' });
        await edit.waitFor();
        assert.equal(
          await edit.evaluate((el) => el === document.activeElement),
          true,
        );
        assert.equal(await edit.inputValue(), '测试作品0');
      }
      assert.equal(await rows.nth(2).getByRole('checkbox').isDisabled(), true);
      await rows
        .nth(1)
        .getByRole('combobox', { name: '测试作品1的导入方式' })
        .selectOption('local');
      await rows
        .nth(1)
        .getByRole('textbox', { name: '测试作品1的导入名称' })
        .fill('我填写的游戏名称');
      const start = dialog.getByRole('button', {
        name: '开始刮削',
        exact: true,
      });
      if (mode === 'batch-local') {
        await rows
          .nth(0)
          .getByRole('combobox', { name: '测试作品0的导入方式' })
          .selectOption('local');
        assert.equal(await start.isDisabled(), true);
      } else {
        await dialog
          .getByRole('button', { name: '确认导入', exact: true })
          .click();
        await dialog
          .getByRole('alert')
          .filter({ hasText: '尚未刮削' })
          .waitFor();
        await start.click();
        await page.waitForFunction(() => !!window.finishPreparation);
        assert.equal(
          await page.evaluate(
            () =>
              window.calls.filter(
                (c) => c.command === 'prepare_import_metadata',
              ).length,
          ),
          1,
        );
        await page.evaluate(() => window.finishPreparation());
        await rows
          .nth(0)
          .getByRole('status')
          .filter({ hasText: '已刮削' })
          .waitFor();
        if (mode === 'batch-switch') {
          await rows
            .nth(0)
            .getByRole('combobox', { name: '测试作品0的导入方式' })
            .selectOption('local');
          await page.waitForFunction(() =>
            window.calls.some((c) => c.command === 'discard_import_metadata'),
          );
        }
      }
      for (const [theme, width] of [
        ['light', 1180],
        ['dark', 1180],
        ['dark', 390],
      ]) {
        await page.setViewportSize({ width, height: 1000 });
        await page.evaluate((theme) => {
          document.documentElement.dataset.theme = theme;
          document.documentElement.dataset.motion = 'reduced';
        }, theme);
        assert(
          await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
        );
        if (mode === 'batch-mixed')
          await dialog.screenshot({
            path: resolve(evidence, `batch-${theme}-${width}.png`),
            animations: 'disabled',
          });
      }
      await dialog
        .getByRole('button', { name: '确认导入', exact: true })
        .click();
      if (mode === 'batch-retry') {
        await rows
          .nth(1)
          .getByRole('status')
          .filter({ hasText: '导入失败' })
          .waitFor();
        await dialog
          .getByRole('button', { name: '确认导入', exact: true })
          .click();
      }
      await dialog.waitFor({ state: 'hidden' });
      const calls = await page.evaluate(() => window.calls);
      const imports = calls.filter((c) => c.command === 'import_prepared_game');
      assert.equal(
        imports.filter((c) => c.payload.directory.endsWith('game0')).length,
        1,
      );
      assert.equal(
        imports.filter((c) => c.payload.directory.endsWith('game1')).length,
        mode === 'batch-retry' ? 2 : 1,
      );
      assert(!imports.some((c) => c.payload.directory.endsWith('game2')));
      assert.equal(
        imports.find((c) => c.payload.directory.endsWith('game1')).payload
          .title,
        '我填写的游戏名称',
      );
      assert.equal(
        imports.find((c) => c.payload.directory.endsWith('game1')).payload
          .preparation_id,
        null,
      );
      if (['batch-local', 'batch-switch'].includes(mode))
        assert(imports.every((c) => c.payload.preparation_id === null));
      else
        assert.equal(
          imports.find((c) => c.payload.directory.endsWith('game0')).payload
            .preparation_id,
          'prepared',
        );
      if (mode === 'batch-local')
        assert(
          !calls.some((c) =>
            ['search_metadata', 'prepare_import_metadata'].includes(c.command),
          ),
        );
      else
        assert(
          calls
            .filter((c) => c.command === 'prepare_import_metadata')
            .every((c) => c.payload.directory.endsWith('game0')),
        );
      await page.close();
      continue;
    }
    await page.getByRole('button', { name: /导入单个游戏/ }).click();
    const dialog = page.getByRole('dialog', {
      name: '导入单个游戏',
      exact: true,
    });
    const selector = dialog.getByRole('combobox', { name: '选择刮削源' });
    if (mode === 'single-local') {
      await page.waitForFunction(() => !!window.finishSearch);
      const localMode = dialog.getByRole('button', {
        name: '不刮削直接导入',
        exact: true,
      });
      await localMode.click();
      const name = dialog.getByRole('textbox', { name: '直接导入游戏名称' });
      await name.waitFor();
      const confirm = dialog.getByRole('button', {
        name: '确认直接导入',
        exact: true,
      });
      await name.fill('');
      assert.equal(await confirm.isDisabled(), true);
      await name.fill('我亲自填写的名称');
      await confirm.click();
      await dialog.getByRole('alert').filter({ hasText: '启动入口' }).waitFor();
      await dialog
        .locator('.single-launch select')
        .selectOption('C:/fixture/game.exe');
      await page.evaluate(() => window.finishSearch());
      assert.equal(await dialog.locator('.single-candidate').count(), 0);
      for (const [theme, width] of [
        ['light', 1180],
        ['dark', 1180],
        ['dark', 390],
      ]) {
        await page.setViewportSize({ width, height: 900 });
        await page.evaluate((theme) => {
          document.documentElement.dataset.theme = theme;
          document.documentElement.dataset.motion = 'reduced';
        }, theme);
        assert(
          await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
        );
        const positions = await dialog.evaluate((el) => {
          const mode = el
            .querySelector('.import-mode-switch')
            .getBoundingClientRect();
          const fields = el
            .querySelector('.single-local-fields')
            .getBoundingClientRect();
          const footer = el.querySelector('footer').getBoundingClientRect();
          const primary = el
            .querySelector('footer .primary-button')
            .getBoundingClientRect();
          return {
            mode: mode.top,
            fields: fields.top,
            footerRight: footer.right,
            buttonRight: primary.right,
          };
        });
        assert(positions.mode < positions.fields);
        assert(Math.abs(positions.footerRight - positions.buttonRight) < 2);
        await dialog.screenshot({
          path: resolve(evidence, `direct-${theme}-${width}.png`),
          animations: 'disabled',
        });
      }
      await confirm.click();
      await dialog.waitFor({ state: 'hidden' });
      const calls = await page.evaluate(() => window.calls);
      assert(!calls.some((c) => c.command === 'prepare_import_metadata'));
      assert(calls.some((c) => c.command === 'cancel_metadata_search'));
      const imports = calls.filter((c) => c.command === 'import_prepared_game');
      assert.equal(imports.length, 1);
      assert.equal(imports[0].payload.title, '我亲自填写的名称');
      assert.equal(imports[0].payload.preparation_id, null);
      assert.equal(imports[0].payload.executable_path, 'C:/fixture/game.exe');
      await page.close();
      continue;
    }
    await dialog.locator('.single-candidate').first().waitFor();
    assert.match(await selector.textContent(), /Mixed · 源/);
    if (mode === 'single-source') {
      await selector.click();
      await dialog.getByRole('option', { name: 'VNDB', exact: true }).click();
      await page.waitForFunction(
        () =>
          window.calls.findLast((c) =>
            ['search_metadata', 'search_import_metadata'].includes(c.command),
          )?.payload.providers[0] === 'vndb',
      );
      await dialog.locator('.single-candidate').first().waitFor();
    }
    await dialog.locator('.single-candidate').first().click();
    assert.equal(
      await page.evaluate(
        () =>
          window.calls.filter((c) => c.command === 'prepare_import_metadata')
            .length,
      ),
      0,
    );
    const confirm = () =>
      mode === 'mixed-double'
        ? dialog.locator('.single-candidate').first().dblclick()
        : dialog
            .getByRole('button', { name: '确认刮削并导入', exact: true })
            .click();
    await confirm();
    await dialog.getByRole('alert').filter({ hasText: '启动入口' }).waitFor();
    assert.equal(
      await page.evaluate(
        () =>
          window.calls.filter((c) => c.command === 'prepare_import_metadata')
            .length,
      ),
      0,
    );
    await dialog
      .locator('.single-launch select')
      .selectOption('C:/fixture/game.exe');
    await confirm();
    if (mode === 'retry') {
      await dialog.getByRole('alert').filter({ hasText: '请重试' }).waitFor();
      assert.equal(
        await page.evaluate(
          () =>
            window.calls.filter((c) => c.command === 'import_prepared_game')
              .length,
        ),
        0,
      );
      await confirm();
    }
    await page.waitForFunction(() => !!window.finishPreparation);
    const preparation = await page.evaluate(
      () =>
        window.calls.findLast((c) => c.command === 'prepare_import_metadata')
          .payload,
    );
    assert.equal(preparation.single_source, mode === 'single-source');
    assert.equal(
      preparation.provider,
      mode === 'single-source' ? 'vndb' : 'kun',
    );
    assert.equal(preparation.manual, true);
    await dialog.locator('.single-candidate').first().dispatchEvent('dblclick');
    assert.equal(
      await page.evaluate(
        () =>
          window.calls.filter((c) => c.command === 'prepare_import_metadata')
            .length,
      ),
      mode === 'retry' ? 2 : 1,
    );
    await page.evaluate(() => window.finishPreparation());
    await dialog.waitFor({ state: 'hidden' });
    assert.equal(
      await page.evaluate(
        () =>
          window.calls.filter((c) => c.command === 'import_prepared_game')
            .length,
      ),
      1,
    );
    assert.equal(
      await page.evaluate(
        () =>
          window.calls.filter((c) => c.command === 'save_metadata_sources')
            .length,
      ),
      0,
    );
    await page.close();
  }
  const page = await browser.newPage();
  page.on('pageerror', (error) => errors.push(error.message));
  const source = await (
    await page.request.get(`${base}/src/components/MetadataSourceCards.vue`)
  ).text();
  const vue = source.match(
    /from ["'](\/node_modules\/\.vite\/deps\/vue\.js[^"']*)["']/,
  )?.[1];
  assert(vue);
  await page.route('**/__source_cards', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<html><head><meta charset="utf-8"></head><body><main class="workspace-card" style="margin:24px"><div id="root"></div></main><script type="module">
    import {createApp, h} from '${vue}'; import Cards from '/src/components/MetadataSourceCards.vue';
    import '/src/style.css'; import '/src/appearance.css'; import '/src/detail-workspace.css';
    const field=(provider,name,value,id='1')=>({provider,remote_id:id,field:name,value:JSON.stringify(value),fetched_at:'2026-10-17T08:00:00Z',cached:false,manually_edited:false});
    const title=field('ymgal','title_ja','测试作品'), desc=field('vndb','description','VNDB 简介'), cover=field('vndb','cover_path','covers/fixture.png');
    const game={metadata:[title,field('ymgal','title_zh','月幕中文名'),field('ymgal','description','月幕简介'),field('ymgal','cover_url','https://cdn.example/cover.webp'),field('ymgal','characters',JSON.stringify([{name:'角色'}])),desc,cover,field('vndb','staff',JSON.stringify([{name:'原画'}]))],metadata_origins:{title_ja:title,title_zh:field('ymgal','title_zh','月幕中文名'),description:desc,cover}};
    createApp({render:()=>h(Cards,{game})}).mount('#root');
  </script></body></html>`,
    }),
  );
  await page.goto(`${base}/__source_cards`);
  const month = page.getByRole('article', {
    name: '月幕 Galgame 已获取资料',
    exact: true,
  });
  const vndb = page.getByRole('article', {
    name: 'VNDB 已获取资料',
    exact: true,
  });
  await month.waitFor();
  assert.equal(await month.locator('.source-field').count(), 4);
  assert.equal(await month.locator('.source-field.is-adopted').count(), 1);
  assert.equal(await vndb.locator('.source-field.is-adopted').count(), 2);
  await month.getByText('封面链接', { exact: true }).waitFor();
  for (const [theme, width] of [
    ['light', 1180],
    ['dark', 1180],
    ['dark', 390],
  ]) {
    await page.setViewportSize({ width, height: 900 });
    await page.evaluate((theme) => {
      document.documentElement.dataset.theme = theme;
    }, theme);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    assert(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth + 1,
      ),
    );
    await page.screenshot({
      path: resolve(evidence, `sources-${theme}-${width}.png`),
      fullPage: true,
      animations: 'disabled',
    });
  }
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  const transition = await month.evaluate((element) => {
    document.documentElement.dataset.motion = 'reduced';
    element.classList.add('source-card-enter-active');
    const value = getComputedStyle(element).transitionProperty;
    element.classList.remove('source-card-enter-active');
    return value;
  });
  assert.equal(transition, 'none');
  assert.deepEqual(errors, []);
  console.log(
    'Mixed and direct import: confirm, double-click, explicit source, local entry, mixed batch, cached-preparation discard, partial retry, responsive layout and source cards passed.',
  );
  console.log(`Evidence: ${evidence}`);
} finally {
  await browser.close();
}
