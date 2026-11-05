//! Local-only edit journal. SQLite triggers commit edit stamps with domain writes,
//! including background imports and edits made while an HTTP request is in flight.
use super::Database;
use crate::backend::{self, Result};
use rusqlite::{params, OptionalExtension};

pub(crate) struct Edit {
    pub revision: i64,
    pub table: String,
    pub owner: String,
    pub fields: Vec<String>,
    pub wall_ms: i64,
}

impl Database {
    pub(crate) fn enable_hosted_journal(&self) -> Result<()> {
        self.connection.execute_batch("CREATE TABLE IF NOT EXISTS hosted_local_changes(
            revision INTEGER PRIMARY KEY AUTOINCREMENT,table_name TEXT NOT NULL,
            owner TEXT NOT NULL,fields_json TEXT NOT NULL,wall_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS hosted_journal_control(id INTEGER PRIMARY KEY,suppressed INTEGER NOT NULL);
            INSERT OR IGNORE INTO hosted_journal_control VALUES(1,0);
            CREATE TABLE IF NOT EXISTS hosted_detached_installations(
                id TEXT PRIMARY KEY,original_game_id TEXT NOT NULL,title TEXT NOT NULL,payload_json TEXT NOT NULL);")?;
        for table in [
            "games",
            "game_player_state",
            "game_external_ids",
            "game_store_ownerships",
            "metadata_records",
            "metadata_overrides",
            "game_metadata_policies",
            "aliases",
            "tags",
            "game_tags",
            "smart_filters",
            "collections",
            "collection_members",
            "play_sessions",
            "play_session_corrections",
            "custom_field_definitions",
            "game_custom_field_values",
            "supplemental_snapshots",
            "game_supplemental_links",
            "settings",
        ] {
            let columns = self
                .connection
                .prepare(&format!("PRAGMA table_info({table})"))?
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let owner = if table == "settings" {
                "key"
            } else if columns.iter().any(|c| c == "game_id") {
                "game_id"
            } else {
                "id"
            };
            for (action, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
                let fields = columns
                    .iter()
                    .map(|c| {
                        if action == "UPDATE" {
                            format!("CASE WHEN NEW.\"{c}\" IS NOT OLD.\"{c}\" THEN '{c}' END")
                        } else {
                            format!("'{c}'")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let changed = if action == "UPDATE" {
                    format!(
                        " AND ({})",
                        columns
                            .iter()
                            .map(|c| format!("NEW.\"{c}\" IS NOT OLD.\"{c}\""))
                            .collect::<Vec<_>>()
                            .join(" OR ")
                    )
                } else {
                    String::new()
                };
                let filter = if table == "settings" {
                    format!(
                        " AND {row}.key IN ({})",
                        nekobox_account_sync_core::PORTABLE_PREFERENCES
                            .iter()
                            .map(|k| format!("'app.preferences.{k}'"))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                } else {
                    String::new()
                };
                self.connection.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS hosted_{table}_{action}
                    AFTER {action} ON {table} WHEN (SELECT suppressed FROM hosted_journal_control WHERE id=1)=0 {filter} {changed}
                    BEGIN INSERT INTO hosted_local_changes(table_name,owner,fields_json,wall_ms)
                    VALUES('{table}',{row}.\"{owner}\",json_array({fields}),CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)); END;"))?;
            }
        }
        Ok(())
    }

    pub(crate) fn hosted_edits_after(&self, revision: i64) -> Result<Vec<Edit>> {
        let mut query=self.connection.prepare("SELECT revision,table_name,owner,fields_json,wall_ms FROM hosted_local_changes WHERE revision>? ORDER BY revision")?;
        let edits = query
            .query_map([revision], |r| {
                let fields: String = r.get(3)?;
                Ok(Edit {
                    revision: r.get(0)?,
                    table: r.get(1)?,
                    owner: r.get(2)?,
                    fields: serde_json::from_str::<Vec<Option<String>>>(&fields)
                        .unwrap_or_default()
                        .into_iter()
                        .flatten()
                        .collect(),
                    wall_ms: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(edits)
    }

    pub(crate) fn hosted_revision(&self) -> Result<i64> {
        Ok(self.connection.query_row(
            "SELECT COALESCE(MAX(revision),0) FROM hosted_local_changes",
            [],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn detached_installations(&self) -> Result<Vec<serde_json::Value>> {
        let exists: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='hosted_detached_installations')",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok(Vec::new());
        }
        Ok(self.connection.prepare("SELECT id,title,json_extract(payload_json,'$.folder_name'),json_extract(payload_json,'$.absolute_path') FROM hosted_detached_installations ORDER BY title")?
            .query_map([],|r|Ok(serde_json::json!({"id":r.get::<_,String>(0)?,"title":r.get::<_,String>(1)?,"folder_name":r.get::<_,String>(2)?,"path":r.get::<_,String>(3)?})))?.collect::<std::result::Result<Vec<_>,_>>()?)
    }

    pub(crate) fn reattach_hosted_installation(&mut self, id: &str, game: &str) -> Result<()> {
        let tx = self.connection.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id=?)",
            [game],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(backend::invalid("请选择资料库内已有的作品。"));
        }
        let payload: Option<String> = tx
            .query_row(
                "SELECT payload_json FROM hosted_detached_installations WHERE id=?",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let payload = payload.ok_or_else(|| backend::invalid("待关联安装不存在。"))?;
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_journal_commits_with_domain_writes_and_ignores_private_settings() {
        let mut db = Database::in_memory().unwrap();
        db.enable_hosted_journal().unwrap();
        let game = db
            .import_installation(
                "/fixture/local-only",
                "original",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "",
            )
            .unwrap();
        let revision = db.hosted_revision().unwrap();
        db.connection
            .execute_batch("BEGIN; UPDATE games SET title='rolled back'; ROLLBACK;")
            .unwrap();
        assert_eq!(db.hosted_revision().unwrap(), revision);
        let before = chrono::Utc::now().timestamp_millis();
        db.connection
            .execute("UPDATE games SET title='durable' WHERE id=?", [&game])
            .unwrap();
        let edits = db.hosted_edits_after(revision).unwrap();
        assert!(edits.iter().any(|e| e.table == "games"
            && e.owner == game
            && e.fields.iter().any(|f| f == "title")
            && e.wall_ms >= before - 1));
        let after = db.hosted_revision().unwrap();
        db.put_setting(
            "cloud_sync.secret",
            &serde_json::json!({"fixture":"private"}),
        )
        .unwrap();
        assert_eq!(db.hosted_revision().unwrap(), after);
    }
}
