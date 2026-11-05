//! Supplemental-data extension for the existing cloud-sync protocol.
//!
//! This module does not add record kinds to core v3. It stores one complete
//! extension snapshot per device, merges source revisions by their fetched time
//! and a deterministic document hash, and projects only wins that can still be
//! attached to an existing local game.

use super::{
    cloud_sync::Version,
    supplemental::{canonical_json, content_sha256},
    Database,
};
use crate::backend::{self, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const EXTENSION_SUFFIX: &str = "supplemental-v1";
pub const EXTENSION_SCHEMA_VERSION: u32 = 1;
const MAX_DOCUMENTS: usize = 250_000;
const MAX_LINKS: usize = 250_000;
const MAX_MEDIA_PER_DOCUMENT: usize = 10_000;
const MAX_STATE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalExtensionSnapshot {
    pub schema_version: u32,
    pub device_id: String,
    pub device_name: String,
    pub documents: BTreeMap<String, SupplementalDocumentRecord>,
    pub links: BTreeMap<String, SupplementalLinkRecord>,
}

impl SupplementalExtensionSnapshot {
    pub fn empty(device_id: &str, device_name: &str) -> Self {
        Self {
            schema_version: EXTENSION_SCHEMA_VERSION,
            device_id: device_id.to_owned(),
            device_name: device_name.to_owned(),
            documents: BTreeMap::new(),
            links: BTreeMap::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_identity(&self.device_id, &self.device_name)?;
        if self.schema_version != EXTENSION_SCHEMA_VERSION {
            return Err(backend::invalid(
                "补充资料云同步扩展版本不受支持，请更新 NekoBox 后重试。",
            ));
        }
        if self.documents.len() > MAX_DOCUMENTS || self.links.len() > MAX_LINKS {
            return Err(backend::invalid("补充资料云同步快照记录过多。"));
        }
        for (key, document) in &self.documents {
            document.validate(key)?;
        }
        for (key, link) in &self.links {
            link.validate(key, &self.documents)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalDocumentRecord {
    pub version: Version,
    pub source: SupplementalSourceSnapshot,
    pub media: Vec<SupplementalMediaDescriptor>,
    pub document_hash: String,
}

impl SupplementalDocumentRecord {
    fn validate(&self, key: &str) -> Result<()> {
        self.source.validate()?;
        if document_key(&self.source) != key {
            return Err(backend::invalid("补充资料云同步文档标识与业务键不一致。"));
        }
        validate_version(&self.version)?;
        if self.media.len() > MAX_MEDIA_PER_DOCUMENT {
            return Err(backend::invalid("单个补充资料快照的媒体过多。"));
        }
        let mut slots = BTreeSet::new();
        for media in &self.media {
            media.validate(&self.source)?;
            if !slots.insert(media.slot_key.as_str()) {
                return Err(backend::invalid("补充资料快照包含重复媒体槽位。"));
            }
        }
        if document_hash(self)? != self.document_hash {
            return Err(backend::invalid("补充资料同步文档哈希不匹配。"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalSourceSnapshot {
    pub snapshot_id: String,
    pub provider: String,
    pub subject_type: String,
    pub subject_id: String,
    pub kind: String,
    pub variant: String,
    pub payload_schema_version: u32,
    pub payload: Value,
    pub content_sha256: String,
    pub result_state: String,
    pub fetched_at: String,
    pub expires_at: Option<String>,
    pub next_cursor: Option<String>,
}

impl SupplementalSourceSnapshot {
    fn validate(&self) -> Result<()> {
        if self.snapshot_id
            != supplemental_snapshot_id(
                &self.provider,
                &self.subject_type,
                &self.subject_id,
                &self.kind,
                &self.variant,
            )
        {
            return Err(backend::invalid("补充资料快照稳定标识无效。"));
        }
        if !matches!(self.subject_type.as_str(), "work" | "character")
            || self.subject_id.is_empty()
            || self.subject_id.trim() != self.subject_id
            || self.subject_id.len() > 512
            || self.provider.is_empty()
            || self.provider.trim() != self.provider
            || self.provider.len() > 128
            || self.variant.len() > 512
            || self.variant.contains(['\r', '\n'])
        {
            return Err(backend::invalid("补充资料快照业务键无效。"));
        }
        if !matches!(
            self.kind.as_str(),
            "story" | "character_detail" | "community_ratings" | "rating_wall" | "public_reviews"
        ) || !matches!(self.result_state.as_str(), "found" | "not_found")
        {
            return Err(backend::invalid("补充资料快照类型或结果状态无效。"));
        }
        if self.payload_schema_version == 0 || !self.payload.is_object() {
            return Err(backend::invalid("补充资料快照内容无效。"));
        }
        let payload_hash = content_sha256(&self.payload)?;
        if self.content_sha256 != payload_hash {
            return Err(backend::invalid("补充资料 payload 哈希不匹配。"));
        }
        parse_timestamp(&self.fetched_at)?;
        if let Some(expires_at) = &self.expires_at {
            let fetched = parse_timestamp(&self.fetched_at)?;
            if parse_timestamp(expires_at)? < fetched {
                return Err(backend::invalid("补充资料过期时间早于来源获取时间。"));
            }
        }
        if let Some(cursor) = &self.next_cursor {
            if !cursor.starts_with("cur_")
                || cursor.len() > 512
                || !cursor.bytes().all(|byte| byte.is_ascii_graphic())
            {
                return Err(backend::invalid("补充资料分页游标无效。"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalMediaDescriptor {
    pub content_revision: String,
    pub slot_key: String,
    pub semantic_role: String,
    pub source_url: String,
    pub asset_sha256: Option<String>,
    pub media_type: Option<String>,
    pub size_bytes: Option<u64>,
    pub fetched_at: Option<String>,
    pub remote_available: bool,
}

impl SupplementalMediaDescriptor {
    fn validate(&self, source: &SupplementalSourceSnapshot) -> Result<()> {
        if self.content_revision != source.content_sha256 {
            return Err(backend::invalid(
                "补充资料媒体修订必须与 payload SHA-256 一致。",
            ));
        }
        if self.slot_key.is_empty()
            || self.slot_key.trim() != self.slot_key
            || self.slot_key.len() > 1024
            || self.slot_key.contains(['\r', '\n'])
            || !matches!(
                self.semantic_role.as_str(),
                "portrait" | "figure" | "cover" | "other"
            )
        {
            return Err(backend::invalid("补充资料媒体槽位或角色无效。"));
        }
        validate_source_url(&self.source_url)?;
        if let Some(fetched_at) = &self.fetched_at {
            parse_timestamp(fetched_at)?;
        }
        match (&self.asset_sha256, &self.media_type, self.size_bytes) {
            (None, None, None) => {}
            (Some(hash), Some(media_type), Some(size_bytes))
                if valid_sha256(hash)
                    && media_extension(media_type).is_some()
                    && size_bytes > 0 =>
            {
                if self.remote_available && media_extension(media_type).is_none() {
                    return Err(backend::invalid("云端可用媒体类型无效。"));
                }
            }
            _ => return Err(backend::invalid("补充资料媒体资产描述不完整。")),
        }
        if self.remote_available && self.asset_sha256.is_none() {
            return Err(backend::invalid("未关联资产的媒体不能标记云端可用。"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalLinkRecord {
    pub version: Version,
    pub game_id: String,
    pub snapshot_id: String,
    pub role: String,
    pub binding_fingerprint: String,
    pub updated_at: String,
    pub tombstone: Option<Version>,
}

impl SupplementalLinkRecord {
    fn validate(
        &self,
        key: &str,
        documents: &BTreeMap<String, SupplementalDocumentRecord>,
    ) -> Result<()> {
        if link_key(&self.game_id, &self.snapshot_id, &self.role) != key {
            return Err(backend::invalid("补充资料游戏关联标识与业务键不一致。"));
        }
        if self.game_id.is_empty()
            || self.game_id.trim() != self.game_id
            || self.game_id.len() > 512
            || self.role.is_empty()
            || self.role.trim() != self.role
            || self.role.len() > 128
            || self.binding_fingerprint.is_empty()
            || self.binding_fingerprint.trim() != self.binding_fingerprint
            || self.binding_fingerprint.len() > 1024
        {
            return Err(backend::invalid("补充资料游戏关联字段无效。"));
        }
        parse_timestamp(&self.updated_at)?;
        validate_version(&self.version)?;
        if let Some(tombstone) = &self.tombstone {
            validate_version(tombstone)?;
            if tombstone < &self.version {
                return Err(backend::invalid("补充资料关联墓碑版本早于活动版本。"));
            }
        }
        if !documents
            .values()
            .any(|document| document.source.snapshot_id == self.snapshot_id)
        {
            return Err(backend::invalid("补充资料关联引用了未知来源快照。"));
        }
        Ok(())
    }

    fn effective_version(&self) -> &Version {
        self.tombstone.as_ref().unwrap_or(&self.version)
    }

    fn is_deleted(&self) -> bool {
        self.tombstone.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalLocalProjection {
    pub device_id: String,
    pub documents: Vec<SupplementalLocalDocument>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalLocalDocument {
    pub source: SupplementalSourceSnapshot,
    pub media: Vec<SupplementalLocalMedia>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupplementalLocalMedia {
    pub slot_key: String,
    pub semantic_role: String,
    pub source_url: String,
    pub asset_sha256: Option<String>,
    pub local_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SupplementalMergeResult {
    pub snapshot: SupplementalExtensionSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredState {
    schema_version: u32,
    scope: String,
    device_id: String,
    snapshot: SupplementalExtensionSnapshot,
    shadow: SupplementalShadow,
    clock: u64,
}

impl StoredState {
    fn empty(scope: &str, device_id: &str, device_name: &str) -> Self {
        Self {
            schema_version: EXTENSION_SCHEMA_VERSION,
            scope: scope.to_owned(),
            device_id: device_id.to_owned(),
            snapshot: SupplementalExtensionSnapshot::empty(device_id, device_name),
            shadow: SupplementalShadow::default(),
            clock: 0,
        }
    }

    fn next_version(&mut self) -> Result<Version> {
        if self.clock >= u64::MAX - 1 {
            return Err(backend::invalid("补充资料云同步逻辑时钟已达到上限。"));
        }
        self.clock += 1;
        Ok(Version {
            counter: self.clock,
            device_id: self.device_id.clone(),
        })
    }

    fn observe(&mut self, version: &Version) {
        self.clock = self.clock.max(version.counter);
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplementalShadow {
    documents: BTreeMap<String, String>,
    links: BTreeMap<String, String>,
}

pub(super) fn apply_hosted_transaction(
    tx: &rusqlite::Transaction<'_>,
    scope: &str,
    device: &str,
    name: &str,
    snapshot: &SupplementalExtensionSnapshot,
) -> Result<()> {
    snapshot.validate()?;
    let mut state = load_state(tx, scope, device, name)?;
    apply_extension_snapshot(tx, snapshot)?;
    state.shadow = shadow_from_projection(&capture(tx)?);
    state.snapshot = snapshot.clone();
    for document in state.snapshot.documents.values() {
        state.clock = state.clock.max(document.version.counter);
    }
    for link in state.snapshot.links.values() {
        state.clock = state.clock.max(link.version.counter);
    }
    save_state(tx, &state)
}

impl Database {
    /// Capture local source changes and return this device's complete extension
    /// view before any attachment transfer starts.
    pub(crate) fn supplemental_sync_snapshot(
        &mut self,
        scope: &str,
        device_id: &str,
        device_name: &str,
    ) -> Result<SupplementalExtensionSnapshot> {
        validate_scope(scope)?;
        validate_identity(device_id, device_name)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut state = load_state(&tx, scope, device_id, device_name)?;
        let current = capture(&tx)?;
        apply_local_changes(&mut state, &current)?;
        state.shadow = shadow_from_projection(&current);
        state.snapshot.device_id = device_id.to_owned();
        state.snapshot.device_name = device_name.to_owned();
        state.snapshot.validate()?;
        save_state(&tx, &state)?;
        tx.commit()?;
        Ok(state.snapshot)
    }

    /// Merge every available per-device extension object. `confirmed_assets`
    /// contains only hashes whose cloud object was verified in this run or whose
    /// prior upload marker was already durable.
    pub(crate) fn supplemental_sync_merge(
        &mut self,
        scope: &str,
        device_id: &str,
        device_name: &str,
        remote: Vec<SupplementalExtensionSnapshot>,
        confirmed_assets: &BTreeSet<String>,
    ) -> Result<SupplementalMergeResult> {
        validate_scope(scope)?;
        validate_identity(device_id, device_name)?;
        for hash in confirmed_assets {
            if !valid_sha256(hash) {
                return Err(backend::invalid("补充资料云端资产确认清单无效。"));
            }
        }
        let remote = select_current_remote_objects(remote);
        for snapshot in &remote {
            snapshot.validate()?;
        }

        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut state = load_state(&tx, scope, device_id, device_name)?;
        let current = capture(&tx)?;
        apply_local_changes(&mut state, &current)?;
        apply_confirmed_assets(&mut state.snapshot, confirmed_assets)?;

        let mut inputs = Vec::with_capacity(remote.len() + 1);
        inputs.push(normalize_available_assets(
            state.snapshot.clone(),
            confirmed_assets,
        )?);
        for snapshot in remote {
            inputs.push(normalize_available_assets(snapshot, confirmed_assets)?);
        }
        let merged = merge_extension_snapshots(device_id, device_name, &inputs)?;
        merged.validate()?;
        for document in merged.documents.values() {
            state.observe(&document.version);
        }
        for link in merged.links.values() {
            state.observe(&link.version);
            if let Some(tombstone) = &link.tombstone {
                state.observe(tombstone);
            }
        }

        apply_extension_snapshot(&tx, &merged)?;
        let applied = capture(&tx)?;
        state.shadow = shadow_from_projection(&applied);
        state.snapshot = merged;
        state.snapshot.device_id = device_id.to_owned();
        state.snapshot.device_name = device_name.to_owned();
        state.snapshot.validate()?;
        let result = SupplementalMergeResult {
            snapshot: state.snapshot.clone(),
        };
        save_state(&tx, &state)?;
        tx.commit()?;
        Ok(result)
    }

    /// A UI projection may expose a local protocol URL. Cloud documents never
    /// contain these paths or URLs.
    pub(crate) fn supplemental_local_projection(
        &self,
        device_id: &str,
    ) -> Result<SupplementalLocalProjection> {
        let current = capture(&self.connection)?;
        let documents = current
            .documents
            .into_values()
            .map(|document| -> Result<SupplementalLocalDocument> {
                let media = document
                    .media
                    .into_iter()
                    .map(|media| -> Result<SupplementalLocalMedia> {
                        let local_url = match media.asset_sha256.as_deref() {
                            Some(hash) if asset_available(&self.connection, hash)? => {
                                Some(format!("libraryasset://{hash}"))
                            }
                            _ => None,
                        };
                        Ok(SupplementalLocalMedia {
                            slot_key: media.slot_key,
                            semantic_role: media.semantic_role,
                            source_url: media.source_url,
                            asset_sha256: media.asset_sha256,
                            local_url,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(SupplementalLocalDocument {
                    source: document.source,
                    media,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(SupplementalLocalProjection {
            device_id: device_id.to_owned(),
            documents,
        })
    }
}

fn load_state(
    tx: &Transaction<'_>,
    scope: &str,
    device_id: &str,
    device_name: &str,
) -> Result<StoredState> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key=?1",
            [state_key(scope)],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(StoredState::empty(scope, device_id, device_name));
    };
    if raw.len() > MAX_STATE_BYTES {
        return Err(backend::invalid("补充资料云同步本地状态超过大小限制。"));
    }
    let mut state: StoredState =
        serde_json::from_str(&raw).map_err(|_| backend::invalid("补充资料云同步本地状态损坏。"))?;
    if state.schema_version != EXTENSION_SCHEMA_VERSION
        || state.scope != scope
        || state.device_id != device_id
        || state.snapshot.device_id != device_id
    {
        return Err(backend::invalid(
            "补充资料云同步本地状态与当前设备或存储作用域不一致。",
        ));
    }
    state.snapshot.validate()?;
    let versions = state
        .snapshot
        .documents
        .values()
        .map(|d| d.version.clone())
        .chain(
            state
                .snapshot
                .links
                .values()
                .flat_map(|l| std::iter::once(l.version.clone()).chain(l.tombstone.clone())),
        )
        .collect::<Vec<_>>();
    for version in versions {
        state.observe(&version);
    }
    Ok(state)
}

fn save_state(tx: &Transaction<'_>, state: &StoredState) -> Result<()> {
    let raw = serde_json::to_string(state)
        .map_err(|_| backend::invalid("补充资料云同步本地状态无法编码。"))?;
    if raw.len() > MAX_STATE_BYTES {
        return Err(backend::invalid("补充资料云同步本地状态超过大小限制。"));
    }
    tx.execute(
        "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3)
         ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json,
         updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        params![backend::id(), state_key(&state.scope), raw],
    )?;
    Ok(())
}

fn capture(connection: &rusqlite::Connection) -> Result<SupplementalExtensionSnapshot> {
    let mut snapshot = SupplementalExtensionSnapshot::empty("", "");
    {
        let mut statement = connection.prepare(
            "SELECT id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,
                    fetched_at,expires_at,next_cursor
             FROM supplemental_snapshots
             ORDER BY provider,subject_type,subject_id,kind,variant",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SupplementalSourceSnapshot {
                snapshot_id: row.get(0)?,
                provider: row.get(1)?,
                subject_type: row.get(2)?,
                subject_id: row.get(3)?,
                kind: row.get(4)?,
                variant: row.get(5)?,
                payload_schema_version: row.get(6)?,
                payload: serde_json::from_str(&row.get::<_, String>(7)?).map_err(|_| {
                    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                        "invalid supplemental payload",
                    )))
                })?,
                content_sha256: row.get(8)?,
                result_state: row.get(9)?,
                fetched_at: row.get(10)?,
                expires_at: row.get(11)?,
                next_cursor: row.get(12)?,
            })
        })?;
        for source in rows {
            let source = source?;
            let media = capture_media(connection, &source)?;
            source.validate()?;
            let mut document = SupplementalDocumentRecord {
                version: Version {
                    counter: 0,
                    device_id: String::new(),
                },
                source,
                media,
                document_hash: String::new(),
            };
            document.media.sort_by(|left, right| {
                left.slot_key
                    .cmp(&right.slot_key)
                    .then_with(|| left.content_revision.cmp(&right.content_revision))
            });
            document.document_hash = document_hash(&document)?;
            snapshot
                .documents
                .insert(document_key(&document.source), document);
        }
    }
    {
        let mut statement = connection.prepare(
            "SELECT game_id,snapshot_id,role,binding_fingerprint,updated_at
             FROM game_supplemental_links
             ORDER BY game_id,snapshot_id,role",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SupplementalLinkRecord {
                version: Version {
                    counter: 0,
                    device_id: String::new(),
                },
                game_id: row.get(0)?,
                snapshot_id: row.get(1)?,
                role: row.get(2)?,
                binding_fingerprint: row.get(3)?,
                updated_at: row.get(4)?,
                tombstone: None,
            })
        })?;
        for link in rows {
            let link = link?;
            snapshot
                .links
                .insert(link_key(&link.game_id, &link.snapshot_id, &link.role), link);
        }
    }
    Ok(snapshot)
}

fn capture_media(
    connection: &rusqlite::Connection,
    source: &SupplementalSourceSnapshot,
) -> Result<Vec<SupplementalMediaDescriptor>> {
    let mut statement = connection.prepare(
        "SELECT media.content_revision,media.slot_key,media.semantic_role,
                media.source_url,media.asset_sha256,asset.media_type,
                asset.size_bytes,media.fetched_at
         FROM supplemental_media_refs AS media
         LEFT JOIN assets AS asset ON asset.sha256=media.asset_sha256
         WHERE media.snapshot_id=?1 AND media.content_revision=?2
         ORDER BY media.slot_key",
    )?;
    let rows = statement.query_map(params![source.snapshot_id, source.content_sha256], |row| {
        Ok(SupplementalMediaDescriptor {
            content_revision: row.get(0)?,
            slot_key: row.get(1)?,
            semantic_role: row.get(2)?,
            source_url: row.get(3)?,
            asset_sha256: row.get(4)?,
            media_type: row.get(5)?,
            size_bytes: row
                .get::<_, Option<i64>>(6)?
                .and_then(|value| u64::try_from(value).ok()),
            fetched_at: row.get(7)?,
            remote_available: false,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

fn apply_local_changes(
    state: &mut StoredState,
    current: &SupplementalExtensionSnapshot,
) -> Result<()> {
    for (key, current_document) in &current.documents {
        let local_changed =
            state.shadow.documents.get(key) != Some(&current_document.document_hash);
        let previous = state.snapshot.documents.get(key).cloned();
        let mut document = current_document.clone();
        if let Some(previous) = &previous {
            carry_verified_media(previous, &mut document);
            if !local_changed {
                document = previous.clone();
            } else {
                document.version = state.next_version()?;
                document.document_hash = String::new();
                document.document_hash = document_hash(&document)?;
            }
        } else {
            document.version = state.next_version()?;
            document.document_hash = String::new();
            document.document_hash = document_hash(&document)?;
        }
        state.snapshot.documents.insert(key.clone(), document);
    }

    for (key, current_link) in &current.links {
        let fingerprint = link_fingerprint(current_link)?;
        let local_changed = state.shadow.links.get(key) != Some(&fingerprint);
        let previous = state.snapshot.links.get(key).cloned();
        let mut link = current_link.clone();
        if local_changed || previous.is_none() {
            link.version = state.next_version()?;
            link.tombstone = None;
        } else if let Some(previous) = previous {
            link.version = previous.version;
            link.tombstone = previous.tombstone;
        }
        state.snapshot.links.insert(key.clone(), link);
    }

    let deleted_links = state
        .shadow
        .links
        .keys()
        .filter(|key| !current.links.contains_key(*key))
        .cloned()
        .collect::<Vec<_>>();
    for key in deleted_links {
        let tombstone = state.next_version()?;
        if let Some(link) = state.snapshot.links.get_mut(&key) {
            if !link.is_deleted() {
                link.tombstone = Some(tombstone);
            }
        }
    }
    Ok(())
}

fn carry_verified_media(
    previous: &SupplementalDocumentRecord,
    current: &mut SupplementalDocumentRecord,
) {
    if previous.source.content_sha256 != current.source.content_sha256 {
        return;
    }
    let previous = previous
        .media
        .iter()
        .map(|media| (media.slot_key.as_str(), media))
        .collect::<BTreeMap<_, _>>();
    for media in &mut current.media {
        let Some(old) = previous.get(media.slot_key.as_str()) else {
            continue;
        };
        if media.asset_sha256.is_none() && old.asset_sha256.is_some() {
            media.asset_sha256 = old.asset_sha256.clone();
            media.media_type = old.media_type.clone();
            media.size_bytes = old.size_bytes;
            media.remote_available = old.remote_available;
        } else if media.asset_sha256 == old.asset_sha256 {
            media.remote_available |= old.remote_available;
        }
    }
}

fn shadow_from_projection(projection: &SupplementalExtensionSnapshot) -> SupplementalShadow {
    SupplementalShadow {
        documents: projection
            .documents
            .iter()
            .map(|(key, document)| (key.clone(), document.document_hash.clone()))
            .collect(),
        links: projection
            .links
            .iter()
            .filter_map(|(key, link)| {
                link_fingerprint(link)
                    .ok()
                    .map(|fingerprint| (key.clone(), fingerprint))
            })
            .collect(),
    }
}

fn apply_confirmed_assets(
    snapshot: &mut SupplementalExtensionSnapshot,
    confirmed_assets: &BTreeSet<String>,
) -> Result<()> {
    for document in snapshot.documents.values_mut() {
        for media in &mut document.media {
            media.remote_available = media
                .asset_sha256
                .as_ref()
                .is_some_and(|hash| confirmed_assets.contains(hash));
        }
        document.document_hash = document_hash(document)?;
    }
    Ok(())
}

fn normalize_available_assets(
    mut snapshot: SupplementalExtensionSnapshot,
    confirmed_assets: &BTreeSet<String>,
) -> Result<SupplementalExtensionSnapshot> {
    apply_confirmed_assets(&mut snapshot, confirmed_assets)?;
    for document in snapshot.documents.values_mut() {
        document.media.sort_by(|left, right| {
            left.slot_key
                .cmp(&right.slot_key)
                .then_with(|| left.content_revision.cmp(&right.content_revision))
        });
    }
    snapshot.validate()?;
    Ok(snapshot)
}

fn merge_extension_snapshots(
    device_id: &str,
    device_name: &str,
    snapshots: &[SupplementalExtensionSnapshot],
) -> Result<SupplementalExtensionSnapshot> {
    let mut merged = SupplementalExtensionSnapshot::empty(device_id, device_name);
    for snapshot in snapshots {
        for (key, document) in &snapshot.documents {
            match merged.documents.get(key) {
                Some(existing)
                    if document_wins(existing, document)? >= std::cmp::Ordering::Equal => {}
                _ => {
                    merged.documents.insert(key.clone(), document.clone());
                }
            }
        }
        for (key, link) in &snapshot.links {
            match merged.links.get(key) {
                Some(existing) => {
                    if link_wins(link, existing)? == std::cmp::Ordering::Greater {
                        merged.links.insert(key.clone(), link.clone());
                    }
                }
                None => {
                    merged.links.insert(key.clone(), link.clone());
                }
            }
        }
    }
    merged.validate()?;
    Ok(merged)
}

fn document_wins(
    left: &SupplementalDocumentRecord,
    right: &SupplementalDocumentRecord,
) -> Result<std::cmp::Ordering> {
    let left_time = parse_timestamp(&left.source.fetched_at)?;
    let right_time = parse_timestamp(&right.source.fetched_at)?;
    let mut order = left_time.cmp(&right_time);
    if order == std::cmp::Ordering::Equal
        && left.source.content_sha256 == right.source.content_sha256
    {
        order = available_media_count(left).cmp(&available_media_count(right));
    }
    if order == std::cmp::Ordering::Equal {
        order = left.document_hash.cmp(&right.document_hash);
    }
    if order == std::cmp::Ordering::Equal {
        order = left.version.cmp(&right.version);
    }
    Ok(order)
}

fn link_wins(
    left: &SupplementalLinkRecord,
    right: &SupplementalLinkRecord,
) -> Result<std::cmp::Ordering> {
    let mut order = left.effective_version().cmp(right.effective_version());
    if order == std::cmp::Ordering::Equal {
        order = left.is_deleted().cmp(&right.is_deleted());
    }
    if order == std::cmp::Ordering::Equal {
        order = link_fingerprint(left)?.cmp(&link_fingerprint(right)?);
    }
    Ok(order)
}

fn available_media_count(document: &SupplementalDocumentRecord) -> usize {
    document
        .media
        .iter()
        .filter(|media| media.remote_available && media.asset_sha256.is_some())
        .count()
}

fn apply_extension_snapshot(
    tx: &Transaction<'_>,
    snapshot: &SupplementalExtensionSnapshot,
) -> Result<()> {
    snapshot.validate()?;
    for document in snapshot.documents.values() {
        let source = &document.source;
        let payload_json = canonical_json(&source.payload)?;
        tx.execute(
            "INSERT INTO supplemental_snapshots(
                id,provider,subject_type,subject_id,kind,variant,
                payload_schema_version,payload_json,content_sha256,result_state,
                fetched_at,expires_at,next_cursor
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(provider,subject_type,subject_id,kind,variant) DO UPDATE SET
                payload_schema_version=excluded.payload_schema_version,
                payload_json=excluded.payload_json,
                content_sha256=excluded.content_sha256,
                result_state=excluded.result_state,
                fetched_at=excluded.fetched_at,
                expires_at=excluded.expires_at,
                next_cursor=excluded.next_cursor",
            params![
                source.snapshot_id,
                source.provider,
                source.subject_type,
                source.subject_id,
                source.kind,
                source.variant,
                source.payload_schema_version,
                payload_json,
                source.content_sha256,
                source.result_state,
                source.fetched_at,
                source.expires_at,
                source.next_cursor
            ],
        )?;
        tx.execute(
            "DELETE FROM supplemental_media_refs WHERE snapshot_id=?1",
            [source.snapshot_id.as_str()],
        )?;
        for media in &document.media {
            let asset_exists = if let Some(hash) = media.asset_sha256.as_deref() {
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM assets WHERE sha256=?1)",
                    [hash],
                    |row| row.get::<_, bool>(0),
                )?
            } else {
                false
            };
            let asset_sha256 = if asset_exists {
                media.asset_sha256.as_deref()
            } else {
                None
            };
            tx.execute(
                "INSERT INTO supplemental_media_refs(
                    snapshot_id,content_revision,slot_key,semantic_role,source_url,
                    asset_sha256,fetched_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    source.snapshot_id,
                    media.content_revision,
                    media.slot_key,
                    media.semantic_role,
                    media.source_url,
                    asset_sha256,
                    media.fetched_at
                ],
            )?;
        }
    }

    tx.execute("DELETE FROM game_supplemental_links", [])?;
    for link in snapshot.links.values().filter(|link| !link.is_deleted()) {
        let game_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id=?1)",
            [link.game_id.as_str()],
            |row| row.get(0),
        )?;
        let snapshot_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM supplemental_snapshots WHERE id=?1)",
            [link.snapshot_id.as_str()],
            |row| row.get(0),
        )?;
        if !game_exists || !snapshot_exists {
            continue;
        }
        tx.execute(
            "INSERT INTO game_supplemental_links(
                id,game_id,snapshot_id,role,binding_fingerprint,updated_at
             ) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(game_id,snapshot_id,role) DO UPDATE SET
                binding_fingerprint=excluded.binding_fingerprint,
                updated_at=excluded.updated_at",
            params![
                supplemental_link_id(&link.game_id, &link.snapshot_id, &link.role),
                link.game_id,
                link.snapshot_id,
                link.role,
                link.binding_fingerprint,
                link.updated_at
            ],
        )?;
    }
    Ok(())
}

fn validate_scope(scope: &str) -> Result<()> {
    if scope.len() == 64 && valid_sha256(scope) {
        Ok(())
    } else {
        Err(backend::invalid("补充资料云同步作用域必须是 SHA-256。"))
    }
}

fn validate_identity(device_id: &str, device_name: &str) -> Result<()> {
    let parsed = uuid::Uuid::parse_str(device_id)
        .map_err(|_| backend::invalid("补充资料云同步设备标识无效。"))?;
    if parsed.to_string() != device_id {
        return Err(backend::invalid("补充资料云同步设备标识格式不一致。"));
    }
    if device_name.is_empty() || device_name.chars().count() > 64 || device_name.len() > 256 {
        return Err(backend::invalid("补充资料云同步设备名称无效。"));
    }
    Ok(())
}

fn validate_version(version: &Version) -> Result<()> {
    if version.counter == 0 {
        return Err(backend::invalid("补充资料云同步版本计数无效。"));
    }
    uuid::Uuid::parse_str(&version.device_id)
        .map_err(|_| backend::invalid("补充资料云同步版来源设备无效."))?;
    Ok(())
}

fn state_key(scope: &str) -> String {
    format!("cloud_sync.supplemental.v1.{scope}.state")
}

fn document_key(source: &SupplementalSourceSnapshot) -> String {
    stable_hash(&[
        source.provider.as_str(),
        source.subject_type.as_str(),
        source.subject_id.as_str(),
        source.kind.as_str(),
        source.variant.as_str(),
    ])
}

fn link_key(game_id: &str, snapshot_id: &str, role: &str) -> String {
    stable_hash(&[game_id, snapshot_id, role])
}

fn supplemental_link_id(game_id: &str, snapshot_id: &str, role: &str) -> String {
    format!(
        "supplemental-link:{}",
        stable_hash(&[game_id, snapshot_id, role])
    )
}

fn supplemental_snapshot_id(
    provider: &str,
    subject_type: &str,
    subject_id: &str,
    kind: &str,
    variant: &str,
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nekobox-supplemental-snapshot-v1\0");
    for part in [provider, subject_type, subject_id, kind, variant] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("supplemental:{:x}", hash.finalize())
}

fn stable_hash(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nekobox-supplemental-cloud-v1\0");
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub(crate) fn document_hash(document: &SupplementalDocumentRecord) -> Result<String> {
    #[derive(Serialize)]
    struct HashSource<'a> {
        snapshot_id: &'a str,
        provider: &'a str,
        subject_type: &'a str,
        subject_id: &'a str,
        kind: &'a str,
        variant: &'a str,
        payload_schema_version: u32,
        payload_json: String,
        content_sha256: &'a str,
        result_state: &'a str,
        fetched_at: &'a str,
        expires_at: &'a Option<String>,
        next_cursor: &'a Option<String>,
    }
    #[derive(Serialize)]
    struct HashDocument<'a> {
        source: HashSource<'a>,
        media: &'a [SupplementalMediaDescriptor],
    }
    let mut media = document.media.clone();
    media.sort_by(|left, right| {
        left.slot_key
            .cmp(&right.slot_key)
            .then_with(|| left.content_revision.cmp(&right.content_revision))
    });
    let bytes = serde_json::to_vec(&HashDocument {
        source: HashSource {
            snapshot_id: &document.source.snapshot_id,
            provider: &document.source.provider,
            subject_type: &document.source.subject_type,
            subject_id: &document.source.subject_id,
            kind: &document.source.kind,
            variant: &document.source.variant,
            payload_schema_version: document.source.payload_schema_version,
            payload_json: canonical_json(&document.source.payload)?,
            content_sha256: &document.source.content_sha256,
            result_state: &document.source.result_state,
            fetched_at: &document.source.fetched_at,
            expires_at: &document.source.expires_at,
            next_cursor: &document.source.next_cursor,
        },
        media: &media,
    })
    .map_err(|_| backend::invalid("补充资料同步文档无法计算哈希。"))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn link_fingerprint(link: &SupplementalLinkRecord) -> Result<String> {
    let bytes = serde_json::to_vec(&(
        &link.game_id,
        &link.snapshot_id,
        &link.role,
        &link.binding_fingerprint,
        &link.updated_at,
    ))
    .map_err(|_| backend::invalid("补充资料游戏关联无法计算指纹。"))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn parse_timestamp(value: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| backend::invalid("补充资料来源时间必须使用 RFC 3339。"))
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn media_extension(media_type: &str) -> Option<&'static str> {
    match media_type {
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        _ => None,
    }
}

fn validate_source_url(value: &str) -> Result<()> {
    let url =
        reqwest::Url::parse(value).map_err(|_| backend::invalid("补充资料公开来源 URL 无效。"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(backend::invalid("补充资料公开来源 URL 不安全。"));
    }
    Ok(())
}

fn asset_available(connection: &rusqlite::Connection, hash: &str) -> Result<bool> {
    Ok(connection
        .query_row(
            "SELECT availability='available' FROM assets WHERE sha256=?1",
            [hash],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

fn select_current_remote_objects(
    remote: Vec<SupplementalExtensionSnapshot>,
) -> Vec<SupplementalExtensionSnapshot> {
    let current_devices = remote
        .iter()
        .filter(|snapshot| snapshot.schema_version == EXTENSION_SCHEMA_VERSION)
        .map(|snapshot| snapshot.device_id.clone())
        .collect::<BTreeSet<_>>();
    remote
        .into_iter()
        .filter(|snapshot| {
            snapshot.schema_version == EXTENSION_SCHEMA_VERSION
                || !current_devices.contains(&snapshot.device_id)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const SCOPE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const GAME: &str = "game-a";

    fn database_with_game(with_game: bool) -> Database {
        let database = Database::in_memory().unwrap();
        if with_game {
            database
                .connection
                .execute(
                    "INSERT INTO games(id,title) VALUES(?1,'Supplemental fixture')",
                    [GAME],
                )
                .unwrap();
        }
        let payload =
            serde_json::json!({"title":"Fixture","source_url":"https://source.example/work/1"});
        let hash = content_sha256(&payload).unwrap();
        let snapshot_id = supplemental_snapshot_id("kun", "work", "1", "story", "");
        database
            .connection
            .execute(
                "INSERT INTO supplemental_snapshots(
                    id,provider,subject_type,subject_id,kind,variant,
                    payload_schema_version,payload_json,content_sha256,result_state,fetched_at
                 ) VALUES(?1,'kun','work','1','story','',1,?2,?3,'found',
                          '2026-11-01T00:00:00Z')",
                params![snapshot_id, canonical_json(&payload).unwrap(), hash],
            )
            .unwrap();
        database
            .connection
            .execute(
                "INSERT INTO supplemental_media_refs(
                    snapshot_id,content_revision,slot_key,semantic_role,source_url
                 ) VALUES(?1,?2,'related-work:1:cover','cover',
                          'https://source.example/media/1.jpg')",
                params![snapshot_id, hash],
            )
            .unwrap();
        if with_game {
            database
                .connection
                .execute(
                    "INSERT INTO game_supplemental_links(
                        id,game_id,snapshot_id,role,binding_fingerprint,updated_at
                     ) VALUES('seed-link',?1,?2,'work_story','binding-v1',
                              '2026-11-01T00:00:00Z')",
                    params![GAME, snapshot_id],
                )
                .unwrap();
        }
        database
    }

    fn count(database: &Database, table: &str) -> i64 {
        database
            .connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn two_device_snapshot_round_trip_converges_without_recreating_a_deleted_game() {
        let mut source = database_with_game(true);
        let mut target = database_with_game(false);
        let source_snapshot = source.supplemental_sync_snapshot(SCOPE, A, "A").unwrap();
        target
            .supplemental_sync_merge(
                SCOPE,
                B,
                "B",
                vec![source_snapshot.clone()],
                &BTreeSet::new(),
            )
            .unwrap();
        assert_eq!(count(&target, "supplemental_snapshots"), 1);
        assert_eq!(count(&target, "game_supplemental_links"), 0);

        source
            .connection
            .execute("DELETE FROM games WHERE id=?1", [GAME])
            .unwrap();
        let tombstone = source.supplemental_sync_snapshot(SCOPE, A, "A").unwrap();
        assert!(tombstone.links.values().all(|link| link.is_deleted()));

        target
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES(?1,'Late core game')",
                [GAME],
            )
            .unwrap();
        let target_tombstone = target
            .supplemental_sync_merge(SCOPE, B, "B", vec![tombstone.clone()], &BTreeSet::new())
            .unwrap();
        source
            .supplemental_sync_merge(
                SCOPE,
                A,
                "A",
                vec![target_tombstone.snapshot],
                &BTreeSet::new(),
            )
            .unwrap();
        assert!(tombstone
            .links
            .values()
            .all(|link| link.is_deleted() && link.tombstone.is_some()));
        assert_eq!(count(&target, "game_supplemental_links"), 0);
    }

    #[test]
    fn source_time_and_document_hash_converge_independently_of_arrival_order() {
        let mut source = database_with_game(true);
        let first = source.supplemental_sync_snapshot(SCOPE, A, "A").unwrap();
        let mut newer = first.clone();
        newer.device_id = B.into();
        newer.device_name = "B".into();
        let document = newer.documents.values_mut().next().unwrap();
        document.source.fetched_at = "2026-11-02T00:00:00Z".into();
        document.version = Version {
            counter: 2,
            device_id: B.into(),
        };
        document.document_hash = document_hash(document).unwrap();

        let left = merge_extension_snapshots(A, "A", &[first.clone(), newer.clone()]).unwrap();
        let right = merge_extension_snapshots(A, "A", &[newer, first]).unwrap();
        assert_eq!(left, right);
        assert_eq!(
            left.documents.values().next().unwrap().source.fetched_at,
            "2026-11-02T00:00:00Z"
        );
    }

    #[test]
    fn complete_same_revision_media_wins_without_changing_source_time() {
        let mut source = database_with_game(true);
        let incomplete = source.supplemental_sync_snapshot(SCOPE, A, "A").unwrap();
        let mut complete = incomplete.clone();
        complete.device_id = B.into();
        complete.device_name = "B".into();
        let hash = "b".repeat(64);
        let document = complete.documents.values_mut().next().unwrap();
        let media = &mut document.media[0];
        media.asset_sha256 = Some(hash.clone());
        media.media_type = Some("image/jpeg".into());
        media.size_bytes = Some(3);
        media.remote_available = true;
        document.document_hash = document_hash(document).unwrap();
        document.version = Version {
            counter: 1,
            device_id: B.into(),
        };

        let forward =
            merge_extension_snapshots(A, "A", &[incomplete.clone(), complete.clone()]).unwrap();
        let reverse = merge_extension_snapshots(A, "A", &[complete, incomplete]).unwrap();
        assert_eq!(forward, reverse);
        let document = forward.documents.values().next().unwrap();
        assert_eq!(
            document.media[0].asset_sha256.as_deref(),
            Some(hash.as_str())
        );
        assert_eq!(document.source.fetched_at, "2026-11-01T00:00:00Z");
    }
}
