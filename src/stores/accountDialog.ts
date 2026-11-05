import { reactive } from 'vue';
export type AccountProvider =
  'nekobox' | 'bangumi' | 'hikarinagi' | 'hikarifield' | 'nextmoe';
export const accountDialog = reactive({
  open: false,
  provider: 'nekobox' as AccountProvider,
});
export function openAccountDialog(provider: AccountProvider = 'nekobox') {
  accountDialog.provider = provider;
  accountDialog.open = true;
}
