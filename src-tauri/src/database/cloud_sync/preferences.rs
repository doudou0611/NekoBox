//! Portable preferences, versioned individually; machine settings never enter a snapshot.
use super::{model::*, project::*};
use crate::{
    backend::{self, app_settings::Settings, fonts::FontEntry, Result},
    database::Database,
};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const PREFIX: &str = "app.preferences.";
const STAMPS: &str = "app.preferences.sync_stamps";
const FONT_REFERENCES: &str = "app.preferences.font_references";
const FIELDS: &[&str] = &[
    "theme",
    "palette",
    "primary_title_language",
    "secondary_title_language",
    "glass_enabled",
    "startup_page",
    "detail_layout",
    "artwork_compositions",
    "typography",
    "gallery_columns",
    "bangumi_cover_source",
    "vndb_cover_source",
    "tag_limit",
    "ui_refresh_seconds",
    "gallery_sort",
    "sidebar_game_order",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontReference {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    schema_version: u32,
    modified_at: String,
    value: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fonts: Vec<FontReference>,
}

pub(super) fn is_key(key: &str) -> bool {
    key.strip_prefix(PREFIX)
        .is_some_and(|field| FIELDS.contains(&field))
}

pub(crate) fn record_changes(db: &mut Database, old: &Settings, new: &Settings) -> Result<()> {
    let old = serde_json::to_value(old).map_err(|_| backend::invalid("设置无法编码。"))?;
    let new = serde_json::to_value(new).map_err(|_| backend::invalid("设置无法编码。"))?;
    let mut stamps: BTreeMap<String, String> = db.setting(STAMPS)?.unwrap_or_default();
    let defaults = serde_json::to_value(Settings::default()).unwrap();
    let legacy_time: Option<String> = db
        .connection
        .query_row(
            "SELECT updated_at FROM settings WHERE key=?",
            [crate::backend::app_settings::KEY],
            |row| row.get(0),
        )
        .optional()?;
    for field in FIELDS {
        if old[field] != new[field] {
            stamps.insert((*field).into(), backend::now());
        } else if old[field] != defaults[field] {
            if let Some(time) = &legacy_time {
                stamps
                    .entry((*field).into())
                    .or_insert_with(|| time.clone());
            }
        }
    }
    db.put_settings_atomic(&[
        (STAMPS, serde_json::to_value(stamps).unwrap()),
        (crate::backend::app_settings::KEY, new),
    ])
}

pub(super) fn validate(key: &str, value: &Value) -> Result<()> {
    let field = key
        .strip_prefix(PREFIX)
        .filter(|field| FIELDS.contains(field))
        .ok_or_else(|| backend::invalid("同步设置不在白名单中。"))?;
    let preference: Preference = serde_json::from_value(value.clone())
        .map_err(|_| backend::invalid("同步设置格式无效。"))?;
    if preference.schema_version != 1 {
        return Err(backend::invalid(
            "同步设置版本不兼容，请更新 NekoBox 后重试。",
        ));
    }
    if chrono::DateTime::parse_from_rfc3339(&preference.modified_at).is_err()
        || preference.fonts.len() > 2
        || preference.fonts.iter().any(|font| {
            !crate::backend::fonts::valid_id(&font.id)
                || font.name.is_empty()
                || font.name.chars().count() > 120
                || font.name.chars().any(char::is_control)
        })
        || field != "typography" && !preference.fonts.is_empty()
    {
        return Err(backend::invalid("同步设置的修改时间或字体引用无效。"));
    }
    let mut settings = serde_json::to_value(Settings::default()).unwrap();
    settings[field] = preference.value;
    let settings: Settings =
        serde_json::from_value(settings).map_err(|_| backend::invalid("同步设置值无效。"))?;
    settings.validate()
}

pub(super) fn modified_at(record: &SyncRecord) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    if !record
        .value("key")
        .and_then(Value::as_str)
        .is_some_and(is_key)
    {
        return None;
    }
    record
        .value("value_json")?
        .get("modified_at")?
        .as_str()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
}

fn read<T: serde::de::DeserializeOwned>(tx: &Transaction<'_>, key: &str) -> Result<Option<T>> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [key],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|raw| serde_json::from_str(&raw).map_err(|_| backend::invalid("本机设置格式无效。")))
        .transpose()
}

fn write(tx: &Transaction<'_>, key: &str, value: &impl Serialize) -> Result<()> {
    let raw = serde_json::to_string(value).map_err(|_| backend::invalid("同步设置无法编码。"))?;
    tx.execute(
        "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3)
        ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json,
        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        params![backend::id(), key, raw],
    )?;
    Ok(())
}

pub(super) fn capture(tx: &Transaction<'_>, projection: &mut Projection) -> Result<()> {
    let Some(settings) = read::<Settings>(tx, crate::backend::app_settings::KEY)? else {
        return Ok(());
    };
    let settings = serde_json::to_value(settings).unwrap();
    let defaults = serde_json::to_value(Settings::default()).unwrap();
    let stamps: BTreeMap<String, String> = read(tx, STAMPS)?.unwrap_or_default();
    let library: Vec<FontEntry> = read(tx, crate::backend::fonts::KEY)?.unwrap_or_default();
    let references: Vec<FontReference> = read(tx, FONT_REFERENCES)?.unwrap_or_default();
    let legacy_time: String = tx.query_row(
        "SELECT updated_at FROM settings WHERE key=?",
        [crate::backend::app_settings::KEY],
        |row| row.get(0),
    )?;
    for field in FIELDS {
        // A fresh device's untouched defaults must not win over existing cloud preferences.
        if !stamps.contains_key(*field) && settings[field] == defaults[field] {
            continue;
        }
        let mut fonts = Vec::new();
        if *field == "typography" {
            for role in ["body_font_id", "title_font_id"] {
                if let Some(id) = settings[field][role].as_str() {
                    if fonts.iter().any(|font: &FontReference| font.id == id) {
                        continue;
                    }
                    let name = library
                        .iter()
                        .find(|font| font.id == id)
                        .map(|font| font.name.clone())
                        .or_else(|| {
                            references
                                .iter()
                                .find(|font| font.id == id)
                                .map(|font| font.name.clone())
                        })
                        .unwrap_or_else(|| "自定义字体".into());
                    fonts.push(FontReference {
                        id: id.into(),
                        name,
                    });
                }
            }
        }
        let preference = Preference {
            schema_version: 1,
            modified_at: stamps.get(*field).unwrap_or(&legacy_time).clone(),
            value: settings[field].clone(),
            fonts,
        };
        let key = format!("{PREFIX}{field}");
        let id = stable_record_id(&["setting", &key]);
        projection.records.insert(
            record_key(RecordKind::Setting, &id),
            PlainRecord {
                kind: RecordKind::Setting,
                id,
                fields: BTreeMap::from([
                    ("key".into(), Value::String(key)),
                    (
                        "value_json".into(),
                        serde_json::to_value(preference).unwrap(),
                    ),
                ]),
            },
        );
    }
    Ok(())
}

pub(super) fn apply(tx: &Transaction<'_>, key: &str, value: &Value) -> Result<()> {
    validate(key, value)?;
    let field = key.strip_prefix(PREFIX).unwrap();
    let preference: Preference = serde_json::from_value(value.clone()).unwrap();
    let mut settings = serde_json::to_value(
        read::<Settings>(tx, crate::backend::app_settings::KEY)?.unwrap_or_default(),
    )
    .unwrap();
    settings[field] = preference.value;
    let settings: Settings =
        serde_json::from_value(settings).map_err(|_| backend::invalid("同步设置值无效。"))?;
    settings.validate()?;
    write(tx, crate::backend::app_settings::KEY, &settings)?;
    let mut stamps: BTreeMap<String, String> = read(tx, STAMPS)?.unwrap_or_default();
    stamps.insert(field.into(), preference.modified_at);
    write(tx, STAMPS, &stamps)?;
    if field == "typography" {
        write(tx, FONT_REFERENCES, &preference.fonts)?;
    }
    Ok(())
}

pub(crate) fn missing_fonts(db: &Database) -> Result<Vec<FontReference>> {
    let settings: Settings = db
        .setting(crate::backend::app_settings::KEY)?
        .unwrap_or_default();
    let library: Vec<FontEntry> = db.setting(crate::backend::fonts::KEY)?.unwrap_or_default();
    let references: Vec<FontReference> = db.setting(FONT_REFERENCES)?.unwrap_or_default();
    let ids = [
        settings.typography.body_font_id,
        settings.typography.title_font_id,
    ];
    Ok(references
        .into_iter()
        .filter(|font| {
            ids.iter().flatten().any(|id| id == &font.id)
                && !library.iter().any(|local| local.id == font.id)
        })
        .collect())
}
