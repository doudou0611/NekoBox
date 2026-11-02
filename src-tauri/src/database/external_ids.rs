//! Cross-provider game identity and storefront ownership.
//!
//! Legacy `metadata_records.remote_id`, `game_installations.steam_app_id`, and
//! `settings.hikarifield.game.*` are explicit import/export compatibility
//! inputs only. Normal identity lookup and writes use these tables.

use super::Database;
use crate::{
    backend::{
        self,
        hikarifield::{App, Ownership},
        Result, ServiceError,
    },
    domain::protocol::ErrorCode,
};
use rusqlite::{params, Connection};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ExternalEntity {
    Work,
    Release,
    StoreApp,
}

impl ExternalEntity {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Release => "release",
            Self::StoreApp => "store_app",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindingStatus {
    Confirmed,
    Conflict,
}

impl BindingStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Conflict => "conflict",
        }
    }

    #[cfg(test)]
    fn parse(value: &str) -> Result<Self> {
        match value {
            "confirmed" => Ok(Self::Confirmed),
            "conflict" => Ok(Self::Conflict),
            _ => Err(backend::invalid("外部标识状态无效。")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdentityOrigin {
    // The SQL constraint also accepts historical `mapping` and
    // `legacy_migration` values for old snapshots; new writes use these paths.
    Manual,
    Import,
    AccountSync,
}

impl IdentityOrigin {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Import => "import",
            Self::AccountSync => "account_sync",
        }
    }
}

fn origin_rank(origin: IdentityOrigin) -> u8 {
    match origin {
        IdentityOrigin::Manual => 0,
        IdentityOrigin::AccountSync => 1,
        IdentityOrigin::Import => 2,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IdentityResolution {
    Unbound,
    Confirmed(String),
    Conflict,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GameExternalId {
    pub provider: String,
    pub external_id: String,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExternalIdCandidate {
    pub game_id: String,
    pub binding_status: BindingStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StoreOwnership {
    provider: String,
    account_id: Option<String>,
    app_json: String,
    metadata_restored: bool,
}

struct BindingInsert<'a> {
    game_id: &'a str,
    provider: &'a str,
    entity_type: ExternalEntity,
    external_id: &'a str,
    binding_status: BindingStatus,
    origin: IdentityOrigin,
    source_url: Option<&'a str>,
}

pub(crate) fn entity_type_for_provider(provider: &str) -> ExternalEntity {
    match provider.trim().to_ascii_lowercase().as_str() {
        "steam" | "hikarifield" => ExternalEntity::StoreApp,
        "dlsite" => ExternalEntity::Release,
        _ => ExternalEntity::Work,
    }
}

fn normalized_provider(provider: &str) -> Result<String> {
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty() || provider.chars().count() > 80 {
        return Err(backend::invalid("外部资料来源无效。"));
    }
    Ok(provider)
}

fn normalized_external_id(provider: &str, external_id: &str) -> Result<String> {
    let value = external_id.trim();
    if value.is_empty() || value.chars().count() > 512 {
        return Err(backend::invalid("外部标识无效。"));
    }
    match provider {
        "vndb" => Ok(value.to_ascii_lowercase()),
        "steam" | "hikarifield" | "bangumi" | "hikarinagi" | "ymgal" => {
            let numeric = value
                .parse::<u64>()
                .map_err(|_| backend::invalid("此来源的外部标识必须是正整数。"))?;
            if numeric == 0 || numeric > i64::MAX as u64 {
                return Err(backend::invalid("外部标识超出支持范围。"));
            }
            Ok(numeric.to_string())
        }
        _ => Ok(value.to_owned()),
    }
}

fn normalized_legacy_external_id(provider: &str, external_id: &str) -> Result<String> {
    let value = external_id.trim();
    if value.is_empty() || value.chars().count() > 512 {
        return Err(backend::invalid("外部标识无效。"));
    }
    // Old snapshots may contain malformed provider IDs. Preserve that evidence
    // in the identity table while normalizing every valid value by the same
    // rules used by new writes.
    Ok(normalized_external_id(provider, value).unwrap_or_else(|_| value.to_owned()))
}

fn normalized_source_url(source_url: Option<&str>) -> Option<String> {
    source_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn external_record_id(
    game_id: &str,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: &str,
) -> String {
    format!(
        "external:{}",
        serde_json::json!([game_id, provider, entity_type.as_str(), external_id])
    )
}

fn ownership_record_id(
    game_id: &str,
    provider: &str,
    account_id: Option<&str>,
    store_app_id: &str,
) -> String {
    format!(
        "ownership:{}",
        serde_json::json!([game_id, provider, account_id, store_app_id])
    )
}

fn ensure_game_exists(connection: &Connection, game_id: &str) -> Result<()> {
    let exists = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM games WHERE id=?1)",
        [game_id],
        |row| row.get::<_, bool>(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(backend::missing())
    }
}

pub(super) fn resolve_with_connection(
    connection: &Connection,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: &str,
) -> Result<IdentityResolution> {
    let provider = normalized_provider(provider)?;
    let external_id = normalized_external_id(&provider, external_id)?;
    let mut statement = connection.prepare(
        "SELECT DISTINCT game_id
         FROM game_external_ids
         WHERE provider=?1 AND entity_type=?2 AND external_id=?3
           AND binding_status='confirmed'
         LIMIT 2",
    )?;
    let confirmed = statement
        .query_map(
            params![provider, entity_type.as_str(), external_id],
            |row| row.get::<_, String>(0),
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    match confirmed.as_slice() {
        [] => {}
        [game_id] => return Ok(IdentityResolution::Confirmed(game_id.clone())),
        _ => {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "同一外部标识已确认给多个作品，请先检查作品匹配。",
            ));
        }
    }
    let conflict: bool = connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM game_external_ids
            WHERE provider=?1 AND entity_type=?2 AND external_id=?3
              AND binding_status='conflict'
        )",
        params![provider, entity_type.as_str(), external_id],
        |row| row.get(0),
    )?;
    Ok(if conflict {
        IdentityResolution::Conflict
    } else {
        IdentityResolution::Unbound
    })
}

#[cfg(test)]
pub(super) fn candidates_with_connection(
    connection: &Connection,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: &str,
) -> Result<Vec<ExternalIdCandidate>> {
    let provider = normalized_provider(provider)?;
    let external_id = normalized_external_id(&provider, external_id)?;
    let mut statement = connection.prepare(
        "SELECT game_id,binding_status
         FROM game_external_ids
         WHERE provider=?1 AND entity_type=?2 AND external_id=?3
         ORDER BY CASE binding_status WHEN 'confirmed' THEN 0 ELSE 1 END,game_id",
    )?;
    let rows = statement
        .query_map(
            params![provider, entity_type.as_str(), external_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(game_id, status)| -> Result<ExternalIdCandidate> {
            Ok(ExternalIdCandidate {
                game_id,
                binding_status: BindingStatus::parse(&status)?,
            })
        })
        .collect()
}

fn insert_binding(connection: &Connection, binding: BindingInsert<'_>) -> Result<()> {
    let now = backend::now();
    connection.execute(
        "INSERT INTO game_external_ids(
            id,game_id,provider,entity_type,external_id,binding_status,
            origin,source_url,created_at,updated_at
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)
         ON CONFLICT(game_id,provider,entity_type,external_id) DO UPDATE SET
            binding_status=excluded.binding_status,
            source_url=coalesce(game_external_ids.source_url,excluded.source_url),
            updated_at=excluded.updated_at",
        params![
            external_record_id(
                binding.game_id,
                binding.provider,
                binding.entity_type,
                binding.external_id,
            ),
            binding.game_id,
            binding.provider,
            binding.entity_type.as_str(),
            binding.external_id,
            binding.binding_status.as_str(),
            binding.origin.as_str(),
            normalized_source_url(binding.source_url),
            now,
        ],
    )?;
    Ok(())
}

pub(super) fn observe_with_connection(
    connection: &Connection,
    game_id: &str,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: &str,
    origin: IdentityOrigin,
    source_url: Option<&str>,
) -> Result<IdentityResolution> {
    let provider = normalized_provider(provider)?;
    let external_id = normalized_external_id(&provider, external_id)?;
    let current = resolve_with_connection(connection, &provider, entity_type, &external_id)?;
    match current {
        IdentityResolution::Confirmed(existing) if existing == game_id => {
            insert_binding(
                connection,
                BindingInsert {
                    game_id,
                    provider: &provider,
                    entity_type,
                    external_id: &external_id,
                    binding_status: BindingStatus::Confirmed,
                    origin,
                    source_url,
                },
            )?;
            Ok(IdentityResolution::Confirmed(existing))
        }
        IdentityResolution::Confirmed(existing) => {
            insert_binding(
                connection,
                BindingInsert {
                    game_id,
                    provider: &provider,
                    entity_type,
                    external_id: &external_id,
                    binding_status: BindingStatus::Conflict,
                    origin,
                    source_url,
                },
            )?;
            Ok(IdentityResolution::Confirmed(existing))
        }
        IdentityResolution::Conflict => {
            insert_binding(
                connection,
                BindingInsert {
                    game_id,
                    provider: &provider,
                    entity_type,
                    external_id: &external_id,
                    binding_status: BindingStatus::Conflict,
                    origin,
                    source_url,
                },
            )?;
            Ok(IdentityResolution::Conflict)
        }
        IdentityResolution::Unbound => {
            insert_binding(
                connection,
                BindingInsert {
                    game_id,
                    provider: &provider,
                    entity_type,
                    external_id: &external_id,
                    binding_status: BindingStatus::Confirmed,
                    origin,
                    source_url,
                },
            )?;
            Ok(IdentityResolution::Confirmed(game_id.to_owned()))
        }
    }
}

#[cfg(test)]
pub(super) fn unbind_with_connection(
    connection: &Connection,
    game_id: &str,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: &str,
) -> Result<bool> {
    let provider = normalized_provider(provider)?;
    let external_id = normalized_external_id(&provider, external_id)?;
    Ok(connection.execute(
        "DELETE FROM game_external_ids
         WHERE game_id=?1 AND provider=?2 AND entity_type=?3 AND external_id=?4",
        params![game_id, provider, entity_type.as_str(), external_id],
    )? != 0)
}

/// Remove every identity for one game/provider/entity, optionally retaining a
/// single selected ID. This is used by explicit source unbinding so malformed
/// legacy evidence cannot keep an otherwise cleared source alive.
pub(super) fn retain_only_external_id_with_connection(
    connection: &Connection,
    game_id: &str,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: Option<&str>,
) -> Result<usize> {
    let provider = normalized_provider(provider)?;
    if let Some(external_id) = external_id {
        let external_id = normalized_external_id(&provider, external_id)?;
        Ok(connection.execute(
            "DELETE FROM game_external_ids
             WHERE game_id=?1 AND provider=?2 AND entity_type=?3
               AND external_id<>?4",
            params![game_id, provider, entity_type.as_str(), external_id],
        )?)
    } else {
        Ok(connection.execute(
            "DELETE FROM game_external_ids
             WHERE game_id=?1 AND provider=?2 AND entity_type=?3",
            params![game_id, provider, entity_type.as_str()],
        )?)
    }
}

pub(super) fn confirm_with_connection(
    connection: &Connection,
    game_id: &str,
    provider: &str,
    entity_type: ExternalEntity,
    external_id: &str,
    origin: IdentityOrigin,
    source_url: Option<&str>,
) -> Result<()> {
    ensure_game_exists(connection, game_id)?;
    let provider = normalized_provider(provider)?;
    let external_id = normalized_external_id(&provider, external_id)?;
    let now = backend::now();
    connection.execute(
        "UPDATE game_external_ids
         SET binding_status='conflict',updated_at=?1
         WHERE provider=?2 AND entity_type=?3 AND external_id=?4
           AND game_id<>?5 AND binding_status='confirmed'",
        params![now, provider, entity_type.as_str(), external_id, game_id],
    )?;
    connection.execute(
        "INSERT INTO game_external_ids(
            id,game_id,provider,entity_type,external_id,binding_status,
            origin,source_url,created_at,updated_at
         ) VALUES(?1,?2,?3,?4,?5,'confirmed',?6,?7,?8,?8)
         ON CONFLICT(game_id,provider,entity_type,external_id) DO UPDATE SET
            binding_status='confirmed',
            origin=excluded.origin,
            source_url=coalesce(excluded.source_url,game_external_ids.source_url),
            updated_at=excluded.updated_at",
        params![
            external_record_id(game_id, &provider, entity_type, &external_id),
            game_id,
            provider,
            entity_type.as_str(),
            external_id,
            origin.as_str(),
            normalized_source_url(source_url),
            now,
        ],
    )?;
    Ok(())
}

fn save_hf_ownership_with_connection(
    connection: &Connection,
    game_id: &str,
    ownership: &Ownership,
    synced_at: &str,
) -> Result<usize> {
    let external_id = ownership.app.id.to_string();
    if ownership
        .owners
        .iter()
        .any(|owner| *owner == 0 || *owner > i64::MAX as u64)
    {
        return Err(backend::invalid("HikariField 账号标识超出支持范围。"));
    }
    match observe_with_connection(
        connection,
        game_id,
        "hikarifield",
        ExternalEntity::StoreApp,
        &external_id,
        IdentityOrigin::AccountSync,
        Some("https://store.hikarifield.co.jp/"),
    )? {
        IdentityResolution::Confirmed(confirmed) if confirmed == game_id => {}
        // Legacy restore and migration must retain ownership evidence even
        // when the same store App was historically attached to multiple games.
        // Callers that create new account bindings resolve conflicts before
        // reaching this lower-level snapshot writer.
        IdentityResolution::Conflict => {}
        IdentityResolution::Confirmed(_) => {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "HikariField 游戏标识对应多个库内作品，请先检查作品匹配。",
            ));
        }
        IdentityResolution::Unbound => {
            return Err(backend::invalid("HikariField 游戏标识未能保存。"));
        }
    }
    let external_id_id: String = connection.query_row(
        "SELECT id FROM game_external_ids
         WHERE game_id=?1 AND provider='hikarifield' AND entity_type='store_app'
           AND external_id=?2",
        params![game_id, external_id],
        |row| row.get(0),
    )?;
    let app = serde_json::to_string(&ownership.app)
        .map_err(|_| backend::invalid("HikariField App 数据无效。"))?;
    let ownership_status = if ownership.app.have == 1 {
        "owned"
    } else {
        "not_owned"
    };
    let mut count = 0;
    // The storefront snapshot is authoritative for this App and account set.
    // Rebuild the rows so accounts removed from the snapshot disappear and the
    // NULL-account partial unique index does not need an invalid expression
    // upsert target.
    connection.execute(
        "DELETE FROM game_store_ownerships WHERE external_id_id=?1",
        [&external_id_id],
    )?;
    if ownership.owners.is_empty() {
        connection.execute(
            "INSERT INTO game_store_ownerships(
                id,game_id,external_id_id,provider,store_app_id,account_id,
                owner_order,ownership_status,app_json,metadata_restored,
                last_synced_at,created_at,updated_at
             ) VALUES(?1,?2,?3,'hikarifield',?4,NULL,0,?5,?6,?7,?8,?8,?8)
            ",
            params![
                ownership_record_id(game_id, "hikarifield", None, &external_id),
                game_id,
                external_id_id,
                external_id,
                ownership_status,
                app,
                ownership.metadata_restored,
                synced_at,
            ],
        )?;
        count += 1;
    } else {
        let mut seen = std::collections::BTreeSet::new();
        let mut owner_order = 0_i64;
        for owner in &ownership.owners {
            let account_id = owner.to_string();
            if !seen.insert(account_id.clone()) {
                continue;
            }
            connection.execute(
                "INSERT INTO game_store_ownerships(
                    id,game_id,external_id_id,provider,store_app_id,account_id,
                    owner_order,ownership_status,app_json,metadata_restored,
                    last_synced_at,created_at,updated_at
                 ) VALUES(?1,?2,?3,'hikarifield',?4,?5,?6,?7,?8,?9,?10,?10,?10)
                ",
                params![
                    ownership_record_id(game_id, "hikarifield", Some(&account_id), &external_id),
                    game_id,
                    external_id_id,
                    external_id,
                    account_id,
                    owner_order,
                    ownership_status,
                    app,
                    ownership.metadata_restored,
                    synced_at,
                ],
            )?;
            owner_order += 1;
            count += 1;
        }
    }
    Ok(count)
}

fn ownership_from_connection(connection: &Connection, game_id: &str) -> Result<Option<Ownership>> {
    let rows = store_ownerships_with_connection(connection, game_id)?
        .into_iter()
        .filter(|row| row.provider == "hikarifield")
        .collect::<Vec<_>>();
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let app: App = serde_json::from_str(&first.app_json)
        .map_err(|_| backend::invalid("HikariField App 数据无效。"))?;
    let owners = rows
        .iter()
        .filter_map(|row| row.account_id.as_deref())
        .filter_map(|owner| owner.parse::<u64>().ok())
        .collect();
    Ok(Some(Ownership {
        owners,
        app,
        metadata_restored: rows.iter().any(|row| row.metadata_restored),
    }))
}

fn store_ownerships_with_connection(
    connection: &Connection,
    game_id: &str,
) -> Result<Vec<StoreOwnership>> {
    let mut statement = connection.prepare(
        "SELECT ownership.provider,ownership.account_id,ownership.app_json,
                ownership.metadata_restored
         FROM game_store_ownerships AS ownership
         JOIN game_external_ids AS external
           ON external.id=ownership.external_id_id
          AND external.game_id=ownership.game_id
         WHERE ownership.game_id=?1
           AND external.entity_type='store_app'
         ORDER BY ownership.provider,external.created_at,external.id,
                  ownership.owner_order,ownership.id",
    )?;
    let rows = statement
        .query_map([game_id], |row| {
            Ok(StoreOwnership {
                provider: row.get(0)?,
                account_id: row.get(1)?,
                app_json: row.get(2)?,
                metadata_restored: row.get(3)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(super) fn hf_ownership_with_connection(
    connection: &Connection,
    game_id: &str,
) -> Result<Option<Ownership>> {
    ownership_from_connection(connection, game_id)
}

pub(super) fn save_hf_ownership(
    connection: &Connection,
    game_id: &str,
    ownership: &Ownership,
    synced_at: &str,
) -> Result<usize> {
    save_hf_ownership_with_connection(connection, game_id, ownership, synced_at)
}

pub(super) fn backfill_legacy_external_links_with_connection(
    connection: &Connection,
) -> Result<(usize, usize)> {
    let metadata = {
        let mut statement = connection.prepare(
            "SELECT game_id,provider,remote_id,source_url,is_user_edited
             FROM metadata_records
             WHERE remote_id IS NOT NULL AND trim(remote_id)<>''",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, bool>(4)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows
    };
    let steam = {
        let mut statement = connection.prepare(
            "SELECT game_id,steam_app_id
             FROM game_installations
             WHERE steam_app_id IS NOT NULL",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows
    };
    let hikari = {
        let mut statement = connection.prepare(
            "SELECT substr(key,length('hikarifield.game.')+1),value_json,updated_at
             FROM settings
             WHERE substr(key,1,length('hikarifield.game.'))='hikarifield.game.'",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows
    };
    let mut observed_bindings = 0;
    let mut observed_ownership_rows = 0;
    let mut evidence = std::collections::BTreeMap::<
        (String, ExternalEntity, String),
        std::collections::BTreeMap<String, (IdentityOrigin, Option<String>)>,
    >::new();
    let mut remember = |game_id: String,
                        provider: String,
                        entity_type: ExternalEntity,
                        external_id: String,
                        origin: IdentityOrigin,
                        source_url: Option<String>| {
        let entry = evidence
            .entry((provider, entity_type, external_id))
            .or_default()
            .entry(game_id)
            .or_insert((origin, source_url.clone()));
        if origin_rank(origin) < origin_rank(entry.0) {
            entry.0 = origin;
            if source_url.is_some() {
                entry.1 = source_url;
            }
        } else if origin == entry.0 && entry.1.is_none() {
            entry.1 = source_url;
        }
    };
    for (game_id, provider, external_id, source_url, edited) in metadata {
        let provider = normalized_provider(&provider)?;
        let external_id = normalized_legacy_external_id(&provider, &external_id)?;
        remember(
            game_id,
            provider.clone(),
            entity_type_for_provider(&provider),
            external_id,
            if edited {
                IdentityOrigin::Manual
            } else {
                IdentityOrigin::Import
            },
            normalized_source_url(source_url.as_deref()),
        );
        observed_bindings += 1;
    }
    for (game_id, app_id) in steam {
        remember(
            game_id,
            "steam".to_owned(),
            ExternalEntity::StoreApp,
            app_id.to_string(),
            IdentityOrigin::Import,
            None,
        );
        observed_bindings += 1;
    }
    let mut ownerships = Vec::with_capacity(hikari.len());
    for (game_id, raw, updated_at) in hikari {
        let ownership: Ownership = serde_json::from_str(&raw)
            .map_err(|_| backend::invalid("HikariField 游戏关联无效。"))?;
        remember(
            game_id.clone(),
            "hikarifield".to_owned(),
            ExternalEntity::StoreApp,
            ownership.app.id.to_string(),
            IdentityOrigin::AccountSync,
            Some("https://store.hikarifield.co.jp/".to_owned()),
        );
        ownerships.push((game_id, ownership, updated_at));
        observed_bindings += 1;
    }
    for ((provider, entity_type, external_id), games) in evidence {
        if games.len() > 1 {
            // An old snapshot may repeat an identity across games. Rebuild that
            // evidence entirely as conflicts instead of confirming whichever
            // row happens to be visited first.
            for (game_id, (origin, source_url)) in games {
                insert_binding(
                    connection,
                    BindingInsert {
                        game_id: &game_id,
                        provider: &provider,
                        entity_type,
                        external_id: &external_id,
                        binding_status: BindingStatus::Conflict,
                        origin,
                        source_url: source_url.as_deref(),
                    },
                )?;
            }
        } else if let Some((game_id, (origin, source_url))) = games.into_iter().next() {
            observe_with_connection(
                connection,
                &game_id,
                &provider,
                entity_type,
                &external_id,
                origin,
                source_url.as_deref(),
            )?;
        }
    }
    for (game_id, ownership, updated_at) in ownerships {
        observed_ownership_rows +=
            save_hf_ownership_with_connection(connection, &game_id, &ownership, &updated_at)?;
    }
    Ok((observed_bindings, observed_ownership_rows))
}

impl Database {
    #[cfg(test)]
    pub(crate) fn external_ids_for_game(&self, game_id: &str) -> Result<Vec<GameExternalId>> {
        ensure_game_exists(&self.connection, game_id)?;
        let mut statement = self.connection.prepare(
            "SELECT provider,external_id
             FROM game_external_ids
             WHERE game_id=?
             ORDER BY provider,entity_type,external_id,id",
        )?;
        let rows = statement
            .query_map([game_id], |row| {
                Ok(GameExternalId {
                    provider: row.get(0)?,
                    external_id: row.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn resolve_external_id(
        &self,
        provider: &str,
        entity_type: ExternalEntity,
        external_id: &str,
    ) -> Result<IdentityResolution> {
        resolve_with_connection(&self.connection, provider, entity_type, external_id)
    }

    #[cfg(test)]
    pub(crate) fn unbind_external_id(
        &mut self,
        game_id: &str,
        provider: &str,
        entity_type: ExternalEntity,
        external_id: &str,
    ) -> Result<bool> {
        ensure_game_exists(&self.connection, game_id)?;
        let transaction = self.connection.transaction()?;
        let removed =
            unbind_with_connection(&transaction, game_id, provider, entity_type, external_id)?;
        transaction.commit()?;
        Ok(removed)
    }

    #[cfg(test)]
    pub(crate) fn confirm_external_id(
        &mut self,
        game_id: &str,
        provider: &str,
        entity_type: ExternalEntity,
        external_id: &str,
        origin: IdentityOrigin,
        source_url: Option<&str>,
    ) -> Result<IdentityResolution> {
        ensure_game_exists(&self.connection, game_id)?;
        let transaction = self.connection.transaction()?;
        confirm_with_connection(
            &transaction,
            game_id,
            provider,
            entity_type,
            external_id,
            origin,
            source_url,
        )?;
        transaction.commit()?;
        Ok(IdentityResolution::Confirmed(game_id.to_owned()))
    }

    #[cfg(test)]
    pub(crate) fn hf_ownership_from_model(&self, game_id: &str) -> Result<Option<Ownership>> {
        ensure_game_exists(&self.connection, game_id)?;
        hf_ownership_with_connection(&self.connection, game_id)
    }

    #[cfg(test)]
    pub(crate) fn backfill_legacy_external_links(&mut self) -> Result<(usize, usize)> {
        let transaction = self.connection.transaction()?;
        let report = backfill_legacy_external_links_with_connection(&transaction)?;
        transaction.commit()?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{configure, migrations::*, Connection};

    fn legacy_database() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        configure(&connection).unwrap();
        migrate_connection(&mut connection, &MIGRATIONS[..2]).unwrap();
        connection
    }

    fn hf_app() -> App {
        serde_json::from_value(serde_json::json!({
            "id": 7,
            "tag": "fixture",
            "name": "Game official",
            "have": 1,
            "released": 1,
            "trial": 0,
            "asmr": 0,
            "build_id": 11,
            "version": "1.2",
            "install_path": "Fixture",
            "exec_file": "fixture.exe",
            "depots": {
                "main": {
                    "build_id": 12,
                    "version": "1.3",
                    "depot_name": "Main"
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn migration_backfills_external_ids_conflicts_and_complete_hf_apps() {
        let mut connection = legacy_database();
        connection
            .execute_batch(
                "INSERT INTO games(id,title) VALUES
                    ('game-a','A'),('game-b','B'),('game-c','C');
                 INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json,source_url
                 ) VALUES
                    ('meta-a','game-a','vndb','V17','title','\"A\"','https://vndb.org/v17'),
                    ('meta-b','game-b','vndb','v17','title','\"B\"','https://vndb.org/v17'),
                    ('meta-c','game-c','bangumi','00042','title','\"C\"','https://bgm.tv/subject/42');
                 INSERT INTO game_installations(
                    id,game_id,absolute_path,folder_name,source,steam_app_id
                 ) VALUES(
                    'install-c','game-c','C:/C','C','steam',123
                 );
                 INSERT INTO settings(id,key,value_json,updated_at) VALUES(
                    'hf-a','hikarifield.game.game-a',
                    '{\"owners\":[10,20,10],\"app\":{\"id\":7,\"tag\":\"fixture\",\"name\":\"A official\",\"have\":1,\"released\":1,\"trial\":0,\"asmr\":0,\"build_id\":11,\"version\":\"1.2\",\"install_path\":\"Fixture\",\"exec_file\":\"fixture.exe\",\"depots\":{\"main\":{\"build_id\":12,\"version\":\"1.3\",\"depot_name\":\"Main\"}}}}',
                    '2026-01-02T03:04:05Z'
                 );",
            )
            .unwrap();
        migrate_connection(&mut connection, MIGRATIONS).unwrap();

        let conflict_count: i64 = connection
            .query_row(
                "SELECT count(*) FROM game_external_ids
                 WHERE provider='vndb' AND entity_type='work'
                   AND external_id='v17' AND binding_status='conflict'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(conflict_count, 2);
        assert_eq!(
            resolve_with_connection(&connection, "vndb", ExternalEntity::Work, "V17").unwrap(),
            IdentityResolution::Conflict
        );
        assert_eq!(
            resolve_with_connection(&connection, "steam", ExternalEntity::StoreApp, "000123")
                .unwrap(),
            IdentityResolution::Confirmed("game-c".into())
        );
        assert_eq!(
            resolve_with_connection(&connection, "bangumi", ExternalEntity::Work, "42").unwrap(),
            IdentityResolution::Confirmed("game-c".into())
        );
        let ownership = ownership_from_connection(&connection, "game-a")
            .unwrap()
            .unwrap();
        assert_eq!(ownership.owners, vec![10, 20]);
        assert_eq!(ownership.app.id, 7);
        assert_eq!(ownership.app.build_id, 11);
        assert_eq!(ownership.app.version, "1.2");
        assert_eq!(ownership.app.install_path, "Fixture");
        assert_eq!(ownership.app.exec_file, "fixture.exe");
        assert_eq!(ownership.app.depots["main"].build_id, 12);
        assert_eq!(ownership.app.depots["main"].depot_name, "Main");
    }

    #[test]
    fn confirmed_identity_is_globally_unique_while_conflicts_are_retained() {
        let mut connection = legacy_database();
        connection
            .execute_batch("INSERT INTO games(id,title) VALUES ('a','A'),('b','B');")
            .unwrap();
        migrate_connection(&mut connection, MIGRATIONS).unwrap();
        assert!(matches!(
            observe_with_connection(
                &connection,
                "a",
                "bangumi",
                ExternalEntity::Work,
                "42",
                IdentityOrigin::Import,
                None
            )
            .unwrap(),
            IdentityResolution::Confirmed(game) if game == "a"
        ));
        assert!(matches!(
            observe_with_connection(
                &connection,
                "b",
                "bangumi",
                ExternalEntity::Work,
                "42",
                IdentityOrigin::Import,
                None
            )
            .unwrap(),
            IdentityResolution::Confirmed(game) if game == "a"
        ));
        let (confirmed, conflicts): (i64, i64) = connection
            .query_row(
                "SELECT
                    sum(binding_status='confirmed'),
                    sum(binding_status='conflict')
                 FROM game_external_ids
                 WHERE provider='bangumi' AND entity_type='work' AND external_id='42'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((confirmed, conflicts), (1, 1));
        confirm_with_connection(
            &connection,
            "b",
            "bangumi",
            ExternalEntity::Work,
            "42",
            IdentityOrigin::Manual,
            None,
        )
        .unwrap();
        assert_eq!(
            resolve_with_connection(&connection, "bangumi", ExternalEntity::Work, "42").unwrap(),
            IdentityResolution::Confirmed("b".into())
        );
        let mut statement = connection
            .prepare(
                "SELECT game_id,binding_status FROM game_external_ids
                 WHERE provider='bangumi' AND entity_type='work' AND external_id='42'
                 ORDER BY game_id",
            )
            .unwrap();
        let statuses = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            statuses,
            vec![
                ("a".into(), "conflict".into()),
                ("b".into(), "confirmed".into())
            ]
        );
        drop(statement);
        assert_eq!(
            candidates_with_connection(&connection, "bangumi", ExternalEntity::Work, "42")
                .unwrap()
                .into_iter()
                .map(|candidate| (candidate.game_id, candidate.binding_status))
                .collect::<Vec<_>>(),
            vec![
                ("b".into(), BindingStatus::Confirmed),
                ("a".into(), BindingStatus::Conflict)
            ]
        );
        assert!(
            unbind_with_connection(&connection, "b", "bangumi", ExternalEntity::Work, "42")
                .unwrap()
        );
        assert!(
            !unbind_with_connection(&connection, "b", "bangumi", ExternalEntity::Work, "42")
                .unwrap()
        );
    }

    #[test]
    fn hf_snapshot_rebuilds_accounts_and_preserves_ownerless_apps() {
        let database = Database::in_memory().unwrap();
        database
            .connection
            .execute("INSERT INTO games(id,title) VALUES('game','Game')", [])
            .unwrap();
        let ownership = |owners: Vec<u64>| Ownership {
            owners,
            app: hf_app(),
            metadata_restored: true,
        };
        let synced_at = "2026-01-02T03:04:05Z";
        assert_eq!(
            save_hf_ownership(
                &database.connection,
                "game",
                &ownership(vec![10]),
                synced_at
            )
            .unwrap(),
            1
        );
        assert_eq!(
            save_hf_ownership(
                &database.connection,
                "game",
                &ownership(vec![10, 20]),
                synced_at
            )
            .unwrap(),
            2
        );
        assert_eq!(
            store_ownerships_with_connection(&database.connection, "game")
                .unwrap()
                .iter()
                .filter_map(|row| row.account_id.as_deref())
                .collect::<Vec<_>>(),
            vec!["10", "20"]
        );
        assert_eq!(
            save_hf_ownership(&database.connection, "game", &ownership(vec![]), synced_at).unwrap(),
            1
        );
        let rows = store_ownerships_with_connection(&database.connection, "game").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].account_id, None);
        let restored = hf_ownership_with_connection(&database.connection, "game")
            .unwrap()
            .unwrap();
        assert!(restored.owners.is_empty());
        assert_eq!(restored.app.build_id, 11);
        assert_eq!(restored.app.version, "1.2");
        assert_eq!(restored.app.install_path, "Fixture");
        assert_eq!(restored.app.exec_file, "fixture.exe");
        assert_eq!(restored.app.depots["main"].build_id, 12);
        assert!(restored.metadata_restored);
        assert_eq!(
            database
                .get_game("game")
                .unwrap()
                .summary
                .hikari_field
                .unwrap()
                .app_id,
            7
        );
        assert!(unbind_with_connection(
            &database.connection,
            "game",
            "hikarifield",
            ExternalEntity::StoreApp,
            "7"
        )
        .unwrap());
        assert!(
            store_ownerships_with_connection(&database.connection, "game")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn hf_import_reuses_legacy_metadata_and_creates_ownership_in_the_same_transaction() {
        let mut database = Database::in_memory().unwrap();
        database
            .connection
            .execute_batch(
                "INSERT INTO games(id,title) VALUES('game','Game');
                 INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json
                 ) VALUES('hf','game','hikarifield','0007','title','\"Game\"');",
            )
            .unwrap();
        // Old-format import adapters establish authority through the canonical
        // identity table. The metadata row above remains only a projection.
        confirm_with_connection(
            &database.connection,
            "game",
            "hikarifield",
            ExternalEntity::StoreApp,
            "7",
            IdentityOrigin::Import,
            Some("https://store.hikarifield.co.jp/"),
        )
        .unwrap();
        assert!(!database
            .import_hf_app(10, &hf_app(), Some("covers/game.png"))
            .unwrap());
        assert_eq!(
            database
                .connection
                .query_row("SELECT count(*) FROM games", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        let ownership = database.hf_ownership_from_model("game").unwrap().unwrap();
        assert_eq!(ownership.owners, vec![10]);
        assert_eq!(ownership.app.build_id, 11);
    }

    #[test]
    fn old_logical_restore_can_rebuild_identity_rows_idempotently() {
        let mut connection = legacy_database();
        connection
            .execute("INSERT INTO games(id,title) VALUES('game','Game')", [])
            .unwrap();
        migrate_connection(&mut connection, MIGRATIONS).unwrap();
        let mut database = Database { connection };
        database
            .connection
            .execute(
                "INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json
                 ) VALUES('meta','game','bangumi','42','title','\"Game\"')",
                [],
            )
            .unwrap();
        let first = database.backfill_legacy_external_links().unwrap();
        let second = database.backfill_legacy_external_links().unwrap();
        assert_eq!(first.0, 1);
        assert_eq!(second.0, 1);
        assert_eq!(database.external_ids_for_game("game").unwrap().len(), 1);
    }

    #[test]
    fn old_logical_restore_keeps_duplicate_identities_as_conflicts() {
        let mut connection = legacy_database();
        connection
            .execute_batch(
                "INSERT INTO games(id,title) VALUES('a','A'),('b','B');
                 INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json
                 ) VALUES
                    ('meta-a','a','bangumi','0042','title','\"A\"'),
                    ('meta-b','b','bangumi','42','title','\"B\"');",
            )
            .unwrap();
        migrate_connection(&mut connection, MIGRATIONS).unwrap();
        // Simulate an old logical snapshot that omitted the new identity tables.
        connection
            .execute_batch("DELETE FROM game_store_ownerships; DELETE FROM game_external_ids;")
            .unwrap();
        let report = backfill_legacy_external_links_with_connection(&connection).unwrap();
        assert_eq!(report.0, 2);
        assert_eq!(
            resolve_with_connection(&connection, "bangumi", ExternalEntity::Work, "42").unwrap(),
            IdentityResolution::Conflict
        );
        confirm_with_connection(
            &connection,
            "a",
            "bangumi",
            ExternalEntity::Work,
            "42",
            IdentityOrigin::Manual,
            None,
        )
        .unwrap();
        backfill_legacy_external_links_with_connection(&connection).unwrap();
        assert_eq!(
            resolve_with_connection(&connection, "bangumi", ExternalEntity::Work, "42").unwrap(),
            IdentityResolution::Conflict
        );
        let confirmed: i64 = connection
            .query_row(
                "SELECT count(*) FROM game_external_ids
                 WHERE provider='bangumi' AND entity_type='work'
                   AND external_id='42' AND binding_status='confirmed'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(confirmed, 0);
    }

    #[test]
    fn normal_import_never_resurrects_unbound_legacy_identities() {
        use crate::database::prepared_import::{MetadataSnapshot, PreparedField};

        let mut database = Database::in_memory().unwrap();
        database
            .connection
            .execute_batch(
                "INSERT INTO games(id,title) VALUES('game','Same title');
                 INSERT INTO game_installations(
                    id,game_id,absolute_path,folder_name,source,steam_app_id
                 ) VALUES('install','game','C:/Game','Game','steam',123);
                 INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json,source_url
                 ) VALUES(
                    'meta','game','vndb','v5','title','\"Same title\"',
                    'https://vndb.org/v5'
                 );",
            )
            .unwrap();
        let snapshot = MetadataSnapshot {
            priority: vec![],
            field_orders: Default::default(),
            title: "Same title".into(),
            title_zh: None,
            title_ja: None,
            title_en: None,
            developer: None,
            release_date: None,
            description: None,
            cover_path: String::new(),
            fields: vec![PreparedField {
                provider: "vndb".into(),
                remote_id: "v5".into(),
                field: "title".into(),
                value_json: "\"Same title\"".into(),
                source_url: Some("https://vndb.org/v5".into()),
                fetched_at: backend::now(),
            }],
            aliases: vec![],
        };
        assert_eq!(
            crate::database::import_identity::target(
                &database.connection,
                "Same title",
                Some(&snapshot),
                Some("000123"),
            )
            .unwrap(),
            None
        );
        database.backfill_legacy_external_links().unwrap();
        assert_eq!(
            crate::database::import_identity::target(
                &database.connection,
                "Same title",
                Some(&snapshot),
                Some("000123"),
            )
            .unwrap(),
            Some("game".into())
        );
        assert!(database
            .unbind_external_id("game", "steam", ExternalEntity::StoreApp, "123")
            .unwrap());
        assert!(database
            .unbind_external_id("game", "vndb", ExternalEntity::Work, "v5")
            .unwrap());
        assert_eq!(
            crate::database::import_identity::target(
                &database.connection,
                "Same title",
                Some(&snapshot),
                Some("123"),
            )
            .unwrap(),
            None
        );
        // The legacy projections intentionally remain, proving production
        // lookup no longer treats them as identity authority.
        let legacy: i64 = database
            .connection
            .query_row(
                "SELECT
                    (SELECT count(*) FROM game_installations
                     WHERE id='install' AND steam_app_id=123)
                  + (SELECT count(*) FROM metadata_records
                     WHERE id='meta' AND remote_id='v5')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy, 2);
    }

    #[test]
    fn malformed_legacy_hf_ownership_aborts_migration_without_partial_tables() {
        let mut connection = legacy_database();
        connection
            .execute_batch(
                "INSERT INTO games(id,title) VALUES('game','Game');
                 INSERT INTO settings(id,key,value_json) VALUES(
                    'bad','hikarifield.game.game',
                    '{\"owners\":\"bad\",\"app\":{\"id\":7}}'
                 );",
            )
            .unwrap();
        assert!(migrate_connection(&mut connection, MIGRATIONS).is_err());
        assert!(!connection
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_schema
                    WHERE type='table' AND name='game_external_ids'
                 )",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap());
    }
}
