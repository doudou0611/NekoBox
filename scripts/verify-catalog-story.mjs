// Real Vue detail page with isolated desktop IPC and a recorded public Catalog response.
import assert from 'node:assert/strict';
import { mkdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
const evidence = resolve('.tools/catalog-story-evidence');
mkdirSync(evidence, { recursive: true });
const work = JSON.parse(
  readFileSync('src-tauri/src/backend/fixtures/kun-517-story.json', 'utf8'),
);
const ratings = JSON.parse(
  readFileSync('src-tauri/src/backend/fixtures/kun-517-ratings.json', 'utf8'),
);
const browser = await chromium.launch({
  headless: true,
  executablePath:
    process.env.BROWSER_EXECUTABLE ||
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  const page = await browser.newPage({
    viewport: { width: 1440, height: 1100 },
  });
  // This machine's proxy DNS resolves public image hosts into a local address range.
  // Grant only the isolated localhost test origin; production security policy is unchanged.
  await page
    .context()
    .grantPermissions(['local-network-access'], { origin: base });
  page.setDefaultTimeout(12000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const source = await (
    await page.request.get(`${base}/src/views/PreviewDetail.vue`)
  ).text();
  const path = (name) =>
    source.match(
      new RegExp(`from "(${name.replaceAll('.', '\\.')}[^" ]*)"`),
    )?.[1];
  const vue = path('/node_modules/.vite/deps/vue.js');
  const router = path('/node_modules/.vite/deps/vue-router.js');
  const library = path('/src/stores/library.ts');
  assert(vue && router && library);
  await page.addInitScript(
    ({ work, ratings }) => {
      window.isTauri = true;
      window.storyMode = 'normal';
      window.storyCalls = [];
      window.storyFixture = {
        ...work,
        remote_id: work.id,
        fetched_at: '2026-10-18T00:00:00Z',
        cached: true,
        stale: false,
        message: null,
      };
      window.storyGame = {
        id: 'story-test',
        title: '甜蜜女友 2＋',
        title_ja: 'アマカノ２＋',
        developer: 'あざらしそふと',
        publisher: null,
        release_date: '2023-04-28',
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
        description:
          '以秋天为舞台的《甜蜜女友2》至今约半年。\n季节流转，向着夏天，描绘出新的恋爱故事。\n展现真实自我已成为理所当然，作为恋人\n一同度过着符合年龄的青春时光的结灯。\n作为恋人倾注着直率的好意，\n同时对同班同学也抱有关心与兴趣，\n周围的世界稍微扩大了一些的玲。\n一边上大学，一边像以前一样作为姐姐，\n以及作为恋人不断加深关系的千岁。\n还有另一个人。作为新一年级学生进入学园的\n咲来，描绘着夏天的初恋故事。\n加上新的相遇，各自的恋爱模样，\n在夏日的耀眼之中得到了极大的孕育。\n不久那份思念，将成为从恋人向前迈出一步的原动力，\n与结婚这一更加遥远的未来相连。',
        metadata: [
          {
            field: 'title',
            value: '"アマカノ２＋"',
            provider: 'kun',
            remote_id: '517',
            fetched_at: '2026-10-18T00:00:00Z',
            cached: true,
            manually_edited: false,
          },
        ],
        installations: [],
      };
      window.__TAURI_INTERNALS__ = {
        invoke: async (command, { request }) => {
          window.storyCalls.push({ command, payload: request.payload });
          let data;
          if (command === 'get_game') data = window.storyGame;
          else if (command === 'list_screenshots') data = [];
          else if (command === 'get_showroom_art') data = { image: null };
          else if (command === 'get_hikarinagi_rates') data = { wall: null };
          else if (command === 'get_kun_ratings')
            data = {
              snapshot: {
                remote_id: ratings.id,
                ratings: ratings.ratings,
                refs: ratings.refs,
                fetched_at: '2026-10-18T00:00:00Z',
                cached: true,
                stale: false,
                message: null,
              },
            };
          else if (command === 'get_catalog_reviews') {
            const template = {
              object: 'rating',
              work_id: '517',
              overall: 9,
              aspect_scores: {
                art: 9,
                story: 8,
                music: 9,
                character: 10,
                route: 8,
                system: 7,
                voice: 9,
                replay_value: 8,
              },
              recommend: 'yes',
              spoiler_level: 'none',
              short_summary:
                '人物之间细腻的相处与夏天的气息，让这段故事值得再次回味。',
              work_state: { state: 'done', completion: 'all' },
              created_at: '2026-09-18T00:00:00Z',
              updated_at: '2026-09-18T00:00:00Z',
            };
            data = {
              snapshot: {
                remote_id: '517',
                items: request.payload.cursor
                  ? [{ ...template, id: '4', user_id: '104' }]
                  : [
                      { ...template, id: '1', user_id: '101' },
                      {
                        ...template,
                        id: '2',
                        user_id: '102',
                        spoiler_level: 'portion',
                        short_summary: '隐藏的剧情线索：隔离测试内容',
                      },
                      {
                        ...template,
                        id: '3',
                        user_id: '103',
                        overall: 7,
                        recommend: 'neutral',
                      },
                    ],
                next_cursor: request.payload.cursor ? null : 'cur_page2',
                fetched_at: '2026-10-18T00:00:00Z',
                stale: false,
                message: null,
              },
            };
          } else if (command === 'get_catalog_character')
            data = {
              character: {
                object: 'character',
                id: request.payload.character_id,
                gender: 'female',
                birthday: '08-12',
                height_cm: 160,
                weight_kg: 48,
                blood_type: 'a',
                intros: [
                  {
                    lang: 'zh-Hans',
                    value:
                      '这是隔离测试人物的完整介绍。\n一段认真珍藏的相遇，留下了温柔的回忆。',
                  },
                ],
                aliases: [{ value: '角色别名' }],
                traits: [{ display_name: '温柔', localized: {} }],
              },
              stale: false,
              message: null,
            };
          else if (command === 'get_catalog_story') {
            const mode = window.storyMode;
            const fixture = structuredClone(window.storyFixture);
            if (mode === 'pending')
              await new Promise((resolve) => (window.finishStory = resolve));
            if (mode === 'error')
              return {
                success: false,
                error_code: 'NETWORK_UNAVAILABLE',
                message: '暂时离线',
                data: null,
                request_id: request.request_id,
              };
            data = { snapshot: mode === 'empty' ? null : fixture };
          } else throw Error(`Unexpected fixture command: ${command}`);
          return {
            success: true,
            error_code: null,
            message: 'fixture',
            data,
            request_id: request.request_id,
          };
        },
      };
    },
    { work, ratings },
  );
  await page.route('**/__catalog_story_test', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><html><head><meta charset="utf-8"></head><body><div id="test-root"></div><script type="module">
    import {createApp} from '${vue}'; import {createRouter,createMemoryHistory,RouterView} from '${router}';
    import Detail from '/src/views/${process.env.DETAIL_LAYOUT === 'cover' ? 'CoverDetail' : 'PreviewDetail'}.vue'; import {local,preview,displayGame} from '${library}';
    import '/src/style.css'; import '/src/appearance.css'; import {usePreviewAppearance} from '/src/composables/usePreviewAppearance.ts'; usePreviewAppearance();
    local.records['story-test']=window.storyGame; preview.games=[displayGame(window.storyGame,window.storyGame)];
    window.setStoryTheme=theme=>{preview.theme=theme;document.documentElement.dataset.theme=theme;};window.setStoryTheme('light');
    window.setStoryMotion=motion=>{document.documentElement.dataset.motion=motion;};window.setStoryMotion('full');
    window.updateStoryRecord=fields=>{local.records['story-test']={...local.records['story-test'],...fields}; if(fields.description!==undefined) preview.games=[displayGame(local.records['story-test'],local.records['story-test'])];};
    const router=createRouter({history:createMemoryHistory(),routes:[{path:'/games/:game_id',component:Detail}]});await router.push('/games/story-test');await router.isReady();
    createApp(RouterView).use(router).mount('#test-root');
  </script></body></html>`,
    }),
  );
  await page.goto(`${base}/__catalog_story_test`);
  const overview = page.locator('.story-overview');
  const select = async (name, key) => {
    await page.getByRole('tab', { name, exact: true }).click();
    try {
      await page.locator(`#story-panel-${key}`).waitFor();
    } catch (error) {
      console.error(
        'Overview navigation diagnostic:',
        await page.evaluate(() => ({
          width: innerWidth,
          selected: [
            ...document.querySelectorAll('[role="tab"][aria-selected="true"]'),
          ].map((e) => e.id),
          panels: [...document.querySelectorAll('.story-page')].map((e) => ({
            id: e.id,
            classes: e.className,
          })),
        })),
        errors,
      );
      throw error;
    }
    await page.waitForFunction(
      () =>
        !document.querySelector(
          '.story-page-enter-active,.story-page-leave-active',
        ),
    );
  };
  await page.locator('.wall-summary-sources').waitFor();
  assert.equal(
    await page.evaluate(
      () => getComputedStyle(document.documentElement).animationName,
    ),
    'none',
  );
  await page.locator('.story-sidebar .catalog-notes').waitFor();
  assert.equal(await page.locator('.catalog-character').count(), 0);
  assert.equal(await page.locator('.catalog-story--notes').count(), 1);
  assert(
    await page.locator('.story-sidebar').evaluate((e) => {
      const score = e.querySelector('.hikarinagi-wall').getBoundingClientRect();
      const notes = e
        .querySelector('.catalog-story--notes')
        .getBoundingClientRect();
      return notes.top >= score.bottom && Math.abs(notes.left - score.left) < 2;
    }),
  );
  assert.equal(await page.locator('.catalog-reviews').count(), 0);
  assert.equal(await page.locator('.wall-score-card').count(), 0);
  await page.getByRole('button', { name: '完整评分与玩家短评' }).click();
  await page.locator('.review-card').first().waitFor();
  assert.equal(
    await page.evaluate(() => document.activeElement.id),
    'story-tab-ratings',
  );
  assert.equal(await page.locator('.review-card').count(), 3);
  assert.equal(
    await page
      .getByText('隐藏的剧情线索：隔离测试内容', { exact: true })
      .count(),
    0,
  );
  await page
    .getByRole('button', { name: '展开用户 102 的剧透短评', exact: true })
    .click();
  await page
    .getByText('隐藏的剧情线索：隔离测试内容', { exact: true })
    .waitFor();
  await page
    .locator('.review-card')
    .nth(1)
    .getByRole('button', { name: '阅读完整短评' })
    .click();
  await page.locator('.review-dialog[open]').waitFor();
  await page.keyboard.press('Escape');
  assert(
    await page
      .locator('.review-card')
      .nth(1)
      .getByRole('button', { name: '阅读完整短评' })
      .evaluate((e) => e === document.activeElement),
  );
  await page.getByRole('button', { name: '查看更多玩家评分' }).click();
  await page.waitForFunction(
    () => document.querySelectorAll('.review-card').length === 4,
  );
  assert.equal(
    await page.getByRole('button', { name: '查看更多玩家评分' }).count(),
    0,
  );
  await select('人物', 'characters');
  const panel = page.locator('.catalog-story');
  assert.equal(await panel.locator('.catalog-notes').count(), 0);
  await panel.locator('.catalog-character').first().waitFor();
  const filter = panel.getByRole('button', {
    name: '只看主要角色',
    exact: true,
  });
  const mainCount = work.characters.filter(
    (c) => c.spoiler === 'none' && c.roster_role === 'main',
  ).length;
  assert.equal(await panel.locator('input[type="search"]').count(), 0);
  assert.equal(await filter.getAttribute('aria-pressed'), 'true');
  assert.equal(await panel.locator('.catalog-character').count(), mainCount);
  assert.equal(
    await panel.locator('.catalog-cast-heading .catalog-filter').count(),
    1,
  );
  await filter.click();
  assert.equal(
    await panel.locator('.catalog-character').count(),
    work.characters.filter((c) => c.spoiler === 'none').length,
  );
  await filter.click();
  assert.equal(await panel.locator('.catalog-character').count(), mainCount);
  await panel.locator('.catalog-character').first().click();
  const dialog = page.locator('.catalog-character-dialog[open]');
  await dialog.getByText('人物档案', { exact: true }).waitFor();
  assert.equal(
    await dialog.getByRole('button', { name: '刷新资料', exact: true }).count(),
    1,
  );
  await dialog
    .getByText('这是隔离测试人物的完整介绍。', { exact: false })
    .waitFor();
  const backgrounds = await dialog.evaluate((element) => {
    const backdrop = getComputedStyle(element, '::backdrop');
    const portrait = getComputedStyle(
      element.querySelector('.catalog-full-portrait'),
    );
    return {
      backdrop: backdrop.backgroundColor,
      blur: backdrop.backdropFilter,
      image: portrait.backgroundImage,
    };
  });
  assert.equal(backgrounds.backdrop, 'rgba(0, 0, 0, 0)');
  assert.equal(backgrounds.blur, 'none');
  assert.equal(backgrounds.image, 'none');
  for (const viewport of [
    { width: 1440, height: 1100 },
    { width: 1024, height: 720 },
    { width: 480, height: 680 },
  ]) {
    await page.setViewportSize(viewport);
    await page.waitForTimeout(400);
    const bounds = await dialog.boundingBox();
    assert(
      Math.abs(bounds.x + bounds.width / 2 - viewport.width / 2) < 1,
      'character dialog must be horizontally centered',
    );
    assert(
      Math.abs(bounds.y + bounds.height / 2 - viewport.height / 2) < 1,
      'character dialog must be vertically centered',
    );
    assert(
      bounds.x >= 0 &&
        bounds.y >= 0 &&
        bounds.x + bounds.width <= viewport.width &&
        bounds.y + bounds.height <= viewport.height,
      'long character details must stay inside the viewport',
    );
  }
  await page.setViewportSize({ width: 1440, height: 1100 });
  await dialog.screenshot({
    path: resolve(evidence, 'full-character-sheet.png'),
  });
  await page.keyboard.press('Escape');
  assert(
    await panel
      .locator('.catalog-character')
      .first()
      .evaluate((e) => e === document.activeElement),
  );
  let layouts = 0;
  for (const theme of ['light', 'dark']) {
    await page.evaluate((theme) => window.setStoryTheme(theme), theme);
    for (const width of [480, 1100, 1440]) {
      await page.setViewportSize({ width, height: 1100 });
      for (const [name, key] of [
        ['简介', 'introduction'],
        ['人物', 'characters'],
        ['评分', 'ratings'],
      ]) {
        await select(name, key);
        await page
          .locator('.detail-tabs-row')
          .evaluate((e) => e.scrollIntoView({ block: 'start' }));
        await page.waitForTimeout(450);
        const bounds = await overview.evaluate((e) => ({
          overflow: e.scrollWidth > e.clientWidth + 1,
          outer: document.documentElement.scrollWidth > window.innerWidth,
          panel: document.querySelectorAll('.story-page').length,
        }));
        assert(
          !bounds.overflow && !bounds.outer,
          `${theme} ${width} ${key} overflow`,
        );
        assert.equal(bounds.panel, 1);
        if (key === 'introduction' && width === 1440)
          assert(
            await page
              .locator('.story-introduction')
              .evaluate(
                (e) =>
                  e.querySelector('aside').getBoundingClientRect().left >
                  e.querySelector('article').getBoundingClientRect().right,
              ),
          );
        if (width === 1440 || width === 480)
          await page.screenshot({
            path: resolve(evidence, `${theme}-${width}-${key}.png`),
          });
        layouts++;
      }
    }
  }
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.evaluate(() => window.setStoryTheme('dark'));
  await select('评分', 'ratings');
  await page
    .locator('.catalog-reviews')
    .screenshot({ path: resolve(evidence, 'dark-player-reviews.png') });
  for (const mode of ['full', 'light', 'reduced']) {
    await page.evaluate((mode) => window.setStoryMotion(mode), mode);
    await page.getByRole('tab', { name: '简介', exact: true }).focus();
    await page.keyboard.press('End');
    assert.equal(
      await page.evaluate(() => document.activeElement.id),
      'story-tab-ratings',
    );
    await page.keyboard.press('ArrowRight');
    await page.locator('#story-panel-introduction').waitFor();
    assert.equal(
      await page.evaluate(() => document.activeElement.id),
      'story-tab-introduction',
    );
    if (mode === 'reduced')
      assert.equal(
        await page
          .locator('.detail-overview-tabs')
          .evaluate((e) => getComputedStyle(e).transitionDuration),
        '0s',
      );
  }
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.evaluate(() => window.setStoryMotion('full'));
  await select('人物', 'characters');
  assert.equal(
    await page
      .locator('.catalog-character')
      .first()
      .evaluate((e) => getComputedStyle(e).animationName),
    'none',
  );
  await select('评分', 'ratings');
  assert.equal(
    await page
      .locator('.review-card')
      .first()
      .evaluate((e) => getComputedStyle(e).animationName),
    'none',
  );
  await page.getByRole('tab', { name: '截图', exact: true }).click();
  await page.locator('.detail-overview-tabs').waitFor({ state: 'hidden' });
  await page.getByRole('tab', { name: '概览', exact: true }).click();
  await page.locator('.detail-overview-tabs').waitFor();
  assert(
    await page.locator('.detail-tabs-row').evaluate((e) => {
      const main = e.querySelector('.detail-main-tabs').getBoundingClientRect();
      const sub = e
        .querySelector('.detail-overview-tabs')
        .getBoundingClientRect();
      return (
        Math.abs(main.top - sub.top) < 2 &&
        sub.left >= main.right &&
        Math.abs(sub.right - e.getBoundingClientRect().right) < 2
      );
    }),
  );
  // Platform-only imports must activate supplementary panels without a scraped Kun binding.
  for (const provider of ['steam', 'hikarifield']) {
    await page.evaluate((provider) => {
      window.storyCalls = [];
      window.updateStoryRecord({
        metadata: [
          {
            provider,
            remote_id: '123',
            field: 'title',
            value: JSON.stringify('官方平台名称'),
            cached: false,
            manually_edited: false,
            fetched_at: '2026-10-19T00:00:00Z',
          },
        ],
      });
    }, provider);
    await select('人物', 'characters');
    await page.locator('.catalog-character').first().waitFor();
    assert((await page.locator('.catalog-character').count()) > 0);
    await select('评分', 'ratings');
    await page.locator('.review-card').first().waitFor();
    await page.waitForFunction(() =>
      ['get_catalog_story', 'get_kun_ratings', 'get_catalog_reviews'].every(
        (command) => window.storyCalls.some((call) => call.command === command),
      ),
    );
    await page.evaluate(() => {
      window.storyCalls = [];
      // Preserve the ID and change only the platform's original title.
    });
    await page.evaluate(
      (provider) =>
        window.updateStoryRecord({
          metadata: [
            {
              provider,
              remote_id: '123',
              field: 'title',
              value: JSON.stringify('平台更新后的名称'),
              cached: false,
              manually_edited: false,
              fetched_at: '2026-10-19T00:00:00Z',
            },
          ],
        }),
      provider,
    );
    await page.waitForFunction(() =>
      ['get_kun_ratings', 'get_catalog_reviews'].every((command) =>
        window.storyCalls.some((call) => call.command === command),
      ),
    );
  }
  assert.deepEqual(errors, []);
  console.log(
    `作品概览分页：${layouts} 组布局、完整人物列表与档案、评分、短评剧透控制、分页、焦点与动画模式通过。截图：${evidence}`,
  );
} finally {
  await browser.close();
}
