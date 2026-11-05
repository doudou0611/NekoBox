<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import { desktop, local, coverSource, refreshLibrary } from '../stores/library';
import {
  nekoBoxAction,
  nekoboxAccount as account,
  refreshNekoBoxAccount,
} from '../stores/nekoboxAccount';
import type { HostedPreview, ReconcileMode } from '../types/nekoboxAccount';

const endpoint = ref('');
const username = ref('');
const password = ref('');
const register = ref(false);
const displayName = ref('');
const oldPassword = ref('');
const newPassword = ref('');
const mode = ref<ReconcileMode>('merge');
const preview = ref<HostedPreview | null>(null);
const sessions = ref<Record<string, unknown>[]>([]);
const showCredentials = ref(false);
const detached = ref<
  { id: string; title: string; folder_name: string; path: string }[]
>([]);
const targets = ref<Record<string, string>>({});
const games = computed(() => Object.values(local.records));
async function loadDetached() {
  const result = await run('detached_installations');
  if (Array.isArray(result)) detached.value = result;
}
async function attach(id: string) {
  if (!targets.value[id]) return;
  if (
    await run('reattach_installation', {
      installation_id: id,
      game_id: targets.value[id],
    })
  ) {
    await refreshLibrary({ reloadDetails: true });
    await loadDetached();
  }
}
const user = computed(() => account.view?.user);
const storage = computed(() => account.view?.storage);
const phases: Record<string, string> = {
  idle: '等待同步',
  running: '正在同步',
  partial: '资料已同步，部分图片等待重试',
  media_pending: '部分图片等待重试',
  backing_up: '正在创建本地备份',
  reconciling: '正在恢复资料',
  signed_out: '尚未登录',
  pending: '有资料等待上传',
  uploading: '正在上传',
  downloading: '正在下载资料',
  syncing: '正在同步',
  complete: '同步完成',
  media: '资料已恢复，正在下载图片',
  offline: '离线，等待重试',
  error: '同步失败',
  quota_exceeded: '云端空间不足',
  reconcile_required: '请选择资料处理方式',
  generation_changed: '资料库已更新，需要重新对齐',
};
const phase = computed(() => {
  const status = account.view?.status;
  return status ? phases[status.phase] || status.phase : '尚未连接';
});
function bytes(n = 0) {
  return `${(n / 1024 / 1024).toFixed(2)} MiB`;
}
async function run(action: string, fields: Record<string, unknown> = {}) {
  try {
    return await nekoBoxAction({ action, ...fields });
  } catch {
    return null;
  }
}
async function authenticate() {
  const result = await run(register.value ? 'register' : 'login', {
    endpoint: endpoint.value.trim(),
    username: username.value.trim(),
    password: password.value,
    device_name: account.view?.config.device_name || '这台电脑',
  });
  if (result) {
    password.value = '';
    displayName.value = account.view?.user?.display_name || '';
  }
}
async function prepare() {
  preview.value = (await run('preview', {
    mode: mode.value,
  })) as HostedPreview | null;
}
async function reconcile() {
  if (!preview.value) return;
  if (!window.confirm('将先创建备份，再按所选方式处理资料。确定继续？')) return;
  const result = await run('reconcile', {
    mode: mode.value,
    preview_id: preview.value.preview_id,
  });
  if (result) {
    preview.value = null;
    const path = (result as { backup_path?: string }).backup_path;
    account.message = path
      ? `资料处理完成，备份已保存：${path}`
      : '资料处理完成。';
  }
}
async function changePassword() {
  if (
    await run('change_credentials', {
      old_password: oldPassword.value,
      new_password: newPassword.value,
    })
  ) {
    oldPassword.value = '';
    newPassword.value = '';
    account.message = '密码已更新。';
  }
}
async function avatar() {
  const path = await open({
    multiple: false,
    filters: [{ name: '头像图片', extensions: ['png', 'jpg', 'jpeg', 'webp'] }],
  });
  if (typeof path === 'string') await run('profile', { avatar_path: path });
}
async function loadSessions() {
  const result = await run('sessions');
  if (Array.isArray(result)) sessions.value = result;
  else if (result && Array.isArray((result as Record<string, unknown>).items))
    sessions.value = (result as { items: Record<string, unknown>[] }).items;
}
async function logout() {
  if (window.confirm('退出后本机资料保留，账号同步停止。确定退出？'))
    await run('logout');
}
onMounted(async () => {
  try {
    await refreshNekoBoxAccount();
    endpoint.value = account.view?.config.endpoint || '';
    displayName.value = user.value?.display_name || '';
  } catch {
    account.error = '无法读取账号状态，请重试。';
  }
});
</script>

<template>
  <div class="nekobox-account">
    <header>
      <img
        v-if="account.view?.avatar_path"
        class="account-avatar"
        :src="coverSource(account.view.avatar_path)"
        alt="账号头像"
      />
      <p class="eyebrow">NEKOBOX ACCOUNT</p>
      <h3>{{ user ? user.display_name || user.username : '登录 NekoBox' }}</h3>
      <p class="muted">让游戏资料随账号到达每台设备。本地游戏文件不上传。</p>
    </header>
    <p v-if="!desktop" class="feedback">
      请在 NekoBox 桌面应用中连接账号服务器。
    </p>
    <form v-if="!user" @submit.prevent="authenticate">
      <label
        >服务器地址<input
          v-model="endpoint"
          type="url"
          placeholder="https://你的服务器域名"
          required
          :disabled="account.busy"
      /></label>
      <label
        >用户名<input
          v-model="username"
          autocomplete="username"
          minlength="3"
          maxlength="32"
          required
          :disabled="account.busy"
      /></label>
      <label
        >密码<input
          v-model="password"
          type="password"
          :autocomplete="register ? 'new-password' : 'current-password'"
          minlength="10"
          required
          :disabled="account.busy"
      /></label>
      <div class="actions">
        <button class="primary-button" :disabled="!desktop || account.busy">
          {{ account.busy ? '正在连接…' : register ? '注册账号' : '登录' }}
        </button>
        <button
          type="button"
          class="quiet-button"
          :disabled="account.busy"
          @click="register = !register"
        >
          {{ register ? '已有账号，去登录' : '创建账号' }}
        </button>
      </div>
      <p class="muted">邮箱验证与邮件找回密码尚未开放。</p>
    </form>
    <template v-else>
      <div class="sync-state" role="status" aria-live="polite">
        <strong>{{ phase }}</strong>
        <span v-if="account.view?.status.pending_uploads"
          >待上传 {{ account.view.status.pending_uploads }} 项</span
        >
        <span v-if="account.view?.status.last_sync_at"
          >最近完成：{{
            new Date(account.view.status.last_sync_at).toLocaleString()
          }}</span
        >
      </div>
      <div v-if="storage" class="storage">
        <label for="nekobox-storage"
          >云端容量 {{ bytes(storage.used_bytes) }} /
          {{ bytes(storage.quota_bytes) }}</label
        >
        <progress
          id="nekobox-storage"
          :value="storage.used_bytes"
          :max="storage.quota_bytes || 1"
        ></progress>
        <small v-if="storage.reserved_bytes"
          >上传预留 {{ bytes(storage.reserved_bytes) }}</small
        >
      </div>
      <fieldset
        v-if="account.view?.requires_reconcile"
        :disabled="account.busy"
      >
        <legend>选择这台设备的资料处理方式</legend>
        <label
          ><input
            v-model="mode"
            type="radio"
            value="local"
            @change="preview = null"
          />使用本地：用本机资料替换云端</label
        >
        <label
          ><input
            v-model="mode"
            type="radio"
            value="cloud"
            @change="preview = null"
          />使用云端：用云端资料替换本机</label
        >
        <label
          ><input
            v-model="mode"
            type="radio"
            value="merge"
            @change="preview = null"
          />合并数据：按确认身份与字段版本合并</label
        >
        <p class="muted">
          先创建备份。同字段缺少历史修改时间时，合并采用云端值。
        </p>
        <button class="quiet-button" @click="prepare">查看处理预览</button>
        <div v-if="preview" class="feedback">
          <p>{{ preview.message || '请确认预览后继续。' }}</p>
          <p v-if="preview.local_games !== undefined">
            本地 {{ preview.local_games }} 部 / 云端
            {{ preview.cloud_games ?? '—' }} 部
          </p>
          <button class="primary-button" @click="reconcile">备份并执行</button>
        </div>
      </fieldset>
      <div class="actions">
        <button
          class="primary-button"
          :disabled="
            account.busy ||
            account.view?.status.running ||
            account.view?.requires_reconcile
          "
          @click="run('sync')"
        >
          {{ account.view?.status.running ? '正在同步…' : '立即同步 / 重试' }}
        </button>
        <label
          ><input
            :checked="account.view?.config.automatic"
            type="checkbox"
            :disabled="account.busy"
            @change="
              run('configure', {
                endpoint: account.view!.config.endpoint,
                device_name: account.view!.config.device_name,
                automatic: ($event.target as HTMLInputElement).checked,
              })
            "
          />自动同步</label
        >
        <button class="quiet-button" :disabled="account.busy" @click="logout">
          退出账号
        </button>
      </div>
      <details>
        <summary>账号设置</summary>
        <form @submit.prevent="run('profile', { display_name: displayName })">
          <label
            >昵称<input v-model="displayName" maxlength="100" required
          /></label>
          <div class="actions">
            <button class="quiet-button" :disabled="account.busy">
              保存昵称</button
            ><button
              type="button"
              class="quiet-button"
              :disabled="account.busy"
              @click="avatar"
            >
              上传头像
            </button>
          </div>
        </form>
        <button
          class="quiet-button"
          @click="showCredentials = !showCredentials"
        >
          修改密码
        </button>
        <form v-if="showCredentials" @submit.prevent="changePassword">
          <label
            >旧密码<input
              v-model="oldPassword"
              type="password"
              autocomplete="current-password"
              required
          /></label>
          <label
            >新密码<input
              v-model="newPassword"
              type="password"
              autocomplete="new-password"
              minlength="10"
              required
          /></label>
          <button class="quiet-button" :disabled="account.busy">
            更新密码并退出其他设备
          </button>
        </form>
        <button
          class="quiet-button"
          :disabled="account.busy"
          @click="loadSessions"
        >
          查看登录设备
        </button>
        <ul v-if="sessions.length">
          <li v-for="session in sessions" :key="String(session.id)">
            {{ session.device_name || session.id
            }}<button
              class="quiet-button"
              :disabled="account.busy"
              @click="
                run('revoke_session', { session_id: session.id }).then(
                  loadSessions,
                )
              "
            >
              退出设备
            </button>
          </li>
        </ul>
      </details>
      <details @toggle="loadDetached">
        <summary>待关联的本地安装</summary>
        <p class="muted">
          云端替换后，无法按确认身份关联的安装保留在这里。请选择作品重新关联。
        </p>
        <p v-if="!detached.length" class="muted">没有待关联的安装。</p>
        <div
          v-for="item in detached"
          :key="item.id"
          class="detached-installation"
        >
          <strong>{{ item.title || item.folder_name }}</strong
          ><small>{{ item.path }}</small>
          <select v-model="targets[item.id]" aria-label="关联到作品">
            <option value="" disabled>请选择作品</option>
            <option v-for="game in games" :key="game.id" :value="game.id">
              {{ game.title }}
            </option>
          </select>
          <button
            class="quiet-button"
            :disabled="account.busy || !targets[item.id]"
            @click="attach(item.id)"
          >
            重新关联
          </button>
        </div>
      </details>
    </template>
    <p
      v-if="account.error || account.view?.status.error"
      class="feedback error"
      role="alert"
    >
      {{ account.error || account.view?.status.error }}
    </p>
    <p v-if="account.message" class="feedback" role="status">
      {{ account.message }}
    </p>
  </div>
</template>

<style scoped>
.account-avatar {
  width: 64px;
  height: 64px;
  border-radius: 50%;
  object-fit: cover;
}
.detached-installation {
  display: grid;
  gap: 8px;
  margin: 12px 0;
}
.detached-installation small {
  overflow-wrap: anywhere;
}
.nekobox-account {
  display: grid;
  gap: 18px;
  padding: 24px;
  max-height: 65vh;
  overflow: auto;
}
h3 {
  margin: 6px 0;
  font-size: 24px;
}
form,
fieldset,
.storage,
.sync-state {
  display: grid;
  gap: 12px;
}
label {
  display: grid;
  gap: 6px;
  font-size: 13px;
}
label:has(input[type='radio']),
label:has(input[type='checkbox']) {
  display: flex;
  align-items: center;
  gap: 8px;
}
input:not([type='radio'], [type='checkbox']) {
  width: 100%;
  padding: 10px 12px;
  border: 1px solid var(--line, #8885);
  border-radius: 10px;
  background: var(--surface, transparent);
  color: inherit;
}
input[type='radio'],
input[type='checkbox'] {
  accent-color: var(--accent, #7b78df);
}
.actions {
  display: flex;
  gap: 10px;
  align-items: center;
  flex-wrap: wrap;
}
.muted,
small {
  opacity: 0.7;
  font-size: 12px;
  line-height: 1.7;
}
.feedback {
  padding: 12px;
  border-radius: 10px;
  background: #80808012;
  font-size: 13px;
  overflow-wrap: anywhere;
}
.error {
  color: #d65a61;
}
fieldset {
  border: 1px solid #8885;
  border-radius: 12px;
  padding: 14px;
}
progress {
  width: 100%;
  accent-color: var(--accent, #7b78df);
}
summary {
  cursor: pointer;
  padding: 8px 0;
}
details form {
  margin: 12px 0;
}
li {
  display: flex;
  justify-content: space-between;
  gap: 12px;
}
</style>
