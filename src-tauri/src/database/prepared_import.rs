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
            tx.execute("UPDATE games SET status=CASE WHEN status='pending_confirmation' AND ?1<>'pending_confirmation' THEN ?1 ELSE status END WHERE id=?2", params![status,game_id])?;
        }
        let working_directory = executable
            .and_then(|path| std::path::Path::new(path).parent())
            .and_then(|path| path.to_str());
        let evidence =
            serde_json::to_string(candidates).map_err(|_| backend::invalid("入口候选无效。"))?;
        tx.execute("INSERT INTO game_installations(id,game_id,absolute_path,folder_name,source,executable_path,working_directory,scan_status,scanned_at,product_name,company_name) VALUES(?1,?2,?3,?4,'manual',?5,?6,'scanned',?7,?8,?9) ON CONFLICT(id) DO UPDATE SET scan_status='scanned',scanned_at=excluded.scanned_at,executable_path=coalesce(excluded.executable_path,game_installations.executable_path)", params![install_id,game_id,directory,folder,executable,working_directory,backend::now(),candidates.first().and_then(|c|c.product_name.as_ref()),candidates.first().and_then(|c|c.company_name.as_ref())])?;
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
                "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,'true')",
                params![backend::id(), format!("metadata.generated_title.{game_id}")],
            )?;
        }
        if let Some(snapshot) = snapshot {
            if is_new {
                tx.execute(
                    "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,'true')",
                    params![backend::id(), format!("metadata.generated_title.{game_id}")],
                )?;
                tx.execute(
                    "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3)",
                    params![
                        backend::id(),
                        format!("metadata.priority.{game_id}"),
                        serde_json::to_string(&snapshot.priority)
                            .map_err(|_| backend::invalid("来源顺序无效。"))?
                    ],
                )?;
            }
            if is_new {
                tx.execute(
                    "INSERT INTO settings(id,key,value_json) VALUES(?1,?2,?3)",
                    params![
                        backend::id(),
                        format!("metadata.field_orders.{game_id}"),
                        serde_json::to_string(&snapshot.field_orders)
                            .map_err(|_| backend::invalid("字段顺序无效。"))?
                    ],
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
                        tx.execute(&format!("UPDATE games SET {column}=?1 WHERE id=?2 AND ({column} IS NULL OR {column}='') AND NOT EXISTS(SELECT 1 FROM settings WHERE key='metadata.locked.'||games.id AND value_json='true') AND NOT EXISTS(SELECT 1 FROM metadata_records WHERE game_id=games.id AND field_name=?3 AND is_user_edited=1)"), params![value,game_id,column])?;
                    }
                }
            }
            let metadata_locked = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key=? AND value_json='true')",
                [format!("metadata.locked.{game_id}")],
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
