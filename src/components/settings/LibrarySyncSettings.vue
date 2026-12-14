<script setup lang="ts">
import { computed, onMounted, reactive, ref, useId, watch } from 'vue';
import SettingsSection from './SettingsSection.vue';
import DetachedInstallations from './DetachedInstallations.vue';
import SettingsSwitch from './SettingsSwitch.vue';
import PreviewIcon from '../preview/PreviewIcon.vue';
import { desktop, errorText, notify } from '../../stores/library';
import { preview } from '../../preview/store';
import {
  cloudSyncState,
  disconnectCloudSync,
  emptyCloudSyncConfig,
  loadCloudSyncState,
  saveCloudSyncConfiguration,
  syncCloudLibrary,
  testCloudSyncConnection,
} from '../../stores/cloudSync';
import {
  cloneCloudSyncConfig,
  type CloudSyncConfig,
  type CloudSyncProvider,
  type StorageConfig,
  type SyncReport,
  type View,
} from '../../types/cloudSync';

const providers: {
  value: CloudSyncProvider;
  title: string;
  short: string;
  description: string;
  icon: string;
}[] = [
  {
    value: 'r2',
    title: 'Cloudflare R2',
    short: 'R2',
    description: 'Cloudflare 的 S3 兼容对象存储',
    icon: 'spark',
  },
  {
    value: 's3',
    title: 'Amazon S3',
    short: 'S3',
    description: 'AWS S3 与其他 S3 兼容服务',
    icon: 'tray',
  },
  {
    value: 'webdav',
    title: 'WebDAV',
    short: 'DAV',
    description: '自建 NAS、坚果云等标准 WebDAV 服务',
    icon: 'folder',
  },
];

const draft = reactive<CloudSyncConfig>(emptyCloudSyncConfig());
const secret = ref('');
const show_secret = ref(false);
const action_error = ref('');
const action_message = ref('');
const connection_checked = ref(false);
const scope_expanded = ref(true);
const uid = useId().replace(/[^a-zA-Z0-9_-]/g, '');
const provider_label_id = `sync-provider-${uid}`;
const scope_body_id = `sync-scope-${uid}`;

function applySavedView(view: View | null) {
  if (!view) return;
  Object.assign(draft, cloneCloudSyncConfig(view.config));
  secret.value = '';
  show_secret.value = false;
  connection_checked.value = false;
  action_error.value = '';
}

watch(() => cloudSyncState.view, applySavedView, {
  immediate: true,
  deep: true,
  flush: 'sync',
});

const busy = computed(
  () =>
    cloudSyncState.loading ||
    cloudSyncState.saving ||
    cloudSyncState.testing ||
    cloudSyncState.syncing ||
    cloudSyncState.disconnecting ||
    !!cloudSyncState.status?.running,
);
const saved_storage = computed(() => cloudSyncState.view?.config.storage);
const dirty = computed(() => {
  if (!cloudSyncState.view) return true;
  return (
    secret.value.length > 0 ||
    JSON.stringify(normalizeConfig(draft)) !==
      JSON.stringify(normalizeConfig(cloudSyncState.view.config))
  );
});
const credential_scope_changed = computed(() => {
  const saved = saved_storage.value;
  const storage = normalizeStorage(draft.storage);
  return (
    !!cloudSyncState.view?.has_secret &&
    !!saved &&
    (saved.provider !== storage.provider ||
      saved.endpoint !== storage.endpoint ||
      saved.bucket !== storage.bucket ||
      saved.region !== storage.region ||
      saved.access_key_id !== storage.access_key_id ||
      saved.username !== storage.username)
  );
});
const saved_requires_secret = computed(() => {
  const storage = cloudSyncState.view?.config.storage;
  return (
    !!storage &&
    (storage.provider !== 'webdav' || storage.username.trim().length > 0)
  );
});
const new_secret_required = computed(() => {
  const storage = draft.storage;
  const needs_auth =
    storage.provider !== 'webdav' || storage.username.trim().length > 0;
  return (
    needs_auth &&
    (!cloudSyncState.view?.has_secret || credential_scope_changed.value)
  );
});
const saved_credentials_ready = computed(
  () => !saved_requires_secret.value || !!cloudSyncState.view?.has_secret,
);
const can_test = computed(
  () =>
    desktop &&
    !!cloudSyncState.view &&
    !dirty.value &&
    saved_credentials_ready.value &&
    !busy.value,
);
const can_sync = computed(
  () =>
    desktop &&
    !!cloudSyncState.view?.config.enabled &&
    !dirty.value &&
    saved_credentials_ready.value &&
    !busy.value,
);
const report = computed(
  () => cloudSyncState.status?.report ?? cloudSyncState.report,
);
const status_label = computed(() => {
  if (cloudSyncState.loading) return '正在读取';
  if (cloudSyncState.status?.running) {
    const phases: Record<string, string> = {
      checking: '检查云端记录',
      uploading: '上传本机变更',
      downloading: '合并云端记录',
      merging: '写入游戏库',
      transferring: '同步图片原文件',
      idle: '准备同步',
    };
    return phases[cloudSyncState.status.phase] ?? '正在同步';
  }
  if (cloudSyncState.status?.last_error) return '最近同步失败';
  if (!cloudSyncState.view) return '尚未配置';
  if (!cloudSyncState.view.config.enabled) return '同步已关闭';
  if (!saved_credentials_ready.value) return '需要补充凭据';
  if (report.value?.complete === false) return '同步部分完成';
  if (report.value && !report.value.published) return '等待继续同步';
  if (cloudSyncState.status?.report) return '同步就绪';
  return '等待首次同步';
});
const status_tone = computed(() => {
  if (cloudSyncState.status?.running) return 'running';
  if (cloudSyncState.status?.last_error) return 'error';
  if (!cloudSyncState.view?.config.enabled) return 'idle';
  if (
    report.value &&
    (!report.value.published || report.value.complete === false)
  )
    return 'pending';
  return 'ready';
});
const secret_placeholder = computed(() => {
  if (new_secret_required.value && cloudSyncState.view?.has_secret)
    return '连接信息已更改，请重新输入';
  return cloudSyncState.view?.has_secret
    ? '已保存在系统凭据库，留空沿用'
    : '仅保存在系统凭据库';
});
const secret_button_label = computed(() =>
  show_secret.value ? '隐藏密钥' : '显示密钥',
);

const report_items = computed(() => {
  const value = report.value;
  if (!value) return [];
  return [
    { label: '作品', value: value.games },
    { label: '已结束会话', value: value.sessions },
    { label: '分组', value: value.collections },
    { label: '个人记录', value: value.records },
    { label: '上传对象', value: value.uploaded },
    { label: '下载对象', value: value.downloaded },
    { label: '待重试', value: value.failures?.length ?? value.deferred },
  ];
});

function trim(value: string): string {
  return value.trim();
}

function normalizeStorage(value: StorageConfig): StorageConfig {
  const storage = {
    ...value,
    endpoint: trim(value.endpoint),
    bucket: trim(value.bucket),
    region: trim(value.region),
    prefix: trim(value.prefix).replace(/^\/+|\/+$/g, ''),
    access_key_id: trim(value.access_key_id),
    username: trim(value.username),
  };
  if (storage.provider === 'r2') {
    storage.region = 'auto';
    storage.path_style = true;
    storage.username = '';
  } else if (storage.provider === 's3') {
    storage.username = '';
  } else {
    storage.bucket = '';
    storage.region = '';
    storage.access_key_id = '';
    storage.path_style = false;
  }
  return storage;
}

function normalizeConfig(value: CloudSyncConfig): CloudSyncConfig {
  return {
    enabled: value.enabled,
    automatic: value.automatic,
    interval_minutes: Number(value.interval_minutes),
    device_name: trim(value.device_name),
    storage: normalizeStorage(value.storage),
  };
}

function chooseProvider(provider: CloudSyncProvider) {
  if (busy.value) return;
  draft.storage.provider = provider;
  if (provider === 'r2') {
    draft.storage.region = 'auto';
    draft.storage.path_style = true;
  } else if (provider === 's3') {
    if (!draft.storage.region || draft.storage.region === 'auto')
      draft.storage.region = 'us-east-1';
    draft.storage.path_style = false;
  } else {
    draft.storage.path_style = false;
  }
  connection_checked.value = false;
  action_message.value = '';
  action_error.value = '';
}

function validate(): string {
  const storage = normalizeStorage(draft.storage);
  if (!trim(draft.device_name)) return '请填写设备名称。';
  if (trim(draft.device_name).length > 64) return '设备名称最多 64 个字符。';
  if (
    !Number.isInteger(Number(draft.interval_minutes)) ||
    Number(draft.interval_minutes) < 1 ||
    Number(draft.interval_minutes) > 1440
  )
    return '自动同步间隔应为 1～1440 分钟。';
  try {
    const endpoint = new URL(storage.endpoint);
    if (
      !['http:', 'https:'].includes(endpoint.protocol) ||
      endpoint.username ||
      endpoint.password ||
      endpoint.search ||
      endpoint.hash
    )
      return '云端地址只接受不含账号、查询参数或片段的 HTTP/HTTPS 地址。';
    if (
      endpoint.protocol !== 'https:' &&
      !['localhost', '[::1]'].includes(endpoint.hostname) &&
      !/^127\.\d+\.\d+\.\d+$/.test(endpoint.hostname)
    )
      return '云端存储必须使用 HTTPS，避免明文传输凭据和资料；仅本机回环地址允许 HTTP。';
  } catch {
    return '请输入有效的云端服务地址。';
  }
  if (storage.prefix.includes('..') || storage.prefix.includes('\\'))
    return '云端目录前缀不能包含上级路径或反斜杠。';
  if (storage.prefix.length > 512) return '云端目录前缀最多 512 个字符。';
  if (storage.provider === 'r2' || storage.provider === 's3') {
    if (!storage.bucket) return '请填写存储桶名称。';
    if (!storage.region) return '请填写存储区域。';
    if (!storage.access_key_id) return '请填写 Access Key ID。';
  }
  if (
    (storage.provider === 'r2' || storage.provider === 's3') &&
    !secret.value &&
    new_secret_required.value
  )
    return '请填写 Secret Access Key。';
  if (
    storage.provider === 'webdav' &&
    storage.username &&
    !secret.value &&
    new_secret_required.value
  )
    return '请填写 WebDAV 密码。';
  return '';
}

async function load() {
  if (!desktop) return;
  action_error.value = '';
  try {
    await loadCloudSyncState();
    applySavedView(cloudSyncState.view);
  } catch (cause) {
    action_error.value = errorText(cause);
  }
}

async function saveConfig() {
  if (busy.value || !desktop) return;
  const validation = validate();
  if (validation) {
    action_error.value = validation;
    return;
  }
  action_error.value = '';
  action_message.value = '';
  connection_checked.value = false;
  try {
    const result = await saveCloudSyncConfiguration(
      normalizeConfig(draft),
      secret.value || null,
    );
    Object.assign(draft, cloneCloudSyncConfig(result.view.config));
    secret.value = '';
    show_secret.value = false;
    if (result.sync_error) {
      action_error.value = `配置已保存，但同步未完成：${result.sync_error}`;
      notify('同步配置已保存，但同步尚未完成。');
    } else if (result.report) {
      action_message.value = reportMessage(result.report, '配置已保存并同步');
      notify(
        result.report.complete === false
          ? '同步配置已保存，同步部分完成。'
          : '同步配置已保存并同步。',
      );
    } else {
      action_message.value = '同步配置已保存。';
      notify('同步配置已保存。');
    }
  } catch (cause) {
    action_error.value = errorText(cause);
  }
}

async function testConnection() {
  if (!can_test.value) return;
  action_error.value = '';
  action_message.value = '';
  connection_checked.value = false;
  try {
    const success = await testCloudSyncConnection();
    if (!success) {
      action_error.value = '云端未通过连接验证，请检查地址、权限和凭据。';
      return;
    }
    connection_checked.value = true;
    action_message.value =
      '连接测试通过：快照探测对象与封面对象均可写入、读取和清理。';
    notify('跨设备同步连接测试通过。');
  } catch (cause) {
    action_error.value = errorText(cause);
  }
}

async function syncNow() {
  if (!can_sync.value) return;
  action_error.value = '';
  action_message.value = '';
  try {
    const result = await syncCloudLibrary();
    action_message.value = reportMessage(result, '同步完成');
    notify(
      result.complete === false
        ? `同步部分完成：${result.failures?.length ?? 0} 个文件待重试，${result.missing_fonts?.length ?? 0} 个字体需要导入。`
        : !result.published
          ? `本轮同步预算已用完，还剩 ${result.deferred} 个对象将在下轮继续。`
          : result.conflicts
            ? `同步完成，有 ${result.conflicts} 项冲突需要检查；可能存在并发修改或疑似重复条目。`
            : '跨设备游戏库同步完成。',
    );
  } catch (cause) {
    action_error.value = errorText(cause);
  }
}

function reportMessage(value: SyncReport, prefix: string): string {
  if (value.complete === false) {
    return `同步部分完成：已合并 ${value.games} 部作品，${value.failures?.length ?? 0} 个文件待重试，${value.missing_fonts?.length ?? 0} 个字体需要导入。`;
  }
  if (!value.published) {
    const received =
      value.phase === 'merged'
        ? '云端数据已合并到本机，本机快照尚未发布'
        : '已接收云端设备资料，本轮尚未完成合并';
    return `${prefix}：${received}；还剩 ${value.deferred} 个对象，将在下轮继续。`;
  }
  return `${prefix}：${value.games} 部作品、${value.sessions} 条游玩记录、${value.collections} 个分组已检查${
    value.conflicts
      ? `，${value.conflicts} 项冲突已报告；请检查并发修改或疑似重复条目`
      : ''
  }。本轮快照 ${formatBytes(value.snapshot_bytes)}。`;
}

function formatBytes(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '0 B';
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KiB`;
  return `${(value / (1024 * 1024)).toFixed(1)} MiB`;
}

function askDisconnect() {
  if (!desktop || !cloudSyncState.view || busy.value) return;
  preview.dialog = {
    title: '停用跨设备同步？',
    description:
      '本机将停止自动同步并清除系统凭据库中的云端密钥。现有游戏库、游玩记录、云端数据和本机缓存都会保留，之后可重新连接。',
    confirm_label: '停用并清除凭据',
    action: () => void performDisconnect(),
  };
}

async function performDisconnect() {
  try {
    const result = await disconnectCloudSync();
    if (!result) {
      action_error.value = '同步未能停用，请检查桌面服务后重试。';
      return;
    }
    secret.value = '';
    connection_checked.value = false;
    action_message.value = '同步已停用，本机凭据已清除。';
    notify('跨设备同步已停用。');
  } catch (cause) {
    action_error.value = errorText(cause);
  }
}

function formatDate(value: string | null | undefined): string {
  if (!value) return '尚无记录';
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString('zh-CN');
}

onMounted(() => {
  void load();
});
</script>

<template>
  <SettingsSection
    title="跨设备游戏库同步"
    description="让作品资料、收藏状态与游玩记录在多台电脑之间保持一致。"
  >
    <article
      class="settings-card sync-settings"
      :aria-busy="busy"
      aria-label="跨设备游戏库同步设置"
    >
      <DetachedInstallations v-if="desktop" />
      <section class="sync-scope" aria-label="同步范围">
        <header class="sync-scope-header">
          <h4>同步范围与说明</h4>
          <button
            type="button"
            class="secondary-button sync-scope-toggle"
            :class="{ 'is-expanded': scope_expanded }"
            :aria-expanded="scope_expanded"
            :aria-controls="scope_body_id"
            :aria-label="`${scope_expanded ? '收起' : '展开'}同步范围说明`"
            @click="scope_expanded = !scope_expanded"
          >
            {{ scope_expanded ? '收起' : '展开' }}
            <PreviewIcon name="chevron-down" :size="15" />
          </button>
        </header>
        <div
          v-show="scope_expanded"
          :id="scope_body_id"
          class="sync-scope-content"
        >
          <div>
            <PreviewIcon name="check" :size="15" />
            <span
              >同步：作品资料、封面与自定义背景原图、状态与评分、标签与集合、已结束游玩记录、主题配色与排版、字体名称与选择</span
            >
          </div>
          <div>
            <PreviewIcon name="lock" :size="15" />
            <span
              >保持本机：安装路径、启动器参数、代理配置、服务凭据、存档文件、截图原图与字体文件</span
            >
          </div>
          <p>
            字体文件按本机导入管理。新设备缺少所选字体时会使用默认字体，并在下方列出需要导入的字体；请在“字体与排版”中导入原字体文件。设置按最后修改时间合并，同一时间再按设备版本确定结果。
          </p>
          <p>
            图片按原文件同步并校验 SHA-256，单文件上限 512 MiB。S3/R2
            大图支持分片续传；WebDAV 使用流式上传，下载在服务支持 Range 时续传。
          </p>
          <p>
            同一字段的并发修改按确定性规则合并。相同来源标识对应多个独立游戏等并发变更或疑似重复条目会保留并计入冲突，请检查后再处理，不会静默覆盖现有条目。游戏存档文件仍使用下方现有的同步盘存档功能。
          </p>
          <p>
            删除记录一旦同步到云端，不会被离线旧设备自动恢复；关联子记录也会按删除状态合并。
          </p>
          <p>
            同步对象不会主动公开；请使用私有存储桶或 WebDAV
            账户目录，并限制密钥只能访问该位置。数据依赖服务商自身的传输与存储保护，NekoBox
            不额外提供端到端加密。
          </p>
        </div>
      </section>

      <div class="sync-overview">
        <span class="sync-emblem" aria-hidden="true">
          <PreviewIcon name="tray" :size="28" />
        </span>
        <div class="sync-overview-copy">
          <div class="sync-overview-title">
            <h3>同一份游戏旅程，在不同电脑继续</h3>
            <span
              class="sync-status"
              :class="`is-${status_tone}`"
              role="status"
            >
              <i aria-hidden="true" />{{ status_label }}
            </span>
          </div>
          <p>
            NekoBox
            会在本机与所选对象存储之间合并作品资料、图片原文件、个人状态、软件偏好和已结束游玩记录。一次操作会自动完成全部批次。
          </p>
        </div>
        <button
          type="button"
          class="secondary-button sync-now"
          :disabled="!can_sync"
          @click="syncNow"
        >
          <PreviewIcon name="reset" :size="16" />
          {{ cloudSyncState.syncing ? '正在同步…' : '立即同步' }}
        </button>
      </div>

      <p v-if="!desktop" class="sync-preview-note">
        请在桌面应用中连接云端存储。
      </p>

      <div class="sync-metrics" aria-label="同步状态摘要">
        <div>
          <span>最近同步</span>
          <strong>{{ formatDate(cloudSyncState.status?.last_sync_at) }}</strong>
        </div>
        <div>
          <span>已识别设备</span>
          <strong>{{ cloudSyncState.status?.devices ?? 0 }} 台</strong>
        </div>
        <div>
          <span>冲突报告</span>
          <strong>{{ report?.conflicts ?? 0 }} 项</strong>
        </div>
      </div>

      <div
        v-if="cloudSyncState.status?.running && cloudSyncState.status.progress"
        class="sync-progress"
        role="status"
        aria-live="polite"
      >
        <span
          >第 {{ cloudSyncState.status.progress.batch }} 批 · 已处理
          {{ cloudSyncState.status.progress.completed }} /
          {{ cloudSyncState.status.progress.total }} · 剩余
          {{ cloudSyncState.status.progress.remaining }} · 失败
          {{ cloudSyncState.status.progress.failed }}</span
        >
        <progress
          :value="cloudSyncState.status.progress.completed"
          :max="Math.max(1, cloudSyncState.status.progress.total)"
          aria-label="同步进度"
        />
        <small>{{ cloudSyncState.status.progress.current_object }}</small>
      </div>

      <Transition name="sync-note">
        <p v-if="action_error" class="sync-message is-error" role="alert">
          <PreviewIcon name="warning" :size="17" />{{ action_error }}
        </p>
      </Transition>
      <Transition name="sync-note">
        <p
          v-if="action_message"
          class="sync-message is-success"
          role="status"
          aria-live="polite"
        >
          <PreviewIcon
            :name="connection_checked ? 'check' : 'info'"
            :size="17"
          />{{ action_message }}
        </p>
      </Transition>
      <p
        v-if="cloudSyncState.status?.last_error"
        class="sync-message is-error"
        role="alert"
      >
        <PreviewIcon name="warning" :size="17" />
        最近一次同步未完成：{{ cloudSyncState.status.last_error }}
      </p>
      <p
        v-if="
          cloudSyncState.view?.config.enabled &&
          report &&
          !report.published &&
          !cloudSyncState.status?.running
        "
        class="sync-message is-pending"
        role="status"
      >
        <PreviewIcon name="info" :size="17" />
        同步尚未发布：还有
        {{ report.deferred }} 个对象待处理。再次同步会从已保存的进度继续。
      </p>

      <fieldset class="sync-provider-choice" :disabled="busy">
        <legend :id="provider_label_id">选择云端存储</legend>
        <div class="sync-provider-grid">
          <label
            v-for="provider in providers"
            :key="provider.value"
            class="sync-provider-card"
            :class="{
              'is-selected': draft.storage.provider === provider.value,
            }"
          >
            <input
              v-model="draft.storage.provider"
              type="radio"
              name="cloud-sync-provider"
              :value="provider.value"
              @change="chooseProvider(provider.value)"
            />
            <span class="sync-provider-icon" aria-hidden="true">
              <PreviewIcon :name="provider.icon" :size="22" />
            </span>
            <span class="sync-provider-copy">
              <strong>{{ provider.title }}</strong>
              <small>{{ provider.description }}</small>
            </span>
            <span class="sync-provider-mark" aria-hidden="true">
              {{ provider.short }}
            </span>
          </label>
        </div>
      </fieldset>

      <form class="sync-config-form" @submit.prevent="saveConfig">
        <Transition name="sync-fields" mode="out-in">
          <div :key="draft.storage.provider" class="sync-provider-fields">
            <template v-if="draft.storage.provider === 'r2'">
              <p class="sync-provider-intro">
                Cloudflare R2 使用 S3 API。请在 R2 控制台创建仅限目标存储桶的
                API Token，并填写 S3 Endpoint。
              </p>
              <div class="sync-fields-grid">
                <label class="preference-field sync-field-wide">
                  R2 Endpoint
                  <input
                    v-model="draft.storage.endpoint"
                    type="url"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="https://<账户 ID>.r2.cloudflarestorage.com"
                    :disabled="busy"
                  />
                </label>
                <label class="preference-field">
                  存储桶
                  <input
                    v-model="draft.storage.bucket"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="nekobox-sync"
                    :disabled="busy"
                  />
                </label>
                <label class="preference-field">
                  区域
                  <input value="auto" readonly aria-readonly="true" />
                  <small>R2 固定使用 auto，无需手动修改。</small>
                </label>
              </div>
            </template>

            <template v-else-if="draft.storage.provider === 's3'">
              <p class="sync-provider-intro">
                可连接 AWS S3 或其他兼容服务。请填写对应的 S3 Endpoint； MinIO
                等服务通常还需要 Path-style 地址。
              </p>
              <div class="sync-fields-grid">
                <label class="preference-field sync-field-wide">
                  S3 Endpoint
                  <input
                    v-model="draft.storage.endpoint"
                    type="url"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="https://s3.example.com"
                    :disabled="busy"
                  />
                </label>
                <label class="preference-field">
                  区域
                  <input
                    v-model="draft.storage.region"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="us-east-1"
                    :disabled="busy"
                  />
                </label>
                <label class="preference-field">
                  存储桶
                  <input
                    v-model="draft.storage.bucket"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="nekobox-sync"
                    :disabled="busy"
                  />
                </label>
                <div class="sync-field-wide">
                  <SettingsSwitch
                    v-model="draft.storage.path_style"
                    label="使用 Path-style 地址"
                    description="MinIO、部分局域网 S3 服务通常需要；AWS S3 默认关闭。"
                    :disabled="busy"
                  />
                </div>
              </div>
            </template>

            <template v-else>
              <p class="sync-provider-intro">
                WebDAV 会在指定目录内维护 NekoBox 自己的同步对象。服务需支持
                MOVE 与覆盖目标对象；公开网络建议使用 HTTPS。
              </p>
              <div class="sync-fields-grid">
                <label class="preference-field sync-field-wide">
                  WebDAV 地址
                  <input
                    v-model="draft.storage.endpoint"
                    type="url"
                    autocomplete="off"
                    spellcheck="false"
                    placeholder="https://dav.example.com/remote.php/dav/files/name"
                    :disabled="busy"
                  />
                </label>
              </div>
            </template>

            <div class="sync-fields-grid">
              <label
                v-if="
                  draft.storage.provider !== 'webdav' ||
                  draft.storage.username.trim()
                "
                class="preference-field sync-field-wide"
              >
                云端目录前缀
                <input
                  v-model="draft.storage.prefix"
                  autocomplete="off"
                  spellcheck="false"
                  placeholder="nekobox-sync"
                  :disabled="busy"
                />
                <small>
                  同一存储桶或 WebDAV
                  地址下使用相同前缀的设备会加入同一个同步空间。
                </small>
              </label>

              <template v-if="draft.storage.provider !== 'webdav'">
                <label class="preference-field">
                  Access Key ID
                  <input
                    v-model="draft.storage.access_key_id"
                    autocomplete="off"
                    spellcheck="false"
                    :disabled="busy"
                  />
                </label>
              </template>
              <template v-else>
                <label class="preference-field">
                  用户名（可选）
                  <input
                    v-model="draft.storage.username"
                    autocomplete="username"
                    spellcheck="false"
                    placeholder="匿名服务可留空"
                    :disabled="busy"
                  />
                </label>
              </template>

              <label class="preference-field sync-field-wide">
                {{
                  draft.storage.provider === 'webdav'
                    ? 'WebDAV 密码'
                    : 'Secret Access Key'
                }}
                <div class="sync-secret-field">
                  <input
                    v-model="secret"
                    :type="show_secret ? 'text' : 'password'"
                    autocomplete="new-password"
                    spellcheck="false"
                    :placeholder="secret_placeholder"
                    :disabled="busy"
                  />
                  <button
                    type="button"
                    class="quiet-button"
                    :aria-pressed="show_secret"
                    :disabled="busy || !secret"
                    @click="show_secret = !show_secret"
                  >
                    {{ secret_button_label }}
                  </button>
                </div>
                <small>
                  密钥只进入系统凭据库，不写入普通设置、同步对象或日志。留空时沿用已保存密钥。
                </small>
              </label>
              <p
                v-if="
                  draft.storage.provider === 'webdav' &&
                  !draft.storage.username.trim()
                "
                class="sync-anonymous-note sync-field-wide"
              >
                匿名 WebDAV 不需要密码；填写用户名后可在此保存对应密码。
              </p>
            </div>
          </div>
        </Transition>

        <section
          class="sync-automation"
          aria-labelledby="sync-automation-title"
        >
          <div>
            <h4 id="sync-automation-title">设备与自动同步</h4>
            <p>每台设备只上传平台无关的数据，本机安装路径不会离开这台电脑。</p>
          </div>
          <div class="sync-fields-grid">
            <label class="preference-field">
              设备名称
              <input
                v-model="draft.device_name"
                maxlength="64"
                autocomplete="off"
                placeholder="例如：客厅电脑"
                :disabled="busy"
              />
            </label>
            <label class="preference-field">
              自动同步间隔（分钟）
              <input
                v-model.number="draft.interval_minutes"
                type="number"
                min="1"
                max="1440"
                step="1"
                :disabled="busy || !draft.enabled || !draft.automatic"
              />
              <small>范围 1～1440 分钟。关闭软件后不会在后台运行。</small>
            </label>
          </div>
          <SettingsSwitch
            v-model="draft.enabled"
            label="启用跨设备同步"
            description="已启用时，保存后会立即同步一次，以接续云端已有记录。"
            :disabled="busy"
          />
          <SettingsSwitch
            v-model="draft.automatic"
            label="后台自动同步"
            description="应用运行期间定期拉取并合并变更；网络失败会保留待同步队列并自动重试。"
            :disabled="busy || !draft.enabled"
          />
        </section>

        <div v-if="report" class="sync-report" aria-live="polite">
          <header>
            <div>
              <span class="sync-eyebrow">LATEST SYNC</span>
              <h4>最近一次同步结果</h4>
            </div>
            <time :datetime="report.synced_at">{{
              formatDate(report.synced_at)
            }}</time>
          </header>
          <div class="sync-report-grid">
            <div v-for="item in report_items" :key="item.label">
              <strong>{{ item.value }}</strong>
              <span>{{ item.label }}</span>
            </div>
          </div>
          <p v-if="report.conflicts">
            {{ report.conflicts }}
            项冲突已报告；可能存在并发修改或疑似重复条目，请检查现有条目。
          </p>
          <div
            v-if="report.missing_fonts?.length"
            class="sync-message is-pending"
            role="status"
          >
            部分恢复：缺少字体
            {{
              report.missing_fonts.map((font) => font.name).join('、')
            }}。当前使用默认字体，请在“字体与排版”中导入原字体文件。
          </div>
          <section
            v-if="report.failures?.length"
            class="sync-failures"
            aria-label="同步失败文件"
          >
            <h4>待重试文件（{{ report.failures.length }}）</h4>
            <ul>
              <li
                v-for="failure in report.failures"
                :key="`${failure.direction}:${failure.object}`"
              >
                <strong>{{ failure.object }}</strong>
                <span
                  >{{ failure.direction === 'upload' ? '上传' : '下载' }} ·
                  {{
                    failure.size_bytes === null
                      ? '大小未知'
                      : formatBytes(failure.size_bytes)
                  }}
                  · {{ failure.reason }}</span
                >
              </li>
            </ul>
            <button
              type="button"
              class="secondary-button"
              :disabled="!can_sync"
              @click="syncNow"
            >
              重试失败文件
            </button>
          </section>
        </div>

        <p v-if="cloudSyncState.view && dirty" class="sync-dirty-note">
          当前表单有未保存修改。请先保存；连接测试始终针对已保存的配置，避免对草稿产生虚假成功提示。
        </p>

        <footer class="sync-actions">
          <button
            type="button"
            class="quiet-button sync-disconnect"
            :disabled="!desktop || !cloudSyncState.view || busy"
            @click="askDisconnect"
          >
            停用并清除凭据
          </button>
          <span class="sync-actions-spacer" />
          <button
            type="button"
            class="secondary-button"
            :disabled="!can_test"
            @click="testConnection"
          >
            {{
              cloudSyncState.testing
                ? '正在测试…'
                : connection_checked
                  ? '已通过连接测试'
                  : '测试已保存连接'
            }}
          </button>
          <button
            type="submit"
            class="primary-button"
            :disabled="busy || !desktop"
          >
            {{
              cloudSyncState.saving
                ? draft.enabled
                  ? '保存并同步中…'
                  : '正在保存…'
                : draft.enabled
                  ? '保存并立即同步'
                  : '保存同步配置'
            }}
          </button>
        </footer>
      </form>
    </article>
  </SettingsSection>
</template>

<style scoped>
.sync-progress,
.sync-failures {
  display: grid;
  gap: 10px;
  overflow-wrap: anywhere;
}
.sync-progress progress {
  width: 100%;
  height: 7px;
  appearance: none;
  border: 0;
  border-radius: var(--radius-pill);
  overflow: hidden;
  background: var(--border);
  accent-color: var(--accent);
}
.sync-progress progress::-webkit-progress-bar {
  background: var(--border);
}
.sync-progress progress::-webkit-progress-value {
  background: var(--accent);
  border-radius: var(--radius-pill);
}
.sync-progress progress::-moz-progress-bar {
  background: var(--accent);
  border-radius: var(--radius-pill);
}
.sync-progress small {
  color: var(--muted);
}
.sync-failures ul {
  display: grid;
  gap: 12px;
  max-height: 280px;
  overflow: auto;
  padding-left: 20px;
}
.sync-failures li strong,
.sync-failures li span {
  display: block;
  overflow-wrap: anywhere;
}
.sync-failures li span {
  margin-top: 4px;
  color: var(--muted);
}
.sync-settings {
  display: grid;
  gap: 24px;
}
.sync-overview {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 18px;
  padding: 20px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: color-mix(in srgb, var(--accent) 4%, var(--surface));
}
.sync-emblem {
  display: grid;
  place-items: center;
  width: 56px;
  height: 56px;
  border-radius: 18px;
  color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
  border: 1px solid color-mix(in srgb, var(--accent) 22%, var(--border));
}
.sync-overview-copy {
  min-width: 0;
}
.sync-overview-copy h3 {
  margin: 0;
  font-size: calc(17px * var(--font-scale, 1));
}
.sync-overview-copy p {
  max-width: 68ch;
  margin: 7px 0 0;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.8;
}
.sync-overview-title {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px 14px;
}
.sync-status {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 5px 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
  color: var(--muted);
  background: var(--surface);
  font-size: var(--type-caption);
  white-space: nowrap;
}
.sync-status i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--muted);
}
.sync-status.is-ready {
  color: var(--accent-ink, var(--accent));
  border-color: color-mix(in srgb, var(--accent) 32%, var(--border));
  background: var(--accent-wash);
}
.sync-status.is-ready i {
  background: var(--accent);
}
.sync-status.is-running i {
  background: var(--accent);
  box-shadow: 0 0 0 4px color-mix(in srgb, var(--accent) 14%, transparent);
  animation: sync-pulse var(--feedback-duration) var(--ease-standard) infinite
    alternate;
}
.sync-status.is-pending {
  color: var(--warning, var(--text));
  border-color: color-mix(
    in srgb,
    var(--warning, var(--text)) 38%,
    var(--border)
  );
}
.sync-status.is-pending i {
  background: var(--warning, var(--text));
}
.sync-status.is-error {
  color: var(--danger, var(--text));
  border-color: color-mix(
    in srgb,
    var(--danger, var(--text)) 35%,
    var(--border)
  );
}
.sync-status.is-error i {
  background: var(--danger, var(--text));
}
.sync-now {
  white-space: nowrap;
}
.sync-preview-note,
.sync-dirty-note {
  margin: -8px 0 0;
  padding: 12px 14px;
  border-left: 3px solid var(--accent);
  color: var(--muted);
  background: var(--accent-wash);
  font-size: var(--type-small);
  line-height: 1.8;
}
.sync-metrics {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  overflow: hidden;
}
.sync-metrics > div {
  display: grid;
  gap: 5px;
  min-width: 0;
  padding: 14px 16px;
  background: var(--surface);
}
.sync-metrics > div + div {
  border-left: 1px solid var(--border);
}
.sync-metrics span {
  color: var(--muted);
  font-size: var(--type-caption);
}
.sync-metrics strong {
  overflow: hidden;
  font-size: var(--type-small);
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sync-message {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  margin: -8px 0 0;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  font-size: var(--type-small);
  line-height: 1.7;
}
.sync-message :deep(svg) {
  flex: 0 0 auto;
  margin-top: 2px;
}
.sync-message.is-error {
  color: var(--danger, var(--text));
  border-color: color-mix(
    in srgb,
    var(--danger, var(--text)) 28%,
    var(--border)
  );
}
.sync-message.is-success {
  color: var(--accent-ink, var(--accent));
  border-color: color-mix(in srgb, var(--accent) 28%, var(--border));
  background: var(--accent-wash);
}
.sync-message.is-pending {
  color: var(--warning, var(--text));
  border-color: color-mix(
    in srgb,
    var(--warning, var(--text)) 35%,
    var(--border)
  );
}
.sync-provider-choice {
  min-width: 0;
  padding: 0;
  border: 0;
  margin: 0;
}
.sync-provider-choice > legend,
.sync-config-form label {
  color: var(--text);
}
.sync-provider-choice > legend {
  margin-bottom: 12px;
  padding: 0;
  font-size: var(--type-label);
  font-weight: clamp(100, calc(500 + var(--body-font-weight, 400) - 400), 900);
}
.sync-provider-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 12px;
}
.sync-provider-card {
  position: relative;
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px;
  min-width: 0;
  min-height: 92px;
  padding: 15px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
  cursor: pointer;
  transition:
    border-color var(--feedback-duration) var(--ease-standard),
    background var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.sync-provider-card:hover {
  border-color: var(--border-strong);
  transform: translateY(-1px);
}
.sync-provider-card.is-selected {
  border-color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 18%, transparent);
}
.sync-provider-card:has(input:focus-visible) {
  outline: 2px solid var(--accent-ink, var(--accent));
  outline-offset: 3px;
}
.sync-provider-card > input {
  position: absolute;
  width: 1px;
  height: 1px;
  opacity: 0;
}
.sync-provider-choice:disabled .sync-provider-card {
  cursor: wait;
  opacity: 0.65;
}
.sync-provider-icon {
  display: grid;
  place-items: center;
  width: 38px;
  height: 38px;
  border-radius: 12px;
  color: var(--muted);
  background: var(--surface-hover);
}
.sync-provider-card.is-selected .sync-provider-icon {
  color: var(--accent-ink, var(--accent));
  background: color-mix(in srgb, var(--accent) 12%, var(--surface));
}
.sync-provider-copy {
  display: grid;
  gap: 4px;
  min-width: 0;
}
.sync-provider-copy strong {
  font-size: var(--type-small);
}
.sync-provider-copy small {
  color: var(--muted);
  font-size: var(--type-caption);
  line-height: 1.55;
}
.sync-provider-mark {
  align-self: start;
  color: var(--subtle);
  font: calc(9px * var(--font-scale, 1)) var(--font-mono);
  letter-spacing: 0.08em;
}
.sync-provider-card.is-selected .sync-provider-mark {
  color: var(--accent-ink, var(--accent));
}
.sync-config-form {
  display: grid;
  gap: 24px;
}
.sync-provider-fields {
  display: grid;
  gap: 14px;
  padding: 18px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: color-mix(in srgb, var(--surface) 72%, transparent);
}
.sync-provider-intro {
  margin: 0;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.8;
}
.sync-fields-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  align-items: start;
  gap: 16px;
}
.sync-field-wide {
  grid-column: 1 / -1;
}
.sync-secret-field {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: 8px;
}
.sync-secret-field button {
  min-width: 92px;
}
.sync-automation {
  display: grid;
  gap: 4px;
  padding: 18px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
}
.sync-automation h4,
.sync-report h4 {
  margin: 0;
  font-size: var(--type-label);
}
.sync-automation > div:first-child p {
  margin: 6px 0 10px;
  color: var(--muted);
  font-size: var(--type-small);
  line-height: 1.7;
}
.sync-scope {
  display: grid;
  gap: 9px;
  padding: 16px 18px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface-hover);
}
.sync-scope-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.sync-scope-header h4 {
  margin: 0;
  font-size: var(--type-label);
}
.sync-scope-toggle {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex: 0 0 auto;
  min-height: 32px;
  padding: 4px 10px;
  font-size: var(--type-caption);
}
.sync-scope-toggle.is-expanded :deep(svg) {
  transform: rotate(180deg);
}
.sync-scope-content {
  display: grid;
  gap: 9px;
}
.sync-scope-content > div {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  font-size: var(--type-small);
  line-height: 1.7;
}
.sync-scope-content > div :deep(svg) {
  flex: 0 0 auto;
  margin-top: 3px;
  color: var(--accent-ink, var(--accent));
}
.sync-scope p {
  margin: 3px 0 0;
  padding-top: 10px;
  border-top: 1px solid var(--border);
  color: var(--muted);
  font-size: var(--type-caption);
  line-height: 1.8;
}
.sync-report {
  padding: 18px;
  border: 1px solid color-mix(in srgb, var(--accent) 24%, var(--border));
  border-radius: var(--radius-md);
  background: color-mix(in srgb, var(--accent) 3%, var(--surface));
}
.sync-report header {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 18px;
}
.sync-report time {
  color: var(--muted);
  font-size: var(--type-caption);
}
.sync-eyebrow {
  display: block;
  margin-bottom: 4px;
  color: var(--accent-ink, var(--accent));
  font: calc(9px * var(--font-scale, 1)) var(--font-mono);
  letter-spacing: 0.9px;
}
.sync-report-grid {
  display: grid;
  grid-template-columns: repeat(7, minmax(0, 1fr));
  gap: 8px;
  margin-top: 15px;
}
.sync-report-grid > div {
  display: grid;
  gap: 3px;
  padding: 10px;
  border-radius: var(--radius-sm);
  background: var(--surface);
  text-align: center;
}
.sync-report-grid strong {
  font-size: calc(17px * var(--font-scale, 1));
}
.sync-report-grid span,
.sync-report > p {
  color: var(--muted);
  font-size: var(--type-caption);
}
.sync-report > p {
  margin: 12px 0 0;
  line-height: 1.7;
}
.sync-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
  padding-top: 18px;
  border-top: 1px solid var(--border);
}
.sync-actions-spacer {
  flex: 1;
}
.sync-anonymous-note {
  margin: 0;
  padding: 14px 16px;
  border: 1px dashed var(--border);
  border-radius: var(--radius-sm);
  color: var(--muted);
  background: color-mix(in srgb, var(--accent) 3%, transparent);
  font-size: var(--type-small);
  line-height: 1.7;
}
.sync-disconnect:not(:disabled) {
  color: var(--danger, var(--text));
}
.sync-disconnect:not(:disabled):hover {
  border-color: var(--danger, var(--text));
  background: color-mix(in srgb, var(--danger, var(--text)) 8%, var(--surface));
}
.sync-note-enter-active,
.sync-note-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.sync-note-enter-from,
.sync-note-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
.sync-fields-enter-active,
.sync-fields-leave-active {
  transition:
    opacity var(--feedback-duration) var(--ease-standard),
    transform var(--feedback-duration) var(--ease-standard);
}
.sync-fields-enter-from {
  opacity: 0;
  transform: translateY(6px);
}
.sync-fields-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}
@keyframes sync-pulse {
  from {
    opacity: 0.55;
    transform: scale(0.88);
  }
  to {
    opacity: 1;
    transform: scale(1.12);
  }
}
@media (max-width: 860px) {
  .sync-provider-grid {
    grid-template-columns: 1fr;
  }
  .sync-provider-card {
    min-height: 76px;
  }
  .sync-report-grid {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
}
@media (max-width: 680px) {
  .sync-overview {
    grid-template-columns: auto minmax(0, 1fr);
    align-items: start;
  }
  .sync-now {
    grid-column: 1 / -1;
    width: 100%;
  }
  .sync-metrics,
  .sync-fields-grid {
    grid-template-columns: 1fr;
  }
  .sync-metrics > div + div {
    border-top: 1px solid var(--border);
    border-left: 0;
  }
  .sync-field-wide {
    grid-column: auto;
  }
  .sync-secret-field {
    grid-template-columns: 1fr;
  }
  .sync-secret-field button {
    width: 100%;
  }
  .sync-report header {
    align-items: flex-start;
    flex-direction: column;
    gap: 8px;
  }
  .sync-report-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .sync-actions > :is(.primary-button, .secondary-button, .quiet-button) {
    width: 100%;
  }
  .sync-actions-spacer {
    display: none;
  }
}
:global(:root[data-motion='reduced']) .sync-provider-card,
:global(:root[data-motion='reduced']) .sync-note-enter-active,
:global(:root[data-motion='reduced']) .sync-note-leave-active,
:global(:root[data-motion='reduced']) .sync-fields-enter-active,
:global(:root[data-motion='reduced']) .sync-fields-leave-active {
  transition: none;
}
:global(:root[data-motion='reduced']) .sync-status.is-running i {
  animation: none;
}
@media (prefers-reduced-motion: reduce) {
  .sync-provider-card,
  .sync-note-enter-active,
  .sync-note-leave-active,
  .sync-fields-enter-active,
  .sync-fields-leave-active {
    transition: none;
  }
  .sync-status.is-running i {
    animation: none;
  }
}
</style>
