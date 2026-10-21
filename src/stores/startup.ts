import { reactive } from 'vue';
export type StartupPhase = 'database' | 'appearance' | 'library' | 'error';
export const startup = reactive({
  active: false,
  phase: 'database' as StartupPhase,
  error: '',
});
let retry: (() => void) | undefined;
export function beginStartup() {
  startup.active = true;
  startup.phase = 'database';
  startup.error = '';
}
export function setStartupPhase(phase: StartupPhase) {
  if (startup.active) startup.phase = phase;
}
export function finishStartup() {
  if (startup.phase !== 'error') startup.active = false;
}
export function cancelStartup() {
  startup.active = false;
  startup.error = '';
  retry = undefined;
}
export function failStartup(message: string) {
  if (!startup.active) return;
  startup.phase = 'error';
  startup.error = message;
}
export function setStartupRetry(handler?: () => void) {
  retry = handler;
}
export function retryStartup() {
  if (!startup.active || startup.phase !== 'error' || !retry) return;
  startup.error = '';
  startup.phase = 'library';
  retry();
}
