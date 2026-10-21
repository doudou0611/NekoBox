<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router';
import { selectGalleryGroup } from './services/groupNavigation';
import { NAVIGATION } from './router';
import {
  preview,
  clearPreviewTimers,
  desktop,
  local,
  notify,
  refreshLibrary,
  refreshDisplayedTitles,
} from './stores/library';
import LocalImport from './components/LocalImport.vue';
import MetadataRefreshWorkspace from './components/MetadataRefreshWorkspace.vue';
import SteamImport from './components/SteamImport.vue';
import { subscribeEvent } from './services/events';
const events_abort = new AbortController();
import { useMotionPolicy } from './composables/useMotionPolicy';
import { useDesktopMaterial } from './composables/useDesktopMaterial';
import { usePreviewAppearance } from './composables/usePreviewAppearance';
import {
  useSidebarLayout,
  sidebar_layout,
} from './composables/useSidebarLayout';
import {
  DEFAULT_SIDEBAR_WIDTH,
  DEFAULT_TOP_RATIO,
} from './preview/sidebarLayout';
import { useSharedTransitionHost } from './composables/useSharedTransition';
import PreviewIcon from './components/preview/PreviewIcon.vue';
import SidebarGameGroups from './components/preview/SidebarGameGroups.vue';
import PreviewFeedback from './components/preview/PreviewFeedback.vue';
import GameDragOverlay from './components/GameDragOverlay.vue';
import { gameDrag } from './services/gameDrag';
import { showroom } from './stores/showroom';
import SharedTransitionLayer from './components/preview/SharedTransitionLayer.vue';
import AccountDialog from './components/AccountDialog.vue';
import { accountDialog, openAccountDialog } from './stores/accountDialog';
import { refreshHikariAccount } from './stores/hikarinagiAccount';
import SidebarDock from './components/SidebarDock.vue';
import HikariFieldFolderDialog from './components/HikariFieldFolderDialog.vue';
import OwnedMetadataDialog from './components/OwnedMetadataDialog.vue';
import { ownedMetadata } from './stores/ownedMetadata';
import {
  hikariField,
  loadHikariField,
  refreshOwnedHikariField,
  startHikariPolling,
  stopHikariPolling,
} from './stores/hikariField';
import { refreshBangumi } from './stores/bangumi';
import {
  appSettings,
  loadAppSettings,
  saveAppSettings,
} from './stores/settings';
import { titlePreferences } from './services/titlePreferences';
import { global_glass_enabled } from './composables/useDesktopMaterial';
import { startBackupPolling, stopBackupPolling } from './stores/backupTasks';
import { pollMetadataRefresh } from './stores/metadataRefresh';
import { checkStartupUpdate, updates } from './stores/updates';
import StartupUpdateNotice from './components/StartupUpdateNotice.vue';
import WindowCloseDialog from './components/WindowCloseDialog.vue';
import { useTypography } from './composables/useTypography';
import {
  startup,
  finishStartup,
  failStartup,
  setStartupRetry,
} from './stores/startup';
// Startup preparation has already loaded native preferences; apply them before
// registering persistence watchers so stale local appearance cannot be saved back.
if (desktop && appSettings.loaded) {
  preview.theme = appSettings.value.theme;
  preview.palette = appSettings.value.palette;
  global_glass_enabled.value = appSettings.value.glass_enabled;
}
const router = useRouter();
let playtimeTimer: ReturnType<typeof setInterval> | undefined;
let startupUpdateTimer: ReturnType<typeof setTimeout> | undefined;
let refreshInFlight = false;
// Font/settings preparation is already bounded in main.ts. A timed-out read
// must not become an unbounded dependency again; loaded settings only wait for routing.
const startupSettingsReady = ref(!desktop || !appSettings.loaded);
setStartupRetry(() => {
  void refreshLibrary();
});
watch(
  [
    () => startup.phase,
    () => local.loading,
    () => local.status,
    () => local.error,
    startupSettingsReady,
    () => showroom.transitioning,
  ],
  async () => {
    if (
      !startup.active ||
      startup.phase !== 'library' ||
      local.loading ||
      !startupSettingsReady.value
    )
      return;
    if (!local.status) {
      if (local.error) failStartup(local.error);
      return;
    }
    // Reveal the chosen startup view after its expansion, rather than flashing
    // the regular home layout beneath the startup cover.
    if (showroom.transitioning) return;
    try {
      await router.isReady();
      await nextTick();
      if (
        startup.active &&
        startup.phase === 'library' &&
        local.status &&
        !local.loading &&
        !showroom.transitioning
      )
        finishStartup();
    } catch {
      failStartup('首屏暂时无法显示，请重新读取游戏库。');
    }
  },
  { flush: 'post' },
);
function setPlaytimeTimer() {
  clearInterval(playtimeTimer);
  if (!desktop) return;
  playtimeTimer = setInterval(async () => {
    if (document.hidden || refreshInFlight) return;
    refreshInFlight = true;
    try {
      await refreshLibrary();
    } finally {
      refreshInFlight = false;
    }
  }, appSettings.value.ui_refresh_seconds * 1000);
}
watch(() => appSettings.value.ui_refresh_seconds, setPlaytimeTimer);
watch(titlePreferences, () => {
  if (desktop) void refreshLibrary();
  else refreshDisplayedTitles();
});
watch(
  [
    () => preview.theme,
    () => preview.palette,
    () => global_glass_enabled.value,
  ],
  ([theme, palette, glass]) => {
    if (!desktop || !appSettings.loaded) return;
    if (
      theme === appSettings.value.theme &&
      palette === appSettings.value.palette &&
      glass === appSettings.value.glass_enabled
    )
      return;
    void saveAppSettings(
      {
        ...appSettings.value,
        theme,
        palette,
        glass_enabled: glass,
      },
      ['theme', 'palette', 'glass_enabled'],
    ).catch(() => notify('外观设置保存失败。'));
  },
);

const route = useRoute();
const expanded = ref(true);
async function openLibrary() {
  selectGalleryGroup();
  await nextTick();
  window.scrollTo({ top: 0 });
}
const upper_navigation = NAVIGATION.filter(
  (item) => !['settings', 'saves'].includes(item.name),
);
const {
  panels,
  width,
  bounds,
  partition,
  dragging,
  beginResize,
  moveResize,
  endResize,
  onResizeKey,
} = useSidebarLayout();
usePreviewAppearance();
useTypography();
useMotionPolicy();
useDesktopMaterial();
useSharedTransitionHost(router);
async function focusSearch() {
  await router.push({ name: 'games' });
  await nextTick();
  document.querySelector<HTMLInputElement>('[data-library-search]')?.focus();
}
function onShortcut(event: KeyboardEvent) {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
    event.preventDefault();
    void focusSearch();
  }
}
function preventDesktopContextMenu(event: MouseEvent) {
  event.preventDefault();
}
onMounted(() => {
  window.addEventListener('keydown', onShortcut);
  if (desktop)
    document.addEventListener('contextmenu', preventDesktopContextMenu);
  // Render the library first; updates never join its startup dependency chain.
  if (desktop)
    startupUpdateTimer = setTimeout(() => void checkStartupUpdate(), 1500);
  void loadAppSettings()
    .then(async () => {
      if (route.path === '/' && !route.query.panel) {
        if (appSettings.value.startup_page === 'games')
          await router.replace({ name: 'games' });
        else if (appSettings.value.startup_page === 'immersive') {
          showroom.startupImmersive = true;
          await nextTick();
        }
      }
      if (desktop) {
        preview.theme = appSettings.value.theme;
        preview.palette = appSettings.value.palette;
        global_glass_enabled.value = appSettings.value.glass_enabled;
        void pollMetadataRefresh();
        startBackupPolling();
      }
      setPlaytimeTimer();
    })
    .catch((cause) =>
      notify(cause instanceof Error ? cause.message : '无法读取启动设置。'),
    )
    .finally(() => {
      startupSettingsReady.value = true;
    });
  void refreshLibrary();
  void loadHikariField().then(() => {
    if (hikariField.account.status === 'authenticated')
      void refreshOwnedHikariField();
  });
  if (desktop) startHikariPolling();
  void refreshBangumi();
  void refreshHikariAccount();
  if (desktop)
    void subscribeEvent(
      'session_ended',
      (event) => {
        void refreshLibrary();
        if (event.payload.save_backup_error)
          notify(`退出后存档备份：${event.payload.save_backup_error}`);
      },
      events_abort.signal,
    ).catch(() => {});
  if (desktop)
    void subscribeEvent(
      'backup_created',
      (event) => {
        if (
          ['before_launch', 'after_exit'].includes(
            event.payload.creation_reason,
          )
        )
          notify(
            `${event.payload.creation_reason === 'before_launch' ? '启动前' : '退出后'}存档快照已保存。`,
          );
      },
      events_abort.signal,
    ).catch(() => {});
});
onUnmounted(() => {
  clearInterval(playtimeTimer);
  clearTimeout(startupUpdateTimer);
  stopBackupPolling();
  stopHikariPolling();
  window.removeEventListener('keydown', onShortcut);
  if (desktop)
    document.removeEventListener('contextmenu', preventDesktopContextMenu);
  events_abort.abort();
  setStartupRetry();
  clearPreviewTimers();
});
</script>
<template>
  <div
    class="exhibition-app"
    :data-game-dragging="Boolean(gameDrag)"
    :class="{
      'rail-expanded': expanded,
      'is-resizing': Boolean(dragging),
      'showroom-active': ['home', 'showroom'].includes(String(route.name)),
      'showroom-immersive':
        showroom.immersive && ['home', 'showroom'].includes(String(route.name)),
    }"
    :style="{
      '--rail-user-width': `${expanded ? width : 84}px`,
      '--sidebar-top-size': `${partition.top}px`,
    }"
  >
    <div class="app-ambience" aria-hidden="true"></div>
    <aside
      id="navigation-rail"
      class="navigation-rail"
      aria-label="展厅导航与游戏总览"
      :inert="
        (showroom.immersive || showroom.transitioning) &&
        ['home', 'showroom'].includes(String(route.name))
      "
    >
      <div ref="panels" class="sidebar-panels">
        <div id="sidebar-navigation" class="rail-upper">
          <button
            class="exhibition-mark"
            type="button"
            :aria-label="expanded ? '收起游戏总览侧栏' : '展开游戏总览侧栏'"
            :title="expanded ? '收起游戏总览侧栏' : '展开游戏总览侧栏'"
            :aria-expanded="expanded"
            aria-controls="sidebar-game-overview"
            @click="
              endResize();
              expanded = !expanded;
            "
          >
            <img
              class="app-brand-icon"
              src="/brand/nekobox.png"
              alt=""
              width="40"
              height="40"
            /><span v-if="expanded">NekoBox</span>
          </button>
          <nav class="primary-navigation" aria-label="主导航">
            <RouterLink
              v-for="item in upper_navigation"
              :key="item.name"
              :to="{ name: item.name }"
              :aria-label="item.label"
              :class="{
                'is-selected':
                  (route.name === item.name &&
                    (item.name !== 'games' ||
                      !preview.gallery_state.collection_id)) ||
                  (item.name === 'games' &&
                    route.name === 'game-detail' &&
                    !preview.gallery_state.collection_id),
              }"
              @click="item.name === 'games' && openLibrary()"
            >
              <PreviewIcon :name="item.name" :size="21" /><span>{{
                item.label
              }}</span>
            </RouterLink>
          </nav>
        </div>
        <div
          class="sidebar-splitter"
          role="separator"
          tabindex="0"
          aria-label="导航与游戏列表占比"
          aria-orientation="horizontal"
          aria-controls="sidebar-navigation sidebar-game-overview"
          :aria-valuemin="
            Math.round((partition.min / partition.available) * 100)
          "
          :aria-valuemax="
            Math.round((partition.max / partition.available) * 100)
          "
          :aria-valuenow="
            Math.round((partition.top / partition.available) * 100)
          "
          :aria-valuetext="`导航占 ${Math.round((partition.top / partition.available) * 100)}%`"
          title="拖动调整上下占比；方向键调整，双击恢复"
          @pointerdown="beginResize('split', $event)"
          @pointermove="moveResize"
          @pointerup="endResize"
          @pointercancel="endResize"
          @lostpointercapture="endResize"
          @keydown="onResizeKey('split', $event)"
          @dblclick="sidebar_layout.top_ratio = DEFAULT_TOP_RATIO"
        ></div>
        <SidebarGameGroups :expanded="expanded" />
      </div>
      <div class="rail-bottom">
        <SidebarDock :expanded="expanded" @account="openAccountDialog()" />
      </div>
      <div
        v-if="expanded"
        class="sidebar-width-handle"
        role="separator"
        tabindex="0"
        aria-label="侧栏宽度"
        aria-orientation="vertical"
        aria-controls="navigation-rail main-content"
        :aria-valuemin="bounds.min"
        :aria-valuemax="bounds.max"
        :aria-valuenow="Math.round(width)"
        :aria-valuetext="`${Math.round(width)} 像素`"
        title="拖动调整侧栏宽度；方向键调整，双击恢复"
        @pointerdown="beginResize('width', $event)"
        @pointermove="moveResize"
        @pointerup="endResize"
        @pointercancel="endResize"
        @lostpointercapture="endResize"
        @keydown="onResizeKey('width', $event)"
        @dblclick="sidebar_layout.width = DEFAULT_SIDEBAR_WIDTH"
      ></div>
    </aside>
    <div class="exhibition-main">
      <main id="main-content" class="route-stage">
        <LocalImport />
        <MetadataRefreshWorkspace />
        <SteamImport />
        <OwnedMetadataDialog v-if="ownedMetadata.open" />
        <p v-if="desktop && local.error" class="page-content" role="alert">
          {{ local.error }}
          <button class="quiet-button" @click="refreshLibrary()">
            重试连接
          </button>
        </p>
        <RouterView v-slot="{ Component, route: current_route }">
          <Transition name="page">
            <component
              :is="Component"
              :key="
                current_route.name === 'game-detail'
                  ? `detail:${String(current_route.params.game_id)}`
                  : String(current_route.name)
              "
            />
          </Transition>
        </RouterView>
      </main>
    </div>
    <SharedTransitionLayer /><PreviewFeedback /><GameDragOverlay />
    <WindowCloseDialog />
    <StartupUpdateNotice
      :visible="updates.notice && route.name !== 'settings'"
    />
    <HikariFieldFolderDialog v-if="hikariField.folder_game" />
    <AccountDialog
      v-if="accountDialog.open"
      :initial-provider="accountDialog.provider"
      @close="accountDialog.open = false"
    />
  </div>
</template>

<style scoped>
.exhibition-app {
  --rail-width: var(--rail-user-width) !important;
}
/* The sidebar stays still while the cover expands over it. */
:global(:root[data-motion='reduced']) .navigation-rail,
:global(:root[data-motion='reduced']) .exhibition-main {
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .showroom-active .navigation-rail,
  .showroom-active .exhibition-main {
    transition: none;
  }
}
.navigation-rail {
  padding: var(--space-24) var(--space-12) var(--space-20);
  overflow: hidden;
}
.sidebar-panels {
  display: grid;
  grid-template-rows: minmax(0, var(--sidebar-top-size)) 12px minmax(0, 1fr);
  flex: 1;
  width: 100%;
  min-height: 0;
}
.rail-upper {
  display: flex;
  flex-direction: column;
  min-height: 0;
}
.rail-upper nav {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
}
.sidebar-panels :deep(.sidebar-groups) {
  margin-top: 0;
  padding-top: var(--space-12);
  border-top: 0;
}
.rail-bottom {
  padding-top: var(--space-12);
}
.sidebar-splitter,
.sidebar-width-handle {
  position: relative;
  touch-action: none;
}
.sidebar-splitter {
  width: 100%;
  cursor: row-resize;
}
.sidebar-splitter::after {
  content: '';
  position: absolute;
  inset: 5px 0;
  background: var(--border-strong);
  border-radius: var(--radius-pill);
}
.sidebar-width-handle {
  position: absolute;
  inset: 0 0 0 auto;
  width: 8px;
  cursor: col-resize;
}
.sidebar-width-handle::after {
  content: '';
  position: absolute;
  inset: 0 0 0 auto;
  width: 2px;
  background: transparent;
}
.sidebar-splitter:hover::after,
.sidebar-splitter:focus-visible::after,
.sidebar-width-handle:hover::after,
.sidebar-width-handle:focus-visible::after {
  background: var(--accent);
}
.sidebar-width-handle:focus-visible {
  outline-offset: -3px;
}
.is-resizing,
.is-resizing :deep(*) {
  user-select: none;
}
.is-resizing .navigation-rail,
.is-resizing .exhibition-main,
.is-resizing .app-ambience {
  transition: none !important;
}
.exhibition-mark {
  flex-shrink: 0;
  height: 48px;
  margin-bottom: var(--space-24);
  justify-content: flex-start;
  padding: 0 var(--space-12);
  border: 0;
  background: transparent;
  color: var(--text);
  text-align: left;
}
.exhibition-mark:hover {
  color: var(--accent-ink, var(--accent));
}
.navigation-rail nav,
.rail-bottom {
  flex-shrink: 0;
  gap: var(--space-8);
  align-items: stretch;
}
.navigation-rail nav a,
.rail-bottom > a {
  flex-direction: row;
  justify-content: flex-start;
  width: 100%;
  min-height: 44px;
  padding: var(--space-8) var(--space-12);
  gap: var(--space-12);
  font-size: var(--type-small);
}
.exhibition-app:not(.rail-expanded) .exhibition-mark {
  justify-content: center;
  padding: 0;
}
.exhibition-app:not(.rail-expanded) .navigation-rail nav,
.exhibition-app:not(.rail-expanded) .rail-bottom {
  align-items: center;
}
.exhibition-app:not(.rail-expanded) .navigation-rail nav a,
.exhibition-app:not(.rail-expanded) .rail-bottom > a {
  justify-content: center;
  width: 56px;
  padding: var(--space-8);
}
.exhibition-app:not(.rail-expanded) .navigation-rail nav a span,
.exhibition-app:not(.rail-expanded) .rail-bottom > a span {
  display: none;
}
@media (max-width: 800px) {
  .rail-expanded .exhibition-mark span,
  .rail-expanded .navigation-rail nav a span,
  .rail-expanded .rail-bottom > a span {
    display: inline;
  }
  .rail-expanded .navigation-rail nav a,
  .rail-expanded .rail-bottom > a {
    width: auto;
    flex-direction: row;
    padding: var(--space-8) var(--space-12);
  }
}
</style>
