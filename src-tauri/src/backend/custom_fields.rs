//! IPC-facing custom metadata requests and responses.

use super::{Backend, Result, ServiceError};
use crate::{
    database::custom_fields::{
        self, CustomFieldDefinition, CustomFieldDeleteImpact, CustomFieldDeleteOutcome,
        CustomFieldError, CustomFieldOptionInput, CustomFieldType, CustomFieldValueRecord,
        CustomFieldsSnapshot, NewCustomFieldDefinition, UpdateCustomFieldDefinition,
        ValueConversionFailure,
    },
    domain::protocol::ErrorCode,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct ListCustomFieldsRequest {
    pub game_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateCustomFieldRequest {
    pub name: String,
    pub value_type: CustomFieldType,
    #[serde(default)]
    pub options: Vec<CustomFieldOptionInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateCustomFieldRequest {
    pub definition_id: String,
    pub name: String,
    pub value_type: CustomFieldType,
    #[serde(default)]
    pub options: Vec<CustomFieldOptionInput>,
    #[serde(default)]
    pub convert_existing: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReorderCustomFieldsRequest {
    pub definition_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreviewDeleteCustomFieldRequest {
    pub definition_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeleteCustomFieldRequest {
    pub definition_id: String,
    pub expected_value_count: i64,
    #[serde(deserialize_with = "crate::domain::requests::require_true")]
    pub confirmed: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetCustomFieldValueRequest {
    pub game_id: String,
    pub definition_id: String,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClearCustomFieldValueRequest {
    pub game_id: String,
    pub definition_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCustomFieldResponse {
    pub applied: bool,
    pub definition: CustomFieldDefinition,
    pub converted_values: usize,
    pub unconvertible_values: Vec<ValueConversionFailure>,
}

fn service_error(error: CustomFieldError) -> ServiceError {
    match error {
        CustomFieldError::Database(_) => ServiceError(
            ErrorCode::DatabaseError,
            "自定义字段数据库操作失败，请检查数据目录及数据库版本。",
        ),
        CustomFieldError::Invalid(message) => ServiceError(ErrorCode::InvalidRequest, message),
        CustomFieldError::NotFound => ServiceError(ErrorCode::NotFound, "自定义字段或作品不存在。"),
        CustomFieldError::Conflict(message) => ServiceError(ErrorCode::Conflict, message),
        CustomFieldError::ConfirmationRequired => ServiceError(
            ErrorCode::Conflict,
            "已有字段值需要确认转换；请确认后重新保存字段类型或选项。",
        ),
        CustomFieldError::DeletePreviewStale => ServiceError(
            ErrorCode::Conflict,
            "字段值数量已变化，请重新查看影响范围后再确认删除。",
        ),
    }
}

fn map<T>(result: custom_fields::Result<T>) -> Result<T> {
    result.map_err(service_error)
}

impl Backend {
    pub fn list_custom_fields(
        &self,
        request: ListCustomFieldsRequest,
    ) -> Result<CustomFieldsSnapshot> {
        map(self.database()?.custom_fields_for_game(&request.game_id))
    }

    pub fn create_custom_field(
        &self,
        request: CreateCustomFieldRequest,
    ) -> Result<CustomFieldDefinition> {
        map(self
            .database()?
            .create_custom_field_definition(NewCustomFieldDefinition {
                name: request.name,
                value_type: request.value_type,
                options: request.options,
            }))
    }

    pub fn update_custom_field(
        &self,
        request: UpdateCustomFieldRequest,
    ) -> Result<UpdateCustomFieldResponse> {
        let outcome =
            map(self
                .database()?
                .update_custom_field_definition(UpdateCustomFieldDefinition {
                    definition_id: request.definition_id,
                    name: request.name,
                    value_type: request.value_type,
                    options: request.options,
                    convert_existing: request.convert_existing,
                }))?;
        Ok(UpdateCustomFieldResponse {
            applied: outcome.applied,
            definition: outcome.definition,
            converted_values: outcome.converted_values,
            unconvertible_values: outcome.unconvertible_values,
        })
    }

    pub fn reorder_custom_fields(
        &self,
        request: ReorderCustomFieldsRequest,
    ) -> Result<Vec<CustomFieldDefinition>> {
        map(self
            .database()?
            .reorder_custom_field_definitions(&request.definition_ids))
    }

    pub fn preview_delete_custom_field(
        &self,
        request: PreviewDeleteCustomFieldRequest,
    ) -> Result<CustomFieldDeleteImpact> {
        map(self
            .database()?
            .custom_field_delete_impact(&request.definition_id))
    }

    pub fn delete_custom_field(
        &self,
        request: DeleteCustomFieldRequest,
    ) -> Result<CustomFieldDeleteOutcome> {
        map(self.database()?.delete_custom_field_definition(
            &request.definition_id,
            request.expected_value_count,
            request.confirmed,
        ))
    }

    pub fn set_custom_field_value(
        &self,
        request: SetCustomFieldValueRequest,
    ) -> Result<CustomFieldValueRecord> {
        map(self.database()?.set_custom_field_value(
            &request.game_id,
            &request.definition_id,
            request.value,
        ))
    }

    pub fn clear_custom_field_value(&self, request: ClearCustomFieldValueRequest) -> Result<bool> {
        map(self
            .database()?
            .clear_custom_field_value(&request.game_id, &request.definition_id))
    }
}
