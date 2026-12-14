//! Upgrade the currently running library. Old backups and detached installs
//! are user data; neither belongs to the retired account journal.
use super::Database;
use crate::backend::{self, Result};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

const PENDING: &str = "maintenance.remove_legacy_refresh";

#[derive(serde::Serialize)]
pub struct DetachedInstallation {
    pub id: String,
    pub title: String,
    pub folder_name: String,
    pub path: String,
}

fn legacy_scope(id: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nekobox-account-sync-v1\0");
    hash.update(id.as_bytes());
    format!("{:x}", hash.finalize())
}

impl Database {
    /// The old journal was installed on login, outside schema migrations.
    /// Only remove its own triggers and snapshots. Retry keyring cleanup
    /// independently so a locked vault cannot prevent offline startup.
    pub(crate) fn retire_legacy_account(&mut self) -> Result<bool> {
        let legacy: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key GLOB 'nekobox_account.*')
             OR EXISTS(SELECT 1 FROM sqlite_master WHERE type='table'
                AND name IN ('hosted_journal_control','hosted_local_changes'))",
            [],
            |row| row.get(0),
        )?;
        if !legacy {
            return Ok(self.setting::<bool>(PENDING)?.unwrap_or(false));
        }
        let tx = self.connection.transaction()?;
        let triggers = tx
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='trigger'
                 AND name IN ('hosted_'||tbl_name||'_INSERT',
                              'hosted_'||tbl_name||'_UPDATE',
                              'hosted_'||tbl_name||'_DELETE')
                 AND instr(sql, 'hosted_local_changes') > 0",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for name in triggers {
            tx.execute(
                &format!("DROP TRIGGER \"{}\"", name.replace('"', "\"\"")),
                [],
            )?;
        }
        tx.execute_batch(
            "DROP TABLE IF EXISTS hosted_local_changes;
             DROP TABLE IF EXISTS hosted_journal_control;",
        )?;
        let ids = tx
            .prepare(
                "SELECT json_extract(value_json, '$.account_id') FROM settings
              WHERE key GLOB 'nekobox_account.sync.v1.*' AND json_valid(value_json)
             UNION SELECT json_extract(value_json, '$.id') FROM settings
              WHERE key='nekobox_account.profile.v1' AND json_valid(value_json)",
            )?
            .query_map([], |r| Ok(r.get::<_, String>(0).ok()))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids.into_iter().flatten() {
            let scope = legacy_scope(&id);
            tx.execute(
                "DELETE FROM settings WHERE key IN (?1,?2)",
                params![
                    format!("cloud_sync.v3.{scope}.state"),
                    format!("cloud_sync.supplemental.v1.{scope}.state")
                ],
            )?;
        }
        tx.execute(
            "DELETE FROM settings WHERE key GLOB 'nekobox_account.*'",
            [],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO settings(id,key,value_json) VALUES(?1,?2,'true')",
            params![backend::id(), PENDING],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn finish_account_cleanup(&self) -> Result<()> {
        self.delete_setting(PENDING)?;
        Ok(())
    }

    pub(crate) fn detached_installations(&self) -> Result<Vec<DetachedInstallation>> {
        let exists: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='hosted_detached_installations')",
            [], |r| r.get(0),
        )?;
        if !exists {
            return Ok(Vec::new());
        }
        let mut statement = self.connection.prepare(
            "SELECT id,title,json_extract(payload_json,'$.folder_name'),
                    json_extract(payload_json,'$.absolute_path')
             FROM hosted_detached_installations ORDER BY title",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(DetachedInstallation {
                id: row.get(0)?,
                title: row.get(1)?,
                folder_name: row.get(2)?,
                path: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(crate) fn restore_detached_installation(
        &mut self,
        id: &str,
        game: Option<&str>,
    ) -> Result<String> {
        let tx = self.connection.transaction()?;
        let (title, payload): (String, String) = tx
            .query_row(
                "SELECT title,payload_json FROM hosted_detached_installations WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| backend::invalid("待关联安装不存在。"))?;
        let game = if let Some(game) = game {
            game.to_owned()
        } else {
            let value: serde_json::Value = serde_json::from_str(&payload)
                .map_err(|_| backend::invalid("待关联安装资料无效。"))?;
            let title = if title.trim().is_empty() {
                value
                    .get("folder_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
            } else {
                title.trim()
            };
            if title.is_empty() || title.chars().count() > 200 {
                return Err(backend::invalid("作品名称需要 1～200 个字符。"));
            }
            let game = backend::id();
            tx.execute(
                "INSERT INTO games(id,title,status) VALUES(?1,?2,'not_started')",
                params![game, title],
            )?;
            game
        };
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id=?)",
            [&game],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(backend::invalid("请选择资料库内已有的作品。"));
        }
        let columns = tx
            .prepare("PRAGMA table_info(game_installations)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let expressions = columns
            .iter()
            .map(|c| {
                if c == "game_id" {
                    "?2".to_owned()
                } else {
                    format!("json_extract(?1,'$.{c}')")
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        tx.execute(
            &format!(
                "INSERT INTO game_installations({}) SELECT {expressions}",
                columns.join(",")
            ),
            params![payload, game],
        )?;
        tx.execute("DELETE FROM hosted_detached_installations WHERE id=?", [id])?;
        tx.commit()?;
        Ok(game)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detached_doujin_import_keeps_launch_configuration_without_scraping() {
        let mut db = Database::in_memory().unwrap();
        db.connection.execute_batch("CREATE TABLE hosted_detached_installations(
            id TEXT PRIMARY KEY, original_game_id TEXT NOT NULL, title TEXT NOT NULL, payload_json TEXT NOT NULL);").unwrap();
        let original = db
            .import_installation(
                "/fixture/doujin",
                "同人作品",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fingerprint",
            )
            .unwrap();
        db.connection.execute(r#"UPDATE game_installations SET launch_arguments_json='["--windowed"]' WHERE game_id=?"#, [&original]).unwrap();
        let columns = db
            .connection
            .prepare("PRAGMA table_info(game_installations)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        let properties = columns
            .iter()
            .map(|c| format!("'{c}',i.{c}"))
            .collect::<Vec<_>>()
            .join(",");
        db.connection.execute(&format!("INSERT INTO hosted_detached_installations SELECT i.id,i.game_id,'同人作品',json_object({properties}) FROM game_installations i WHERE game_id=?"), [&original]).unwrap();
        let detached = db.detached_installations().unwrap()[0].id.clone();
        db.connection
            .execute("DELETE FROM games WHERE id=?", [&original])
            .unwrap();
        db.put_setting("nekobox_account.config.v1", &true).unwrap();
        assert!(db.retire_legacy_account().unwrap());
        assert!(db
            .restore_detached_installation(&detached, Some("missing"))
            .is_err());
        assert_eq!(db.detached_installations().unwrap().len(), 1);
        let game = db.restore_detached_installation(&detached, None).unwrap();
        assert_ne!(game, original);
        let detail = db.get_game(&game).unwrap();
        assert_eq!(detail.summary.title, "同人作品");
        assert_eq!(detail.summary.installations.len(), 1);
        let launch: (String, String) = db
            .connection
            .query_row(
                "SELECT absolute_path,launch_arguments_json FROM game_installations WHERE id=?",
                [&detached],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            launch,
            ("/fixture/doujin".into(), r#"["--windowed"]"#.into())
        );
        assert!(db.detached_installations().unwrap().is_empty());
        assert!(db.restore_detached_installation(&detached, None).is_err());
        assert_eq!(
            db.connection
                .query_row("SELECT COUNT(*) FROM games", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            db.connection
                .query_row("SELECT COUNT(*) FROM game_external_ids", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn cleanup_is_scoped_retryable_and_stops_journaling() {
        let mut db = Database::in_memory().unwrap();
        assert!(!db.retire_legacy_account().unwrap());
        assert!(db.detached_installations().unwrap().is_empty());
        db.connection
            .execute_batch(
                "CREATE TABLE hosted_local_changes(revision INTEGER PRIMARY KEY);
            CREATE TABLE hosted_journal_control(suppressed INTEGER);
            CREATE TRIGGER hosted_settings_INSERT AFTER INSERT ON settings
              BEGIN INSERT INTO hosted_local_changes VALUES(NULL); END;
            CREATE TRIGGER hosted_other AFTER INSERT ON settings BEGIN SELECT 1; END;",
            )
            .unwrap();
        let private = serde_json::json!({"account_id":"first"});
        db.put_setting("nekobox_account.sync.v1.a", &private)
            .unwrap();
        db.put_setting(
            "nekobox_account.profile.v1",
            &serde_json::json!({"id":"second"}),
        )
        .unwrap();
        let old = format!("cloud_sync.v3.{}.state", legacy_scope("first"));
        let old_extra = format!(
            "cloud_sync.supplemental.v1.{}.state",
            legacy_scope("second")
        );
        let keep = [
            "cloud_sync.v3.example.state",
            "cloud_sync.supplemental.v1.example.state",
            "hikarinagi.profile",
            "bangumi.profile",
            "nekoboxXaccount.config.v1",
        ];
        for key in keep
            .iter()
            .copied()
            .chain([old.as_str(), old_extra.as_str()])
        {
            db.put_setting(key, &true).unwrap();
        }
        assert!(db.retire_legacy_account().unwrap());
        assert!(db.retire_legacy_account().unwrap());
        db.finish_account_cleanup().unwrap();
        assert!(!db.retire_legacy_account().unwrap());
        db.put_setting("new.preference", &true).unwrap();
        for key in keep {
            assert_eq!(db.setting::<bool>(key).unwrap(), Some(true));
        }
        for key in [
            "nekobox_account.profile.v1",
            "nekobox_account.sync.v1.a",
            &old,
            &old_extra,
        ] {
            assert!(db.setting::<serde_json::Value>(key).unwrap().is_none());
        }
        let names = db
            .connection
            .prepare("SELECT name FROM sqlite_master WHERE name GLOB 'hosted_*'")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(names, ["hosted_other"]);
    }
}
