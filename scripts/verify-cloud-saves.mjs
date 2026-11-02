// Isolated UI transport; never touches real saves, credentials, or sync folders.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const folder = '.tools/cloud-save-evidence';
await mkdir(folder, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const page = await browser.newPage({ viewport: { width: 1440, height: 1050 } });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
try {
  const text = await (
    await page.request.get(`${base}/src/components/CloudSavePanel.vue`)
  ).text();
  const vue = text.match(
    /from "([^"]*\/node_modules\/\.vite\/deps\/vue\.js[^"]*)"/,
  )?.[1];
  assert(vue);
  await page.addInitScript(() => {
    window.isTauri = true;
    window.cloudRoot = '';
    window.cloudBinding = null;
    window.cloudConflict = false;
    window.failCloud = false;
    window.requests = [];
    window.cloudManaged = 0;
    window.legacyCopies = [
      {
        recovery_id: 'old-1',
        source_path: 'D:/OneDrive/GameSaves/.nekobox-cloud-stage-old-1',
        file_count: 3,
        size_bytes: 4096,
      },
      {
        recovery_id: 'old-2',
        source_path: 'D:/OneDrive/GameSaves/.nekobox-sync-original-old-2',
        file_count: 5,
        size_bytes: 8192,
      },
    ];
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args = {}) => {
        if (command === 'plugin:dialog|open') {
          window.requests.push({ command });
          return 'D:/OneDrive/GameSaves';
        }
        const request = args.request;
        if (!request) return 1;
        const q = request.payload;
        window.requests.push({ command, payload: q });
        let data;
        const status = () => ({
          root: window.cloudRoot || null,
          binding: window.cloudBinding,
          available: !!window.cloudBinding,
        });
        if (command === 'list_cloud_recovery_files') data = window.legacyCopies;
        else if (command === 'archive_cloud_recovery_files') {
          window.legacyCopies = window.legacyCopies.filter(
            (copy) => !q.recovery_ids.includes(copy.recovery_id),
          );
          data = q.recovery_ids.map((id) => ({
            id,
            save_profile_id: q.profile_id,
            creation_reason: 'safety_cloud_recovery',
          }));
        } else if (command === 'get_cloud_save_root') data = window.cloudRoot;
        else if (command === 'set_cloud_save_root')
          data = window.cloudRoot = q.path;
        else if (command === 'get_cloud_save_status') data = status();
        else if (command === 'preview_cloud_save')
          data = {
            preview_id: q.action,
            confirmation_token: 'token',
            profile_id: q.profile_id,
            action: q.action,
            source: 'C:/Games/星空故事/Save',
            target: 'D:/OneDrive/GameSaves/星空故事',
            conflict: q.action === 'connect' && window.cloudConflict,
            local_files: 3,
            cloud_files: 5,
          };
        else if (command === 'confirm_cloud_save') {
          if (window.failCloud)
            return {
              success: false,
              error_code: 'CONFLICT',
              message: '存档在预览后发生变化，请重新预览。',
              request_id: request.request_id,
              data: null,
            };
          window.cloudBinding =
            q.preview_id === 'disconnect'
              ? null
              : {
                  source: String.raw`\\?\UNC\psf\Games\星空故事\Save`,
                  target: String.raw`\\?\D:\OneDrive\GameSaves\星空故事`,
                  mode: 'mirror',
                  root: window.cloudRoot,
                };
          data = status();
        } else throw new Error(`Unexpected isolated command: ${command}`);
        return {
          success: true,
          error_code: null,
          message: 'isolated',
          request_id: request.request_id,
          data,
        };
      },
    };
  });
  await page.route('**/__cloud_saves_test', (r) =>
    r.fulfill({
      contentType: 'text/html',
      body: `<html data-theme="light" data-motion="full"><head><meta charset="utf-8"></head><body><main id="fixture" style="width:min(900px,100%);margin:auto;padding:24px;box-sizing:border-box;container-type:inline-size"></main><script type="module">
    import {createApp,h} from '${vue}';
    import Panel from '/src/components/CloudSavePanel.vue';
    import Settings from '/src/components/settings/CloudSaveSettings.vue';
    import '/src/style.css'; import '/src/appearance.css'; import '/src/settings.css';
    createApp({render:()=>h('div',[h(Settings),h(Panel,{profileId:'profile-1',onManage:()=>window.cloudManaged++})])}).mount('#fixture');
  </script></body></html>`,
    }),
  );
  await page.goto(`${base}/__cloud_saves_test`);
  const panel = page.locator('.cloud-save-panel');
  await panel.getByRole('button', { name: '连接同步盘', exact: true }).click();
  await panel.getByText('文件同步', { exact: true }).waitFor();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((r) => r.command === 'plugin:dialog|open')
          .length,
    ),
    1,
  );
  await page.waitForFunction(() =>
    document
      .querySelector('.cloud-save-route')
      ?.textContent?.includes('//psf/Games'),
  );
  const routeText = await panel.locator('.cloud-save-route').innerText();
  assert.match(routeText, /\/\/psf\/Games\/星空故事\/Save/);
  assert.doesNotMatch(routeText, /\?\/UNC|\\\\\?/);
  await panel.screenshot({
    path: `${folder}/connected-light.png`,
    animations: 'disabled',
  });
  await panel.getByRole('button', { name: '解除连接，恢复本地' }).click();
  await panel.getByRole('button', { name: '恢复到本地并解除连接' }).click();
  await panel.getByText('本地存档', { exact: true }).waitFor();
  await page.evaluate(() => {
    window.cloudConflict = true;
  });
  await panel.getByRole('button', { name: '连接同步盘', exact: true }).click();
  await panel.getByText('同步盘已有这份存档', { exact: true }).waitFor();
  const before = await page.evaluate(
    () =>
      window.requests.filter((r) => r.command === 'confirm_cloud_save').length,
  );
  await panel.getByRole('button', { name: '取消', exact: true }).click();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((r) => r.command === 'confirm_cloud_save')
          .length,
    ),
    before,
  );
  await panel.getByRole('button', { name: '连接同步盘', exact: true }).click();
  await page.evaluate(() => {
    window.failCloud = true;
  });
  await panel.getByRole('button', { name: /采用同步盘/ }).click();
  await panel
    .getByRole('alert')
    .filter({ hasText: '存档在预览后发生变化' })
    .waitFor();
  assert.equal(await page.evaluate(() => window.cloudBinding), null);
  await page.evaluate(() => {
    window.failCloud = false;
  });
  // Retry from a fresh preview rather than reusing a rejected confirmation.
  await panel.getByRole('button', { name: '取消', exact: true }).click();
  await panel.getByRole('button', { name: '连接同步盘', exact: true }).click();
  await panel.getByRole('button', { name: /采用同步盘/ }).click();
  await panel.getByText('文件同步', { exact: true }).waitFor();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((r) => r.command === 'confirm_cloud_save').at(-1)
          .payload.choice,
    ),
    'cloud',
  );
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter((r) => r.command === 'plugin:dialog|open')
          .length,
    ),
    1,
  );
  await panel
    .getByRole('button', { name: '查看安全副本', exact: true })
    .click();
  assert.equal(await page.evaluate(() => window.cloudManaged), 1);
  const recoveryDialog = page.getByRole('dialog', {
    name: '整理旧版恢复副本',
    exact: true,
  });
  await panel
    .getByRole('button', { name: '整理旧版副本', exact: true })
    .click();
  assert.equal(await recoveryDialog.getByRole('checkbox').count(), 2);
  await recoveryDialog
    .getByRole('button', { name: /归入安全快照/ })
    .isDisabled()
    .then((disabled) => assert.equal(disabled, true));
  await recoveryDialog
    .getByRole('button', { name: '取消', exact: true })
    .click();
  assert.equal(
    await page.evaluate(
      () =>
        window.requests.filter(
          (r) => r.command === 'archive_cloud_recovery_files',
        ).length,
    ),
    0,
  );
  await panel
    .getByRole('button', { name: '整理旧版副本', exact: true })
    .click();
  await recoveryDialog.getByRole('checkbox').first().check();
  await recoveryDialog.screenshot({
    path: `${folder}/recovery-management.png`,
    animations: 'disabled',
  });
  await recoveryDialog.getByRole('button', { name: /归入安全快照/ }).click();
  await recoveryDialog.waitFor({ state: 'hidden' });
  assert.equal(await page.evaluate(() => window.legacyCopies.length), 1);
  assert.equal(
    await page.evaluate(
      () =>
        window.requests
          .filter((r) => r.command === 'archive_cloud_recovery_files')
          .at(-1).payload.confirmed,
    ),
    true,
  );
  assert.equal(await page.evaluate(() => window.cloudManaged), 2);
  await page.evaluate(() => (document.documentElement.dataset.theme = 'dark'));
  await panel.screenshot({ path: `${folder}/connected-dark.png` });
  for (const width of [900, 620, 420]) {
    await page.setViewportSize({ width, height: 1100 });
    assert.equal(
      await page.evaluate(
        () => document.documentElement.scrollWidth > innerWidth,
      ),
      false,
      `overflow at ${width}`,
    );
  }
  await page.screenshot({ path: `${folder}/mobile-dark.png`, fullPage: true });
  await page.evaluate(
    () => (document.documentElement.dataset.motion = 'reduced'),
  );
  assert.equal(
    await panel.evaluate((e) => getComputedStyle(e).transitionDuration),
    '0s',
  );
  assert.deepEqual(errors, []);
  await writeFile(
    `${folder}/results.json`,
    JSON.stringify(
      {
        passed: true,
        checks: [
          'first-use picker',
          'automatic connect',
          'disconnect confirmation',
          'conflict/cancel/cloud choice',
          'failure feedback',
          'root reuse',
          'light/dark/mobile',
          'reduced motion',
        ],
        requests: await page.evaluate(() => window.requests),
      },
      null,
      2,
    ),
  );
  console.log(`Cloud save UI verified: ${folder}`);
} finally {
  await browser.close();
}
