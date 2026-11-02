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
