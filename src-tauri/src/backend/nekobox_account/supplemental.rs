use super::{
    client::Service,
    mapping::{CurrentProjection, CurrentRecord},
    media,
    types::Config,
};
use crate::{
    backend::{self, Backend, Result},
    database::{
        hosted_sync::{self, HostedSyncState},
        supplemental_sync::{
            SupplementalDocumentRecord, SupplementalExtensionSnapshot, SupplementalLinkRecord,
        },
    },
};
use nekobox_account_sync_core::{Record, RecordKind};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn capture(
    backend: &Backend,
    state: &HostedSyncState,
    config: &Config,
) -> Result<CurrentProjection> {
    let scope = hosted_sync::stable_scope(&state.account_id);
    let snapshot = backend.database()?.supplemental_sync_snapshot(
        &scope,
        &state.device_id,
        &config.device_name,
    )?;
    let mut projection = CurrentProjection::default();
    for (id, mut document) in snapshot.documents {
        // Transport versions/availability are not the business content.
        document.version.counter = 1;
        document.version.device_id = "00000000-0000-0000-0000-000000000000".into();
        for descriptor in &mut document.media {
            descriptor.remote_available = false;
        }
        let fields = BTreeMap::from([(
            "snapshot".into(),
            serde_json::to_value(document).map_err(|_| backend::invalid("补充资料编码失败。"))?,
        )]);
        let current = CurrentRecord {
            key: format!("supplemental_document:{id}"),
            id,
            kind: RecordKind::SupplementalDocument,
            fields,
            deleted: None,
        };
        projection.records.insert(current.key.clone(), current);
    }
    for (id, mut link) in snapshot.links {
        let tombstone = link.tombstone.clone();
        link.version.counter = 1;
        link.version.device_id = "00000000-0000-0000-0000-000000000000".into();
        link.tombstone = None;
        let fields = BTreeMap::from([
            ("game_id".into(), json!(link.game_id)),
            ("document_key".into(), json!(link.snapshot_id)),
            (
                "link".into(),
                serde_json::to_value(link)
                    .map_err(|_| backend::invalid("补充资料关联编码失败。"))?,
            ),
        ]);
        let current = CurrentRecord {
            key: format!("supplemental_link:{id}"),
            id,
            kind: RecordKind::SupplementalLink,
            fields,
            deleted: tombstone,
        };
        projection.records.insert(current.key.clone(), current);
    }
    Ok(projection)
}

pub(super) fn prepare_uploads(
    service: &Service,
    backend: &Backend,
    state: &mut HostedSyncState,
    records: &mut [Record],
) -> Result<Vec<String>> {
    let mut errors = Vec::new();
    for record in records
        .iter_mut()
        .filter(|r| r.kind == RecordKind::SupplementalDocument && r.deleted.is_none())
    {
        let Some(field) = record.fields.get_mut("snapshot") else {
            continue;
        };
        let mut document: SupplementalDocumentRecord = serde_json::from_value(field.value.clone())
            .map_err(|_| backend::invalid("补充资料记录无效。"))?;
        let mut ids = serde_json::Map::new();
        for descriptor in &mut document.media {
            let Some(hash) = descriptor.asset_sha256.as_deref() else {
                continue;
            };
            let path = format!("assets/{hash}");
            match media::upload_asset(service, backend, state, &path) {
                Ok(reference) => {
                    ids.insert(hash.into(), json!({"asset_id":reference.asset_id}));
                    descriptor.remote_available = true;
                }
                Err(error) => {
                    if let Some(id) = state.asset_ids_by_hash.get(hash) {
                        ids.insert(hash.into(), json!({"asset_id":id}));
                        descriptor.remote_available = true;
                    } else {
                        descriptor.remote_available = false;
                        errors.push(format!("补充图片 {hash} 等待上传：{}", error.1));
                    }
                }
            }
        }
        document.document_hash = crate::database::supplemental_sync::document_hash(&document)?;
        field.value =
            serde_json::to_value(document).map_err(|_| backend::invalid("补充资料编码失败。"))?;
        let version = field.version.clone();
        record.fields.insert(
            "asset_ids".into(),
            nekobox_account_sync_core::Field {
                version,
                value: Value::Object(ids),
            },
        );
    }
    Ok(errors)
}

pub(super) fn prepare(
    service: &Service,
    backend: &Backend,
    state: &mut HostedSyncState,
    records: &[Record],
) -> Result<(SupplementalExtensionSnapshot, Vec<String>)> {
    let config = service.configured()?;
    let mut snapshot = SupplementalExtensionSnapshot::empty(&state.device_id, &config.device_name);
    let mut confirmed = BTreeSet::new();
    let mut errors = Vec::new();
    for record in records {
        match record.kind {
            RecordKind::SupplementalDocument if record.deleted.is_none() => {
                let Some(field) = record.fields.get("snapshot") else {
                    continue;
                };
                let mut document: SupplementalDocumentRecord =
                    serde_json::from_value(field.value.clone())
                        .map_err(|_| backend::invalid("补充资料响应无效。"))?;
                document.version = super::mapping::local_version(&field.version);
                for descriptor in &mut document.media {
                    let Some(hash) = descriptor.asset_sha256.clone() else {
                        continue;
                    };
                    let id = record
                        .fields
                        .get("asset_ids")
                        .and_then(|f| f.value.get(&hash))
                        .and_then(|v| v.get("asset_id"))
                        .and_then(Value::as_str);
                    if let Some(id) = id {
                        match media::download_asset(service, backend, state, id) {
                            Ok(reference) if reference.sha256 == hash => {
                                let source = backend.assets.resolve(&reference.relative_path)?;
                                let imported = backend.assets.import_file(&source)?;
                                backend.database()?.store_asset(
                                    &backend.assets,
                                    &hash,
                                    &imported.relative_path,
                                    reference.size_bytes,
                                    &reference.media_type,
                                    crate::database::assets::AssetAvailability::Available,
                                )?;
                                confirmed.insert(hash.clone());
                            }
                            _ => errors.push(format!("补充图片 {hash} 等待下载。")),
                        }
                    }
                    descriptor.remote_available = confirmed.contains(&hash);
                }
                document.document_hash =
                    crate::database::supplemental_sync::document_hash(&document)?;
                snapshot.documents.insert(record.id.clone(), document);
            }
            RecordKind::SupplementalLink => {
                let Some(field) = record.fields.get("link") else {
                    continue;
                };
                let mut link: SupplementalLinkRecord = serde_json::from_value(field.value.clone())
                    .map_err(|_| backend::invalid("补充关联响应无效。"))?;
                link.version = super::mapping::local_version(&field.version);
                link.tombstone = record.deleted.as_ref().map(super::mapping::local_version);
                snapshot.links.insert(record.id.clone(), link);
            }
            _ => {}
        }
    }
    Ok((snapshot, errors))
}
