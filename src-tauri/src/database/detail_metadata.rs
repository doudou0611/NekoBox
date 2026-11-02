use super::Database;
use crate::{
    backend::{self, detail_metadata::EditRequest, Result, ServiceError},
    domain::{models::GameDetail, protocol::ErrorCode},
};
use rusqlite::{params, OptionalExtension};
use serde_json::json;
impl Database {
    pub fn record_selected_process(&self, session: &str, name: &str) -> Result<()> {
        if self.connection.execute(
            "UPDATE play_sessions SET process_name=?1 WHERE id=?2 AND ended_at IS NULL",
            params![name, session],
        )? != 1
        {
            return Err(backend::invalid("当前游玩会话已结束。"));
        }
        Ok(())
    }
    pub fn freeze_metadata_order(&self, game: &str) -> Result<()> {
        let order = super::metadata::source_order(&self.connection, game)?;
        self.connection.execute(
            "INSERT INTO game_metadata_policies(game_id,source_priority_json,updated_at)
             VALUES(?1,?2,?3)
             ON CONFLICT(game_id) DO UPDATE SET
                 source_priority_json=excluded.source_priority_json,
                 updated_at=excluded.updated_at",
            params![
                game,
                serde_json::to_string(&order).map_err(|_| backend::invalid("来源顺序无效。"))?,
                backend::now()
            ],
        )?;
        Ok(())
    }
    pub fn metadata_locked(&self, game: &str) -> Result<bool> {
        Ok(self
            .connection
            .query_row(
                "SELECT is_locked FROM game_metadata_policies WHERE game_id=?",
                [game],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }
    pub fn ensure_metadata_unlocked(&self, game: &str) -> Result<()> {
        if self.metadata_locked(game)? {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "元数据已锁定，请先解锁资料。",
            ));
        }
        Ok(())
    }
    pub fn edit_metadata(&mut self, q: &EditRequest) -> Result<GameDetail> {
        self.ensure_metadata_unlocked(&q.game_id)?;
        let detail = self.get_game(&q.game_id)?;
        let before = [
            ("title", json!(detail.summary.title)),
            ("title_ja", json!(detail.summary.title_ja)),
            ("title_zh", json!(detail.summary.title_zh)),
            ("title_en", json!(detail.summary.title_en)),
            ("cover_path", json!(detail.summary.cover_url)),
            ("developer", json!(detail.summary.developer)),
            ("source_rating", json!(detail.summary.source_rating)),
            ("release_date", json!(detail.summary.release_date)),
            ("description", json!(detail.description)),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
        if q.changes.is_empty() || q.changes.len() > 7 {
            return Err(backend::invalid("请选择要修改的资料。"));
        }
        let mut edits = Vec::new();
        for (field, value) in &q.changes {
            if field == "title" {
                return Err(backend::invalid("请分别编辑日文、中文或英文标题。"));
            }
            let old = before
                .get(field.as_str())
                .ok_or_else(|| backend::invalid("未知的资料字段。"))?;
            // JavaScript serializes 8.0 as 8; compare ratings by numeric value,
            // while retaining exact comparisons for null and text fields.
            let matches = q.expected.get(field).is_some_and(|expected| {
                if field == "source_rating" && expected.is_number() && old.is_number() {
                    expected.as_f64() == old.as_f64()
                } else {
                    expected == old
                }
            });
            if !matches {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "资料已更新，请重新载入后再保存；当前编辑内容已保留。",
                ));
            }
            let stored = if field == "source_rating" {
                if value.is_null() {
                    json!(null)
                } else {
                    let number = value
                        .as_f64()
                        .filter(|n| n.is_finite() && (0.0..=10.0).contains(n))
                        .ok_or_else(|| backend::invalid("来源评分需要在 0～10 之间。"))?;
                    json!(number)
                }
            } else {
                let text = if value.is_null() {
                    ""
                } else {
                    value
                        .as_str()
                        .ok_or_else(|| backend::invalid("资料内容格式无效。"))?
                }
                .trim();
                let limit = match field.as_str() {
                    "title" => 200,
                    "title_ja" | "title_zh" | "title_en" => 200,
                    "developer" => 1024,
                    "cover_path" => 4096,
                    "description" => 100_000,
                    _ => 10,
                };
                if text.chars().count() > limit || text.contains('\0') {
                    return Err(backend::invalid("资料超出长度限制或名称为空。"));
                }
                if field == "release_date"
                    && !text.is_empty()
                    && chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_err()
                {
                    return Err(backend::invalid("发行日期请使用 YYYY-MM-DD 格式。"));
                }
                if value.is_null() {
                    json!(null)
                } else {
                    json!(text)
                }
            };
            edits.push((field.clone(), stored));
        }
        let tx = self.connection.transaction()?;
        let mut title_changed = false;
        for (field, stored) in edits {
            let updated_at = backend::now();
            tx.execute(
                "INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(game_id,field_name) DO UPDATE SET
                     value_json=excluded.value_json,
                     updated_at=excluded.updated_at",
                params![
                    q.game_id,
                    field,
                    serde_json::to_string(&stored)
                        .map_err(|_| backend::invalid("资料无法保存。"))?,
                    updated_at
                ],
            )?;
            if field != "source_rating" {
                // Only the fixed edit contract enters SQL; title lanes stay independent.
                let text = stored.as_str();
                tx.execute(
                    "UPDATE games SET title_ja=CASE WHEN ?1='title_ja' THEN ?2 ELSE title_ja END,title_zh=CASE WHEN ?1='title_zh' THEN ?2 ELSE title_zh END,title_en=CASE WHEN ?1='title_en' THEN ?2 ELSE title_en END,cover_asset_sha256=CASE WHEN ?1='cover_path' AND cover_path IS NOT ?2 THEN NULL ELSE cover_asset_sha256 END,cover_path=CASE WHEN ?1='cover_path' THEN ?2 ELSE cover_path END,developer=CASE WHEN ?1='developer' THEN ?2 ELSE developer END,release_date=CASE WHEN ?1='release_date' THEN ?2 ELSE release_date END,description=CASE WHEN ?1='description' THEN ?2 ELSE description END,updated_at=?3 WHERE id=?4",
                    params![
                        field,
                        text,
                        updated_at,
                        q.game_id
                    ],
                )?;
                if matches!(field.as_str(), "title_ja" | "title_zh" | "title_en") {
                    title_changed = true;
                }
            }
        }
        if title_changed && !super::metadata::manual_title(&tx, &q.game_id)? {
            let language: crate::backend::app_settings::TitleLanguage = tx
                .query_row(
                    "SELECT value_json FROM settings WHERE key=?",
                    [crate::backend::app_settings::KEY],
                    |row| row.get::<_, String>(0),
                )
                .ok()
                .and_then(|raw| {
                    serde_json::from_str::<crate::backend::app_settings::Settings>(&raw).ok()
                })
                .map_or_default(|settings| settings.primary_title_language);
            let (stored, title_ja, title_zh, title_en) = tx.query_row(
                "SELECT title,title_ja,title_zh,title_en FROM games WHERE id=?",
                [&q.game_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )?;
            let projected = super::metadata::display_title(
                language,
                &stored,
                title_ja.as_deref(),
                title_zh.as_deref(),
                title_en.as_deref(),
            );
            if projected != stored {
                tx.execute(
                    "UPDATE games SET title=?1,updated_at=?2 WHERE id=?3",
                    params![projected, backend::now(), q.game_id],
                )?;
            }
        }
        tx.commit()?;
        self.get_game(&q.game_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::protocol::InstallSource;
    fn fixture() -> (Database, String) {
        let mut db = Database::in_memory().unwrap();
        let game = db
            .import_installation(
                "/fixture/detail-workspace",
                "本地名称",
                None,
                InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        db.apply_remote_fields(
            &game,
            "bangumi",
            "12",
            &[
                ("description".into(), "旧简介".into()),
                ("developer".into(), "旧开发商".into()),
                ("source_rating".into(), "8.5".into()),
            ],
            &[],
            &backend::now(),
            true,
        )
        .unwrap();
        (db, game)
    }
    fn edit(
        db: &mut Database,
        game: &str,
        field: &str,
        value: serde_json::Value,
        expected: serde_json::Value,
    ) -> Result<GameDetail> {
        db.edit_metadata(&EditRequest {
            game_id: game.into(),
            changes: [(field.into(), value)].into_iter().collect(),
            expected: [(field.into(), expected)].into_iter().collect(),
        })
    }
    #[test]
    fn explicit_edits_and_clearing_survive_new_scrapes_without_freezing_other_fields() {
        let (mut db, game) = fixture();
        edit(
            &mut db,
            &game,
            "description",
            json!("我的简介"),
            json!("旧简介"),
        )
        .unwrap();
        edit(&mut db, &game, "developer", json!(null), json!("旧开发商")).unwrap();
        edit(&mut db, &game, "source_rating", json!(null), json!(8.5)).unwrap();
        db.apply_remote_fields(
            &game,
            "bangumi",
            "12",
            &[
                ("description".into(), "新简介".into()),
                ("developer".into(), "新开发商".into()),
                ("source_rating".into(), "9".into()),
                ("release_date".into(), "2026-10-04".into()),
            ],
            &[],
            &backend::now(),
            true,
        )
        .unwrap();
        let value = db.get_game(&game).unwrap();
        assert_eq!(value.description.as_deref(), Some("我的简介"));
        assert_eq!(value.summary.developer, None);
        assert_eq!(value.summary.source_rating, None);
        assert_eq!(value.summary.release_date.as_deref(), Some("2026-10-04"));
        assert!(!value
            .metadata
            .iter()
            .any(|f| f.provider == "manual" && f.field == "title"));
        assert!(value
            .metadata
            .iter()
            .any(|f| f.remote_id.as_deref() == Some("12")));
    }
    #[test]
    fn lock_blocks_manual_legacy_and_staged_writes_and_is_excluded_from_refresh() {
        let (mut db, game) = fixture();
        let mut stage = Database::in_memory().unwrap();
        stage.restore_verified_snapshot(&db).unwrap();
        let expected = serde_json::to_string(&db.get_game(&game).unwrap().metadata).unwrap();
        db.connection
            .execute(
                "INSERT INTO game_metadata_policies(game_id,is_locked)
                 VALUES(?1,1)
                 ON CONFLICT(game_id) DO UPDATE SET is_locked=1",
                [&game],
            )
            .unwrap();
        assert!(db.get_game(&game).unwrap().metadata_locked);
        assert!(db.refresh_game_ids().unwrap().is_empty());
        assert!(edit(
            &mut db,
            &game,
            "description",
            json!("覆盖"),
            json!("旧简介")
        )
        .is_err());
        assert!(db
            .apply_remote_fields(&game, "bangumi", "99", &[], &[], &backend::now(), true)
            .is_err());
        assert!(db
            .commit_metadata_refresh(&game, &expected, &stage, &["bangumi".into()])
            .is_err());
        let current = db.get_game(&game).unwrap();
        let mut req = crate::backend::types::UpdateGameRequest {
            game_id: game.clone(),
            title: "改名".into(),
            status: current.summary.status,
            favorite: true,
            hidden: false,
            user_rating: None,
        };
        assert!(db.update_game(&req).is_err());
        req.title = current.summary.title;
        assert!(db.update_game(&req).unwrap().summary.favorite);
        db.connection
            .execute(
                "UPDATE game_metadata_policies SET is_locked=0 WHERE game_id=?",
                [&game],
            )
            .unwrap();
        edit(
            &mut db,
            &game,
            "description",
            json!("解锁编辑"),
            json!("旧简介"),
        )
        .unwrap();
    }
    #[test]
    fn integer_rating_from_javascript_matches_the_stored_float() {
        let (mut db, game) = fixture();
        edit(&mut db, &game, "source_rating", json!(8.0), json!(8.5)).unwrap();
        // JSON.stringify in the editor sends an integer for a whole-number rating.
        let request: EditRequest = serde_json::from_str(&format!(
            r#"{{"game_id":"{game}","changes":{{"source_rating":9}},"expected":{{"source_rating":8}}}}"#
        ))
        .unwrap();
        let saved = db.edit_metadata(&request).unwrap();
        assert_eq!(saved.summary.source_rating, Some(9.0));
        assert!(edit(&mut db, &game, "source_rating", json!(7), json!(8)).is_err());
        let cleared = edit(&mut db, &game, "source_rating", json!(null), json!(9)).unwrap();
        assert_eq!(cleared.summary.source_rating, None);
    }
    #[test]
    fn stale_expected_values_and_invalid_dates_are_rejected_without_changes() {
        let (mut db, game) = fixture();
        assert!(edit(
            &mut db,
            &game,
            "description",
            json!("覆盖"),
            json!("过期版本")
        )
        .is_err());
        assert!(edit(
            &mut db,
            &game,
            "release_date",
            json!("2026-02-31"),
            json!(null)
        )
        .is_err());
        assert!(edit(&mut db, &game, "source_rating", json!(11), json!(8.5)).is_err());
        assert_eq!(
            db.get_game(&game).unwrap().description.as_deref(),
            Some("旧简介")
        );
    }
}
