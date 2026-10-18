import { afterEach, expect, it } from 'vitest';
import { metadataCandidateTitle, titlePreferences } from './titlePreferences';
import type { MetadataCandidate } from '../types/domain';

const candidate: MetadataCandidate = {
  provider: 'kun',
  remote_id: '517',
  title: '来源默认名称',
  title_ja: 'アマカノ２＋',
  title_zh: '甜蜜女友2+',
  title_en: 'Amakano 2+',
  confidence: 1,
  matched_fields: [],
  explanation: '',
  fetched_at: '',
  cached: false,
};
afterEach(() => {
  titlePreferences.primary = 'japanese';
});

it('candidate names follow the primary language and react to setting changes', () => {
  for (const [language, expected] of [
    ['japanese', 'アマカノ２＋'],
    ['chinese', '甜蜜女友2+'],
    ['english', 'Amakano 2+'],
  ] as const) {
    titlePreferences.primary = language;
    expect(metadataCandidateTitle(candidate)).toBe(expected);
  }
  expect(candidate.title).toBe('来源默认名称');
});

it('missing candidate languages use the same fallback order as library names', () => {
  titlePreferences.primary = 'chinese';
  expect(metadataCandidateTitle({ ...candidate, title_zh: null })).toBe(
    'Amakano 2+',
  );
  expect(
    metadataCandidateTitle({ ...candidate, title_zh: ' ', title_en: null }),
  ).toBe('アマカノ２＋');
});

it('legacy candidates retain their default title without inferring subtitle language', () => {
  expect(
    metadataCandidateTitle({
      ...candidate,
      title_ja: null,
      title_zh: null,
      title_en: null,
      subtitle: '不明语言别名',
    }),
  ).toBe('来源默认名称');
});
