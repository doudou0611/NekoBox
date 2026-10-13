// Isolated UI adapter: never accesses real backup files, database or WebDAV.
import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const evidence = resolve('.tools/library-export-evidence');
mkdirSync(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  const page = await browser.newPage({
    viewport: { width: 1200, height: 1000 },
  });
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.addInitScript(() => {
    window.isTauri = true;
    window.requests = [];
    window.failDelete = false;
    window.blockDelete = false;
    window.backupState = {
      running: false,
      pending_restore: false,
      phase: 'idle',
      message: '',
      last_backup: null,
      cloud_status: '',
      last_upload_at: null,
    };
    window.backups = [1, 2].map((n) => ({
      backup_id: `fixture-${n}`,
      path: `/fixture/backup-${n}.gmbak`,
      created_at: `2026-10-04T04:29:5${n}+08:00`,
      reason: 'manual',
      size_bytes: 1024,
      sha256: 'a'.repeat(64),
      categories: ['metadata'],
      encrypted: n === 2,
    }));
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args) => {
        const { request } = args;
        window.requests.push({ command, payload: request.payload });
        let data;
        if (command === 'get_cloud_save_root') data = '/fixture/sync';
        else if (command === 'get_backup_settings')
          data = {
            categories: ['metadata'],
            directory: '/fixture',
            automatic: false,
            on_startup: false,
            on_game_exit: false,
            interval_minutes: 0,
            retention: 10,
            upload_local: false,
            webdav_url: '',
            webdav_directory: '',
            webdav_username: '',
            has_backup_password: false,
            has_webdav_password: false,
          };
        else if (command === 'database_transfer_status')
          data = { pending_restart: false, last_import_error: null };
        else if (command === 'save_backup_settings')
          data = { ...request.payload, has_webdav_password: false };
        else if (command === 'create_application_backup') {
          data = {
            ...window.backups[0],
            backup_id: 'new',
            path: '/fixture/new.gmbak',
            categories: [
              'metadata',
              'covers',
              'playtime',
              'groups',
              'personal',
              'settings',
              'screenshots',
            ],
            encrypted: false,
          };
          window.backups.unshift(data);
        } else if (command === 'list_application_backups')
          data = window.backups;
        else if (command === 'get_application_backup_status')
          data = window.backupState;
        else if (command === 'preview_application_restore')
          data = {
            preview_id: 'fixture-preview',
            confirmation_token: 'fixture-token',
            created_at: window.backups[0].created_at,
            categories: ['metadata'],
            game_count: 1,
            attachment_count: 0,
            size_bytes: 1024,
            save_paths: {},
          };
        else if (command === 'delete_application_backup') {
          if (window.blockDelete)
            await new Promise((done) => {
              window.finishDelete = done;
            });
          if (window.failDelete)
            return {
              success: false,
              error_code: 'PERMISSION_DENIED',
              request_id: request.request_id,
              message: '备份文件被占用，未删除。',
              data: null,
            };
          window.backups = window.backups.filter(
            (v) => v.path !== request.payload.path,
          );
          data = {
            trash_path: `/fixture/.trash/deleted/${request.payload.backup_id}.gmbak`,
          };
        } else throw Error(`Unexpected fixture command: ${command}`);
        return {
          success: true,
          request_id: request.request_id,
          error_code: null,
          message: 'fixture',
          data: structuredClone(data),
        };
      },
    };
  });
  await page.route('**/__backup_delete_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<html data-theme="light"><head><meta charset="utf-8"></head><body><main id="test-root"></main><script type="module">
    import { createApp, h } from '/node_modules/.vite/deps/vue.js';
    import Panel from '/src/components/ApplicationBackup.vue';
    import Feedback from '/src/components/preview/PreviewFeedback.vue';
    import '/src/style.css'; import '/src/appearance.css'; import '/src/settings.css';
    createApp({ render: () => h('div', { class: 'settings-v1', style: 'padding: 24px; max-width: 1100px; margin: auto' }, [h(Panel), h(Feedback)]) }).mount('#test-root');
    </script></body></html>`,
    }),
  );
  await page.goto(`${base}/__backup_delete_test`);
  const workspace = page.locator('.export-workspace');
  await page.getByRole('button', { name: '导出游戏库', exact: true }).waitFor();
  assert.equal(
    await page.locator('.export-scope, .export-scope-item').count(),
    0,
  );
  assert.equal(await workspace.getByRole('checkbox').count(), 0);
  assert.equal(
    await page.getByText('备份 / 恢复密码', { exact: true }).count(),
    0,
  );
  assert.equal(
    await page.getByRole('button', { name: '导出数据库', exact: true }).count(),
    0,
  );
  await workspace.screenshot({
    animations: 'disabled',
    path: resolve(evidence, 'export-light.png'),
  });
  await page.getByRole('button', { name: '导出游戏库', exact: true }).click();
  await page
    .getByText('导出已保存：/fixture/new.gmbak', { exact: true })
    .waitFor();
  const request = await page.evaluate(() =>
    window.requests.find((r) => r.command === 'create_application_backup'),
  );
  assert.deepEqual(request.payload, { directory: '/fixture' });
  await page.waitForFunction(
    () =>
      document.querySelectorAll(
        '.settings-backup-history .settings-backup-item',
      ).length === 3,
  );
  await page
    .locator('.settings-backup-history .settings-backup-item')
    .first()
    .getByRole('button', { name: '恢复预览', exact: true })
    .click();
  await page.getByRole('button', { name: '关闭预览', exact: true }).waitFor();
  await page.getByRole('button', { name: '关闭预览', exact: true }).click();
  await page.getByText('导入旧版数据库快照', { exact: true }).click();
  await page.getByRole('button', { name: '导入数据库', exact: true }).waitFor();
  await page.getByText('导入旧版数据库快照', { exact: true }).click();
  await page.getByRole('checkbox', { name: '启用自动导出' }).click();
  await page.getByText('自动包最多保留', { exact: false }).waitFor();
  const destination = page.getByRole('combobox', { name: '自动导出保存到' });
  await page
    .getByRole('checkbox', { name: '每次打开软件', exact: true })
    .check();

  await destination.selectOption('sync_drive');
  await page.getByText('/fixture/sync/Backup', { exact: true }).waitFor();
  await page.getByRole('region', { name: '自动导出' }).screenshot({
    animations: 'disabled',
    path: resolve(evidence, 'automatic-sync.png'),
  });
  await page.getByRole('button', { name: '保存导出设置', exact: true }).click();
  await page
    .getByRole('dialog')
    .getByRole('button', { name: '保存并启用', exact: true })
    .click();
  await page.waitForFunction(() =>
    window.requests.some((r) => r.command === 'save_backup_settings'),
  );
  const saved = await page.evaluate(
    () =>
      window.requests.find((r) => r.command === 'save_backup_settings').payload,
  );
  assert.equal(saved.automatic_destination, 'sync_drive');
  assert.equal(saved.upload_local, false);

  assert.equal(
    await page.getByRole('region', { name: 'WebDAV 云备份' }).count(),
    0,
  );
  await destination.selectOption('webdav');
  await page.getByRole('region', { name: 'WebDAV 云备份' }).waitFor();
  await page.getByRole('region', { name: 'WebDAV 云备份' }).screenshot({
    animations: 'disabled',
    path: resolve(evidence, 'automatic-webdav.png'),
  });

  await destination.selectOption('local');
  await page.getByRole('button', { name: '选择文件夹', exact: true }).waitFor();
  await page
    .getByRole('region', { name: 'WebDAV 云备份' })
    .waitFor({ state: 'hidden' });
  // At normal desktop width the directory button and export action share a baseline.
  const chooseBox = await page
    .getByRole('button', { name: '选择目录', exact: true })
    .boundingBox();
  const exportBox = await page
    .getByRole('button', { name: '导出游戏库', exact: true })
    .boundingBox();
  assert(
    Math.abs(chooseBox.y + chooseBox.height - exportBox.y - exportBox.height) <
      2,
  );

  await page.evaluate(() => (document.documentElement.dataset.theme = 'dark'));
  await workspace.screenshot({
    animations: 'disabled',
    path: resolve(evidence, 'export-dark.png'),
  });
  await page.setViewportSize({ width: 390, height: 900 });
  await workspace.scrollIntoViewIfNeeded();
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth > innerWidth,
    ),
    false,
  );
  await workspace.screenshot({
    animations: 'disabled',
    path: resolve(evidence, 'export-narrow.png'),
  });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  assert.equal(
    await page
      .locator('.export-hero')
      .first()
      .evaluate((el) => getComputedStyle(el).animationName),
    'none',
  );
  await page.evaluate(() => {
    window.backupState.running = true;
  });
  await page.waitForFunction(
    () =>
      [...document.querySelectorAll('button')].find((el) =>
        el.textContent.includes('正在处理'),
      )?.disabled,
  );
  assert.deepEqual(errors, []);
  writeFileSync(
    resolve(evidence, 'result.json'),
    JSON.stringify(
      {
        passed: true,
        errors,
        cases: [
          'fixed scope and no password',
          'single export entry',
          'export history and restore preview',
          'legacy import',
          'automatic settings',
          'light dark narrow layout',
          'reduced motion',
          'busy controls',
        ],
      },
      null,
      2,
    ),
  );
  console.log(`固定导出界面回归通过：${evidence}`);
} finally {
  await browser.close();
}
