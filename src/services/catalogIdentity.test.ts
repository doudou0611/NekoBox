import { describe, expect, it } from 'vitest';
import { catalogBindingKey } from './catalogIdentity';
import type { SourcedField } from '../types/domain';
const field = (provider: string, value = '平台名称'): SourcedField => ({
  provider,
  field: 'title',
  remote_id: '123',
  value: JSON.stringify(value),
  manually_edited: false,
  cached: false,
  fetched_at: null,
});
describe('平台补充资料身份', () => {
  it('Steam 与 HIKARIFIELD 名称更新会重新加载，其他来源显示名称不触发关联变化', () => {
    for (const source of ['steam', 'hikarifield']) {
      expect(catalogBindingKey([field(source)])).not.toBe('[]');
      expect(catalogBindingKey([field(source)])).not.toBe(
        catalogBindingKey([field(source, '新平台名称')]),
      );
    }
    expect(catalogBindingKey([field('vndb')])).toBe(
      catalogBindingKey([field('vndb', '其他译名')]),
    );
  });
  it('忽略手动名称并保持来源排列和重复记录不影响身份', () => {
    const steam = field('steam'),
      hikari = field('hikarifield');
    expect(catalogBindingKey([steam, hikari, steam])).toBe(
      catalogBindingKey([hikari, steam]),
    );
    expect(catalogBindingKey([{ ...steam, manually_edited: true }])).toBe('[]');
  });
});
