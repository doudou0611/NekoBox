use super::model::{
    canonical_external_identity, correction_record_id, custom_value_record_id, external_record_id,
    is_shared_setting_key, is_valid_cover_path, metadata_override_record_id, normalize_snapshot,
    ownership_record_id, portable_store_app, record_key, stable_record_id, value_fingerprint,
    RecordKind, Snapshot, SyncRecord, Version, VersionedValue, SNAPSHOT_SCHEMA_VERSION,
};
use crate::backend::{self, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default)]
pub(super) struct Projection {
    pub records: BTreeMap<String, PlainRecord>,
}

#[derive(Debug, Clone)]
pub(super) struct PlainRecord {
    pub kind: RecordKind,
    pub id: String,
    pub fields: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shadow {
    pub records: BTreeMap<String, ShadowRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShadowRecord {
    pub deleted: bool,
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredState {
    pub schema_version: u32,
    pub scope: String,
    pub device_id: String,
    pub snapshot: Snapshot,
    pub shadow: Shadow,
    pub clock: u64,
}

impl StoredState {
    pub(super) fn empty(scope: &str, device_id: &str, device_name: &str) -> Result<Self> {
        Ok(Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            scope: scope.to_owned(),
            device_id: device_id.to_owned(),
            snapshot: Snapshot::empty(device_id, device_name),
            shadow: Shadow::default(),
            clock: 0,
        })
    }

    pub(super) fn next_version(&mut self) -> Result<Version> {
        if self.clock >= u64::MAX - 1 {
            return Err(backend::invalid("云同步逻辑时钟已达到上限。"));
        }
        self.clock += 1;
        Ok(Version::new(self.clock, &self.device_id))
    }

    pub(super) fn observe(&mut self, counter: u64) {
        self.clock = self.clock.max(counter);
    }
}

pub(super) fn validate_scope(scope: &str) -> Result<()> {
    if scope.len() != 64
        || !scope
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(backend::invalid("云同步配置标识必须是 SHA-256。"));
    }
    Ok(())
}

pub(super) fn state_key(scope: &str) -> String {
    format!("cloud_sync.v3.{scope}.state")
}

fn legacy_state_keys(scope: &str) -> [String; 2] {
    [
        format!("cloud_sync.v2.{scope}.state"),
        format!("cloud_sync.v1.{scope}.state"),
    ]
}

pub(super) fn load_state(
    tx: &Transaction<'_>,
    scope: &str,
    device_id: &str,
    device_name: &str,
) -> Result<StoredState> {
    let mut raw: Option<String> = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [state_key(scope)],
            |row| row.get(0),
        )
        .optional()?;
    if raw.is_none() {
        for key in legacy_state_keys(scope) {
            raw = tx
                .query_row(
                    "SELECT value_json FROM settings WHERE key=?",
                    [key],
                    |row| row.get(0),
                )
                .optional()?;
            if raw.is_some() {
                break;
            }
        }
    }
    let Some(raw) = raw else {
        return StoredState::empty(scope, device_id, device_name);
    };
    let mut state: StoredState =
        serde_json::from_str(&raw).map_err(|_| backend::invalid("云同步本地状态损坏。"))?;
    if !(1..=SNAPSHOT_SCHEMA_VERSION).contains(&state.schema_version)
        || state.scope != scope
        || state.device_id != device_id
    {
        return StoredState::empty(scope, device_id, device_name);
    }
    state.snapshot = normalize_snapshot(state.snapshot)?;
    state.observe(state.snapshot.max_counter());
    state.schema_version = SNAPSHOT_SCHEMA_VERSION;
    state.snapshot.schema_version = SNAPSHOT_SCHEMA_VERSION;
    state.snapshot.device_id = device_id.to_owned();
    state.snapshot.device_name = device_name.to_owned();
    Ok(state)
}

pub(super) fn save_state(tx: &Transaction<'_>, state: &StoredState) -> Result<()> {
    let raw =
        serde_json::to_string(state).map_err(|_| backend::invalid("云同步本地状态无法编码。"))?;
    tx.execute(
        "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3)
         ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json,
         updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        params![backend::id(), state_key(&state.scope), raw],
    )?;
    for key in legacy_state_keys(&state.scope) {
        tx.execute("DELETE FROM settings WHERE key=?", [key])?;
    }
    Ok(())
}

pub(super) fn capture(tx: &Transaction<'_>) -> Result<Projection> {
    let mut projection = Projection::default();
    let mut tag_cloud_by_local = BTreeMap::new();
    let mut custom_field_types = BTreeMap::new();

    {
        let mut stmt = tx.prepare(
            "SELECT id,title,title_zh,title_ja,title_en,description,developer,
                    release_date,cover_path,created_at
             FROM games ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let mut fields = BTreeMap::new();
            fields.insert("title".into(), Value::String(row.get(1)?));
            for (index, field) in [
                "title_zh",
                "title_ja",
                "title_en",
                "description",
                "developer",
                "release_date",
            ]
            .into_iter()
            .enumerate()
            {
                fields.insert(
                    field.into(),
                    row.get::<_, Option<String>>(index + 2)?
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                );
            }
            let cover = row.get::<_, Option<String>>(8)?;
            fields.insert(
                "cover_path".into(),
                cover
                    .filter(|path| is_valid_cover_path(path))
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            );
            fields.insert("created_at".into(), Value::String(row.get(9)?));
            Ok((id, fields))
        })?;
        for row in rows {
            let (id, fields) = row?;
            insert_plain(&mut projection, RecordKind::Game, id.clone(), fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT g.id,COALESCE(s.status,'not_started'),
                    COALESCE(s.is_favorite,0),
                    COALESCE(s.is_hidden,0),
                    s.user_rating,
                    COALESCE(s.updated_at,g.updated_at)
             FROM games g
             LEFT JOIN game_player_state s ON s.game_id=g.id
             ORDER BY g.id",
        )?;
        let rows = stmt.query_map([], |row| {
            let rating = row
                .get::<_, Option<f64>>(4)?
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .unwrap_or(Value::Null);
            Ok((
                row.get::<_, String>(0)?,
                BTreeMap::from([
                    ("game_id".into(), Value::String(row.get(0)?)),
                    ("status".into(), Value::String(row.get(1)?)),
                    (
                        "is_favorite".into(),
                        Value::Bool(row.get::<_, i64>(2)? != 0),
                    ),
                    ("is_hidden".into(), Value::Bool(row.get::<_, i64>(3)? != 0)),
                    ("user_rating".into(), rating),
                    ("updated_at".into(), Value::String(row.get(5)?)),
                ]),
            ))
        })?;
        for row in rows {
            let (id, fields) = row?;
            insert_plain(&mut projection, RecordKind::GamePlayerState, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,provider,remote_id,field_name,value_json,source_url,
                    is_user_edited,fetched_at
             FROM metadata_records
             WHERE provider<>'manual'
             ORDER BY game_id,provider,field_name",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)? != 0,
                row.get::<_, String>(7)?,
            ))
        })?;
        for row in rows {
            let (game_id, provider, remote_id, field_name, raw_value, source_url, edited, fetched) =
                row?;
            if !shared_metadata_field(&field_name) {
                continue;
            }
            let Ok(value_json) = serde_json::from_str::<Value>(&raw_value) else {
                continue;
            };
            if field_name == "cover_path" && !value_json.as_str().is_some_and(is_valid_cover_path) {
                continue;
            }
            let id = stable_record_id(&["metadata", &game_id, &provider, &field_name]);
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("provider".into(), Value::String(provider)),
                (
                    "remote_id".into(),
                    remote_id.map(Value::String).unwrap_or(Value::Null),
                ),
                ("field_name".into(), Value::String(field_name)),
                ("value_json".into(), value_json),
                (
                    "source_url".into(),
                    source_url.map(Value::String).unwrap_or(Value::Null),
                ),
                ("is_user_edited".into(), Value::Bool(edited)),
                ("fetched_at".into(), Value::String(fetched)),
            ]);
            insert_plain(&mut projection, RecordKind::Metadata, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,provider,entity_type,external_id,binding_status,origin,
                    source_url,created_at,updated_at
             FROM game_external_ids
             ORDER BY game_id,provider,entity_type,external_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;
        for row in rows {
            let (
                game_id,
                raw_provider,
                raw_entity_type,
                raw_external_id,
                status,
                origin,
                source_url,
                created_at,
                updated_at,
            ) = row?;
            let (provider, entity_type, external_id) =
                canonical_external_identity(&raw_provider, &raw_entity_type, &raw_external_id);
            let id = external_record_id(&game_id, &provider, &entity_type, &external_id)?;
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("provider".into(), Value::String(provider)),
                ("entity_type".into(), Value::String(entity_type)),
                ("external_id".into(), Value::String(external_id)),
                ("binding_status".into(), Value::String(status)),
                ("origin".into(), Value::String(origin)),
                (
                    "source_url".into(),
                    source_url.map(Value::String).unwrap_or(Value::Null),
                ),
                ("created_at".into(), Value::String(created_at)),
                ("updated_at".into(), Value::String(updated_at)),
            ]);
            insert_plain(&mut projection, RecordKind::GameExternalId, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,external_id_id,provider,store_app_id,account_id,
                    owner_order,ownership_status,app_json,metadata_restored,
                    last_synced_at,created_at,updated_at
             FROM game_store_ownerships
             ORDER BY game_id,provider,store_app_id,account_id,owner_order",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, i64>(8)? != 0,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
            ))
        })?;
        for row in rows {
            let (
                game_id,
                external_id_id,
                provider,
                store_app_id,
                account_id,
                owner_order,
                ownership_status,
                raw_app,
                metadata_restored,
                last_synced_at,
                created_at,
                updated_at,
            ) = row?;
            let app_json = serde_json::from_str::<Value>(&raw_app)
                .map_err(|_| backend::invalid("云同步商店应用信息无法读取。"))?;
            let app_json = portable_store_app(app_json);
            let id =
                ownership_record_id(&game_id, &provider, account_id.as_deref(), &store_app_id)?;
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("external_id_id".into(), Value::String(external_id_id)),
                ("provider".into(), Value::String(provider)),
                ("store_app_id".into(), Value::String(store_app_id)),
                (
                    "account_id".into(),
                    account_id.map(Value::String).unwrap_or(Value::Null),
                ),
                ("owner_order".into(), Value::from(owner_order)),
                ("ownership_status".into(), Value::String(ownership_status)),
                ("app_json".into(), app_json),
                ("metadata_restored".into(), Value::Bool(metadata_restored)),
                ("last_synced_at".into(), Value::String(last_synced_at)),
                ("created_at".into(), Value::String(created_at)),
                ("updated_at".into(), Value::String(updated_at)),
            ]);
            insert_plain(&mut projection, RecordKind::GameStoreOwnership, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,field_name,value_json,updated_at
             FROM metadata_overrides ORDER BY game_id,field_name",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (game_id, field_name, raw_value, updated_at) = row?;
            let value_json = serde_json::from_str::<Value>(&raw_value)
                .map_err(|_| backend::invalid("云同步资料覆盖值无法读取。"))?;
            let id = metadata_override_record_id(&game_id, &field_name);
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("field_name".into(), Value::String(field_name)),
                ("value_json".into(), value_json),
                ("updated_at".into(), Value::String(updated_at)),
            ]);
            insert_plain(&mut projection, RecordKind::MetadataOverride, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,is_locked,source_priority_json,field_orders_json,
                    override_groups_json,generated_title,updated_at
             FROM game_metadata_policies ORDER BY game_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)? != 0,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)? != 0,
                row.get::<_, String>(6)?,
            ))
        })?;
        for row in rows {
            let (
                game_id,
                is_locked,
                raw_priority,
                raw_field_orders,
                raw_override_groups,
                generated_title,
                updated_at,
            ) = row?;
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id.clone())),
                ("is_locked".into(), Value::Bool(is_locked)),
                (
                    "source_priority".into(),
                    serde_json::from_str::<Value>(&raw_priority)
                        .map_err(|_| backend::invalid("云同步资料源顺序无法读取。"))?,
                ),
                (
                    "field_orders".into(),
                    serde_json::from_str::<Value>(&raw_field_orders)
                        .map_err(|_| backend::invalid("云同步资料字段顺序无法读取。"))?,
                ),
                (
                    "override_groups".into(),
                    serde_json::from_str::<Value>(&raw_override_groups)
                        .map_err(|_| backend::invalid("云同步资料字段组无法读取。"))?,
                ),
                ("generated_title".into(), Value::Bool(generated_title)),
                ("updated_at".into(), Value::String(updated_at)),
            ]);
            insert_plain(&mut projection, RecordKind::MetadataPolicy, game_id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,alias,language,provider,created_at FROM aliases
             ORDER BY game_id,language,alias",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (game_id, alias, language, provider, created_at) = row?;
            let id = stable_record_id(&["alias", &game_id, &language, &alias]);
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("alias".into(), Value::String(alias)),
                ("language".into(), Value::String(language)),
                ("provider".into(), Value::String(provider)),
                ("created_at".into(), Value::String(created_at)),
            ]);
            insert_plain(&mut projection, RecordKind::Alias, id, fields);
        }
    }

    {
        let mut stmt =
            tx.prepare("SELECT id,name,color,created_at FROM tags ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (local_id, name, color, created_at) = row?;
            let id = stable_record_id(&["tag", &name.to_lowercase()]);
            tag_cloud_by_local.insert(local_id, id.clone());
            let fields = BTreeMap::from([
                ("name".into(), Value::String(name)),
                (
                    "color".into(),
                    color.map(Value::String).unwrap_or(Value::Null),
                ),
                ("created_at".into(), Value::String(created_at)),
            ]);
            insert_plain(&mut projection, RecordKind::Tag, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,tag_id,created_at FROM game_tags
             ORDER BY game_id,tag_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (game_id, local_tag_id, created_at) = row?;
            let tag_id = tag_cloud_by_local
                .get(&local_tag_id)
                .cloned()
                .ok_or_else(|| backend::invalid("云同步标签关系引用无效。"))?;
            let id = stable_record_id(&["game_tag", &game_id, &tag_id]);
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("tag_id".into(), Value::String(tag_id)),
                ("created_at".into(), Value::String(created_at)),
            ]);
            insert_plain(&mut projection, RecordKind::GameTag, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT id,name,query_json,created_at
                 FROM smart_filters ORDER BY created_at,id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (id, name, raw_query, created_at) = row?;
            let mut query: crate::domain::models::GameQuery = serde_json::from_str(&raw_query)
                .map_err(|_| backend::invalid("云同步智能筛选查询无效。"))?;
            query.tag_ids = query
                .tag_ids
                .into_iter()
                .map(|local_tag_id| {
                    tag_cloud_by_local
                        .get(&local_tag_id)
                        .cloned()
                        .ok_or_else(|| backend::invalid("云同步智能筛选引用了不存在的标签。"))
                })
                .collect::<Result<Vec<_>>>()?;
            let query_json = serde_json::to_value(query)
                .map_err(|_| backend::invalid("云同步智能筛选查询无法编码。"))?;
            let fields = BTreeMap::from([
                ("name".into(), Value::String(name)),
                ("query_json".into(), query_json),
                ("created_at".into(), Value::String(created_at)),
            ]);
            insert_plain(&mut projection, RecordKind::SmartFilter, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT id,name,kind,smart_filter_id,icon,color,cover_path,
                    sort_order,is_hidden,created_at
             FROM collections ORDER BY sort_order,created_at,id",
        )?;
        let rows = stmt.query_map([], |row| {
            let cover = row.get::<_, Option<String>>(6)?;
            let fields = BTreeMap::from([
                ("name".into(), Value::String(row.get(1)?)),
                ("kind".into(), Value::String(row.get(2)?)),
                (
                    "smart_filter_id".into(),
                    row.get::<_, Option<String>>(3)?
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                (
                    "icon".into(),
                    row.get::<_, Option<String>>(4)?
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                (
                    "color".into(),
                    row.get::<_, Option<String>>(5)?
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                (
                    "cover_path".into(),
                    cover
                        .filter(|path| is_valid_cover_path(path))
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                ),
                ("sort_order".into(), Value::from(row.get::<_, i64>(7)?)),
                ("is_hidden".into(), Value::Bool(row.get::<_, i64>(8)? != 0)),
                ("created_at".into(), Value::String(row.get(9)?)),
            ]);
            Ok((row.get::<_, String>(0)?, fields))
        })?;
        for row in rows {
            let (id, fields) = row?;
            insert_plain(&mut projection, RecordKind::Collection, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT collection_id,game_id,position,created_at FROM collection_members
             ORDER BY collection_id,position,game_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (collection_id, game_id, position, created_at) = row?;
            let id = stable_record_id(&["collection_member", &collection_id, &game_id]);
            let fields = BTreeMap::from([
                ("collection_id".into(), Value::String(collection_id)),
                ("game_id".into(), Value::String(game_id)),
                ("position".into(), Value::from(position)),
                ("created_at".into(), Value::String(created_at)),
            ]);
            insert_plain(&mut projection, RecordKind::CollectionMember, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT id,game_id,started_at,ended_at,duration_seconds,origin_kind,
                    origin_device_id,created_at,updated_at
             FROM play_sessions
             WHERE ended_at IS NOT NULL AND coalesce(end_reason,'')!='launch_failed'
             ORDER BY started_at,id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                BTreeMap::from([
                    ("game_id".into(), Value::String(row.get(1)?)),
                    ("started_at".into(), Value::String(row.get(2)?)),
                    (
                        "ended_at".into(),
                        row.get::<_, Option<String>>(3)?
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "duration_seconds".into(),
                        Value::from(row.get::<_, i64>(4)?),
                    ),
                    ("origin_kind".into(), Value::String(row.get(5)?)),
                    (
                        "origin_device_id".into(),
                        row.get::<_, Option<String>>(6)?
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    ),
                    ("created_at".into(), Value::String(row.get(7)?)),
                    ("updated_at".into(), Value::String(row.get(8)?)),
                ]),
            ))
        })?;
        for row in rows {
            let (id, fields) = row?;
            insert_plain(&mut projection, RecordKind::PlaySession, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT session_id,sequence,previous_seconds,duration_seconds,reason,corrected_at
             FROM play_session_corrections ORDER BY session_id,sequence",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        for row in rows {
            let (session_id, sequence, previous, duration, reason, corrected_at) = row?;
            let sequence = u64::try_from(sequence)
                .map_err(|_| backend::invalid("云同步游玩修正序号无效。"))?;
            let id = correction_record_id(&session_id, sequence);
            let fields = BTreeMap::from([
                ("session_id".into(), Value::String(session_id)),
                ("sequence".into(), Value::from(sequence)),
                ("previous_seconds".into(), Value::from(previous)),
                ("duration_seconds".into(), Value::from(duration)),
                ("reason".into(), Value::String(reason)),
                ("corrected_at".into(), Value::String(corrected_at)),
            ]);
            insert_plain(
                &mut projection,
                RecordKind::PlaySessionCorrection,
                id,
                fields,
            );
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT id,key,name,value_type,options_json,sort_order,created_at,updated_at
             FROM custom_field_definitions ORDER BY sort_order,id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        for row in rows {
            let (id, key, name, value_type, raw_options, sort_order, created_at, updated_at) = row?;
            let value_type = serde_json::from_value::<
                crate::database::custom_fields::CustomFieldType,
            >(Value::String(value_type))
            .map_err(|_| backend::invalid("云同步自定义字段类型无效。"))?;
            let options = serde_json::from_str::<
                Vec<crate::database::custom_fields::CustomFieldOption>,
            >(&raw_options)
            .map_err(|_| backend::invalid("云同步自定义字段选项无效。"))?;
            let options_json = serde_json::to_value(&options)
                .map_err(|_| backend::invalid("云同步自定义字段选项无法编码。"))?;
            custom_field_types.insert(id.clone(), (value_type, options.clone()));
            let fields = BTreeMap::from([
                ("key".into(), Value::String(key)),
                ("name".into(), Value::String(name)),
                (
                    "value_type".into(),
                    Value::String(value_type.as_str().into()),
                ),
                ("options".into(), options_json),
                ("sort_order".into(), Value::from(sort_order)),
                ("created_at".into(), Value::String(created_at)),
                ("updated_at".into(), Value::String(updated_at)),
            ]);
            insert_plain(
                &mut projection,
                RecordKind::CustomFieldDefinition,
                id,
                fields,
            );
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT game_id,definition_id,value_json,created_at,updated_at
             FROM game_custom_field_values ORDER BY game_id,definition_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (game_id, definition_id, raw_value, created_at, updated_at) = row?;
            let (value_type, options) = custom_field_types
                .get(&definition_id)
                .ok_or_else(|| backend::invalid("云同步自定义字段值引用了不存在的定义。"))?;
            let stored = serde_json::from_str::<Value>(&raw_value)
                .map_err(|_| backend::invalid("云同步自定义字段值无法读取。"))?;
            let value =
                crate::database::custom_fields::normalize_value(*value_type, options, stored)
                    .map_err(|_| backend::invalid("云同步自定义字段值无效。"))?;
            let id = custom_value_record_id(&game_id, &definition_id);
            let fields = BTreeMap::from([
                ("game_id".into(), Value::String(game_id)),
                ("definition_id".into(), Value::String(definition_id)),
                ("value".into(), value),
                ("created_at".into(), Value::String(created_at)),
                ("updated_at".into(), Value::String(updated_at)),
            ]);
            insert_plain(&mut projection, RecordKind::CustomFieldValue, id, fields);
        }
    }

    {
        let mut stmt = tx.prepare("SELECT key,value_json FROM settings ORDER BY key")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (key, raw_value) = row?;
            if !is_shared_setting_key(&key) {
                continue;
            }
            let Ok(value_json) = serde_json::from_str::<Value>(&raw_value) else {
                continue;
            };
            let id = stable_record_id(&["setting", &key]);
            let fields = BTreeMap::from([
                ("key".into(), Value::String(key)),
                ("value_json".into(), value_json),
            ]);
            insert_plain(&mut projection, RecordKind::Setting, id, fields);
        }
    }

    super::preferences::capture(tx, &mut projection)?;
    projection.records.retain(|_, record| {
        if !record.fields.contains_key("game_id") {
            return true;
        }
        let game_id = record.fields["game_id"].as_str().unwrap_or_default();
        !game_id.is_empty()
    });
    Ok(projection)
}

pub(super) fn apply_local_changes(state: &mut StoredState, current: &Projection) -> Result<()> {
    state.snapshot.device_name = state.snapshot.device_name.trim().to_owned();
    for (key, current_record) in &current.records {
        if state
            .snapshot
            .records
            .get(key)
            .is_some_and(|record| record.tombstone.is_some())
        {
            continue;
        }
        let old_shadow = state.shadow.records.get(key).cloned();
        let needs_new_record = old_shadow.as_ref().is_none_or(|shadow| shadow.deleted);
        let mut changes = Vec::new();
        for (field, value) in &current_record.fields {
            let fingerprint = value_fingerprint(value)?;
            let changed = needs_new_record
                || old_shadow
                    .as_ref()
                    .and_then(|shadow| shadow.fields.get(field))
                    .is_none_or(|previous| previous != &fingerprint)
                || !state
                    .snapshot
                    .records
                    .get(key)
                    .is_some_and(|record| record.fields.contains_key(field));
            if changed {
                changes.push((field.clone(), value.clone(), state.next_version()?));
            }
        }
        let target = state
            .snapshot
            .records
            .entry(key.clone())
            .or_insert_with(|| SyncRecord::new(current_record.kind, current_record.id.clone()));
        if target.kind != current_record.kind || target.id != current_record.id {
            return Err(backend::invalid("云同步本地记录标识冲突。"));
        }
        for (field, value, version) in changes {
            target
                .fields
                .insert(field, VersionedValue { version, value });
        }
        if needs_new_record {
            target.tombstone = None;
        }
    }
    let deleted_keys = state
        .shadow
        .records
        .iter()
        .filter(|(key, shadow)| !shadow.deleted && !current.records.contains_key(*key))
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    let mut deleted = Vec::with_capacity(deleted_keys.len());
    for key in deleted_keys {
        deleted.push((key, state.next_version()?));
    }
    for (key, version) in deleted {
        if let Some(record) = state.snapshot.records.get_mut(&key) {
            record.tombstone = Some(version);
        }
    }
    state.shadow = shadow_from_projection(current);
    state.observe(state.snapshot.max_counter());
    Ok(())
}

pub(super) fn shadow_from_projection(projection: &Projection) -> Shadow {
    Shadow {
        records: projection
            .records
            .iter()
            .map(|(key, record)| {
                (
                    key.clone(),
                    ShadowRecord {
                        deleted: false,
                        fields: record
                            .fields
                            .iter()
                            .filter_map(|(field, value)| {
                                value_fingerprint(value)
                                    .ok()
                                    .map(|digest| (field.clone(), digest))
                            })
                            .collect(),
                    },
                )
            })
            .collect(),
    }
}

pub(super) fn apply_snapshot(
    tx: &Transaction<'_>,
    snapshot: &Snapshot,
    current: &Projection,
) -> Result<()> {
    snapshot.validate()?;
    let active = active_records(snapshot);
    validate_references(&active)?;

    for game_id in open_game_ids(tx)? {
        if !active.contains_key(&record_key(RecordKind::Game, &game_id)) {
            return Err(backend::ServiceError(
                crate::domain::protocol::ErrorCode::Conflict,
                "云同步删除作品时会移除正在运行的会话，已延后整轮合并。",
            ));
        }
    }

    delete_absent(tx, snapshot, &current.records, &active)?;

    for kind in [
        RecordKind::Setting,
        RecordKind::CustomFieldDefinition,
        RecordKind::Tag,
        RecordKind::Game,
        RecordKind::GamePlayerState,
        RecordKind::GameExternalId,
        RecordKind::Metadata,
        RecordKind::MetadataOverride,
        RecordKind::MetadataPolicy,
        RecordKind::GameStoreOwnership,
        RecordKind::Alias,
        RecordKind::SmartFilter,
        RecordKind::Collection,
        RecordKind::GameTag,
        RecordKind::CollectionMember,
        RecordKind::PlaySession,
        RecordKind::PlaySessionCorrection,
        RecordKind::CustomFieldValue,
    ] {
        for record in active.values() {
            if record.kind == kind {
                apply_record(tx, snapshot, record)?;
            }
        }
    }
    rebuild_game_projections(tx, &active)?;
    Ok(())
}

fn active_records(snapshot: &Snapshot) -> BTreeMap<String, SyncRecord> {
    snapshot
        .records
        .iter()
        .filter(|(_, record)| !record.is_deleted())
        .map(|(key, record)| (key.clone(), record.clone()))
        .collect()
}

fn validate_references(active: &BTreeMap<String, SyncRecord>) -> Result<()> {
    let game_ids = active
        .values()
        .filter(|record| record.kind == RecordKind::Game)
        .map(|record| record.id.as_str())
        .collect::<BTreeSet<_>>();
    for record in active.values() {
        let referenced_game = match record.kind {
            RecordKind::GamePlayerState
            | RecordKind::GameExternalId
            | RecordKind::GameStoreOwnership
            | RecordKind::Metadata
            | RecordKind::MetadataOverride
            | RecordKind::MetadataPolicy
            | RecordKind::Alias
            | RecordKind::GameTag
            | RecordKind::CollectionMember
            | RecordKind::PlaySession
            | RecordKind::CustomFieldValue => record.value("game_id").and_then(Value::as_str),
            _ => None,
        };
        if let Some(game_id) = referenced_game {
            if !game_ids.contains(game_id) {
                return Err(backend::invalid("云同步记录引用了不存在或已删除的作品。"));
            }
        }
        if record.kind == RecordKind::CollectionMember {
            let Some(collection_id) = record.value("collection_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步分组关系无效。"));
            };
            if !active.contains_key(&record_key(RecordKind::Collection, collection_id)) {
                return Err(backend::invalid("云同步分组关系引用了已删除分组。"));
            }
        }
        if record.kind == RecordKind::GameTag {
            let Some(tag_id) = record.value("tag_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步标签关系无效。"));
            };
            if !active.contains_key(&record_key(RecordKind::Tag, tag_id)) {
                return Err(backend::invalid("云同步标签关系引用了已删除标签。"));
            }
        }
        if record.kind == RecordKind::Collection {
            if let Some(filter_id) = record.value("smart_filter_id").and_then(Value::as_str) {
                if !active.contains_key(&record_key(RecordKind::SmartFilter, filter_id)) {
                    return Err(backend::invalid("云同步智能分组引用了已删除筛选。"));
                }
            }
        }
        if record.kind == RecordKind::SmartFilter {
            let query: crate::domain::models::GameQuery = serde_json::from_value(
                record
                    .value("query_json")
                    .cloned()
                    .ok_or_else(|| backend::invalid("云同步智能筛选查询缺失。"))?,
            )
            .map_err(|_| backend::invalid("云同步智能筛选查询无效。"))?;
            if query
                .tag_ids
                .iter()
                .any(|tag_id| !active.contains_key(&record_key(RecordKind::Tag, tag_id)))
            {
                return Err(backend::invalid("云同步智能筛选引用了已删除标签。"));
            }
        }
        if record.kind == RecordKind::GamePlayerState {
            let Some(game_id) = record.value("game_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步个人状态缺少作品。"));
            };
            if record.id != game_id {
                return Err(backend::invalid("云同步个人状态标识与作品不一致。"));
            }
        }
        if record.kind == RecordKind::MetadataPolicy {
            let Some(game_id) = record.value("game_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步资料策略缺少作品。"));
            };
            if record.id != game_id {
                return Err(backend::invalid("云同步资料策略标识与作品不一致。"));
            }
        }
        if record.kind == RecordKind::GameStoreOwnership {
            let Some(external_id) = record.value("external_id_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步商店拥有关系缺少外部标识。"));
            };
            let Some(game_id) = record.value("game_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步商店拥有关系缺少作品。"));
            };
            let Some(provider) = record.value("provider").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步商店拥有关系缺少来源。"));
            };
            let Some(store_app_id) = record.value("store_app_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步商店拥有关系缺少应用。"));
            };
            let external = active
                .get(&record_key(RecordKind::GameExternalId, external_id))
                .ok_or_else(|| backend::invalid("云同步商店拥有关系引用了已删除来源。"))?;
            if external.value("game_id").and_then(Value::as_str) != Some(game_id)
                || external.value("provider").and_then(Value::as_str) != Some(provider)
                || external.value("external_id").and_then(Value::as_str) != Some(store_app_id)
            {
                return Err(backend::invalid("云同步商店拥有关系与外部标识不一致。"));
            }
        }
        if record.kind == RecordKind::PlaySessionCorrection {
            let Some(session_id) = record.value("session_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步游玩修正缺少会话。"));
            };
            if !active.contains_key(&record_key(RecordKind::PlaySession, session_id)) {
                return Err(backend::invalid("云同步游玩修正引用了已删除会话。"));
            }
        }
        if record.kind == RecordKind::CustomFieldValue {
            let Some(definition_id) = record.value("definition_id").and_then(Value::as_str) else {
                return Err(backend::invalid("云同步自定义字段值缺少定义。"));
            };
            if !active.contains_key(&record_key(
                RecordKind::CustomFieldDefinition,
                definition_id,
            )) {
                return Err(backend::invalid("云同步自定义字段值引用了已删除定义。"));
            }
        }
    }
    Ok(())
}

fn open_game_ids(tx: &Transaction<'_>) -> Result<BTreeSet<String>> {
    let mut stmt =
        tx.prepare("SELECT DISTINCT game_id FROM play_sessions WHERE ended_at IS NULL")?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    Ok(rows)
}

fn rebuild_game_projections(
    tx: &Transaction<'_>,
    active: &BTreeMap<String, SyncRecord>,
) -> Result<()> {
    const COLUMNS: [&str; 7] = [
        "title_zh",
        "title_ja",
        "title_en",
        "developer",
        "release_date",
        "description",
        "cover_path",
    ];
    let language = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [crate::backend::app_settings::KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .and_then(|raw| serde_json::from_str::<crate::backend::app_settings::Settings>(&raw).ok())
        .unwrap_or_default()
        .primary_title_language;
    for record in active
        .values()
        .filter(|record| record.kind == RecordKind::Game)
    {
        let game_id = record.id.as_str();
        let legacy_cover = record
            .value("cover_path")
            .and_then(Value::as_str)
            .filter(|path| path.starts_with("covers/"));
        let projection = crate::database::metadata::sourced(tx, game_id, legacy_cover)?;
        for column in COLUMNS {
            tx.execute(
                &format!("UPDATE games SET {column}=?1 WHERE id=?2"),
                params![
                    projection.get(column).cloned().unwrap_or_else(|| record
                        .value(column)
                        .and_then(Value::as_str)
                        .map(str::to_owned)),
                    game_id
                ],
            )?;
        }
        if !["title_ja", "title_zh", "title_en"]
            .iter()
            .any(|field| projection.contains_key(*field))
            && !crate::database::metadata::manual_title(tx, game_id)?
        {
            continue;
        }
        let title = crate::database::metadata::projected_title(tx, game_id, language)?;
        tx.execute(
            "UPDATE games SET title=?1 WHERE id=?2 AND title<>?1",
            params![title, game_id],
        )?;
    }
    Ok(())
}

fn delete_absent(
    tx: &Transaction<'_>,
    snapshot: &Snapshot,
    current: &BTreeMap<String, PlainRecord>,
    active: &BTreeMap<String, SyncRecord>,
) -> Result<()> {
    for kind in [
        RecordKind::Setting,
        RecordKind::PlaySessionCorrection,
        RecordKind::CustomFieldValue,
        RecordKind::GameStoreOwnership,
        RecordKind::MetadataOverride,
        RecordKind::MetadataPolicy,
        RecordKind::GamePlayerState,
        RecordKind::PlaySession,
        RecordKind::CollectionMember,
        RecordKind::GameTag,
        RecordKind::Metadata,
        RecordKind::Alias,
        RecordKind::Collection,
        RecordKind::SmartFilter,
        RecordKind::GameExternalId,
        RecordKind::CustomFieldDefinition,
        RecordKind::Tag,
        RecordKind::Game,
    ] {
        for (key, record) in current {
            if record.kind != kind || active.contains_key(key) {
                continue;
            }
            match record.kind {
                RecordKind::Setting => {
                    if let Some(setting_key) = record.fields.get("key").and_then(Value::as_str) {
                        tx.execute("DELETE FROM settings WHERE key=?", [setting_key])?;
                    }
                }
                RecordKind::PlaySession => {
                    tx.execute("DELETE FROM play_sessions WHERE id=?", [&record.id])?;
                }
                RecordKind::PlaySessionCorrection => {
                    tx.execute(
                        "DELETE FROM play_session_corrections
                         WHERE session_id=?1 AND sequence=?2",
                        params![
                            required_str(&record.fields, "session_id")?,
                            required_u64(&record.fields, "sequence")? as i64
                        ],
                    )?;
                }
                RecordKind::CustomFieldValue => {
                    tx.execute(
                        "DELETE FROM game_custom_field_values
                         WHERE game_id=?1 AND definition_id=?2",
                        params![
                            required_str(&record.fields, "game_id")?,
                            required_str(&record.fields, "definition_id")?
                        ],
                    )?;
                }
                RecordKind::GameStoreOwnership => {
                    tx.execute("DELETE FROM game_store_ownerships WHERE id=?", [&record.id])?;
                }
                RecordKind::MetadataOverride => {
                    tx.execute(
                        "DELETE FROM metadata_overrides
                         WHERE game_id=?1 AND field_name=?2",
                        params![
                            required_str(&record.fields, "game_id")?,
                            required_str(&record.fields, "field_name")?
                        ],
                    )?;
                }
                RecordKind::MetadataPolicy => {
                    tx.execute(
                        "DELETE FROM game_metadata_policies WHERE game_id=?",
                        [&record.id],
                    )?;
                }
                RecordKind::GamePlayerState => {
                    tx.execute(
                        "DELETE FROM game_player_state WHERE game_id=?",
                        [&record.id],
                    )?;
                }
                RecordKind::CollectionMember => {
                    let collection_id = required_str(&record.fields, "collection_id")?;
                    let game_id = required_str(&record.fields, "game_id")?;
                    tx.execute(
                        "DELETE FROM collection_members WHERE collection_id=?1 AND game_id=?2",
                        params![collection_id, game_id],
                    )?;
                }
                RecordKind::GameTag => {
                    let game_id = required_str(&record.fields, "game_id")?;
                    let tag_id = required_str(&record.fields, "tag_id")?;
                    if let Some(tag) = lookup_record(snapshot, RecordKind::Tag, tag_id) {
                        if let Some(name) = tag.value("name").and_then(Value::as_str) {
                            tx.execute(
                                "DELETE FROM game_tags WHERE game_id=?1 AND tag_id IN
                             (SELECT id FROM tags WHERE name=?2 COLLATE NOCASE)",
                                params![game_id, name],
                            )?;
                        }
                    }
                }
                RecordKind::Metadata => {
                    tx.execute(
                        "DELETE FROM metadata_records
                     WHERE game_id=?1 AND provider=?2 AND field_name=?3",
                        params![
                            required_str(&record.fields, "game_id")?,
                            required_str(&record.fields, "provider")?,
                            required_str(&record.fields, "field_name")?
                        ],
                    )?;
                }
                RecordKind::Alias => {
                    tx.execute(
                        "DELETE FROM aliases WHERE game_id=?1 AND alias=?2 AND language=?3",
                        params![
                            required_str(&record.fields, "game_id")?,
                            required_str(&record.fields, "alias")?,
                            required_str(&record.fields, "language")?
                        ],
                    )?;
                }
                RecordKind::Collection => {
                    tx.execute("DELETE FROM collections WHERE id=?", [&record.id])?;
                }
                RecordKind::SmartFilter => {
                    tx.execute("DELETE FROM smart_filters WHERE id=?", [&record.id])?;
                }
                RecordKind::GameExternalId => {
                    tx.execute("DELETE FROM game_external_ids WHERE id=?", [&record.id])?;
                }
                RecordKind::CustomFieldDefinition => {
                    tx.execute(
                        "DELETE FROM custom_field_definitions WHERE id=?",
                        [&record.id],
                    )?;
                }
                RecordKind::Tag => {
                    let name = required_str(&record.fields, "name")?;
                    tx.execute("DELETE FROM tags WHERE name=? COLLATE NOCASE", [name])?;
                }
                RecordKind::Game => {
                    tx.execute("DELETE FROM games WHERE id=?", [&record.id])?;
                }
            }
        }
    }
    Ok(())
}

fn apply_record(tx: &Transaction<'_>, snapshot: &Snapshot, record: &SyncRecord) -> Result<()> {
    match record.kind {
        RecordKind::Setting => {
            let setting_key = required_str_value(record, "key")?;
            let value = record.value("value_json").unwrap_or(&Value::Null);
            return super::preferences::apply(tx, setting_key, value);
        }
        RecordKind::SmartFilter => {
            let query = project_smart_filter_query(tx, snapshot, record)?;
            tx.execute(
                "INSERT INTO smart_filters(id,name,query_json,created_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name,
                 query_json=excluded.query_json,
                 created_at=excluded.created_at,
                 updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                params![
                    record.id,
                    required_str_value(record, "name")?,
                    query,
                    required_str_value(record, "created_at")?
                ],
            )?;
        }
        RecordKind::Tag => {
            let name = required_str_value(record, "name")?;
            let color = optional_str_value(record, "color")?;
            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM tags WHERE name=? COLLATE NOCASE",
                    [name],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = existing {
                tx.execute("UPDATE tags SET color=?1 WHERE id=?2", params![color, id])?;
            } else {
                tx.execute(
                    "INSERT INTO tags(id,name,color,created_at) VALUES(?1,?2,?3,?4)",
                    params![
                        backend::id(),
                        name,
                        color,
                        required_str_value(record, "created_at")?
                    ],
                )?;
            }
        }
        RecordKind::Game => {
            let cover = record
                .value("cover_path")
                .and_then(Value::as_str)
                .filter(|path| is_valid_cover_path(path));
            tx.execute(
                "INSERT INTO games(
                    id,title,title_zh,title_ja,title_en,description,developer,
                    release_date,cover_path,
                    created_at,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)
                 ON CONFLICT(id) DO UPDATE SET
                    title=excluded.title,title_zh=excluded.title_zh,
                    title_ja=excluded.title_ja,title_en=excluded.title_en,
                    description=excluded.description,developer=excluded.developer,
                    release_date=excluded.release_date,cover_path=excluded.cover_path,
                    created_at=excluded.created_at,
                    updated_at=excluded.updated_at",
                params![
                    record.id,
                    required_str_value(record, "title")?,
                    optional_str_value(record, "title_zh")?,
                    optional_str_value(record, "title_ja")?,
                    optional_str_value(record, "title_en")?,
                    optional_str_value(record, "description")?,
                    optional_str_value(record, "developer")?,
                    optional_str_value(record, "release_date")?,
                    cover,
                    required_str_value(record, "created_at")?
                ],
            )?;
        }
        RecordKind::GamePlayerState => {
            let game_id = required_str_value(record, "game_id")?;
            let status = required_str_value(record, "status")?;
            let favorite = required_bool_value(record, "is_favorite")?;
            let hidden = required_bool_value(record, "is_hidden")?;
            let rating = record.value("user_rating").and_then(Value::as_f64);
            let updated_at = required_str_value(record, "updated_at")?;
            tx.execute(
                "INSERT INTO game_player_state(
                    game_id,status,is_favorite,is_hidden,user_rating,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(game_id) DO UPDATE SET
                    status=excluded.status,is_favorite=excluded.is_favorite,
                    is_hidden=excluded.is_hidden,user_rating=excluded.user_rating,
                    updated_at=excluded.updated_at",
                params![game_id, status, favorite, hidden, rating, updated_at],
            )?;
        }
        RecordKind::GameExternalId => {
            let game_id = required_str_value(record, "game_id")?;
            let provider = required_str_value(record, "provider")?;
            let entity_type = required_str_value(record, "entity_type")?;
            let external_id = required_str_value(record, "external_id")?;
            tx.execute(
                "INSERT INTO game_external_ids(
                    id,game_id,provider,entity_type,external_id,binding_status,
                    origin,source_url,created_at,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(game_id,provider,entity_type,external_id) DO UPDATE SET
                    binding_status=excluded.binding_status,origin=excluded.origin,
                    source_url=excluded.source_url,created_at=excluded.created_at,
                    updated_at=excluded.updated_at",
                params![
                    record.id,
                    game_id,
                    provider,
                    entity_type,
                    external_id,
                    required_str_value(record, "binding_status")?,
                    required_str_value(record, "origin")?,
                    optional_str_value(record, "source_url")?,
                    required_str_value(record, "created_at")?,
                    required_str_value(record, "updated_at")?
                ],
            )?;
        }
        RecordKind::GameStoreOwnership => {
            let game_id = required_str_value(record, "game_id")?;
            let provider = required_str_value(record, "provider")?;
            let store_app_id = required_str_value(record, "store_app_id")?;
            let local_external_id: String = tx.query_row(
                "SELECT id FROM game_external_ids
                 WHERE game_id=?1 AND provider=?2 AND entity_type='store_app'
                   AND external_id=?3",
                params![game_id, provider, store_app_id],
                |row| row.get(0),
            )?;
            let app = record
                .value("app_json")
                .cloned()
                .ok_or_else(|| backend::invalid("云同步商店应用信息缺失。"))?;
            let app_json = serde_json::to_string(&app)
                .map_err(|_| backend::invalid("云同步商店应用信息无法编码。"))?;
            let account_id = optional_str_value(record, "account_id")?;
            tx.execute(
                "INSERT INTO game_store_ownerships(
                    id,game_id,external_id_id,provider,store_app_id,account_id,
                    owner_order,ownership_status,app_json,metadata_restored,
                    last_synced_at,created_at,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                 ON CONFLICT(id) DO UPDATE SET
                    external_id_id=excluded.external_id_id,
                    provider=excluded.provider,store_app_id=excluded.store_app_id,
                    owner_order=excluded.owner_order,
                    ownership_status=excluded.ownership_status,
                    app_json=excluded.app_json,
                    metadata_restored=excluded.metadata_restored,
                    last_synced_at=excluded.last_synced_at,
                    created_at=excluded.created_at,updated_at=excluded.updated_at",
                params![
                    record.id,
                    game_id,
                    local_external_id,
                    provider,
                    store_app_id,
                    account_id,
                    required_u64_value(record, "owner_order")? as i64,
                    required_str_value(record, "ownership_status")?,
                    app_json,
                    i64::from(required_bool_value(record, "metadata_restored")?),
                    required_str_value(record, "last_synced_at")?,
                    required_str_value(record, "created_at")?,
                    required_str_value(record, "updated_at")?
                ],
            )?;
        }
        RecordKind::Collection => {
            let cover = record
                .value("cover_path")
                .and_then(Value::as_str)
                .filter(|path| is_valid_cover_path(path));
            tx.execute(
                "INSERT INTO collections(
                    id,name,kind,smart_filter_id,icon,color,cover_path,sort_order,
                    is_hidden,created_at,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name,kind=excluded.kind,
                    smart_filter_id=excluded.smart_filter_id,icon=excluded.icon,
                    color=excluded.color,cover_path=excluded.cover_path,
                    sort_order=excluded.sort_order,is_hidden=excluded.is_hidden,
                    created_at=excluded.created_at,
                    updated_at=excluded.updated_at",
                params![
                    record.id,
                    required_str_value(record, "name")?,
                    required_str_value(record, "kind")?,
                    optional_str_value(record, "smart_filter_id")?,
                    optional_str_value(record, "icon")?,
                    optional_str_value(record, "color")?,
                    cover,
                    required_u64_value(record, "sort_order")? as i64,
                    i64::from(required_bool_value(record, "is_hidden")?),
                    required_str_value(record, "created_at")?,
                    backend::now()
                ],
            )?;
        }
        RecordKind::MetadataOverride => {
            let value = serde_json::to_string(record.value("value_json").unwrap_or(&Value::Null))
                .map_err(|_| backend::invalid("云同步资料覆盖值无法编码。"))?;
            tx.execute(
                "INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(game_id,field_name) DO UPDATE SET
                    value_json=excluded.value_json,updated_at=excluded.updated_at",
                params![
                    required_str_value(record, "game_id")?,
                    required_str_value(record, "field_name")?,
                    value,
                    required_str_value(record, "updated_at")?
                ],
            )?;
        }
        RecordKind::MetadataPolicy => {
            tx.execute(
                "INSERT INTO game_metadata_policies(
                    game_id,is_locked,source_priority_json,field_orders_json,
                    override_groups_json,generated_title,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(game_id) DO UPDATE SET
                    is_locked=excluded.is_locked,
                    source_priority_json=excluded.source_priority_json,
                    field_orders_json=excluded.field_orders_json,
                    override_groups_json=excluded.override_groups_json,
                    generated_title=excluded.generated_title,
                    updated_at=excluded.updated_at",
                params![
                    record.id,
                    i64::from(required_bool_value(record, "is_locked")?),
                    encode_json_value(record, "source_priority")?,
                    encode_json_value(record, "field_orders")?,
                    encode_json_value(record, "override_groups")?,
                    i64::from(required_bool_value(record, "generated_title")?),
                    required_str_value(record, "updated_at")?
                ],
            )?;
        }
        RecordKind::Metadata => {
            let value = serde_json::to_string(record.value("value_json").unwrap_or(&Value::Null))
                .map_err(|_| backend::invalid("云同步资料值无法编码。"))?;
            tx.execute(
                "INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json,source_url,
                    is_user_edited,fetched_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
                 ON CONFLICT(game_id,provider,field_name) DO UPDATE SET
                    remote_id=excluded.remote_id,value_json=excluded.value_json,
                    source_url=excluded.source_url,is_user_edited=excluded.is_user_edited,
                    fetched_at=excluded.fetched_at",
                params![
                    backend::id(),
                    required_str_value(record, "game_id")?,
                    required_str_value(record, "provider")?,
                    optional_str_value(record, "remote_id")?,
                    required_str_value(record, "field_name")?,
                    value,
                    optional_str_value(record, "source_url")?,
                    i64::from(required_bool_value(record, "is_user_edited")?),
                    required_str_value(record, "fetched_at")?
                ],
            )?;
        }
        RecordKind::Alias => {
            tx.execute(
                "INSERT INTO aliases(id,game_id,alias,language,provider,created_at)
                 VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(game_id,alias,language) DO UPDATE SET
                    provider=excluded.provider",
                params![
                    backend::id(),
                    required_str_value(record, "game_id")?,
                    required_str_value(record, "alias")?,
                    required_str_value(record, "language")?,
                    required_str_value(record, "provider")?,
                    required_str_value(record, "created_at")?
                ],
            )?;
        }
        RecordKind::GameTag => {
            let game_id = required_str_value(record, "game_id")?;
            let tag_record_id = required_str_value(record, "tag_id")?;
            let tag = lookup_record(snapshot, RecordKind::Tag, tag_record_id)
                .ok_or_else(|| backend::invalid("云同步标签关系缺少标签记录。"))?;
            let tag_name = tag
                .value("name")
                .and_then(Value::as_str)
                .ok_or_else(|| backend::invalid("云同步标签名称无效。"))?;
            let tag_id: String = tx.query_row(
                "SELECT id FROM tags WHERE name=? COLLATE NOCASE",
                [tag_name],
                |row| row.get(0),
            )?;
            tx.execute(
                "INSERT INTO game_tags(id,game_id,tag_id,created_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(game_id,tag_id) DO NOTHING",
                params![
                    backend::id(),
                    game_id,
                    tag_id,
                    required_str_value(record, "created_at")?
                ],
            )?;
        }
        RecordKind::CollectionMember => {
            tx.execute(
                "INSERT INTO collection_members(id,collection_id,game_id,position,created_at)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(collection_id,game_id) DO UPDATE SET
                    position=excluded.position",
                params![
                    backend::id(),
                    required_str_value(record, "collection_id")?,
                    required_str_value(record, "game_id")?,
                    required_u64_value(record, "position")? as i64,
                    required_str_value(record, "created_at")?
                ],
            )?;
        }
        RecordKind::PlaySession => {
            let game_id = required_str_value(record, "game_id")?;
            let started_at = required_str_value(record, "started_at")?;
            let ended_at = required_str_value(record, "ended_at")?;
            let duration = required_u64_value(record, "duration_seconds")?;
            let existing_game: Option<String> = tx
                .query_row(
                    "SELECT game_id FROM play_sessions WHERE id=?",
                    [&record.id],
                    |row| row.get(0),
                )
                .optional()?;
            match existing_game {
                Some(existing) if existing != game_id => {
                    return Err(backend::ServiceError(
                        crate::domain::protocol::ErrorCode::Conflict,
                        "云同步同一游玩会话指向了不同作品，已延后整轮合并。",
                    ));
                }
                Some(_) => {
                    tx.execute(
                        "UPDATE play_sessions SET started_at=?1,ended_at=?2,
                         duration_seconds=?3,origin_kind=?4,origin_device_id=?5,
                         updated_at=?6 WHERE id=?7",
                        params![
                            started_at,
                            ended_at,
                            duration as i64,
                            required_str_value(record, "origin_kind")?,
                            required_str_value(record, "origin_device_id")?,
                            required_str_value(record, "updated_at")?,
                            record.id
                        ],
                    )?;
                }
                None => {
                    tx.execute(
                        "INSERT INTO play_sessions(
                            id,game_id,install_id,started_at,ended_at,duration_seconds,
                            process_name,end_reason,origin_kind,origin_device_id,
                            created_at,updated_at
                         ) VALUES(?1,?2,NULL,?3,?4,?5,NULL,'manual_entry',?6,?7,?8,?9)",
                        params![
                            record.id,
                            game_id,
                            started_at,
                            ended_at,
                            duration as i64,
                            required_str_value(record, "origin_kind")?,
                            required_str_value(record, "origin_device_id")?,
                            required_str_value(record, "created_at")?,
                            required_str_value(record, "updated_at")?
                        ],
                    )?;
                }
            }
        }
        RecordKind::PlaySessionCorrection => {
            tx.execute(
                "INSERT INTO play_session_corrections(
                    id,session_id,sequence,previous_seconds,duration_seconds,
                    reason,corrected_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(session_id,sequence) DO UPDATE SET
                    previous_seconds=excluded.previous_seconds,
                    duration_seconds=excluded.duration_seconds,reason=excluded.reason,
                    corrected_at=excluded.corrected_at",
                params![
                    record.id,
                    required_str_value(record, "session_id")?,
                    required_u64_value(record, "sequence")? as i64,
                    required_u64_value(record, "previous_seconds")? as i64,
                    required_u64_value(record, "duration_seconds")? as i64,
                    required_str_value(record, "reason")?,
                    required_str_value(record, "corrected_at")?
                ],
            )?;
        }
        RecordKind::CustomFieldDefinition => {
            tx.execute(
                "INSERT INTO custom_field_definitions(
                    id,key,name,value_type,options_json,sort_order,created_at,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(id) DO UPDATE SET key=excluded.key,name=excluded.name,
                    value_type=excluded.value_type,options_json=excluded.options_json,
                    sort_order=excluded.sort_order,created_at=excluded.created_at,
                    updated_at=excluded.updated_at",
                params![
                    record.id,
                    required_str_value(record, "key")?,
                    required_str_value(record, "name")?,
                    required_str_value(record, "value_type")?,
                    encode_json_value(record, "options")?,
                    required_u64_value(record, "sort_order")? as i64,
                    required_str_value(record, "created_at")?,
                    required_str_value(record, "updated_at")?
                ],
            )?;
        }
        RecordKind::CustomFieldValue => {
            let game_id = required_str_value(record, "game_id")?;
            let definition_id = required_str_value(record, "definition_id")?;
            let (raw_type, raw_options): (String, String) = tx.query_row(
                "SELECT value_type,options_json FROM custom_field_definitions WHERE id=?",
                [definition_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let value_type = serde_json::from_value::<
                crate::database::custom_fields::CustomFieldType,
            >(Value::String(raw_type))
            .map_err(|_| backend::invalid("云同步自定义字段类型无效。"))?;
            let options = serde_json::from_str::<
                Vec<crate::database::custom_fields::CustomFieldOption>,
            >(&raw_options)
            .map_err(|_| backend::invalid("云同步自定义字段选项无效。"))?;
            let value = crate::database::custom_fields::normalize_value(
                value_type,
                &options,
                record.value("value").cloned().unwrap_or(Value::Null),
            )
            .map_err(|_| backend::invalid("云同步自定义字段值无效。"))?;
            tx.execute(
                "INSERT INTO game_custom_field_values(
                    game_id,definition_id,value_json,created_at,updated_at
                 ) VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(game_id,definition_id) DO UPDATE SET
                    value_json=excluded.value_json,created_at=excluded.created_at,
                    updated_at=excluded.updated_at",
                params![
                    game_id,
                    definition_id,
                    serde_json::to_string(&value)
                        .map_err(|_| backend::invalid("云同步自定义字段值无法编码。"))?,
                    required_str_value(record, "created_at")?,
                    required_str_value(record, "updated_at")?
                ],
            )?;
        }
    }
    Ok(())
}

fn insert_plain(
    projection: &mut Projection,
    kind: RecordKind,
    id: String,
    fields: BTreeMap<String, Value>,
) {
    projection
        .records
        .insert(record_key(kind, &id), PlainRecord { kind, id, fields });
}

fn project_smart_filter_query(
    tx: &Transaction<'_>,
    snapshot: &Snapshot,
    record: &SyncRecord,
) -> Result<String> {
    let mut query: crate::domain::models::GameQuery = serde_json::from_value(
        record
            .value("query_json")
            .cloned()
            .ok_or_else(|| backend::invalid("云同步智能筛选查询缺失。"))?,
    )
    .map_err(|_| backend::invalid("云同步智能筛选查询无效。"))?;
    query.tag_ids = query
        .tag_ids
        .into_iter()
        .map(|cloud_tag_id| {
            let tag = lookup_record(snapshot, RecordKind::Tag, &cloud_tag_id)
                .filter(|tag| !tag.is_deleted())
                .ok_or_else(|| backend::invalid("云同步智能筛选引用了已删除标签。"))?;
            let name = tag
                .value("name")
                .and_then(Value::as_str)
                .ok_or_else(|| backend::invalid("云同步智能筛选标签无效。"))?;
            Ok(tx.query_row(
                "SELECT id FROM tags WHERE name=? COLLATE NOCASE",
                [name],
                |row| row.get::<_, String>(0),
            )?)
        })
        .collect::<Result<Vec<_>>>()?;
    super::super::library::validate_query(&query)?;
    if query.collection_id.is_some() {
        return Err(backend::invalid("云同步智能筛选不能引用分组。"));
    }
    serde_json::to_string(&query).map_err(|_| backend::invalid("云同步智能筛选无法编码。"))
}

fn shared_metadata_field(field: &str) -> bool {
    matches!(
        field,
        "title"
            | "title_alt"
            | "title_ja"
            | "title_zh"
            | "title_en"
            | "title_zh_translation"
            | "title_ja_translation"
            | "title_en_translation"
            | "description"
            | "description_zh"
            | "description_zh_translation"
            | "cover_path"
            | "developer"
            | "publisher"
            | "release_date"
            | "source_tags"
            | "source_rating"
            | "rating"
            | "tags"
            | "expected_play_time"
            | "engine"
            | "characters"
            | "staff"
            | "official_product"
    )
}

fn required_str<'a>(fields: &'a BTreeMap<String, Value>, field: &str) -> Result<&'a str> {
    fields
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| backend::invalid("云同步记录字段无效。"))
}

fn required_u64(fields: &BTreeMap<String, Value>, field: &str) -> Result<u64> {
    fields
        .get(field)
        .and_then(Value::as_u64)
        .ok_or_else(|| backend::invalid("云同步记录无符号数字字段无效。"))
}

fn required_str_value<'a>(record: &'a SyncRecord, field: &str) -> Result<&'a str> {
    record
        .value(field)
        .and_then(Value::as_str)
        .ok_or_else(|| backend::invalid("云同步记录字段无效。"))
}

fn encode_json_value(record: &SyncRecord, field: &str) -> Result<String> {
    serde_json::to_string(record.value(field).unwrap_or(&Value::Null))
        .map_err(|_| backend::invalid("云同步 JSON 字段无法编码。"))
}

fn optional_str_value<'a>(record: &'a SyncRecord, field: &str) -> Result<Option<&'a str>> {
    match record.value(field).unwrap_or(&Value::Null) {
        Value::Null => Ok(None),
        Value::String(value) => Ok(Some(value)),
        _ => Err(backend::invalid("云同步记录字符串字段无效。")),
    }
}

fn required_bool_value(record: &SyncRecord, field: &str) -> Result<bool> {
    record
        .value(field)
        .and_then(Value::as_bool)
        .ok_or_else(|| backend::invalid("云同步记录布尔字段无效。"))
}

fn required_u64_value(record: &SyncRecord, field: &str) -> Result<u64> {
    record
        .value(field)
        .and_then(Value::as_u64)
        .ok_or_else(|| backend::invalid("云同步记录无符号数字字段无效。"))
}

fn lookup_record<'a>(snapshot: &'a Snapshot, kind: RecordKind, id: &str) -> Option<&'a SyncRecord> {
    snapshot.records.get(&record_key(kind, id))
}
