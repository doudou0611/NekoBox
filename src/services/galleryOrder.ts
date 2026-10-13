import type { PreviewGame } from '../preview/data';
import { sortGames } from './gameQuery';
import { query } from '../stores/library';
import {
  appSettings,
  loadAppSettings,
  saveAppSettings,
} from '../stores/settings';

export const gallerySortOptions = [
  {
    value: 'manual',
    label: '自由排列',
    hint: '拖动封面，安排自己的展廊',
    icon: 'grid',
  },
  {
    value: 'recent',
    label: '最近添加',
    hint: '新加入的故事先相遇',
    icon: 'plus',
  },
  {
    value: 'oldest',
    label: '最早添加',
    hint: '从最初的收藏开始',
    icon: 'clock',
  },
  { value: 'title', label: '作品名称', hint: '按名称依次排列', icon: 'search' },
  {
    value: 'playtime',
    label: '游玩时长',
    hint: '陪伴最久的作品在前',
    icon: 'clock',
  },
  {
    value: 'played',
    label: '最近游玩',
    hint: '回到刚刚离开的世界',
    icon: 'play',
  },
  {
    value: 'release',
    label: '发售日期',
    hint: '较新的作品在前',
    icon: 'calendar',
  },
] as const;
export type GallerySort = (typeof gallerySortOptions)[number]['value'];
export function galleryMode(
  scope: string,
  fallback: GallerySort = 'recent',
): GallerySort {
  const mode = appSettings.value.gallery_sort?.[scope];
  return (
    gallerySortOptions.find((option) => option.value === mode)?.value ??
    fallback
  );
}
export function orderGallery(
  games: PreviewGame[],
  scope: string,
  fallback: GallerySort = 'recent',
) {
  const mode = galleryMode(scope, fallback);
  const base = sortGames(
    games,
    query({
      sort:
        mode === 'title'
          ? 'title'
          : mode === 'playtime'
            ? 'playtime'
            : mode === 'played'
              ? 'last_played_at'
              : 'added_at',
      direction: mode === 'title' || mode === 'oldest' ? 'asc' : 'desc',
    }),
  );
  if (mode === 'release')
    return base.sort((a, b) =>
      (b.release_date ?? b.year).localeCompare(a.release_date ?? a.year),
    );
  if (mode !== 'manual') return base;
  const ids = appSettings.value.sidebar_game_order?.[`gallery:${scope}`] ?? [];
  const ranks = new Map(ids.map((id, index) => [id, index]));
  return base.sort(
    (a, b) =>
      (ranks.get(a.game_id) ?? ids.length) -
      (ranks.get(b.game_id) ?? ids.length),
  );
}
let pending: Promise<unknown> = Promise.resolve();
export function saveGalleryOrder(
  scope: string,
  mode: GallerySort,
  ids?: string[],
) {
  const operation = pending
    .catch(() => {})
    .then(async () => {
      await loadAppSettings();
      await saveAppSettings(
        {
          ...appSettings.value,
          gallery_sort: { ...appSettings.value.gallery_sort, [scope]: mode },
          sidebar_game_order: ids
            ? {
                ...appSettings.value.sidebar_game_order,
                [`gallery:${scope}`]: [...new Set(ids)],
              }
            : appSettings.value.sidebar_game_order,
        },
        ids ? ['gallery_sort', 'sidebar_game_order'] : ['gallery_sort'],
      );
    });
  pending = operation;
  return operation;
}
