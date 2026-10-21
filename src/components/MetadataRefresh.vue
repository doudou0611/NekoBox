<script setup lang="ts">
import SettingsSection from './settings/SettingsSection.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import { computed } from 'vue';
import { desktop } from '../stores/library';
import {
  metadataRefresh,
  refreshIsActive,
  openMetadataRefresh,
} from '../stores/metadataRefresh';
const active = computed(() => refreshIsActive());
</script>
<template>
  <SettingsSection
    title="更新已导入游戏"
    description="为收藏补齐新资料，以本轮策略更新游戏库。"
  >
    <article class="settings-card refresh-entry">
      <div class="refresh-entry-icon">
        <PreviewIcon name="shuffle" :size="26" />
      </div>
      <div class="refresh-entry-copy">
        <strong>{{
          active ? '游戏库正在更新' : '让作品资料，保持新鲜。'
        }}</strong>
        <p class="settings-note">
          自选单源或 Mixed 字段排序，逐部查看结果，支持后台运行。
        </p>
        <p v-if="metadataRefresh.state?.task_id" class="settings-note">
          已处理 {{ metadataRefresh.state.processed }} /
          {{ metadataRefresh.state.total }} · 更新
          {{ metadataRefresh.state.succeeded }} · 失败
          {{ metadataRefresh.state.failed }}
        </p>
      </div>
      <button
        class="primary-button"
        :disabled="!desktop"
        @click="openMetadataRefresh"
      >
        {{
          active
            ? '查看更新进度'
            : metadataRefresh.state?.task_id
              ? '打开更新总览'
              : '更新全库元数据'
        }}<PreviewIcon name="arrow" :size="16" />
      </button>
    </article>
  </SettingsSection>
</template>
<style scoped>
.refresh-entry {
  display: flex;
  align-items: center;
  gap: 18px;
}
.refresh-entry-icon {
  display: grid;
  place-items: center;
  width: 54px;
  height: 54px;
  flex: 0 0 auto;
  border-radius: 18px;
  background: color-mix(in srgb, var(--accent) 12%, transparent);
  color: var(--accent);
}
.refresh-entry-copy {
  flex: 1;
}
.refresh-entry-copy strong {
  font-size: 16px;
}
.refresh-entry-copy p {
  margin: 6px 0 0;
}
@media (max-width: 850px) {
  .refresh-entry {
    flex-wrap: wrap;
  }
}
</style>
