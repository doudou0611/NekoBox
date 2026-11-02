//! Backend-owned snapshots; never accepts frontend metadata fields or SQL.
use super::Database;
use crate::{
    backend::{self, types::ExecutableCandidate, Result, ServiceError},
    domain::{models::GameDetail, protocol::ErrorCode},
};
use rusqlite::{params, OptionalExtension};

#[derive(Clone)]
pub(crate) struct PreparedField {
    pub provider: String,
    pub remote_id: String,
    pub field: String,
    pub value_json: String,
    pub source_url: Option<String>,
    pub fetched_at: String,
}
#[derive(Clone)]
pub(crate) struct MetadataSnapshot {
    pub priority: Vec<String>,
    pub field_orders: std::collections::BTreeMap<String, Vec<String>>,
    pub title: String,
    pub title_zh: Option<String>,
    pub title_ja: Option<String>,
    pub title_en: Option<String>,
    pub developer: Option<String>,
    pub release_date: Option<String>,
    pub description: Option<String>,
    pub cover_path: String,
    pub fields: Vec<PreparedField>,
    pub aliases: Vec<(String, String, String)>,
}
enum ImportTarget<'a> {
    Automatic,
    Steam(&'a str),
    Existing(&'a str),
}
impl Database {
    pub(crate) fn prepared_import_target(
        &self,
        title: &str,
        snapshot: &MetadataSnapshot,
        steam_app_id: Option<&str>,
    ) -> Result<Option<GameDetail>> {
        super::import_identity::target(&self.connection, title, Some(snapshot), steam_app_id)?
            .map(|id| self.get_game(&id))
            .transpose()
    }

    pub(crate) fn prepared_metadata(&self, game_id: &str) -> Result<MetadataSnapshot> {
        let game = self.get_game(game_id)?;
        let mut statement = self.connection.prepare("SELECT provider,remote_id,field_name,value_json,source_url,fetched_at FROM metadata_records WHERE game_id=? AND remote_id IS NOT NULL AND is_user_edited=0")?;
        let fields = statement
            .query_map([game_id], |r| {
                Ok(PreparedField {
                    provider: r.get(0)?,
                    remote_id: r.get(1)?,
                    field: r.get(2)?,
                    value_json: r.get(3)?,
                    source_url: r.get(4)?,
                    fetched_at: r.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut statement = self
            .connection
            .prepare("SELECT alias,language,provider FROM aliases WHERE game_id=?")?;
        let aliases = statement
            .query_map([game_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let cover_path = self
            .connection
            .query_row("SELECT cover_path FROM games WHERE id=?", [game_id], |r| {
                r.get::<_, Option<String>>(0)
            })?
            .ok_or_else(|| backend::invalid("封面尚未保存到本地，不计入刮削成功。"))?;
        let priority = super::metadata::source_order(&self.connection, game_id)?;
        Ok(MetadataSnapshot {
            field_orders: self.metadata_field_orders(game_id)?,
            priority,
            title: game.summary.title,
            title_zh: game.summary.title_zh,
            title_ja: game.summary.title_ja,
            title_en: game.summary.title_en,
            developer: game.summary.developer,
            release_date: game.summary.release_date,
            description: game.description,
            cover_path,
            fields,
            aliases,
        })
    }

    /// All confirmed rows commit together. A conflict or failed insert leaves no half-game.
    pub(crate) fn import_prepared(
        &mut self,
        directory: &str,
        title: &str,
        executable: Option<&str>,
        candidates: &[ExecutableCandidate],
        snapshot: Option<&MetadataSnapshot>,
    ) -> Result<GameDetail> {
        self.import_prepared_with(
            directory,
            title,
            executable,
            candidates,
            snapshot,
            ImportTarget::Automatic,
        )
    }

    pub(crate) fn add_local_version(
        &mut self,
        game_id: &str,
        directory: &str,
        executable: Option<&str>,
        candidates: &[ExecutableCandidate],
    ) -> Result<GameDetail> {
        let title = self.get_game(game_id)?.summary.title;
        self.import_prepared_with(
            directory,
            &title,
            executable,
            candidates,
            None,
            ImportTarget::Existing(game_id),
        )
    }

    pub(crate) fn import_prepared_steam(
        &mut self,
        directory: &str,
        title: &str,
        app_id: &str,
        snapshot: Option<&MetadataSnapshot>,
    ) -> Result<GameDetail> {
        self.import_prepared_with(
            directory,
            title,
            None,
            &[],
            snapshot,
            ImportTarget::Steam(app_id),
        )
    }

    fn import_prepared_with(
        &mut self,
        directory: &str,
        title: &str,
        executable: Option<&str>,
        candidates: &[ExecutableCandidate],
        snapshot: Option<&MetadataSnapshot>,
        identity: ImportTarget<'_>,
    ) -> Result<GameDetail> {
        let (steam_app_id, explicit_game) = match identity {
            ImportTarget::Automatic => (None, None),
            ImportTarget::Steam(id) => (Some(id), None),
            ImportTarget::Existing(id) => (None, Some(id)),
        };
        let title = snapshot.map_or(title, |value| value.title.as_str()).trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(backend::invalid("作品名称需要 1～200 个字符。"));
        }
        let tx = self.connection.transaction()?;
        let existing = super::import_identity::installation_at_path(&tx, directory, false)?;
        if existing
            .as_ref()
            .is_some_and(|(_, _, status)| status != "ignored")
        {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "该路径已在游戏库中，请刷新识别列表。",
            ));
        }
        let target = if let Some(id) = explicit_game {
            Some(id.to_owned())
        } else {
            super::import_identity::target(&tx, title, snapshot, steam_app_id)?
        };
        if existing
            .as_ref()
            .is_some_and(|(_, game, _)| target.as_ref().is_some_and(|id| id != game))
        {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "此路径的历史记录属于另一作品，请检查资料匹配。",
            ));
        }
        let game_id = target
            .or_else(|| existing.as_ref().map(|(_, game, _)| game.clone()))
            .unwrap_or_else(backend::id);
        let is_new = !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id=?)",
            [&game_id],
            |r| r.get::<_, bool>(0),
        )?;
        let install_id = existing
            .as_ref()
            .map(|(id, _, _)| id.clone())
            .unwrap_or_else(backend::id);
        let folder = std::path::Path::new(directory)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let status = if executable.is_some() || steam_app_id.is_some() {
            "not_started"
        } else {
            "pending_confirmation"
        };
        if is_new {
            tx.execute("INSERT INTO games(id,title,title_zh,title_ja,title_en,developer,release_date,description,cover_path,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)", params![game_id,title,snapshot.and_then(|s|s.title_zh.as_deref()),snapshot.and_then(|s|s.title_ja.as_deref()),snapshot.and_then(|s|s.title_en.as_deref()),snapshot.and_then(|s|s.developer.as_deref()),snapshot.and_then(|s|s.release_date.as_deref()),snapshot.and_then(|s|s.description.as_deref()),snapshot.map(|s|s.cover_path.as_str()),status])?;
        } else if explicit_game.is_none() {
            tx.execute("UPDATE game_player_state SET status=?1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE game_id=?2 AND status='pending_confirmation' AND ?1<>'pending_confirmation'", params![status,game_id])?;
        }
        let working_directory = executable
            .and_then(|path| std::path::Path::new(path).parent())
            .and_then(|path| path.to_str());
        let device_id = super::installation_versions::current_device_id(&tx)?;
        let normalized_path = super::installation_versions::normalize_installation_path(directory);
        let path_case_sensitive = matches!(
            super::installation_versions::installation_path_semantics_for(directory),
            super::installation_versions::InstallationPathSemantics::Posix
        );
        let import_origin = if steam_app_id.is_some() {
            "steam"
        } else {
            "manual"
        };
        let evidence =
            serde_json::to_string(candidates).map_err(|_| backend::invalid("入口候选无效。"))?;
        tx.execute(
            "INSERT INTO game_installations(
                id,game_id,absolute_path,folder_name,source,executable_path,
                working_directory,scan_status,scanned_at,product_name,company_name,
                device_id,normalized_path,path_case_sensitive,removed_at,
                availability,import_origin
             ) VALUES(
                ?1,?2,?3,?4,'manual',?5,?6,'scanned',?7,?8,?9,
                ?10,?11,?12,NULL,'unverified',?13
             )
             ON CONFLICT(id) DO UPDATE SET
                absolute_path=excluded.absolute_path,
                folder_name=excluded.folder_name,
                executable_path=coalesce(
                    excluded.executable_path,
                    game_installations.executable_path
                ),
                working_directory=coalesce(
                    excluded.working_directory,
                    game_installations.working_directory
                ),
                scan_status='scanned',
                scanned_at=excluded.scanned_at,
                product_name=coalesce(
                    excluded.product_name,
                    game_installations.product_name
                ),
                company_name=coalesce(
                    excluded.company_name,
                    game_installations.company_name
                ),
                device_id=excluded.device_id,
                normalized_path=excluded.normalized_path,
                path_case_sensitive=excluded.path_case_sensitive,
                removed_at=NULL,
                availability='unverified',
                import_origin=CASE
                    WHEN game_installations.scan_status='ignored'
                    THEN excluded.import_origin
                    ELSE game_installations.import_origin
                END,
                updated_at=excluded.scanned_at",
            params![
                install_id,
                game_id,
                directory,
                folder,
                executable,
                working_directory,
                backend::now(),
                candidates.first().and_then(|c| c.product_name.as_ref()),
                candidates.first().and_then(|c| c.company_name.as_ref()),
                device_id,
                normalized_path,
                path_case_sensitive,
                import_origin,
            ],
        )?;
        if let Some(app_id) = steam_app_id {
            tx.execute("UPDATE game_installations SET source='steam',steam_app_id=?1,working_directory=?2,track_after_launcher_exit=1 WHERE id=?3", params![app_id, directory, install_id])?;
        }
        tx.execute(
            "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",
            params![
                backend::id(),
                format!("scan.candidates.{install_id}"),
                evidence
            ],
        )?;
        if is_new && steam_app_id.is_some() && snapshot.is_none() {
            tx.execute(
                "INSERT INTO game_metadata_policies(game_id,generated_title,updated_at)
                 VALUES(?1,1,?2)
                 ON CONFLICT(game_id) DO UPDATE SET
                     generated_title=1,
                     updated_at=excluded.updated_at",
                params![game_id, backend::now()],
            )?;
        }
        if let Some(app_id) = steam_app_id {
            match super::external_ids::observe_with_connection(
                &tx,
                &game_id,
                "steam",
                super::external_ids::ExternalEntity::StoreApp,
                app_id,
                super::external_ids::IdentityOrigin::Import,
                None,
            )? {
                super::external_ids::IdentityResolution::Confirmed(confirmed)
                    if confirmed == game_id => {}
                _ => {
                    return Err(ServiceError(
                        ErrorCode::Conflict,
                        "Steam AppID 对应多个库内作品，请先检查作品匹配。",
                    ));
                }
            }
        }
        if let Some(snapshot) = snapshot {
            let mut identities =
                std::collections::BTreeMap::<(String, String), Option<String>>::new();
            for field in &snapshot.fields {
                let provider = field.provider.trim().to_ascii_lowercase();
                if provider.is_empty() || field.remote_id.trim().is_empty() {
                    continue;
                }
                identities
                    .entry((provider, field.remote_id.trim().to_owned()))
                    .or_insert_with(|| field.source_url.clone());
            }
            for ((provider, external_id), source_url) in identities {
                let entity_type = super::external_ids::entity_type_for_provider(&provider);
                match super::external_ids::observe_with_connection(
                    &tx,
                    &game_id,
                    &provider,
                    entity_type,
                    &external_id,
                    super::external_ids::IdentityOrigin::Import,
                    source_url.as_deref(),
                )? {
                    super::external_ids::IdentityResolution::Confirmed(confirmed)
                        if confirmed == game_id => {}
                    _ => {
                        return Err(ServiceError(
                            ErrorCode::Conflict,
                            "资料标识对应多个库内作品，请先检查作品匹配。",
                        ));
                    }
                }
            }
            if is_new {
                let priority = serde_json::to_string(&snapshot.priority)
                    .map_err(|_| backend::invalid("来源顺序无效。"))?;
                let field_orders = serde_json::to_string(&snapshot.field_orders)
                    .map_err(|_| backend::invalid("字段顺序无效。"))?;
                tx.execute(
                    "INSERT INTO game_metadata_policies(
                         game_id,generated_title,source_priority_json,
                         field_orders_json,updated_at
                     ) VALUES(?1,1,?2,?3,?4)
                     ON CONFLICT(game_id) DO UPDATE SET
                         generated_title=1,
                         source_priority_json=excluded.source_priority_json,
                         field_orders_json=excluded.field_orders_json,
                         updated_at=excluded.updated_at",
                    params![game_id, priority, field_orders, backend::now()],
                )?;
            }
            if !is_new {
                for (column, value) in [
                    ("title_zh", snapshot.title_zh.as_deref()),
                    ("title_ja", snapshot.title_ja.as_deref()),
                    ("title_en", snapshot.title_en.as_deref()),
                    ("developer", snapshot.developer.as_deref()),
                    ("release_date", snapshot.release_date.as_deref()),
                    ("description", snapshot.description.as_deref()),
                    ("cover_path", Some(snapshot.cover_path.as_str())),
                ] {
                    if let Some(value) = value {
                        tx.execute(&format!("UPDATE games SET {column}=?1 WHERE id=?2 AND ({column} IS NULL OR {column}='') AND NOT EXISTS(SELECT 1 FROM game_metadata_policies WHERE game_id=games.id AND is_locked=1) AND NOT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=games.id AND field_name=?3 AND is_user_edited=1)"), params![value,game_id,column])?;
                    }
                }
            }
            let metadata_locked = tx.query_row(
                "SELECT COALESCE((
                     SELECT is_locked FROM game_metadata_policies WHERE game_id=?
                 ),0)",
                [&game_id],
                |row| row.get::<_, bool>(0),
            )?;
            if !metadata_locked {
                for field in &snapshot.fields {
                    tx.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url,fetched_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(game_id,provider,field_name) DO NOTHING", params![backend::id(),game_id,field.provider,field.remote_id,field.field,field.value_json,field.source_url,field.fetched_at])?;
                }
            }
            for (alias, language, provider) in &snapshot.aliases {
                tx.execute("INSERT INTO aliases(id,game_id,alias,language,provider) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(game_id,alias,language) DO NOTHING", params![backend::id(),game_id,alias,language,provider])?;
            }
        }
        let projected = super::metadata::projected_title(&tx, &game_id, title_language(&tx)?)?;
        tx.execute(
            "UPDATE games SET title=?1 WHERE id=?2",
            params![projected, game_id],
        )?;
        tx.commit()?;
        self.get_game(&game_id)
    }
}
fn title_language(
    tx: &rusqlite::Transaction<'_>,
) -> Result<crate::backend::app_settings::TitleLanguage> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT value_json FROM settings WHERE key=?",
            [crate::backend::app_settings::KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|raw| serde_json::from_str::<crate::backend::app_settings::Settings>(&raw).ok())
        .unwrap_or_default()
        .primary_title_language)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(title_en: Option<&str>) -> MetadataSnapshot {
        MetadataSnapshot {
            priority: vec!["vndb".into(), "bangumi".into()],
            field_orders: std::collections::BTreeMap::from([(
                "title".into(),
                vec!["vndb".into(), "bangumi".into()],
            )]),
            title: "Canonical".into(),
            title_zh: None,
            title_ja: None,
            title_en: title_en.map(str::to_owned),
            developer: None,
            release_date: None,
            description: None,
            cover_path: "covers/canonical.png".into(),
            fields: vec![PreparedField {
                provider: "vndb".into(),
                remote_id: "v17".into(),
                field: "title".into(),
                value_json: "\"Canonical\"".into(),
                source_url: Some("https://vndb.org/v17".into()),
                fetched_at: backend::now(),
            }],
            aliases: vec![],
        }
    }

    #[test]
    fn prepared_import_uses_canonical_metadata_policy_for_writes_and_lock_reads() {
        let mut database = Database::in_memory().unwrap();
        let imported = database
            .import_prepared(
                "/Games/Canonical",
                "Fallback",
                Some("/Games/Canonical/game.exe"),
                &[],
                Some(&snapshot(None)),
            )
            .unwrap();
        let game_id = imported.summary.id.clone();

        let (generated, priority, orders): (bool, String, String) = database
            .connection
            .query_row(
                "SELECT generated_title,source_priority_json,field_orders_json
                 FROM game_metadata_policies WHERE game_id=?",
                [&game_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert!(generated);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&priority).unwrap(),
            serde_json::json!(["vndb", "bangumi"])
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&orders).unwrap(),
            serde_json::json!({"title": ["vndb", "bangumi"]})
        );

        database
            .put_setting(
                &format!("metadata.locked.{game_id}"),
                &serde_json::Value::Bool(true),
            )
            .unwrap();
        let legacy_keys: i64 = database
            .connection
            .query_row(
                "SELECT count(*) FROM settings
                 WHERE key IN (?1,?2,?3,?4)",
                params![
                    format!("metadata.generated_title.{game_id}"),
                    format!("metadata.priority.{game_id}"),
                    format!("metadata.field_orders.{game_id}"),
                    format!("metadata.locked.{game_id}"),
                ],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy_keys, 0);

        database
            .import_prepared(
                "/Games/Canonical-alt",
                "Fallback",
                Some("/Games/Canonical-alt/game.exe"),
                &[],
                Some(&snapshot(Some("must not overwrite"))),
            )
            .unwrap();
        assert_eq!(database.get_game(&game_id).unwrap().summary.title_en, None);
    }

    #[test]
    fn title_only_import_requires_choice_among_duplicates_without_merging_unique_titles() {
        let mut database = Database::in_memory().unwrap();
        database
            .connection
            .execute(
                "INSERT INTO games(id,title) VALUES('existing','Same title')",
                [],
            )
            .unwrap();

        let separate = database
            .import_prepared("/Games/Separate", "Same title", None, &[], None)
            .unwrap();
        assert_ne!(separate.summary.id, "existing");
        assert!(database
            .import_prepared("/Games/Ambiguous", "Same title", None, &[], None)
            .is_err());
        assert_eq!(database.home_summary().unwrap().game_count, 2);
    }
}
