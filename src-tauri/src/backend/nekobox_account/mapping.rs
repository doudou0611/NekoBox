use super::types::UserProfile;
use crate::backend::{self, Result};
use crate::database::{
    cloud_sync::{RecordKind, Snapshot, SyncRecord, Version as SnapshotVersion, VersionedValue},
    hosted_sync::{self, HostedSyncState},
};
use nekobox_account_sync_core::{
    canonical_bytes, Field as AccountField, Operation as AccountOperation, Record as AccountRecord,
    RecordKind as AccountRecordKind, Version as AccountVersion,
};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub(crate) struct CurrentRecord {
    pub key: String,
    pub id: String,
    pub kind: AccountRecordKind,
    pub fields: BTreeMap<String, Value>,
    pub deleted: Option<SnapshotVersion>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CurrentProjection {
    pub records: BTreeMap<String, CurrentRecord>,
}

pub(crate) fn projection_from_snapshot(snapshot: &Snapshot) -> Result<CurrentProjection> {
    snapshot.validate()?;
    let mut projection = CurrentProjection::default();
    for (key, record) in &snapshot.records {
        let kind = account_kind(record.kind)?;
        let current = CurrentRecord {
            key: key.clone(),
            id: record.id.clone(),
            kind,
            fields: record
                .fields
                .iter()
                .map(|(field, value)| (field.clone(), value.value.clone()))
                .collect(),
            deleted: record.tombstone.clone(),
        };
        projection.records.insert(key.clone(), current);
    }
    Ok(projection)
}

pub(crate) fn candidate_records(
    projection: &CurrentProjection,
    _device_id: &str,
    clock: &AccountVersion,
    now_ms: i64,
) -> Result<(Vec<AccountRecord>, AccountVersion)> {
    let mut next_clock = clock.clone();
    let mut records = Vec::with_capacity(projection.records.len());
    for current in projection.records.values() {
        let version = next_clock
            .tick(now_ms, None)
            .map_err(|_| backend::invalid("NekoBox 账号同步逻辑时钟已达到上限。"))?;
        next_clock = version.clone();
        let fields = current
            .fields
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    AccountField {
                        value: value.clone(),
                        version: version.clone(),
                    },
                )
            })
            .collect();
        let deleted = current.deleted.as_ref().map(|_| version.clone());
        let record = AccountRecord {
            id: current.id.clone(),
            kind: current.kind,
            fields,
            deleted,
        };
        record
            .validate(now_ms)
            .map_err(|_| backend::invalid("本地资料包含 NekoBox 账号同步不支持或异常的字段。"))?;
        records.push(record);
    }
    Ok((records, next_clock))
}

fn semantic_value(kind: AccountRecordKind, name: &str, value: &Value) -> Value {
    let mut v = value.clone();
    if matches!(
        kind,
        AccountRecordKind::SupplementalDocument | AccountRecordKind::SupplementalLink
    ) && matches!(name, "snapshot" | "link")
    {
        if let Some(o) = v.as_object_mut() {
            o.remove("version");
            o.remove("tombstone");
            o.remove("document_hash");
        }
        if let Some(media) = v.get_mut("media").and_then(Value::as_array_mut) {
            for d in media {
                if let Some(o) = d.as_object_mut() {
                    o.remove("remote_available");
                }
            }
        }
    }
    v
}

pub(crate) fn queue_local_changes(
    state: &mut HostedSyncState,
    projection: &CurrentProjection,
    now_ms: i64,
) -> Result<usize> {
    let mut queued = 0usize;
    for current in projection.records.values() {
        let known = state.known.get(&current.key).cloned();
        let mut changed_fields = BTreeMap::new();
        for (name, value) in &current.fields {
            let changed = known
                .as_ref()
                .and_then(|record| record.fields.get(name))
                .is_none_or(|known| {
                    canonical_bytes(&semantic_value(current.kind, name, &known.value))
                        .ok()
                        .zip(canonical_bytes(&semantic_value(current.kind, name, value)).ok())
                        .is_none_or(|(known, value)| known != value)
                });
            if changed {
                changed_fields.insert(name.clone(), value.clone());
            }
        }
        let deletion_changed = current.deleted.is_some()
            && known.as_ref().is_none_or(|record| record.deleted.is_none());
        if changed_fields.is_empty() && !deletion_changed {
            continue;
        }

        if current.kind == AccountRecordKind::Setting {
            if let Some(key) = current.fields.get("key") {
                changed_fields
                    .entry("key".into())
                    .or_insert_with(|| key.clone());
            }
        }
        let version = state
            .clock
            .tick(now_ms, None)
            .map_err(|_| backend::invalid("NekoBox 账号同步逻辑时钟已达到上限。"))?;
        state.clock = version.clone();
        state.observe_version(&version);

        let fields = changed_fields
            .into_iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    AccountField {
                        value,
                        version: AccountVersion {
                            wall_ms: state
                                .edit_times
                                .get(&format!("{}:{name}", current.key))
                                .copied()
                                .unwrap_or(version.wall_ms),
                            ..version.clone()
                        },
                    },
                )
            })
            .collect();
        let record = AccountRecord {
            id: current.id.clone(),
            kind: current.kind,
            fields,
            deleted: deletion_changed.then(|| AccountVersion {
                wall_ms: state
                    .edit_times
                    .get(&format!("{}:__deleted", current.key))
                    .copied()
                    .unwrap_or(version.wall_ms),
                ..version.clone()
            }),
        };
        record
            .validate(now_ms)
            .map_err(|_| backend::invalid("本地资料包含 NekoBox 账号同步不支持或异常的字段。"))?;

        let target = state
            .known
            .entry(current.key.clone())
            .or_insert_with(|| AccountRecord {
                id: current.id.clone(),
                kind: current.kind,
                fields: BTreeMap::new(),
                deleted: None,
            });
        for (name, field) in &record.fields {
            target.fields.insert(name.clone(), field.clone());
        }
        if let Some(deleted) = &record.deleted {
            target.deleted = Some(deleted.clone());
        }
        state.outbox.push(AccountOperation {
            operation_id: backend::id(),
            device_id: state.device_id.clone(),
            record,
        });
        queued = queued.saturating_add(1);
    }
    Ok(queued)
}

pub(crate) fn snapshot_from_remote(
    records: &[AccountRecord],
    device_id: &str,
    device_name: &str,
) -> Result<Option<Snapshot>> {
    if records.is_empty() {
        return Ok(None);
    }
    let mut snapshot = Snapshot::empty(device_id, device_name);
    for record in records {
        if matches!(
            record.kind,
            AccountRecordKind::SupplementalDocument | AccountRecordKind::SupplementalLink
        ) {
            continue;
        }
        if matches!(
            record.kind,
            AccountRecordKind::Metadata | AccountRecordKind::MetadataOverride
        ) && record
            .fields
            .get("field_name")
            .and_then(|f| f.value.as_str())
            == Some("cover_path")
            && record
                .fields
                .get("value_json")
                .is_none_or(|f| f.value.is_null())
        {
            continue;
        }
        let kind = snapshot_kind(record.kind)?;
        let fields = record
            .fields
            .iter()
            .map(|(name, field)| {
                (
                    name.clone(),
                    VersionedValue {
                        version: local_version(&field.version),
                        value: field.value.clone(),
                    },
                )
            })
            .collect();
        let key = format!("{}:{}", kind.as_str(), record.id);
        snapshot.records.insert(
            key,
            SyncRecord {
                kind,
                id: record.id.clone(),
                fields,
                tombstone: record.deleted.as_ref().map(local_version),
            },
        );
    }
    snapshot.validate()?;
    Ok(Some(snapshot))
}

pub(crate) fn merge_known(state: &mut HostedSyncState, records: &[AccountRecord]) {
    for incoming in records {
        let key = hosted_sync::record_key(incoming);
        let merged = state
            .known
            .get(&key)
            .and_then(|existing| nekobox_account_sync_core::merge(existing, incoming).ok())
            .unwrap_or_else(|| incoming.clone());
        for field in incoming.fields.values() {
            state.observe_version(&field.version);
        }
        if let Some(version) = &incoming.deleted {
            state.observe_version(version);
        }
        state.known.insert(key, merged);
    }
}

pub(crate) fn read_profile(profile: &UserProfile) -> Result<()> {
    if profile.id.trim().is_empty()
        || profile.id.len() > 512
        || profile.username.trim().is_empty()
        || profile.username.len() > 256
        || !matches!(profile.role.as_str(), "user" | "admin")
        || !matches!(profile.status.as_str(), "active" | "disabled" | "suspended")
    {
        return Err(backend::ServiceError(
            crate::domain::protocol::ErrorCode::InvalidResponse,
            "NekoBox 账号资料响应无效。",
        ));
    }
    Ok(())
}

pub(crate) fn local_version(version: &AccountVersion) -> SnapshotVersion {
    SnapshotVersion {
        // Account timestamps retain wall-clock order in the existing v3 model,
        // whose version has no wall_ms field of its own.
        counter: (version.wall_ms.max(0) as u64)
            .saturating_mul(1_000_000)
            .saturating_add(version.counter.min(999_999)),
        device_id: version.device_id.clone(),
    }
}

pub(crate) fn account_kind(kind: RecordKind) -> Result<AccountRecordKind> {
    match kind {
        RecordKind::Game => Ok(AccountRecordKind::Game),
        RecordKind::GamePlayerState => Ok(AccountRecordKind::GamePlayerState),
        RecordKind::GameExternalId => Ok(AccountRecordKind::GameExternalId),
        RecordKind::GameStoreOwnership => Ok(AccountRecordKind::GameStoreOwnership),
        RecordKind::Metadata => Ok(AccountRecordKind::Metadata),
        RecordKind::MetadataOverride => Ok(AccountRecordKind::MetadataOverride),
        RecordKind::MetadataPolicy => Ok(AccountRecordKind::MetadataPolicy),
        RecordKind::Alias => Ok(AccountRecordKind::Alias),
        RecordKind::Tag => Ok(AccountRecordKind::Tag),
        RecordKind::GameTag => Ok(AccountRecordKind::GameTag),
        RecordKind::SmartFilter => Ok(AccountRecordKind::SmartFilter),
        RecordKind::Collection => Ok(AccountRecordKind::Collection),
        RecordKind::CollectionMember => Ok(AccountRecordKind::CollectionMember),
        RecordKind::PlaySession => Ok(AccountRecordKind::PlaySession),
        RecordKind::PlaySessionCorrection => Ok(AccountRecordKind::PlaySessionCorrection),
        RecordKind::CustomFieldDefinition => Ok(AccountRecordKind::CustomFieldDefinition),
        RecordKind::CustomFieldValue => Ok(AccountRecordKind::CustomFieldValue),
        RecordKind::Setting => Ok(AccountRecordKind::Setting),
    }
}

fn snapshot_kind(kind: AccountRecordKind) -> Result<RecordKind> {
    match kind {
        AccountRecordKind::Game => Ok(RecordKind::Game),
        AccountRecordKind::GamePlayerState => Ok(RecordKind::GamePlayerState),
        AccountRecordKind::GameExternalId => Ok(RecordKind::GameExternalId),
        AccountRecordKind::GameStoreOwnership => Ok(RecordKind::GameStoreOwnership),
        AccountRecordKind::Metadata => Ok(RecordKind::Metadata),
        AccountRecordKind::MetadataOverride => Ok(RecordKind::MetadataOverride),
        AccountRecordKind::MetadataPolicy => Ok(RecordKind::MetadataPolicy),
        AccountRecordKind::Alias => Ok(RecordKind::Alias),
        AccountRecordKind::Tag => Ok(RecordKind::Tag),
        AccountRecordKind::GameTag => Ok(RecordKind::GameTag),
        AccountRecordKind::SmartFilter => Ok(RecordKind::SmartFilter),
        AccountRecordKind::Collection => Ok(RecordKind::Collection),
        AccountRecordKind::CollectionMember => Ok(RecordKind::CollectionMember),
        AccountRecordKind::PlaySession => Ok(RecordKind::PlaySession),
        AccountRecordKind::PlaySessionCorrection => Ok(RecordKind::PlaySessionCorrection),
        AccountRecordKind::CustomFieldDefinition => Ok(RecordKind::CustomFieldDefinition),
        AccountRecordKind::CustomFieldValue => Ok(RecordKind::CustomFieldValue),
        AccountRecordKind::Setting => Ok(RecordKind::Setting),
        AccountRecordKind::SupplementalDocument | AccountRecordKind::SupplementalLink => {
            Err(backend::ServiceError(
                crate::domain::protocol::ErrorCode::NotImplemented,
                "补充资料账号同步需要主代理接入共享记录映射，当前未应用该部分记录。",
            ))
        }
    }
}
