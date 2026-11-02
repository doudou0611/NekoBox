use super::Database;
use crate::{
    backend::{self, Result, ServiceError},
    domain::{
        models::{MatchResult, SourcedField},
        protocol::ErrorCode,
    },
};
use rusqlite::{params, OptionalExtension, Transaction};
use std::collections::BTreeMap;

type Projection = BTreeMap<String, Option<String>>;

fn override_value(
    connection: &rusqlite::Connection,
    game: &str,
    field: &str,
) -> rusqlite::Result<Option<serde_json::Value>> {
    let raw: Option<String> = connection
        .query_row(
            "SELECT value_json FROM metadata_overrides
             WHERE game_id=?1 AND field_name=?2",
            params![game, field],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|raw| {
        serde_json::from_str(&raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
    })
    .transpose()
}

fn override_present(
    connection: &rusqlite::Connection,
    game: &str,
    field: &str,
) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM metadata_overrides
         WHERE game_id=?1 AND field_name=?2)",
        params![game, field],
        |row| row.get(0),
    )
}

pub(super) fn detail_overrides(
    connection: &rusqlite::Connection,
    game: &str,
) -> Result<Vec<SourcedField>> {
    let mut statement = connection.prepare(
        "SELECT field_name,value_json,updated_at FROM metadata_overrides
         WHERE game_id=? ORDER BY field_name",
    )?;
    let rows = statement.query_map([game], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    rows.map(|row| {
        let (field, raw, updated_at) = row?;
        let value: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| backend::invalid("资料覆盖值已损坏。"))?;
        let value = if value.is_null() {
            serde_json::to_string("")
        } else if field == "source_rating" {
            serde_json::to_string(&value.to_string())
        } else {
            serde_json::to_string(&value)
        }
        .map_err(|_| backend::invalid("资料覆盖值无法显示。"))?;
        Ok(SourcedField {
            remote_id: None,
            field,
            value,
            provider: "manual".into(),
            fetched_at: Some(updated_at),
            cached: false,
            manually_edited: true,
        })
    })
    .collect()
}

/// Store names are authoritative, independent of language and scraper field orders.
pub(super) fn store_title(
    connection: &rusqlite::Connection,
    game: &str,
) -> rusqlite::Result<Option<String>> {
    connection.query_row(
        "SELECT name FROM (
            SELECT json_extract(value_json,'$') AS name,CASE provider WHEN 'hikarifield' THEN 0 ELSE 2 END AS priority
            FROM metadata_records WHERE game_id=?1 AND provider IN ('hikarifield','steam') AND field_name='title'
            UNION ALL
            SELECT json_extract(app_json,'$.name'),1 FROM game_store_ownerships
            WHERE game_id=?1 AND provider='hikarifield'
            UNION ALL
            SELECT title,3 FROM games WHERE id=?1 AND EXISTS(SELECT 1 FROM game_installations WHERE game_id=?1 AND source='steam' AND scan_status<>'ignored')
        ) WHERE typeof(name)='text' AND trim(name)<>'' ORDER BY priority LIMIT 1",
        [game], |row| row.get::<_, String>(0),
    ).optional()
}

pub(super) fn projected_title(
    connection: &rusqlite::Connection,
    game: &str,
    language: backend::app_settings::TitleLanguage,
) -> rusqlite::Result<String> {
    if let Some(manual) = override_value(connection, game, "title")? {
        if let Some(title) = manual
            .as_str()
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            return Ok(title.to_owned());
        }
    }
    let (stored, title_ja, title_zh, title_en) = connection.query_row(
        "SELECT title,title_ja,title_zh,title_en FROM games WHERE id=?",
        [game],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        },
    )?;
    if manual_title(connection, game)? {
        return Ok(stored);
    }
    // Restored HIKARI FIELD packages preserve their saved names until explicitly edited.
    let restored = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM game_store_ownerships
         WHERE game_id=?1 AND provider='hikarifield' AND metadata_restored=1)",
        [game],
        |row| row.get::<_, bool>(0),
    )?;
    if restored {
        return Ok(stored);
    }
    if let Some(title) = store_title(connection, game)? {
        return Ok(title);
    }
    Ok(display_title(
        language,
        &stored,
        title_ja.as_deref(),
        title_zh.as_deref(),
        title_en.as_deref(),
    ))
}

pub(crate) fn display_title(
    language: backend::app_settings::TitleLanguage,
    title: &str,
    title_ja: Option<&str>,
    title_zh: Option<&str>,
    title_en: Option<&str>,
) -> String {
    use backend::app_settings::TitleLanguage;
    let candidates = match language {
        TitleLanguage::Japanese => [title_ja, title_zh, title_en],
        TitleLanguage::Chinese => [title_zh, title_en, title_ja],
        TitleLanguage::English => [title_en, title_zh, title_ja],
    };
    candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty())
        .unwrap_or(title)
        .to_owned()
}
pub(crate) fn manual_title(
    connection: &rusqlite::Connection,
    game: &str,
) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM metadata_overrides
            WHERE game_id=?1 AND field_name='title'
              AND json_type(value_json,'$')='text'
              AND length(trim(json_extract(value_json,'$')))>0
        )",
        [game],
        |row| row.get(0),
    )
}

/// Older libraries could store a custom display name without a manual metadata
/// row. Recover its ownership before re-projecting, rather than losing it to a scrape.
pub(super) fn preserve_legacy_title(
    connection: &rusqlite::Connection,
    game: &str,
) -> rusqlite::Result<()> {
    let title: Option<String> = connection.query_row(
        "SELECT g.title FROM games g WHERE g.id=?1
         AND g.title IS NOT g.title_ja AND g.title IS NOT g.title_zh AND g.title IS NOT g.title_en
         AND NOT EXISTS(SELECT 1 FROM game_metadata_policies WHERE game_id=g.id AND generated_title=1)
         AND NOT EXISTS(SELECT 1 FROM metadata_overrides WHERE game_id=g.id AND field_name='title')
         AND NOT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=g.id AND field_name IN ('title','title_ja','title_zh','title_en','title_alt','title_zh_translation') AND json_extract(value_json,'$')=g.title)
         AND NOT EXISTS(SELECT 1 FROM game_installations WHERE game_id=g.id AND (folder_name=g.title OR product_name=g.title))",
        [game], |row| row.get(0),
    ).optional()?;
    if let Some(title) = title {
        connection.execute(
            "INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at)
             VALUES(?1,'title',?2,?3)
             ON CONFLICT(game_id,field_name) DO NOTHING",
            params![
                game,
                serde_json::Value::String(title).to_string(),
                backend::now()
            ],
        )?;
    }
    Ok(())
}
// `games.title` is the stable display projection. Metadata refreshes can only
// replace title lanes through their explicit source order, while title-language
// preferences change this one column so every backend query follows the choice.
pub(super) const DISPLAY_TITLE_SQL: &str = "g.title";

pub(super) fn source_order(connection: &rusqlite::Connection, game: &str) -> Result<Vec<String>> {
    let mut order = configured_source_order(connection, game)?;
    // Store metadata is the owned game's baseline, independent of scraper settings.
    // It is never a network scraper and must not be added to metadata.sources.
    if connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM game_store_ownerships
         WHERE game_id=? AND provider='hikarifield')",
        [game],
        |r| r.get::<_, bool>(0),
    )? {
        order.retain(|p| p != "hikarifield");
        order.insert(0, "hikarifield".into());
    }
    if connection.query_row("SELECT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=? AND provider='steam' AND field_name='title')", [game], |r| r.get::<_, bool>(0))? {
        order.retain(|p| p != "steam");
        order.insert(0, "steam".into());
    }
    Ok(order)
}
pub(super) fn source_order_for(
    connection: &rusqlite::Connection,
    game: &str,
    field: &str,
) -> Result<Vec<String>> {
    use rusqlite::OptionalExtension;
    let raw: Option<String> = connection
        .query_row(
            "SELECT field_orders_json FROM game_metadata_policies WHERE game_id=?",
            [game],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(raw) = raw {
        let orders: BTreeMap<String, Vec<String>> =
            serde_json::from_str(&raw).map_err(|_| backend::invalid("字段顺序无效。"))?;
        if let Some(order) = orders.get(backend::metadata_sources::field_group(field)) {
            let mut selected = order.clone();
            if selected.is_empty() {
                return Ok(selected);
            }
            let overrides: Option<String> = connection
                .query_row(
                    "SELECT override_groups_json FROM game_metadata_policies WHERE game_id=?",
                    [game],
                    |r| r.get(0),
                )
                .optional()?;
            if overrides.is_some_and(|raw| {
                serde_json::from_str::<Vec<String>>(&raw).is_ok_and(|groups| {
                    groups
                        .iter()
                        .any(|g| g == backend::metadata_sources::field_group(field))
                })
            }) {
                return Ok(selected);
            }
            // Purchased store metadata remains a baseline, including its original title and cover.
            for provider in source_order(connection, game)?
                .into_iter()
                .filter(|p| p == "steam" || p == "hikarifield")
                .rev()
            {
                selected.retain(|p| p != &provider);
                selected.insert(0, provider);
            }
            return Ok(selected);
        }
    }
    source_order(connection, game)
}
fn configured_source_order(connection: &rusqlite::Connection, game: &str) -> Result<Vec<String>> {
    use rusqlite::OptionalExtension;
    let saved: Option<String> = connection
        .query_row(
            "SELECT source_priority_json FROM game_metadata_policies WHERE game_id=?",
            [game],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(saved) = saved {
        let order: Vec<String> =
            serde_json::from_str(&saved).map_err(|_| backend::invalid("来源顺序无效。"))?;
        // Old prepared imports saved an empty priority; use the current source settings.
        if !order.is_empty() {
            return Ok(order);
        }
    }
    let global: Option<String> = connection
        .query_row(
            "SELECT value_json FROM settings WHERE key='metadata.sources'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    // Historical records without saved preferences/priority retain their existing projection.
    // This is a read-only fallback, matching DISPLAY_TITLE_SQL; it never enables network sources.
    let Some(global) = global else {
        return Ok(["hikarinagi", "bangumi", "vndb"]
            .into_iter()
            .map(str::to_owned)
            .collect());
    };
    let mut config: backend::metadata_sources::Config =
        serde_json::from_str(&global).map_err(|_| backend::invalid("来源设置无效。"))?;
    // Match the service layer's read-time upgrade of legacy title fields/providers.
    // Prepared imports copy saved settings into a fresh database before priority exists.
    config.normalize();
    config.validate()?;
    Ok(config.enabled())
}
const COLUMNS: [&str; 7] = [
    "title_zh",
    "title_ja",
    "title_en",
    "developer",
    "release_date",
    "description",
    "cover_path",
];
pub(super) fn current(tx: &Transaction<'_>, game: &str) -> Result<Projection> {
    Ok(tx.query_row("SELECT title_zh,title_ja,title_en,developer,release_date,description,cover_path FROM games WHERE id=?", [game], |r| {
        let mut values = BTreeMap::new();
        for (index, column) in COLUMNS.iter().enumerate() { values.insert((*column).to_owned(), r.get::<_, Option<String>>(index)?); }
        Ok(values)
    })?)
}
pub(super) fn sourced(
    tx: &Transaction<'_>,
    game: &str,
    legacy_cover: Option<&str>,
) -> Result<Projection> {
    let mut result = Projection::new();
    let mut ranks = BTreeMap::new();
    let mut statement = tx.prepare("SELECT provider,field_name,value_json,is_user_edited FROM metadata_records WHERE game_id=? AND provider!='manual' ORDER BY is_user_edited DESC,field_name")?;
    let rows = statement.query_map([game], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })?;
    for row in rows {
        let (provider, field, value, manually_edited) = row?;
        let value = serde_json::from_str::<String>(&value).ok();
        // Translation settings govern future requests, never existing saved text.
        if field.ends_with("_translation")
            && !["title_zh_translation", "description_zh_translation"].contains(&field.as_str())
        {
            continue;
        }
        let base = field.strip_suffix("_translation").unwrap_or(&field);
        let column = match (provider.as_str(), base) {
            ("vndb" | "hikarinagi", "title") => "title_en",
            ("bangumi" | "ymgal", "title") | (_, "title_alt") => "title_ja",
            (_, "title_zh_translation") => "title_zh",
            (_, "description_zh") => "description",
            (_, "cover_url") => {
                if let Some(path) = legacy_cover.filter(|path| path.starts_with("covers/")) {
                    result
                        .entry("cover_path".into())
                        .or_insert(Some(path.into()));
                }
                continue;
            }
            (_, name) => name,
        };
        let order = source_order_for(tx, game, column)?;
        if !manually_edited
            && provider != "manual"
            && provider != "kun"
            && !order.contains(&provider)
        {
            continue;
        }
        if COLUMNS.contains(&column)
            && (manually_edited || value.as_ref().is_some_and(|value| !value.trim().is_empty()))
        {
            let source = order
                .iter()
                .position(|p| p == &provider)
                .map_or(99, |i| i + 1);
            let rank = (
                !manually_edited,
                source,
                // Source order stays first. Within Hikarinagi, its authoritative
                // trans_intro field wins without guessing the prose's language again.
                if provider == "hikarinagi" && field == "description_zh" {
                    0
                } else if field.ends_with("_translation") {
                    1
                } else if field == "description" {
                    2
                } else {
                    3
                },
            );
            if ranks.get(column).is_none_or(|previous| rank < *previous) {
                ranks.insert(column.to_owned(), rank);
                result.insert(column.into(), value.filter(|v| !v.trim().is_empty()));
            }
        }
    }
    for column in COLUMNS {
        if let Some(value) = override_value(tx, game, column)? {
            result.insert(
                column.to_owned(),
                value
                    .as_str()
                    .map(str::to_owned)
                    .filter(|value| !value.trim().is_empty()),
            );
        }
    }
    Ok(result)
}
pub(super) fn is_automatic_description(
    tx: &Transaction<'_>,
    game: &str,
    before: &Projection,
) -> Result<bool> {
    let Some(value) = before.get("description").and_then(Option::as_ref) else {
        return Ok(false);
    };
    let encoded = serde_json::to_string(value).map_err(|_| backend::invalid("简介字段无效。"))?;
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=?1 AND field_name IN ('description','description_zh','description_zh_translation') AND is_user_edited=0 AND value_json=?2) AND NOT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=?1 AND field_name IN ('description','description_zh','description_zh_translation') AND is_user_edited=1)",
        params![game, encoded],
        |row| row.get(0),
    )?)
}

fn source_owns_value(tx: &Transaction<'_>, game: &str, column: &str, value: &str) -> Result<bool> {
    let mut statement = tx.prepare(
        "SELECT provider,field_name,value_json
         FROM metadata_records
         WHERE game_id=?1 AND provider!='manual' AND is_user_edited=0",
    )?;
    let rows = statement.query_map([game], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (provider, field, raw) = row?;
        let base = field.strip_suffix("_translation").unwrap_or(&field);
        let projectable = match (provider.as_str(), base) {
            ("vndb" | "hikarinagi", "title") => "title_en",
            ("bangumi" | "ymgal", "title") | (_, "title_alt") => "title_ja",
            (_, "description_zh") => "description",
            (_, "cover_url") => continue,
            (_, name) => name,
        };
        if projectable == column
            && serde_json::from_str::<String>(&raw).is_ok_and(|candidate| candidate == value)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn merge(
    tx: &Transaction<'_>,
    game: &str,
    before: &Projection,
    old: &Projection,
    new: &Projection,
    automatic_description: bool,
) -> Result<()> {
    preserve_legacy_title(tx, game)?;
    let title_projectable = !manual_title(tx, game)?;
    for column in COLUMNS {
        let overridden = override_present(tx, game, column)?;
        if !overridden && source_order_for(tx, game, column)?.is_empty() {
            continue;
        }
        let value = before.get(column).cloned().flatten();
        let old_value = old.get(column).cloned().flatten();
        let new_value = new.get(column).cloned().flatten();
        // Task-scoped orders can temporarily exclude the source that owns the
        // current value. Check source records independently before treating the
        // value as local data, otherwise a failed provider turns its stale value
        // into an accidental manual override.
        let source_owned = match value.as_deref() {
            Some(value) if old_value.as_deref() != Some(value) => {
                source_owns_value(tx, game, column, value)?
            }
            _ => false,
        };
        if !overridden
            && value.is_some()
            && value != old_value
            && !source_owned
            && !(column == "description" && automatic_description)
            && !(title_projectable && column.starts_with("title_"))
        {
            continue;
        }
        let next = new_value;
        if column == "cover_path" {
            tx.execute(
                "UPDATE games
                 SET cover_asset_sha256=CASE
                         WHEN cover_path IS ?1 THEN cover_asset_sha256
                         ELSE NULL
                     END,
                     cover_path=?1,
                     updated_at=?2
                 WHERE id=?3",
                params![next, backend::now(), game],
            )?;
        } else {
            tx.execute(
                &format!("UPDATE games SET {column}=?1,updated_at=?2 WHERE id=?3"),
                params![next, backend::now(), game],
            )?;
        }
    }
    let language: crate::backend::app_settings::TitleLanguage = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [crate::backend::app_settings::KEY],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|raw| serde_json::from_str::<crate::backend::app_settings::Settings>(&raw).ok())
        .map_or_default(|settings| settings.primary_title_language);
    let projected = projected_title(tx, game, language)?;
    tx.execute(
        "UPDATE games SET title=?1,updated_at=?2 WHERE id=?3 AND title<>?1",
        params![projected, backend::now(), game],
    )?;
    Ok(())
}
impl Database {
    pub(crate) fn metadata_source_order(&self, game: &str) -> Result<Vec<String>> {
        source_order(&self.connection, game)
    }
    pub(crate) fn save_translation_config(
        &mut self,
        settings: &backend::translation::Settings,
    ) -> Result<()> {
        let games = {
            let mut stmt = self.connection.prepare("SELECT id FROM games")?;
            let values = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            values
        };
        let tx = self.connection.transaction()?;
        let mut previous = Vec::new();
        for game in games {
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM game_metadata_policies
                 WHERE game_id=? AND is_locked=1)",
                [&game],
                |r| r.get::<_, bool>(0),
            )? {
                continue;
            }
            let before = current(&tx, &game)?;
            let old = sourced(
                &tx,
                &game,
                before.get("cover_path").and_then(|p| p.as_deref()),
            )?;
            previous.push((game, before, old));
        }
        tx.execute("INSERT INTO settings(id,key,value_json) VALUES(?1,'metadata.translation',?2) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json", params![backend::id(),serde_json::to_string(settings).map_err(|_|backend::invalid("翻译配置无效。"))?])?;
        for (game, before, old) in previous {
            let new = sourced(&tx, &game, None)?;
            let automatic = is_automatic_description(&tx, &game, &before)?;
            merge(&tx, &game, &before, &old, &new, automatic)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn limit_source_tags(&mut self, game: &str, limit: usize) -> Result<()> {
        self.ensure_metadata_unlocked(game)?;
        let order = source_order(&self.connection, game)?;
        let tx = self.connection.transaction()?;
        let mut seen = std::collections::HashSet::new();
        for provider in order {
            let mut stmt = tx.prepare("SELECT id,value_json FROM metadata_records WHERE game_id=?1 AND provider=?2 AND field_name='source_tags' AND is_user_edited=0")?;
            let rows = stmt
                .query_map(params![game, provider], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (id, raw) in rows {
                let raw: String = serde_json::from_str(&raw).unwrap_or_default();
                let tags = raw
                    .lines()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .filter(|t| seen.len() < limit && seen.insert(t.to_lowercase()))
                    .collect::<Vec<_>>()
                    .join("\n");
                tx.execute(
                    "UPDATE metadata_records SET value_json=?1 WHERE id=?2",
                    params![
                        serde_json::to_string(&tags).map_err(|_| backend::invalid("标签无效。"))?,
                        id
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn metadata_binding_revision(
        &self,
        game: &str,
        provider: &str,
        remote: &str,
    ) -> Result<Vec<(String, String, String)>> {
        let mut stmt=self.connection.prepare("SELECT field_name,fetched_at,value_json FROM metadata_records WHERE game_id=?1 AND provider=?2 AND remote_id=?3 AND is_user_edited=0 ORDER BY field_name")?;
        let values = stmt
            .query_map(params![game, provider, remote], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(values)
    }

    pub(crate) fn cover_is_referenced(&self, path: &str) -> Result<bool> {
        Ok(self.connection.query_row("SELECT EXISTS(SELECT 1 FROM games WHERE cover_path=?1) OR EXISTS(SELECT 1 FROM metadata_records WHERE field_name='cover_path' AND value_json=?2)",params![path,serde_json::to_string(path).map_err(|_|backend::invalid("缓存路径无效。"))?],|r|r.get(0))?)
    }

    pub(crate) fn set_metadata_field_orders(
        &mut self,
        game: &str,
        orders: &BTreeMap<String, Vec<String>>,
    ) -> Result<()> {
        self.ensure_metadata_unlocked(game)?;
        let tx = self.connection.transaction()?;
        let before = current(&tx, game)?;
        let old = sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|v| v.as_deref()),
        )?;
        tx.execute(
            "INSERT INTO game_metadata_policies(game_id,field_orders_json,updated_at)
             VALUES(?1,?2,?3)
             ON CONFLICT(game_id) DO UPDATE SET
                 field_orders_json=excluded.field_orders_json,
                 updated_at=excluded.updated_at",
            params![
                game,
                serde_json::to_string(orders).map_err(|_| backend::invalid("字段顺序无效。"))?,
                backend::now()
            ],
        )?;
        let new = sourced(&tx, game, None)?;
        merge(&tx, game, &before, &old, &new, false)?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn metadata_field_orders(
        &self,
        game: &str,
    ) -> Result<BTreeMap<String, Vec<String>>> {
        backend::metadata_sources::FIELDS
            .into_iter()
            .map(|f| Ok((f.to_owned(), source_order_for(&self.connection, game, f)?)))
            .collect()
    }
    /// Selective refresh retains original records for every unselected information group.
    pub(crate) fn retain_metadata_groups(
        &mut self,
        game: &str,
        original: &Database,
        selected: &[String],
    ) -> Result<()> {
        for column in COLUMNS {
            if !selected
                .iter()
                .any(|group| group == backend::metadata_sources::field_group(column))
            {
                let value: Option<String> = original.connection.query_row(
                    &format!("SELECT {column} FROM games WHERE id=?"),
                    [game],
                    |r| r.get(0),
                )?;
                self.connection.execute(
                    &format!("UPDATE games SET {column}=?1 WHERE id=?2"),
                    params![value, game],
                )?;
            }
        }
        let old = original.get_game(game)?.metadata;
        let current = self.get_game(game)?.metadata;
        for f in current.iter().filter(|f| {
            !f.manually_edited
                && f.provider != "manual"
                && !(f.provider == "kun" && backend::kun::is_auxiliary(&f.field))
                && !selected
                    .iter()
                    .any(|g| g == backend::metadata_sources::field_group(&f.field))
        }) {
            self.connection.execute("DELETE FROM metadata_records WHERE game_id=?1 AND provider=?2 AND field_name=?3 AND is_user_edited=0",params![game,f.provider,f.field])?;
        }
        for f in old.iter().filter(|f| {
            !f.manually_edited
                && f.provider != "manual"
                && !(f.provider == "kun" && backend::kun::is_auxiliary(&f.field))
                && !selected
                    .iter()
                    .any(|g| g == backend::metadata_sources::field_group(&f.field))
        }) {
            let source_url: Option<String> = original.connection.query_row("SELECT source_url FROM metadata_records WHERE game_id=?1 AND provider=?2 AND field_name=?3", params![game,f.provider,f.field], |r| r.get(0))?;
            self.connection.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,fetched_at,source_url,is_user_edited) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0) ON CONFLICT(game_id,provider,field_name) DO UPDATE SET remote_id=excluded.remote_id,value_json=excluded.value_json,fetched_at=excluded.fetched_at,source_url=excluded.source_url WHERE metadata_records.is_user_edited=0", params![backend::id(),game,f.provider,f.remote_id,f.field,f.value,f.fetched_at,source_url])?;
        }
        if !selected
            .iter()
            .any(|g| matches!(g.as_str(), "title_ja" | "title_zh" | "title_en"))
        {
            self.connection.execute(
                "DELETE FROM aliases WHERE game_id=? AND provider!='manual'",
                [game],
            )?;
            let mut stmt=original.connection.prepare("SELECT alias,language,provider FROM aliases WHERE game_id=? AND provider!='manual'")?;
            let aliases = stmt.query_map([game], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in aliases {
                let (alias, language, provider) = row?;
                self.connection.execute("INSERT OR IGNORE INTO aliases(id,game_id,alias,language,provider) VALUES(?1,?2,?3,?4,?5)",params![backend::id(),game,alias,language,provider])?;
            }
        }
        Ok(())
    }

    pub(crate) fn set_metadata_priority(&mut self, game: &str, order: &[String]) -> Result<()> {
        self.ensure_metadata_unlocked(game)?;
        let tx = self.connection.transaction()?;
        let before = current(&tx, game)?;
        let old = sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|v| v.as_deref()),
        )?;
        tx.execute(
            "INSERT INTO game_metadata_policies(game_id,source_priority_json,updated_at)
             VALUES(?1,?2,?3)
             ON CONFLICT(game_id) DO UPDATE SET
                 source_priority_json=excluded.source_priority_json,
                 updated_at=excluded.updated_at",
            params![
                game,
                serde_json::to_string(order).map_err(|_| backend::invalid("排序无效。"))?,
                backend::now()
            ],
        )?;
        let new = sourced(&tx, game, None)?;
        merge(&tx, game, &before, &old, &new, false)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn translation_revision(&self, game: &str) -> Result<Vec<(String, Option<String>)>> {
        let mut statement = self
            .connection
            .prepare("SELECT id,remote_id FROM metadata_records WHERE game_id=? ORDER BY id")?;
        let rows = statement.query_map([game], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
    /// Persist a complete translation batch atomically, keeping each original binding and URL.
    pub(crate) fn apply_translation_fields(
        &mut self,
        game: &str,
        fields: &[(String, String, String, String)],
    ) -> Result<()> {
        self.ensure_metadata_unlocked(game)?;
        let tx = self.connection.transaction()?;
        let before = current(&tx, game)?;
        let old = sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|value| value.as_deref()),
        )?;
        let automatic_description = is_automatic_description(&tx, game, &before)?;
        for (provider, original_field, output_field, value) in fields {
            tx.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url,fetched_at) SELECT ?1,game_id,provider,remote_id,?2,?3,source_url,?4 FROM metadata_records WHERE game_id=?5 AND provider=?6 AND field_name=?7 AND is_user_edited=0 AND remote_id IS NOT NULL ON CONFLICT(game_id,provider,field_name) DO UPDATE SET remote_id=excluded.remote_id,value_json=excluded.value_json,source_url=excluded.source_url,fetched_at=excluded.fetched_at WHERE metadata_records.is_user_edited=0", params![backend::id(),output_field,serde_json::to_string(value).map_err(|_|backend::invalid("译文字段无效。"))?,backend::now(),game,provider,original_field])?;
        }
        let new = sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|value| value.as_deref()),
        )?;
        merge(&tx, game, &before, &old, &new, automatic_description)?;
        tx.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_remote_fields(
        &mut self,
        game: &str,
        provider: &str,
        remote_id: &str,
        fields: &[(String, String)],
        aliases: &[(String, String)],
        fetched_at: &str,
        replace: bool,
    ) -> Result<MatchResult> {
        self.get_game(game)?;
        self.ensure_metadata_unlocked(game)?;
        let provider = provider.trim().to_ascii_lowercase();
        let remote_id = remote_id.trim();
        if remote_id.is_empty() {
            return Err(backend::invalid("远端资料标识不能为空。"));
        }
        let tx = self.connection.transaction()?;
        let before = current(&tx, game)?;
        let old = sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|v| v.as_deref()),
        )?;
        let automatic_description = is_automatic_description(&tx, game, &before)?;
        if provider == "manual" {
            for (field, value) in fields {
                tx.execute("INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at) VALUES(?1,?2,?3,?4) ON CONFLICT(game_id,field_name) DO UPDATE SET value_json=excluded.value_json,updated_at=excluded.updated_at", params![game,field,serde_json::to_string(value).map_err(|_| backend::invalid("Invalid metadata"))?,fetched_at])?;
            }
            let new = sourced(&tx, game, None)?;
            merge(&tx, game, &before, &old, &new, automatic_description)?;
            tx.commit()?;
            return Ok(MatchResult {
                game_id: game.into(),
                provider,
                remote_id: remote_id.into(),
                matched_at: fetched_at.into(),
                translation_message: None,
                supplementation_message: None,
                cover_message: None,
            });
        }

        let url = match provider.as_str() {
            "vndb" => format!("https://vndb.org/{remote_id}"),
            "bangumi" => format!("https://bgm.tv/subject/{remote_id}"),
            "ymgal" => format!("https://www.ymgal.games/ga{remote_id}"),
            "kun" => format!("https://www.kungal.com/galgame/{remote_id}"),
            "hikarinagi" => format!("https://www.hikarinagi.org/galgames/{remote_id}"),
            "hikarifield" => "https://store.hikarifield.co.jp/".into(),
            "steam" => format!("https://store.steampowered.com/app/{remote_id}/"),
            _ => format!("https://www.hikarinagi.org/galgames/{remote_id}"),
        };
        let old_remote_ids = {
            let mut statement = tx.prepare(
                "SELECT DISTINCT remote_id
                 FROM metadata_records
                 WHERE game_id=?1 AND provider=?2
                   AND remote_id IS NOT NULL AND trim(remote_id)<>''",
            )?;
            let rows =
                statement.query_map(params![game, &provider], |row| row.get::<_, String>(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let entity_type = super::external_ids::entity_type_for_provider(&provider);
        if replace {
            super::external_ids::confirm_with_connection(
                &tx,
                game,
                &provider,
                entity_type,
                remote_id,
                super::external_ids::IdentityOrigin::Manual,
                Some(&url),
            )?;
            super::external_ids::retain_only_external_id_with_connection(
                &tx,
                game,
                &provider,
                entity_type,
                Some(remote_id),
            )?;
        } else {
            match super::external_ids::observe_with_connection(
                &tx,
                game,
                &provider,
                entity_type,
                remote_id,
                super::external_ids::IdentityOrigin::Import,
                Some(&url),
            )? {
                super::external_ids::IdentityResolution::Confirmed(confirmed)
                    if confirmed == game => {}
                super::external_ids::IdentityResolution::Confirmed(_)
                | super::external_ids::IdentityResolution::Conflict => {
                    return Err(ServiceError(
                        ErrorCode::Conflict,
                        "远端资料已确认给另一作品，请先检查作品匹配。",
                    ));
                }
                super::external_ids::IdentityResolution::Unbound => {
                    return Err(backend::invalid("远端资料身份未能保存。"));
                }
            }
        }
        let rebound = old_remote_ids.iter().any(|old| old != remote_id);
        if replace || rebound {
            tx.execute("DELETE FROM metadata_records WHERE game_id=?1 AND provider=?2 AND is_user_edited=0", params![game,&provider])?;
            tx.execute(
                "DELETE FROM aliases WHERE game_id=?1 AND provider=?2",
                params![game, &provider],
            )?;
        }
        for (field, value) in fields.iter().filter(|(_, value)| !value.trim().is_empty()) {
            let translation = match field.as_str() {
                "title" | "title_zh" | "title_en" | "title_ja" | "title_alt" => {
                    Some("title_zh_translation")
                }
                "description" | "description_zh" => Some("description_zh_translation"),
                "developer" => Some("developer_translation"),
                "publisher" => Some("publisher_translation"),
                "source_tags" => Some("source_tags_translation"),
                _ => None,
            };
            if let Some(translation) = translation {
                tx.execute("DELETE FROM metadata_records WHERE game_id=?1 AND provider=?2 AND field_name=?3 AND is_user_edited=0 AND EXISTS(SELECT 1 FROM metadata_records original WHERE original.game_id=?1 AND original.provider=?2 AND original.field_name=?4 AND original.value_json!=?5)", params![game,provider,translation,field,serde_json::to_string(value).map_err(|_|backend::invalid("资料字段无效。"))?])?;
            }
            tx.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url,fetched_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(game_id,provider,field_name) DO UPDATE SET remote_id=excluded.remote_id,value_json=excluded.value_json,source_url=excluded.source_url,fetched_at=excluded.fetched_at WHERE metadata_records.is_user_edited=0", params![backend::id(),game,&provider,remote_id,field,serde_json::to_string(value).map_err(|_|backend::invalid("资料字段无效。"))?,&url,fetched_at])?;
        }
        for (alias, language) in aliases.iter().filter(|(alias, _)| !alias.trim().is_empty()) {
            tx.execute("INSERT INTO aliases(id,game_id,alias,language,provider) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(game_id,alias,language) DO NOTHING", params![backend::id(),game,alias,language,&provider])?;
        }
        let new = sourced(&tx, game, None)?;
        merge(&tx, game, &before, &old, &new, automatic_description)?;
        tx.execute(
            "DELETE FROM settings WHERE key=?",
            [format!("metadata.candidates.{game}")],
        )?;
        tx.commit()?;
        Ok(MatchResult {
            game_id: game.into(),
            provider,
            remote_id: remote_id.into(),
            matched_at: fetched_at.into(),
            translation_message: None,
            supplementation_message: None,
            cover_message: None,
        })
    }
    pub fn unbind_metadata(&mut self, game: &str, provider: &str) -> Result<()> {
        self.get_game(game)?;
        self.ensure_metadata_unlocked(game)?;
        let provider = provider.trim().to_ascii_lowercase();
        let tx = self.connection.transaction()?;
        let before = current(&tx, game)?;
        let old = sourced(
            &tx,
            game,
            before.get("cover_path").and_then(|v| v.as_deref()),
        )?;
        let automatic_description = is_automatic_description(&tx, game, &before)?;
        let entity_type = super::external_ids::entity_type_for_provider(&provider);
        super::external_ids::retain_only_external_id_with_connection(
            &tx,
            game,
            &provider,
            entity_type,
            None,
        )?;
        // Retain hand-edited provenance, but detach its remote identity.
        tx.execute("UPDATE metadata_records SET remote_id=NULL,source_url=NULL WHERE game_id=?1 AND provider=?2 AND is_user_edited=1", params![game,&provider])?;
        tx.execute(
            "DELETE FROM metadata_records WHERE game_id=?1 AND provider=?2 AND is_user_edited=0",
            params![game, &provider],
        )?;
        tx.execute(
            "DELETE FROM aliases WHERE game_id=?1 AND provider=?2",
            params![game, &provider],
        )?;
        let new = sourced(&tx, game, None)?;
        merge(&tx, game, &before, &old, &new, automatic_description)?;
        tx.execute(
            "DELETE FROM settings WHERE key=?",
            [format!("metadata.candidates.{game}")],
        )?;
        if provider == "bangumi" {
            tx.execute(
                "DELETE FROM settings WHERE key=?",
                [format!("bangumi.cover.{game}")],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
