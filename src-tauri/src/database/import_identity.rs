//! Resolve a work independently from its installation or storefront.
use super::{
    external_ids::{
        entity_type_for_provider, resolve_with_connection, ExternalEntity, IdentityResolution,
    },
    prepared_import::MetadataSnapshot,
};
use crate::{
    backend::{Result, ServiceError},
    domain::protocol::ErrorCode,
};
use rusqlite::Connection;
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

pub(super) fn target(
    db: &Connection,
    title: &str,
    snapshot: Option<&MetadataSnapshot>,
    steam_app_id: Option<&str>,
) -> Result<Option<String>> {
    let mut candidates = BTreeSet::new();
    if let Some(snapshot) = snapshot {
        for field in &snapshot.fields {
            let provider = field.provider.trim().to_ascii_lowercase();
            let external_id = field.remote_id.trim();
            if provider.is_empty() || external_id.is_empty() {
                continue;
            }
            let entity_type = entity_type_for_provider(&provider);
            candidates.insert((provider, entity_type, external_id.to_owned()));
        }
    }
    if let Some(app_id) = steam_app_id {
        let app_id = app_id.trim();
        if !app_id.is_empty() {
            candidates.insert((
                "steam".to_owned(),
                ExternalEntity::StoreApp,
                app_id.to_owned(),
            ));
        }
    }
    let mut identified = BTreeSet::new();
    for (provider, entity_type, external_id) in candidates {
        match resolve_with_connection(db, &provider, entity_type, &external_id)? {
            IdentityResolution::Confirmed(game_id) => {
                identified.insert(game_id);
            }
            IdentityResolution::Conflict => {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "资料标识对应多个库内作品，请先检查作品匹配。",
                ));
            }
            // Compatibility fields are only read through
            // `backfill_legacy_external_links` during old-format restore. A
            // normal import must not infer identity from stale projections,
            // otherwise an explicit unbind can be undone on the next scan.
            IdentityResolution::Unbound => {}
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
    // A title alone never selects an existing work. Multiple exact-title
    // candidates still require an explicit catalog identity; otherwise the
    // user cannot tell which work the installation belongs to.
    let title_matches = db.query_row(
        "SELECT count(*) FROM games
         WHERE trim(title) COLLATE NOCASE = trim(?1) COLLATE NOCASE",
        [title],
        |row| row.get::<_, i64>(0),
    )?;
    if title_matches > 1 {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "库内有多个同名作品，请先通过资料标识确定对应作品。",
        ));
    }
    Ok(None)
}
