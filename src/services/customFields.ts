import type {
  ClearCustomFieldValueRequest,
  CreateCustomFieldRequest,
  CustomFieldDefinition,
  CustomFieldDeleteImpact,
  CustomFieldDeleteOutcome,
  CustomFieldsSnapshot,
  CustomFieldType,
  CustomFieldValue,
  CustomFieldValueData,
  DeleteCustomFieldRequest,
  ListCustomFieldsRequest,
  PreviewDeleteCustomFieldRequest,
  ReorderCustomFieldsRequest,
  SetCustomFieldValueRequest,
  UpdateCustomFieldRequest,
  UpdateCustomFieldResponse,
} from '../types/customFields';

export interface CustomFieldCommandPayloads {
  list_custom_fields: ListCustomFieldsRequest;
  create_custom_field: CreateCustomFieldRequest;
  update_custom_field: UpdateCustomFieldRequest;
  reorder_custom_fields: ReorderCustomFieldsRequest;
  preview_delete_custom_field: PreviewDeleteCustomFieldRequest;
  delete_custom_field: DeleteCustomFieldRequest;
  set_custom_field_value: SetCustomFieldValueRequest;
  clear_custom_field_value: ClearCustomFieldValueRequest;
}

export interface CustomFieldCommandResults {
  list_custom_fields: CustomFieldsSnapshot;
  create_custom_field: CustomFieldDefinition;
  update_custom_field: UpdateCustomFieldResponse;
  reorder_custom_fields: CustomFieldDefinition[];
  preview_delete_custom_field: CustomFieldDeleteImpact;
  delete_custom_field: CustomFieldDeleteOutcome;
  set_custom_field_value: CustomFieldValue;
  clear_custom_field_value: boolean;
}

export type CustomFieldCommandName = keyof CustomFieldCommandPayloads;

/** Injected by the detail screen and typed against the central command maps. */
export interface CustomFieldsRpc {
  call<K extends CustomFieldCommandName>(
    command: K,
    payload: CustomFieldCommandPayloads[K],
  ): Promise<CustomFieldCommandResults[K]>;
}

export interface CustomFieldsService {
  list(gameId: string): Promise<CustomFieldsSnapshot>;
  create(request: CreateCustomFieldRequest): Promise<CustomFieldDefinition>;
  update(request: UpdateCustomFieldRequest): Promise<UpdateCustomFieldResponse>;
  reorder(definitionIds: string[]): Promise<CustomFieldDefinition[]>;
  previewDelete(definitionId: string): Promise<CustomFieldDeleteImpact>;
  delete(
    definitionId: string,
    expectedValueCount: number,
  ): Promise<CustomFieldDeleteOutcome>;
  setValue(
    gameId: string,
    definitionId: string,
    value: CustomFieldValueData,
  ): Promise<CustomFieldValue>;
  clearValue(gameId: string, definitionId: string): Promise<boolean>;
}

export const CUSTOM_FIELD_TYPE_LABELS: Record<CustomFieldType, string> = {
  text: '文本',
  number: '数值',
  boolean: '是 / 否',
  date: '日期',
  single_select: '单选',
  multi_select: '多选',
};

export function valueForDefinition(
  values: CustomFieldValue[],
  definitionId: string,
): CustomFieldValue | undefined {
  return values.find((value) => value.definition_id === definitionId);
}

export function emptyValueForType(type: CustomFieldType): CustomFieldValueData {
  if (type === 'boolean') return false;
  if (type === 'multi_select') return [];
  if (type === 'number') return 0;
  return '';
}

export function createCustomFieldsService(
  rpc: CustomFieldsRpc,
): CustomFieldsService {
  return {
    list: (gameId) => rpc.call('list_custom_fields', { game_id: gameId }),
    create: (request) => rpc.call('create_custom_field', request),
    update: (request) => rpc.call('update_custom_field', request),
    reorder: (definitionIds) =>
      rpc.call('reorder_custom_fields', {
        definition_ids: definitionIds,
      }),
    previewDelete: (definitionId) =>
      rpc.call('preview_delete_custom_field', {
        definition_id: definitionId,
      }),
    delete: (definitionId, expectedValueCount) =>
      rpc.call('delete_custom_field', {
        definition_id: definitionId,
        expected_value_count: expectedValueCount,
        confirmed: true,
      }),
    setValue: (gameId, definitionId, value) =>
      rpc.call('set_custom_field_value', {
        game_id: gameId,
        definition_id: definitionId,
        value,
      }),
    clearValue: (gameId, definitionId) =>
      rpc.call('clear_custom_field_value', {
        game_id: gameId,
        definition_id: definitionId,
      }),
  };
}
