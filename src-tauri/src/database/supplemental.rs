use super::Database;
use crate::backend::{self, Result};
use rusqlite::params;
#[cfg(test)]
use rusqlite::OptionalExtension;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum SupplementalKind {
    Story,
    CharacterDetail,
    CommunityRatings,
    RatingWall,
    PublicReviews,
}

impl SupplementalKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Story => "story",
            Self::CharacterDetail => "character_detail",
            Self::CommunityRatings => "community_ratings",
            Self::RatingWall => "rating_wall",
            Self::PublicReviews => "public_reviews",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "story" => Ok(Self::Story),
            "character_detail" => Ok(Self::CharacterDetail),
            "community_ratings" => Ok(Self::CommunityRatings),
            "rating_wall" => Ok(Self::RatingWall),
            "public_reviews" => Ok(Self::PublicReviews),
            _ => Err(backend::invalid("补充资料类型无效。")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SupplementalSnapshot {
    pub provider: String,
    pub subject_type: String,
    pub subject_id: String,
    pub kind: SupplementalKind,
    pub variant: String,
    pub payload: Value,
    pub result_state: String,
    pub fetched_at: String,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LinkedSupplementalSnapshot {
    pub snapshot: SupplementalSnapshot,
    pub binding_fingerprint: String,
}

#[derive(Debug, Clone)]
pub struct SupplementalMedia {
    pub snapshot_id: String,
    pub content_revision: String,
    pub slot_key: String,
    pub semantic_role: String,
    pub source_url: String,
    pub asset_sha256: Option<String>,
    pub fetched_at: Option<String>,
}

pub fn canonical_json(value: &Value) -> Result<String> {
    serde_json::to_string(&sort_json(value)).map_err(|_| backend::invalid("补充资料无法序列化。"))
}

pub fn content_sha256(value: &Value) -> Result<String> {
    let mut content = value.clone();
    if let Some(object) = content.as_object_mut() {
        for key in [
            "cached",
            "stale",
            "message",
            "fetched_at",
            "media",
            "media_summary",
        ] {
            object.remove(key);
        }
    }
    let canonical = canonical_json(&content)?;
    Ok(format!("{:x}", Sha256::digest(canonical.as_bytes())))
}

fn sort_json(value: &Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, value)| (key.clone(), sort_json(value)))
                .collect(),
        ),
        Value::Array(values) => Value::Array(values.iter().map(sort_json).collect()),
        _ => value.clone(),
    }
}

pub(crate) fn supplemental_snapshot_id(
    provider: &str,
    subject_type: &str,
    subject_id: &str,
    kind: SupplementalKind,
    variant: &str,
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nekobox-supplemental-snapshot-v1\0");
    for part in [provider, subject_type, subject_id, kind.as_str(), variant] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("supplemental:{:x}", hash.finalize())
}

fn row(record: &rusqlite::Row<'_>) -> rusqlite::Result<SupplementalSnapshot> {
    Ok(SupplementalSnapshot {
        provider: record.get(1)?,
        subject_type: record.get(2)?,
        subject_id: record.get(3)?,
        kind: SupplementalKind::parse(&record.get::<_, String>(4)?).map_err(|_| {
            rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                "invalid supplemental kind",
            )))
        })?,
        variant: record.get(5)?,
        payload: serde_json::from_str(&record.get::<_, String>("payload_json")?).map_err(|_| {
            rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(
                "invalid supplemental JSON",
            )))
        })?,
        result_state: record.get("result_state")?,
        fetched_at: record.get("fetched_at")?,
        next_cursor: record.get("next_cursor")?,
    })
}

fn linked_row(record: &rusqlite::Row<'_>) -> rusqlite::Result<LinkedSupplementalSnapshot> {
    Ok(LinkedSupplementalSnapshot {
        snapshot: row(record)?,
        binding_fingerprint: record.get(15)?,
    })
}

impl Database {
    #[cfg(test)]
    pub(crate) fn supplemental_snapshot(
        &self,
        provider: &str,
        subject_type: &str,
        subject_id: &str,
        kind: SupplementalKind,
        variant: &str,
    ) -> Result<Option<SupplementalSnapshot>> {
        self.connection
            .query_row(
                "SELECT * FROM supplemental_snapshots
                 WHERE provider=?1 AND subject_type=?2 AND subject_id=?3
                   AND kind=?4 AND variant=?5",
                params![provider, subject_type, subject_id, kind.as_str(), variant],
                row,
            )
            .optional()?
            .map(|snapshot| {
                if content_sha256(&snapshot.payload).is_err() {
                    return Err(backend::invalid("补充资料内容哈希无法计算。"));
                }
                Ok(snapshot)
            })
            .transpose()
    }

    pub(crate) fn linked_supplemental_snapshots(
        &self,
        game_id: &str,
        provider: &str,
        kind: SupplementalKind,
        variant: &str,
    ) -> Result<Vec<LinkedSupplementalSnapshot>> {
        let mut statement = self.connection.prepare(
            "SELECT snapshots.*, links.role, links.binding_fingerprint
             FROM game_supplemental_links AS links
             JOIN supplemental_snapshots AS snapshots
               ON snapshots.id=links.snapshot_id
             WHERE links.game_id=?1
               AND snapshots.provider=?2
               AND snapshots.kind=?3
               AND snapshots.variant=?4
             ORDER BY links.updated_at DESC, snapshots.fetched_at DESC",
        )?;
        let rows = statement
            .query_map(
                params![game_id, provider, kind.as_str(), variant],
                linked_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(crate) fn supplemental_media_for_revision(
        &self,
        snapshot_id: &str,
        content_revision: &str,
    ) -> Result<Vec<SupplementalMedia>> {
        let mut statement = self.connection.prepare(
            "SELECT snapshot_id,content_revision,slot_key,semantic_role,source_url,
                    asset_sha256,fetched_at
             FROM supplemental_media_refs
             WHERE snapshot_id=?1 AND content_revision=?2
             ORDER BY slot_key",
        )?;
        let rows = statement
            .query_map(params![snapshot_id, content_revision], |record| {
                Ok(SupplementalMedia {
                    snapshot_id: record.get(0)?,
                    content_revision: record.get(1)?,
                    slot_key: record.get(2)?,
                    semantic_role: record.get(3)?,
                    source_url: record.get(4)?,
                    asset_sha256: record.get(5)?,
                    fetched_at: record.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(crate) fn public_supplemental_asset_reference(&self, sha256: &str) -> Result<bool> {
        if !crate::database::assets::valid_sha256(sha256) {
            return Err(backend::invalid("资源哈希必须是 64 位小写 SHA-256。"));
        }
        Ok(self.connection.query_row(
            "SELECT EXISTS(
                SELECT 1
                FROM supplemental_media_refs AS media
                JOIN supplemental_snapshots AS snapshots
                  ON snapshots.id=media.snapshot_id AND snapshots.content_sha256=media.content_revision
                JOIN game_supplemental_links AS links
                  ON links.snapshot_id=media.snapshot_id
                WHERE media.asset_sha256=?1
            )",
            [sha256],
            |record| record.get(0),
        )?)
    }

    pub(crate) fn save_supplemental_snapshot(
        &self,
        snapshot: &SupplementalSnapshot,
        game_id: Option<&str>,
        role: Option<&str>,
        binding_fingerprint: Option<&str>,
    ) -> Result<String> {
        self.save_supplemental_snapshot_with_media(
            snapshot,
            game_id,
            role,
            binding_fingerprint,
            &[],
        )
    }

    pub(crate) fn save_supplemental_snapshot_with_media(
        &self,
        snapshot: &SupplementalSnapshot,
        game_id: Option<&str>,
        role: Option<&str>,
        binding_fingerprint: Option<&str>,
        media: &[SupplementalMedia],
    ) -> Result<String> {
        if !["work", "character"].contains(&snapshot.subject_type.as_str()) {
            return Err(backend::invalid("补充资料主体类型无效。"));
        }
        if snapshot.subject_id.trim().is_empty() {
            return Err(backend::invalid("补充资料主体标识无效。"));
        }
        if !["found", "not_found"].contains(&snapshot.result_state.as_str()) {
            return Err(backend::invalid("补充资料结果状态无效。"));
        }
        if !snapshot.payload.is_object() {
            return Err(backend::invalid("补充资料内容必须是 JSON 对象。"));
        }
        if snapshot.kind == SupplementalKind::PublicReviews
            && snapshot.next_cursor.as_ref().is_some_and(|cursor| {
                !cursor.starts_with("cur_")
                    || cursor.len() > 512
                    || !cursor.bytes().all(|byte| byte.is_ascii_graphic())
            })
        {
            return Err(backend::invalid("补充资料分页标识无效。"));
        }
        let payload_json = canonical_json(&snapshot.payload)?;
        let hash = content_sha256(&snapshot.payload)?;
        let id = supplemental_snapshot_id(
            &snapshot.provider,
            &snapshot.subject_type,
            &snapshot.subject_id,
            snapshot.kind,
            &snapshot.variant,
        );
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO supplemental_snapshots(
                id,provider,subject_type,subject_id,kind,variant,
                payload_schema_version,payload_json,content_sha256,result_state,
                fetched_at,next_cursor
             ) VALUES(?1,?2,?3,?4,?5,?6,1,?7,?8,?9,?10,?11)
             ON CONFLICT(provider,subject_type,subject_id,kind,variant) DO UPDATE SET
                payload_schema_version=excluded.payload_schema_version,
                payload_json=excluded.payload_json,
                content_sha256=excluded.content_sha256,
                result_state=excluded.result_state,
                fetched_at=excluded.fetched_at,
                next_cursor=excluded.next_cursor",
            params![
                id,
                snapshot.provider,
                snapshot.subject_type,
                snapshot.subject_id,
                snapshot.kind.as_str(),
                snapshot.variant,
                payload_json,
                hash,
                snapshot.result_state,
                snapshot.fetched_at,
                snapshot.next_cursor
            ],
        )?;
        if let (Some(game_id), Some(role), Some(binding_fingerprint)) =
            (game_id, role, binding_fingerprint)
        {
            transaction.execute(
                "INSERT INTO game_supplemental_links(
                    id,game_id,snapshot_id,role,binding_fingerprint,updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(game_id,snapshot_id,role) DO UPDATE SET
                    binding_fingerprint=excluded.binding_fingerprint,
                    updated_at=excluded.updated_at",
                params![
                    format!("link:{game_id}:{id}:{role}"),
                    game_id,
                    id,
                    role,
                    binding_fingerprint,
                    snapshot.fetched_at
                ],
            )?;
        }
        transaction.execute(
            "DELETE FROM supplemental_media_refs WHERE snapshot_id=?1 AND content_revision<>?2",
            params![id, hash],
        )?;
        for item in media {
            if item.snapshot_id != id || item.content_revision != hash {
                return Err(backend::invalid("补充媒体与当前资料修订不一致。"));
            }
            if item.slot_key.is_empty()
                || item.slot_key.len() > 512
                || item.slot_key.trim() != item.slot_key
                || item.slot_key.chars().any(char::is_control)
            {
                return Err(backend::invalid("补充媒体槽位无效。"));
            }
            if !["portrait", "figure", "cover", "other"].contains(&item.semantic_role.as_str()) {
                return Err(backend::invalid("补充媒体语义角色无效。"));
            }
            let source = reqwest::Url::parse(&item.source_url)
                .map_err(|_| backend::invalid("补充媒体来源 URL 无效。"))?;
            if source.scheme() != "https"
                || source.host_str().is_none()
                || !source.username().is_empty()
                || source.password().is_some()
                || item.source_url.len() > 4096
            {
                return Err(backend::invalid("补充媒体来源 URL 不安全。"));
            }
            if let Some(hash) = item.asset_sha256.as_deref() {
                if !crate::database::assets::valid_sha256(hash) {
                    return Err(backend::invalid("补充媒体资源哈希无效。"));
                }
                let registered: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM assets WHERE sha256=?1)",
                    [hash],
                    |record| record.get(0),
                )?;
                if !registered {
                    return Err(backend::invalid("补充媒体尚未登记到资源库。"));
                }
            }
            transaction.execute(
                "INSERT INTO supplemental_media_refs(
                    snapshot_id,content_revision,slot_key,semantic_role,source_url,
                    asset_sha256,fetched_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(snapshot_id,content_revision,slot_key) DO UPDATE SET
                    semantic_role=excluded.semantic_role,
                    source_url=excluded.source_url,
                    asset_sha256=excluded.asset_sha256,
                    fetched_at=excluded.fetched_at",
                params![
                    item.snapshot_id,
                    item.content_revision,
                    item.slot_key,
                    item.semantic_role,
                    item.source_url,
                    item.asset_sha256,
                    item.fetched_at
                ],
            )?;
        }
        transaction.commit()?;
        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn save_supplemental_media(&self, media: &[SupplementalMedia]) -> Result<()> {
        if media.is_empty() {
            return Ok(());
        }
        for item in media {
            let matches: bool = self.connection.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM supplemental_snapshots
                    WHERE id=?1 AND content_sha256=?2
                )",
                params![item.snapshot_id, item.content_revision],
                |record| record.get(0),
            )?;
            if !matches {
                return Err(backend::invalid("补充媒体与已保存资料修订不一致。"));
            }
        }
        let transaction = self.connection.unchecked_transaction()?;
        for item in media {
            transaction.execute(
                "INSERT INTO supplemental_media_refs(
                    snapshot_id,content_revision,slot_key,semantic_role,source_url,
                    asset_sha256,fetched_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(snapshot_id,content_revision,slot_key) DO UPDATE SET
                    semantic_role=excluded.semantic_role,
                    source_url=excluded.source_url,
                    asset_sha256=excluded.asset_sha256,
                    fetched_at=excluded.fetched_at",
                params![
                    item.snapshot_id,
                    item.content_revision,
                    item.slot_key,
                    item.semantic_role,
                    item.source_url,
                    item.asset_sha256,
                    item.fetched_at
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_uses_stable_identity_and_canonical_content_hash() {
        let database = Database::in_memory().unwrap();
        let snapshot = SupplementalSnapshot {
            provider: "kun".into(),
            subject_type: "work".into(),
            subject_id: "517".into(),
            kind: SupplementalKind::Story,
            variant: String::new(),
            payload: serde_json::json!({"b": 2, "a": 1}),
            result_state: "found".into(),
            fetched_at: "2026-11-02T00:00:00Z".into(),
            next_cursor: None,
        };
        let first = database
            .save_supplemental_snapshot(&snapshot, None, None, None)
            .unwrap();
        let second = database
            .save_supplemental_snapshot(&snapshot, None, None, None)
            .unwrap();
        assert_eq!(first, second);
        let changed = database
            .supplemental_snapshot("kun", "work", "517", SupplementalKind::Story, "")
            .unwrap()
            .unwrap();
        assert_eq!(changed.payload["a"], 1);
        let mut ui_only_change = snapshot.clone();
        ui_only_change.fetched_at = "2026-11-03T00:00:00Z".into();
        ui_only_change.payload = serde_json::json!({
            "b": 2,
            "a": 1,
            "cached": true,
            "stale": true,
            "message": "offline",
            "fetched_at": "2026-11-03T00:00:00Z"
        });
        assert_eq!(
            content_sha256(&snapshot.payload).unwrap(),
            content_sha256(&ui_only_change.payload).unwrap()
        );
    }
}
