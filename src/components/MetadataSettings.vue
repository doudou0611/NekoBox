<script setup lang="ts">
import SettingsSection from './settings/SettingsSection.vue';
import { computed, onMounted, ref } from 'vue';
import MetadataFieldPlan from './MetadataFieldPlan.vue';
import {
  providerLabels,
  metadataFields,
  fieldProviders,
  type MetadataField,
  type MetadataConfig,
} from '../services/metadataPolicy';
import type { MetadataProvider } from '../services/metadataScraper';
import SettingsSwitch from './settings/SettingsSwitch.vue';
import { WebviewWindow } from '@tauri-apps/api/webviewWindow';
import { api, desktop, errorText, notify } from '../stores/library';
import {
  metadataSources,
  loadMetadataSources,
  saveMetadataConfig,
  metadataConfig,
} from '../stores/metadataSources';
const sourceBusy = ref(false);
const saveState = ref('');
function editableConfig(): MetadataConfig {
  const config = metadataConfig();
  const fallback = config.sources
    .filter((s) => s.enabled)
    .map((s) => s.provider);
  for (const field of metadataFields)
    config.field_orders[field.key] ??= fallback.filter((p) =>
      fieldProviders[field.key].includes(p),
    );
  // Explicit field lists replace the legacy global enable switches.
  config.sources.forEach((source) => {
    source.enabled = true;
  });
  return config;
}
const orders = computed(() => editableConfig().field_orders);
const waitSeconds = computed(() =>
  Object.values(metadataSources.source_timeouts).length
    ? Math.max(...Object.values(metadataSources.source_timeouts))
    : 15,
);
const waitOptions = computed(() =>
  [...new Set([5, 10, 15, 30, 60, 120, waitSeconds.value])].sort(
    (a, b) => a - b,
  ),
);
async function changeConfig(config: MetadataConfig) {
  if (sourceBusy.value) return;
  sourceBusy.value = true;
  error.value = '';
  saveState.value = '正在保存…';
  try {
    await saveMetadataConfig(config);
    saveState.value = '已保存';
  } catch (cause) {
    error.value = errorText(cause);
    saveState.value = '保存失败';
  } finally {
    sourceBusy.value = false;
  }
}
function changeScraper(event: Event) {
  const config = editableConfig();
  config.scraper = (event.target as HTMLSelectElement)
    .value as MetadataConfig['scraper'];
  void changeConfig(config);
}
function changeOrder(field: MetadataField, order: MetadataProvider[]) {
  const config = editableConfig();
  config.field_orders[field] = order;
  void changeConfig(config);
}
function changeTimeout(event: Event) {
  const config = editableConfig();
  const seconds = Number((event.target as HTMLSelectElement).value);
  config.source_timeouts = Object.fromEntries(
    config.sources.map((s) => [s.provider, seconds]),
  );
  void changeConfig(config);
}
const token = ref('');
const has_token = ref(false);
const clear = ref(false);
const busy = ref(false);
const loaded = ref(false);
const error = ref('');
const result = ref('');
function openVndbTokenPage() {
  if (!desktop) return;
  const window = new WebviewWindow(`vndb-token-${crypto.randomUUID()}`, {
    url: 'https://vndb.org/u/tokens',
    title: 'VNDB API Token',
    width: 900,
    height: 720,
  });
  void window.once('tauri://error', () => {
    error.value = '无法打开 VNDB 官方 Token 页面，请稍后重试。';
  });
}
async function load() {
  if (!desktop) return;
  busy.value = true;
  error.value = '';
  try {
    has_token.value = (await api('get_vndb_settings', {})).has_api_token;
    loaded.value = true;
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
async function save(test = false) {
  if (!desktop || busy.value || !loaded.value) return;
  busy.value = true;
  error.value = '';
  result.value = '';
  try {
    has_token.value = (
      await api('save_vndb_settings', {
        api_token: token.value.trim() || null,
        clear_api_token: clear.value,
      })
    ).has_api_token;
    token.value = '';
    clear.value = false;
    if (test) {
      const account = await api('test_vndb_connection', {});
      result.value = `VNDB 授权有效 · ${account.username}`;
    }
    notify(test ? 'VNDB 授权验证成功。' : '元数据设置已保存。');
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
async function testHikarinagi() {
  if (!desktop || busy.value) return;
  busy.value = true;
  error.value = '';
  result.value = '';
  try {
    if (await api('test_hikarinagi_connection', {}))
      result.value = 'Hikarinagi 元数据连接成功。';
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
onMounted(() => {
  void load();
  void loadMetadataSources().catch((cause) => (error.value = errorText(cause)));
});
</script>
<template>
  <SettingsSection
    id="metadata-settings"
    title="刮削器与混合策略"
    description="为每一项资料挑选最合适的来源，让作品信息按你的偏好呈现。"
  >
    <form class="settings-card" @submit.prevent="save()">
      <div class="scraper-intro">
        <div>
          <p class="eyebrow">METADATA STUDIO</p>
          <h4>让每一份资料各取所长</h4>
          <p class="settings-note">
            Mixed
            为不同字段使用独立的来源顺序，缺少资料或连接超时会自动尝试下一来源。
          </p>
        </div>
        <span class="policy-saved" role="status">{{
          saveState || '设置立即保存'
        }}</span>
      </div>
      <label class="scraper-choice"
        >默认刮削器<select
          :value="metadataSources.scraper"
          :disabled="sourceBusy || !metadataSources.loaded"
          @change="changeScraper"
        >
          <option value="mixed">Mixed · 混合刮削</option>
          <option
            v-for="source in metadataSources.sources"
            :key="source.provider"
            :value="source.provider"
          >
            {{ providerLabels[source.provider] }} · 单源刮削
          </option>
        </select></label
      >
      <label class="scraper-wait"
        >每个来源最长等待
        <select
          aria-label="每个来源最长等待"
          :value="waitSeconds"
          :disabled="sourceBusy || !metadataSources.loaded"
          @change="changeTimeout"
        >
          <option
            v-for="seconds in waitOptions"
            :key="seconds"
            :value="seconds"
          >
            {{ seconds }} 秒
          </option>
        </select>
        <span>超时自动尝试下一来源</span>
      </label>
      <div v-if="metadataSources.scraper === 'mixed'" class="mixed-policy">
        <div class="mixed-policy-heading">
          <div>
            <h4>Mixed · 字段来源顺序</h4>
            <p class="settings-note">
              展开资料项调整顺序，添加即参与刮削，移除即不再使用。
            </p>
          </div>
          <span class="mixed-badge">MIXED</span>
        </div>
        <MetadataFieldPlan
          :orders="orders"
          :fallback="[]"
          :disabled="sourceBusy || !metadataSources.loaded"
          @change="changeOrder"
        />
      </div>
      <p v-else class="settings-explanation">
        新任务统一使用所选来源；Mixed 的字段顺序会保留，切换回来即可继续使用。
      </p>
      <div class="authorization-heading">
        <h4>连接与授权</h4>
        <button
          class="quiet-button"
          type="button"
          :disabled="!desktop || busy"
          @click="testHikarinagi"
        >
          测试 Hikarinagi 连接
        </button>
      </div>
      <label class="preference-field"
        >VNDB API Token<input
          v-model="token"
          type="password"
          aria-label="VNDB API Token"
          maxlength="8192"
          autocomplete="new-password"
          spellcheck="false"
          :placeholder="
            has_token
              ? '已保存，留空保留'
              : '可选：填写自己 VNDB 账户的 API Token'
          "
          :disabled="!loaded || busy || clear"
        /><small
          >接口：api.vndb.org/kana。未填写时使用匿名公共资料接口；Token
          仅保存在本机系统凭据库。</small
        ></label
      >
      <button
        class="quiet-button"
        type="button"
        :disabled="!desktop"
        @click="openVndbTokenPage"
      >
        获取 VNDB Token
      </button>
      <SettingsSwitch
        v-if="has_token"
        v-model="clear"
        label="清除已保存的 VNDB Token"
        :disabled="busy"
        @update:model-value="token = ''"
      />
      <p v-if="!desktop" class="settings-explanation">
        浏览器预览不能保存真实授权，请在桌面软件中配置。
      </p>
      <p v-if="error" class="metadata-error" role="alert">
        {{ error
        }}<button
          v-if="!loaded && desktop"
          class="quiet-button"
          type="button"
          :disabled="busy"
          @click="load"
        >
          重新读取
        </button>
      </p>
      <p v-if="result" role="status">{{ result }}</p>
      <div class="preference-actions">
        <button
          type="submit"
          class="primary-button"
          :disabled="!loaded || busy"
        >
          {{ busy ? '正在处理…' : '保存元数据设置' }}</button
        ><button
          class="secondary-button"
          type="button"
          :disabled="!loaded || busy || clear || (!has_token && !token.trim())"
          @click="save(true)"
        >
          保存并测试 VNDB
        </button>
      </div>
    </form>
  </SettingsSection>
</template>
<style scoped>
.metadata-error {
  color: var(--danger);
}
.scraper-intro,
.mixed-policy-heading,
.provider-card-top,
.authorization-heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
}
.preference-field {
  display: grid;
  gap: 9px;
  margin: 16px 0;
  font-size: var(--type-small);
}
.preference-field input {
  min-width: 0;
  width: 100%;
  box-sizing: border-box;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
  color: var(--text);
  font: inherit;
}
.preference-field small {
  color: var(--muted);
  line-height: 1.7;
}
.preference-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-top: 18px;
}
.scraper-intro {
  align-items: flex-start;
  margin-bottom: 22px;
}
.scraper-intro h4 {
  font-size: calc(21px * var(--font-scale, 1));
  margin: 6px 0 8px;
}
.policy-saved,
.mixed-badge {
  flex-shrink: 0;
  border: 1px solid var(--border);
  background: var(--surface-hover);
  color: var(--muted);
  padding: 7px 11px;
  border-radius: 20px;
  font-size: var(--type-small);
}
.scraper-choice {
  display: grid;
  gap: 9px;
  font-weight: 600;
  max-width: 360px;
}
.scraper-choice select {
  padding: 12px 14px;
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-control);
  color: var(--text);
  background: var(--surface);
  font: inherit;
}
.scraper-wait {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  margin: 16px 0 24px;
  color: var(--muted);
  font-size: var(--type-small);
}
.scraper-wait select {
  padding: 9px 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--text);
  font: inherit;
  transition:
    border-color 220ms var(--ease-standard),
    box-shadow 220ms var(--ease-standard);
}
.scraper-wait select:focus-visible {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 12%, transparent);
}
.mixed-policy-heading {
  margin-bottom: 16px;
}
.mixed-policy h4,
.authorization-heading h4 {
  margin: 0 0 8px;
}
.mixed-badge {
  color: var(--accent-ink, var(--accent));
  letter-spacing: 0.1em;
}
.authorization-heading {
  margin-top: 28px;
  padding-top: 24px;
  border-top: 1px solid var(--border);
}
@media (max-width: 640px) {
  .scraper-intro {
    flex-direction: column;
  }
}
@media (prefers-reduced-motion: reduce) {
  .scraper-wait select {
    transition: none;
  }
}
:root[data-motion='reduced'] .scraper-wait select {
  transition: none;
}
</style>
