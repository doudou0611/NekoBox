import { createApp } from 'vue';
import { createPinia } from 'pinia';
import App from './App.vue';
import './style.css';
import './appearance.css';
import './settings.css';
import './sidebar-tools.css';
import './detail-workspace.css';
import './typography.css';
import { createAppRouter } from './router';
import { isTauri } from '@tauri-apps/api/core';
import { invokeApi } from './services/client';
import AlreadyRunning from './components/AlreadyRunning.vue';

async function start() {
  if (isTauri()) {
    try {
      const status = await invokeApi('backend_status', {});
      if (
        !status.success &&
        status.error_code === 'CONFLICT' &&
        status.message === 'NekoBox 已在运行。'
      ) {
        createApp(AlreadyRunning).mount('#app');
        return;
      }
    } catch {
      // Other startup errors retain the regular app's error reporting.
    }
  }
  createApp(App).use(createPinia()).use(createAppRouter()).mount('#app');
}
void start();
