//! Shared account-sync wire model. No desktop or storage dependencies.
pub mod identity;
mod kinds;
pub use kinds::{allowed_fields, required_fields, RecordKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_QUOTA_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_FUTURE_SKEW_MS: i64 = 5 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub wall_ms: i64,
    pub counter: u64,
    pub device_id: String,
}

impl Version {
    /// Observe before issuing a local edit; never restamp a queued operation.
    pub fn tick(&self, now_ms: i64, observed: Option<&Version>) -> Result<Self, String> {
        let wall_ms = now_ms
            .max(self.wall_ms)
            .max(observed.map_or(0, |v| v.wall_ms));
        let mut counter = 0;
        if self.wall_ms == wall_ms {
            counter = self
                .counter
                .checked_add(1)
                .ok_or("logical clock exhausted")?;
        }
        if let Some(remote) = observed.filter(|v| v.wall_ms == wall_ms) {
            counter = counter.max(
                remote
                    .counter
                    .checked_add(1)
                    .ok_or("logical clock exhausted")?,
            );
        }
        Ok(Self {
            wall_ms,
            counter,
            device_id: self.device_id.clone(),
        })
    }

    pub fn validate(&self, now_ms: i64) -> Result<(), String> {
        identifier(&self.device_id)?;
        if self.wall_ms < 0 || self.wall_ms > now_ms.saturating_add(MAX_FUTURE_SKEW_MS) {
            return Err("clock_out_of_range".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub value: Value,
    pub version: Version,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub kind: RecordKind,
    pub fields: BTreeMap<String, Field>,
    #[serde(default)]
    pub deleted: Option<Version>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub operation_id: String,
    pub device_id: String,
    pub record: Record,
}

impl Record {
    pub fn validate_complete(&self, now_ms: i64) -> Result<(), String> {
        self.validate(now_ms)?;
        if self.deleted.is_some() {
            return Ok(());
        }
        for name in required_fields(self.kind) {
            if !self.fields.contains_key(*name) {
                return Err(format!("missing_field:{name}"));
            }
        }
        if self.kind == RecordKind::Game
            && self
                .fields
                .get("title")
                .and_then(|f| f.value.as_str())
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err("invalid_title".into());
        }
        if self.kind == RecordKind::GamePlayerState {
            if !matches!(
                self.fields.get("status").and_then(|f| f.value.as_str()),
                Some(
                    "not_started"
                        | "playing"
                        | "paused"
                        | "completed"
                        | "dropped"
                        | "pending_confirmation"
                )
            ) {
                return Err("invalid_player_status".into());
            }
            for key in ["is_favorite", "is_hidden"] {
                if !self.fields.get(key).is_some_and(|f| f.value.is_boolean()) {
                    return Err("invalid_boolean".into());
                }
            }
        }
        if self.kind == RecordKind::PlaySession
            && (!self
                .fields
                .get("ended_at")
                .is_some_and(|f| f.value.is_string())
                || !self
                    .fields
                    .get("duration_seconds")
                    .is_some_and(|f| f.value.as_u64().is_some_and(|n| n <= 315_360_000)))
        {
            return Err("invalid_finished_session".into());
        }
        Ok(())
    }

    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            serde_json::to_value(self.kind).unwrap().as_str().unwrap(),
            self.id
        )
    }

    pub fn validate(&self, now_ms: i64) -> Result<(), String> {
        identifier(&self.id)?;
        if self.fields.len() > 64
            || self
                .fields
                .keys()
                .any(|key| !allowed_fields(self.kind).contains(&key.as_str()))
        {
            return Err("field_not_portable".into());
        }
        for field in self.fields.values() {
            field.version.validate(now_ms)?;
        }
        if let Some(version) = &self.deleted {
            version.validate(now_ms)?;
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024 {
            return Err("record_too_large".into());
        }
        if self.kind == RecordKind::Setting && self.deleted.is_none() {
            let key = self
                .fields
                .get("key")
                .and_then(|v| v.value.as_str())
                .ok_or("missing_setting_key")?;
            let name = key
                .strip_prefix("app.preferences.")
                .ok_or("setting_not_portable")?;
            if !PORTABLE_PREFERENCES.contains(&name) {
                return Err("setting_not_portable".into());
            }
        }
        Ok(())
    }
}

/// Delete is sticky for this lifecycle; restore must create a new lifecycle.
pub fn merge(left: &Record, right: &Record) -> Result<Record, String> {
    if left.id != right.id || left.kind != right.kind {
        return Err("record_identity_mismatch".into());
    }
    let mut result = left.clone();
    result.deleted = left
        .deleted
        .iter()
        .chain(right.deleted.iter())
        .max()
        .cloned();
    for (key, incoming) in &right.fields {
        let wins = match result.fields.get(key) {
            None => true,
            Some(current)
                if left.kind == RecordKind::SupplementalDocument
                    && key == "snapshot"
                    && source_time(&incoming.value) != source_time(&current.value) =>
            {
                source_time(&incoming.value) > source_time(&current.value)
            }
            Some(current) if incoming.version != current.version => {
                incoming.version > current.version
            }
            // Corrupt equal-stamp variants still converge independent of input order.
            Some(current) => canonical_bytes(&incoming.value)? > canonical_bytes(&current.value)?,
        };
        if wins {
            result.fields.insert(key.clone(), incoming.clone());
        }
    }
    if result.kind == RecordKind::SupplementalDocument {
        let hashes = result
            .fields
            .get("snapshot")
            .and_then(|f| f.value.get("media"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.get("asset_sha256").and_then(Value::as_str))
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>();
        let mut ids = serde_json::Map::new();
        for record in [left, right] {
            if let Some(values) = record
                .fields
                .get("asset_ids")
                .and_then(|f| f.value.as_object())
            {
                for (hash, id) in values {
                    if hashes.contains(hash) {
                        ids.entry(hash.clone()).or_insert_with(|| id.clone());
                    }
                }
            }
        }
        if let Some(field) = result.fields.get_mut("asset_ids") {
            field.value = Value::Object(ids);
        }
    }
    Ok(result)
}

fn source_time(value: &Value) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    value
        .pointer("/source/fetched_at")
        .and_then(Value::as_str)
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
}

pub fn canonical_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    // serde_json's default Map is sorted; round trip also canonicalizes nested maps.
    serde_json::to_value(value)
        .and_then(|v| serde_json::to_vec(&v))
        .map_err(|e| e.to_string())
}

pub fn fingerprint<T: Serialize>(value: &T) -> Result<String, String> {
    Ok(format!("{:x}", Sha256::digest(canonical_bytes(value)?)))
}

pub fn identifier(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        Err("invalid_identifier".into())
    } else {
        Ok(())
    }
}

pub const PORTABLE_PREFERENCES: &[&str] = &[
    "theme",
    "palette",
    "primary_title_language",
    "secondary_title_language",
    "glass_enabled",
    "startup_page",
    "detail_layout",
    "artwork_compositions",
    "typography",
    "gallery_columns",
    "bangumi_cover_source",
    "vndb_cover_source",
    "tag_limit",
    "ui_refresh_seconds",
    "gallery_sort",
    "sidebar_game_order",
];

#[cfg(test)]
mod tests {
    use super::*;
    fn record(device: &str, time: i64, field: &str, value: Value) -> Record {
        Record {
            id: "game-1".into(),
            kind: RecordKind::Game,
            fields: BTreeMap::from([(
                field.into(),
                Field {
                    value,
                    version: Version {
                        wall_ms: time,
                        counter: 0,
                        device_id: device.into(),
                    },
                },
            )]),
            deleted: None,
        }
    }
    #[test]
    fn supplemental_source_freshness_precedes_transfer_time() {
        let mut older = record(
            "a",
            100,
            "snapshot",
            serde_json::json!({"source":{"fetched_at":"2026-01-01T00:00:00Z"}}),
        );
        let mut newer = record(
            "b",
            10,
            "snapshot",
            serde_json::json!({"source":{"fetched_at":"2026-01-02T00:00:00Z"}}),
        );
        older.kind = RecordKind::SupplementalDocument;
        newer.kind = RecordKind::SupplementalDocument;
        let forward = merge(&older, &newer).unwrap();
        let reverse = merge(&newer, &older).unwrap();
        assert_eq!(forward, reverse);
        assert_eq!(
            forward.fields["snapshot"].value,
            newer.fields["snapshot"].value
        );
    }

    #[test]
    fn independent_edits_and_equal_stamp_variants_converge() {
        let a = record("a", 10, "title", Value::from("A"));
        let b = record("b", 11, "description", Value::from("B"));
        let c = record("a", 10, "title", Value::from("C"));
        let ab = merge(&a, &b).unwrap();
        assert_eq!(ab, merge(&b, &a).unwrap());
        assert_eq!(
            merge(&ab, &c).unwrap(),
            merge(&a, &merge(&b, &c).unwrap()).unwrap()
        );
        assert_eq!(merge(&a, &a).unwrap(), a);
        assert_eq!(ab.fields.len(), 2);
    }
    #[test]
    fn old_device_even_with_newer_clock_cannot_implicitly_restore() {
        let stale = record("offline", 1000, "title", Value::from("old"));
        let mut deleted = record("online", 100, "title", Value::from("deleted"));
        deleted.deleted = Some(Version {
            wall_ms: 101,
            counter: 0,
            device_id: "online".into(),
        });
        assert!(merge(&deleted, &stale).unwrap().deleted.is_some());
        assert_eq!(
            merge(&deleted, &stale).unwrap(),
            merge(&stale, &deleted).unwrap()
        );
    }
    #[test]
    fn clock_stays_monotonic_after_wall_clock_moves_back() {
        let clock = Version {
            wall_ms: 100,
            counter: 2,
            device_id: "a".into(),
        };
        assert!(clock.tick(10, None).unwrap() > clock);
        let remote = Version {
            wall_ms: 200,
            counter: 99,
            device_id: "b".into(),
        };
        assert!(clock.tick(50, Some(&remote)).unwrap() > remote);
    }
    #[test]
    fn credentials_and_device_paths_are_not_portable_fields() {
        let record = record("a", 10, "installation_path", Value::from("C:/private"));
        assert_eq!(record.validate(20).unwrap_err(), "field_not_portable");
        let mut record = record.clone();
        record.kind = RecordKind::Setting;
        record.fields.clear();
        record.fields.insert(
            "key".into(),
            Field {
                value: Value::from("cloud_sync.secret"),
                version: Version {
                    wall_ms: 10,
                    counter: 0,
                    device_id: "a".into(),
                },
            },
        );
        assert!(record.validate(20).is_err());
    }
}
