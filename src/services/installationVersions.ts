import type { GameInstallation } from '../types/domain';

export function installationSource(installation: GameInstallation) {
  if (installation.source === 'steam') return 'Steam';
  if (installation.import_origin === 'hikarifield') return 'HikariField';
  return '本地';
}

export function installationOptions(installations: GameInstallation[]) {
  const locals = installations.filter(
    (item) => installationSource(item) === '本地',
  );
  return installations.map((item) => {
    const source = installationSource(item);
    return {
      value: item.id,
      label:
        source === '本地' && locals.length > 1
          ? `本地版本 ${locals.findIndex((local) => local.id === item.id) + 1}`
          : source,
      source,
      path: item.absolute_path,
      caption:
        item.source === 'steam'
          ? `AppID ${item.steam_app_id ?? '待配置'}`
          : '独立启动配置',
      valid: item.path_valid,
    };
  });
}
