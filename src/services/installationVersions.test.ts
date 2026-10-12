import { describe, expect, it } from 'vitest';
import { installationOptions } from './installationVersions';
import type { GameInstallation } from '../types/domain';
function install(
  id: string,
  source: GameInstallation['source'],
  import_origin?: 'hikarifield',
): GameInstallation {
  return {
    id,
    game_id: 'game',
    absolute_path: `C:/Games/${id}`,
    executable_path: null,
    source,
    import_origin,
    steam_app_id: source === 'steam' ? '1829980' : null,
    path_valid: true,
  };
}
describe('launch version names', () => {
  it('numbers only local versions and retains storefront prefixes', () => {
    const items = [
      install('hf', 'local', 'hikarifield'),
      install('local-a', 'manual'),
      install('steam', 'steam'),
      install('local-b', 'unknown'),
    ];
    expect(installationOptions(items).map((item) => item.label)).toEqual([
      'HikariField',
      '本地版本 1',
      'Steam',
      '本地版本 2',
    ]);
    expect(
      installationOptions(items.filter((item) => item.id !== 'local-a')).map(
        (item) => item.label,
      ),
    ).toEqual(['HikariField', 'Steam', '本地']);
  });
});
