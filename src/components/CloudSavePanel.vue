<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue';
import { api, errorText, notify } from '../stores/library';
import { chooseCloudSaveRoot, loadCloudSaveRoot } from '../stores/cloudSaves';
import type {
  CloudRecoveryFile,
  CloudSavePreview,
  CloudSaveStatus,
} from '../types/saves';
import { formatBytes } from '../services/saves';
import PreviewIcon from './preview/PreviewIcon.vue';
const props = defineProps<{ profileId: string; disabled?: boolean }>();
const emit = defineEmits<{ changed: []; busy: [value: boolean]; manage: [] }>();
const status = ref<CloudSaveStatus | null>(null);
const pending = ref<CloudSavePreview | null>(null);
const busy = ref(false);
const error = ref('');
const legacyDialog = ref<HTMLDialogElement>();
const legacyCopies = ref<CloudRecoveryFile[]>([]);
const legacySelected = ref<string[]>([]);
const legacyProfile = ref('');
const legacyOpener = ref<HTMLButtonElement>();
let revision = 0;
const connected = computed(() => !!status.value?.binding);
const mirrored = computed(() => status.value?.binding?.mode === 'mirror');
function displayPath(path?: string) {
  if (!path) return '';
  return path.startsWith('\\\\?\\UNC\\')
    ? '\\\\' + path.slice(8)
    : path.startsWith('\\\\?\\')
      ? path.slice(4)
      : path;
}
watch(
  () => props.profileId,
  async (id) => {
    const owner = ++revision;
    pending.value = null;
    legacyDialog.value?.close();
    legacyCopies.value = [];
    legacySelected.value = [];
    status.value = null;
    error.value = '';
    try {
      const value = await api('get_cloud_save_status', { profile_id: id });
      if (owner === revision) status.value = value;
    } catch (e) {
      if (owner === revision) error.value = errorText(e);
    }
  },
  { immediate: true },
);
async function run(task: () => Promise<void>) {
  if (busy.value) return;
  const owner = ++revision;
  busy.value = true;
  emit('busy', true);
  error.value = '';
  try {
    await task();
  } catch (e) {
    if (owner === revision) error.value = errorText(e);
  } finally {
    busy.value = false;
    emit('busy', false);
  }
}
async function commit(value: CloudSavePreview, choice: 'local' | 'cloud') {
  const result = await api('confirm_cloud_save', {
    preview_id: value.preview_id,
    confirmation_token: value.confirmation_token,
    choice,
  });
  if (value.profile_id !== props.profileId) return;
  status.value = result;
  pending.value = null;
  emit('changed');
  notify(
    value.action === 'connect'
      ? result.binding?.mode === 'mirror'
        ? '已启用共享目录文件同步，启动前与退出后同步进度；安全副本已保留。'
        : '存档已连接同步盘，迁移前安全备份和原目录副本已保留。'
      : '存档已恢复到本地，同步盘中的副本已保留。',
  );
}
async function connect() {
  const id = props.profileId;
  await run(async () => {
    if (!(await loadCloudSaveRoot()) && !(await chooseCloudSaveRoot())) return;
    if (id !== props.profileId) return;
    const current = await api('get_cloud_save_status', { profile_id: id });
    if (current.binding) {
      status.value = current;
      emit('changed');
      notify('已识别并使用同步盘中的存档，本地安全副本已保留。');
      return;
    }
    const value = await api('preview_cloud_save', {
      profile_id: id,
      action: 'connect',
    });
    if (value.profile_id !== props.profileId) return;
    if (value.conflict) pending.value = value;
    else await commit(value, 'local');
  });
}
async function reconcile() {
  await run(async () => {
    pending.value = await api('preview_cloud_save', {
      profile_id: props.profileId,
      action: 'connect',
    });
  });
}
async function disconnect() {
  await run(async () => {
    const value = await api('preview_cloud_save', {
      profile_id: props.profileId,
      action: 'disconnect',
    });
    if (value.profile_id === props.profileId) pending.value = value;
  });
}
async function confirm(choice: 'local' | 'cloud') {
  const value = pending.value;
  if (value) await run(() => commit(value, choice));
}
async function organizeLegacy() {
  const profile = props.profileId;
  await run(async () => {
    const copies = await api('list_cloud_recovery_files', {
      profile_id: profile,
    });
    if (profile !== props.profileId) return;
    status.value = await api('get_cloud_save_status', { profile_id: profile });
    legacyProfile.value = profile;
    legacyCopies.value = copies;
    legacySelected.value = [];
    await nextTick();
    legacyDialog.value?.showModal();
  });
}
async function archiveLegacy() {
  const profile = legacyProfile.value;
  if (profile !== props.profileId || !legacySelected.value.length) return;
  await run(async () => {
    let snapshots;
    try {
      snapshots = await api('archive_cloud_recovery_files', {
        profile_id: profile,
        recovery_ids: [...legacySelected.value],
        confirmed: true,
      });
    } catch (failure) {
      if (profile === props.profileId) {
        legacyCopies.value = await api('list_cloud_recovery_files', {
          profile_id: profile,
        });
        legacySelected.value = legacySelected.value.filter((id) =>
          legacyCopies.value.some((copy) => copy.recovery_id === id),
        );
      }
      throw failure;
    } finally {
      if (profile === props.profileId) emit('changed');
    }
    if (profile !== props.profileId) return;
    legacyDialog.value?.close();
    emit('manage');
    notify(
      `已将 ${snapshots.length} 份副本移入软件内的安全快照，原有辅助目录已整理。`,
    );
  });
}
onUnmounted(() => {
  revision++;
});
defineExpose({ connect });
</script>
<template>
  <section
    class="cloud-save-panel"
    :class="{ 'is-connected': connected }"
    :aria-busy="busy"
    aria-label="同步盘存档"
  >
    <header>
      <span class="cloud-save-emblem"
        ><PreviewIcon name="saves" :size="22"
      /></span>
      <div>
        <h4>同步盘存档</h4>
        <p>
          {{
            connected
              ? status?.available
                ? mirrored
                  ? '启动前接续进度，退出后同步到你的同步盘'
                  : '原位置照常读写，进度随同步盘同行'
                : '连接暂不可用，请检查同步盘与文件夹'
              : '把这份存档连接到你自己的同步盘'
          }}
        </p>
      </div>
      <span class="cloud-save-badge">{{
        busy
          ? '正在迁移'
          : connected
            ? status?.available
              ? mirrored
                ? '文件同步'
                : '已连接'
              : '需检查'
            : '本地存档'
      }}</span>
    </header>
    <div v-if="connected" class="cloud-save-route">
      <p :title="status?.binding?.source">
        <span>游戏存档位置</span>{{ displayPath(status?.binding?.source) }}
      </p>
      <span class="cloud-save-route-arrow" aria-hidden="true">↓</span>
      <p :title="status?.binding?.target">
        <span>{{ mirrored ? '同步盘存档副本' : '同步盘中的实际文件' }}</span
        >{{ displayPath(status?.binding?.target) }}
      </p>
    </div>
    <p v-else class="cloud-save-description">
      首次连接时选择同步盘文件夹。迁移前会保存安全备份，并在原存档位置建立软链接，游戏无需更改设置。
    </p>
    <div class="cloud-save-actions">
      <button
        v-if="!connected"
        class="secondary-button"
        :disabled="disabled || busy || !status"
        @click="connect"
      >
        <PreviewIcon name="plus" :size="15" />连接同步盘</button
      ><button
        v-else
        class="quiet-button"
        :disabled="disabled || busy || !status?.available"
        @click="disconnect"
      >
        解除连接，恢复本地</button
      ><button
        v-if="mirrored"
        class="secondary-button"
        :disabled="disabled || busy || !status?.available"
        @click="reconcile"
      >
        选择采用的进度</button
      ><small>切换电脑前，请等待同步完成。</small>
    </div>
    <div class="cloud-save-storage">
      <PreviewIcon name="lock" :size="16" />
      <p>
        安全副本由软件集中保存，可在历史快照中查看、恢复或移除。<span
          v-if="status?.recovery_pending"
          >有副本等待整理，原文件仍保留。</span
        >
      </p>
      <button
        class="quiet-button"
        :disabled="disabled || busy"
        @click="emit('manage')"
      >
        查看安全副本
      </button>
      <button
        ref="legacyOpener"
        class="quiet-button"
        :disabled="disabled || busy || !status"
        @click="organizeLegacy"
      >
        整理旧版副本
      </button>
    </div>
    <Teleport to="body">
      <dialog
        ref="legacyDialog"
        class="ui-dialog cloud-recovery-dialog"
        aria-labelledby="cloud-recovery-title"
        @cancel="busy && $event.preventDefault()"
        @close="legacyOpener?.focus()"
      >
        <form @submit.prevent="archiveLegacy">
          <p class="eyebrow">RECOVERY ARCHIVE</p>
          <h2 id="cloud-recovery-title">整理旧版恢复副本</h2>
          <p>
            选择属于当前游戏的旧版副本，归入这份存档的安全快照。每份副本保存并通过内容校验后，才会移除原目录。
          </p>
          <p>同步盘可能包含其他游戏或电脑留下的副本，请按路径确认归属。</p>
          <div class="cloud-recovery-list">
            <label v-for="copy in legacyCopies" :key="copy.recovery_id">
              <input
                v-model="legacySelected"
                type="checkbox"
                :value="copy.recovery_id"
                :disabled="busy"
              />
              <span
                ><strong>{{ displayPath(copy.source_path) }}</strong
                ><small
                  >{{ copy.file_count }} 个文件 ·
                  {{ formatBytes(copy.size_bytes) }}</small
                ></span
              >
            </label>
            <p v-if="!legacyCopies.length">
              没有需要整理的旧版目录。新产生的安全副本会自动保存在软件内。
            </p>
          </div>
          <p v-if="error" role="alert" class="cloud-save-error">{{ error }}</p>
          <footer>
            <button
              type="button"
              class="secondary-button"
              :disabled="busy"
              @click="legacyDialog?.close()"
            >
              取消
            </button>
            <button
              class="primary-button"
              :disabled="busy || !legacySelected.length"
            >
              {{
                busy
                  ? '正在校验并整理…'
                  : `归入安全快照 · ${legacySelected.length} 份`
              }}
            </button>
          </footer>
        </form>
      </dialog>
    </Teleport>
    <Transition name="cloud-choice"
      ><div
        v-if="pending"
        class="cloud-save-choice"
        role="region"
        :aria-label="
          pending.action === 'disconnect'
            ? '解除同步盘连接确认'
            : '选择采用的存档'
        "
      >
        <h5>
          {{
            pending.action === 'disconnect'
              ? '让存档回到本地？'
              : '同步盘已有这份存档'
          }}
        </h5>
        <p>
          {{
            pending.action === 'disconnect'
              ? '将复制同步盘中的当前内容回原位置，再解除软链接。同步盘副本继续保留。'
              : '选择这次采用的进度。连接前会备份本地存档，替换的目录也会保留副本。'
          }}
        </p>
        <p class="cloud-save-choice-path">{{ pending.target }}</p>
        <div class="cloud-save-choice-actions">
          <template v-if="pending.action === 'connect'"
            ><button
              class="secondary-button"
              :disabled="busy || disabled"
              @click="confirm('local')"
            >
              采用本地 · {{ pending.local_files }} 个文件</button
            ><button
              class="primary-button"
              :disabled="busy || disabled"
              @click="confirm('cloud')"
            >
              采用同步盘 · {{ pending.cloud_files }} 个文件
            </button></template
          ><button
            v-else
            class="primary-button"
            :disabled="busy || disabled"
            @click="confirm('local')"
          >
            恢复到本地并解除连接</button
          ><button
            class="quiet-button"
            :disabled="busy"
            @click="pending = null"
          >
            取消
          </button>
        </div>
      </div></Transition
    >
    <p v-if="error" class="cloud-save-error" role="alert">{{ error }}</p>
    <p v-if="busy" class="cloud-save-progress" role="status">
      <span />正在校验并迁移存档，请勿关闭应用。Windows 可能请求创建链接的权限。
    </p>
  </section>
</template>
<style scoped>
.cloud-save-panel {
  padding: var(--space-24);
  margin: 0;
  min-width: 0;
  border: 1px solid var(--border);
  border-radius: var(--radius-xl);
  background: var(--archive-card-surface);
  transition:
    border-color 240ms ease,
    background-color 240ms ease;
}
.cloud-save-panel.is-connected .cloud-save-badge {
  color: var(--accent-ink, var(--accent));
}
header {
  display: flex;
  gap: var(--space-12);
  align-items: center;
}
.cloud-save-emblem {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  flex-shrink: 0;
  border-radius: var(--radius-md);
  color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
}
h4 {
  margin: 0 0 6px;
  font-size: calc(14px * var(--font-scale, 1));
  font-weight: clamp(100, calc(500 + var(--body-font-weight, 400) - 400), 900);
}
header p {
  margin: 0;
  color: var(--muted);
  line-height: 1.6;
  font-size: calc(12px * var(--font-scale, 1));
}
.cloud-save-badge {
  margin-left: auto;
  white-space: nowrap;
  border-radius: var(--radius-pill);
  padding: 6px 10px;
  background: var(--accent-wash);
  color: var(--muted);
  font-size: calc(11px * var(--font-scale, 1));
}
.cloud-save-description {
  color: var(--muted);
  font-size: calc(12px * var(--font-scale, 1));
  line-height: 1.8;
  margin: var(--space-24) 0;
}
.cloud-save-route {
  display: grid;
  grid-template-columns: 1fr 24px 1fr;
  gap: 12px;
  align-items: center;
  margin: var(--space-24) 0;
}
.cloud-save-route p {
  margin: 0;
  padding: var(--space-12);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface);
  font-family: var(--font-mono);
  overflow-wrap: anywhere;
  font-size: calc(12px * var(--font-scale, 1));
  line-height: 1.7;
}
.cloud-save-route p span {
  font-family: var(--font-body);
  display: block;
  color: var(--muted);
  font-size: calc(11px * var(--font-scale, 1));
  margin-bottom: 6px;
}
.cloud-save-route-arrow {
  transform: rotate(-90deg);
  color: var(--accent);
  text-align: center;
}
.cloud-save-actions,
.cloud-save-choice-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  align-items: center;
}
.cloud-save-actions small {
  margin-left: auto;
  color: var(--muted);
  font-size: calc(11px * var(--font-scale, 1));
}
.cloud-save-choice {
  margin-top: var(--space-24);
  padding: var(--space-20);
  border-radius: var(--radius-lg);
  background: var(--surface);
  border: 1px solid var(--border);
}
h5 {
  margin: 0 0 8px;
  font-size: calc(14px * var(--font-scale, 1));
}
.cloud-save-choice p {
  font-size: calc(12px * var(--font-scale, 1));
  line-height: 1.8;
  color: var(--muted);
}
.cloud-save-choice-path {
  overflow-wrap: anywhere;
}
.cloud-save-error {
  color: var(--danger);
  font-size: calc(12px * var(--font-scale, 1));
  line-height: 1.7;
}
.cloud-save-progress {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: calc(12px * var(--font-scale, 1));
  color: var(--muted);
  line-height: 1.8;
}
.cloud-save-progress span {
  width: 8px;
  height: 8px;
  flex-shrink: 0;
  border-radius: 50%;
  background: var(--accent);
  animation: cloud-breathe 1.6s ease-in-out infinite;
}
.cloud-choice-enter-active,
.cloud-choice-leave-active {
  transition:
    opacity 240ms ease,
    transform 240ms cubic-bezier(0.2, 0.7, 0.2, 1);
}
.cloud-choice-enter-from,
.cloud-choice-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}
@keyframes cloud-breathe {
  50% {
    opacity: 0.35;
    transform: scale(0.75);
  }
}
@container (max-width:600px) {
  .cloud-save-panel {
    padding: var(--space-20);
  }
  header {
    flex-wrap: wrap;
  }
  .cloud-save-route {
    grid-template-columns: 1fr;
    gap: 4px;
  }
  .cloud-save-route-arrow {
    transform: none;
  }
  .cloud-save-actions small {
    margin-left: 0;
    width: 100%;
  }
}
@media (prefers-reduced-motion: reduce) {
  *,
  *::before,
  *::after {
    animation: none !important;
    transition: none !important;
  }
}
:global(:root[data-motion='reduced'] .cloud-save-panel),
:global(:root[data-motion='reduced'] .cloud-choice-enter-active),
:global(:root[data-motion='reduced'] .cloud-choice-leave-active) {
  transition: none;
}
:global(:root[data-motion='reduced'] .cloud-save-progress span) {
  animation: none;
}
</style>

<style scoped>
.cloud-save-storage {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-8);
  border-top: 1px solid var(--border);
  padding-top: var(--space-16);
  margin-top: var(--space-20);
  color: var(--muted);
}
.cloud-save-storage p {
  flex: 1 1 200px;
  margin: 0;
  font-size: calc(11px * var(--font-scale, 1));
  line-height: 1.8;
}
.cloud-save-storage p span {
  display: block;
  color: var(--accent-ink, var(--accent));
}
.cloud-save-storage .quiet-button {
  font-size: calc(11px * var(--font-scale, 1));
}
.cloud-recovery-dialog {
  margin: auto;
  width: min(680px, calc(100vw - 32px));
  max-height: calc(100dvh - 48px);
  overflow: auto;
  background: var(--surface);
  color: var(--text);
}
.cloud-recovery-dialog h2 {
  margin: var(--space-12) 0;
}
.cloud-recovery-dialog p {
  margin: var(--space-8) 0;
  font-size: var(--type-small);
  color: var(--muted);
  line-height: 1.8;
}
.cloud-recovery-list {
  display: grid;
  gap: var(--space-12);
  margin: var(--space-24) 0;
}
.cloud-recovery-list label {
  display: flex;
  align-items: flex-start;
  gap: var(--space-12);
  padding: var(--space-16);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
}
.cloud-recovery-list strong {
  font-family: var(--font-mono);
  font-weight: 400;
  font-size: var(--type-caption);
  overflow-wrap: anywhere;
}
.cloud-recovery-list small {
  display: block;
  color: var(--muted);
  margin-top: var(--space-8);
}
.cloud-recovery-list input {
  flex-shrink: 0;
  accent-color: var(--accent);
}
.cloud-recovery-dialog footer {
  display: flex;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: var(--space-12);
}
</style>
