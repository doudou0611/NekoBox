// Stress the score summary with more sources than today's catalog supplies.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { chromium } from '../.tools/browser-check/node_modules/playwright/index.mjs';
const base = process.env.PREVIEW_URL || 'http://127.0.0.1:1420';
assert(['127.0.0.1', 'localhost'].includes(new URL(base).hostname));
await mkdir('.tools/community-summary-evidence', { recursive: true });
const browser = await chromium.launch({
  headless: true,
  executablePath:
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
});
try {
  const page = await browser.newPage({
    viewport: { width: 1280, height: 900 },
  });
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const source = await (
    await page.request.get(`${base}/src/components/CommunityScoreSummary.vue`)
  ).text();
  const vue = source.match(/from "([^"]*\/vue\.js[^"]*)"/)?.[1];
  assert(vue);
  await page.route(`${base}/__score_layout__`, (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><html><body style="padding:40px"><div id="test"></div><script type="module">import {createApp,h,ref} from '${vue}'; import Summary from '/src/components/CommunityScoreSummary.vue'; import '/src/style.css'; const rows=ref([]); window.setCount=(n)=>rows.value=Array.from({length:n},(_,i)=>({source:'fixture-'+i,label:'测试社区 '+i,mark:String(i+1),score:7.5,scale:10,voteCount:100,distribution:[],stats:{},tags:[]})); createApp({render:()=>h('aside',{style:'container:community-wall / inline-size;width:var(--test-width,380px);padding:20px;border:1px solid var(--border);border-radius:20px;background:var(--surface)'},[h(Summary,{ratings:rows.value})])}).mount('#test'); window.setCount(6);</script></body></html>`,
    }),
  );
  await page.goto(`${base}/__score_layout__`);
  await page.waitForFunction(() => window.setCount);
  let checks = 0;
  for (const theme of ['dark', 'light'])
    for (const width of [260, 320, 380, 480, 850])
      for (const scale of [1, 1.25])
        for (const count of [5, 6, 7, 10]) {
          await page.evaluate(
            ({ theme, width, scale, count }) => {
              document.documentElement.dataset.theme = theme;
              document.documentElement.style.setProperty(
                '--test-width',
                width + 'px',
              );
              document.documentElement.style.setProperty('--font-scale', scale);
              window.setCount(count);
            },
            { theme, width, scale, count },
          );
          await page.waitForTimeout(30);
          const result = await page
            .locator('.community-score-summary')
            .evaluate((card) => {
              const frame = card.getBoundingClientRect();
              const number = card
                .querySelector('.score-summary-number')
                .getBoundingClientRect();
              const context = card
                .querySelector('.score-summary-context')
                .getBoundingClientRect();
              const marks = [
                ...card.querySelectorAll('.score-summary-marks > span'),
              ].map((el) => el.getBoundingClientRect());
              return {
                overflow: card.scrollWidth > card.clientWidth + 1,
                overlap:
                  number.right > context.left + 1 &&
                  number.bottom > context.top + 1 &&
                  number.top < context.bottom - 1,
                escaped: marks.some(
                  (r) => r.left < frame.left || r.right > frame.right,
                ),
                columns: getComputedStyle(
                  card.querySelector('.score-summary-main'),
                ).gridTemplateColumns,
              };
            });
          assert(
            !result.overflow && !result.overlap && !result.escaped,
            JSON.stringify({ theme, width, scale, count, result }),
          );
          checks++;
        }
  await page.evaluate(() => {
    document.documentElement.style.setProperty('--test-width', '380px');
    document.documentElement.style.setProperty('--font-scale', '1');
    window.setCount(7);
  });
  await page.screenshot({
    path: '.tools/community-summary-evidence/seven-sources.png',
  });
  assert.deepEqual(errors, []);
  console.log(
    `通过：${checks} 组宽度 / 字号 / 主题 / 5–10 来源布局，无重叠或溢出`,
  );
} finally {
  await browser.close();
}
