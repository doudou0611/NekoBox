use super::Database;
use crate::backend::{
    self,
    hikarifield::{App, LibraryEntry, Ownership},
    Result, ServiceError,
};
use crate::domain::protocol::ErrorCode;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeSet;

/// Legacy packages retained metadata IDs but omitted the storefront association.
pub(super) fn restore_hf_links(db: &Connection, game_ids: &[String]) -> Result<()> {
    let mut restored_app_ids = BTreeSet::new();
    for game_id in game_ids {
        let key = format!("hikarifield.game.{game_id}");
        let raw: Option<String> = db
            .query_row("SELECT value_json FROM settings WHERE key=?", [&key], |r| {
                r.get(0)
            })
            .optional()?;
        let mut ownership = if let Some(raw) = raw {
            serde_json::from_str::<Ownership>(&raw)
                .map_err(|_| backend::invalid("HikariField 游戏关联无效。"))?
        } else {
            let mut stmt = db.prepare("SELECT DISTINCT remote_id FROM metadata_records WHERE game_id=? AND provider='hikarifield' AND remote_id IS NOT NULL")?;
            let ids = stmt
                .query_map([game_id], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if ids.is_empty() {
                continue;
            }
            if ids.len() != 1 {
                return Err(backend::invalid("备份中的 HikariField 游戏标识存在冲突。"));
            }
            let app_id = ids[0]
                .parse::<u64>()
                .map_err(|_| backend::invalid("HikariField 游戏标识无效。"))?;
            let title: String =
                db.query_row("SELECT title FROM games WHERE id=?", [game_id], |r| {
                    r.get(0)
                })?;
            Ownership {
                owners: vec![],
                app: serde_json::from_value(serde_json::json!({
                    "id": app_id, "tag": "", "name": title,
                }))
                .map_err(|_| backend::invalid("HikariField 游戏关联无效。"))?,
                metadata_restored: true,
            }
        };
        if ownership.app.id == 0 || ownership.app.id > i64::MAX as u64 {
            return Err(backend::invalid("HikariField 游戏标识无效。"));
        }
        if !restored_app_ids.insert(ownership.app.id) {
            return Err(backend::invalid(
                "备份中的 HikariField 游戏关联重复，请检查作品记录。",
            ));
        }
        ownership.metadata_restored = true;
        super::external_ids::save_hf_ownership(db, game_id, &ownership, &backend::now())
            .map_err(|_| backend::invalid("HikariField 游戏标识存在冲突。"))?;
    }
    Ok(())
}

impl Database {
    pub fn hf_ownership(&self, game_id: &str) -> Result<Ownership> {
        let exists = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id=?1)",
            [game_id],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Err(backend::missing());
        }
        if let Some(ownership) =
            super::external_ids::hf_ownership_with_connection(&self.connection, game_id)?
        {
            return Ok(ownership);
        }
        Err(backend::missing())
    }
    pub fn hf_entry(&self, game_id: &str) -> Result<Option<LibraryEntry>> {
        let ownership = self.hf_ownership(game_id);
        match ownership {
            Ok(o) => Ok(Some(LibraryEntry {
                app_id: o.app.id,
                released: o.app.released == 1,
                metadata_restored: o.metadata_restored,
            })),
            Err(ServiceError(ErrorCode::NotFound, _)) => Ok(None),
            Err(error) => Err(error),
        }
    }
    fn hf_game_id(&self, app_id: u64) -> Result<Option<String>> {
        match super::external_ids::resolve_with_connection(
            &self.connection,
            "hikarifield",
            super::external_ids::ExternalEntity::StoreApp,
            &app_id.to_string(),
        )? {
            super::external_ids::IdentityResolution::Confirmed(game_id) => Ok(Some(game_id)),
            super::external_ids::IdentityResolution::Conflict => Err(ServiceError(
                ErrorCode::Conflict,
                "HikariField 游戏标识对应多个库内作品，请先检查作品匹配。",
            )),
            super::external_ids::IdentityResolution::Unbound => Ok(None),
        }
    }
    pub fn import_hf_app(
        &mut self,
        account_id: u64,
        app: &App,
        cover: Option<&str>,
    ) -> Result<bool> {
        if account_id == 0 || account_id > i64::MAX as u64 {
            return Err(backend::invalid("HikariField 账号标识超出支持范围。"));
        }
        let mapped = self.hf_game_id(app.id)?;
        let is_new = mapped.is_none();
        let game_id = mapped.unwrap_or_else(backend::id);
        let mut ownership = if is_new {
            Ownership {
                owners: vec![],
                app: app.clone(),
                metadata_restored: false,
            }
        } else {
            match self.hf_ownership(&game_id) {
                Ok(ownership) => ownership,
                Err(ServiceError(ErrorCode::NotFound, _)) => Ownership {
                    owners: vec![],
                    app: app.clone(),
                    metadata_restored: false,
                },
                Err(error) => return Err(error),
            }
        };
        if !ownership.owners.contains(&account_id) {
            ownership.owners.push(account_id);
        }
        ownership.app = app.clone();
        let tx = self.connection.transaction()?;
        tx.execute("INSERT INTO games(id,title,cover_path,status) VALUES(?1,?2,?3,'not_started') ON CONFLICT(id) DO NOTHING",params![game_id,app.name,cover])?;
        if is_new {
            tx.execute(
                "INSERT INTO game_metadata_policies(game_id,generated_title,updated_at)
                 VALUES(?1,1,?2)
                 ON CONFLICT(game_id) DO UPDATE SET
                     generated_title=1,
                     updated_at=excluded.updated_at",
                params![game_id, backend::now()],
            )?;
        }
        match super::external_ids::observe_with_connection(
            &tx,
            &game_id,
            "hikarifield",
            super::external_ids::ExternalEntity::StoreApp,
            &app.id.to_string(),
            super::external_ids::IdentityOrigin::AccountSync,
            Some("https://store.hikarifield.co.jp/"),
        )? {
            super::external_ids::IdentityResolution::Confirmed(confirmed)
                if confirmed == game_id => {}
            _ => {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "HikariField 游戏标识对应多个库内作品，请先检查作品匹配。",
                ));
            }
        }
        let synced_at = backend::now();
        super::external_ids::save_hf_ownership(&tx, &game_id, &ownership, &synced_at)?;
        let locked = tx.query_row(
            "SELECT COALESCE((
                 SELECT is_locked FROM game_metadata_policies WHERE game_id=?
             ),0)",
            [&game_id],
            |r| r.get::<_, bool>(0),
        )?;
        if !locked && !ownership.metadata_restored {
            tx.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url,fetched_at) VALUES(?1,?2,'hikarifield',?3,'title',?4,'https://store.hikarifield.co.jp/',?5) ON CONFLICT(game_id,provider,field_name) DO UPDATE SET value_json=excluded.value_json,remote_id=excluded.remote_id,fetched_at=excluded.fetched_at WHERE metadata_records.is_user_edited=0", params![backend::id(),game_id,app.id.to_string(),serde_json::to_string(&app.name).map_err(|_|backend::invalid("游戏名称无效。"))?,backend::now()])?;
        }
        if !locked && !ownership.metadata_restored && !super::metadata::manual_title(&tx, &game_id)?
        {
            if let Some(title) = super::metadata::store_title(&tx, &game_id)? {
                tx.execute(
                    "UPDATE games SET title=?1 WHERE id=?2",
                    params![title, game_id],
                )?;
            }
        }
        tx.commit()?;
        Ok(is_new)
    }
    pub fn hf_needs_cover(&self, app_id: u64) -> Result<bool> {
        let Some(game) = self.hf_game_id(app_id)? else {
            return Ok(false);
        };
        if self.hf_ownership(&game)?.metadata_restored {
            return Ok(false);
        }
        Ok(self
            .connection
            .query_row(
                "SELECT NOT EXISTS(
                     SELECT 1 FROM metadata_records
                     WHERE game_id=games.id
                       AND provider='hikarifield'
                       AND field_name='cover_path'
                 ) AND NOT EXISTS(
                     SELECT 1 FROM game_metadata_policies
                     WHERE game_id=games.id AND is_locked=1
                 )
                 FROM games WHERE id=?",
                [game],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }
    pub fn set_hf_cover(&mut self, app_id: u64, cover: &str) -> Result<()> {
        if let Some(game) = self.hf_game_id(app_id)? {
            if self.metadata_locked(&game)? {
                return Ok(());
            }
            self.apply_remote_fields(
                &game,
                "hikarifield",
                &app_id.to_string(),
                &[("cover_path".into(), cover.into())],
                &[],
                &backend::now(),
                false,
            )?;
        }
        Ok(())
    }
    pub fn attach_hf_installation(&mut self, game_id: &str, path: &str, exe: &str) -> Result<()> {
        self.get_game(game_id)?;
        let existing = super::import_identity::installation_at_path(&self.connection, path, false)?;
        if existing
            .as_ref()
            .is_some_and(|(_, game, _)| game != game_id)
        {
            return Err(backend::invalid(
                "此安装目录已关联其他游戏，请先检查库记录。",
            ));
        }
        let install_id = existing.map(|(id, _, _)| id).unwrap_or_else(backend::id);
        let folder = std::path::Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let transaction = self.connection.transaction()?;
        let device_id = super::installation_versions::current_device_id(&transaction)?;
        let normalized_path = super::installation_versions::normalize_installation_path(path);
        let path_case_sensitive = matches!(
            super::installation_versions::installation_path_semantics_for(path),
            super::installation_versions::InstallationPathSemantics::Posix
        );
        transaction.execute(
            "INSERT INTO game_installations(
                id,game_id,absolute_path,folder_name,executable_path,source,
                scan_status,device_id,normalized_path,path_case_sensitive,
                removed_at,availability,import_origin
             ) VALUES(
                ?1,?2,?3,?4,?5,'local','scanned',?6,?7,?8,
                NULL,'unverified','hikarifield'
             )
             ON CONFLICT(id) DO UPDATE SET
                absolute_path=excluded.absolute_path,
                folder_name=excluded.folder_name,
                executable_path=excluded.executable_path,
                source=CASE
                    WHEN game_installations.scan_status='ignored' THEN 'local'
                    ELSE game_installations.source
                END,
                scan_status='scanned',
                device_id=excluded.device_id,
                normalized_path=excluded.normalized_path,
                path_case_sensitive=excluded.path_case_sensitive,
                removed_at=NULL,
                availability='unverified',
                import_origin=CASE
                    WHEN game_installations.scan_status='ignored'
                    THEN excluded.import_origin
                    ELSE game_installations.import_origin
                END",
            params![
                install_id,
                game_id,
                path,
                folder,
                exe,
                device_id,
                normalized_path,
                path_case_sensitive,
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: u64, name: &str) -> App {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "tag": "fixture",
            "name": name,
            "have": 1,
            "released": 1,
            "trial": 0,
            "asmr": 0,
            "build_id": 17,
            "version": "2.0",
            "install_path": "Fixture",
            "exec_file": "fixture.exe",
            "depots": {
                "main": {
                    "build_id": 18,
                    "version": "2.1",
                    "depot_name": "Main"
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn new_identity_tables_are_authority_after_explicit_hf_unbind() {
        let mut db = Database::in_memory().unwrap();
        assert!(db.import_hf_app(10, &app(9, "Official"), None).unwrap());
        let game_id = db.hf_game_id(9).unwrap().unwrap();
        let setting_count: i64 = db
            .connection
            .query_row(
                "SELECT count(*) FROM settings WHERE key=?",
                [format!("hikarifield.game.{game_id}")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(setting_count, 0);

        assert!(db
            .unbind_external_id(
                &game_id,
                "hikarifield",
                super::super::external_ids::ExternalEntity::StoreApp,
                "9",
            )
            .unwrap());
        assert!(db.hf_game_id(9).unwrap().is_none());
        assert!(db.hf_entry(&game_id).unwrap().is_none());
        assert!(db.hf_ownership(&game_id).is_err());
        let stale_metadata: i64 = db
            .connection
            .query_row(
                "SELECT count(*) FROM metadata_records
                 WHERE game_id=? AND provider='hikarifield' AND remote_id='9'",
                [&game_id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(stale_metadata > 0);
    }

    #[test]
    fn hf_import_uses_canonical_metadata_policy_and_installation_origin() {
        let mut db = Database::in_memory().unwrap();
        assert!(db.import_hf_app(10, &app(9, "Official"), None).unwrap());
        let game_id = db.hf_game_id(9).unwrap().unwrap();
        let generated: bool = db
            .connection
            .query_row(
                "SELECT generated_title FROM game_metadata_policies
                 WHERE game_id=?",
                [&game_id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(generated);

        db.put_setting(
            &format!("metadata.locked.{game_id}"),
            &serde_json::Value::Bool(true),
        )
        .unwrap();
        assert!(!db.hf_needs_cover(9).unwrap());
        assert!(!db
            .import_hf_app(10, &app(9, "must not overwrite"), None)
            .unwrap());
        assert_eq!(db.get_game(&game_id).unwrap().summary.title, "Official");

        db.attach_hf_installation(
            &game_id,
            "/Games/HikariField",
            "/Games/HikariField/game.exe",
        )
        .unwrap();
        let (installation, origin): (String, String) = db
            .connection
            .query_row(
                "SELECT id,import_origin FROM game_installations
                 WHERE game_id=? AND absolute_path='/Games/HikariField'",
                [&game_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(origin, "hikarifield");
        let legacy_keys: i64 = db
            .connection
            .query_row(
                "SELECT count(*) FROM settings
                 WHERE key IN (?1,?2)",
                params![
                    format!("metadata.locked.{game_id}"),
                    format!("launch.origin.{installation}"),
                ],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy_keys, 0);
    }

    #[test]
    fn legacy_hf_adapter_backfills_without_writing_a_second_authority() {
        let db = Database::in_memory().unwrap();
        let game_id = backend::id();
        db.connection
            .execute(
                "INSERT INTO games(id,title) VALUES(?1,'Legacy')",
                [&game_id],
            )
            .unwrap();
        db.connection
            .execute(
                "INSERT INTO metadata_records(
                    id,game_id,provider,remote_id,field_name,value_json,source_url
                 ) VALUES(?1,?2,'hikarifield','12','title','\"Legacy\"',
                          'https://store.hikarifield.co.jp/')",
                params![backend::id(), game_id],
            )
            .unwrap();
        restore_hf_links(&db.connection, std::slice::from_ref(&game_id)).unwrap();
        assert_eq!(db.hf_ownership(&game_id).unwrap().app.id, 12);
        let setting_count: i64 = db
            .connection
            .query_row(
                "SELECT count(*) FROM settings WHERE key=?",
                [format!("hikarifield.game.{game_id}")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(setting_count, 0);
    }
}
