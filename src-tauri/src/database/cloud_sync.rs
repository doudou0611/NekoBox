//! Per-device cloud snapshots with field-level Lamport merging.
//!
//! Every device writes only its own object. Each snapshot is a complete view of
//! the records known to that device, so a newly added device can bootstrap from
//! one existing object. Local edits are discovered by comparing a normalized
//! projection with the last merged projection stored under a scope-specific
//! settings key.

mod model;
mod preferences;
mod project;
#[cfg(test)]
mod tests;

pub use model::{AssetInfo, RecordKind, Snapshot, SyncRecord, Version, VersionedValue};
pub(crate) use preferences::{
    missing_fonts, record_changes as record_preference_changes, FontReference,
};

use crate::backend;
use model::merge_snapshots;
use project::{
    apply_local_changes, apply_snapshot, capture, load_state, save_state, shadow_from_projection,
    validate_scope,
};
use rusqlite::TransactionBehavior;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub struct MergeResult {
    pub snapshot: Snapshot,
    pub games: usize,
    pub sessions: usize,
    pub collections: usize,
    pub records: usize,
    /// Field ties, retained duplicate catalog identities, and delete-wins
    /// orphan suppressions. Duplicate games remain separate and are never
    /// merged by title alone.
    pub conflicts: usize,
}

impl super::Database {
    /// Account service already resolved field versions. Apply its complete view
    /// directly, rather than letting the legacy snapshot clock override it.
    pub(crate) fn apply_hosted_snapshot(
        &mut self,
        snapshot: &Snapshot,
        state_key: &str,
        state: &serde_json::Value,
        supplemental: &super::supplemental_sync::SupplementalExtensionSnapshot,
    ) -> backend::Result<()> {
        snapshot.validate()?;
        self.enable_hosted_journal()?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let revision: i64 = tx.query_row(
            "SELECT COALESCE(MAX(revision),0) FROM hosted_local_changes",
            [],
            |r| r.get(0),
        )?;
        if state
            .get("local_revision")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|expected| expected != revision)
        {
            return Err(backend::invalid(
                "本地资料在同步期间发生变化，已保留编辑，请重新同步。",
            ));
        }
        tx.execute(
            "UPDATE hosted_journal_control SET suppressed=1 WHERE id=1",
            [],
        )?;
        if let Some(aliases) = state.get("aliases").and_then(serde_json::Value::as_object) {
            // Create the canonical parent first so installation foreign keys stay valid.
            for (old, new) in aliases {
                if let Some(new) = new.as_str() {
                    if let Some(game) = snapshot.records.get(&format!("game:{new}")) {
                        if game.tombstone.is_none() {
                            tx.execute(
                                "INSERT OR IGNORE INTO games(id,title) VALUES(?1,?2)",
                                rusqlite::params![
                                    new,
                                    game.fields
                                        .get("title")
                                        .and_then(|f| f.value.as_str())
                                        .unwrap_or("待关联作品")
                                ],
                            )?;
                            let defaults=tx.prepare("SELECT device_id,installation_id FROM game_default_installations WHERE game_id=?")?.query_map([old],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect::<std::result::Result<Vec<_>,_>>()?;
                            tx.execute(
                                "DELETE FROM game_default_installations WHERE game_id=?",
                                [old],
                            )?;
                            tx.execute(
                                "UPDATE game_installations SET game_id=?1 WHERE game_id=?2",
                                rusqlite::params![new, old],
                            )?;
                            for (device, installation) in defaults {
                                tx.execute("INSERT OR IGNORE INTO game_default_installations(game_id,device_id,installation_id) VALUES(?1,?2,?3)",rusqlite::params![new,device,installation])?;
                            }
                        }
                    }
                }
            }
        }
        let active = serde_json::to_string(
            &snapshot
                .records
                .values()
                .filter(|r| r.kind == RecordKind::Game && r.tombstone.is_none())
                .map(|r| r.id.clone())
                .collect::<Vec<_>>(),
        )
        .map_err(|_| backend::invalid("作品标识编码失败。"))?;
        let columns = tx
            .prepare("PRAGMA table_info(game_installations)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let properties = columns
            .iter()
            .map(|c| format!("'{c}',i.\"{c}\""))
            .collect::<Vec<_>>()
            .join(",");
        tx.execute(&format!("INSERT OR REPLACE INTO hosted_detached_installations(id,original_game_id,title,payload_json) SELECT i.id,i.game_id,g.title,json_object({properties}) FROM game_installations i JOIN games g ON g.id=i.game_id WHERE i.game_id NOT IN(SELECT value FROM json_each(?1))"),[active])?;
        let current = capture(&tx)?;
        apply_snapshot(&tx, snapshot, &current)?;
        let account = state
            .get("account_id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| backend::invalid("账号同步作用域缺失。"))?;
        super::supplemental_sync::apply_hosted_transaction(
            &tx,
            &super::hosted_sync::stable_scope(account),
            &snapshot.device_id,
            &snapshot.device_name,
            supplemental,
        )?;
        tx.execute(
            "UPDATE hosted_journal_control SET suppressed=0 WHERE id=1",
            [],
        )?;
        tx.execute(
            "INSERT INTO settings(id,key,value_json,updated_at) VALUES(?1,?2,?3,?4)
             ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json,updated_at=excluded.updated_at",
            rusqlite::params![backend::id(), state_key, serde_json::to_string(state).map_err(|_| backend::invalid("账号同步状态编码失败。"))?, backend::now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn cloud_sync_snapshot(
        &mut self,
        scope: &str,
        device_id: &str,
        device_name: &str,
    ) -> backend::Result<Snapshot> {
        validate_scope(scope)?;
        Snapshot::empty(device_id, device_name).validate()?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut state = load_state(&tx, scope, device_id, device_name)?;
        state.snapshot.device_id = device_id.to_owned();
        state.snapshot.device_name = device_name.to_owned();
        let current = capture(&tx)?;
        apply_local_changes(&mut state, &current)?;
        state.snapshot.device_id = device_id.to_owned();
        state.snapshot.device_name = device_name.to_owned();
        state.snapshot.validate()?;
        save_state(&tx, &state)?;
        tx.commit()?;
        Ok(state.snapshot)
    }

    pub fn cloud_sync_merge(
        &mut self,
        scope: &str,
        device_id: &str,
        device_name: &str,
        remote: Vec<Snapshot>,
    ) -> backend::Result<MergeResult> {
        validate_scope(scope)?;
        Snapshot::empty(device_id, device_name).validate()?;
        let remote = select_current_remote_objects(remote);
        validate_remote_objects(&remote)?;

        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut state = load_state(&tx, scope, device_id, device_name)?;
        state.snapshot.device_id = device_id.to_owned();
        state.snapshot.device_name = device_name.to_owned();

        // This second capture happens after network I/O in the caller and inside
        // the write transaction, so edits made while remotes were downloading are
        // versioned before any remote value is projected locally.
        let current = capture(&tx)?;
        apply_local_changes(&mut state, &current)?;

        let mut inputs = Vec::with_capacity(remote.len() + 1);
        inputs.push(state.snapshot.clone());
        inputs.extend(remote);
        let merged = merge_snapshots(device_id, device_name, &inputs)?;
        state.observe(merged.snapshot.max_counter());

        apply_snapshot(&tx, &merged.snapshot, &current)?;
        let applied = capture(&tx)?;
        state.shadow = shadow_from_projection(&applied);
        state.snapshot = merged.snapshot;
        state.snapshot.device_id = device_id.to_owned();
        state.snapshot.device_name = device_name.to_owned();
        state.snapshot.validate()?;

        let counts = active_counts(&state.snapshot);
        let conflicts = merged.conflicts;
        save_state(&tx, &state)?;
        tx.commit()?;
        Ok(MergeResult {
            snapshot: state.snapshot,
            games: counts.games,
            sessions: counts.sessions,
            collections: counts.collections,
            records: counts.records,
            conflicts,
        })
    }
}

fn validate_remote_objects(remote: &[Snapshot]) -> backend::Result<()> {
    let mut serialized = BTreeMap::<(String, u32), Vec<u8>>::new();
    for snapshot in remote {
        snapshot.validate()?;
        let bytes = serde_json::to_vec(snapshot)
            .map_err(|_| backend::invalid("云同步远端对象无法编码。"))?;
        let key = (snapshot.device_id.clone(), snapshot.schema_version);
        if let Some(existing) = serialized.get(&key) {
            if existing != &bytes {
                return Err(backend::invalid("同一云同步设备返回了不同对象。"));
            }
        } else {
            serialized.insert(key, bytes);
        }
    }
    Ok(())
}

fn select_current_remote_objects(remote: Vec<Snapshot>) -> Vec<Snapshot> {
    let current_devices = remote
        .iter()
        .filter(|snapshot| snapshot.schema_version == model::SNAPSHOT_SCHEMA_VERSION)
        .map(|snapshot| snapshot.device_id.clone())
        .collect::<BTreeSet<_>>();
    remote
        .into_iter()
        .filter(|snapshot| {
            snapshot.schema_version == model::SNAPSHOT_SCHEMA_VERSION
                || !current_devices.contains(&snapshot.device_id)
        })
        .collect()
}

#[derive(Default)]
struct Counts {
    games: usize,
    sessions: usize,
    collections: usize,
    records: usize,
}

fn active_counts(snapshot: &Snapshot) -> Counts {
    let mut counts = Counts::default();
    for record in snapshot
        .records
        .values()
        .filter(|record| !record.is_deleted())
    {
        match record.kind {
            RecordKind::Game => counts.games += 1,
            RecordKind::PlaySession => counts.sessions += 1,
            RecordKind::Collection => counts.collections += 1,
            _ => counts.records += 1,
        }
    }
    counts
}
