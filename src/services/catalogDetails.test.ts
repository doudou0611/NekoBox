import { describe, expect, it } from 'vitest';
import { characterSheet, publicReviews } from './catalogDetails';
describe('full character sheets and public reviews', () => {
  it('reads official full character fields and prefers Chinese prose', () => {
    const sheet = characterSheet({
      gender: 'female',
      birthday: '08-12',
      height_cm: 160,
      weight_kg: 48,
      measurements: { bust_cm: 80, waist_cm: 55, hip_cm: 82 },
      intros: [
        { lang: 'ja', value: '日本語' },
        { lang: 'zh-Hans', value: '[b]人物[/b]<br>介绍' },
      ],
      traits: [
        { display_name: 'Kind', localized: { 'zh-Hans': { value: '温柔' } } },
      ],
      aliases: [{ value: '別名' }],
    });
    expect(sheet.introduction).toBe('人物\n介绍');
    expect(sheet.traits).toEqual(['温柔']);
    expect(sheet.aliases).toEqual(['別名']);
    expect(sheet.facts).toContainEqual({
      label: '三围',
      value: 'B 80 / W 55 / H 82',
    });
    expect(characterSheet({}).facts).toEqual([]);
  });
  it('validates work identity and keeps missing aspect scores absent instead of zero', () => {
    const review = {
      object: 'rating',
      id: '1',
      user_id: '12',
      work_id: '517',
      overall: 9,
      aspect_scores: { art: 8, replay_value: 7, story: null },
      spoiler_level: 'none',
      recommend: 'yes',
      work_state: { state: 'done', completion: 'all' },
      short_summary: '真实纯文本<script>example</script>',
    };
    const parsed = publicReviews(
      [null, { ...review, work_id: '999' }, { ...review, overall: 11 }, review],
      '517',
    );
    expect(parsed).toHaveLength(1);
    expect(parsed[0]?.aspects.find((a) => a.key === 'art')?.score).toBe(8);
    expect(
      parsed[0]?.aspects.find((a) => a.key === 'replay_value')?.score,
    ).toBe(7);
    expect(parsed[0]?.aspects.find((a) => a.key === 'story')?.score).toBeNull();
    expect(parsed[0]?.completion).toBe('全线通关');
    expect(parsed[0]?.spoiler).toBe(false);
    expect(
      publicReviews([{ ...review, spoiler_level: 'unknown' }], '517')[0]
        ?.spoiler,
    ).toBe(true);
  });
});
