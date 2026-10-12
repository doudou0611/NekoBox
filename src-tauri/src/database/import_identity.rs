//! Resolve a work independently from its installation or storefront.
use super::prepared_import::MetadataSnapshot;
use crate::{
    backend::{Result, ServiceError},
    domain::protocol::ErrorCode,
};
use rusqlite::{params, Connection};
use std::collections::BTreeSet;

pub(super) fn path_key(path: &str) -> String {
    let path = path.replace('\\', "/").to_lowercase();
    let path = path
        .strip_prefix("//?/unc/")
        .map(|rest| format!("//{rest}"))
        .unwrap_or_else(|| path.strip_prefix("//?/").unwrap_or(&path).to_owned());
    path.trim_end_matches('/').to_lowercase()
}

pub(super) fn installation_at_path(
    db: &Connection,
    path: &str,
    active_only: bool,
) -> Result<Option<(String, String, String)>> {
    let key = path_key(path);
    let mut statement =
        db.prepare("SELECT id,game_id,scan_status,absolute_path FROM game_installations")?;
    for row in statement.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })? {
        let (id, game, status, stored) = row?;
        if (!active_only || status != "ignored") && path_key(&stored) == key {
            return Ok(Some((id, game, status)));
        }
    }
    Ok(None)
}

fn normalized(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn target(
    db: &Connection,
    title: &str,
    snapshot: Option<&MetadataSnapshot>,
    steam_app_id: Option<&str>,
) -> Result<Option<String>> {
    let mut identified = BTreeSet::new();
    if let Some(snapshot) = snapshot {
        for field in &snapshot.fields {
            let mut statement = db.prepare(
                "SELECT DISTINCT game_id FROM metadata_records WHERE provider=?1 AND remote_id=?2",
            )?;
            for id in statement.query_map(params![field.provider, field.remote_id], |r| {
                r.get::<_, String>(0)
            })? {
                identified.insert(id?);
            }
        }
    }
    if let Some(app_id) = steam_app_id {
        let mut statement =
            db.prepare("SELECT DISTINCT game_id FROM game_installations WHERE steam_app_id=?")?;
        for id in statement.query_map([app_id], |r| r.get::<_, String>(0))? {
            identified.insert(id?);
        }
    }
    if identified.len() > 1 {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "资料标识对应多个库内作品，请先检查作品匹配。",
        ));
    }
    if let Some(id) = identified.into_iter().next() {
        return Ok(Some(id));
    }
    let mut names = BTreeSet::from([normalized(title)]);
    if let Some(s) = snapshot {
        for name in [
            Some(s.title.as_str()),
            s.title_zh.as_deref(),
            s.title_ja.as_deref(),
            s.title_en.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            names.insert(normalized(name));
        }
        for (alias, _, _) in &s.aliases {
            names.insert(normalized(alias));
        }
    }
    names.remove("");
    let mut matched = BTreeSet::new();
    let mut statement = db.prepare("SELECT id,title FROM games UNION ALL SELECT id,title_zh FROM games WHERE title_zh IS NOT NULL UNION ALL SELECT id,title_ja FROM games WHERE title_ja IS NOT NULL UNION ALL SELECT id,title_en FROM games WHERE title_en IS NOT NULL UNION ALL SELECT game_id,alias FROM aliases UNION ALL SELECT game_id,json_extract(value_json,'$') FROM metadata_records WHERE field_name IN ('title','title_zh','title_ja','title_en','title_alt') AND json_type(value_json)='text'")?;
    for row in statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (id, name) = row?;
        if names.contains(&normalized(&name)) {
            matched.insert(id);
        }
    }
    // A title alone must not collapse distinct editions with different catalog IDs.
    if let Some(s) = snapshot {
        let mut compatible = BTreeSet::new();
        for id in matched {
            let mut conflict = false;
            for field in &s.fields {
                if db.query_row("SELECT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=?1 AND provider=?2 AND remote_id IS NOT NULL AND remote_id<>?3)", params![id,field.provider,field.remote_id], |r| r.get::<_, bool>(0))? { conflict = true; break; }
            }
            if !conflict {
                compatible.insert(id);
            }
        }
        matched = compatible;
    }
    if matched.len() > 1 {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "库内有多个同名作品，请先通过资料标识确定对应作品。",
        ));
    }
    Ok(matched.into_iter().next())
}
