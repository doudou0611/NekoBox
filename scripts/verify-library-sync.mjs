// Isolated UI verification: no real cloud credentials or network requests.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';

const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));

const evidence = resolve('.tools/library-sync-evidence');
await mkdir(evidence, { recursive: true });

const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});

try {
  const page = await browser.newPage({
    viewport: { width: 1280, height: 1100 },
  });
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));

  await page.addInitScript(() => {
    window.isTauri = true;
    window.requests = [];
    window.hasSecret = true;
    window.syncStatus = {
      running: false,
      phase: 'idle',
      last_sync_at: null,
      last_error: null,
      last_error_code: null,
      devices: 2,
      report: null,
    };
    window.syncConfig = {
      enabled: false,
      automatic: true,
      interval_minutes: 15,
      device_name: '书房电脑',
      storage: {
        provider: 's3',
        endpoint: 'https://s3.example.test',
        bucket: 'nekobox-old',
        region: 'ap-east-1',
        prefix: 'nekobox-sync',
        access_key_id: 'FIXTURE_ACCESS_KEY',
        username: '',
        path_style: false,
      },
    };
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args = {}) => {
        const request = args.request;
        const payload = request?.payload;
        window.requests.push({ command, payload });
        const view = () => ({
          config: structuredClone(window.syncConfig),
          has_secret: window.hasSecret,
          device_id: 'fixture-device',
        });
        let data;
        if (command === 'list_detached_installations') {
          data =
            location.search === '?pending'
              ? ['a', 'b'].map((id) => ({
                  id,
                  title: '待恢复 ' + id,
                  path: 'C:/fixture/' + id,
                  folder_name: id,
                }))
              : [];
        } else if (command === 'restore_detached_installation') {
          data = payload.game_id ?? 'new-game';
        } else if (command === 'list_games') data = { items: [], total: 0 };
        else if (
          command === 'list_collections' ||
          command === 'get_recommendations'
        )
          data = [];
        else if (command === 'get_home_summary' || command === 'backend_status')
          data = {};
        else if (command === 'get_cloud_sync_config') data = view();
        else if (command === 'save_cloud_sync_config') {
          window.syncConfig = structuredClone(payload.config);
          if (payload.secret !== null) window.hasSecret = true;
          data = view();
        } else if (command === 'test_cloud_sync') data = true;
        else if (command === 'sync_library') {
          window.syncStatus = {
            running: false,
            phase: 'idle',
            last_sync_at: '2026-10-28T03:20:00.000Z',
            last_error: null,
            last_error_code: null,
            devices: 2,
            report: {
              games: 42,
              sessions: 87,
              collections: 5,
              records: 126,
              conflicts: 1,
              uploaded: 3,
              downloaded: 2,
              deferred: 0,
              snapshot_bytes: 4096,
              published: true,
              phase: 'published',
              synced_at: '2026-10-28T03:20:00.000Z',
            },
          };
          data = structuredClone(window.syncStatus.report);
        } else if (command === 'get_cloud_sync_status')
          data = structuredClone(window.syncStatus);
        else if (command === 'disconnect_cloud_sync') {
          window.syncConfig.enabled = false;
          window.hasSecret = false;
          data = true;
        } else throw new Error(`Unexpected isolated command: ${command}`);
        return {
          success: true,
          error_code: null,
          message: 'isolated fixture',
          request_id: request.request_id,
          data: structuredClone(data),
        };
      },
    };
  });

  await page.route('**/__library_sync_test*', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<html data-theme="light" data-motion="reduced"><head><meta charset="utf-8"></head><body><main id="fixture"></main><script type="module">
        import { createApp, h } from '/node_modules/.vite/deps/vue.js';
        import Settings from '/src/components/settings/LibrarySyncSettings.vue';
        import Feedback from '/src/components/preview/PreviewFeedback.vue';
        import '/src/style.css';
        import '/src/appearance.css';
        import '/src/settings.css';
        createApp({
          render: () =>
            h(
              'div',
              {
                class: 'settings-v1',
                style: 'max-width:1200px;margin:auto;padding:24px;box-sizing:border-box',
              },
              [h(Settings), h(Feedback)],
            ),
        }).mount('#fixture');
      </script></body></html>`,
    }),
  );

  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto(`${base}/__library_sync_test`);
  await page.getByRole('button', { name: /跨设备游戏库同步/ }).click();

  const workspace = page.getByLabel('跨设备游戏库同步设置');
  assert.deepEqual(
    await page.evaluate(() =>
      window.requests.map(({ command }) => command).sort(),
    ),
    [
      'get_cloud_sync_config',
      'get_cloud_sync_status',
      'list_detached_installations',
    ],
  );
  assert.equal(await page.getByLabel('待关联的本地安装').count(), 0);
  await page
    .waitForFunction(
      () => {
        const button = [...document.querySelectorAll('button')].find(
          (element) => element.textContent?.trim() === '测试已保存连接',
        );
        return button instanceof HTMLButtonElement && !button.disabled;
      },
      null,
      { timeout: 3_000 },
    )
    .catch(async (cause) => {
      console.error(
        await page.evaluate(() => ({
          dirty: document.querySelector('.sync-dirty-note')?.textContent,
          actionError: document.querySelector('.sync-message.is-error')
            ?.textContent,
          inputs: [...document.querySelectorAll('input')].map((input) => ({
            label: input.closest('label')?.textContent?.trim(),
            value: input.value,
            checked: input.checked,
          })),
        })),
      );
      console.error({ pageErrors: errors });
      throw cause;
    });
  assert.equal(
    await workspace
      .getByRole('button', { name: '测试已保存连接', exact: true })
      .isEnabled(),
    true,
  );

  await workspace
    .getByRole('textbox', { name: '存储桶', exact: true })
    .fill('unsaved-draft');
  assert.equal(
    await workspace
      .getByRole('button', { name: '测试已保存连接', exact: true })
      .isDisabled(),
    true,
  );
  await workspace
    .getByText(
      '当前表单有未保存修改。请先保存；连接测试始终针对已保存的配置，避免对草稿产生虚假成功提示。',
      { exact: true },
    )
    .waitFor();

  const r2 = workspace
    .locator('.sync-provider-card')
    .filter({ hasText: 'Cloudflare R2' });
  await r2.locator('input').focus();
  await page.keyboard.press('Space');
  assert.equal(await r2.locator('input').isChecked(), true);
  await workspace
    .getByLabel('R2 Endpoint')
    .fill('https://account-id.r2.cloudflarestorage.com');
  await workspace
    .getByRole('textbox', { name: '存储桶', exact: true })
    .fill('nekobox-sync');
  await workspace.getByLabel('云端目录前缀').fill('nekobox-sync/desktop');
  await workspace.getByLabel('Access Key ID').fill('R2_FIXTURE_KEY');
  await workspace.getByLabel('Secret Access Key').fill('r2-fixture-secret');
  await workspace.getByLabel('启用跨设备同步').check();

  const scope = workspace.locator('.sync-scope');
  assert((await scope.textContent()).includes('封面与自定义背景原图'));
  assert((await scope.textContent()).includes('字体名称与选择'));
  assert((await scope.textContent()).includes('安装路径'));
  assert(
    (await scope.textContent()).includes(
      '游戏存档文件仍使用下方现有的同步盘存档功能',
    ),
  );

  await workspace
    .getByRole('button', { name: '保存并立即同步', exact: true })
    .click();
  await workspace.getByText('配置已保存并同步', { exact: false }).waitFor();
  await workspace.getByText('同步就绪', { exact: true }).waitFor();
  const lastSyncBeforePartial = await workspace
    .locator('.sync-metrics > div')
    .first()
    .locator('strong')
    .textContent();
  await page.evaluate(async () => {
    window.syncStatus.report = {
      ...window.syncStatus.report,
      published: false,
      phase: 'merged',
      deferred: 7,
      synced_at: '2026-10-28T03:22:00.000Z',
    };
    const store = await import('/src/stores/cloudSync.ts');
    await store.refreshCloudSyncStatus();
  });
  await workspace.getByText('等待继续同步', { exact: true }).waitFor();
  await workspace.getByText('同步尚未发布', { exact: false }).waitFor();
  assert.equal(
    await workspace
      .locator('.sync-metrics > div')
      .first()
      .locator('strong')
      .textContent(),
    lastSyncBeforePartial,
  );
  await page.evaluate(async () => {
    window.syncStatus.report = {
      ...window.syncStatus.report,
      published: true,
      phase: 'published',
      deferred: 0,
    };
    const store = await import('/src/stores/cloudSync.ts');
    await store.refreshCloudSyncStatus();
  });
  await workspace.getByText('同步就绪', { exact: true }).waitFor();

  await page.evaluate(async () => {
    window.syncStatus.report = {
      ...window.syncStatus.report,
      complete: false,
      phase: 'partial',
      failures: [
        {
          object: `cover-${'f'.repeat(64)}.png`,
          direction: 'upload',
          size_bytes: 17 * 1024 * 1024,
          code: 'permission_denied',
          reason: '云同步服务认证失败，请检查账号和权限。',
        },
      ],
      missing_fonts: [{ id: 'a'.repeat(64), name: '缺失的测试字体' }],
    };
    const store = await import('/src/stores/cloudSync.ts');
    await store.refreshCloudSyncStatus();
  });
  await workspace.getByText('同步部分完成', { exact: true }).waitFor();
  await workspace.getByText('缺失的测试字体', { exact: false }).waitFor();
  await workspace.getByText('17.0 MiB', { exact: false }).waitFor();
  await workspace.screenshot({
    path: resolve(evidence, 'library-sync-partial.png'),
    animations: 'disabled',
  });
  const beforePartialViewport = page.viewportSize();
  await page.setViewportSize({ width: 560, height: 1000 });
  assert(
    (await workspace.evaluate(
      (element) => element.scrollWidth - element.clientWidth,
    )) <= 1,
    'partial report must wrap long object names in a narrow window',
  );
  await workspace.screenshot({
    path: resolve(evidence, 'library-sync-partial-560.png'),
    animations: 'disabled',
  });
  await page.setViewportSize(beforePartialViewport);
  assert.equal(
    await workspace.getByRole('button', { name: '重试失败文件' }).isEnabled(),
    true,
  );
  await workspace.getByRole('button', { name: '重试失败文件' }).click();
  await workspace.getByText('同步就绪', { exact: true }).waitFor();

  const requests = await page.evaluate(() => window.requests);
  const saveIndex = requests.findIndex(
    (request) => request.command === 'save_cloud_sync_config',
  );
  const syncIndex = requests.findIndex(
    (request) => request.command === 'sync_library',
  );
  assert(saveIndex >= 0 && syncIndex > saveIndex);
  const saved = requests[saveIndex].payload;
  assert.equal(saved.config.storage.provider, 'r2');
  assert.equal(saved.config.storage.region, 'auto');
  assert.equal(saved.config.storage.path_style, true);
  assert.equal(saved.config.enabled, true);
  assert.equal(saved.secret, 'r2-fixture-secret');
  assert.equal(JSON.stringify(saved).includes('FIXTURE_ACCESS_KEY'), false);

  const savedSecret = workspace.getByLabel('Secret Access Key');
  await savedSecret.fill('replacement-secret');
  await page.waitForFunction(() => {
    const button = [...document.querySelectorAll('button')].find(
      (element) => element.textContent?.trim() === '测试已保存连接',
    );
    return button instanceof HTMLButtonElement && button.disabled;
  });
  assert.equal(
    await workspace
      .getByRole('button', { name: '测试已保存连接', exact: true })
      .isDisabled(),
    true,
  );
  await savedSecret.fill('');

  await workspace
    .getByRole('button', { name: '测试已保存连接', exact: true })
    .click();
  await workspace
    .getByText('连接测试通过：快照探测对象与封面对象均可写入、读取和清理。', {
      exact: true,
    })
    .waitFor();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter(
          (request) => request.command === 'test_cloud_sync',
        ).length,
    ),
    1,
  );

  await workspace
    .getByRole('button', { name: '立即同步', exact: true })
    .click();
  await workspace
    .getByText('同步完成：42 部作品、87 条游玩记录、5 个分组已检查', {
      exact: false,
    })
    .waitFor();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((request) => request.command === 'sync_library')
          .length,
    ),
    3,
  );

  const interval = workspace.getByLabel('自动同步间隔（分钟）');
  assert.equal(await interval.getAttribute('min'), '1');
  assert.equal(await interval.getAttribute('max'), '1440');
  assert.equal(
    await workspace
      .locator('.sync-provider-card')
      .first()
      .evaluate((element) => getComputedStyle(element).transitionDuration),
    '0s',
  );

  await page.evaluate(() => {
    document
      .querySelectorAll('button[aria-label="关闭提示"]')
      .forEach((button) => button.click());
  });
  for (const width of [1280, 760, 420]) {
    await page.setViewportSize({ width, height: 1100 });
    const overflow = await workspace.evaluate(
      (element) => element.scrollWidth - element.clientWidth,
    );
    assert(overflow <= 1, `${width}px: sync workspace overflow ${overflow}`);
    await workspace.screenshot({
      path: resolve(evidence, `library-sync-${width}.png`),
      animations: 'disabled',
    });
  }

  await page.setViewportSize({ width: 1280, height: 1100 });
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.evaluate(() => {
    document.documentElement.dataset.theme = 'dark';
    document.documentElement.dataset.motion = 'full';
  });
  await workspace
    .locator('.sync-provider-card')
    .filter({ hasText: 'Amazon S3' })
    .click();
  await page.waitForFunction(() => {
    const field = [...document.querySelectorAll('label')].find((label) =>
      label.textContent?.includes('S3 Endpoint'),
    );
    const input = field?.querySelector('input');
    return (
      input instanceof HTMLInputElement &&
      !input.disabled &&
      !document.querySelector('.sync-fields-enter-active') &&
      !document.querySelector('.sync-fields-leave-active')
    );
  });
  assert.equal(await workspace.getByLabel('S3 Endpoint').isEditable(), true);
  assert.notEqual(
    await workspace
      .locator('.sync-provider-card')
      .first()
      .evaluate((element) => getComputedStyle(element).transitionDuration),
    '0s',
  );
  const darkOverflow = await workspace.evaluate(
    (element) => element.scrollWidth - element.clientWidth,
  );
  assert(darkOverflow <= 1, `1280px dark: overflow ${darkOverflow}`);
  await workspace.screenshot({
    path: resolve(evidence, 'library-sync-dark-1280.png'),
    animations: 'disabled',
  });

  const completion = await page.evaluate(async () => {
    const store = await import('/src/stores/cloudSync.ts');
    await store.refreshCloudSyncStatus();
    let calls = 0;
    await store.startCloudSyncMonitoring(() => {
      calls += 1;
    });
    await store.refreshCloudSyncStatus();
    const initial = calls;
    window.syncStatus.report = {
      ...window.syncStatus.report,
      synced_at: '2026-10-28T03:21:00.000Z',
    };
    await store.refreshCloudSyncStatus();
    const afterNewReport = calls;
    await store.refreshCloudSyncStatus();
    const afterDuplicate = calls;
    store.stopCloudSyncMonitoring();
    return { initial, afterNewReport, afterDuplicate };
  });
  assert(completion.afterNewReport > completion.initial);
  assert.equal(completion.afterDuplicate, completion.afterNewReport);

  await page.evaluate(async () => {
    window.syncStatus.running = true;
    window.syncStatus.phase = 'internal_phase_42';
    const store = await import('/src/stores/cloudSync.ts');
    await store.refreshCloudSyncStatus();
  });
  await workspace.getByText('正在同步', { exact: true }).waitFor();
  assert.equal(
    await workspace.getByText('internal_phase_42', { exact: true }).count(),
    0,
  );
  assert.equal(
    await workspace
      .getByRole('button', { name: '保存并立即同步', exact: true })
      .isDisabled(),
    true,
  );
  assert.equal(
    await workspace
      .locator('.sync-provider-card')
      .first()
      .locator('input')
      .isDisabled(),
    true,
  );
  await page.evaluate(async () => {
    const store = await import('/src/stores/cloudSync.ts');
    store.cloudSyncState.syncing = true;
    await store.startCloudSyncMonitoring(() => {});
    window.syncStatus.phase = 'transferring';
    window.syncStatus.progress = {
      completed: 129,
      total: 130,
      remaining: 1,
      batch: 3,
      failed: 1,
      current_object: `cover-${'b'.repeat(64)}.png`,
    };
  });
  await workspace
    .getByText('第 3 批', { exact: false })
    .waitFor({ timeout: 8000 });
  assert.equal(
    await workspace
      .getByRole('progressbar', { name: '同步进度' })
      .getAttribute('value'),
    '129',
  );
  await workspace.screenshot({
    path: resolve(evidence, 'library-sync-progress.png'),
    animations: 'disabled',
  });
  await page.evaluate(async () => {
    window.syncStatus.running = false;
    window.syncStatus.phase = 'idle';
    const store = await import('/src/stores/cloudSync.ts');
    store.cloudSyncState.syncing = false;
    store.stopCloudSyncMonitoring();
    await store.refreshCloudSyncStatus();
  });

  await workspace
    .getByRole('button', { name: '停用并清除凭据', exact: true })
    .click();
  const dialog = page.getByRole('dialog', { name: '停用跨设备同步？' });
  await dialog.waitFor();
  await dialog
    .getByRole('button', { name: '停用并清除凭据', exact: true })
    .click();
  await workspace.getByText('同步已关闭', { exact: true }).waitFor();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter(
          (request) => request.command === 'disconnect_cloud_sync',
        ).length,
    ),
    1,
  );

  // Offline recovery from old libraries must never require account login.
  await page.goto(`${base}/__library_sync_test?pending`);
  await page.getByRole('button', { name: /跨设备游戏库同步/ }).click();
  await page.evaluate(async () => {
    const { local } = await import('/src/stores/library.ts');
    local.records = { existing: { id: 'existing', title: '已有作品' } };
  });
  const pending = page.getByLabel('待关联的本地安装');
  await pending.waitFor();
  const link = pending.getByRole('button', { name: '重新关联' }).first();
  assert(await link.isDisabled());
  await pending.getByRole('combobox').first().selectOption('existing');
  await link.click();
  await pending
    .getByText('待恢复 a', { exact: true })
    .waitFor({ state: 'detached' });
  await pending.getByRole('button', { name: '作为独立作品导入' }).click();
  await pending.waitFor({ state: 'detached' });
  assert.deepEqual(
    await page.evaluate(() =>
      window.requests
        .filter(({ command }) => command === 'restore_detached_installation')
        .map(({ payload }) => payload),
    ),
    [
      { installation_id: 'a', game_id: 'existing' },
      { installation_id: 'b', game_id: null },
    ],
  );

  assert.deepEqual(errors, []);
  console.log(
    'Library sync UI verified: providers, saved-only connection test, save/manual sync, partial failures with file size and retry, missing-font recovery notice, live progress while manual sync is pending, completion deduplication, running-state lock, responsive light/dark layout, and credential-clearing disconnect.',
  );
} finally {
  await browser.close();
}
