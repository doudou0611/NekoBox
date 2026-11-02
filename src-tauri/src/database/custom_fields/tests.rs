use super::*;
use serde_json::json;

fn fixture() -> Database {
    let db = Database::in_memory().unwrap();
    for game_id in ["game-1", "game-2"] {
        db.connection
            .execute("INSERT INTO games(id,title) VALUES(?1,?1)", [game_id])
            .unwrap();
    }
    db
}

fn definition(
    name: &str,
    value_type: CustomFieldType,
    options: Vec<CustomFieldOptionInput>,
) -> NewCustomFieldDefinition {
    NewCustomFieldDefinition {
        name: name.into(),
        value_type,
        options,
    }
}

fn option(id: &str, label: &str) -> CustomFieldOptionInput {
    CustomFieldOptionInput {
        id: Some(id.into()),
        label: label.into(),
    }
}

fn fixed_id(byte: u8) -> String {
    format!(
        "00000000-0000-4000-8000-{:012}",
        format!("{byte:02x}").repeat(6)
    )
}

#[test]
fn all_value_types_accept_canonical_values_and_reject_wrong_shapes() {
    let mut db = fixture();
    let text = db
        .create_custom_field_definition(definition("文本", CustomFieldType::Text, vec![]))
        .unwrap();
    assert_eq!(
        db.set_custom_field_value("game-1", &text.id, json!("  hello  "))
            .unwrap()
            .value,
        json!("hello")
    );
    assert!(db
        .set_custom_field_value("game-1", &text.id, json!(12))
        .is_err());

    let number = db
        .create_custom_field_definition(definition("数值", CustomFieldType::Number, vec![]))
        .unwrap();
    assert_eq!(
        db.set_custom_field_value("game-1", &number.id, json!(12.5))
            .unwrap()
            .value,
        json!(12.5)
    );
    assert!(db
        .set_custom_field_value("game-1", &number.id, json!("12.5"))
        .is_err());

    let boolean = db
        .create_custom_field_definition(definition("布尔", CustomFieldType::Boolean, vec![]))
        .unwrap();
    assert_eq!(
        db.set_custom_field_value("game-1", &boolean.id, json!(true))
            .unwrap()
            .value,
        json!(true)
    );
    assert!(db
        .set_custom_field_value("game-1", &boolean.id, json!("true"))
        .is_err());

    let date = db
        .create_custom_field_definition(definition("日期", CustomFieldType::Date, vec![]))
        .unwrap();
    assert_eq!(
        db.set_custom_field_value("game-1", &date.id, json!("2024-02-29"))
            .unwrap()
            .value,
        json!("2024-02-29")
    );
    assert!(db
        .set_custom_field_value("game-1", &date.id, json!("2025-02-29"))
        .is_err());

    let first = fixed_id(1);
    let second = fixed_id(2);
    let single = db
        .create_custom_field_definition(definition(
            "单选",
            CustomFieldType::SingleSelect,
            vec![option(&first, "日常"), option(&second, "剧情")],
        ))
        .unwrap();
    assert_eq!(
        db.set_custom_field_value("game-1", &single.id, json!(second))
            .unwrap()
            .value,
        json!(second)
    );
    assert!(db
        .set_custom_field_value("game-1", &single.id, json!("不存在"))
        .is_err());
}

#[test]
fn multi_select_deduplicates_and_uses_definition_option_order() {
    let mut db = fixture();
    let first = fixed_id(3);
    let second = fixed_id(4);
    let multi = db
        .create_custom_field_definition(definition(
            "多选",
            CustomFieldType::MultiSelect,
            vec![option(&first, "治愈"), option(&second, "音乐")],
        ))
        .unwrap();
    let stored = db
        .set_custom_field_value(
            "game-1",
            &multi.id,
            json!([second.clone(), second.clone(), first.clone()]),
        )
        .unwrap();
    assert_eq!(stored.value, json!([first, second]));
    assert!(db
        .set_custom_field_value("game-1", &multi.id, json!(["missing"]))
        .is_err());
}

#[test]
fn rename_and_option_relabel_preserve_definition_key_values_and_option_ids() {
    let mut db = fixture();
    let first = fixed_id(5);
    let second = fixed_id(6);
    let original = db
        .create_custom_field_definition(definition(
            "旧名称",
            CustomFieldType::MultiSelect,
            vec![option(&first, "旧选项一"), option(&second, "旧选项二")],
        ))
        .unwrap();
    db.set_custom_field_value(
        "game-1",
        &original.id,
        json!([second.clone(), first.clone()]),
    )
    .unwrap();

    let updated = db
        .update_custom_field_definition(UpdateCustomFieldDefinition {
            definition_id: original.id.clone(),
            name: "新名称".into(),
            value_type: CustomFieldType::MultiSelect,
            options: vec![option(&first, "新选项一"), option(&second, "新选项二")],
            convert_existing: false,
        })
        .unwrap();
    assert!(updated.applied);
    assert_eq!(updated.definition.id, original.id);
    assert_eq!(updated.definition.key, original.key);
    assert_eq!(updated.definition.name, "新名称");
    assert_eq!(updated.definition.options[0].id, first);
    assert_eq!(updated.definition.options[1].id, second);
    let snapshot = db.custom_fields_for_game("game-1").unwrap();
    assert_eq!(snapshot.values[0].value, json!([fixed_id(5), fixed_id(6)]));
}

#[test]
fn conversion_is_explicit_aborts_on_failures_and_reports_each_value() {
    let mut db = fixture();
    let text = db
        .create_custom_field_definition(definition("评分", CustomFieldType::Text, vec![]))
        .unwrap();
    db.set_custom_field_value("game-1", &text.id, json!("8.5"))
        .unwrap();
    db.set_custom_field_value("game-2", &text.id, json!("not-a-number"))
        .unwrap();

    assert!(matches!(
        db.update_custom_field_definition(UpdateCustomFieldDefinition {
            definition_id: text.id.clone(),
            name: "评分".into(),
            value_type: CustomFieldType::Number,
            options: vec![],
            convert_existing: false,
        }),
        Err(CustomFieldError::ConfirmationRequired)
    ));

    let failed = db
        .update_custom_field_definition(UpdateCustomFieldDefinition {
            definition_id: text.id.clone(),
            name: "评分".into(),
            value_type: CustomFieldType::Number,
            options: vec![],
            convert_existing: true,
        })
        .unwrap();
    assert!(!failed.applied);
    assert_eq!(failed.converted_values, 0);
    assert_eq!(failed.unconvertible_values.len(), 1);
    assert_eq!(failed.unconvertible_values[0].game_id, "game-2");
    assert_eq!(failed.unconvertible_values[0].value, json!("not-a-number"));
    let unchanged = db.custom_fields_for_game("game-1").unwrap();
    assert_eq!(unchanged.definitions[0].value_type, CustomFieldType::Text);
    assert_eq!(unchanged.values[0].value, json!("8.5"));

    db.set_custom_field_value("game-2", &text.id, json!("3"))
        .unwrap();
    let converted = db
        .update_custom_field_definition(UpdateCustomFieldDefinition {
            definition_id: text.id.clone(),
            name: "评分".into(),
            value_type: CustomFieldType::Number,
            options: vec![],
            convert_existing: true,
        })
        .unwrap();
    assert!(converted.applied);
    assert_eq!(converted.converted_values, 2);
    let snapshot = db.custom_fields_for_game("game-2").unwrap();
    assert_eq!(snapshot.values[0].value, json!(3.0));
}

#[test]
fn delete_requires_confirmation_and_matching_impact_count() {
    let mut db = fixture();
    let field = db
        .create_custom_field_definition(definition("状态", CustomFieldType::Text, vec![]))
        .unwrap();
    db.set_custom_field_value("game-1", &field.id, json!("A"))
        .unwrap();
    db.set_custom_field_value("game-2", &field.id, json!("B"))
        .unwrap();
    let impact = db.custom_field_delete_impact(&field.id).unwrap();
    assert_eq!(impact.value_count, 2);
    assert_eq!(impact.game_count, 2);
    assert!(matches!(
        db.delete_custom_field_definition(&field.id, 2, false),
        Err(CustomFieldError::ConfirmationRequired)
    ));
    assert!(matches!(
        db.delete_custom_field_definition(&field.id, 1, true),
        Err(CustomFieldError::DeletePreviewStale)
    ));
    let deleted = db
        .delete_custom_field_definition(&field.id, 2, true)
        .unwrap();
    assert!(deleted.deleted);
    assert_eq!(deleted.deleted_values, 2);
    assert!(db.list_custom_field_definitions().unwrap().is_empty());
}

#[test]
fn canonical_json_is_deterministic_and_round_trips_stable_identities() {
    let mut db = fixture();
    let field = db
        .create_custom_field_definition(definition("收藏原因", CustomFieldType::Text, vec![]))
        .unwrap();
    db.set_custom_field_value("game-1", &field.id, json!("音乐"))
        .unwrap();
    let canonical = db.custom_fields_canonical().unwrap();
    let encoded = serde_json::to_string(&canonical).unwrap();
    let decoded: CustomFieldsCanonical = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.schema, CANONICAL_SCHEMA);
    assert_eq!(decoded.version, CANONICAL_VERSION);
    assert_eq!(decoded.definitions[0].id, field.id);
    assert_eq!(decoded.definitions[0].key, field.key);
    assert_eq!(decoded.values[0].game_id, "game-1");
    assert_eq!(decoded.values[0].definition_id, field.id);
    assert_eq!(decoded.values[0].value, json!("音乐"));
}
