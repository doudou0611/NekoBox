import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

// Audit the real mounted components covered by the shared material contract.
const selectors = readFileSync(
  new URL('../src/content-cards.css', import.meta.url),
  'utf8',
).match(/:root\s+body\s+:is\(([\s\S]*?)\)\s*\{/)[1];

export async function checkCardMaterial(page, context) {
  const result = await page.evaluate((selectors) => {
    const reference = document.createElement('div');
    reference.className = 'content-card';
    reference.hidden = true;
    document.body.append(reference);
    const material = (element) => {
      const style = getComputedStyle(element);
      return {
        color: style.backgroundColor,
        image: style.backgroundImage,
        radius: style.borderRadius,
      };
    };
    const expected = material(reference);
    reference.remove();
    return {
      expected,
      cards: [...document.querySelectorAll(selectors)].map((element) => ({
        name: element.className,
        ...material(element),
      })),
    };
  }, selectors);
  assert(result.expected.image.includes('linear-gradient'), context);
  for (const { name, ...actual } of result.cards) {
    assert.deepEqual(actual, result.expected, `${context}: ${name}`);
  }
  return result.cards.length;
}
