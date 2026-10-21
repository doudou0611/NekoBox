import { describe, expect, it } from 'vitest';
import { PREVIEW_GAMES } from '../preview/data';
import { gamePassage } from './gamePassage';
const game = { ...PREVIEW_GAMES[0]!, description: '' };
describe('welcome passages from existing game introductions', () => {
  it('prefers an independent quotation with the correct game attribution', () => {
    expect(
      gamePassage({
        ...game,
        description:
          '故事从一封没有名字的信开始。\n「无论潮汐来去，我都会在这里等你。」',
      }),
    ).toEqual({
      game_id: game.game_id,
      title: game.title,
      text: '无论潮汐来去，我都会在这里等你。',
      kind: 'quotation',
    });
  });
  it('does not label narrative prose or inline quoted concepts as dialogue', () => {
    expect(
      gamePassage({
        ...game,
        description:
          '在名叫「星之梦」的城市里，他们开启新的旅程。后来发生了其他故事。',
      }),
    ).toMatchObject({
      kind: 'excerpt',
      text: '在名叫「星之梦」的城市里，他们开启新的旅程。',
    });
  });
  it('uses source block quotes and HTML entities without executable markup', () => {
    expect(
      gamePassage({
        ...game,
        description:
          '<script>fake()</script><blockquote>&quot;We will meet again by the sea.&quot;</blockquote>',
      }),
    ).toMatchObject({
      kind: 'quotation',
      text: 'We will meet again by the sea.',
    });
    expect(
      gamePassage({
        ...game,
        description: '[quote]无论潮汐来去，我都会在这里等你。[/quote]',
      })?.kind,
    ).toBe('quotation');
  });
  it('does not expose explicitly marked spoiler quotations', () => {
    expect(
      gamePassage({
        ...game,
        description:
          '他们一起等待来自大海的回信。\n[spoiler]「这句含有结局内容，不能成为欢迎语。」[/spoiler]',
      }),
    ).toMatchObject({ kind: 'excerpt', text: '他们一起等待来自大海的回信。' });
  });
  it('keeps manual removals empty and never uses another game detail', () => {
    const original = { ...game, description: '他们一起等待来自大海的回信。' };
    expect(
      gamePassage(original, { id: game.game_id, description: null })?.kind,
    ).toBe('empty');
    expect(
      gamePassage(original, {
        id: 'other',
        description: '「这句台词不属于正在展示的游戏作品。」',
      })?.kind,
    ).toBe('excerpt');
    expect(
      gamePassage({
        ...game,
        description: '尚未填写作品简介。当前资料来自本地目录与手动配置。',
      })?.kind,
    ).toBe('empty');
    expect(gamePassage()).toBeNull();
  });
  it('keeps long source text intact for the visual fade without adding ellipses', () => {
    const text = '🌊潮汐'.repeat(80);
    const result = gamePassage({ ...game, description: text });
    expect(result!.text).toBe(text);
    expect(result!.kind).toBe('excerpt');
  });
});
