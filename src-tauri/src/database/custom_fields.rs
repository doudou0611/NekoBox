//! Custom metadata definitions and typed per-game values.
//!
//! Display names are labels. Definitions, option identities and field keys are
//! stable opaque IDs so renames and option relabeling do not move game values.

use super::{Database, DatabaseError};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fmt,
};
use uuid::Uuid;

pub const CANONICAL_SCHEMA: &str = "nekobox.custom-fields";
pub const CANONICAL_VERSION: u32 = 1;
const MAX_FIELD_NAME_CHARS: usize = 80;
const MAX_OPTION_LABEL_CHARS: usize = 80;
const MAX_OPTIONS: usize = 100;
const MAX_TEXT_CHARS: usize = 20_000;

#[derive(Debug)]
pub enum CustomFieldError {
    Database(DatabaseError),
    Invalid(&'static str),
    NotFound,
    Conflict(&'static str),
    ConfirmationRequired,
    DeletePreviewStale,
}

pub type Result<T> = std::result::Result<T, CustomFieldError>;

impl CustomFieldError {
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Database(_) => "自定义字段数据库操作失败，请检查数据目录及数据库版本。",
            Self::Invalid(message) | Self::Conflict(message) => message,
            Self::NotFound => "自定义字段或作品不存在。",
            Self::ConfirmationRequired => {
                "已有字段值需要确认转换；请确认后重新保存字段类型或选项。"
            }
            Self::DeletePreviewStale => "字段值数量已变化，请重新查看影响范围后再确认删除。",
        }
    }
}

impl fmt::Display for CustomFieldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.user_message())
    }
}

impl Error for CustomFieldError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            _ => None,
        }
    }
}

impl From<DatabaseError> for CustomFieldError {
    fn from(value: DatabaseError) -> Self {
        Self::Database(value)
    }
}

impl From<rusqlite::Error> for CustomFieldError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Database(value.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomFieldType {
    Text,
    Number,
    Boolean,
    Date,
    SingleSelect,
    MultiSelect,
}

impl CustomFieldType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Date => "date",
            Self::SingleSelect => "single_select",
            Self::MultiSelect => "multi_select",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "text" => Ok(Self::Text),
            "number" => Ok(Self::Number),
            "boolean" => Ok(Self::Boolean),
            "date" => Ok(Self::Date),
            "single_select" => Ok(Self::SingleSelect),
            "multi_select" => Ok(Self::MultiSelect),
            _ => Err(CustomFieldError::Invalid("字段类型无效。")),
        }
    }

    fn is_select(self) -> bool {
        matches!(self, Self::SingleSelect | Self::MultiSelect)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldDefinition {
    pub id: String,
    /// Stable, machine-readable identity. It is never edited when the name changes.
    pub key: String,
    pub name: String,
    pub value_type: CustomFieldType,
    pub options: Vec<CustomFieldOption>,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldOptionInput {
    #[serde(default)]
    pub id: Option<String>,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewCustomFieldDefinition {
    pub name: String,
    pub value_type: CustomFieldType,
    #[serde(default)]
    pub options: Vec<CustomFieldOptionInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCustomFieldDefinition {
    pub definition_id: String,
    pub name: String,
    pub value_type: CustomFieldType,
    #[serde(default)]
    pub options: Vec<CustomFieldOptionInput>,
    #[serde(default)]
    pub convert_existing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldValueRecord {
    pub game_id: String,
    pub definition_id: String,
    pub value: Value,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueConversionFailure {
    pub game_id: String,
    pub value: Value,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct UpdateCustomFieldOutcome {
    pub applied: bool,
    pub definition: CustomFieldDefinition,
    pub converted_values: usize,
    pub unconvertible_values: Vec<ValueConversionFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldDeleteImpact {
    pub definition: CustomFieldDefinition,
    pub value_count: i64,
    pub game_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldDeleteOutcome {
    pub definition_id: String,
    pub deleted: bool,
    pub deleted_values: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldsSnapshot {
    pub game_id: String,
    pub definitions: Vec<CustomFieldDefinition>,
    pub values: Vec<CustomFieldValueRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFieldsCanonical {
    pub schema: String,
    pub version: u32,
    pub definitions: Vec<CustomFieldDefinition>,
    pub values: Vec<CustomFieldValueRecord>,
}

fn invalid_value(message: &'static str) -> CustomFieldError {
    CustomFieldError::Invalid(message)
}

fn validate_display_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_FIELD_NAME_CHARS {
        return Err(invalid_value("字段名称需要 1～80 个字符。"));
    }
    if name.contains('\0') {
        return Err(invalid_value("字段名称包含无效字符。"));
    }
    Ok(name.to_owned())
}

fn validate_option_id(value: &str) -> Result<String> {
    Uuid::parse_str(value)
        .map(|id| id.to_string())
        .map_err(|_| invalid_value("字段选项标识无效。"))
}

fn normalize_options(
    value_type: CustomFieldType,
    inputs: &[CustomFieldOptionInput],
) -> Result<Vec<CustomFieldOption>> {
    if value_type.is_select() {
        if inputs.is_empty() {
            return Err(invalid_value("单选或多选字段至少需要一个选项。"));
        }
        if inputs.len() > MAX_OPTIONS {
            return Err(invalid_value("一个字段最多包含 100 个选项。"));
        }
    } else if !inputs.is_empty() {
        return Err(invalid_value("只有单选或多选字段可以设置选项。"));
    }

    let mut ids = HashSet::new();
    let mut labels = HashSet::new();
    let mut options = Vec::with_capacity(inputs.len());
    for input in inputs {
        let label = input.label.trim();
        if label.is_empty() || label.chars().count() > MAX_OPTION_LABEL_CHARS {
            return Err(invalid_value("字段选项名称需要 1～80 个字符。"));
        }
        if label.contains('\0') {
            return Err(invalid_value("字段选项名称包含无效字符。"));
        }
        let id = match input.id.as_deref() {
            Some(id) => validate_option_id(id)?,
            None => Uuid::new_v4().to_string(),
        };
        if !ids.insert(id.clone()) {
            return Err(invalid_value("字段选项标识不能重复。"));
        }
        if !labels.insert(label.to_lowercase()) {
            return Err(invalid_value("字段选项名称不能重复。"));
        }
        options.push(CustomFieldOption {
            id,
            label: label.to_owned(),
        });
    }
    Ok(options)
}

fn parse_options(raw: &str) -> Result<Vec<CustomFieldOption>> {
    serde_json::from_str(raw)
        .map_err(|_| CustomFieldError::Conflict("字段选项数据损坏，请先恢复已验证的备份。"))
}

fn definition_from_row(row: &Row<'_>) -> rusqlite::Result<CustomFieldDefinition> {
    let value_type: String = row.get(3)?;
    let options_json: String = row.get(4)?;
    Ok(CustomFieldDefinition {
        id: row.get(0)?,
        key: row.get(1)?,
        name: row.get(2)?,
        value_type: CustomFieldType::parse(&value_type).map_err(|_| {
            rusqlite::Error::InvalidColumnType(3, "value_type".into(), rusqlite::types::Type::Text)
        })?,
        options: parse_options(&options_json).map_err(|_| {
            rusqlite::Error::InvalidColumnType(
                4,
                "options_json".into(),
                rusqlite::types::Type::Text,
            )
        })?,
        sort_order: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn load_definition(connection: &Connection, id: &str) -> Result<Option<CustomFieldDefinition>> {
    connection
        .query_row(
            "SELECT id,key,name,value_type,options_json,sort_order,created_at,updated_at
             FROM custom_field_definitions WHERE id=?1",
            [id],
            definition_from_row,
        )
        .optional()
        .map_err(Into::into)
}

fn require_definition(connection: &Connection, id: &str) -> Result<CustomFieldDefinition> {
    load_definition(connection, id)?.ok_or(CustomFieldError::NotFound)
}

fn require_game(connection: &Connection, game_id: &str) -> Result<()> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM games WHERE id=?1)",
        [game_id],
        |row| row.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(CustomFieldError::NotFound)
    }
}

fn option_labels(options: &[CustomFieldOption]) -> HashMap<&str, &str> {
    options
        .iter()
        .map(|option| (option.id.as_str(), option.label.as_str()))
        .collect()
}

fn option_by_label<'a>(
    options: &'a [CustomFieldOption],
    label: &str,
) -> Option<&'a CustomFieldOption> {
    options
        .iter()
        .find(|option| option.label.eq_ignore_ascii_case(label.trim()))
}

fn normalize_text(value: &Value) -> Result<Value> {
    let text = value
        .as_str()
        .ok_or(invalid_value("文本字段的值必须是字符串。"))?
        .trim();
    if text.chars().count() > MAX_TEXT_CHARS || text.contains('\0') {
        return Err(invalid_value("文本内容过长或包含无效字符。"));
    }
    if text.is_empty() {
        return Err(invalid_value("文本值不能为空；如需删除请使用清空操作。"));
    }
    Ok(Value::String(text.to_owned()))
}

fn normalize_number(value: Value) -> Result<Value> {
    let number = value
        .as_f64()
        .filter(|number| number.is_finite())
        .ok_or(invalid_value("数值字段的值必须是有限数字。"))?;
    serde_json::Number::from_f64(number)
        .map(Value::Number)
        .ok_or(invalid_value("数值字段的值必须是有限数字。"))
}

fn normalize_boolean(value: &Value) -> Result<Value> {
    value
        .as_bool()
        .map(Value::Bool)
        .ok_or(invalid_value("布尔字段的值必须是 true 或 false。"))
}

fn normalize_date(value: &Value) -> Result<Value> {
    let text = value
        .as_str()
        .ok_or(invalid_value("日期字段的值必须是 YYYY-MM-DD 字符串。"))?;
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| invalid_value("日期无效，请使用 YYYY-MM-DD 格式。"))?;
    if date.format("%Y-%m-%d").to_string() != text {
        return Err(invalid_value("日期无效，请使用 YYYY-MM-DD 格式。"));
    }
    Ok(Value::String(text.to_owned()))
}

fn option_id(options: &[CustomFieldOption], value: &str, allow_label: bool) -> Result<String> {
    if options.iter().any(|option| option.id == value) {
        return Ok(value.to_owned());
    }
    if allow_label {
        if let Some(option) = option_by_label(options, value) {
            return Ok(option.id.clone());
        }
    }
    Err(invalid_value("所选选项不存在。"))
}

fn normalize_single_select(value: &Value, options: &[CustomFieldOption]) -> Result<Value> {
    let text = value
        .as_str()
        .ok_or(invalid_value("单选字段的值必须是选项标识。"))?;
    Ok(Value::String(option_id(options, text, false)?))
}

fn normalize_multi_select(value: &Value, options: &[CustomFieldOption]) -> Result<Value> {
    let values = value
        .as_array()
        .ok_or(invalid_value("多选字段的值必须是选项标识数组。"))?;
    let mut selected = HashSet::new();
    for value in values {
        let id = value
            .as_str()
            .ok_or(invalid_value("多选字段的值必须是选项标识数组。"))?;
        selected.insert(option_id(options, id, false)?);
    }
    Ok(Value::Array(
        options
            .iter()
            .filter(|option| selected.contains(&option.id))
            .map(|option| Value::String(option.id.clone()))
            .collect(),
    ))
}

pub fn normalize_value(
    value_type: CustomFieldType,
    options: &[CustomFieldOption],
    value: Value,
) -> Result<Value> {
    match value_type {
        CustomFieldType::Text => normalize_text(&value),
        CustomFieldType::Number => normalize_number(value),
        CustomFieldType::Boolean => normalize_boolean(&value),
        CustomFieldType::Date => normalize_date(&value),
        CustomFieldType::SingleSelect => normalize_single_select(&value, options),
        CustomFieldType::MultiSelect => normalize_multi_select(&value, options),
    }
}

fn text_for_storage(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Array(_) | Value::Object(_) | Value::Null => value.to_string(),
    }
}

fn select_label(options: &[CustomFieldOption], id: &str) -> Result<String> {
    option_labels(options)
        .get(id)
        .map(|label| (*label).to_owned())
        .ok_or(invalid_value("原字段值引用的选项不存在。"))
}

fn split_multi_text(value: &str) -> Vec<&str> {
    value
        .split([',', '，', '、'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect()
}

fn convert_value(
    source: &CustomFieldDefinition,
    target: &CustomFieldDefinition,
    value: Value,
) -> Result<Value> {
    let source_value = normalize_value(source.value_type, &source.options, value.clone())?;
    if source.value_type == target.value_type {
        return normalize_value(target.value_type, &target.options, source_value);
    }

    let converted = match (source.value_type, target.value_type) {
        (_, CustomFieldType::Text) => match source.value_type {
            CustomFieldType::SingleSelect => {
                let id = source_value
                    .as_str()
                    .ok_or(invalid_value("原单选值无效。"))?;
                Value::String(select_label(&source.options, id)?)
            }
            CustomFieldType::MultiSelect => {
                let labels = source_value
                    .as_array()
                    .ok_or(invalid_value("原多选值无效。"))?
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .ok_or(invalid_value("原多选值无效。"))
                            .and_then(|id| select_label(&source.options, id))
                    })
                    .collect::<Result<Vec<_>>>()?;
                Value::String(labels.join("、"))
            }
            _ => Value::String(text_for_storage(&source_value)),
        },
        (CustomFieldType::Text | CustomFieldType::Number, CustomFieldType::Number) => {
            let text = text_for_storage(&source_value);
            let number = text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or(invalid_value("文本值不能转换为有限数字。"))?;
            Value::Number(
                serde_json::Number::from_f64(number)
                    .ok_or(invalid_value("文本值不能转换为有限数字。"))?,
            )
        }
        (CustomFieldType::Text, CustomFieldType::Boolean) => {
            match source_value.as_str().map(str::trim) {
                Some("true") => Value::Bool(true),
                Some("false") => Value::Bool(false),
                _ => return Err(invalid_value("文本值只能为 true 或 false 才能转换。")),
            }
        }
        (CustomFieldType::Text, CustomFieldType::Date) => normalize_date(&source_value)?,
        (CustomFieldType::Text, CustomFieldType::SingleSelect) => {
            let text = source_value.as_str().ok_or(invalid_value("文本值无效。"))?;
            let option = option_by_label(&target.options, text)
                .ok_or(invalid_value("文本值与目标选项名称不匹配。"))?;
            Value::String(option.id.clone())
        }
        (CustomFieldType::Text, CustomFieldType::MultiSelect) => {
            let parts = source_value
                .as_str()
                .map(split_multi_text)
                .unwrap_or_default();
            if parts.is_empty() {
                return Err(invalid_value("文本值至少需要匹配一个目标选项。"));
            }
            let mut selected = Vec::with_capacity(parts.len());
            for part in parts {
                selected.push(
                    option_by_label(&target.options, part)
                        .ok_or(invalid_value("文本值包含与目标选项不匹配的内容。"))?
                        .id
                        .clone(),
                );
            }
            Value::Array(selected.into_iter().map(Value::String).collect())
        }
        (CustomFieldType::SingleSelect, CustomFieldType::MultiSelect) => {
            Value::Array(vec![source_value])
        }
        (CustomFieldType::MultiSelect, CustomFieldType::SingleSelect) => {
            let values = source_value
                .as_array()
                .ok_or(invalid_value("原多选值无效。"))?;
            if values.len() != 1 {
                return Err(invalid_value("只有仅含一个选项的多选值可以转换为单选。"));
            }
            values[0].clone()
        }
        _ => {
            return Err(invalid_value(
                "该字段类型没有安全的自动转换规则，请先调整或清空原值。",
            ));
        }
    };
    normalize_value(target.value_type, &target.options, converted)
}

fn update_requires_confirmation(old: &CustomFieldDefinition, new: &CustomFieldDefinition) -> bool {
    if old.value_type != new.value_type {
        return true;
    }
    if !old.value_type.is_select() {
        return false;
    }
    let old_ids = old
        .options
        .iter()
        .map(|option| option.id.as_str())
        .collect::<HashSet<_>>();
    let new_ids = new
        .options
        .iter()
        .map(|option| option.id.as_str())
        .collect::<HashSet<_>>();
    old_ids != new_ids
}

fn value_json(value: &Value) -> Result<String> {
    serde_json::to_string(value).map_err(|_| invalid_value("字段值无法序列化。"))
}

fn parse_stored_value(raw: &str) -> Result<Value> {
    serde_json::from_str(raw)
        .map_err(|_| CustomFieldError::Conflict("字段值数据损坏，请先恢复已验证的备份。"))
}

fn custom_field_value_from_row(
    row: &Row<'_>,
) -> rusqlite::Result<(String, String, String, String, String)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

impl Database {
    pub fn list_custom_field_definitions(&self) -> Result<Vec<CustomFieldDefinition>> {
        let mut statement = self.connection.prepare(
            "SELECT id,key,name,value_type,options_json,sort_order,created_at,updated_at
             FROM custom_field_definitions ORDER BY sort_order,id",
        )?;
        let definitions = statement
            .query_map([], definition_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(definitions)
    }

    pub fn custom_fields_for_game(&self, game_id: &str) -> Result<CustomFieldsSnapshot> {
        require_game(&self.connection, game_id)?;
        let definitions = self.list_custom_field_definitions()?;
        let mut statement = self.connection.prepare(
            "SELECT game_id,definition_id,value_json,created_at,updated_at
             FROM game_custom_field_values WHERE game_id=?1
             ORDER BY definition_id",
        )?;
        let rows = statement
            .query_map([game_id], custom_field_value_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let by_id = definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect::<HashMap<_, _>>();
        let values = rows
            .into_iter()
            .map(|(game_id, definition_id, raw, created_at, updated_at)| {
                let definition = by_id
                    .get(definition_id.as_str())
                    .ok_or_else(|| CustomFieldError::Conflict("字段值引用了不存在的字段定义。"))?;
                let stored = parse_stored_value(&raw)?;
                Ok(CustomFieldValueRecord {
                    game_id,
                    definition_id,
                    value: normalize_value(definition.value_type, &definition.options, stored)?,
                    created_at,
                    updated_at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(CustomFieldsSnapshot {
            game_id: game_id.to_owned(),
            definitions,
            values,
        })
    }

    pub fn create_custom_field_definition(
        &mut self,
        input: NewCustomFieldDefinition,
    ) -> Result<CustomFieldDefinition> {
        let name = validate_display_name(&input.name)?;
        let options = normalize_options(input.value_type, &input.options)?;
        let options_json =
            serde_json::to_string(&options).map_err(|_| invalid_value("字段选项无法序列化。"))?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sort_order: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order)+1,0) FROM custom_field_definitions",
            [],
            |row| row.get(0),
        )?;
        let definition = CustomFieldDefinition {
            id: Uuid::new_v4().to_string(),
            key: format!("field_{}", Uuid::new_v4().simple()),
            name,
            value_type: input.value_type,
            options,
            sort_order,
            created_at: crate::backend::now(),
            updated_at: crate::backend::now(),
        };
        tx.execute(
            "INSERT INTO custom_field_definitions(
                id,key,name,value_type,options_json,sort_order,created_at,updated_at
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                definition.id,
                definition.key,
                definition.name,
                definition.value_type.as_str(),
                options_json,
                definition.sort_order,
                definition.created_at,
                definition.updated_at,
            ],
        )?;
        tx.commit()?;
        Ok(definition)
    }

    pub fn update_custom_field_definition(
        &mut self,
        input: UpdateCustomFieldDefinition,
    ) -> Result<UpdateCustomFieldOutcome> {
        let name = validate_display_name(&input.name)?;
        let options = normalize_options(input.value_type, &input.options)?;
        let options_json =
            serde_json::to_string(&options).map_err(|_| invalid_value("字段选项无法序列化。"))?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old = require_definition(&tx, &input.definition_id)?;
        let new = CustomFieldDefinition {
            id: old.id.clone(),
            key: old.key.clone(),
            name,
            value_type: input.value_type,
            options,
            sort_order: old.sort_order,
            created_at: old.created_at.clone(),
            updated_at: crate::backend::now(),
        };
        let values = {
            let mut statement = tx.prepare(
                "SELECT game_id,value_json,created_at FROM game_custom_field_values
                 WHERE definition_id=?1 ORDER BY game_id",
            )?;
            let values = statement
                .query_map([&input.definition_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            values
        };
        let needs_confirmation = !values.is_empty() && update_requires_confirmation(&old, &new);
        if needs_confirmation && !input.convert_existing {
            return Err(CustomFieldError::ConfirmationRequired);
        }

        let mut converted = Vec::with_capacity(values.len());
        let mut failures = Vec::new();
        for (game_id, raw, created_at) in values {
            let stored = match parse_stored_value(&raw) {
                Ok(stored) => stored,
                Err(_) => {
                    failures.push(ValueConversionFailure {
                        game_id,
                        value: Value::String("字段值数据损坏".into()),
                        reason: "原字段值不是有效 JSON。".into(),
                    });
                    continue;
                }
            };
            match convert_value(&old, &new, stored.clone()) {
                Ok(value) => converted.push((game_id, value, created_at)),
                Err(error) => failures.push(ValueConversionFailure {
                    game_id,
                    value: stored,
                    reason: error.user_message().to_owned(),
                }),
            }
        }
        if !failures.is_empty() {
            return Ok(UpdateCustomFieldOutcome {
                applied: false,
                definition: old,
                converted_values: 0,
                unconvertible_values: failures,
            });
        }

        tx.execute(
            "UPDATE custom_field_definitions
             SET name=?1,value_type=?2,options_json=?3,updated_at=?4 WHERE id=?5",
            params![
                new.name,
                new.value_type.as_str(),
                options_json,
                new.updated_at,
                new.id,
            ],
        )?;
        for (game_id, value, created_at) in &converted {
            tx.execute(
                "UPDATE game_custom_field_values
                 SET value_json=?1,created_at=?2,updated_at=?3
                 WHERE game_id=?4 AND definition_id=?5",
                params![
                    value_json(value)?,
                    created_at,
                    new.updated_at,
                    game_id,
                    new.id,
                ],
            )?;
        }
        let converted_values = converted.len();
        tx.commit()?;
        Ok(UpdateCustomFieldOutcome {
            applied: true,
            definition: new,
            converted_values,
            unconvertible_values: Vec::new(),
        })
    }

    pub fn reorder_custom_field_definitions(
        &mut self,
        definition_ids: &[String],
    ) -> Result<Vec<CustomFieldDefinition>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = {
            let mut statement =
                tx.prepare("SELECT id FROM custom_field_definitions ORDER BY sort_order,id")?;
            let definition_ids = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            definition_ids
        };
        let requested = definition_ids.iter().cloned().collect::<HashSet<_>>();
        if requested.len() != definition_ids.len()
            || requested.len() != existing.len()
            || existing.iter().any(|id| !requested.contains(id))
        {
            return Err(CustomFieldError::Invalid(
                "排序必须完整包含所有自定义字段且不能重复。",
            ));
        }
        let now = crate::backend::now();
        for (sort_order, id) in definition_ids.iter().enumerate() {
            tx.execute(
                "UPDATE custom_field_definitions SET sort_order=?1,updated_at=?2 WHERE id=?3",
                params![sort_order as i64, now, id],
            )?;
        }
        tx.commit()?;
        self.list_custom_field_definitions()
    }

    pub fn custom_field_delete_impact(
        &self,
        definition_id: &str,
    ) -> Result<CustomFieldDeleteImpact> {
        let definition = require_definition(&self.connection, definition_id)?;
        let (value_count, game_count) = self.connection.query_row(
            "SELECT COUNT(*),COUNT(DISTINCT game_id)
             FROM game_custom_field_values WHERE definition_id=?1",
            [definition_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(CustomFieldDeleteImpact {
            definition,
            value_count,
            game_count,
        })
    }

    pub fn delete_custom_field_definition(
        &mut self,
        definition_id: &str,
        expected_value_count: i64,
        confirmed: bool,
    ) -> Result<CustomFieldDeleteOutcome> {
        if !confirmed {
            return Err(CustomFieldError::ConfirmationRequired);
        }
        if expected_value_count < 0 {
            return Err(invalid_value("删除影响计数无效。"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_definition(&tx, definition_id)?;
        let actual: i64 = tx.query_row(
            "SELECT COUNT(*) FROM game_custom_field_values WHERE definition_id=?1",
            [definition_id],
            |row| row.get(0),
        )?;
        if actual != expected_value_count {
            return Err(CustomFieldError::DeletePreviewStale);
        }
        tx.execute(
            "DELETE FROM custom_field_definitions WHERE id=?1",
            [definition_id],
        )?;
        tx.commit()?;
        Ok(CustomFieldDeleteOutcome {
            definition_id: definition_id.to_owned(),
            deleted: true,
            deleted_values: actual,
        })
    }

    pub fn set_custom_field_value(
        &mut self,
        game_id: &str,
        definition_id: &str,
        value: Value,
    ) -> Result<CustomFieldValueRecord> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_game(&tx, game_id)?;
        let definition = require_definition(&tx, definition_id)?;
        let value = normalize_value(definition.value_type, &definition.options, value)?;
        let raw = value_json(&value)?;
        let now = crate::backend::now();
        tx.execute(
            "INSERT INTO game_custom_field_values(
                game_id,definition_id,value_json,created_at,updated_at
             ) VALUES(?1,?2,?3,?4,?4)
             ON CONFLICT(game_id,definition_id) DO UPDATE SET
                value_json=excluded.value_json,
                updated_at=excluded.updated_at",
            params![game_id, definition_id, raw, now],
        )?;
        let record = tx.query_row(
            "SELECT game_id,definition_id,value_json,created_at,updated_at
             FROM game_custom_field_values
             WHERE game_id=?1 AND definition_id=?2",
            params![game_id, definition_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )?;
        tx.commit()?;
        Ok(CustomFieldValueRecord {
            game_id: record.0,
            definition_id: record.1,
            value: parse_stored_value(&record.2)?,
            created_at: record.3,
            updated_at: record.4,
        })
    }

    pub fn clear_custom_field_value(&mut self, game_id: &str, definition_id: &str) -> Result<bool> {
        require_game(&self.connection, game_id)?;
        require_definition(&self.connection, definition_id)?;
        Ok(self.connection.execute(
            "DELETE FROM game_custom_field_values WHERE game_id=?1 AND definition_id=?2",
            params![game_id, definition_id],
        )? != 0)
    }

    pub fn custom_fields_canonical(&self) -> Result<CustomFieldsCanonical> {
        let definitions = self.list_custom_field_definitions()?;
        let by_id = definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect::<HashMap<_, _>>();
        let mut statement = self.connection.prepare(
            "SELECT game_id,definition_id,value_json,created_at,updated_at
             FROM game_custom_field_values ORDER BY game_id,definition_id",
        )?;
        let rows = statement
            .query_map([], custom_field_value_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let values = rows
            .into_iter()
            .map(|(game_id, definition_id, raw, created_at, updated_at)| {
                let definition = by_id
                    .get(definition_id.as_str())
                    .ok_or_else(|| CustomFieldError::Conflict("字段值引用了不存在的字段定义。"))?;
                let stored = parse_stored_value(&raw)?;
                Ok(CustomFieldValueRecord {
                    game_id,
                    definition_id,
                    value: normalize_value(definition.value_type, &definition.options, stored)?,
                    created_at,
                    updated_at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(CustomFieldsCanonical {
            schema: CANONICAL_SCHEMA.into(),
            version: CANONICAL_VERSION,
            definitions,
            values,
        })
    }
}

#[cfg(test)]
mod tests;
