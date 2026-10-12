// In-memory IPC only: no user database, credentials or real translation API.
import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['localhost', '127.0.0.1'].includes(new URL(base).hostname));
const evidence = resolve('.tools/game-translation-evidence');
mkdirSync(evidence, { recursive: true });
const source = await fetch(`${base}/src/components/GameTranslation.vue`).then(
  (response) => response.text(),
);
const vueModule = source.match(
  /from "(\/node_modules\/[^"]*vue\.js[^"]*)"/,
)?.[1];
assert(vueModule, 'Cannot locate the Vite Vue module');
const libraryModule = source.match(
  /from "(\/src\/stores\/library\.ts[^"]*)"/,
)?.[1];
assert(libraryModule, 'Cannot locate the Vite library module');
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  const page = await browser.newPage({
    viewport: { width: 1280, height: 820 },
  });
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.addInitScript(() => {
    window.isTauri = true;
    window.manualRequests = [];
    window.manualMode = 'success';
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, { request }) => {
        window.manualRequests.push({ command, payload: request.payload });
        if (command !== 'translate_game_metadata')
          throw Error(`Unexpected command ${command}`);
        if (window.manualMode === 'pending')
          await new Promise((resolve) => {
            window.finishManualTranslation = resolve;
          });
        if (window.manualMode === 'failure')
          return {
            success: false,
            error_code: 'PERMISSION_DENIED',
            data: null,
            message: '翻译 API 密钥或权限无效；原文已保留。',
            request_id: request.request_id,
          };
        const game = {
          ...window.manualFixture,
          id: request.payload.game_id,
          title: request.payload.fields.includes('title')
            ? '夏日物语'
            : window.manualFixture.title,
          description: request.payload.fields.includes('description')
            ? '朋友们的夏日冒险。'
            : window.manualFixture.description,
          source_tags: request.payload.fields.includes('source_tags')
            ? ['校园', '冒险']
            : window.manualFixture.source_tags,
        };
        window.manualFixture = game;
        return {
          success: true,
          error_code: null,
          request_id: request.request_id,
          message: 'fixture',
          data: {
            game,
            translated_fields: request.payload.fields,
            message: '译文已保存。',
          },
        };
      },
    };
  });
  await page.route('**/__game_translation_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<html data-theme="dark"><head><meta charset="utf-8"></head><body><main id="test-root" style="max-width:900px;margin:32px auto;padding:16px"></main><script type="module">
      import {createApp,ref,h} from '${vueModule}';
      import {createAppRouter} from '/src/router/index.ts';
      import Panel from '/src/components/GameTranslation.vue';
      import fixture from '/shared/game-fixture.json';
      import {local,preview,applyGameDetail,displayGame} from '${libraryModule}';
      import '/src/style.css'; import '/src/appearance.css'; import '/src/detail-workspace.css';
      window.manualFixture={...fixture,title:'夏の物語',description:'友達との夏の冒険。',metadata:[],installations:[]};
      applyGameDetail(window.manualFixture); preview.games.push(displayGame(window.manualFixture,window.manualFixture));
      const gameId=ref(fixture.id),locked=ref(false),blocked=ref(false),dirty=ref(false);
      window.manualState={gameId,locked,blocked,dirty,local,preview};
      const app=createApp({setup:()=>()=>h('div',{class:'detail-workspace'},[h(Panel,{gameId:gameId.value,locked:locked.value,blocked:blocked.value,dirty:dirty.value})])});
      const router=createAppRouter();
      app.use(router); await router.push('/'); await router.isReady(); app.mount('#test-root');
    </script></body></html>`,
    }),
  );
  await page.goto(`${base}/__game_translation_test`);
  const title = page.getByRole('checkbox', {
    name: '本次翻译名称',
    exact: true,
  });
  const description = page.getByRole('checkbox', {
    name: '本次翻译简介',
    exact: true,
  });
  const tags = page.getByRole('checkbox', {
    name: '本次翻译标签',
    exact: true,
  });
  const button = page.getByRole('button', {
    name: '翻译所选内容',
    exact: true,
  });
  await button.waitFor();
  assert.equal(await description.isChecked(), true);
  assert.equal(await title.isChecked(), false);
  assert.equal(await tags.isChecked(), false);
  await description.uncheck();
  assert.equal(await button.isDisabled(), true);
  await title.check();
  await tags.check();
  await button.click();
  await page
    .getByRole('status')
    .filter({ hasText: '名称、标签已翻译为简体中文' })
    .waitFor();
  assert.deepEqual(await page.evaluate(() => window.manualRequests), [
    {
      command: 'translate_game_metadata',
      payload: { game_id: 'fixture-game', fields: ['title', 'source_tags'] },
    },
  ]);
  assert.equal(
    await page.evaluate(
      () => window.manualState.local.records['fixture-game'].description,
    ),
    '友達との夏の冒険。',
  );
  assert.equal(
    await page.evaluate(() => window.manualState.preview.games[0].title),
    '夏日物语',
  );
  await title.uncheck();
  await tags.uncheck();
  await description.check();
  await page.evaluate(() => {
    window.manualMode = 'pending';
  });
  await button.click();
  const busy = page.getByRole('button', { name: '正在翻译…', exact: true });
  await busy.waitFor();
  assert.equal(await busy.isDisabled(), true);
  assert.equal(await title.isDisabled(), true);
  await busy.click({ force: true });
  assert.equal(await page.evaluate(() => window.manualRequests.length), 2);
  await page.evaluate(() => window.finishManualTranslation());
  await button.waitFor();
  await page.evaluate(() => {
    window.manualMode = 'failure';
  });
  await button.click();
  await page
    .getByRole('alert')
    .getByText('翻译 API 密钥或权限无效；原文已保留。')
    .waitFor();
  assert.equal(
    await page.evaluate(
      () => window.manualState.local.records['fixture-game'].description,
    ),
    '朋友们的夏日冒险。',
  );
  await page.evaluate(() => {
    window.manualState.locked.value = true;
  });
  assert.equal(await button.isDisabled(), true);
  await page.evaluate(() => {
    window.manualState.locked.value = false;
    window.manualState.blocked.value = true;
    window.manualState.dirty.value = true;
  });
  assert.equal(await button.isDisabled(), true);
  await page.evaluate(() => {
    window.manualState.blocked.value = false;
    window.manualState.dirty.value = false;
    window.manualState.gameId.value = 'another-game';
  });
  await page.waitForFunction(() => !document.querySelector('[role="alert"]'));
  assert.equal(await description.isChecked(), true);
  assert.equal(await title.isChecked(), false);
  await page.screenshot({
    path: resolve(evidence, 'dark-1280.png'),
    fullPage: true,
  });
  await page.evaluate(() => {
    document.documentElement.dataset.theme = 'light';
  });
  await page.screenshot({
    path: resolve(evidence, 'light-1280.png'),
    fullPage: true,
  });
  await page.setViewportSize({ width: 520, height: 900 });
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
    true,
  );
  await page.screenshot({
    path: resolve(evidence, 'light-520.png'),
    fullPage: true,
  });
  assert.deepEqual(errors, []);
  // The actual detail page contains the control under its information tab.
  const integration = await browser.newPage({
    viewport: { width: 1280, height: 900 },
  });
  await integration.goto(`${base}/#/games/demo-shore?panel=information`);
  await integration
    .getByRole('heading', { name: '单独翻译资料', exact: true })
    .waitFor();
  assert.equal(
    await integration
      .getByRole('button', { name: '翻译所选内容', exact: true })
      .isDisabled(),
    true,
  );
  console.log(
    'Game translation: independent field selection, IPC payload, immediate detail refresh, duplicate protection, errors, locks, dirty state, game switch, 520px layout and detail integration passed.',
  );
} finally {
  await browser.close();
}
