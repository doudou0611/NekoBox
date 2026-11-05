//! Durable desktop state for NekoBox-hosted account synchronization.
//!
//! This first version deliberately stores the bounded state in `settings`
//! instead of adding a schema migration. The module is owned by a separate
//! account namespace and never reuses the legacy cloud-sync keys.

use crate::backend;
use nekobox_account_sync_core::{Operation as AccountOperation, Record as AccountRecord, Version};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

use super::Database;

pub(crate) const DEVICE_KEY: &str = "nekobox_account.device.v1";
pub(crate) const CONFIG_KEY: &str = "nekobox_account.config.v1";
pub(crate) const PROFILE_KEY: &str = "nekobox_account.profile.v1";
pub(crate) const STORAGE_KEY: &str = "nekobox_account.storage.v1";
const STATE_PREFIX: &str = "nekobox_account.sync.v1.";
const STATE_SCHEMA_VERSION: u32 = 1;
const MAX_OUTBOX: usize = 100_000;
const MAX_LOGS: usize = 256;
const MAX_BACKUP_REFS: usize = 32;
const MAX_ASSET_REFS: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeviceIdentity {
    pub device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SyncLogEntry {
    pub at: String,
    pub level: String,
    pub event: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupReference {
    pub backup_id: String,
    pub path: String,
    pub sha256: String,
    pub created_at: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LocalAssetReference {
    pub asset_id: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub relative_path: String,
    pub media_type: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewReference {
    pub preview_id: String,
    pub mode: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HostedSyncState {
    pub schema_version: u32,
    pub account_id: String,
    #[serde(default)]
    pub server_endpoint: String,
    pub device_id: String,
    pub generation: Option<u64>,
    pub after_seq: u64,
    pub requires_reconcile: bool,
    pub clock: Version,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub local_fingerprints: BTreeMap<String, String>,
    #[serde(default)]
    pub edit_times: BTreeMap<String, i64>,
    #[serde(default)]
    pub local_revision: i64,
    #[serde(default)]
    pub pending_media: BTreeMap<String, serde_json::Value>,
    pub known: BTreeMap<String, AccountRecord>,
    pub outbox: Vec<AccountOperation>,
    pub phase: String,
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub last_applied_at: Option<String>,
    pub last_error: Option<String>,
    pub backups: Vec<BackupReference>,
    pub assets_by_id: BTreeMap<String, LocalAssetReference>,
    pub asset_ids_by_hash: BTreeMap<String, String>,
    pub last_preview: Option<PreviewReference>,
    pub logs: Vec<SyncLogEntry>,
}

impl HostedSyncState {
    pub(crate) fn new(account_id: &str, device_id: &str) -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            account_id: account_id.to_owned(),
            server_endpoint: String::new(),
            device_id: device_id.to_owned(),
            generation: None,
            after_seq: 0,
            requires_reconcile: true,
            clock: Version {
                wall_ms: 0,
                counter: 0,
                device_id: device_id.to_owned(),
            },
            aliases: BTreeMap::new(),
            local_fingerprints: BTreeMap::new(),
            edit_times: BTreeMap::new(),
            local_revision: 0,
            pending_media: BTreeMap::new(),
            known: BTreeMap::new(),
            outbox: Vec::new(),
            phase: "reconcile_required".into(),
            last_sync_at: None,
            last_applied_at: None,
            last_error: None,
            backups: Vec::new(),
            assets_by_id: BTreeMap::new(),
            asset_ids_by_hash: BTreeMap::new(),
            last_preview: None,
            logs: Vec::new(),
        }
    }

    pub(crate) fn validate(&self, account_id: &str, device_id: &str) -> backend::Result<()> {
        if self.schema_version != STATE_SCHEMA_VERSION
            || self.account_id != account_id
            || self.device_id != device_id
            || self.clock.device_id != device_id
            || self.known.len() > MAX_ASSET_REFS
            || self.outbox.len() > MAX_OUTBOX
            || self.backups.len() > MAX_BACKUP_REFS
            || self.assets_by_id.len() > MAX_ASSET_REFS
            || self.asset_ids_by_hash.len() > MAX_ASSET_REFS
        {
            return Err(backend::invalid(
                "NekoBox 账号同步本地状态损坏或版本不受支持，请重新选择首次同步方式。",
            ));
        }
        if self
            .outbox
            .iter()
            .any(|operation| operation.device_id != device_id)
        {
            return Err(backend::invalid("NekoBox 账号同步待上传状态属于其他设备。"));
        }
        Ok(())
    }

    pub(crate) fn observe_version(&mut self, version: &Version) {
        if version.wall_ms > self.clock.wall_ms {
            self.clock.wall_ms = version.wall_ms;
            self.clock.counter = version.counter;
        } else if version.wall_ms == self.clock.wall_ms {
            self.clock.counter = self.clock.counter.max(version.counter);
        }
    }

    pub(crate) fn push_log(&mut self, level: &str, event: &str, detail: impl Into<String>) {
        self.logs.push(SyncLogEntry {
            at: backend::now(),
            level: level.to_owned(),
            event: event.to_owned(),
            detail: detail.into(),
        });
        if self.logs.len() > MAX_LOGS {
            self.logs.drain(0..self.logs.len() - MAX_LOGS);
        }
    }

    pub(crate) fn remember_backup(&mut self, backup: &backend::application_backup::Backup) {
        self.backups.push(BackupReference {
            backup_id: backup.backup_id.clone(),
            path: backup.path.clone(),
            sha256: backup.sha256.clone(),
            created_at: backup.created_at.clone(),
            reason: backup.reason.clone(),
        });
        if self.backups.len() > MAX_BACKUP_REFS {
            self.backups.drain(0..self.backups.len() - MAX_BACKUP_REFS);
        }
    }

    pub(crate) fn remember_asset(&mut self, reference: LocalAssetReference) {
        self.asset_ids_by_hash
            .insert(reference.sha256.clone(), reference.asset_id.clone());
        self.assets_by_id
            .insert(reference.asset_id.clone(), reference);
        if self.assets_by_id.len() > MAX_ASSET_REFS {
            if let Some(oldest) = self
                .assets_by_id
                .iter()
                .min_by_key(|(_, value)| value.updated_at.as_str())
                .map(|(key, _)| key.clone())
            {
                if let Some(removed) = self.assets_by_id.remove(&oldest) {
                    self.asset_ids_by_hash.remove(&removed.sha256);
                }
            }
        }
    }
}

pub(crate) fn load_or_create_device_id(db: &Database) -> backend::Result<String> {
    if let Some(identity) = db.setting::<DeviceIdentity>(DEVICE_KEY)? {
        if valid_device_id(&identity.device_id) {
            return Ok(identity.device_id);
        }
        return Err(backend::invalid(
            "NekoBox 账号同步设备标识损坏，请保留数据目录并反馈问题。",
        ));
    }
    // The existing v3 projection requires a UUID device identifier.
    let device_id = backend::id();
    db.put_setting(
        DEVICE_KEY,
        &DeviceIdentity {
            device_id: device_id.clone(),
        },
    )?;
    Ok(device_id)
}

pub(crate) fn load_state(
    db: &Database,
    account_id: &str,
    device_id: &str,
) -> backend::Result<HostedSyncState> {
    let endpoint = db
        .setting::<serde_json::Value>(CONFIG_KEY)?
        .and_then(|v| {
            v.get("endpoint")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let key = state_key(account_id, &endpoint);
    let Some(state) = db.setting::<HostedSyncState>(&key)? else {
        let mut state = HostedSyncState::new(account_id, device_id);
        state.server_endpoint = endpoint;
        return Ok(state);
    };
    if state.server_endpoint != endpoint {
        return Err(backend::invalid("账号同步状态属于另一服务器。"));
    }
    state.validate(account_id, device_id)?;
    Ok(state)
}

pub(crate) fn save_state(db: &Database, state: &HostedSyncState) -> backend::Result<()> {
    state.validate(&state.account_id, &state.device_id)?;
    db.put_setting(&state_key(&state.account_id, &state.server_endpoint), state)?;
    Ok(())
}

pub(crate) fn stable_scope(account_id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"nekobox-account-sync-v1\0");
    digest.update(account_id.as_bytes());
    format!("{:x}", digest.finalize())
}

pub(crate) fn record_key(record: &AccountRecord) -> String {
    record.key()
}

pub(crate) fn state_key(account_id: &str, endpoint: &str) -> String {
    format!(
        "{STATE_PREFIX}{}",
        stable_scope(&format!("{}:{endpoint}{account_id}", endpoint.len()))
    )
}

fn valid_device_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 512 && value.bytes().all(|byte| byte.is_ascii_graphic())
}
