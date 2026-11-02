export type CustomFieldType =
  'text' | 'number' | 'boolean' | 'date' | 'single_select' | 'multi_select';

/** Canonical stored values never use null; clearing removes the value record. */
export type CustomFieldValueData = string | number | boolean | string[];

export interface CustomFieldOption {
  id: string;
  label: string;
}

export interface CustomFieldOptionInput {
  id?: string;
  label: string;
}

export interface CustomFieldDefinition {
  id: string;
  key: string;
  name: string;
  value_type: CustomFieldType;
  options: CustomFieldOption[];
  sort_order: number;
  created_at: string;
  updated_at: string;
}

export interface CustomFieldValue {
  game_id: string;
  definition_id: string;
  value: CustomFieldValueData;
  created_at: string;
  updated_at: string;
}

export interface ListCustomFieldsRequest {
  game_id: string;
}

export interface CustomFieldsSnapshot {
  game_id: string;
  definitions: CustomFieldDefinition[];
  values: CustomFieldValue[];
}

export interface CreateCustomFieldRequest {
  name: string;
  value_type: CustomFieldType;
  options: CustomFieldOptionInput[];
}

export interface UpdateCustomFieldRequest {
  definition_id: string;
  name: string;
  value_type: CustomFieldType;
  options: CustomFieldOptionInput[];
  convert_existing: boolean;
}

export interface ValueConversionFailure {
  game_id: string;
  value: CustomFieldValueData;
  reason: string;
}

export interface UpdateCustomFieldResponse {
  applied: boolean;
  definition: CustomFieldDefinition;
  converted_values: number;
  unconvertible_values: ValueConversionFailure[];
}

export interface ReorderCustomFieldsRequest {
  definition_ids: string[];
}

export interface PreviewDeleteCustomFieldRequest {
  definition_id: string;
}

export interface CustomFieldDeleteImpact {
  definition: CustomFieldDefinition;
  value_count: number;
  game_count: number;
}

export interface DeleteCustomFieldRequest {
  definition_id: string;
  expected_value_count: number;
  confirmed: true;
}

export interface CustomFieldDeleteOutcome {
  definition_id: string;
  deleted: boolean;
  deleted_values: number;
}

export interface SetCustomFieldValueRequest {
  game_id: string;
  definition_id: string;
  value: CustomFieldValueData;
}

export interface ClearCustomFieldValueRequest {
  game_id: string;
  definition_id: string;
}
