// Isolated preview UI and native IPC. Never opens the user's application database.
import assert from 'node:assert/strict';
import { mkdir, readFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const evidence = '.tools/detail-mode-evidence';
await mkdir(evidence, { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
const errors = [];
const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1800" height="1000"><defs><linearGradient id="sky" x2="1" y2="1"><stop stop-color="#8587b2"/><stop offset=".6" stop-color="#b7a9c8"/><stop offset="1" stop-color="#f2d6bb"/></linearGradient></defs><path fill="url(#sky)" d="M0 0h1800v1000H0z"/><circle cx="1380" cy="260" r="95" fill="#fff3d8"/><path fill="#626c92" d="M0 680Q400 440 800 700T1800 610V1000H0z"/><path fill="#343e61" d="M0 850Q500 620 900 800T1800 740V1000H0z"/></svg>`;
const wide = 'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
function listen(page) {
  page.on('pageerror', (error) => errors.push(error.message));
}
try {
  const hashes = JSON.parse(
    await readFile(`${evidence}/protected-source-hashes.json`, 'utf8'),
  );
  for (const [path, hash] of Object.entries(hashes))
    assert.equal(
      createHash('sha256')
        .update(await readFile(path))
        .digest('hex'),
      hash,
      `protected source: ${path}`,
    );
  // Archived after/before images alone cannot validate today's rendering.
  for (const theme of ['light', 'dark']) {
    for (const width of [800, 1280, 1920]) {
      // Match the baseline's initial viewport; resizing can change glyph rasterization.
      const poster = await browser.newPage({
        viewport: { width, height: 1000 },
        reducedMotion: 'reduce',
      });
      listen(poster);
      await poster.goto(`${base}/#/games/demo-shore`);
      await poster.locator('.detail-page').waitFor();
      await poster.evaluate(async (theme) => {
        (await import('/src/stores/library.ts')).preview.theme = theme;
      }, theme);
      await poster.waitForTimeout(600);
      const current = await poster.locator('.detail-page').evaluate((el) => ({
        text: el.innerText,
        width: el.getBoundingClientRect().width,
        height: el.getBoundingClientRect().height,
      }));
      assert.deepEqual(
        current,
        JSON.parse(
          await readFile(
            `${evidence}/poster-before-${theme}-${width}.json`,
            'utf8',
          ),
        ),
      );
      const actual = `${evidence}/poster-review-${theme}-${width}.png`;
      await poster
        .locator('.detail-page')
        .screenshot({ path: actual, animations: 'disabled' });
      const pixels = spawnSync(
        'python3',
        [
          '-c',
          'from PIL import Image, ImageChops; import sys; a=Image.open(sys.argv[1]).convert("RGB"); b=Image.open(sys.argv[2]).convert("RGB"); assert a.size==b.size and ImageChops.difference(a,b).getbbox() is None, "Poster pixels changed"',
          `${evidence}/poster-before-${theme}-${width}.png`,
          actual,
        ],
        { encoding: 'utf8' },
      );
      assert.equal(pixels.status, 0, pixels.stderr);
      await poster.close();
    }
  }
  console.log('通过：当前原详情页与历史基准的六组布局、文本、截图像素完全一致');
  if (!process.env.DETAIL_ART_ONLY) {
    const page = await browser.newPage({
      viewport: { width: 1440, height: 1000 },
    });
    listen(page);
    await page.goto(`${base}/#/settings`);
    await page.getByRole('button', { name: /^游戏详情页/ }).click();
    assert(
      await page
        .getByRole('radio', { name: '详情页模式：海报模式', exact: true })
        .isChecked(),
    );
    await page
      .getByRole('radio', { name: '详情页模式：封面模式', exact: true })
      .check();
    await page
      .getByRole('button', { name: '保存详情页模式', exact: true })
      .click();
    await page.waitForFunction(
      async () =>
        (await import('/src/stores/settings.ts')).appSettings.value
          .detail_layout === 'cover',
    );
    await page.screenshot({
      path: `${evidence}/layout-settings.png`,
      fullPage: true,
    });
    await page.evaluate(async (source) => {
      const { preview } = await import('/src/stores/library.ts');
      preview.games[0].cover_url = source;
      preview.theme = 'dark';
    }, wide);
    await page.getByRole('link', { name: '游戏', exact: true }).first().click();
    await page.locator('[data-preview-open="gallery:demo-shore"]').click();
    await page.locator('[data-detail-layout="cover"]').waitFor();
    await page.locator('.detail-cover-art.is-landscape').waitFor();
    await page.waitForTimeout(1100);
    assert.equal(await page.locator('[data-detail-stage]').count(), 1);
    assert.equal(await page.locator('[data-detail-heading]').count(), 1);
    assert.equal(await page.locator('[data-shared-overlay]').count(), 0);
    for (const theme of ['dark', 'light']) {
      await page.evaluate(async (theme) => {
        (await import('/src/stores/library.ts')).preview.theme = theme;
      }, theme);
      for (const width of [800, 1280, 1920]) {
        await page.setViewportSize({ width, height: 1000 });
        await page.waitForTimeout(600);
        const frame = await page
          .locator('.detail-cover-art .landscape-sharp')
          .evaluate((img) => {
            const a = img.getBoundingClientRect(),
              b = img.parentElement.getBoundingClientRect();
            return {
              aspect: a.width / a.height,
              original: img.naturalWidth / img.naturalHeight,
              right: Math.abs(a.right - b.right),
              center: Math.abs(a.y + a.height / 2 - b.y - b.height / 2),
              overflow: document.documentElement.scrollWidth > innerWidth,
            };
          });
        assert(
          Math.abs(frame.aspect - frame.original) < 0.01 &&
            frame.right < 1 &&
            frame.center < 1 &&
            !frame.overflow,
          JSON.stringify(frame),
        );
        await page.screenshot({
          path: `${evidence}/cover-${theme}-${width}.png`,
          fullPage: true,
        });
      }
    }
    await page.setViewportSize({ width: 1440, height: 1000 });
    const overviewTabs = ['人物', '评分', '简介'];
    for (const name of overviewTabs) {
      await page.getByRole('tab', { name, exact: true }).click();
      await page.waitForTimeout(450);
      assert.equal(
        await page.locator('.story-page[role="tabpanel"]').count(),
        1,
      );
    }
    for (const [name, key] of [
      ['游玩记录', 'activity'],
      ['存档', 'saves'],
      ['截图', 'screenshots'],
      ['资料', 'information'],
      ['启动', 'launch'],
      ['概览', 'overview'],
    ]) {
      await page.getByRole('tab', { name, exact: true }).click();
      await page.locator(`#panel-${key}`).waitFor();
      if (key !== 'information')
        assert.equal(
          await page
            .getByRole('heading', { name: '游戏与版本', exact: true })
            .count(),
          0,
        );
    }
    await page.getByRole('tab', { name: '概览', exact: true }).focus();
    await page.keyboard.press('End');
    await page.locator('#panel-launch').waitFor();
    await page.keyboard.press('Home');
    await page.locator('#panel-overview').waitFor();
    const favorite = page.locator('[data-favorite="demo-shore"]');
    const previous = await favorite.getAttribute('aria-pressed');
    await favorite.click();
    assert.notEqual(await favorite.getAttribute('aria-pressed'), previous);
    await page.evaluate(async () => {
      const { preview } = await import('/src/stores/library.ts');
      preview.games[0].title = '一个很长很长的作品标题'.repeat(12);
      preview.missing_cover = true;
    });
    await page.locator('.detail-cover-art').waitFor({ state: 'detached' });
    assert.equal(await page.locator('.detail-cover-art').count(), 0);
    assert(
      !(await page.evaluate(
        () => document.documentElement.scrollWidth > innerWidth,
      )),
    );
    await page.evaluate(async () => {
      (await import('/src/stores/library.ts')).preview.missing_cover = false;
    });
    await page.keyboard.press('Escape');
    await page.locator('.gallery-stage').waitFor();
    await page.evaluate(async () => {
      (await import('/src/stores/library.ts')).preview.games[0].title =
        '潮汐寄来的信';
    });
    await page.getByRole('link', { name: '首页', exact: true }).first().click();
    await page.getByRole('button', { name: '沉浸模式', exact: true }).click();
    await page.waitForTimeout(950);
    await page
      .getByRole('button', { name: '走近这个故事', exact: true })
      .click();
    await page.locator('[data-detail-layout="cover"]').waitFor();
    await page
      .locator('[data-showroom-detail-snapshot]')
      .waitFor({ state: 'detached' });
    await page.keyboard.press('Escape');
    await page.locator('.showroom-page.is-immersive').waitFor();
    await page.waitForTimeout(900);
    await page.keyboard.press('Escape');
    await page
      .locator('.showroom-page.is-overlay')
      .waitFor({ state: 'detached' });

    await page.getByRole('link', { name: '设置', exact: true }).first().click();
    await page.getByRole('button', { name: /^游戏详情页/ }).click();
    await page
      .getByRole('radio', { name: '详情页模式：海报模式', exact: true })
      .check();
    await page
      .getByRole('button', { name: '保存详情页模式', exact: true })
      .click();
    await page.waitForFunction(
      async () =>
        (await import('/src/stores/settings.ts')).appSettings.value
          .detail_layout === 'poster',
    );
    await page.getByRole('link', { name: '游戏', exact: true }).first().click();
    await page.locator('[data-preview-open="gallery:demo-shore"]').click();
    await page.locator('.detail-page:not(.cover-detail-page)').waitFor();
    assert.equal(await page.locator('.detail-cover-backdrop').count(), 0);
    console.log(
      '通过：设置切换、六幅封面布局、原比例构图、所有页签、收藏、长标题、缺图及返回',
    );
    await page.close();
  }

  // Native artwork: slow A must not overwrite B, and a missing landscape uses a frame.
  const native = await browser.newPage({
    viewport: { width: 1280, height: 1000 },
    reducedMotion: 'reduce',
  });
  listen(native);
  await native.route('**/__detail_art/*.svg', (route) =>
    route.fulfill({ contentType: 'image/svg+xml', body: svg }),
  );
  await native.addInitScript(() => {
    window.isTauri = true;
    window.artCalls = [];
    window.noLandscape = false;
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      unregisterCallback() {},
      convertFileSrc: (path) => location.origin + '/' + path.replace(/^\//, ''),
      invoke: async (command, args = {}) => {
        const q = args.request?.payload ?? {};
        window.artCalls.push({ command, payload: q });
        let data;
        if (command === 'cache_remote_image') data = q.url;
        else if (command === 'get_game') data = window.artRecords[q.game_id];
        else if (command === 'get_showroom_art') {
          if (!q.cache_only)
            await new Promise((resolve) =>
              setTimeout(resolve, q.game_id === 'demo-shore' ? 750 : 30),
            );
          data = {
            image:
              !q.cache_only && !window.noLandscape
                ? {
                    path: `__detail_art/${q.game_id}.svg`,
                    provider: 'kun',
                    source_url: 'https://example.invalid/fixture',
                  }
                : null,
          };
        } else if (command === 'get_hikarinagi_rates') data = { wall: null };
        else if (
          [
            'get_catalog_story',
            'get_kun_ratings',
            'get_catalog_reviews',
          ].includes(command)
        )
          data = { snapshot: null };
        else data = [];
        return {
          request_id: args.request?.request_id,
          success: true,
          error_code: null,
          message: 'fixture',
          data,
        };
      },
    };
  });
  const moduleSource = await (
    await native.request.get(`${base}/src/views/CoverDetail.vue`)
  ).text();
  const vue = moduleSource.match(
    /from "(\/node_modules\/\.vite\/deps\/vue\.js[^"]*)"/,
  )[1];
  const router = moduleSource.match(
    /from "(\/node_modules\/\.vite\/deps\/vue-router\.js[^"]*)"/,
  )[1];
  const libraryPath = moduleSource.match(
    /from "(\/src\/stores\/library\.ts[^"]*)"/,
  )[1];
  const wrapperSource = await (
    await native.request.get(`${base}/src/views/GameDetailPage.vue`)
  ).text();
  const settingsPath = wrapperSource.match(
    /from "(\/src\/stores\/settings\.ts[^"]*)"/,
  )[1];
  await native.route('**/__detail_art_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><html><head><meta charset="utf-8"></head><body><div id="test-root"></div><script type="module">
    import{createApp}from'${vue}';import{createRouter,createMemoryHistory,RouterView}from'${router}';import Detail from'/src/views/GameDetailPage.vue';import{preview,local}from'${libraryPath}';import{appSettings}from'${settingsPath}';import{PREVIEW_GAMES}from'/src/preview/data.ts';import'/src/style.css';import'/src/appearance.css';import'/src/detail-workspace.css';
    preview.games=structuredClone(PREVIEW_GAMES.slice(0,2));window.artRecords=Object.fromEntries(preview.games.map(g=>[g.game_id,{...g,id:g.game_id,total_playtime_seconds:0,added_at:'2026-10-20T00:00:00Z',last_played_at:null,description:g.description,installations:[],metadata:[],tags:[],external_sources:[]} ]));for(const[id,record]of Object.entries(window.artRecords))local.records[id]=record;
    window.artRefresh=()=>{preview.games=preview.games.map(g=>({...g,duration_minutes:g.duration_minutes+1}))};window.artMetadataRefresh=()=>local.metadata_revision++;
    appSettings.value.detail_layout='cover';document.documentElement.dataset.theme='dark';document.documentElement.dataset.motion='reduced';const r=createRouter({history:createMemoryHistory(),routes:[{path:'/games/:game_id',component:Detail}]});window.artRouter=r;window.switchDetailMode=mode=>appSettings.value.detail_layout=mode;await r.push('/games/demo-shore');await r.isReady();createApp(RouterView).use(r).mount('#test-root');
  </script></body></html>`,
    }),
  );
  await native.goto(`${base}/__detail_art_test`);
  await native
    .locator('[data-detail-layout="cover"]')
    .waitFor()
    .catch(async (error) => {
      console.error({
        errors,
        body: await native.locator('body').innerText(),
        state: await native.evaluate(() => ({
          route: window.artRouter?.currentRoute.value.fullPath,
          calls: window.artCalls,
        })),
      });
      throw error;
    });
  await native.evaluate(() => window.artRouter.push('/games/demo-forest'));
  await native
    .locator('[data-detail-artwork="demo-forest"].is-landscape')
    .waitFor();
  await native.waitForTimeout(900);
  assert.equal(
    await native
      .locator('.detail-cover-art')
      .getAttribute('data-detail-artwork'),
    'demo-forest',
  );
  assert.match(
    await native.locator('[data-detail-heading]').innerText(),
    /森林/,
  );
  await native.evaluate(() => {
    window.originalDetailArtwork = document.querySelector('.detail-cover-art');
    window.artRefreshRequestCount = window.artCalls.filter(
      (c) => c.command === 'get_showroom_art',
    ).length;
    window.detailArtworkRemovals = 0;
    new MutationObserver((records) => {
      for (const record of records)
        for (const node of record.removedNodes)
          if (node instanceof Element && node.matches('.detail-cover-art'))
            window.detailArtworkRemovals++;
    }).observe(document.querySelector('.detail-cover-backdrop'), {
      childList: true,
    });
  });
  for (let i = 0; i < 3; i++) {
    await native.evaluate(() => window.artRefresh());
    await native.waitForTimeout(50);
  }
  assert(
    await native.evaluate(
      () =>
        window.originalDetailArtwork ===
          document.querySelector('.detail-cover-art') &&
        window.artRefreshRequestCount ===
          window.artCalls.filter((c) => c.command === 'get_showroom_art')
            .length &&
        window.detailArtworkRemovals === 0,
    ),
    'unchanged library polling must neither reload nor remove the background',
  );
  await native.evaluate(() => window.artMetadataRefresh());
  await native.waitForTimeout(150);
  assert(
    await native.evaluate(
      () =>
        window.originalDetailArtwork ===
          document.querySelector('.detail-cover-art') &&
        window.detailArtworkRemovals === 0 &&
        document
          .querySelector('.cover-story-hero')
          .getAttribute('aria-busy') === 'false',
    ),
    'metadata refresh must keep the decoded image visible until ready',
  );
  console.log(
    '通过：桌面资料定时刷新不重载背景；元数据重读保留当前画面，无背景节点移除',
  );
  await native.evaluate(() => {
    window.noLandscape = true;
    return window.artRouter.push('/games/demo-shore');
  });
  await native
    .locator('.detail-cover-keepsake')
    .waitFor()
    .catch(async (error) => {
      console.error({
        errors,
        state: await native.evaluate(() => ({
          calls: window.artCalls,
          body: document.body.innerText,
        })),
      });
      throw error;
    });
  assert(
    await native
      .locator('.detail-cover-keepsake img')
      .evaluate((img) => img.complete && img.naturalWidth > 0),
  );
  const count = await native.evaluate(
    () =>
      window.artCalls.filter((c) => c.command === 'get_showroom_art').length,
  );
  await native.evaluate(() => window.switchDetailMode('poster'));
  await native.locator('.detail-page:not(.cover-detail-page)').waitFor();
  await native.evaluate(() => window.artRouter.push('/games/demo-forest'));
  await native.waitForTimeout(400);
  assert.equal(
    await native.evaluate(
      () =>
        window.artCalls.filter((c) => c.command === 'get_showroom_art').length,
    ),
    count,
    'poster must not request new background artwork',
  );
  console.log(
    '通过：桌面横图缓存读取、延迟旧请求隔离、无横图相框及海报模式零新增横图请求',
  );
  await native.close();
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({ evidence, errors }, null, 2));
} finally {
  await browser.close();
}
