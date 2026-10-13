import { ref } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import { api, desktop } from './library';

export const cloudSaveRoot = ref<string | null>(null);
export async function loadCloudSaveRoot() {
  if (desktop)
    cloudSaveRoot.value = (await api('get_cloud_save_root', {})) || null;
  return cloudSaveRoot.value;
}
export async function chooseCloudSaveRoot(): Promise<boolean> {
  if (!desktop) return false;
  const path = await open({
    directory: true,
    multiple: false,
    title: '选择同步盘中的 NekoBox 数据根目录',
    defaultPath: cloudSaveRoot.value ?? undefined,
  });
  if (typeof path !== 'string') return false;
  cloudSaveRoot.value = await api('set_cloud_save_root', { path });
  return true;
}
