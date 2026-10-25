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
import { prepareStartupTypography } from './services/startupTypography';
import { notify } from './stores/library';
import StartupLoading from './components/StartupLoading.vue';
import { applyStartupGlass } from './composables/useDesktopMaterial';
import { beginStartup, cancelStartup, setStartupPhase } from './stores/startup';

async function start() {
  let typographyNotice: string | null = null;
  if (isTauri()) {
    beginStartup();
    applyStartupGlass();
    const root = document.getElementById('app')!;
    root.inert = true;
    root.setAttribute('aria-busy', 'true');
    const host = document.createElement('div');
    host.id = 'startup-loading-host';
    document.body.append(host);
    const release = () => {
      root.inert = false;
      root.removeAttribute('aria-busy');
      loadingApp.unmount();
      host.remove();
    };
    const loadingApp = createApp(StartupLoading, {
      onReleased: () => {
        release();
        root
          .querySelector<HTMLElement>(
            '.primary-navigation a[aria-current="page"]',
          )
          ?.focus({ preventScroll: true });
      },
    });
    loadingApp.mount(host);
    try {
      const status = await invokeApi('backend_status', {});
      if (
        !status.success &&
        status.error_code === 'CONFLICT' &&
        status.message === 'NekoBox 已在运行。'
      ) {
        cancelStartup();
        release();
        createApp(AlreadyRunning).mount('#app');
        return;
      }
    } catch {
      // Other startup errors retain the regular app's error reporting.
    }
    setStartupPhase('appearance');
    typographyNotice = await prepareStartupTypography();
    setStartupPhase('library');
  }
  createApp(App).use(createPinia()).use(createAppRouter()).mount('#app');
  if (typographyNotice) notify(typographyNotice);
}
void start();
