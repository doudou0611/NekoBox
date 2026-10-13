<script setup lang="ts">
import SettingsSection from './settings/SettingsSection.vue';
import { onMounted, ref } from 'vue';
import { api, errorText, notify } from '../stores/library';
import { chooseDatabaseSnapshot } from '../services/databaseTransfer';
import type { DatabaseImportPreview } from '../types/transfer';
const props = defineProps<{ disabled?: boolean }>();
const emit = defineEmits<{ pending: [value: boolean] }>();
const busy = ref(false);
const error = ref('');
const pending = ref(false);
const preview = ref<DatabaseImportPreview | null>(null);
const dialog = ref<HTMLDialogElement | null>(null);
async function selectImport() {
  if (props.disabled || busy.value || pending.value) return;
  busy.value = true;
  error.value = '';
  try {
    const path = await chooseDatabaseSnapshot();
    if (!path) return;
    preview.value = await api('preview_database_import', { path });
    dialog.value?.showModal();
  } catch (e) {
    error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
async function confirmImport() {
  if (props.disabled || busy.value || !preview.value) return;
  busy.value = true;
  error.value = '';
  try {
    pending.value = (
      await api('confirm_database_import', {
        confirmation_token: preview.value.confirmation_token,
        confirmed: true,
      })
    ).pending_restart;
    emit('pending', pending.value);
    dialog.value?.close();
    notify('数据库导入已安排，请退出并重新打开软件。');
  } catch (e) {
    error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
async function cancelImport() {
  if (props.disabled || busy.value) return;
  busy.value = true;
  error.value = '';
  try {
    pending.value = (await api('cancel_database_import', {})).pending_restart;
    emit('pending', pending.value);
    dialog.value?.close();
    preview.value = null;
    notify('已取消数据库导入。');
  } catch (e) {
    error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
onMounted(async () => {
  try {
    const status = await api('database_transfer_status', {});
    pending.value = status.pending_restart;
    emit('pending', pending.value);
    error.value = status.last_import_error ?? '';
  } catch (e) {
    error.value = errorText(e);
  }
});
</script>
<template>
  <SettingsSection
    title="旧版数据库导入"
    description="兼容之前保存的 SQLite 数据库快照。"
  >
    <div class="settings-card">
      <p class="settings-explanation">
        旧版快照仅包含资料与附件索引；迁移图片和设置请使用上方的游戏库导出。
      </p>
      <p v-if="error && !dialog?.open" class="transfer-error" role="alert">
        {{ error }}
      </p>
      <p v-if="pending" role="status">
        导入将在下次启动时替换当前库。重启前新增的记录不会合并到导入库，可先导出保存，或取消导入。
      </p>
      <div class="preference-actions">
        <button
          class="secondary-button"
          :disabled="disabled || busy || pending"
          @click="selectImport"
        >
          导入数据库
        </button>
        <button
          v-if="pending"
          class="quiet-button"
          :disabled="disabled || busy"
          @click="cancelImport"
        >
          取消待导入任务
        </button>
      </div>
    </div>
  </SettingsSection>
  <dialog
    ref="dialog"
    class="ui-dialog transfer-dialog"
    aria-labelledby="database-import-title"
    @cancel.prevent="!busy && cancelImport()"
  >
    <h2 id="database-import-title">替换当前游戏库？</h2>
    <p v-if="preview">
      备份包含 {{ preview.counts.games }} 个作品、{{
        preview.counts.installations
      }}
      个安装、{{ preview.counts.collections }} 个分组和
      {{ preview.counts.sessions }} 次游玩记录。
    </p>
    <p>
      确认后，下次启动会先备份当前数据库，再替换为所选数据库。这不会合并两份库，也不会复制或修改游戏与存档文件。确认有效期为五分钟。
    </p>
    <p v-if="error" class="transfer-error" role="alert">{{ error }}</p>
    <div class="preference-actions">
      <button
        class="secondary-button"
        :disabled="disabled || busy"
        @click="cancelImport"
      >
        取消</button
      ><button
        class="primary-button"
        :disabled="disabled || busy"
        @click="confirmImport"
      >
        确认导入，重启后生效
      </button>
    </div>
  </dialog>
</template>
<style scoped>
.transfer-error {
  color: var(--danger);
}
.transfer-dialog {
  inset: 0;
  margin: auto;
  width: min(580px, calc(100vw - 40px));
  background: var(--surface);
  color: var(--text);
}
.transfer-dialog p {
  margin-block: var(--space-12);
  color: var(--muted);
  line-height: 1.8;
}
</style>
