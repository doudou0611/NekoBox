use crate::backend;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const SNAPSHOT_SCHEMA_VERSION: u32 = 3;
pub const LEGACY_SNAPSHOT_SCHEMA_VERSION: u32 = 2;
const MAX_DEVICE_NAME_CHARS: usize = 128;
const MAX_RECORDS: usize = 250_000;
const MAX_ID_CHARS: usize = 512;

type ExternalIdentityKey = (String, String, String);
type LegacyExternalIdCandidates =
    BTreeMap<ExternalIdentityKey, BTreeMap<String, (SyncRecord, Version)>>;
type ExternalIdentityConflicts = BTreeMap<ExternalIdentityKey, (BTreeSet<String>, Vec<String>)>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub counter: u64,
    pub device_id: String,
}

impl Version {
    pub(super) fn new(counter: u64, device_id: &str) -> Self {
        Self {
            counter,
            device_id: device_id.to_owned(),
        }
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.counter
            .cmp(&other.counter)
            .then_with(|| self.device_id.cmp(&other.device_id))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionedValue {
    pub version: Version,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Game,
    GamePlayerState,
    GameExternalId,
    GameStoreOwnership,
    Metadata,
    MetadataOverride,
    MetadataPolicy,
    Alias,
    Tag,
    GameTag,
    SmartFilter,
    Collection,
    CollectionMember,
    PlaySession,
    PlaySessionCorrection,
    CustomFieldDefinition,
    CustomFieldValue,
    Setting,
}

impl RecordKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Game => "game",
            Self::GamePlayerState => "game_player_state",
            Self::GameExternalId => "game_external_id",
            Self::GameStoreOwnership => "game_store_ownership",
            Self::Metadata => "metadata",
            Self::MetadataOverride => "metadata_override",
            Self::MetadataPolicy => "metadata_policy",
            Self::Alias => "alias",
            Self::Tag => "tag",
            Self::GameTag => "game_tag",
            Self::SmartFilter => "smart_filter",
            Self::Collection => "collection",
            Self::CollectionMember => "collection_member",
            Self::PlaySession => "play_session",
            Self::PlaySessionCorrection => "play_session_correction",
            Self::CustomFieldDefinition => "custom_field_definition",
            Self::CustomFieldValue => "custom_field_value",
            Self::Setting => "setting",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncRecord {
    pub kind: RecordKind,
    pub id: String,
    pub fields: BTreeMap<String, VersionedValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tombstone: Option<Version>,
}

impl SyncRecord {
    pub(super) fn new(kind: RecordKind, id: String) -> Self {
        Self {
            kind,
            id,
            fields: BTreeMap::new(),
            tombstone: None,
        }
    }

    pub fn is_deleted(&self) -> bool {
        self.tombstone.is_some()
    }

    fn max_version(&self) -> Option<&Version> {
        self.fields
            .values()
            .map(|field| &field.version)
            .chain(self.tombstone.iter())
            .max()
    }

    pub(super) fn value(&self, field: &str) -> Option<&Value> {
        self.fields.get(field).map(|value| &value.value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetInfo {
    pub size_bytes: Option<u64>,
    pub sha256: String,
    pub remote_key: String,
    pub variant: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema_version: u32,
    pub device_id: String,
    pub device_name: String,
    pub records: BTreeMap<String, SyncRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, AssetInfo>,
}

impl Snapshot {
    pub fn empty(device_id: &str, device_name: &str) -> Self {
        Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: device_id.to_owned(),
            device_name: device_name.to_owned(),
            records: BTreeMap::new(),
            assets: BTreeMap::new(),
        }
    }

    pub fn validate(&self) -> backend::Result<()> {
        validate_identity(&self.device_id, &self.device_name)?;
        if !(1..=SNAPSHOT_SCHEMA_VERSION).contains(&self.schema_version) {
            return Err(backend::invalid(
                "云同步快照版本不受支持，请更新 NekoBox 后重试。",
            ));
        }
        if self.records.len() > MAX_RECORDS {
            return Err(backend::invalid("云同步快照记录过多。"));
        }
        for (key, record) in &self.records {
            validate_record(key, record, self.schema_version)?;
        }
        for (path, asset) in &self.assets {
            if !is_valid_cover_path(path)
                || asset.remote_key
                    != format!("cover-{}", path.strip_prefix("covers/").unwrap_or_default())
                || !path
                    .strip_prefix("covers/")
                    .is_some_and(|name| name.starts_with(&format!("{}.", asset.sha256)))
                || !matches!(asset.status.as_str(), "available" | "pending")
                || asset.variant != "original"
            {
                return Err(backend::invalid("云端原图清单无效。"));
            }
        }
        Ok(())
    }

    pub fn cover_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for record in self.records.values().filter(|record| !record.is_deleted()) {
            match record.kind {
                RecordKind::Game | RecordKind::Collection => {
                    if let Some(path) = record.value("cover_path").and_then(Value::as_str) {
                        if is_valid_cover_path(path) {
                            paths.insert(path.to_owned());
                        }
                    }
                }
                RecordKind::Metadata
                    if record.value("field_name").and_then(Value::as_str) == Some("cover_path") =>
                {
                    if let Some(path) = record.value("value_json").and_then(Value::as_str) {
                        if is_valid_cover_path(path) {
                            paths.insert(path.to_owned());
                        }
                    }
                }
                RecordKind::MetadataOverride
                    if record.value("field_name").and_then(Value::as_str) == Some("cover_path") =>
                {
                    if let Some(path) = record.value("value_json").and_then(Value::as_str) {
                        if is_valid_cover_path(path) {
                            paths.insert(path.to_owned());
                        }
                    }
                }
                RecordKind::Setting
                    if record.value("key").and_then(Value::as_str)
                        == Some("app.preferences.artwork_compositions") =>
                {
                    if let Some(compositions) = record
                        .value("value_json")
                        .and_then(|value| value.get("value"))
                        .and_then(Value::as_object)
                    {
                        for composition in compositions.values() {
                            if let Some(path) = composition
                                .get("image")
                                .and_then(|image| image.get("path"))
                                .and_then(Value::as_str)
                                .filter(|path| is_valid_cover_path(path))
                            {
                                paths.insert(path.into());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        paths
    }

    pub fn max_counter(&self) -> u64 {
        self.records
            .values()
            .filter_map(SyncRecord::max_version)
            .map(|version| version.counter)
            .max()
            .unwrap_or(0)
    }
}

/// Converts a supported v1/v2 snapshot into the current v3 model before merge.
///
/// Legacy field versions and tombstones are carried into the new record kinds.
/// This is the only place where old settings/manual metadata spellings are
/// interpreted; the local database keeps the new domain tables authoritative.
pub(super) fn normalize_snapshot(snapshot: Snapshot) -> backend::Result<Snapshot> {
    snapshot.validate()?;
    if snapshot.schema_version == SNAPSHOT_SCHEMA_VERSION {
        return Ok(snapshot);
    }

    let mut normalized = Snapshot::empty(&snapshot.device_id, &snapshot.device_name);
    normalized.assets = snapshot.assets.clone();
    let device_id = snapshot.device_id.clone();
    let mut policies: BTreeMap<String, BTreeMap<String, VersionedValue>> = BTreeMap::new();
    let mut correction_records = Vec::new();
    let mut hikarifield_records = Vec::new();

    for (_, mut record) in snapshot.records {
        match record.kind {
            RecordKind::Game => {
                let mut state_fields = BTreeMap::new();
                for field in ["status", "is_favorite", "is_hidden", "user_rating"] {
                    if let Some(value) = record.fields.remove(field) {
                        state_fields.insert(field.to_owned(), value);
                    }
                }
                if !state_fields.is_empty() {
                    let version = state_fields
                        .values()
                        .map(|value| &value.version)
                        .max()
                        .cloned()
                        .unwrap_or_else(|| Version::new(1, &device_id));
                    state_fields.insert(
                        "game_id".into(),
                        VersionedValue {
                            version: version.clone(),
                            value: Value::String(record.id.clone()),
                        },
                    );
                    if let Some(created) = record.fields.get("created_at") {
                        state_fields.insert("updated_at".into(), created.clone());
                    }
                    let state = SyncRecord {
                        kind: RecordKind::GamePlayerState,
                        id: record.id.clone(),
                        fields: state_fields,
                        tombstone: record.tombstone.clone(),
                    };
                    insert_normalized(&mut normalized, state);
                }
                insert_normalized(&mut normalized, record);
            }
            RecordKind::Metadata => {
                let manual = record.value("provider").and_then(Value::as_str) == Some("manual")
                    && record
                        .value("is_user_edited")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if manual {
                    let game_id = record.value("game_id").cloned().unwrap_or(Value::Null);
                    let field_name = record.value("field_name").cloned().unwrap_or(Value::Null);
                    let mut value = record.value("value_json").cloned().unwrap_or(Value::Null);
                    if value.as_str() == Some("") {
                        value = Value::Null;
                    } else if field_name.as_str() == Some("source_rating") {
                        if let Some(number) = value
                            .as_str()
                            .and_then(|raw| raw.parse::<f64>().ok())
                            .and_then(serde_json::Number::from_f64)
                        {
                            value = Value::Number(number);
                        }
                    }
                    let id = metadata_override_record_id(
                        game_id.as_str().unwrap_or_default(),
                        field_name.as_str().unwrap_or_default(),
                    );
                    let fields = BTreeMap::from([
                        ("game_id".into(), record.fields["game_id"].clone()),
                        ("field_name".into(), record.fields["field_name"].clone()),
                        (
                            "value_json".into(),
                            VersionedValue {
                                version: record.fields["value_json"].version.clone(),
                                value,
                            },
                        ),
                        ("updated_at".into(), record.fields["fetched_at"].clone()),
                    ]);
                    insert_normalized(
                        &mut normalized,
                        SyncRecord {
                            kind: RecordKind::MetadataOverride,
                            id,
                            fields,
                            tombstone: record.tombstone,
                        },
                    );
                } else {
                    insert_normalized(&mut normalized, record);
                }
            }
            RecordKind::PlaySession => {
                let created_at =
                    record
                        .fields
                        .get("created_at")
                        .cloned()
                        .unwrap_or(VersionedValue {
                            version: Version::new(1, &device_id),
                            value: Value::String("1970-01-01T00:00:00Z".into()),
                        });
                let version = created_at.version.clone();
                record
                    .fields
                    .entry("origin_kind".into())
                    .or_insert(VersionedValue {
                        version: version.clone(),
                        value: Value::String("external_import".into()),
                    });
                record
                    .fields
                    .entry("origin_device_id".into())
                    .or_insert(VersionedValue {
                        version: version.clone(),
                        value: Value::String(device_id.clone()),
                    });
                record
                    .fields
                    .entry("updated_at".into())
                    .or_insert(created_at);
                insert_normalized(&mut normalized, record);
            }
            RecordKind::Setting => {
                let Some(key) = record
                    .value("key")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                else {
                    insert_normalized(&mut normalized, record);
                    continue;
                };
                if let Some((game_id, field)) = legacy_policy_field(&key) {
                    let value = if let Some(tombstone) = &record.tombstone {
                        VersionedValue {
                            version: tombstone.clone(),
                            value: legacy_policy_default(field),
                        }
                    } else {
                        VersionedValue {
                            version: record.fields["value_json"].version.clone(),
                            value: record
                                .value("value_json")
                                .cloned()
                                .unwrap_or_else(|| legacy_policy_default(field)),
                        }
                    };
                    policies
                        .entry(game_id)
                        .or_default()
                        .insert(field.into(), value);
                    continue;
                }
                if let Some(session_id) = key.strip_prefix("playtime.corrections.") {
                    if let Some(items) = record
                        .value("value_json")
                        .and_then(Value::as_array)
                        .cloned()
                    {
                        for (index, item) in items.into_iter().enumerate() {
                            let sequence = index as u64 + 1;
                            let id = correction_record_id(session_id, sequence);
                            let version = record.fields["value_json"].version.clone();
                            let fields = BTreeMap::from([
                                (
                                    "session_id".into(),
                                    VersionedValue {
                                        version: version.clone(),
                                        value: Value::String(session_id.to_owned()),
                                    },
                                ),
                                (
                                    "sequence".into(),
                                    VersionedValue {
                                        version: version.clone(),
                                        value: Value::Number(sequence.into()),
                                    },
                                ),
                                (
                                    "previous_seconds".into(),
                                    item_versioned(&item, "previous_seconds", version.clone()),
                                ),
                                (
                                    "duration_seconds".into(),
                                    item_versioned(&item, "duration_seconds", version.clone()),
                                ),
                                (
                                    "reason".into(),
                                    item_versioned(&item, "reason", version.clone()),
                                ),
                                (
                                    "corrected_at".into(),
                                    item_versioned(&item, "corrected_at", version.clone()),
                                ),
                            ]);
                            correction_records.push(SyncRecord {
                                kind: RecordKind::PlaySessionCorrection,
                                id,
                                fields,
                                tombstone: record.tombstone.clone(),
                            });
                        }
                    }
                    continue;
                }
                if let Some(game_id) = key.strip_prefix("hikarifield.game.") {
                    hikarifield_records.extend(legacy_hikarifield_records(game_id, &record)?);
                    continue;
                }
                if super::preferences::is_key(&key) {
                    insert_normalized(&mut normalized, record);
                }
            }
            _ => insert_normalized(&mut normalized, record),
        }
    }

    for (game_id, fields) in policies {
        let Some(version) = fields.values().map(|value| &value.version).max().cloned() else {
            continue;
        };
        let mut record_fields = fields;
        for (field, value) in [
            ("is_locked", legacy_policy_default("is_locked")),
            ("source_priority", legacy_policy_default("source_priority")),
            ("field_orders", legacy_policy_default("field_orders")),
            ("override_groups", legacy_policy_default("override_groups")),
            ("generated_title", legacy_policy_default("generated_title")),
            ("updated_at", Value::String("1970-01-01T00:00:00Z".into())),
        ] {
            record_fields
                .entry(field.into())
                .or_insert_with(|| VersionedValue {
                    version: version.clone(),
                    value,
                });
        }
        record_fields.insert(
            "game_id".into(),
            VersionedValue {
                version: version.clone(),
                value: Value::String(game_id.clone()),
            },
        );
        insert_normalized(
            &mut normalized,
            SyncRecord {
                kind: RecordKind::MetadataPolicy,
                id: game_id,
                fields: record_fields,
                tombstone: None,
            },
        );
    }
    for correction in correction_records {
        insert_normalized(&mut normalized, correction);
    }
    add_legacy_external_ids(&mut normalized)?;
    for record in hikarifield_records {
        insert_normalized(&mut normalized, record);
    }
    normalized.schema_version = SNAPSHOT_SCHEMA_VERSION;
    normalized.validate()?;
    Ok(normalized)
}

fn insert_normalized(snapshot: &mut Snapshot, record: SyncRecord) {
    snapshot
        .records
        .insert(record_key(record.kind, &record.id), record);
}

fn item_versioned(value: &Value, field: &str, version: Version) -> VersionedValue {
    VersionedValue {
        version,
        value: value.get(field).cloned().unwrap_or(Value::Null),
    }
}

fn legacy_policy_field(key: &str) -> Option<(String, &'static str)> {
    [
        ("metadata.locked.", "is_locked"),
        ("metadata.priority.", "source_priority"),
        ("metadata.field_orders.", "field_orders"),
        ("metadata.override_groups.", "override_groups"),
        ("metadata.generated_title.", "generated_title"),
    ]
    .into_iter()
    .find_map(|(prefix, field)| {
        key.strip_prefix(prefix)
            .map(|game| (game.to_owned(), field))
    })
}

fn legacy_policy_default(field: &str) -> Value {
    match field {
        "is_locked" | "generated_title" => Value::Bool(false),
        "source_priority" | "override_groups" => Value::Array(Vec::new()),
        "field_orders" => serde_json::json!({}),
        _ => Value::Null,
    }
}

fn legacy_hikarifield_records(
    game_id: &str,
    setting: &SyncRecord,
) -> backend::Result<Vec<SyncRecord>> {
    let value = setting
        .value("value_json")
        .ok_or_else(|| backend::invalid("云同步旧版 HIKARI FIELD 数据缺少值。"))?;
    let object = value
        .as_object()
        .ok_or_else(|| backend::invalid("云同步旧版 HIKARI FIELD 数据格式无效。"))?;
    let app = object
        .get("app")
        .and_then(Value::as_object)
        .ok_or_else(|| backend::invalid("云同步旧版 HIKARI FIELD 应用信息无效。"))?;
    let app_id = app
        .get("id")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0)
        .ok_or_else(|| backend::invalid("云同步旧版 HIKARI FIELD 应用标识无效。"))?;
    let raw_owners = object
        .get("owners")
        .and_then(Value::as_array)
        .ok_or_else(|| backend::invalid("云同步旧版 HIKARI FIELD 账号列表无效。"))?;
    let mut owners = raw_owners
        .iter()
        .map(|owner| {
            owner
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(|| backend::invalid("云同步旧版 HIKARI FIELD 账号标识无效。"))
        })
        .collect::<backend::Result<BTreeSet<_>>>()?
        .into_iter()
        .map(|id| Some(id.to_string()))
        .collect::<Vec<_>>();
    if owners.is_empty() {
        owners.push(None);
    }
    let store_app_id = app_id.to_string();
    let app_json = portable_store_app(Value::Object(app.clone()));
    let ownership_status = match app.get("have") {
        Some(Value::Number(value)) if value.as_i64() == Some(1) => "owned",
        Some(Value::Number(value)) if value.as_i64().is_some() => "not_owned",
        _ => "unknown",
    };
    let metadata_restored = match object.get("metadata_restored") {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_i64() == Some(1),
        _ => false,
    };
    let version = setting
        .fields
        .get("value_json")
        .map(|field| field.version.clone())
        .unwrap_or_else(|| Version::new(1, &setting.id));
    let observed_at = Value::String("1970-01-01T00:00:00Z".into());
    let external_id = external_record_id(game_id, "hikarifield", "store_app", &store_app_id)?;
    let mut records = Vec::with_capacity(owners.len() + 1);
    records.push(SyncRecord {
        kind: RecordKind::GameExternalId,
        id: external_id.clone(),
        fields: BTreeMap::from([
            (
                "game_id".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String(game_id.to_owned()),
                },
            ),
            (
                "provider".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String("hikarifield".into()),
                },
            ),
            (
                "entity_type".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String("store_app".into()),
                },
            ),
            (
                "external_id".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String(store_app_id.clone()),
                },
            ),
            (
                "binding_status".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String("confirmed".into()),
                },
            ),
            (
                "origin".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String("account_sync".into()),
                },
            ),
            (
                "source_url".into(),
                VersionedValue {
                    version: version.clone(),
                    value: Value::String("https://store.hikarifield.co.jp/".into()),
                },
            ),
            (
                "created_at".into(),
                VersionedValue {
                    version: version.clone(),
                    value: observed_at.clone(),
                },
            ),
            (
                "updated_at".into(),
                VersionedValue {
                    version: version.clone(),
                    value: observed_at.clone(),
                },
            ),
        ]),
        tombstone: setting.tombstone.clone(),
    });
    for (owner_order, account_id) in owners.into_iter().enumerate() {
        records.push(SyncRecord {
            kind: RecordKind::GameStoreOwnership,
            id: ownership_record_id(game_id, "hikarifield", account_id.as_deref(), &store_app_id)?,
            fields: BTreeMap::from([
                (
                    "game_id".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(game_id.to_owned()),
                    },
                ),
                (
                    "external_id_id".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(external_id.clone()),
                    },
                ),
                (
                    "provider".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String("hikarifield".into()),
                    },
                ),
                (
                    "store_app_id".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(store_app_id.clone()),
                    },
                ),
                (
                    "account_id".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: account_id.map(Value::String).unwrap_or(Value::Null),
                    },
                ),
                (
                    "owner_order".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::from(owner_order as u64),
                    },
                ),
                (
                    "ownership_status".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(ownership_status.into()),
                    },
                ),
                (
                    "app_json".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: app_json.clone(),
                    },
                ),
                (
                    "metadata_restored".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::Bool(metadata_restored),
                    },
                ),
                (
                    "last_synced_at".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: observed_at.clone(),
                    },
                ),
                (
                    "created_at".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: observed_at.clone(),
                    },
                ),
                (
                    "updated_at".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: observed_at.clone(),
                    },
                ),
            ]),
            tombstone: setting.tombstone.clone(),
        });
    }
    Ok(records)
}

fn add_legacy_external_ids(snapshot: &mut Snapshot) -> backend::Result<()> {
    let mut candidates: LegacyExternalIdCandidates = BTreeMap::new();
    for record in snapshot
        .records
        .values()
        .filter(|record| record.kind == RecordKind::Metadata && !record.is_deleted())
    {
        let Some(game_id) = record.value("game_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(provider) = record.value("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(remote_id) = record
            .value("remote_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let tuple = canonical_external_identity(provider, "work", remote_id);
        candidates
            .entry(tuple)
            .or_default()
            .entry(game_id.to_owned())
            .and_modify(|(metadata, version)| {
                if let Some(incoming) = record.max_version() {
                    if incoming > version {
                        *metadata = record.clone();
                        *version = incoming.clone();
                    }
                }
            })
            .or_insert_with(|| {
                (
                    record.clone(),
                    record
                        .max_version()
                        .cloned()
                        .unwrap_or_else(|| Version::new(1, &snapshot.device_id)),
                )
            });
    }
    for ((provider, entity_type, external_id), games) in candidates {
        let conflict = games.len() > 1;
        for (game_id, (metadata, version)) in games {
            let id = external_record_id(&game_id, &provider, &entity_type, &external_id)?;
            let source_url = metadata.value("source_url").cloned().unwrap_or(Value::Null);
            let edited = metadata
                .value("is_user_edited")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let observed = metadata
                .value("fetched_at")
                .cloned()
                .unwrap_or_else(|| Value::String("1970-01-01T00:00:00Z".into()));
            let fields = BTreeMap::from([
                (
                    "game_id".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(game_id.clone()),
                    },
                ),
                (
                    "provider".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(provider.clone()),
                    },
                ),
                (
                    "entity_type".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(entity_type.clone()),
                    },
                ),
                (
                    "external_id".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(external_id.clone()),
                    },
                ),
                (
                    "binding_status".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(if conflict {
                            "conflict".into()
                        } else {
                            "confirmed".into()
                        }),
                    },
                ),
                (
                    "origin".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: Value::String(if edited { "manual" } else { "import" }.into()),
                    },
                ),
                (
                    "source_url".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: source_url,
                    },
                ),
                (
                    "created_at".into(),
                    VersionedValue {
                        version: version.clone(),
                        value: observed.clone(),
                    },
                ),
                (
                    "updated_at".into(),
                    VersionedValue {
                        version,
                        value: observed,
                    },
                ),
            ]);
            insert_normalized(
                snapshot,
                SyncRecord {
                    kind: RecordKind::GameExternalId,
                    id,
                    fields,
                    tombstone: None,
                },
            );
        }
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct MergedSnapshot {
    pub snapshot: Snapshot,
    pub conflicts: usize,
}

pub(super) fn merge_snapshots(
    device_id: &str,
    device_name: &str,
    snapshots: &[Snapshot],
) -> backend::Result<MergedSnapshot> {
    validate_identity(device_id, device_name)?;
    let mut merged = Snapshot::empty(device_id, device_name);
    let mut conflicts = 0usize;
    let mut observed_versions: BTreeMap<
        String,
        BTreeMap<String, BTreeMap<Version, Option<String>>>,
    > = BTreeMap::new();

    for incoming in snapshots {
        let snapshot = normalize_snapshot(incoming.clone())?;
        for (path, asset) in &snapshot.assets {
            if merged
                .assets
                .get(path)
                .is_none_or(|old| old.status != "available")
            {
                merged.assets.insert(path.clone(), asset.clone());
            }
        }
        for (key, source) in &snapshot.records {
            let target = merged
                .records
                .entry(key.clone())
                .or_insert_with(|| SyncRecord::new(source.kind, source.id.clone()));
            if target.kind != source.kind || target.id != source.id {
                return Err(backend::invalid("云同步记录标识冲突。"));
            }
            if let Some(tombstone) = &source.tombstone {
                match &target.tombstone {
                    None => target.tombstone = Some(tombstone.clone()),
                    Some(existing) if existing == tombstone => {}
                    Some(existing) if tombstone > existing => {
                        target.tombstone = Some(tombstone.clone())
                    }
                    Some(_) => {}
                }
                observed_versions
                    .entry(key.clone())
                    .or_default()
                    .entry("$deleted".into())
                    .or_default()
                    .insert(tombstone.clone(), None);
            }
            for (field, incoming) in &source.fields {
                let fingerprint = value_fingerprint(&incoming.value)?;
                observed_versions
                    .entry(key.clone())
                    .or_default()
                    .entry(field.clone())
                    .or_default()
                    .insert(incoming.version.clone(), Some(fingerprint));
                match target.fields.get(field) {
                    None => {
                        target.fields.insert(field.clone(), incoming.clone());
                    }
                    Some(existing) if existing.version == incoming.version => {
                        if value_fingerprint(&existing.value)?
                            != value_fingerprint(&incoming.value)?
                        {
                            return Err(backend::invalid("云同步记录使用了相同版本但内容不同。"));
                        }
                    }
                    Some(existing)
                        if {
                            let incoming_time = super::preferences::modified_at(source);
                            let existing_time = super::preferences::modified_at(target);
                            if field == "value_json"
                                && incoming_time.is_some()
                                && existing_time.is_some()
                            {
                                (incoming_time, &incoming.version)
                                    > (existing_time, &existing.version)
                            } else {
                                incoming.version > existing.version
                            }
                        } =>
                    {
                        target.fields.insert(field.clone(), incoming.clone());
                    }
                    Some(_) => {}
                }
            }
        }
    }

    for fields in observed_versions.values() {
        for versions in fields.values() {
            let Some((highest, _)) = versions.iter().next_back() else {
                continue;
            };
            let tied_values = versions
                .iter()
                .filter(|(version, _)| version.counter == highest.counter)
                .filter_map(|(version, value)| value.as_ref().map(|value| (version, value)))
                .collect::<Vec<_>>();
            let distinct_devices = tied_values
                .iter()
                .map(|(version, _)| version.device_id.as_str())
                .collect::<BTreeSet<_>>();
            let distinct_values = tied_values
                .iter()
                .map(|(_, value)| value.as_str())
                .collect::<BTreeSet<_>>();
            if distinct_devices.len() > 1 && distinct_values.len() > 1 {
                conflicts += 1;
            }
        }
    }
    conflicts += metadata_identity_conflicts(&merged);
    conflicts += normalize_delete_wins(&mut merged);
    Ok(MergedSnapshot {
        snapshot: merged,
        conflicts,
    })
}

pub(super) fn record_key(kind: RecordKind, id: &str) -> String {
    format!("{}:{id}", kind.as_str())
}

pub(super) fn stable_record_id(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn metadata_override_record_id(game_id: &str, field_name: &str) -> String {
    stable_record_id(&["metadata_override", game_id, field_name])
}

pub(super) fn external_record_id(
    game_id: &str,
    provider: &str,
    entity_type: &str,
    external_id: &str,
) -> backend::Result<String> {
    Ok(format!(
        "external:{}",
        serde_json::to_string(&serde_json::json!([
            game_id,
            provider,
            entity_type,
            external_id
        ]))
        .map_err(|_| backend::invalid("云同步外部标识无法编码。"))?
    ))
}

pub(super) fn canonical_external_identity(
    raw_provider: &str,
    raw_entity_type: &str,
    raw_external_id: &str,
) -> (String, String, String) {
    let provider = raw_provider.trim().to_ascii_lowercase();
    let entity_type = match provider.as_str() {
        "steam" | "hikarifield" => "store_app",
        "dlsite" => "release",
        _ => raw_entity_type,
    }
    .to_owned();
    let external_id = if provider == "vndb" {
        raw_external_id.trim().to_ascii_lowercase()
    } else if matches!(
        provider.as_str(),
        "steam" | "hikarifield" | "bangumi" | "hikarinagi" | "ymgal"
    ) && raw_external_id
        .trim()
        .bytes()
        .all(|byte| byte.is_ascii_digit())
    {
        raw_external_id
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|value| *value <= i64::MAX as u64)
            .map(|value| value.to_string())
            .unwrap_or_else(|| raw_external_id.trim().to_owned())
    } else {
        raw_external_id.trim().to_owned()
    };
    (provider, entity_type, external_id)
}

pub(super) fn ownership_record_id(
    game_id: &str,
    provider: &str,
    account_id: Option<&str>,
    store_app_id: &str,
) -> backend::Result<String> {
    Ok(format!(
        "ownership:{}",
        serde_json::to_string(&serde_json::json!([
            game_id,
            provider,
            account_id,
            store_app_id
        ]))
        .map_err(|_| backend::invalid("云同步商店拥有关系无法编码。"))?
    ))
}

pub(super) fn correction_record_id(session_id: &str, sequence: u64) -> String {
    stable_record_id(&["play_session_correction", session_id, &sequence.to_string()])
}

pub(super) fn custom_value_record_id(game_id: &str, definition_id: &str) -> String {
    stable_record_id(&["custom_field_value", game_id, definition_id])
}

pub(super) fn value_fingerprint(value: &Value) -> backend::Result<String> {
    serde_json::to_vec(value)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .map_err(|_| backend::invalid("云同步字段无法编码。"))
}

pub(super) fn is_valid_cover_path(path: &str) -> bool {
    let Some(filename) = path.strip_prefix("covers/") else {
        return false;
    };
    if filename.contains(['/', '\\', ':']) {
        return false;
    }
    let Some((stem, extension)) = filename.rsplit_once('.') else {
        return false;
    };
    stem.len() == 64
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && matches!(extension, "jpg" | "png" | "webp" | "gif")
}

pub(super) fn portable_store_app(mut app: Value) -> Value {
    if let Some(object) = app.as_object_mut() {
        object.remove("install_path");
        object.remove("exec_file");
    }
    app
}

pub(super) fn is_shared_setting_key(key: &str) -> bool {
    super::preferences::is_key(key)
}

fn is_legacy_shared_setting_key(key: &str) -> bool {
    super::preferences::is_key(key)
        || key
            .strip_prefix("hikarifield.game.")
            .is_some_and(valid_suffix)
        || key
            .strip_prefix("playtime.corrections.")
            .is_some_and(valid_suffix)
        || [
            "metadata.override_groups.",
            "metadata.field_orders.",
            "metadata.priority.",
            "metadata.generated_title.",
            "metadata.locked.",
        ]
        .iter()
        .any(|prefix| key.strip_prefix(prefix).is_some_and(valid_suffix))
}

fn valid_suffix(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= MAX_ID_CHARS
        && !value.chars().any(char::is_control)
}

fn validate_identity(device_id: &str, device_name: &str) -> backend::Result<()> {
    uuid::Uuid::parse_str(device_id).map_err(|_| backend::invalid("云同步设备标识无效。"))?;
    if device_name.trim().is_empty()
        || device_name.chars().count() > MAX_DEVICE_NAME_CHARS
        || device_name.chars().any(char::is_control)
    {
        return Err(backend::invalid("云同步设备名称无效。"));
    }
    Ok(())
}

fn validate_record(key: &str, record: &SyncRecord, schema_version: u32) -> backend::Result<()> {
    if record.id.is_empty()
        || record.id.chars().count() > MAX_ID_CHARS
        || record.id.chars().any(char::is_control)
        || key != record_key(record.kind, &record.id)
    {
        return Err(backend::invalid("云同步记录标识无效。"));
    }
    if let Some(tombstone) = &record.tombstone {
        validate_version(tombstone)?;
    }
    let legacy = schema_version <= LEGACY_SNAPSHOT_SCHEMA_VERSION;
    if legacy
        && !matches!(
            record.kind,
            RecordKind::Game
                | RecordKind::Metadata
                | RecordKind::Alias
                | RecordKind::Tag
                | RecordKind::GameTag
                | RecordKind::SmartFilter
                | RecordKind::Collection
                | RecordKind::CollectionMember
                | RecordKind::PlaySession
                | RecordKind::Setting
        )
    {
        return Err(backend::invalid("云同步旧快照包含未知记录类型。"));
    }
    for (field, versioned) in &record.fields {
        let allowed = if legacy {
            legacy_allowed_fields(record.kind)
        } else {
            allowed_fields(record.kind)
        };
        if !allowed.contains(&field.as_str()) {
            return Err(backend::invalid("云同步记录包含未批准字段。"));
        }
        validate_version(&versioned.version)?;
        validate_value(
            record.kind,
            field,
            &versioned.value,
            schema_version <= LEGACY_SNAPSHOT_SCHEMA_VERSION,
        )?;
    }
    if record.is_deleted() {
        return Ok(());
    }
    let required = if legacy {
        legacy_required_fields(record.kind)
    } else {
        required_fields(record.kind)
    };
    for field in required {
        if !record
            .fields
            .get(*field)
            .is_some_and(|versioned| !versioned.value.is_null())
        {
            return Err(backend::invalid("云同步记录缺少必填字段。"));
        }
    }
    let required_non_empty = if legacy {
        legacy_required_non_empty_fields(record.kind)
    } else {
        required_non_empty_fields(record.kind)
    };
    for field in required_non_empty {
        if !record
            .value(field)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
        {
            return Err(backend::invalid("云同步必填字符串字段为空。"));
        }
    }
    if record.kind == RecordKind::Setting {
        let key = record
            .value("key")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步设置键无效。"))?;
        let value = record
            .value("value_json")
            .ok_or_else(|| backend::invalid("云同步设置值无效。"))?;
        validate_setting_value(key, value)?;
    }
    if record.kind == RecordKind::Metadata
        && record.value("field_name").and_then(Value::as_str) == Some("cover_path")
        && !record
            .value("value_json")
            .and_then(Value::as_str)
            .is_some_and(is_valid_cover_path)
    {
        return Err(backend::invalid("云同步资料封面路径无效。"));
    }
    if record.kind == RecordKind::Collection {
        let kind = record
            .value("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步分组类型无效。"))?;
        let filter = record.value("smart_filter_id").unwrap_or(&Value::Null);
        if !matches!(kind, "normal" | "smart")
            || (kind == "normal" && !filter.is_null())
            || (kind == "smart" && !filter.is_string())
        {
            return Err(backend::invalid("云同步分组类型与智能筛选不匹配。"));
        }
    }
    if record.kind == RecordKind::PlaySession {
        let started = record
            .value("started_at")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步游玩开始时间无效。"))?;
        let ended = record
            .value("ended_at")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云端只允许同步已结束游玩会话。"))?;
        let started = chrono::DateTime::parse_from_rfc3339(started)
            .map_err(|_| backend::invalid("云同步游玩开始时间无效。"))?;
        let ended = chrono::DateTime::parse_from_rfc3339(ended)
            .map_err(|_| backend::invalid("云同步游玩结束时间无效。"))?;
        if ended < started {
            return Err(backend::invalid("云同步游玩结束时间早于开始时间。"));
        }
    }
    if record.kind == RecordKind::GamePlayerState
        && record.value("game_id").and_then(Value::as_str) != Some(record.id.as_str())
    {
        return Err(backend::invalid("云同步个人状态记录与作品标识不一致。"));
    }
    if record.kind == RecordKind::MetadataPolicy
        && record.value("game_id").and_then(Value::as_str) != Some(record.id.as_str())
    {
        return Err(backend::invalid("云同步资料策略记录与作品标识不一致。"));
    }
    if record.kind == RecordKind::MetadataOverride {
        let game_id = record
            .value("game_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步资料覆盖缺少作品。"))?;
        let field = record
            .value("field_name")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步资料覆盖缺少字段。"))?;
        let expected_id = metadata_override_record_id(game_id, field);
        if record.id != expected_id {
            return Err(backend::invalid("云同步资料覆盖未使用稳定标识。"));
        }
    }
    if record.kind == RecordKind::GameExternalId {
        let game_id = record
            .value("game_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步外部标识缺少作品。"))?;
        let provider = record
            .value("provider")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步外部标识缺少来源。"))?;
        let entity_type = record
            .value("entity_type")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步外部标识缺少类型。"))?;
        let external_id = record
            .value("external_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步外部标识缺少值。"))?;
        let canonical = canonical_external_identity(provider, entity_type, external_id);
        if schema_version == SNAPSHOT_SCHEMA_VERSION
            && (canonical.0 != provider || canonical.1 != entity_type || canonical.2 != external_id)
        {
            return Err(backend::invalid("云同步外部标识未规范化。"));
        }
        if record.id != external_record_id(game_id, provider, entity_type, external_id)? {
            return Err(backend::invalid("云同步外部标识未使用稳定标识。"));
        }
    }
    if record.kind == RecordKind::GameStoreOwnership {
        let game_id = record
            .value("game_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步商店拥有关系缺少作品。"))?;
        let provider = record
            .value("provider")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步商店拥有关系缺少来源。"))?;
        let store_app_id = record
            .value("store_app_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步商店拥有关系缺少应用。"))?;
        let account_id = match record.value("account_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str()),
            Some(_) => return Err(backend::invalid("云同步商店账号标识无效。")),
        };
        if record.id != ownership_record_id(game_id, provider, account_id, store_app_id)? {
            return Err(backend::invalid("云同步商店拥有关系未使用稳定标识。"));
        }
    }
    if record.kind == RecordKind::PlaySessionCorrection {
        let sequence = record
            .value("sequence")
            .and_then(Value::as_u64)
            .ok_or_else(|| backend::invalid("云同步游玩修正序号无效。"))?;
        if sequence == 0 || sequence > u32::MAX as u64 {
            return Err(backend::invalid("云同步游玩修正序号超出范围。"));
        }
        let duration = record
            .value("duration_seconds")
            .and_then(Value::as_u64)
            .ok_or_else(|| backend::invalid("云同步游玩修正时长无效。"))?;
        let previous = record
            .value("previous_seconds")
            .and_then(Value::as_u64)
            .ok_or_else(|| backend::invalid("云同步游玩修正前时长无效。"))?;
        if duration > crate::backend::playtime::MAX_DURATION
            || previous > crate::backend::playtime::MAX_DURATION
        {
            return Err(backend::invalid("云同步游玩修正时长超出范围。"));
        }
        let session_id = record
            .value("session_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步游玩修正缺少会话。"))?;
        let expected_id = correction_record_id(session_id, sequence);
        if record.id != expected_id {
            return Err(backend::invalid("云同步游玩修正未使用稳定标识。"));
        }
    }
    if record.kind == RecordKind::CustomFieldValue {
        let game_id = record
            .value("game_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步自定义字段值缺少作品。"))?;
        let definition_id = record
            .value("definition_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步自定义字段值缺少定义。"))?;
        if !canonical_uuid(definition_id) {
            return Err(backend::invalid("云同步自定义字段定义标识无效。"));
        }
        let expected_id = custom_value_record_id(game_id, definition_id);
        if record.id != expected_id {
            return Err(backend::invalid("云同步自定义字段值未使用稳定标识。"));
        }
    }
    if record.kind == RecordKind::GameStoreOwnership {
        let store_app_id = record
            .value("store_app_id")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步商店应用标识无效。"))?;
        let app_id = record
            .value("app_json")
            .and_then(|app| app.get("id"))
            .and_then(Value::as_i64)
            .ok_or_else(|| backend::invalid("云同步商店应用信息缺少有效标识。"))?;
        if app_id <= 0 || app_id.to_string() != store_app_id {
            return Err(backend::invalid("云同步商店应用标识与信息不一致。"));
        }
    }
    if record.kind == RecordKind::CustomFieldDefinition {
        if !canonical_uuid(&record.id) {
            return Err(backend::invalid("云同步自定义字段定义标识无效。"));
        }
        let value_type = record
            .value("value_type")
            .and_then(Value::as_str)
            .ok_or_else(|| backend::invalid("云同步自定义字段类型无效。"))?;
        let options = record
            .value("options")
            .and_then(Value::as_array)
            .ok_or_else(|| backend::invalid("云同步自定义字段选项无效。"))?;
        let select = matches!(value_type, "single_select" | "multi_select");
        if select != !options.is_empty() {
            return Err(backend::invalid("云同步自定义字段类型与选项不匹配。"));
        }
    }
    Ok(())
}

fn validate_version(version: &Version) -> backend::Result<()> {
    if version.counter == 0
        || version.counter >= u64::MAX - 1
        || uuid::Uuid::parse_str(&version.device_id).is_err()
    {
        return Err(backend::invalid("云同步字段版本无效。"));
    }
    Ok(())
}

fn allowed_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::Game => &[
            "created_at",
            "title",
            "title_zh",
            "title_ja",
            "title_en",
            "description",
            "developer",
            "release_date",
            "cover_path",
        ],
        RecordKind::GamePlayerState => &[
            "game_id",
            "status",
            "is_favorite",
            "is_hidden",
            "user_rating",
            "updated_at",
        ],
        RecordKind::GameExternalId => &[
            "game_id",
            "provider",
            "entity_type",
            "external_id",
            "binding_status",
            "origin",
            "source_url",
            "created_at",
            "updated_at",
        ],
        RecordKind::GameStoreOwnership => &[
            "game_id",
            "external_id_id",
            "provider",
            "store_app_id",
            "account_id",
            "owner_order",
            "ownership_status",
            "app_json",
            "metadata_restored",
            "last_synced_at",
            "created_at",
            "updated_at",
        ],
        RecordKind::Metadata => &[
            "game_id",
            "provider",
            "remote_id",
            "field_name",
            "value_json",
            "source_url",
            "is_user_edited",
            "fetched_at",
        ],
        RecordKind::MetadataOverride => &["game_id", "field_name", "value_json", "updated_at"],
        RecordKind::MetadataPolicy => &[
            "game_id",
            "is_locked",
            "source_priority",
            "field_orders",
            "override_groups",
            "generated_title",
            "updated_at",
        ],
        RecordKind::Alias => &["game_id", "alias", "language", "provider", "created_at"],
        RecordKind::Tag => &["name", "color", "created_at"],
        RecordKind::GameTag => &["game_id", "tag_id", "created_at"],
        RecordKind::SmartFilter => &["name", "query_json", "created_at"],
        RecordKind::Collection => &[
            "name",
            "kind",
            "smart_filter_id",
            "icon",
            "color",
            "cover_path",
            "sort_order",
            "is_hidden",
            "created_at",
        ],
        RecordKind::CollectionMember => &["collection_id", "game_id", "position", "created_at"],
        RecordKind::PlaySession => &[
            "game_id",
            "started_at",
            "ended_at",
            "duration_seconds",
            "origin_kind",
            "origin_device_id",
            "created_at",
            "updated_at",
        ],
        RecordKind::PlaySessionCorrection => &[
            "session_id",
            "sequence",
            "previous_seconds",
            "duration_seconds",
            "reason",
            "corrected_at",
        ],
        RecordKind::CustomFieldDefinition => &[
            "key",
            "name",
            "value_type",
            "options",
            "sort_order",
            "created_at",
            "updated_at",
        ],
        RecordKind::CustomFieldValue => &[
            "game_id",
            "definition_id",
            "value",
            "created_at",
            "updated_at",
        ],
        RecordKind::Setting => &["key", "value_json"],
    }
}

fn legacy_allowed_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::Game => &[
            "created_at",
            "title",
            "title_zh",
            "title_ja",
            "title_en",
            "description",
            "developer",
            "release_date",
            "status",
            "is_favorite",
            "is_hidden",
            "user_rating",
            "cover_path",
        ],
        _ => allowed_fields(kind),
    }
}

fn required_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::Game => &["created_at", "title"],
        RecordKind::GamePlayerState => &[
            "game_id",
            "status",
            "is_favorite",
            "is_hidden",
            "updated_at",
        ],
        RecordKind::GameExternalId => &[
            "game_id",
            "provider",
            "entity_type",
            "external_id",
            "binding_status",
            "origin",
            "created_at",
            "updated_at",
        ],
        RecordKind::GameStoreOwnership => &[
            "game_id",
            "external_id_id",
            "provider",
            "store_app_id",
            "ownership_status",
            "app_json",
            "metadata_restored",
            "last_synced_at",
            "created_at",
            "updated_at",
        ],
        RecordKind::Metadata => &[
            "game_id",
            "provider",
            "field_name",
            "value_json",
            "is_user_edited",
            "fetched_at",
        ],
        RecordKind::MetadataOverride => &["game_id", "field_name", "value_json", "updated_at"],
        RecordKind::MetadataPolicy => &[
            "game_id",
            "is_locked",
            "source_priority",
            "field_orders",
            "override_groups",
            "generated_title",
            "updated_at",
        ],
        RecordKind::Alias => &["game_id", "alias", "language", "provider", "created_at"],
        RecordKind::Tag => &["name", "created_at"],
        RecordKind::GameTag => &["game_id", "tag_id", "created_at"],
        RecordKind::SmartFilter => &["name", "query_json", "created_at"],
        RecordKind::Collection => &["name", "kind", "sort_order", "is_hidden", "created_at"],
        RecordKind::CollectionMember => &["collection_id", "game_id", "position", "created_at"],
        RecordKind::PlaySession => &[
            "game_id",
            "started_at",
            "ended_at",
            "duration_seconds",
            "origin_kind",
            "origin_device_id",
            "created_at",
            "updated_at",
        ],
        RecordKind::PlaySessionCorrection => &[
            "session_id",
            "sequence",
            "previous_seconds",
            "duration_seconds",
            "reason",
            "corrected_at",
        ],
        RecordKind::CustomFieldDefinition => &[
            "key",
            "name",
            "value_type",
            "options",
            "sort_order",
            "created_at",
            "updated_at",
        ],
        RecordKind::CustomFieldValue => &[
            "game_id",
            "definition_id",
            "value",
            "created_at",
            "updated_at",
        ],
        RecordKind::Setting => &["key", "value_json"],
    }
}

fn legacy_required_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::Game => &["created_at", "title", "status", "is_favorite", "is_hidden"],
        RecordKind::PlaySession => &[
            "game_id",
            "started_at",
            "ended_at",
            "duration_seconds",
            "created_at",
        ],
        _ => required_fields(kind),
    }
}

fn required_non_empty_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::Game => &["title"],
        RecordKind::GamePlayerState => &["game_id", "status"],
        RecordKind::GameExternalId => &[
            "game_id",
            "provider",
            "entity_type",
            "external_id",
            "binding_status",
            "origin",
        ],
        RecordKind::GameStoreOwnership => &[
            "game_id",
            "external_id_id",
            "provider",
            "store_app_id",
            "ownership_status",
        ],
        RecordKind::Metadata => &["game_id", "provider", "field_name", "fetched_at"],
        RecordKind::MetadataOverride => &["game_id", "field_name", "updated_at"],
        RecordKind::MetadataPolicy => &["game_id", "updated_at"],
        // Older databases can legitimately contain an empty language or source
        // on an alias. The base schema does not require those values, so cloud
        // sync must not reject the library before it can be exported.
        RecordKind::Alias => &["game_id", "alias"],
        RecordKind::Tag => &["name"],
        RecordKind::GameTag => &["game_id", "tag_id"],
        RecordKind::SmartFilter => &["name"],
        RecordKind::Collection => &["name", "kind"],
        RecordKind::CollectionMember => &["collection_id", "game_id"],
        RecordKind::PlaySession => &[
            "game_id",
            "started_at",
            "ended_at",
            "origin_kind",
            "origin_device_id",
        ],
        // `sequence` is validated as a positive integer by `validate_value`.
        // The non-empty string set must only contain string-valued fields.
        RecordKind::PlaySessionCorrection => &["session_id", "reason", "corrected_at"],
        RecordKind::CustomFieldDefinition => {
            &["key", "name", "value_type", "created_at", "updated_at"]
        }
        RecordKind::CustomFieldValue => &["game_id", "definition_id", "created_at", "updated_at"],
        RecordKind::Setting => &["key"],
    }
}

fn legacy_required_non_empty_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::PlaySession => &["game_id", "started_at", "ended_at"],
        _ => required_non_empty_fields(kind),
    }
}

fn validate_value(
    kind: RecordKind,
    field: &str,
    value: &Value,
    legacy: bool,
) -> backend::Result<()> {
    match (kind, field) {
        (_, "created_at") => timestamp(value),
        (_, "updated_at")
        | (RecordKind::Metadata, "fetched_at")
        | (RecordKind::GameStoreOwnership, "last_synced_at")
        | (RecordKind::PlaySessionCorrection, "corrected_at") => timestamp(value),
        (RecordKind::Game, "title") => non_empty_string(value, 200),
        (RecordKind::Game, "title_zh" | "title_ja" | "title_en" | "developer" | "release_date")
        | (RecordKind::Game, "cover_path")
        | (RecordKind::Collection, "name" | "kind" | "smart_filter_id" | "icon" | "color")
        | (RecordKind::Collection, "cover_path")
        | (
            RecordKind::Metadata,
            "game_id" | "provider" | "remote_id" | "field_name" | "source_url",
        )
        | (RecordKind::Alias, "game_id" | "alias" | "language" | "provider")
        | (RecordKind::Tag, "name" | "color")
        | (RecordKind::GameTag, "game_id" | "tag_id")
        | (RecordKind::SmartFilter, "name")
        | (RecordKind::CollectionMember, "collection_id" | "game_id")
        | (RecordKind::PlaySession, "game_id" | "started_at" | "ended_at" | "origin_kind")
        | (RecordKind::PlaySession, "origin_device_id")
        | (
            RecordKind::GamePlayerState
            | RecordKind::GameExternalId
            | RecordKind::GameStoreOwnership
            | RecordKind::MetadataOverride
            | RecordKind::MetadataPolicy
            | RecordKind::PlaySessionCorrection
            | RecordKind::CustomFieldValue,
            "game_id" | "provider" | "entity_type" | "external_id" | "binding_status" | "origin"
            | "source_url" | "external_id_id" | "store_app_id" | "account_id" | "ownership_status"
            | "field_name" | "session_id" | "definition_id",
        )
        | (RecordKind::Setting, "key") => nullable_string(value, 16_384),
        (RecordKind::Game, "description") => nullable_string(value, 100_000),
        (RecordKind::PlaySessionCorrection, "reason") => {
            if value
                .as_str()
                .is_some_and(|reason| !reason.trim().is_empty() && reason.chars().count() <= 500)
            {
                Ok(())
            } else {
                Err(backend::invalid("云同步游玩修正原因无效。"))
            }
        }
        (RecordKind::Game | RecordKind::GamePlayerState, "status") => {
            let status = value
                .as_str()
                .ok_or_else(|| backend::invalid("云同步作品状态无效。"))?;
            if ![
                "not_started",
                "playing",
                "paused",
                "completed",
                "dropped",
                "pending_confirmation",
            ]
            .contains(&status)
            {
                return Err(backend::invalid("云同步作品状态无效。"));
            }
            Ok(())
        }
        (RecordKind::Game | RecordKind::GamePlayerState, "is_favorite" | "is_hidden")
        | (RecordKind::Metadata, "is_user_edited")
        | (RecordKind::Collection, "is_hidden")
        | (RecordKind::GameStoreOwnership, "metadata_restored")
        | (RecordKind::MetadataPolicy, "is_locked" | "generated_title") => {
            if value.is_boolean() {
                Ok(())
            } else {
                Err(backend::invalid("云同步布尔字段无效。"))
            }
        }
        (RecordKind::Game | RecordKind::GamePlayerState, "user_rating") => match value {
            Value::Null => Ok(()),
            Value::Number(number)
                if number
                    .as_f64()
                    .is_some_and(|rating| (0.0..=10.0).contains(&rating)) =>
            {
                Ok(())
            }
            _ => Err(backend::invalid("云同步评分无效。")),
        },
        (RecordKind::Collection, "sort_order")
        | (RecordKind::CollectionMember, "position")
        | (RecordKind::GameStoreOwnership, "owner_order")
        | (
            RecordKind::PlaySessionCorrection,
            "sequence" | "previous_seconds" | "duration_seconds",
        )
        | (RecordKind::CustomFieldDefinition, "sort_order") => {
            if value.as_u64().is_some() {
                Ok(())
            } else {
                Err(backend::invalid("云同步排序值无效。"))
            }
        }
        (RecordKind::PlaySession, "duration_seconds") => {
            if value.as_u64().is_some() {
                Ok(())
            } else {
                Err(backend::invalid("云同步游玩时长无效。"))
            }
        }
        (RecordKind::Metadata, "value_json")
        | (RecordKind::MetadataOverride, "value_json")
        | (RecordKind::SmartFilter, "query_json")
        | (RecordKind::CustomFieldValue, "value")
        | (RecordKind::Setting, "value_json") => Ok(()),
        (RecordKind::MetadataPolicy, "source_priority" | "override_groups") => {
            validate_string_array(value, true)
        }
        (RecordKind::MetadataPolicy, "field_orders") => validate_field_orders(value),
        (RecordKind::GameStoreOwnership, "app_json") => {
            if value.is_object()
                && value.get("install_path").is_none()
                && value.get("exec_file").is_none()
            {
                Ok(())
            } else {
                Err(backend::invalid(
                    "云同步商店应用信息必须是对象且不能包含设备私有路径。",
                ))
            }
        }
        (RecordKind::CustomFieldDefinition, "key") => {
            if value.as_str().is_some_and(|key| {
                key.len() == 38
                    && key.starts_with("field_")
                    && key[6..]
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }) {
                Ok(())
            } else {
                Err(backend::invalid("云同步自定义字段键无效。"))
            }
        }
        (RecordKind::CustomFieldDefinition, "name") => {
            if value.as_str().is_some_and(|name| {
                !name.trim().is_empty()
                    && name.chars().count() <= 80
                    && !name.contains('\0')
                    && name == name.trim()
            }) {
                Ok(())
            } else {
                Err(backend::invalid("云同步自定义字段名称无效。"))
            }
        }
        (RecordKind::CustomFieldDefinition, "value_type") => {
            if value.as_str().is_some_and(|value| {
                matches!(
                    value,
                    "text" | "number" | "boolean" | "date" | "single_select" | "multi_select"
                )
            }) {
                Ok(())
            } else {
                Err(backend::invalid("云同步自定义字段类型无效。"))
            }
        }
        (RecordKind::CustomFieldDefinition, "options") => validate_custom_options(value),
        _ => Err(backend::invalid("云同步字段类型无效。")),
    }?;

    if field == "cover_path" && !value.is_null() {
        let path = value
            .as_str()
            .ok_or_else(|| backend::invalid("云同步封面路径无效。"))?;
        if !path.is_empty() && !is_valid_cover_path(path) {
            return Err(backend::invalid("云同步封面路径无效。"));
        }
    }
    if kind == RecordKind::Metadata
        && field == "field_name"
        && !value.as_str().is_some_and(valid_metadata_field)
    {
        return Err(backend::invalid("云同步资料字段未获批准。"));
    }
    if kind == RecordKind::Metadata
        && field == "value_json"
        && record_metadata_cover_path(value).is_some_and(|path| !is_valid_cover_path(path))
    {
        return Err(backend::invalid("云同步资料封面路径无效。"));
    }
    if kind == RecordKind::MetadataOverride
        && field == "field_name"
        && !value
            .as_str()
            .is_some_and(|name| !name.trim().is_empty() && name.chars().count() <= 128)
    {
        return Err(backend::invalid("云同步资料覆盖字段名称无效。"));
    }
    if kind == RecordKind::MetadataOverride
        && field == "value_json"
        && record_metadata_cover_path(value).is_some_and(|path| !is_valid_cover_path(path))
    {
        return Err(backend::invalid("云同步资料覆盖封面路径无效。"));
    }
    if kind == RecordKind::MetadataOverride
        && field == "value_json"
        && record_metadata_cover_path(value).is_none()
        && value
            .as_str()
            .is_some_and(|path| path.starts_with("covers/") && !is_valid_cover_path(path))
    {
        return Err(backend::invalid("云同步资料覆盖封面路径无效。"));
    }
    if kind == RecordKind::Setting
        && field == "key"
        && !value.as_str().is_some_and(|key| {
            if legacy {
                is_legacy_shared_setting_key(key)
            } else {
                is_shared_setting_key(key)
            }
        })
    {
        return Err(backend::invalid("云同步设置键未获批准。"));
    }
    if kind == RecordKind::SmartFilter && field == "query_json" {
        let query: crate::domain::models::GameQuery = serde_json::from_value(value.clone())
            .map_err(|_| backend::invalid("云同步智能筛选查询无效。"))?;
        super::super::library::validate_query(&query)?;
        if query.collection_id.is_some() {
            return Err(backend::invalid("云同步智能筛选不能引用分组。"));
        }
    }
    if kind == RecordKind::GameExternalId {
        if field == "provider"
            && !value
                .as_str()
                .is_some_and(|provider| !provider.trim().is_empty() && provider.len() <= 80)
        {
            return Err(backend::invalid("云同步外部资料来源无效。"));
        }
        if field == "entity_type"
            && !value
                .as_str()
                .is_some_and(|value| matches!(value, "work" | "release" | "store_app"))
        {
            return Err(backend::invalid("云同步外部标识类型无效。"));
        }
        if field == "binding_status"
            && !value
                .as_str()
                .is_some_and(|value| matches!(value, "confirmed" | "conflict"))
        {
            return Err(backend::invalid("云同步外部标识状态无效。"));
        }
        if field == "origin"
            && !value.as_str().is_some_and(|value| {
                matches!(
                    value,
                    "manual" | "import" | "mapping" | "account_sync" | "legacy_migration"
                )
            })
        {
            return Err(backend::invalid("云同步外部标识来源无效。"));
        }
    }
    if kind == RecordKind::GameStoreOwnership
        && field == "ownership_status"
        && !value
            .as_str()
            .is_some_and(|value| matches!(value, "owned" | "not_owned" | "unknown"))
    {
        return Err(backend::invalid("云同步商店拥有状态无效。"));
    }
    if kind == RecordKind::PlaySession
        && field == "origin_kind"
        && !value
            .as_str()
            .is_some_and(|value| matches!(value, "automatic" | "manual_entry" | "external_import"))
    {
        return Err(backend::invalid("云同步游玩来源无效。"));
    }
    if kind == RecordKind::PlaySessionCorrection
        && field == "reason"
        && !value.as_str().is_some_and(|reason| {
            !reason.trim().is_empty()
                && reason.chars().count() <= 500
                && !reason.chars().any(char::is_control)
        })
    {
        return Err(backend::invalid("云同步游玩修正原因无效。"));
    }
    Ok(())
}

fn validate_string_array(value: &Value, unique: bool) -> backend::Result<()> {
    let values = value
        .as_array()
        .ok_or_else(|| backend::invalid("云同步资料策略必须是数组。"))?;
    let mut seen = BTreeSet::new();
    for value in values {
        let Some(value) = value.as_str().filter(|value| !value.trim().is_empty()) else {
            return Err(backend::invalid("云同步资料策略数组包含无效值。"));
        };
        if unique && !seen.insert(value) {
            return Err(backend::invalid("云同步资料策略数组包含重复值。"));
        }
    }
    Ok(())
}

fn validate_field_orders(value: &Value) -> backend::Result<()> {
    let orders = value
        .as_object()
        .ok_or_else(|| backend::invalid("云同步资料字段顺序必须是对象。"))?;
    for (field, value) in orders {
        if field.trim().is_empty() {
            return Err(backend::invalid("云同步资料字段顺序包含空字段。"));
        }
        validate_string_array(value, true)?;
    }
    Ok(())
}

fn validate_custom_options(value: &Value) -> backend::Result<()> {
    let options = value
        .as_array()
        .ok_or_else(|| backend::invalid("云同步自定义字段选项必须是数组。"))?;
    if options.len() > 100 {
        return Err(backend::invalid("云同步自定义字段选项过多。"));
    }
    let mut ids = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for option in options {
        let Some(option) = option.as_object() else {
            return Err(backend::invalid("云同步自定义字段选项无效。"));
        };
        let id = option.get("id").and_then(Value::as_str).unwrap_or_default();
        let raw_label = option
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let label = raw_label.trim();
        if option.len() != 2
            || !option.contains_key("id")
            || !option.contains_key("label")
            || !canonical_uuid(id)
        {
            return Err(backend::invalid("云同步自定义字段选项标识无效。"));
        }
        if label.is_empty()
            || label.chars().count() > 80
            || label.contains('\0')
            || label != raw_label
        {
            return Err(backend::invalid("云同步自定义字段选项名称无效。"));
        }
        if !ids.insert(id.to_owned()) || !labels.insert(label.to_lowercase()) {
            return Err(backend::invalid("云同步自定义字段选项重复。"));
        }
    }
    Ok(())
}

fn timestamp(value: &Value) -> backend::Result<()> {
    let text = value
        .as_str()
        .ok_or_else(|| backend::invalid("云同步时间字段无效。"))?;
    if !text.ends_with('Z') {
        return Err(backend::invalid("云同步时间必须使用 UTC。"));
    }
    chrono::DateTime::parse_from_rfc3339(text)
        .map_err(|_| backend::invalid("云同步时间字段无效。"))?;
    Ok(())
}

fn canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
}

fn validate_setting_value(key: &str, value: &Value) -> backend::Result<()> {
    if super::preferences::is_key(key) {
        return super::preferences::validate(key, value);
    } else if key.starts_with("metadata.override_groups.") {
        serde_json::from_value::<Vec<String>>(value.clone())
            .map_err(|_| backend::invalid("云同步资料覆盖组无效。"))?;
    } else if key.starts_with("metadata.field_orders.") {
        serde_json::from_value::<BTreeMap<String, Vec<String>>>(value.clone())
            .map_err(|_| backend::invalid("云同步资料字段顺序无效。"))?;
    } else if key.starts_with("playtime.corrections.") {
        let corrections: Vec<crate::backend::playtime::Correction> =
            serde_json::from_value(value.clone())
                .map_err(|_| backend::invalid("云同步游玩修正记录无效。"))?;
        if corrections.len() > 32 {
            return Err(backend::invalid("云同步游玩修正记录无效。"));
        }
        for correction in corrections {
            crate::backend::playtime::validate_correction(
                &crate::backend::playtime::CorrectSessionRequest {
                    session_id: String::new(),
                    expected_duration_seconds: correction.previous_seconds,
                    duration_seconds: correction.duration_seconds,
                    reason: correction.reason,
                    confirmed: true,
                },
            )?;
            if chrono::DateTime::parse_from_rfc3339(&correction.corrected_at).is_err() {
                return Err(backend::invalid("云同步游玩修正记录无效。"));
            }
        }
    } else {
        let raw =
            serde_json::to_string(value).map_err(|_| backend::invalid("云同步设置值无法编码。"))?;
        crate::backend::application_backup::validate_persistent_setting(key, &raw)?;
    }
    Ok(())
}

fn non_empty_string(value: &Value, max: usize) -> backend::Result<()> {
    if value
        .as_str()
        .is_some_and(|text| !text.trim().is_empty() && text.chars().count() <= max)
    {
        Ok(())
    } else {
        Err(backend::invalid("云同步字符串字段无效。"))
    }
}

fn nullable_string(value: &Value, max: usize) -> backend::Result<()> {
    if value.is_null()
        || value.as_str().is_some_and(|text| {
            text.chars().count() <= max
                && !text.chars().any(|character| {
                    character.is_control() && !matches!(character, '\t' | '\r' | '\n')
                })
        })
    {
        Ok(())
    } else {
        Err(backend::invalid("云同步字符串字段无效。"))
    }
}

fn valid_metadata_field(value: &str) -> bool {
    matches!(
        value,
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

fn record_metadata_cover_path(value: &Value) -> Option<&str> {
    value.as_str().filter(|path| path.starts_with("covers/"))
}

fn metadata_identity_conflicts(snapshot: &Snapshot) -> usize {
    let mut identities: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for record in snapshot
        .records
        .values()
        .filter(|record| !record.is_deleted())
    {
        if record.kind != RecordKind::Metadata {
            continue;
        }
        let Some(game_id) = record.value("game_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(provider) = record.value("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(remote_id) = record
            .value("remote_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        else {
            continue;
        };
        identities
            .entry((provider.to_owned(), remote_id.to_owned()))
            .or_default()
            .insert(game_id.to_owned());
    }
    identities.values().filter(|games| games.len() > 1).count()
}

fn normalize_delete_wins(snapshot: &mut Snapshot) -> usize {
    let active_games = active_ids(snapshot, RecordKind::Game);
    let active_tags = active_ids(snapshot, RecordKind::Tag);
    let active_sessions = active_ids(snapshot, RecordKind::PlaySession);
    let active_custom_fields = active_ids(snapshot, RecordKind::CustomFieldDefinition);
    let external_games = snapshot
        .records
        .values()
        .filter(|record| record.kind == RecordKind::GameExternalId && !record.is_deleted())
        .filter_map(|record| {
            record
                .value("game_id")
                .and_then(Value::as_str)
                .map(|game_id| (record.id.clone(), game_id.to_owned()))
        })
        .collect::<BTreeMap<_, _>>();
    let active_filters = snapshot
        .records
        .values()
        .filter(|record| {
            record.kind == RecordKind::SmartFilter
                && !record.is_deleted()
                && smart_filter_uses_tags(record, &active_tags)
        })
        .map(|record| record.id.clone())
        .collect::<BTreeSet<_>>();
    let active_collections = snapshot
        .records
        .values()
        .filter(|record| record.kind == RecordKind::Collection && !record.is_deleted())
        .filter(|record| {
            record
                .value("smart_filter_id")
                .and_then(Value::as_str)
                .is_none_or(|id| active_filters.contains(id))
        })
        .map(|record| record.id.clone())
        .collect::<BTreeSet<_>>();
    let active_normal_collections = snapshot
        .records
        .values()
        .filter(|record| {
            record.kind == RecordKind::Collection
                && !record.is_deleted()
                && record.value("kind").and_then(Value::as_str) == Some("normal")
        })
        .map(|record| record.id.clone())
        .filter(|id| active_collections.contains(id))
        .collect::<BTreeSet<_>>();
    let mut external_identities: ExternalIdentityConflicts = BTreeMap::new();
    for record in snapshot
        .records
        .values()
        .filter(|record| record.kind == RecordKind::GameExternalId && !record.is_deleted())
    {
        let Some(provider) = record.value("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(entity_type) = record.value("entity_type").and_then(Value::as_str) else {
            continue;
        };
        let Some(external_id) = record.value("external_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(game_id) = record.value("game_id").and_then(Value::as_str) else {
            continue;
        };
        let entry = external_identities
            .entry((
                provider.to_owned(),
                entity_type.to_owned(),
                external_id.to_owned(),
            ))
            .or_default();
        entry.0.insert(game_id.to_owned());
        entry.1.push(record.id.clone());
    }
    let external_conflict_groups = external_identities
        .values()
        .filter(|(games, _)| games.len() > 1)
        .count();
    for (games, record_ids) in external_identities.values() {
        if games.len() < 2 {
            continue;
        }
        for record_id in record_ids {
            if let Some(record) = snapshot
                .records
                .get_mut(&record_key(RecordKind::GameExternalId, record_id))
            {
                if let Some(status) = record.fields.get_mut("binding_status") {
                    if status.value.as_str() != Some("conflict") {
                        // A derived conflict must not rewrite a value under its
                        // existing version. Bump it so an unnormalized device
                        // snapshot at the original version cannot trip the
                        // same-version/different-value guard during merge.
                        status.version.counter = status.version.counter.saturating_add(1);
                        status.value = Value::String("conflict".into());
                    }
                }
            }
        }
    }

    let mut suppressed = external_conflict_groups;
    for record in snapshot.records.values_mut() {
        let missing_game = matches!(
            record.kind,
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
                | RecordKind::CustomFieldValue
        ) && record
            .value("game_id")
            .and_then(Value::as_str)
            .is_some_and(|id| !active_games.contains(id));
        let missing_tag = record.kind == RecordKind::GameTag
            && record
                .value("tag_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !active_tags.contains(id));
        let missing_collection = record.kind == RecordKind::CollectionMember
            && record
                .value("collection_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !active_normal_collections.contains(id));
        let missing_filter = record.kind == RecordKind::Collection
            && record
                .value("smart_filter_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !active_filters.contains(id));
        let missing_filter_tag =
            record.kind == RecordKind::SmartFilter && !smart_filter_uses_tags(record, &active_tags);
        let missing_session = record.kind == RecordKind::PlaySessionCorrection
            && record
                .value("session_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !active_sessions.contains(id));
        let missing_custom_definition = record.kind == RecordKind::CustomFieldValue
            && record
                .value("definition_id")
                .and_then(Value::as_str)
                .is_some_and(|id| !active_custom_fields.contains(id));
        let missing_external_binding = record.kind == RecordKind::GameStoreOwnership
            && record
                .value("external_id_id")
                .and_then(Value::as_str)
                .is_none_or(|external_id| {
                    external_games.get(external_id).map(String::as_str)
                        != record.value("game_id").and_then(Value::as_str)
                });
        let missing_setting_parent = record.kind == RecordKind::Setting
            && record
                .value("key")
                .and_then(Value::as_str)
                .is_some_and(|key| {
                    key.strip_prefix("playtime.corrections.")
                        .is_some_and(|id| !active_sessions.contains(id))
                        || [
                            "metadata.override_groups.",
                            "metadata.field_orders.",
                            "metadata.priority.",
                            "metadata.generated_title.",
                            "metadata.locked.",
                        ]
                        .iter()
                        .filter_map(|prefix| key.strip_prefix(prefix))
                        .any(|id| !active_games.contains(id))
                });
        if (missing_game
            || missing_tag
            || missing_collection
            || missing_filter
            || missing_filter_tag
            || missing_session
            || missing_custom_definition
            || missing_external_binding
            || missing_setting_parent)
            && !record.is_deleted()
        {
            let version = record.max_version().cloned();
            record.tombstone = version;
            suppressed += 1;
        }
    }
    suppressed
}

fn smart_filter_uses_tags(record: &SyncRecord, active_tags: &BTreeSet<String>) -> bool {
    let Some(query) = record.value("query_json") else {
        return false;
    };
    let Ok(query) = serde_json::from_value::<crate::domain::models::GameQuery>(query.clone())
    else {
        return false;
    };
    query
        .tag_ids
        .iter()
        .all(|tag_id| active_tags.contains(tag_id))
}

fn active_ids(snapshot: &Snapshot, kind: RecordKind) -> BTreeSet<String> {
    snapshot
        .records
        .values()
        .filter(|record| record.kind == kind && !record.is_deleted())
        .map(|record| record.id.clone())
        .collect()
}
