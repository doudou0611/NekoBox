import { describe, expect, it } from 'vitest';
import {
  CUSTOM_FIELD_TYPE_LABELS,
  createCustomFieldsService,
  emptyValueForType,
  valueForDefinition,
  type CustomFieldCommandName,
  type CustomFieldCommandPayloads,
  type CustomFieldCommandResults,
  type CustomFieldsRpc,
} from './customFields';
import type {
  CustomFieldDefinition,
  CustomFieldValue,
} from '../types/customFields';

const field: CustomFieldDefinition = {
  id: 'definition-1',
  key: 'field_stable',
  name: '收藏原因',
  value_type: 'single_select',
  options: [
    { id: 'option-1', label: '音乐' },
    { id: 'option-2', label: '剧情' },
  ],
  sort_order: 0,
  created_at: '2026-11-01T00:00:00Z',
  updated_at: '2026-11-01T00:00:00Z',
};
const value: CustomFieldValue = {
  game_id: 'game-1',
  definition_id: field.id,
  value: 'option-1',
  created_at: '2026-11-01T00:00:00Z',
  updated_at: '2026-11-01T00:00:00Z',
};

type Handler<K extends CustomFieldCommandName> = (
  payload: CustomFieldCommandPayloads[K],
) => CustomFieldCommandResults[K] | Promise<CustomFieldCommandResults[K]>;

function fakeRpc(
  handlers: Partial<{
    [K in CustomFieldCommandName]: Handler<K>;
  }>,
) {
  const calls: {
    command: CustomFieldCommandName;
    payload: CustomFieldCommandPayloads[CustomFieldCommandName];
  }[] = [];
  const rpc: CustomFieldsRpc = {
    async call<K extends CustomFieldCommandName>(
      command: K,
      payload: CustomFieldCommandPayloads[K],
    ): Promise<CustomFieldCommandResults[K]> {
      calls.push({
        command,
        payload,
      } as {
        command: CustomFieldCommandName;
        payload: CustomFieldCommandPayloads[CustomFieldCommandName];
      });
      const handler = handlers[command] as Handler<K> | undefined;
      if (!handler) throw new Error(`missing fake handler for ${command}`);
      return handler(payload);
    },
  };
  return { rpc, calls };
}

describe('custom fields service contract', () => {
  it('maps every operation to the exact command payload and result', async () => {
    const { rpc, calls } = fakeRpc({
      list_custom_fields: () => ({
        game_id: 'game-1',
        definitions: [field],
        values: [value],
      }),
      create_custom_field: () => field,
      update_custom_field: () => ({
        applied: false,
        definition: field,
        converted_values: 0,
        unconvertible_values: [
          {
            game_id: 'game-1',
            value: 'not-a-number',
            reason: '文本值不能转换为有限数字。',
          },
        ],
      }),
      reorder_custom_fields: () => [field],
      preview_delete_custom_field: () => ({
        definition: field,
        value_count: 2,
        game_count: 1,
      }),
      delete_custom_field: () => ({
        definition_id: field.id,
        deleted: true,
        deleted_values: 2,
      }),
      set_custom_field_value: () => value,
      clear_custom_field_value: () => true,
    });
    const service = createCustomFieldsService(rpc);

    await service.list('game-1');
    await service.create({
      name: '收藏原因',
      value_type: 'single_select',
      options: [{ label: '音乐' }],
    });
    await service.update({
      definition_id: field.id,
      name: field.name,
      value_type: 'number',
      options: [],
      convert_existing: true,
    });
    await service.reorder([field.id]);
    await service.previewDelete(field.id);
    await service.delete(field.id, 2);
    await service.setValue('game-1', field.id, 'option-1');
    await service.clearValue('game-1', field.id);

    expect(calls.map((call) => call.command)).toEqual([
      'list_custom_fields',
      'create_custom_field',
      'update_custom_field',
      'reorder_custom_fields',
      'preview_delete_custom_field',
      'delete_custom_field',
      'set_custom_field_value',
      'clear_custom_field_value',
    ]);
    expect(calls[5]?.payload).toEqual({
      definition_id: field.id,
      expected_value_count: 2,
      confirmed: true,
    });
    expect(calls[6]?.payload).toEqual({
      game_id: 'game-1',
      definition_id: field.id,
      value: 'option-1',
    });
  });

  it('finds values by stable definition ID and supplies type-safe drafts', () => {
    expect(valueForDefinition([value], field.id)).toBe(value);
    expect(valueForDefinition([value], 'renamed-name')).toBeUndefined();
    expect(emptyValueForType('text')).toBe('');
    expect(emptyValueForType('number')).toBe(0);
    expect(emptyValueForType('boolean')).toBe(false);
    expect(emptyValueForType('multi_select')).toEqual([]);
    expect(CUSTOM_FIELD_TYPE_LABELS.single_select).toBe('单选');
  });
});
