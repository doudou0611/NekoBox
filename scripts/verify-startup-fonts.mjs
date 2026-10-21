// Exercise real main.ts startup with a small render fixture and real font decoding.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  for (const scenario of ['custom', 'broken', 'default']) {
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));
    const main = await (await page.request.get(`${base}/src/main.ts`)).text();
    const vue = main.match(/from "([^" ]*\/vue\.js[^" ]*)"/)?.[1];
    assert(vue);
    await page.route('**/src/App.vue*', (route) =>
      route.fulfill({
        contentType: 'application/javascript',
        body: `import {h} from '${vue}';import {useTypography} from '/src/composables/useTypography.ts';import {usePreviewAppearance} from '/src/composables/usePreviewAppearance.ts';export default {setup(){usePreviewAppearance();useTypography();return()=>h('main',{'data-font-startup':''},[h('h1','NekoBox heading'),h('p','NekoBox text')]);}};`,
      }),
    );
    const bytes = await readFile(
      '/System/Library/Fonts/Supplemental/Arial.ttf',
    );
    let finish;
    const fontGate = new Promise((resolve) => {
      finish = resolve;
    });
    await page.route('**/__startup_font/*', async (route) => {
      await fontGate;
      if (scenario === 'broken') await route.abort();
      else await route.fulfill({ contentType: 'font/ttf', body: bytes });
    });
    await page.addInitScript(
      ({ base, scenario }) => {
        window.isTauri = true;
        window.startupCalls = [];
        window.fontFirstFrame = null;
        localStorage.setItem(
          'galgame.appearance',
          JSON.stringify({ theme: 'light', palette: 'wisteria' }),
        );
        new MutationObserver(() => {
          if (
            !window.fontFirstFrame &&
            document.querySelector('[data-font-startup]')
          ) {
            window.fontFirstFrame = {
              body: getComputedStyle(document.body).fontFamily,
              title: getComputedStyle(document.querySelector('h1')).fontFamily,
              theme: document.documentElement.dataset.theme,
              ready: document.fonts.check(
                '16px "NekoFont_' + 'a'.repeat(64) + '"',
              ),
              scale:
                document.documentElement.style.getPropertyValue('--font-scale'),
            };
          }
        }).observe(document, { subtree: true, childList: true });
        const font = {
          id: 'a'.repeat(64),
          filename: 'fixture.ttf',
          name: 'fixture',
          family: 'fixture',
          format: 'TTF',
          weight: 400,
          weight_range: null,
          size_bytes: 100,
          imported_at: '2026-10-18',
        };
        window.__TAURI_INTERNALS__ = {
          convertFileSrc: (filename) => `${base}/__startup_font/${filename}`,
          invoke: async (command, args) => {
            window.startupCalls.push(command);
            let data;
            if (command === 'backend_status')
              data = {
                data_directory: '/fixture',
                schema_version: 1,
                portable: true,
                last_scan_task_id: null,
              };
            else if (command === 'get_app_settings')
              data = {
                theme: 'dark',
                palette: 'wisteria',
                typography: {
                  body_font_id: scenario === 'default' ? null : font.id,
                  title_font_id: scenario === 'default' ? null : font.id,
                  text_scale: 115,
                  body_weight: 400,
                  title_weight: 500,
                },
              };
            else if (command === 'list_fonts')
              data = scenario === 'default' ? [] : [font];
            else
              throw new Error(`Unexpected startup fixture command: ${command}`);
            return {
              success: true,
              error_code: null,
              message: 'fixture',
              request_id: args.request.request_id,
              data,
            };
          },
        };
      },
      { base, scenario },
    );
    await page.goto(base, { waitUntil: 'domcontentloaded' });
    if (scenario !== 'default') {
      await page.waitForFunction(() =>
        window.startupCalls?.includes('list_fonts'),
      );
      await page.waitForTimeout(200);
      assert.equal(
        await page.locator('[data-font-startup]').count(),
        0,
        'no text should mount in the fallback face while the selected font is loading',
      );
    }
    finish();
    await page.locator('[data-font-startup]').waitFor();
    await page.waitForFunction(() => window.fontFirstFrame !== null);
    const frame = await page.evaluate(() => window.fontFirstFrame);
    assert.equal(
      frame.theme,
      'dark',
      'native appearance must take precedence over stale local preferences',
    );
    assert.equal(frame.scale, '1.15');
    if (scenario === 'custom') {
      assert(frame.body.includes('NekoFont_'));
      assert(frame.title.includes('NekoFont_'));
      assert(frame.ready);
    } else {
      assert(!frame.body.includes('NekoFont_'));
      assert(!frame.title.includes('NekoFont_'));
    }
    assert.deepEqual(errors, []);
    await page.close();
  }
  console.log(
    '启动字体：首帧自定义字体、同字体双角色、默认字体、损坏字体回退和原生主题优先通过。',
  );
} finally {
  await browser.close();
}
