import {
  createRouter,
  createWebHashHistory,
  type RouterHistory,
  type RouteRecordRaw,
} from 'vue-router';
import protocol from '../../shared/protocol.json';
const preview_pages: Record<
  string,
  NonNullable<RouteRecordRaw['component']>
> = {
  home: () => import('../views/PreviewHome.vue'),
  showroom: () => import('../views/Showroom.vue'),
  games: () => import('../views/PreviewGames.vue'),
  'game-detail': () => import('../views/GameDetailPage.vue'),
  activity: () => import('../views/Activity.vue'),
  saves: () => import('../views/Saves.vue'),
  settings: () => import('../views/PreviewSettings.vue'),
};
export const ROUTES: RouteRecordRaw[] = protocol.routes.map(
  (route): RouteRecordRaw => {
    if (route.name === 'showroom')
      return { name: route.name, path: route.path, redirect: { name: 'home' } };
    return {
      name: route.name,
      path: route.path,
      component: preview_pages[route.name],
      meta: {
        label: route.label,
        navigation: route.navigation,
        prototype: true,
      },
    };
  },
);
export const NAVIGATION = protocol.routes.filter((route) => route.navigation);
export function createAppRouter(
  history: RouterHistory = createWebHashHistory(),
) {
  return createRouter({
    history,
    routes: [...ROUTES, { path: '/:pathMatch(.*)*', redirect: '/' }],
  });
}
