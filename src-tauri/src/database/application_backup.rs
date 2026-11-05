//! Selective exports contain JSON rows, never executable SQL or recovery journals.
use super::Database;
use crate::backend::{self, Result};
use rusqlite::{
    params_from_iter,
    types::{Value as SqlValue, ValueRef},
    Connection, OptionalExtension,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Row = BTreeMap<String, Value>;
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Data {
    pub tables: BTreeMap<String, Vec<Row>>,
    #[serde(default)]
    pub collection_covers: BTreeMap<String, Option<String>>,
}
pub const CATEGORIES: [&str; 16] = [
    "metadata",
    "covers",
    "playtime",
    "groups",
    "personal",
    "settings",
    "save_archives",
    "current_saves",
    "screenshots",
    "device_config",
    "fonts",
    "identity",
    "domain_state",
    "custom_fields",
    "assets",
    "supplemental_data",
];
pub fn selected(categories: &[String], category: &str) -> bool {
    categories.iter().any(|c| c == category)
}
fn table_categories(table: &str) -> &[&str] {
    match table {
        "games" => &[],
        "game_installations" => &[
            "device_config",
            "playtime",
            "domain_state",
            "save_archives",
            "current_saves",
        ],
        "metadata_records" | "aliases" => &["metadata", "covers"],
        "play_sessions" | "play_session_corrections" => &["playtime", "domain_state"],
        "smart_filters" | "collections" | "collection_members" => &["groups"],
        "tags" | "game_tags" | "recommendation_preferences" => &["personal"],
        "save_profiles" => &["save_archives", "current_saves", "device_config"],
        "save_snapshots" => &["save_archives"],
        "screenshots" => &["screenshots"],
        "settings" => &["metadata", "covers", "playtime", "settings"],
        "game_external_ids" => &["identity", "supplemental_data"],
        "game_store_ownerships" => &["identity"],
        "game_player_state" | "metadata_overrides" | "game_metadata_policies" => &["domain_state"],
        "game_default_installations" => &["device_config"],
        "custom_field_definitions" | "game_custom_field_values" => &["custom_fields"],
        "assets" => &[
            "assets",
            "covers",
            "screenshots",
            "save_archives",
            "supplemental_data",
        ],
        "supplemental_snapshots" | "game_supplemental_links" | "supplemental_media_refs" => {
            &["supplemental_data"]
        }
        _ => &["invalid"],
    }
}
const TABLES: [&str; 28] = [
    "assets",
    "custom_field_definitions",
    "games",
    "game_installations",
    "game_external_ids",
    "game_store_ownerships",
    "game_player_state",
    "metadata_overrides",
    "game_metadata_policies",
    "game_default_installations",
    "metadata_records",
    "aliases",
    "play_sessions",
    "play_session_corrections",
    "smart_filters",
    "collections",
    "collection_members",
    "tags",
    "game_tags",
    "recommendation_preferences",
    "game_custom_field_values",
    "save_profiles",
    "save_snapshots",
    "screenshots",
    "settings",
    "supplemental_snapshots",
    "supplemental_media_refs",
    "game_supplemental_links",
];
fn allowed(table: &str, categories: &[String]) -> bool {
    table_categories(table).is_empty()
        || table_categories(table)
            .iter()
            .any(|c| selected(categories, c))
}
fn setting_category(key: &str) -> Option<&'static str> {
    if key.starts_with("metadata.override_groups.")
        || key.starts_with("metadata.field_orders.")
        || key.starts_with("metadata.priority.")
        || key.starts_with("metadata.generated_title.")
        || key.starts_with("metadata.locked.")
    {
        return Some("metadata");
    }
    if key.starts_with("hikarifield.game.") {
        // Accepted only while importing old packages. Identity tables are the
        // sole authority in exports from the current schema.
        return None;
    }
    if key.starts_with("playtime.") {
        return Some("playtime");
    }
    if key.starts_with("bangumi.cover.") {
        return Some("covers");
    }
    if [
        "app.preferences",
        "fonts.library",
        "metadata.sources",
        "metadata.translation",
        "metadata.hikarinagi",
        "vndb.settings",
    ]
    .contains(&key)
    {
        return Some("settings");
    }
    if key == "backup.config" || key.starts_with("launch.") {
        return Some("device_config");
    }
    None
}

fn is_domain_compat_setting(key: &str) -> bool {
    [
        "metadata.locked.",
        "metadata.priority.",
        "metadata.field_orders.",
        "metadata.override_groups.",
        "metadata.generated_title.",
        "launch.preferred.",
        "launch.origin.",
        "launch.idle.",
        "launch.tools.",
        "playtime.corrections.",
        "playtime.checkpoint.",
    ]
    .iter()
    .any(|prefix| key.strip_prefix(prefix).is_some_and(|id| !id.is_empty()))
}

fn legacy_hf_setting(row: &Row) -> bool {
    row.get("key")
        .and_then(Value::as_str)
        .is_some_and(|key| key.starts_with("hikarifield.game."))
}

fn primary_keys(table: &str) -> &'static [&'static str] {
    match table {
        "assets" => &["sha256"],
        "game_player_state" => &["game_id"],
        "metadata_overrides" => &["game_id", "field_name"],
        "game_metadata_policies" => &["game_id"],
        "game_default_installations" => &["game_id", "device_id"],
        "game_custom_field_values" => &["game_id", "definition_id"],
        "game_supplemental_links" => &["id"],
        "supplemental_media_refs" => &["snapshot_id", "content_revision", "slot_key"],
        "supplemental_snapshots" => &["id"],
        "settings" => &["key"],
        _ => &["id"],
    }
}

fn valid_primary_key(table: &str, row: &Row) -> bool {
    primary_keys(table).iter().all(|key| {
        row.get(*key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty() && !value.contains('\0'))
    }) && (table != "assets"
        || row
            .get("managed_relative_path")
            .and_then(Value::as_str)
            .is_some_and(super::assets::valid_relative_path))
}
fn keep_row(table: &str, row: &mut Row, categories: &[String]) -> bool {
    if table == "games" {
        row.retain(|k, _| {
            ["id", "title", "created_at", "updated_at"].contains(&k.as_str())
                || selected(categories, "metadata")
                    && [
                        "title_zh",
                        "title_ja",
                        "title_en",
                        "description",
                        "developer",
                        "release_date",
                    ]
                    .contains(&k.as_str())
                || selected(categories, "personal")
                    && ["status", "is_favorite", "is_hidden", "user_rating"].contains(&k.as_str())
                || selected(categories, "covers")
                    && ["cover_path", "cover_asset_sha256"].contains(&k.as_str())
        });
    }
    if table == "game_installations" && !selected(categories, "device_config") {
        let installation = row
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        // Session and save-history rows keep their installation relationship
        // across machines, while executable paths, launch options, environment
        // variables and runtime state remain device-private.
        row.insert(
            "absolute_path".into(),
            Value::String(format!("portable/{installation}")),
        );
        if row.contains_key("normalized_path") {
            row.insert(
                "normalized_path".into(),
                Value::String(format!("portable/{installation}")),
            );
            row.insert("device_id".into(), Value::String("portable-export".into()));
            row.insert("availability".into(), Value::String("unverified".into()));
            row.insert("removed_at".into(), Value::Null);
            row.insert("import_origin".into(), Value::String("imported".into()));
            row.insert("idle_timeout_minutes".into(), Value::Null);
            row.insert("use_locale_emulator".into(), Value::Null);
            row.insert("use_magpie".into(), Value::Null);
        }
        for key in [
            "executable_path",
            "working_directory",
            "main_process_name",
            "scanned_at",
        ] {
            if row.contains_key(key) {
                row.insert(key.into(), Value::Null);
            }
        }
        if row.contains_key("launch_arguments_json") {
            row.insert("launch_arguments_json".into(), Value::String("[]".into()));
        }
        if row.contains_key("environment_json") {
            row.insert("environment_json".into(), Value::String("{}".into()));
        }
        if row.contains_key("run_as_admin") {
            row.insert("run_as_admin".into(), Value::from(0));
        }
        if row.contains_key("track_after_launcher_exit") {
            row.insert("track_after_launcher_exit".into(), Value::from(1));
        }
        if row.contains_key("scan_status") {
            row.insert("scan_status".into(), Value::String("pending".into()));
        }
    }
    if table == "save_profiles" && !selected(categories, "device_config") {
        let profile = row
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        row.insert(
            "source_path".into(),
            Value::String(format!("portable-save/{profile}")),
        );
        row.insert(
            "target_path".into(),
            Value::String(format!("save-backups/{profile}")),
        );
    }
    if table == "metadata_records" {
        let cover = row.get("field_name").and_then(Value::as_str) == Some("cover_path");
        return if cover {
            selected(categories, "covers")
        } else {
            selected(categories, "metadata")
        };
    }
    if table == "aliases" {
        return selected(categories, "metadata");
    }
    if table == "settings" {
        let key = row
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if key.starts_with("hikarifield.game.") {
            return selected(categories, "identity");
        }
        if key == crate::backend::fonts::KEY && !selected(categories, "fonts") {
            return false;
        }
        if key == crate::backend::app_settings::KEY && !selected(categories, "fonts") {
            if let Some(mut settings) =
                row.get("value_json")
                    .and_then(Value::as_str)
                    .and_then(|raw| {
                        serde_json::from_str::<crate::backend::app_settings::Settings>(raw).ok()
                    })
            {
                settings.typography.body_font_id = None;
                settings.typography.title_font_id = None;
                if let Ok(encoded) = serde_json::to_string(&settings) {
                    row.insert("value_json".into(), Value::String(encoded));
                }
            }
        }
        return setting_category(&key).is_some_and(|c| selected(categories, c));
    }
    if table == "collections" && !selected(categories, "covers") {
        row.remove("cover_path");
        row.remove("cover_asset_sha256");
    }
    if table == "screenshots" && !selected(categories, "screenshots") {
        return false;
    }
    if table == "save_snapshots" && !selected(categories, "save_archives") {
        return false;
    }
    true
}

fn supplemental_selective(categories: &[String]) -> bool {
    selected(categories, "supplemental_data")
        && categories
            .iter()
            .all(|category| category == "supplemental_data")
}

fn project_supplemental_closure(data: &mut Data, categories: &[String]) {
    if !supplemental_selective(categories) {
        return;
    }
    let game_ids = data
        .tables
        .get("game_supplemental_links")
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("game_id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if let Some(games) = data.tables.get_mut("games") {
        games.retain(|row| {
            row.get("id")
                .and_then(Value::as_str)
                .is_some_and(|game_id| game_ids.contains(game_id))
        });
    }
    if let Some(identities) = data.tables.get_mut("game_external_ids") {
        identities.retain(|row| {
            row.get("binding_status").and_then(Value::as_str) == Some("confirmed")
                && row
                    .get("game_id")
                    .and_then(Value::as_str)
                    .is_some_and(|game_id| game_ids.contains(game_id))
        });
    }
}

#[derive(Default)]
struct PreservedSupplemental {
    assets: Vec<Row>,
    snapshots: Vec<Row>,
    media: Vec<Row>,
    links: Vec<Row>,
}

fn snapshot_supplemental(connection: &Connection) -> Result<PreservedSupplemental> {
    let media = rows(connection, "supplemental_media_refs")?;
    let hashes = media
        .iter()
        .filter_map(|row| row.get("asset_sha256").and_then(Value::as_str))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let assets = rows(connection, "assets")?
        .into_iter()
        .filter(|row| {
            row.get("sha256")
                .and_then(Value::as_str)
                .is_some_and(|sha256| hashes.contains(sha256))
        })
        .collect();
    Ok(PreservedSupplemental {
        assets,
        snapshots: rows(connection, "supplemental_snapshots")?,
        media,
        links: rows(connection, "game_supplemental_links")?,
    })
}

fn insert_row_if_present(connection: &Connection, table: &str, row: &Row) -> Result<()> {
    if row.is_empty() {
        return Ok(());
    }
    let keys = row.keys().cloned().collect::<Vec<_>>();
    let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
    let placeholders = vec!["?"; keys.len()].join(",");
    connection.execute(
        &format!(
            "INSERT OR IGNORE INTO {table}({}) VALUES({placeholders})",
            keys.join(",")
        ),
        params_from_iter(values.iter()),
    )?;
    Ok(())
}

fn restore_preserved_supplemental(
    connection: &Connection,
    preserved: &PreservedSupplemental,
) -> Result<()> {
    for row in &preserved.assets {
        insert_row_if_present(connection, "assets", row)?;
    }
    for row in &preserved.snapshots {
        insert_row_if_present(connection, "supplemental_snapshots", row)?;
    }
    for row in &preserved.media {
        let mut row = row.clone();
        if let Some(sha256) = row.get("asset_sha256").and_then(Value::as_str) {
            let exists = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM assets WHERE sha256=?1)",
                [sha256],
                |row| row.get::<_, bool>(0),
            )?;
            if !exists {
                row.insert("asset_sha256".into(), Value::Null);
            }
        }
        if row.is_empty() {
            continue;
        }
        let keys = row.keys().cloned().collect::<Vec<_>>();
        let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
        let assignments = keys
            .iter()
            .filter(|key| !["snapshot_id", "content_revision", "slot_key"].contains(&key.as_str()))
            .map(|key| format!("{key}=excluded.{key}"))
            .collect::<Vec<_>>()
            .join(",");
        connection.execute(
            &format!(
                "INSERT INTO supplemental_media_refs({}) VALUES({})
                 ON CONFLICT(snapshot_id,content_revision,slot_key) DO UPDATE SET {assignments}",
                keys.join(","),
                vec!["?"; keys.len()].join(",")
            ),
            params_from_iter(values.iter()),
        )?;
    }
    for row in &preserved.links {
        let exists = row
            .get("game_id")
            .and_then(Value::as_str)
            .map(|game_id| {
                connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM games WHERE id=?1)",
                    [game_id],
                    |row| row.get::<_, bool>(0),
                )
            })
            .transpose()?
            .unwrap_or(false);
        if exists {
            insert_row_if_present(connection, "game_supplemental_links", row)?;
        }
    }
    Ok(())
}

fn retain_referenced_assets(data: &mut Data, categories: &[String]) -> Result<()> {
    if !data.tables.contains_key("assets") {
        return Ok(());
    }
    let mut hashes = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for records in data.tables.values() {
        for row in records {
            for (key, value) in row {
                if key == "asset_sha256" || key.ends_with("_asset_sha256") {
                    if let Some(hash) = value.as_str() {
                        hashes.insert(hash.to_owned());
                    }
                }
            }
        }
    }
    if selected(categories, "covers") {
        for table in ["games", "collections"] {
            for row in data.tables.get(table).into_iter().flatten() {
                if let Some(path) = row.get("cover_path").and_then(Value::as_str) {
                    paths.insert(path.to_owned());
                }
            }
        }
        for row in data.tables.get("metadata_records").into_iter().flatten() {
            if row.get("field_name").and_then(Value::as_str) != Some("cover_path") {
                continue;
            }
            if let Some(path) = row
                .get("value_json")
                .and_then(Value::as_str)
                .and_then(|raw| serde_json::from_str::<String>(raw).ok())
            {
                paths.insert(path);
            }
        }
        paths.extend(data.collection_covers.values().flatten().cloned());
        for row in data.tables.get("settings").into_iter().flatten() {
            if row.get("key").and_then(Value::as_str) != Some(crate::backend::app_settings::KEY) {
                continue;
            }
            let settings: crate::backend::app_settings::Settings = row
                .get("value_json")
                .and_then(Value::as_str)
                .ok_or_else(|| backend::invalid("应用偏好无效。"))
                .and_then(|raw| {
                    serde_json::from_str(raw).map_err(|_| backend::invalid("应用偏好无效。"))
                })?;
            paths.extend(
                settings
                    .artwork_compositions
                    .values()
                    .filter_map(|composition| {
                        composition.image.as_ref().map(|image| image.path.clone())
                    }),
            );
        }
    }
    if selected(categories, "fonts") {
        for row in data.tables.get("settings").into_iter().flatten() {
            if row.get("key").and_then(Value::as_str) != Some(crate::backend::fonts::KEY) {
                continue;
            }
            let fonts: Vec<crate::backend::fonts::FontEntry> = row
                .get("value_json")
                .and_then(Value::as_str)
                .ok_or_else(|| backend::invalid("字体库记录无效。"))
                .and_then(|raw| {
                    serde_json::from_str(raw).map_err(|_| backend::invalid("字体库记录无效。"))
                })?;
            paths.extend(
                fonts
                    .into_iter()
                    .map(|font| format!("fonts/{}", font.filename)),
            );
        }
    }
    if selected(categories, "save_archives") {
        for row in data.tables.get("save_snapshots").into_iter().flatten() {
            if let Some(path) = row.get("archive_path").and_then(Value::as_str) {
                if let Some(index) = path.find("save-backups/") {
                    paths.insert(path[index..].replace('\\', "/"));
                }
            }
        }
    }
    let keep = |row: &Row| {
        row.get("sha256")
            .and_then(Value::as_str)
            .is_some_and(|hash| hashes.contains(hash))
            || row
                .get("managed_relative_path")
                .and_then(Value::as_str)
                .is_some_and(|path| paths.contains(path))
    };
    data.tables
        .get_mut("assets")
        .expect("assets table checked above")
        .retain(keep);
    Ok(())
}

fn rows(connection: &Connection, table: &str) -> Result<Vec<Row>> {
    // Even legacy-format exports derive personal fields from the authority table.
    let sql = if table == "games" {
        "SELECT g.*,COALESCE(s.status,'not_started') AS status,
         COALESCE(s.is_favorite,0) AS is_favorite,COALESCE(s.is_hidden,0) AS is_hidden,
         s.user_rating AS user_rating FROM games g
         LEFT JOIN game_player_state s ON s.game_id=g.id"
            .to_owned()
    } else {
        format!("SELECT * FROM {table}")
    };
    let mut stmt = connection.prepare(&sql)?;
    let names = stmt
        .column_names()
        .iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>();
    let mut query = stmt.query([])?;
    let mut values = Vec::new();
    while let Some(row) = query.next()? {
        let mut value = Row::new();
        for (index, name) in names.iter().enumerate() {
            let v = match row.get_ref(index)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(v) => Value::from(v),
                ValueRef::Real(v) => Value::from(v),
                ValueRef::Text(v) => Value::String(
                    String::from_utf8(v.to_vec())
                        .map_err(|_| backend::invalid("记录编码无效。"))?,
                ),
                ValueRef::Blob(_) => return Err(backend::invalid("不支持的记录类型。")),
            };
            value.insert(name.clone(), v);
        }
        values.push(value);
    }
    Ok(values)
}
fn sql_value(value: &Value) -> Result<SqlValue> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::String(v) => Ok(SqlValue::Text(v.clone())),
        Value::Number(v) if v.is_i64() => Ok(SqlValue::Integer(v.as_i64().unwrap())),
        Value::Number(v) => v
            .as_f64()
            .map(SqlValue::Real)
            .ok_or_else(|| backend::invalid("无效数值。")),
        _ => Err(backend::invalid("备份记录类型无效。")),
    }
}

fn validate_legacy_hf_evidence(data: &Data) -> Result<()> {
    let mut games_by_app = BTreeMap::<String, BTreeSet<String>>::new();
    let mut apps_by_game = BTreeMap::<String, BTreeSet<String>>::new();
    let mut remember = |game_id: String, app_id: String| {
        games_by_app
            .entry(app_id.clone())
            .or_default()
            .insert(game_id.clone());
        apps_by_game.entry(game_id).or_default().insert(app_id);
    };
    for row in data.tables.get("settings").into_iter().flatten() {
        let Some(key) = row.get("key").and_then(Value::as_str) else {
            continue;
        };
        let Some(game_id) = key.strip_prefix("hikarifield.game.") else {
            continue;
        };
        let Some(app_id) = row
            .get("value_json")
            .and_then(Value::as_str)
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|value| value.pointer("/app/id").and_then(Value::as_u64))
        else {
            continue;
        };
        remember(game_id.to_owned(), app_id.to_string());
    }
    for row in data.tables.get("metadata_records").into_iter().flatten() {
        if row.get("provider").and_then(Value::as_str) != Some("hikarifield") {
            continue;
        }
        let (Some(game_id), Some(app_id)) = (
            row.get("game_id").and_then(Value::as_str),
            row.get("remote_id").and_then(Value::as_str),
        ) else {
            continue;
        };
        let Ok(app_id) = app_id.parse::<u64>() else {
            continue;
        };
        if app_id > 0 && app_id <= i64::MAX as u64 {
            remember(game_id.to_owned(), app_id.to_string());
        }
    }
    if games_by_app.values().any(|games| games.len() > 1)
        || apps_by_game.values().any(|apps| apps.len() > 1)
    {
        return Err(backend::invalid("备份中的 HikariField 游戏标识存在冲突。"));
    }
    Ok(())
}

impl Database {
    fn map_supplemental_game_ids(&self, data: &Data) -> Result<Data> {
        let game_ids = data
            .tables
            .get("game_supplemental_links")
            .into_iter()
            .flatten()
            .filter_map(|row| row.get("game_id").and_then(Value::as_str))
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        if game_ids.is_empty() {
            return Ok(data.clone());
        }

        let mut identities = BTreeMap::<String, Vec<(String, String, String)>>::new();
        for row in data.tables.get("game_external_ids").into_iter().flatten() {
            if row.get("binding_status").and_then(Value::as_str) != Some("confirmed") {
                continue;
            }
            let Some(game_id) = row.get("game_id").and_then(Value::as_str) else {
                continue;
            };
            let Some(provider) = row.get("provider").and_then(Value::as_str) else {
                continue;
            };
            let Some(entity_type) = row.get("entity_type").and_then(Value::as_str) else {
                continue;
            };
            let Some(external_id) = row.get("external_id").and_then(Value::as_str) else {
                continue;
            };
            identities.entry(game_id.to_owned()).or_default().push((
                provider.to_owned(),
                entity_type.to_owned(),
                external_id.to_owned(),
            ));
        }

        let mut mapping = BTreeMap::<String, String>::new();
        for game_id in game_ids {
            let mut candidates = BTreeSet::new();
            for (provider, entity_type, external_id) in
                identities.get(&game_id).into_iter().flatten()
            {
                let entity = match entity_type.as_str() {
                    "work" => super::external_ids::ExternalEntity::Work,
                    "release" => super::external_ids::ExternalEntity::Release,
                    "store_app" => super::external_ids::ExternalEntity::StoreApp,
                    _ => return Err(backend::invalid("备份中的作品身份类型无效。")),
                };
                match super::external_ids::resolve_with_connection(
                    &self.connection,
                    provider,
                    entity,
                    external_id,
                )? {
                    super::external_ids::IdentityResolution::Confirmed(target) => {
                        candidates.insert(target);
                    }
                    super::external_ids::IdentityResolution::Conflict => {
                        return Err(backend::invalid(
                            "补充资料关联的作品身份在目标库中存在冲突。",
                        ));
                    }
                    super::external_ids::IdentityResolution::Unbound => {}
                }
            }
            if candidates.len() > 1 {
                return Err(backend::invalid(
                    "补充资料关联的作品身份匹配到多个目标作品。",
                ));
            }
            mapping.insert(
                game_id.clone(),
                candidates.into_iter().next().unwrap_or(game_id),
            );
        }

        let mut mapped = data.clone();
        for row in mapped.tables.get_mut("games").into_iter().flatten() {
            if let Some(game_id) = row.get("id").and_then(Value::as_str) {
                if let Some(target) = mapping.get(game_id) {
                    row.insert("id".into(), Value::String(target.clone()));
                }
            }
        }
        for row in mapped
            .tables
            .get_mut("game_supplemental_links")
            .into_iter()
            .flatten()
        {
            if let Some(game_id) = row.get("game_id").and_then(Value::as_str) {
                if let Some(target) = mapping.get(game_id) {
                    row.insert("game_id".into(), Value::String(target.clone()));
                }
            }
        }
        if let Some(identities) = mapped.tables.get_mut("game_external_ids") {
            let mut restored = Vec::with_capacity(identities.len());
            for mut row in identities.drain(..) {
                let source_game = row
                    .get("game_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let target_game = mapping.get(&source_game).cloned().unwrap_or(source_game);
                let provider = row
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let entity_type = row
                    .get("entity_type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let external_id = row
                    .get("external_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let exists = self.connection.query_row(
                    "SELECT EXISTS(
                    SELECT 1 FROM game_external_ids
                    WHERE provider=?1 AND entity_type=?2 AND external_id=?3
                 )",
                    rusqlite::params![provider, entity_type, external_id],
                    |row| row.get::<_, bool>(0),
                )?;
                if exists {
                    continue;
                }
                row.insert(
                    "id".into(),
                    Value::String(format!("external-restore:{}", backend::id())),
                );
                row.insert("game_id".into(), Value::String(target_game));
                restored.push(row);
            }
            *identities = restored;
        }
        Ok(mapped)
    }
}

impl Database {
    // Selective restores merge complete source revisions; unrelated local
    // documents and newer local revisions remain authoritative.
    fn merge_supplemental_restore(&self, mut data: Data) -> Result<Data> {
        let mut mapping = BTreeMap::<String, String>::new();
        let mut retained = BTreeSet::new();
        for row in data
            .tables
            .get_mut("supplemental_snapshots")
            .into_iter()
            .flatten()
        {
            let incoming_id = row["id"].as_str().unwrap_or_default().to_owned();
            let existing = self.connection.query_row(
                "SELECT id,fetched_at,content_sha256 FROM supplemental_snapshots
                 WHERE provider=?1 AND subject_type=?2 AND subject_id=?3 AND kind=?4 AND variant=?5",
                rusqlite::params![row["provider"].as_str(), row["subject_type"].as_str(), row["subject_id"].as_str(), row["kind"].as_str(), row["variant"].as_str()],
                |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)),
            ).optional()?;
            if let Some((id, at, hash)) = existing {
                let source_at = row["fetched_at"].as_str().unwrap_or_default();
                let source_time = chrono::DateTime::parse_from_rfc3339(source_at)
                    .map_err(|_| backend::invalid("补充资料时间无效。"))?;
                let local_time = chrono::DateTime::parse_from_rfc3339(&at)
                    .map_err(|_| backend::invalid("本地补充资料时间无效。"))?;
                if (local_time, hash.as_str())
                    >= (
                        source_time,
                        row["content_sha256"].as_str().unwrap_or_default(),
                    )
                {
                    retained.insert(incoming_id.clone());
                }
                mapping.insert(incoming_id, id.clone());
                row.insert("id".into(), Value::String(id));
            }
        }
        // Apply retention before rewriting IDs; snapshots may use historic IDs.
        if let Some(media) = data.tables.get_mut("supplemental_media_refs") {
            media.retain(|r| !retained.contains(r["snapshot_id"].as_str().unwrap_or_default()));
            for row in media {
                if let Some(id) = row
                    .get("snapshot_id")
                    .and_then(Value::as_str)
                    .and_then(|id| mapping.get(id))
                {
                    row.insert("snapshot_id".into(), Value::String(id.clone()));
                }
            }
        }
        let retained_targets = retained
            .iter()
            .filter_map(|id| mapping.get(id))
            .collect::<BTreeSet<_>>();
        if let Some(snapshots) = data.tables.get_mut("supplemental_snapshots") {
            snapshots.retain(|r| {
                !retained_targets.contains(&r["id"].as_str().unwrap_or_default().to_owned())
            });
        }
        for row in data
            .tables
            .get_mut("game_supplemental_links")
            .into_iter()
            .flatten()
        {
            if let Some(id) = row
                .get("snapshot_id")
                .and_then(Value::as_str)
                .and_then(|id| mapping.get(id))
            {
                row.insert("snapshot_id".into(), Value::String(id.clone()));
            }
            let existing_id = self.connection.query_row(
                "SELECT id FROM game_supplemental_links WHERE game_id=?1 AND snapshot_id=?2 AND role=?3",
                rusqlite::params![row["game_id"].as_str(),row["snapshot_id"].as_str(),row["role"].as_str()],
                |r| r.get::<_,String>(0),
            ).optional()?;
            if let Some(id) = existing_id {
                row.insert("id".into(), Value::String(id));
            }
        }
        Ok(data)
    }

    pub(crate) fn application_backup_asset_is_referenced(&self, sha256: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM asset_refs WHERE sha256=?1)",
            [sha256],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn export_application_data(&self, categories: &[String]) -> Result<Data> {
        let mut data = Data::default();
        for table in TABLES {
            if allowed(table, categories) {
                let values = rows(&self.connection, table)?
                    .into_iter()
                    .filter_map(|mut r| keep_row(table, &mut r, categories).then_some(r))
                    .filter(|row| {
                        table != "settings"
                            || !row
                                .get("key")
                                .and_then(Value::as_str)
                                .is_some_and(|key| key.starts_with("hikarifield.game."))
                    })
                    .collect();
                data.tables.insert(table.into(), values);
            }
        }
        if allowed("settings", categories) {
            let projected = data.tables.entry("settings".into()).or_default();
            // Domain tables are authoritative. Do not let a stale physical
            // compatibility key override their projection in a migrated file.
            projected.retain(|row| {
                !row.get("key")
                    .and_then(Value::as_str)
                    .is_some_and(is_domain_compat_setting)
            });
            let mut existing = projected
                .iter()
                .filter_map(|row| row.get("key").and_then(Value::as_str))
                .map(str::to_owned)
                .collect::<BTreeSet<_>>();
            for row in self.domain_state().legacy_business_settings()? {
                if existing.insert(row.key.clone()) {
                    projected.push(Row::from([
                        (
                            "id".into(),
                            Value::String(format!("domain-compat-{}", row.key)),
                        ),
                        ("key".into(), Value::String(row.key)),
                        ("value_json".into(), Value::String(row.value_json)),
                        ("updated_at".into(), Value::String(row.updated_at)),
                    ]));
                }
            }
            projected.retain(|row| {
                let mut sanitized = row.clone();
                keep_row("settings", &mut sanitized, categories) && sanitized == *row
            });
        }
        if selected(categories, "covers") {
            for r in rows(&self.connection, "collections")? {
                if let Some(id) = r["id"].as_str() {
                    data.collection_covers
                        .insert(id.into(), r["cover_path"].as_str().map(str::to_owned));
                }
            }
        }
        project_supplemental_closure(&mut data, categories);
        retain_referenced_assets(&mut data, categories)?;
        Ok(data)
    }
    pub(crate) fn restore_application_data(
        &mut self,
        data: &Data,
        categories: &[String],
    ) -> Result<()> {
        self.restore_application_data_with_save_paths(data, categories, &BTreeMap::new())
    }
    pub(crate) fn restore_application_data_with_save_paths(
        &mut self,
        data: &Data,
        categories: &[String],
        save_paths: &BTreeMap<String, String>,
    ) -> Result<()> {
        let mapped_data;
        let data = if supplemental_selective(categories) {
            mapped_data = self.merge_supplemental_restore(self.map_supplemental_game_ids(data)?)?;
            &mapped_data
        } else {
            data
        };
        // Validate against the actual released schema and the chosen category policy.
        let reference = Database::in_memory()?;
        for (table, records) in &data.tables {
            if table == "notes" {
                continue;
            }
            if !TABLES.contains(&table.as_str()) || !allowed(table, categories) {
                return Err(backend::invalid("备份含未批准的数据类别。"));
            }
            let stmt = reference
                .connection
                .prepare(&format!("SELECT * FROM {table} LIMIT 0"))?;
            let columns = stmt.column_names();
            for row in records {
                let mut sanitized = row.clone();
                if row.keys().any(|k| !columns.contains(&k.as_str()))
                    || !keep_row(table, &mut sanitized, categories)
                    || sanitized != *row
                    || !valid_primary_key(table, row)
                {
                    return Err(backend::invalid("备份字段超出所选范围。"));
                }
            }
        }
        if !selected(categories, "covers") && !data.collection_covers.is_empty() {
            return Err(backend::invalid("备份含未批准的分组封面。"));
        }
        validate_legacy_hf_evidence(data)?;
        let tx = self.connection.transaction()?;
        let preserved_supplemental = if selected(categories, "supplemental_data") {
            None
        } else {
            Some(snapshot_supplemental(&tx)?)
        };
        let retained_covers = if selected(categories, "groups") && !selected(categories, "covers") {
            rows(&tx, "collections")?
        } else {
            Vec::new()
        };
        // Both a full backup and a portable library export replace the library.
        let full = crate::backend::application_backup::FULL_BACKUP_CATEGORIES
            .iter()
            .all(|c| selected(categories, c))
            || crate::backend::application_backup::LEGACY_FULL_BACKUP_CATEGORIES
                .iter()
                .all(|c| selected(categories, c));
        let library_replace = full
            || crate::backend::application_backup::EXPORT_CATEGORIES
                .iter()
                .filter(|c| !matches!(**c, "supplemental_data" | "settings"))
                .all(|c| selected(categories, c));
        if selected(categories, "domain_state") || selected(categories, "playtime") {
            tx.execute("DELETE FROM play_session_runtime", [])?;
        }
        if selected(categories, "supplemental_data") && !supplemental_selective(categories) {
            tx.execute("DELETE FROM game_supplemental_links", [])?;
            tx.execute("DELETE FROM supplemental_media_refs", [])?;
            tx.execute("DELETE FROM supplemental_snapshots", [])?;
        }
        for table in TABLES.into_iter().rev() {
            let delete = if supplemental_selective(categories)
                && [
                    "supplemental_snapshots",
                    "supplemental_media_refs",
                    "game_supplemental_links",
                ]
                .contains(&table)
            {
                false
            } else if table == "game_external_ids" {
                selected(categories, "identity") || full || library_replace
            } else if table == "assets" && supplemental_selective(categories) {
                false
            } else {
                !["games", "game_installations", "save_profiles", "settings"].contains(&table)
                    && allowed(table, categories)
                    || (full || library_replace)
                        && ["games", "game_installations", "save_profiles"].contains(&table)
            };
            if delete {
                tx.execute(&format!("DELETE FROM {table}"), [])?;
            }
        }
        if selected(categories, "metadata") {
            tx.execute("DELETE FROM metadata_cache", [])?;
            tx.execute(
                "DELETE FROM metadata_records WHERE field_name!='cover_path'",
                [],
            )?;
            tx.execute("DELETE FROM aliases", [])?;
        }
        if selected(categories, "covers") {
            tx.execute(
                "DELETE FROM metadata_records WHERE field_name='cover_path'",
                [],
            )?;
            tx.execute("UPDATE games SET cover_path=NULL", [])?;
        }
        // Remove only approved persistent setting namespaces; recovery/runtime keys are retained.
        let current_settings = rows(&tx, "settings")?;
        for row in current_settings {
            if row
                .get("key")
                .and_then(Value::as_str)
                .and_then(setting_category)
                .is_some_and(|c| selected(categories, c))
            {
                tx.execute(
                    "DELETE FROM settings WHERE id=?",
                    [row["id"].as_str().unwrap_or_default()],
                )?;
            }
        }
        if supplemental_selective(categories) {
            for row in data
                .tables
                .get("supplemental_snapshots")
                .into_iter()
                .flatten()
            {
                tx.execute(
                    "DELETE FROM supplemental_media_refs WHERE snapshot_id=?1",
                    [row["id"].as_str().unwrap_or_default()],
                )?;
            }
        }
        let mut domain_projection = super::domain_state::LegacyDomainProjection::default();
        for table in TABLES {
            let Some(records) = data.tables.get(table) else {
                continue;
            };
            for row in records {
                if table == "settings" {
                    if let Some(key) = row.get("key").and_then(Value::as_str) {
                        if is_domain_compat_setting(key) && !legacy_hf_setting(row) {
                            domain_projection.settings.push(
                                super::domain_state::BusinessSettingRow {
                                    key: key.to_owned(),
                                    value_json: row
                                        .get("value_json")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_owned(),
                                    updated_at: row
                                        .get("updated_at")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_owned(),
                                },
                            );
                            continue;
                        }
                    }
                }
                let keys = row.keys().cloned().collect::<Vec<_>>();
                let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
                let placeholders = vec!["?"; keys.len()].join(",");
                let primary = primary_keys(table);
                let assignments = keys
                    .iter()
                    .filter(|k| {
                        !primary.contains(&k.as_str())
                            && !(table == "games"
                                && !selected(categories, "metadata")
                                && ["title", "created_at", "updated_at"].contains(&k.as_str()))
                    })
                    .map(|k| format!("{k}=excluded.{k}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let conflict = if assignments.is_empty()
                    || table == "game_installations" && !selected(categories, "device_config")
                {
                    "DO NOTHING".into()
                } else {
                    format!("DO UPDATE SET {assignments}")
                };
                tx.execute(
                    &format!(
                        "INSERT INTO {table}({}) VALUES({placeholders}) ON CONFLICT({}) {conflict}",
                        keys.join(","),
                        primary.join(",")
                    ),
                    params_from_iter(values.iter()),
                )?;
                // Explicit legacy-input adapter. Current domain_state rows are
                // restored later and take precedence if both forms are present.
                if table == "games" && selected(categories, "personal") {
                    let personal = ["status", "is_favorite", "is_hidden", "user_rating"]
                        .into_iter()
                        .filter(|key| row.contains_key(*key))
                        .collect::<Vec<_>>();
                    if !personal.is_empty() {
                        tx.execute(
                            "INSERT INTO game_player_state(game_id,status,is_favorite,is_hidden)
                             VALUES(?1,'not_started',0,0) ON CONFLICT(game_id) DO NOTHING",
                            [sql_value(&row["id"])?],
                        )?;
                        // Adapt only fields actually supplied by the legacy input;
                        // omitted fields retain their canonical values, never old columns.
                        let assignments = personal
                            .iter()
                            .map(|key| format!("{key}=?"))
                            .collect::<Vec<_>>()
                            .join(",");
                        let mut values = personal
                            .iter()
                            .map(|key| sql_value(&row[*key]))
                            .collect::<Result<Vec<_>>>()?;
                        values.push(
                            row.get("updated_at")
                                .map(sql_value)
                                .transpose()?
                                .unwrap_or_else(|| SqlValue::Text(backend::now())),
                        );
                        values.push(sql_value(&row["id"])?);
                        tx.execute(
                            &format!("UPDATE game_player_state SET {assignments},updated_at=? WHERE game_id=?"),
                            params_from_iter(values.iter()),
                        )?;
                    }
                }
            }
        }
        super::domain_state::DomainState::import_legacy_domain_projection_with_connection(
            &tx,
            &domain_projection,
        )?;
        if let Some(preserved) = &preserved_supplemental {
            restore_preserved_supplemental(&tx, preserved)?;
        }
        for row in retained_covers {
            tx.execute(
                "UPDATE collections SET cover_path=? WHERE id=?",
                rusqlite::params![sql_value(&row["cover_path"])?, sql_value(&row["id"])?],
            )?;
        }
        for (id, path) in &data.collection_covers {
            tx.execute(
                "UPDATE collections SET cover_path=? WHERE id=?",
                rusqlite::params![path, id],
            )?;
        }
        // New packages carry the identity tables even when they are empty. An
        // absent table is the explicit marker for a legacy package whose old
        // settings/metadata evidence must be adapted inside this transaction.
        let has_identity_tables = data.tables.contains_key("game_external_ids")
            || data.tables.contains_key("game_store_ownerships");
        if !has_identity_tables {
            super::external_ids::backfill_legacy_external_links_with_connection(&tx)?;
        }
        if !has_identity_tables && selected(categories, "metadata") {
            let game_ids = data
                .tables
                .get("games")
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect::<Vec<_>>();
            super::hikarifield::restore_hf_links(&tx, &game_ids)?;
        }
        tx.execute(
            "UPDATE game_store_ownerships
             SET metadata_restored=1
             WHERE provider='hikarifield'",
            [],
        )?;
        tx.execute(
            "DELETE FROM settings
             WHERE substr(key,1,length('hikarifield.game.'))='hikarifield.game.'",
            [],
        )?;
        for (profile, path) in save_paths {
            if !selected(categories, "current_saves") {
                return Err(backend::invalid("未选择实际存档恢复。"));
            }
            if tx.execute(
                "UPDATE save_profiles SET source_path=?1 WHERE id=?2",
                rusqlite::params![path, profile],
            )? != 1
            {
                return Err(backend::invalid("存档恢复配置不存在。"));
            }
        }
        if tx
            .prepare("PRAGMA foreign_key_check")?
            .query([])?
            .next()?
            .is_some()
        {
            return Err(backend::invalid("备份存在无效归属关系。"));
        }
        if tx.execute("UPDATE settings SET value_json=json_set(value_json,'$.committed',json('true')) WHERE key='backup.restore.journal'",[])? > 0 {
            tx.execute("DELETE FROM settings WHERE key='backup.restore.pending'",[])?;
        }
        tx.commit()?;
        self.recover_interrupted()?;
        Ok(())
    }
    pub(crate) fn installation_paths(&self) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT absolute_path FROM game_installations")?;
        let paths = statement
            .query_map([], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(paths)
    }
    pub(crate) fn metadata_refresh_overview_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .connection
            .prepare("SELECT id FROM games ORDER BY created_at,id")?;
        let values = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(values)
    }
    #[cfg(test)]
    pub(crate) fn refresh_game_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self.connection.prepare(
            "SELECT games.id FROM games
                 WHERE NOT EXISTS(
                    SELECT 1 FROM game_metadata_policies p
                    WHERE p.game_id=games.id AND p.is_locked=1
                 )
                 ORDER BY games.created_at,games.id",
        )?;
        let values = stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(values)
    }
    pub(crate) fn clear_refresh_cache(&self, game: &str) -> Result<()> {
        self.connection.execute("DELETE FROM metadata_cache", [])?;
        self.connection.execute("DELETE FROM metadata_records WHERE game_id=? AND field_name LIKE '%_translation' AND is_user_edited=0",[game])?;
        Ok(())
    }
}
impl Database {
    pub(crate) fn metadata_cache_snapshot(&self) -> Result<Vec<Row>> {
        rows(&self.connection, "metadata_cache")
    }
    pub(crate) fn merge_metadata_provider(
        &mut self,
        game: &str,
        provider: &str,
        fetched: &Database,
    ) -> Result<()> {
        self.ensure_metadata_unlocked(game)?;
        let tx = self.connection.transaction()?;
        let before = super::metadata::current(&tx, game)?;
        let old = super::metadata::sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|p| p.as_deref()),
        )?;
        let automatic = super::metadata::is_automatic_description(&tx, game, &before)?;
        tx.execute(
            "DELETE FROM metadata_records WHERE game_id=?1 AND provider=?2 AND is_user_edited=0",
            rusqlite::params![game, provider],
        )?;
        tx.execute(
            "DELETE FROM aliases WHERE game_id=?1 AND provider=?2",
            rusqlite::params![game, provider],
        )?;
        for table in ["metadata_records", "aliases", "metadata_cache"] {
            for row in rows(&fetched.connection, table)?.into_iter().filter(|row| {
                row.get("provider").and_then(Value::as_str) == Some(provider)
                    && (table == "metadata_cache"
                        || row.get("game_id").and_then(Value::as_str) == Some(game))
                    && row.get("is_user_edited").and_then(Value::as_i64) != Some(1)
            }) {
                let keys = row.keys().cloned().collect::<Vec<_>>();
                let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
                let conflict = if table == "metadata_cache" {
                    let assignments = keys
                        .iter()
                        .filter(|key| !["id", "provider", "query"].contains(&key.as_str()))
                        .map(|key| format!("{key}=excluded.{key}"))
                        .collect::<Vec<_>>()
                        .join(",");
                    format!(" ON CONFLICT(provider,query) DO UPDATE SET {assignments} WHERE julianday(excluded.fetched_at)>=julianday(metadata_cache.fetched_at)")
                } else {
                    " ON CONFLICT DO NOTHING".into()
                };
                tx.execute(
                    &format!(
                        "INSERT INTO {table}({}) VALUES({}){conflict}",
                        keys.join(","),
                        vec!["?"; keys.len()].join(",")
                    ),
                    params_from_iter(values.iter()),
                )?;
            }
        }
        let new = super::metadata::sourced(&tx, game, None)?;
        super::metadata::merge(&tx, game, &before, &old, &new, automatic)?;
        if !super::metadata::manual_title(&tx, game)? {
            let language: Option<String> = tx
                .query_row(
                    "SELECT value_json FROM settings WHERE key=?",
                    [crate::backend::app_settings::KEY],
                    |row| row.get(0),
                )
                .optional()?;
            let language: crate::backend::app_settings::TitleLanguage = language
                .and_then(|raw| {
                    serde_json::from_str::<crate::backend::app_settings::Settings>(&raw).ok()
                })
                .map_or_default(|settings| settings.primary_title_language);
            let (title, title_ja, title_zh, title_en) = tx.query_row(
                "SELECT title,title_ja,title_zh,title_en FROM games WHERE id=?",
                [game],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )?;
            let projected = super::metadata::display_title(
                language,
                &title,
                title_ja.as_deref(),
                title_zh.as_deref(),
                title_en.as_deref(),
            );
            if projected != title {
                tx.execute(
                    "UPDATE games SET title=?1,updated_at=?2 WHERE id=?3",
                    rusqlite::params![projected, backend::now(), game],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn commit_metadata_refresh(
        &mut self,
        game: &str,
        expected: &str,
        staged: &Database,
        order: &[String],
    ) -> Result<()> {
        self.commit_metadata_refresh_with_cache(game, expected, staged, order, None)
    }
    pub(crate) fn commit_metadata_refresh_with_cache(
        &mut self,
        game: &str,
        expected: &str,
        staged: &Database,
        order: &[String],
        cache_before: Option<&[Row]>,
    ) -> Result<()> {
        self.ensure_metadata_unlocked(game)?;
        let live = serde_json::to_string(&self.get_game(game)?.metadata)
            .map_err(|_| backend::invalid("资料状态无效。"))?;
        if live != expected {
            return Err(backend::invalid("更新期间资料已改变，此游戏未写入。"));
        }
        let tx = self.connection.transaction()?;
        let before = super::metadata::current(&tx, game)?;
        let old = super::metadata::sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|p| p.as_deref()),
        )?;
        let automatic = super::metadata::is_automatic_description(&tx, game, &before)?;
        tx.execute("DELETE FROM metadata_records WHERE game_id=? AND is_user_edited=0 AND provider!='manual'",[game])?;
        tx.execute(
            "DELETE FROM aliases WHERE game_id=? AND provider!='manual'",
            [game],
        )?;
        for table in ["metadata_records", "aliases"] {
            for row in rows(&staged.connection, table)?
                .into_iter()
                .filter(|r| r.get("game_id").and_then(Value::as_str) == Some(game))
            {
                if row.get("provider").and_then(Value::as_str) == Some("manual")
                    || row.get("is_user_edited").and_then(Value::as_i64) == Some(1)
                {
                    continue;
                }
                let keys = row.keys().cloned().collect::<Vec<_>>();
                let vals = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
                tx.execute(
                    &format!(
                        "INSERT INTO {table}({}) VALUES({})",
                        keys.join(","),
                        vec!["?"; keys.len()].join(",")
                    ),
                    params_from_iter(vals.iter()),
                )?;
            }
        }
        tx.execute("DELETE FROM metadata_overrides WHERE game_id=?", [game])?;
        for row in rows(&staged.connection, "metadata_overrides")?
            .into_iter()
            .filter(|row| row.get("game_id").and_then(Value::as_str) == Some(game))
        {
            let keys = row.keys().cloned().collect::<Vec<_>>();
            let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
            tx.execute(
                &format!(
                    "INSERT INTO metadata_overrides({}) VALUES({})",
                    keys.join(","),
                    vec!["?"; keys.len()].join(",")
                ),
                params_from_iter(values.iter()),
            )?;
        }
        tx.execute("DELETE FROM game_metadata_policies WHERE game_id=?", [game])?;
        for row in rows(&staged.connection, "game_metadata_policies")?
            .into_iter()
            .filter(|row| row.get("game_id").and_then(Value::as_str) == Some(game))
        {
            let keys = row.keys().cloned().collect::<Vec<_>>();
            let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
            tx.execute(
                &format!(
                    "INSERT INTO game_metadata_policies({}) VALUES({})",
                    keys.join(","),
                    vec!["?"; keys.len()].join(",")
                ),
                params_from_iter(values.iter()),
            )?;
        }
        tx.execute(
            "INSERT INTO game_metadata_policies(game_id) VALUES(?1)
             ON CONFLICT(game_id) DO NOTHING",
            [game],
        )?;
        tx.execute(
            "UPDATE game_metadata_policies SET source_priority_json=?1 WHERE game_id=?2",
            rusqlite::params![
                serde_json::to_string(order).map_err(|_| backend::invalid("排序无效。"))?,
                game
            ],
        )?;
        let new = super::metadata::sourced(&tx, game, None)?;
        super::metadata::merge(&tx, game, &before, &old, &new, automatic)?;
        if let Some(before) = cache_before {
            for row in staged
                .metadata_cache_snapshot()?
                .into_iter()
                .filter(|r| !before.contains(r))
            {
                let keys = row.keys().cloned().collect::<Vec<_>>();
                let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
                let assignments = keys
                    .iter()
                    .filter(|key| !["id", "provider", "query"].contains(&key.as_str()))
                    .map(|key| format!("{key}=excluded.{key}"))
                    .collect::<Vec<_>>()
                    .join(",");
                tx.execute(&format!("INSERT INTO metadata_cache({}) VALUES({}) ON CONFLICT(provider,query) DO UPDATE SET {assignments} WHERE julianday(excluded.fetched_at)>=julianday(metadata_cache.fetched_at)", keys.join(","), vec!["?"; keys.len()].join(",")), params_from_iter(values.iter()))?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

impl Data {
    pub fn subset(&self, categories: &[String]) -> Result<Self> {
        let mut data = Data::default();
        for (table, rows) in &self.tables {
            if allowed(table, categories) {
                let records = rows
                    .iter()
                    .filter_map(|r| {
                        let mut r = r.clone();
                        keep_row(table, &mut r, categories).then_some(r)
                    })
                    .collect();
                data.tables.insert(table.clone(), records);
            }
        }
        if selected(categories, "covers") {
            data.collection_covers = self.collection_covers.clone();
        }
        project_supplemental_closure(&mut data, categories);
        retain_referenced_assets(&mut data, categories)?;
        Ok(data)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Database {
        let db = Database::in_memory().unwrap();
        db.connection.execute("INSERT INTO games(id,title,description,cover_path,is_favorite) VALUES('g','Original','Private metadata','covers/private.png',1)",[]).unwrap();
        db.connection.execute("INSERT INTO game_installations(id,game_id,absolute_path,folder_name,environment_json) VALUES('i','g','C:/missing/game','Game','{\"SECRET\":\"private\"}')",[]).unwrap();
        db.connection.execute("INSERT INTO play_sessions(id,game_id,install_id,started_at,ended_at,duration_seconds) VALUES('s','g','i','2026-10-01T00:00:00Z','2026-10-01T00:01:00Z',60)",[]).unwrap();
        db.connection
            .execute("INSERT INTO tags(id,name) VALUES('t','Private tag')", [])
            .unwrap();
        db.connection
            .execute(
                "INSERT INTO game_tags(id,game_id,tag_id) VALUES('n','g','t')",
                [],
            )
            .unwrap();
        db
    }

    #[test]
    fn selective_supplemental_restore_keeps_newer_and_unrelated_local_documents() {
        use crate::database::supplemental::{SupplementalKind, SupplementalSnapshot};
        let source = fixture();
        let mut target = fixture();
        let mut snapshot = SupplementalSnapshot {
            provider: "kun".into(),
            subject_type: "work".into(),
            subject_id: "517".into(),
            kind: SupplementalKind::Story,
            variant: String::new(),
            payload: serde_json::json!({"version":"old"}),
            result_state: "found".into(),
            fetched_at: "2026-11-01T00:00:00Z".into(),
            next_cursor: None,
        };
        source
            .save_supplemental_snapshot(&snapshot, Some("g"), Some("story"), Some("binding"))
            .unwrap();
        snapshot.payload = serde_json::json!({"version":"new"});
        snapshot.fetched_at = "2026-11-03T00:00:00Z".into();
        target
            .save_supplemental_snapshot(&snapshot, Some("g"), Some("story"), Some("binding"))
            .unwrap();
        snapshot.subject_id = "other".into();
        target
            .save_supplemental_snapshot(&snapshot, Some("g"), Some("story"), Some("binding"))
            .unwrap();
        let categories = vec!["supplemental_data".to_owned()];
        let data = source.export_application_data(&categories).unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        let local = target
            .supplemental_snapshot("kun", "work", "517", SupplementalKind::Story, "")
            .unwrap()
            .unwrap();
        assert_eq!(local.payload["version"], "new");
        assert!(target
            .supplemental_snapshot("kun", "work", "other", SupplementalKind::Story, "")
            .unwrap()
            .is_some());
        // Repeating the restore must retain the same links and revisions.
        target.restore_application_data(&data, &categories).unwrap();
        assert_eq!(
            rows(&target.connection, "game_supplemental_links")
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn supplemental_backup_round_trips_without_generic_assets_selection() {
        let source = fixture();
        let snapshot = "supplemental:kun:work:517:story";
        let hash = "33f011ed3a865f8c5e8526378f0c9a4d9895720e0c7406e6d885cc7dba610d83";
        source
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('extra-game','Unrelated game')",
                [],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO game_external_ids(
                    id,game_id,provider,entity_type,external_id,binding_status,origin
                 ) VALUES(
                    'identity-g','g','kun','work','517','confirmed','import'
                 )",
                [],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO game_external_ids(
                    id,game_id,provider,entity_type,external_id,binding_status,origin
                 ) VALUES(
                    'identity-extra','extra-game','kun','work','999','confirmed','import'
                 )",
                [],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO supplemental_snapshots(
                    id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,fetched_at
                 ) VALUES(?1,'kun','work','517','story','',1,
                         '{\"source_url\":\"https://example.invalid/story\"}',?2,'found',
                         '2026-11-02T00:00:00Z')",
                rusqlite::params![snapshot, hash],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO game_supplemental_links(
                    id,game_id,snapshot_id,role,binding_fingerprint
                 ) VALUES('story-link','g',?1,'story','kun:work:517:v1')",
                [snapshot],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO assets(
                    sha256,managed_relative_path,size_bytes,media_type,availability
                 ) VALUES(?1,?2,5,'image/png','available')",
                rusqlite::params![hash, format!("assets/{hash}")],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO supplemental_media_refs(
                    snapshot_id,content_revision,slot_key,semantic_role,source_url,asset_sha256
                 ) VALUES(?1,'r1','character:517:portrait','portrait',
                         'https://example.invalid/portrait.png',?2)",
                rusqlite::params![snapshot, hash],
            )
            .unwrap();

        let categories = vec!["supplemental_data".to_string()];
        let data = source.export_application_data(&categories).unwrap();
        assert_eq!(data.tables["supplemental_snapshots"].len(), 1);
        assert_eq!(data.tables["game_supplemental_links"].len(), 1);
        assert_eq!(data.tables["supplemental_media_refs"].len(), 1);
        assert_eq!(data.tables["assets"].len(), 1);
        assert_eq!(
            data.tables["games"]
                .iter()
                .filter_map(|row| row.get("id").and_then(Value::as_str))
                .collect::<Vec<_>>(),
            ["g"]
        );
        assert_eq!(
            data.tables["game_external_ids"]
                .iter()
                .filter_map(|row| row.get("game_id").and_then(Value::as_str))
                .collect::<Vec<_>>(),
            ["g"]
        );
        assert_eq!(
            data.tables["supplemental_snapshots"][0]["payload_json"].as_str(),
            Some("{\"source_url\":\"https://example.invalid/story\"}")
        );
        assert_eq!(
            data.tables["supplemental_media_refs"][0]["source_url"].as_str(),
            Some("https://example.invalid/portrait.png")
        );
        assert!(!data.tables.contains_key("metadata_records"));

        let mut target = Database::in_memory().unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        let links: i64 = target
            .connection
            .query_row("SELECT count(*) FROM game_supplemental_links", [], |row| {
                row.get(0)
            })
            .unwrap();
        let media: i64 = target
            .connection
            .query_row("SELECT count(*) FROM supplemental_media_refs", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!((links, media), (1, 1));
    }

    #[test]
    fn supplemental_selective_restore_maps_confirmed_identity_to_existing_game() {
        let source = fixture();
        let snapshot = "supplemental:kun:work:517:story";
        source
            .connection
            .execute(
                "INSERT INTO game_external_ids(
                    id,game_id,provider,entity_type,external_id,binding_status,origin
                 ) VALUES(
                    'source-identity','g','kun','work','517','confirmed','import'
                 )",
                [],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO supplemental_snapshots(
                    id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,fetched_at
                 ) VALUES(?1,'kun','work','517','story','',1,'{}',
                          '0000000000000000000000000000000000000000000000000000000000000000',
                          'found','2026-11-02T00:00:00Z')",
                [snapshot],
            )
            .unwrap();
        source
            .connection
            .execute(
                "INSERT INTO game_supplemental_links(
                    id,game_id,snapshot_id,role,binding_fingerprint
                 ) VALUES('story-link','g',?1,'story','kun:work:517:v1')",
                [snapshot],
            )
            .unwrap();
        let categories = vec!["supplemental_data".to_string()];
        let data = source.export_application_data(&categories).unwrap();

        let mut target = Database::in_memory().unwrap();
        target
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('target-game','Target title')",
                [],
            )
            .unwrap();
        target
            .connection
            .execute(
                "INSERT INTO game_external_ids(
                    id,game_id,provider,entity_type,external_id,binding_status,origin
                 ) VALUES(
                    'target-identity','target-game','kun','work','517','confirmed','manual'
                 )",
                [],
            )
            .unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        let linked_game: String = target
            .connection
            .query_row(
                "SELECT game_id FROM game_supplemental_links WHERE id='story-link'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let source_game_exists: bool = target
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games WHERE id='g')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let identity_game: String = target
            .connection
            .query_row(
                "SELECT game_id FROM game_external_ids
                 WHERE provider='kun' AND entity_type='work' AND external_id='517'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(linked_game, "target-game");
        assert_eq!(identity_game, "target-game");
        assert!(!source_game_exists);
    }

    #[test]
    fn metadata_restore_does_not_clear_existing_supplemental_data() {
        let source = fixture();
        let mut target = Database::in_memory().unwrap();
        target
            .connection
            .execute(
                "INSERT INTO supplemental_snapshots(
                    id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,fetched_at
                 ) VALUES('existing','kun','work','517','story','',1,'{}',
                          '0000000000000000000000000000000000000000000000000000000000000000',
                          'found','2026-11-02T00:00:00Z')",
                [],
            )
            .unwrap();
        let categories = vec!["metadata".to_string()];
        let data = source.export_application_data(&categories).unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        let snapshots: i64 = target
            .connection
            .query_row("SELECT count(*) FROM supplemental_snapshots", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(snapshots, 1);
    }

    #[test]
    fn legacy_full_backup_restores_as_complete_replacement() {
        let source = Database::in_memory().unwrap();
        source
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('shared-game','Backup game')",
                [],
            )
            .unwrap();
        let categories = crate::backend::application_backup::LEGACY_FULL_BACKUP_CATEGORIES
            .iter()
            .map(|category| (*category).to_owned())
            .collect::<Vec<_>>();
        let data = source.export_application_data(&categories).unwrap();

        let mut target = Database::in_memory().unwrap();
        target
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('shared-game','Target title')",
                [],
            )
            .unwrap();
        target
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('target-only','Target only')",
                [],
            )
            .unwrap();
        target
            .connection
            .execute(
                "INSERT INTO supplemental_snapshots(
                    id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,fetched_at
                 ) VALUES('kept-supplemental','kun','work','517','story','',1,'{}',
                          '0000000000000000000000000000000000000000000000000000000000000000',
                          'found','2026-11-02T00:00:00Z')",
                [],
            )
            .unwrap();
        target
            .connection
            .execute(
                "INSERT INTO game_supplemental_links(
                    id,game_id,snapshot_id,role,binding_fingerprint
                 ) VALUES('kept-link','shared-game','kept-supplemental','story',
                          'kun:work:517:v1')",
                [],
            )
            .unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        let titles = target
            .connection
            .prepare("SELECT title FROM games ORDER BY title")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(titles, ["Backup game"]);
        let kept_link: String = target
            .connection
            .query_row(
                "SELECT game_id FROM game_supplemental_links WHERE id='kept-link'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept_link, "shared-game");
    }

    #[test]
    fn failed_supplemental_restore_rolls_back_existing_supplemental_rows() {
        let mut target = Database::in_memory().unwrap();
        target
            .connection
            .execute(
                "INSERT INTO supplemental_snapshots(
                    id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,fetched_at
                 ) VALUES('keep','kun','work','517','story','',1,'{}',
                          '0000000000000000000000000000000000000000000000000000000000000000',
                          'found','2026-11-02T00:00:00Z')",
                [],
            )
            .unwrap();
        let data: Data = serde_json::from_value(serde_json::json!({
            "tables": {
                "supplemental_snapshots": [{
                    "id": "incoming",
                    "provider": "kun",
                    "subject_type": "work",
                    "subject_id": "518",
                    "kind": "story",
                    "variant": "",
                    "payload_schema_version": 1,
                    "payload_json": "{}",
                    "content_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
                    "result_state": "found",
                    "fetched_at": "2026-11-02T00:00:00Z",
                    "expires_at": null,
                    "next_cursor": null,
                    "created_at": "2026-11-02T00:00:00Z"
                }],
                "game_supplemental_links": [{
                    "id": "incoming-link",
                    "game_id": "missing-game",
                    "snapshot_id": "incoming",
                    "role": "story",
                    "binding_fingerprint": "kun:work:518:v1",
                    "updated_at": "2026-11-02T00:00:00Z"
                }]
            }
        }))
        .unwrap();
        let categories = vec!["supplemental_data".to_string()];
        assert!(target.restore_application_data(&data, &categories).is_err());
        let kept: bool = target
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM supplemental_snapshots WHERE id='keep')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let incoming: bool = target
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM supplemental_snapshots WHERE id='incoming')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(kept);
        assert!(!incoming);
    }
    fn hf_app() -> crate::backend::hikarifield::App {
        serde_json::from_value(serde_json::json!({
            "id": 7, "tag": "fixture", "name": "Original", "have": 1, "released": 1,
        }))
        .unwrap()
    }
    fn bind_hf(
        connection: &Connection,
        game_id: &str,
        app: &crate::backend::hikarifield::App,
        owners: Vec<u64>,
    ) {
        assert_eq!(
            super::super::external_ids::observe_with_connection(
                connection,
                game_id,
                "hikarifield",
                super::super::external_ids::ExternalEntity::StoreApp,
                &app.id.to_string(),
                super::super::external_ids::IdentityOrigin::AccountSync,
                Some("https://store.hikarifield.co.jp/"),
            )
            .unwrap(),
            super::super::external_ids::IdentityResolution::Confirmed(game_id.into())
        );
        super::super::external_ids::save_hf_ownership(
            connection,
            game_id,
            &crate::backend::hikarifield::Ownership {
                owners,
                app: app.clone(),
                metadata_restored: false,
            },
            "2026-01-02T03:04:05Z",
        )
        .unwrap();
    }
    #[test]
    fn portable_restore_replaces_other_machine_and_keeps_hf_identity_and_playtime() {
        let source = fixture();
        let app = hf_app();
        bind_hf(&source.connection, "g", &app, vec![10]);
        source
            .connection
            .execute("UPDATE games SET title='Custom title' WHERE id='g'", [])
            .unwrap();
        source
            .connection
            .execute(
                "UPDATE game_player_state SET status='completed' WHERE game_id='g'",
                [],
            )
            .unwrap();
        let categories = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let data = source.export_application_data(&categories).unwrap();
        assert!(!serde_json::to_string(&data)
            .unwrap()
            .contains("hikarifield.game.g"));
        assert!(data.tables["game_external_ids"]
            .iter()
            .any(|row| row["external_id"].as_str() == Some("7")));
        let mut target = Database::in_memory().unwrap();
        assert!(target.import_hf_app(10, &app, None).unwrap());
        target
            .connection
            .execute(
                "INSERT INTO games(id,title,status) VALUES('other','B only','playing')",
                [],
            )
            .unwrap();
        target.connection.execute("INSERT INTO game_installations(id,game_id,absolute_path,folder_name) VALUES('b-install','other','C:/b-only','B only')", []).unwrap();
        target.connection.execute("INSERT INTO play_sessions(id,game_id,install_id,started_at,ended_at,duration_seconds) VALUES('b-session','other','b-install','2026-10-01T00:00:00Z','2026-10-01T00:03:00Z',180)", []).unwrap();
        target
            .put_setting("backup.restore.pending", &"local recovery")
            .unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        assert_eq!(target.transfer_counts().unwrap().games, 1);
        assert!(target.get_game("other").is_err());
        assert_eq!(target.hf_ownership("g").unwrap().owners, vec![10]);
        assert!(target.hf_entry("g").unwrap().unwrap().metadata_restored);
        let before = target.get_game("g").unwrap();
        assert_eq!(before.summary.total_playtime_seconds, 60);
        let mut updated_app = app.clone();
        updated_app.name = "New official title".into();
        for _ in 0..2 {
            assert!(!target.import_hf_app(10, &updated_app, None).unwrap());
        }
        assert!(!target.hf_needs_cover(7).unwrap());
        let game = target.get_game("g").unwrap();
        assert_eq!(target.transfer_counts().unwrap().games, 1);
        assert_eq!(game.summary.title, "Custom title");
        assert_eq!(
            game.summary.status,
            crate::domain::protocol::GameStatus::Completed
        );
        assert_eq!(
            game.summary.total_playtime_seconds,
            before.summary.total_playtime_seconds
        );
        assert_eq!(target.transfer_counts().unwrap().sessions, 1);
        assert_eq!(game.summary.hikari_field.unwrap().app_id, 7);
        assert_eq!(
            target
                .connection
                .query_row("SELECT name FROM tags WHERE id='t'", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "Private tag"
        );
        assert_eq!(
            target
                .setting::<String>("backup.restore.pending")
                .unwrap()
                .as_deref(),
            Some("local recovery")
        );
        assert_eq!(target.connection.query_row("SELECT json_extract(app_json,'$.name') FROM game_store_ownerships WHERE game_id='g' AND provider='hikarifield' LIMIT 1", [], |r| r.get::<_, String>(0)).unwrap(), "New official title");
    }
    #[test]
    fn legacy_hf_backup_recovers_identity_from_metadata_without_title_matching() {
        let source = fixture();
        let app = hf_app();
        bind_hf(&source.connection, "g", &app, vec![]);
        source
            .connection
            .execute(
                "INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json,source_url
                 ) VALUES(
                    'hf-title','g','hikarifield','7','title','\"Original\"',
                    'https://store.hikarifield.co.jp/'
                 )",
                [],
            )
            .unwrap();
        source
            .connection
            .execute("UPDATE games SET title='Renamed beyond recognition'", [])
            .unwrap();
        let categories = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let mut data = source.export_application_data(&categories).unwrap();
        data.tables.remove("game_external_ids");
        data.tables.remove("game_store_ownerships");
        let mut target = Database::in_memory().unwrap();
        target.import_hf_app(10, &app, None).unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        assert_eq!(target.hf_entry("g").unwrap().unwrap().app_id, 7);
        assert!(target.hf_ownership("g").unwrap().owners.is_empty());
        assert!(!target.import_hf_app(10, &app, None).unwrap());
        assert_eq!(target.hf_ownership("g").unwrap().owners, vec![10]);
        assert_eq!(target.transfer_counts().unwrap().games, 1);
        assert_eq!(
            target.get_game("g").unwrap().summary.title,
            "Renamed beyond recognition"
        );
    }
    #[test]
    fn legacy_setting_only_package_backfills_identity_inside_restore_transaction() {
        let source = fixture();
        let app = hf_app();
        bind_hf(&source.connection, "g", &app, vec![10]);
        source
            .connection
            .execute(
                "INSERT INTO settings(id,key,value_json)
                 VALUES('legacy-hf','hikarifield.game.g',?1)",
                [serde_json::to_string(&source.hf_ownership("g").unwrap()).unwrap()],
            )
            .unwrap();
        let legacy = rows(&source.connection, "settings")
            .unwrap()
            .into_iter()
            .find(|row| row["key"].as_str() == Some("hikarifield.game.g"))
            .unwrap();
        let categories = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let mut data = source.export_application_data(&categories).unwrap();
        data.tables.remove("game_external_ids");
        data.tables.remove("game_store_ownerships");
        data.tables.get_mut("settings").unwrap().push(legacy);

        let mut target = Database::in_memory().unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        assert_eq!(
            target
                .connection
                .query_row(
                    "SELECT count(*) FROM game_external_ids
                     WHERE game_id='g' AND provider='hikarifield'
                       AND external_id='7'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            1
        );
        assert_eq!(target.hf_ownership("g").unwrap().owners, vec![10]);
    }
    #[test]
    fn raw_database_import_marks_even_locked_hf_games_as_restored() {
        let mut source = fixture();
        bind_hf(&source.connection, "g", &hf_app(), vec![10]);
        source.put_setting("metadata.locked.g", &true).unwrap();
        source.sanitize_import().unwrap();
        assert!(source.hf_entry("g").unwrap().unwrap().metadata_restored);
        assert!(!source.import_hf_app(10, &hf_app(), None).unwrap());
        assert_eq!(source.transfer_counts().unwrap().games, 1);
    }
    #[test]
    fn conflicting_legacy_hf_ids_roll_back_library_replacement() {
        let mut source = fixture();
        source.import_hf_app(10, &hf_app(), None).unwrap();
        source
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('duplicate','Another title')",
                [],
            )
            .unwrap();
        source.connection.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json) VALUES('duplicate-title','duplicate','hikarifield','7','title','\"Another title\"')", []).unwrap();
        let categories = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let data = source.export_application_data(&categories).unwrap();
        let mut target = Database::in_memory().unwrap();
        target
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('original','B original')",
                [],
            )
            .unwrap();
        assert!(target.restore_application_data(&data, &categories).is_err());
        assert_eq!(target.transfer_counts().unwrap().games, 1);
        assert_eq!(
            target.get_game("original").unwrap().summary.title,
            "B original"
        );
        assert!(target.get_game("g").is_err());
    }
    #[test]
    fn metadata_lock_round_trips_with_metadata_backup_only() {
        let source = fixture();
        source.put_setting("metadata.locked.g", &true).unwrap();
        let metadata = vec!["metadata".into()];
        let exported = source.export_application_data(&metadata).unwrap();
        let mut restored = Database::in_memory().unwrap();
        restored
            .restore_application_data(&exported, &metadata)
            .unwrap();
        assert!(restored.get_game("g").unwrap().metadata_locked);
        let playtime_only = source
            .export_application_data(&["playtime".into()])
            .unwrap();
        assert!(!serde_json::to_string(&playtime_only)
            .unwrap()
            .contains("metadata.locked."));
        restored.remove_game_record("g").unwrap();
        assert!(restored
            .setting::<bool>("metadata.locked.g")
            .unwrap()
            .is_none());
    }
    #[test]
    fn selected_exports_do_not_contain_unselected_content_or_recovery_commands() {
        let db = fixture();
        db.put_setting("backup.restore.pending", &"foreign recovery")
            .unwrap();
        let chosen = vec!["playtime".into()];
        let data = db.export_application_data(&chosen).unwrap();
        let json = serde_json::to_string(&data).unwrap();
        assert!(!json.contains("Private metadata"));
        assert!(!json.contains("Private tag"));
        assert!(!json.contains("private.png"));
        assert!(!json.contains("SECRET"));
        assert!(!json.contains("foreign recovery"));
        let mut recovered = Database::in_memory().unwrap();
        recovered.restore_application_data(&data, &chosen).unwrap();
        assert_eq!(
            recovered
                .get_game("g")
                .unwrap()
                .summary
                .total_playtime_seconds,
            60
        );
        assert!(recovered.get_game("g").unwrap().description.is_none());
    }
    #[test]
    fn partial_restore_preserves_unselected_categories_and_manual_base_name() {
        let source = fixture();
        let chosen = vec!["playtime".into()];
        let data = source.export_application_data(&chosen).unwrap();
        let mut current = fixture();
        current
            .connection
            .execute(
                "UPDATE games SET title='New manual name',description='New metadata'",
                [],
            )
            .unwrap();
        current
            .connection
            .execute("UPDATE play_sessions SET duration_seconds=0", [])
            .unwrap();
        current.restore_application_data(&data, &chosen).unwrap();
        let detail = current.get_game("g").unwrap();
        assert_eq!(detail.summary.title, "New manual name");
        assert_eq!(detail.description.as_deref(), Some("New metadata"));
        assert_eq!(detail.summary.total_playtime_seconds, 60);
        let tag: String = current
            .connection
            .query_row("SELECT name FROM tags", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tag, "Private tag");
    }
    #[test]
    fn personal_restore_preserves_current_title_and_creates_missing_base_rows() {
        let source = fixture();
        let categories = vec!["personal".into()];
        let data = source.export_application_data(&categories).unwrap();
        let mut current = fixture();
        current
            .connection
            .execute("UPDATE games SET title='New manual name'", [])
            .unwrap();
        current
            .connection
            .execute(
                "UPDATE game_player_state SET is_favorite=0 WHERE game_id='g'",
                [],
            )
            .unwrap();
        current
            .restore_application_data(&data, &categories)
            .unwrap();
        let game = current.get_game("g").unwrap();
        assert_eq!(game.summary.title, "New manual name");
        assert!(game.summary.favorite);
        let mut empty = Database::in_memory().unwrap();
        empty.restore_application_data(&data, &categories).unwrap();
        assert_eq!(empty.get_game("g").unwrap().summary.title, "Original");
    }
    #[test]
    fn group_restore_respects_cover_category_selection() {
        let source = fixture();
        source.connection.execute("INSERT INTO collections(id,name,kind,cover_path) VALUES('c','Backup name','normal','backup.png')", []).unwrap();
        for (categories, name, cover) in [
            (vec!["groups".to_string()], "Backup name", "current.png"),
            (vec!["covers".to_string()], "Current name", "backup.png"),
            (
                vec!["groups".to_string(), "covers".to_string()],
                "Backup name",
                "backup.png",
            ),
        ] {
            let mut current = fixture();
            current.connection.execute("INSERT INTO collections(id,name,kind,cover_path) VALUES('c','Current name','normal','current.png')", []).unwrap();
            let data = source.export_application_data(&categories).unwrap();
            current
                .restore_application_data(&data, &categories)
                .unwrap();
            let actual: (String, String) = current
                .connection
                .query_row(
                    "SELECT name,cover_path FROM collections WHERE id='c'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(actual, (name.to_string(), cover.to_string()));
        }
    }
    #[test]
    fn full_restore_removes_post_backup_games_without_touching_recovery_state() {
        let source = fixture();
        let chosen = CATEGORIES.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        let data = source.export_application_data(&chosen).unwrap();
        let mut current = fixture();
        current
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('new','Added after backup')",
                [],
            )
            .unwrap();
        current
            .put_setting("backup.restore.pending", &"owned pending")
            .unwrap();
        current.restore_application_data(&data, &chosen).unwrap();
        assert_eq!(current.refresh_game_ids().unwrap(), vec!["g"]);
        assert_eq!(
            current
                .setting::<String>("backup.restore.pending")
                .unwrap()
                .as_deref(),
            Some("owned pending")
        );
    }
    #[test]
    fn legacy_retired_rows_are_ignored_without_affecting_other_backup_categories() {
        let source = fixture();
        let chosen = CATEGORIES.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        let mut data = source.export_application_data(&chosen).unwrap();
        assert!(!data.tables.contains_key("notes"));
        data.tables.insert(
            "notes".into(),
            vec![Row::from([
                ("id".into(), Value::String("legacy".into())),
                ("game_id".into(), Value::String("g".into())),
                ("content_markdown".into(), Value::String("retired".into())),
            ])],
        );
        assert!(!data.subset(&chosen).unwrap().tables.contains_key("notes"));
        let mut target = Database::in_memory().unwrap();
        target.restore_application_data(&data, &chosen).unwrap();
        assert_eq!(
            target.get_game("g").unwrap().summary.total_playtime_seconds,
            60
        );
        assert_eq!(
            target.get_game("g").unwrap().summary.tags[0].name,
            "Private tag"
        );
        assert!(!target
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='notes')",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap());
    }

    #[test]
    fn exported_assets_are_the_reference_closure_of_selected_records() {
        let database = Database::in_memory().unwrap();
        let cover = "a".repeat(64);
        let unrelated = "b".repeat(64);
        database
            .connection
            .execute(
                "INSERT INTO assets(sha256,managed_relative_path,size_bytes,media_type,availability)
                 VALUES(?1,'covers/cover.png',3,'image/png','available'),
                       (?2,'screenshots/private.png',3,'image/png','available')",
                rusqlite::params![cover, unrelated],
            )
            .unwrap();
        database
            .connection
            .execute(
                "INSERT INTO games(id,title,cover_path,cover_asset_sha256)
                 VALUES('game','Game','covers/cover.png',?1)",
                [&cover],
            )
            .unwrap();

        let data = database
            .export_application_data(&["covers".into()])
            .unwrap();
        let assets = data.tables.get("assets").unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0]["sha256"], cover);

        let mut restored = Database::in_memory().unwrap();
        restored
            .restore_application_data(&data, &["covers".into()])
            .unwrap();
        assert_eq!(
            restored
                .get_game("game")
                .unwrap()
                .summary
                .cover_url
                .as_deref(),
            Some("covers/cover.png")
        );
        assert_eq!(
            restored.get_game_cover_asset("game").unwrap().as_deref(),
            Some(cover.as_str())
        );
        assert_eq!(restored.list_assets().unwrap().len(), 1);
    }

    #[test]
    fn invalid_rows_roll_back_every_selected_category() {
        let mut current = fixture();
        let chosen = vec!["personal".into()];
        let mut data = current.export_application_data(&chosen).unwrap();
        data.tables.get_mut("game_tags").unwrap()[0]
            .insert("game_id".into(), Value::String("missing".into()));
        assert!(current.restore_application_data(&data, &chosen).is_err());
        assert_eq!(
            current
                .connection
                .query_row("SELECT count(*) FROM game_tags", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        data.tables.get_mut("game_tags").unwrap()[0]
            .insert("evil_column); DROP TABLE games;--".into(), Value::Null);
        assert!(current.restore_application_data(&data, &chosen).is_err());
        assert!(current.get_game("g").is_ok());
    }
    #[test]
    fn partial_legacy_personal_restore_keeps_omitted_authoritative_fields() {
        let source = fixture();
        let categories = vec!["personal".to_owned()];
        let mut data = source.export_application_data(&categories).unwrap();
        let row = &mut data.tables.get_mut("games").unwrap()[0];
        row.insert("status".into(), Value::String("completed".into()));
        row.remove("is_favorite");
        row.remove("is_hidden");
        let mut target = fixture();
        target
            .connection
            .execute("UPDATE games SET is_favorite=0,is_hidden=1", [])
            .unwrap();
        target.restore_application_data(&data, &categories).unwrap();
        let state = target.get_game("g").unwrap().summary;
        assert!(matches!(
            state.status,
            crate::domain::protocol::GameStatus::Completed
        ));
        assert!(state.favorite);
        assert!(!state.hidden);
    }
}
