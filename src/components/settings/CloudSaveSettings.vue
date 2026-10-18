<script setup lang="ts">
import { formatPath } from '../../services/pathDisplay';
import { onMounted, ref } from 'vue';
import SettingsSection from './SettingsSection.vue';
import PreviewIcon from '../preview/PreviewIcon.vue';
import { desktop, errorText, notify } from '../../stores/library';
import {
  cloudSaveRoot,
  chooseCloudSaveRoot,
  loadCloudSaveRoot,
} from '../../stores/cloudSaves';
const busy = ref(false);
const error = ref('');
onMounted(() => {
  void loadCloudSaveRoot().catch((e) => {
    error.value = errorText(e);
  });
});
async function choose() {
  if (busy.value) return;
  busy.value = true;
  error.value = '';
  try {
    if (await chooseCloudSaveRoot())
      notify('同步盘数据根目录已保存，连接游戏存档时将确认采用哪份进度。');
  } catch (e) {
    error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <SettingsSection
    title="同步盘存档"
    description="让存档留在熟悉的位置，让进度随同步盘同行。"
  >
    <article class="settings-card cloud-save-settings" :aria-busy="busy">
      <div class="cloud-save-setting-intro">
        <span class="cloud-save-setting-icon"
          ><PreviewIcon name="saves" :size="24"
        /></span>
        <div>
          <h3>为游戏数据选择一个家</h3>
          <p>
            选择
            OneDrive、坚果云或其他同步盘中的文件夹。游戏存档按游戏名称直接保存在此目录下，软件自动备份保存在
            Backup 文件夹，文件变化由同步盘自动传输。
          </p>
        </div>
      </div>
      <div class="cloud-save-root">
        <span>同步盘数据根目录</span
        ><Transition name="cloud-root" mode="out-in"
          ><p :key="cloudSaveRoot ?? 'empty'">
            {{ formatPath(cloudSaveRoot) || '首次连接存档时也可以选择' }}
          </p></Transition
        >
      </div>
      <div class="preference-actions">
        <button
          class="secondary-button"
          :disabled="busy || !desktop"
          @click="choose"
        >
          <PreviewIcon name="saves" :size="16" />{{
            busy ? '正在选择…' : cloudSaveRoot ? '更改文件夹' : '选择文件夹'
          }}
        </button>
      </div>
      <p class="settings-explanation">
        请在游戏详情中配置存档路径并连接同步盘。检测到同名目录时，先选择采用本地或同步盘进度，确认后再覆盖。已有连接继续使用原目录，切换电脑前请等待同步完成。
      </p>
      <p v-if="!desktop" class="settings-explanation">
        在桌面软件中选择同步盘并连接实际存档。
      </p>
      <p v-if="error" role="alert" class="cloud-save-error">{{ error }}</p>
    </article>
  </SettingsSection>
</template>
<style scoped>
.cloud-save-setting-intro {
  display: flex;
  gap: 18px;
  align-items: center;
}
.cloud-save-setting-icon {
  display: grid;
  place-items: center;
  flex: 0 0 54px;
  height: 54px;
  border-radius: 18px;
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 10%, transparent);
}
.cloud-save-setting-intro h3 {
  margin: 0 0 8px;
  font-size: 16px;
}
.cloud-save-setting-intro p,
.cloud-save-root p {
  margin: 0;
  line-height: 1.7;
  overflow-wrap: anywhere;
}
.cloud-save-setting-intro p {
  color: var(--muted);
}
.cloud-save-root {
  margin: 24px 0 16px;
  padding: 16px 20px;
  border: 1px solid var(--border);
  border-radius: 16px;
  background: color-mix(in srgb, var(--accent) 3%, transparent);
}
.cloud-save-root span {
  display: block;
  font-size: 12px;
  color: var(--muted);
  margin-bottom: 8px;
}
.cloud-save-error {
  color: var(--danger, #b94d59);
}
.cloud-root-enter-active,
.cloud-root-leave-active {
  transition:
    opacity 180ms ease,
    transform 180ms ease;
}
.cloud-root-enter-from {
  opacity: 0;
  transform: translateY(5px);
}
.cloud-root-leave-to {
  opacity: 0;
  transform: translateY(-5px);
}
@media (prefers-reduced-motion: reduce) {
  .cloud-root-enter-active,
  .cloud-root-leave-active {
    transition: none;
  }
}
:global(:root[data-motion='reduced'] .cloud-root-enter-active),
:global(:root[data-motion='reduced'] .cloud-root-leave-active) {
  transition: none;
}
</style>
