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
use std::collections::BTreeMap;

pub type Row = BTreeMap<String, Value>;
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Data {
    pub tables: BTreeMap<String, Vec<Row>>,
    #[serde(default)]
    pub collection_covers: BTreeMap<String, Option<String>>,
}
pub const CATEGORIES: [&str; 9] = [
    "metadata",
    "covers",
    "playtime",
    "groups",
    "personal",
    "settings",
    "save_archives",
    "current_saves",
    "screenshots",
];
pub fn selected(categories: &[String], category: &str) -> bool {
    categories.iter().any(|c| c == category)
}
fn table_categories(table: &str) -> &[&str] {
    match table {
        "games" | "game_installations" => &[],
        "metadata_records" | "aliases" => &["metadata", "covers"],
        "play_sessions" => &["playtime"],
        "smart_filters" | "collections" | "collection_members" => &["groups"],
        "tags" | "game_tags" | "recommendation_preferences" => &["personal"],
        "save_profiles" => &["save_archives", "current_saves", "settings"],
        "save_snapshots" => &["save_archives"],
        "screenshots" => &["screenshots"],
        "settings" => &["metadata", "covers", "playtime", "settings"],
        _ => &["invalid"],
    }
}
const TABLES: [&str; 15] = [
    "games",
    "game_installations",
    "metadata_records",
    "aliases",
    "play_sessions",
    "smart_filters",
    "collections",
    "collection_members",
    "tags",
    "game_tags",
    "recommendation_preferences",
    "save_profiles",
    "save_snapshots",
    "screenshots",
    "settings",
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
        || key.starts_with("hikarifield.game.")
    {
        return Some("metadata");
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
        "backup.config",
    ]
    .contains(&key)
        || key.starts_with("launch.")
    {
        return Some("settings");
    }
    None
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
                || selected(categories, "covers") && k == "cover_path"
        });
    }
    if table == "game_installations" && !selected(categories, "settings") {
        row.retain(|k, _| {
            [
                "id",
                "game_id",
                "absolute_path",
                "folder_name",
                "source",
                "created_at",
                "updated_at",
            ]
            .contains(&k.as_str())
        });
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
        return row
            .get("key")
            .and_then(Value::as_str)
            .and_then(setting_category)
            .is_some_and(|c| selected(categories, c));
    }
    if table == "collections" && !selected(categories, "covers") {
        row.remove("cover_path");
    }
    true
}
fn rows(connection: &Connection, table: &str) -> Result<Vec<Row>> {
    let mut stmt = connection.prepare(&format!("SELECT * FROM {table}"))?;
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
impl Database {
    pub(crate) fn export_application_data(&self, categories: &[String]) -> Result<Data> {
        let mut data = Data::default();
        for table in TABLES {
            if allowed(table, categories) {
                let values = rows(&self.connection, table)?
                    .into_iter()
                    .filter_map(|mut r| keep_row(table, &mut r, categories).then_some(r))
                    .collect();
                data.tables.insert(table.into(), values);
            }
        }
        if selected(categories, "covers") {
            for r in rows(&self.connection, "collections")? {
                if let Some(id) = r["id"].as_str() {
                    data.collection_covers
                        .insert(id.into(), r["cover_path"].as_str().map(str::to_owned));
                }
            }
        }
        Ok(data)
    }
    pub(crate) fn restore_application_data(
        &mut self,
        data: &Data,
        categories: &[String],
    ) -> Result<()> {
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
                    || !row.get("id").is_some_and(Value::is_string)
                {
                    return Err(backend::invalid("备份字段超出所选范围。"));
                }
            }
        }
        if !selected(categories, "covers") && !data.collection_covers.is_empty() {
            return Err(backend::invalid("备份含未批准的分组封面。"));
        }
        let tx = self.connection.transaction()?;
        let retained_covers = if selected(categories, "groups") && !selected(categories, "covers") {
            rows(&tx, "collections")?
        } else {
            Vec::new()
        };
        // Current library exports omit legacy save categories, but still replace the library.
        let full = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .all(|c| selected(categories, c));
        for table in TABLES.into_iter().rev() {
            if ![
                "games",
                "game_installations",
                "save_profiles",
                "settings",
                "metadata_records",
                "aliases",
            ]
            .contains(&table)
                && allowed(table, categories)
                || full && ["games", "game_installations", "save_profiles"].contains(&table)
            {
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
        for table in TABLES {
            let Some(records) = data.tables.get(table) else {
                continue;
            };
            for row in records {
                let keys = row.keys().cloned().collect::<Vec<_>>();
                let values = row.values().map(sql_value).collect::<Result<Vec<_>>>()?;
                let placeholders = vec!["?"; keys.len()].join(",");
                let assignments = keys
                    .iter()
                    .filter(|k| {
                        k.as_str() != "id"
                            && !(table == "games"
                                && !selected(categories, "metadata")
                                && ["title", "created_at", "updated_at"].contains(&k.as_str()))
                    })
                    .map(|k| format!("{k}=excluded.{k}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let conflict = if assignments.is_empty()
                    || table == "game_installations" && !selected(categories, "settings")
                {
                    "DO NOTHING".into()
                } else {
                    format!("DO UPDATE SET {assignments}")
                };
                tx.execute(
                    &format!(
                        "INSERT INTO {table}({}) VALUES({placeholders}) ON CONFLICT(id) {conflict}",
                        keys.join(",")
                    ),
                    params_from_iter(values.iter()),
                )?;
            }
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
        if selected(categories, "metadata") {
            let game_ids = data
                .tables
                .get("games")
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect::<Vec<_>>();
            super::hikarifield::restore_hf_links(&tx, &game_ids)?;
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
        let mut stmt = self
            .connection
            .prepare("SELECT id FROM games WHERE NOT EXISTS(SELECT 1 FROM settings s WHERE s.key='metadata.locked.'||games.id AND s.value_json='true') ORDER BY created_at,id")?;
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
        tx.execute("INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",rusqlite::params![backend::id(),format!("metadata.priority.{game}"),serde_json::to_string(order).map_err(|_|backend::invalid("排序无效。"))?])?;
        if let Some(orders) =
            staged.setting::<serde_json::Value>(&format!("metadata.field_orders.{game}"))?
        {
            tx.execute("INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",rusqlite::params![backend::id(),format!("metadata.field_orders.{game}"),serde_json::to_string(&orders).map_err(|_|backend::invalid("字段顺序无效。"))?])?;
        }
        let key = format!("metadata.override_groups.{game}");
        if let Some(groups) = staged.setting::<Vec<String>>(&key)? {
            tx.execute("INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",rusqlite::params![backend::id(),key,serde_json::to_string(&groups).map_err(|_|backend::invalid("字段覆盖无效。"))?])?;
        } else {
            tx.execute("DELETE FROM settings WHERE key=?", [key])?;
        }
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
    pub fn subset(&self, categories: &[String]) -> Self {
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
        data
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
    fn hf_app() -> crate::backend::hikarifield::App {
        serde_json::from_value(serde_json::json!({
            "id": 7, "tag": "fixture", "name": "Original", "have": 1, "released": 1,
        }))
        .unwrap()
    }
    #[test]
    fn portable_restore_replaces_other_machine_and_keeps_hf_identity_and_playtime() {
        let mut source = fixture();
        let app = hf_app();
        assert!(!source.import_hf_app(10, &app, None).unwrap());
        source
            .connection
            .execute(
                "UPDATE games SET title='Custom title',status='completed' WHERE id='g'",
                [],
            )
            .unwrap();
        let categories = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let data = source.export_application_data(&categories).unwrap();
        assert!(serde_json::to_string(&data)
            .unwrap()
            .contains("hikarifield.game.g"));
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
        assert_eq!(target.connection.query_row("SELECT value_json FROM metadata_records WHERE game_id='g' AND provider='hikarifield' AND field_name='title'", [], |r| r.get::<_, String>(0)).unwrap(), "\"Original\"");
    }
    #[test]
    fn legacy_hf_backup_recovers_identity_from_metadata_without_title_matching() {
        let mut source = fixture();
        let app = hf_app();
        source.import_hf_app(10, &app, None).unwrap();
        source
            .connection
            .execute("UPDATE games SET title='Renamed beyond recognition'", [])
            .unwrap();
        let categories = crate::backend::application_backup::EXPORT_CATEGORIES
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>();
        let mut data = source.export_application_data(&categories).unwrap();
        data.tables
            .get_mut("settings")
            .unwrap()
            .retain(|r| !r["key"].as_str().unwrap().starts_with("hikarifield.game."));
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
    fn raw_database_import_marks_even_locked_hf_games_as_restored() {
        let mut source = fixture();
        source.import_hf_app(10, &hf_app(), None).unwrap();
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
            .execute("UPDATE games SET title='New manual name',is_favorite=0", [])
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
        assert!(!data.subset(&chosen).tables.contains_key("notes"));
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
}
