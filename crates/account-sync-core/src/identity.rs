use crate::{merge, Record, RecordKind};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.fields.get(key)?.value.as_str()
}
fn stable(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}
pub fn target<'a>(id: &'a str, aliases: &'a BTreeMap<String, String>) -> &'a str {
    let mut current = id;
    for _ in 0..aliases.len() {
        match aliases.get(current) {
            Some(next) if next != current => current = next,
            _ => break,
        }
    }
    current
}
pub fn remap(record: &Record, aliases: &BTreeMap<String, String>) -> Record {
    let mut result = record.clone();
    let game = text(record, "game_id").map(|id| target(id, aliases).to_owned());
    if let Some(game) = &game {
        if text(record, "game_id") == Some(game.as_str()) {
            return result;
        }
        if let Some(field) = result.fields.get_mut("game_id") {
            field.value = json!(game);
        }
        if let Some(link) = result
            .fields
            .get_mut("link")
            .and_then(|f| f.value.as_object_mut())
        {
            link.insert("game_id".into(), json!(game));
        }
        if result.kind == RecordKind::GameStoreOwnership {
            if let (Some(provider), Some(app)) =
                (text(record, "provider"), text(record, "store_app_id"))
            {
                if let Some(field) = result.fields.get_mut("external_id_id") {
                    field.value = json!(format!(
                        "external:{}",
                        json!([game, provider, "store_app", app])
                    ));
                }
            }
        }
        result.id = match result.kind {
            RecordKind::GamePlayerState | RecordKind::MetadataPolicy => game.clone(),
            RecordKind::GameExternalId => format!(
                "external:{}",
                json!([
                    game,
                    text(record, "provider"),
                    text(record, "entity_type"),
                    text(record, "external_id")
                ])
            ),
            RecordKind::GameStoreOwnership => format!(
                "ownership:{}",
                json!([
                    game,
                    text(record, "provider"),
                    record
                        .fields
                        .get("account_id")
                        .map(|f| &f.value)
                        .unwrap_or(&Value::Null),
                    text(record, "store_app_id")
                ])
            ),
            RecordKind::Metadata => stable(&[
                "metadata",
                game,
                text(record, "provider").unwrap_or_default(),
                text(record, "field_name").unwrap_or_default(),
            ]),
            RecordKind::Alias => stable(&[
                "alias",
                game,
                text(record, "language").unwrap_or_default(),
                text(record, "alias").unwrap_or_default(),
            ]),
            RecordKind::SupplementalLink => {
                let role = record
                    .fields
                    .get("link")
                    .and_then(|f| f.value.get("role"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut hash = Sha256::new();
                hash.update(b"nekobox-supplemental-cloud-v1\0");
                for part in [
                    game.as_str(),
                    text(record, "document_key").unwrap_or_default(),
                    role,
                ] {
                    hash.update((part.len() as u64).to_be_bytes());
                    hash.update(part.as_bytes());
                }
                format!("{:x}", hash.finalize())
            }
            RecordKind::MetadataOverride => stable(&[
                "metadata_override",
                game,
                text(record, "field_name").unwrap_or_default(),
            ]),
            RecordKind::GameTag => {
                stable(&["game_tag", game, text(record, "tag_id").unwrap_or_default()])
            }
            RecordKind::CollectionMember => stable(&[
                "collection_member",
                text(record, "collection_id").unwrap_or_default(),
                game,
            ]),
            RecordKind::CustomFieldValue => stable(&[
                "custom_field_value",
                game,
                text(record, "definition_id").unwrap_or_default(),
            ]),
            _ => result.id,
        };
    }
    if result.kind == RecordKind::Game {
        result.id = target(&record.id, aliases).into();
    }
    result
}

/// Merge only a confirmed shared identity with no contradictory provider identity.
pub fn canonicalize(
    records: Vec<Record>,
) -> Result<(Vec<Record>, BTreeMap<String, String>), String> {
    type Identity = (String, String);
    let mut ambiguous = std::collections::BTreeSet::new();
    let deleted = records
        .iter()
        .filter(|r| r.kind == RecordKind::Game && r.deleted.is_some())
        .map(|r| r.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut signatures = BTreeMap::<String, BTreeMap<Identity, String>>::new();
    for record in records.iter().filter(|r| {
        r.kind == RecordKind::GameExternalId
            && r.deleted.is_none()
            && text(r, "binding_status") == Some("confirmed")
    }) {
        if let (Some(game), Some(provider), Some(entity), Some(external)) = (
            text(record, "game_id"),
            text(record, "provider"),
            text(record, "entity_type"),
            text(record, "external_id"),
        ) {
            if deleted.contains(game) {
                continue;
            }
            if signatures
                .entry(game.into())
                .or_default()
                .insert((provider.into(), entity.into()), external.into())
                .is_some_and(|previous| previous != external)
            {
                ambiguous.insert(game.to_owned());
            }
        }
    }
    let mut aliases = BTreeMap::new();
    let mut groups = BTreeMap::<(String, String, String), Vec<String>>::new();
    for (game, ids) in &signatures {
        for ((provider, entity), id) in ids {
            groups
                .entry((provider.clone(), entity.clone(), id.clone()))
                .or_default()
                .push(game.clone());
        }
    }
    for ids in groups.values() {
        for (i, a) in ids.iter().enumerate() {
            for b in ids.iter().skip(i + 1) {
                let a = target(a, &aliases).to_owned();
                let b = target(b, &aliases).to_owned();
                if a == b || ambiguous.contains(&a) || ambiguous.contains(&b) {
                    continue;
                }
                let (Some(left), Some(right)) = (signatures.get(&a), signatures.get(&b)) else {
                    continue;
                };
                if left
                    .iter()
                    .any(|(k, v)| right.get(k).is_some_and(|other| other != v))
                {
                    continue;
                }
                let (keep, drop) = if a < b { (a, b) } else { (b, a) };
                let other = signatures.get(&drop).cloned().unwrap_or_default();
                signatures.entry(keep.clone()).or_default().extend(other);
                aliases.insert(drop, keep);
            }
        }
    }
    let mut merged = BTreeMap::<String, Record>::new();
    for record in records {
        let record = remap(&record, &aliases);
        let key = record.key();
        let result = match merged.remove(&key) {
            Some(existing) => merge(&existing, &record)?,
            None => record,
        };
        merged.insert(key, result);
    }
    Ok((merged.into_values().collect(), aliases))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, Version};
    fn identity(game: &str, bgm: &str, vndb: &str) -> Vec<Record> {
        [("bangumi", bgm), ("vndb", vndb)]
            .into_iter()
            .map(|(p, id)| Record {
                id: format!("external:{}", json!([game, p, "work", id])),
                kind: RecordKind::GameExternalId,
                deleted: None,
                fields: [
                    ("game_id", game),
                    ("provider", p),
                    ("entity_type", "work"),
                    ("external_id", id),
                    ("binding_status", "confirmed"),
                ]
                .into_iter()
                .map(|(k, v)| {
                    (
                        k.into(),
                        Field {
                            value: json!(v),
                            version: Version {
                                wall_ms: 1,
                                counter: 0,
                                device_id: "d".into(),
                            },
                        },
                    )
                })
                .collect(),
            })
            .collect()
    }
    #[test]
    fn matching_ids_merge_but_contradiction_keeps_separate() {
        let mut input = identity("a", "1", "v1");
        input.extend(identity("b", "1", "v1"));
        let (records, aliases) = canonicalize(input).unwrap();
        assert_eq!(aliases.get("b"), Some(&"a".into()));
        assert_eq!(records.len(), 2);
        let mut input = identity("a", "1", "v1");
        input.extend(identity("b", "1", "v2"));
        assert!(canonicalize(input).unwrap().1.is_empty());
    }
}
