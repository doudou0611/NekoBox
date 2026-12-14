<script setup lang="ts">
import { onMounted, ref } from 'vue';
import {
  api,
  errorText,
  local,
  notify,
  refreshLibrary,
} from '../../stores/library';
import type { CommandResults } from '../../types/api';

const items = ref<CommandResults['list_detached_installations']>([]);
const targets = ref<Record<string, string>>({});
const busy = ref(false);
const error = ref('');

onMounted(async () => {
  try {
    items.value = await api('list_detached_installations', {});
  } catch (cause) {
    error.value = errorText(cause);
  }
});

async function restore(id: string, gameId: string | null) {
  if (busy.value) return;
  busy.value = true;
  error.value = '';
  try {
    await api('restore_detached_installation', {
      installation_id: id,
      game_id: gameId,
    });
    items.value = items.value.filter((item) => item.id !== id);
    notify(gameId ? '已关联到所选作品。' : '已作为独立作品导入。');
    await refreshLibrary({ reloadDetails: true });
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <section
    v-if="items.length || error"
    class="pending-installs"
    aria-label="待关联的本地安装"
  >
    <h4>待关联的本地安装</h4>
    <p v-if="items.length">
      旧版同步留下了以下安装目录。可以关联已有作品，也可以保留启动设置，单独导入。
    </p>
    <p v-if="error" role="alert">{{ error }}</p>
    <div v-for="item in items" :key="item.id" class="installation">
      <strong>{{ item.title || item.folder_name }}</strong>
      <small>{{ item.path }}</small>
      <select
        v-model="targets[item.id]"
        :disabled="busy"
        :aria-label="`为 ${item.title || item.folder_name} 选择作品`"
      >
        <option :value="undefined" disabled>请选择作品</option>
        <option v-for="game in local.records" :key="game.id" :value="game.id">
          {{ game.title }}
        </option>
      </select>
      <div class="restore-actions">
        <button
          type="button"
          class="secondary-button"
          :disabled="busy || !targets[item.id]"
          @click="restore(item.id, targets[item.id]!)"
        >
          重新关联
        </button>
        <button
          type="button"
          class="secondary-button"
          :disabled="busy"
          @click="restore(item.id, null)"
        >
          作为独立作品导入
        </button>
      </div>
    </div>
  </section>
</template>
<style scoped>
.pending-installs,
.installation {
  display: grid;
  gap: 8px;
  min-width: 0;
  overflow-wrap: anywhere;
}
.pending-installs {
  padding-bottom: 16px;
  border-bottom: 1px solid var(--border);
}
.installation select {
  min-width: 0;
  width: 100%;
}
.restore-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
small,
p {
  color: var(--muted);
}
[role='alert'] {
  color: var(--danger);
}
</style>
