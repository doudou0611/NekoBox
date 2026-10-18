use super::Database;
use crate::backend::{
    self,
    relocation::{remap, Update},
    Result,
};
use rusqlite::{params, OptionalExtension};
impl Database {
    pub(crate) fn relocation_path_in_use(&self, path: &str, own_id: &str) -> Result<bool> {
        Ok(
            super::import_identity::installation_at_path(&self.connection, path, false)?
                .is_some_and(|(id, _, _)| id != own_id),
        )
    }

    pub(crate) fn relocation_installation_ids(&self, id: &str) -> Result<Vec<String>> {
        Ok(self.connection.prepare("SELECT id FROM game_installations WHERE scan_status!='ignored' AND id=?1 ORDER BY id")?.query_map([id], |r|r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub(crate) fn relocation_running(&self, id: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM play_sessions WHERE install_id=? AND ended_at IS NULL)",
            [id],
            |r| r.get(0),
        )?)
    }
    pub(crate) fn relocation_save_paths(&self, id: &str) -> Result<Vec<(String, String, String)>> {
        Ok(self.connection.prepare("SELECT id,source_path,target_path FROM save_profiles WHERE install_id=? ORDER BY id")?.query_map([id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn relocation_screenshot_paths(
        &self,
        id: &str,
    ) -> Result<Vec<(String, String, String)>> {
        Ok(self.connection.prepare("SELECT id,absolute_path,coalesce(thumbnail_path,'') FROM screenshots WHERE install_id=? ORDER BY id")?.query_map([id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn apply_relocation(&mut self, updates: &[Update]) -> Result<usize> {
        for update in updates.iter().filter(|u| u.item.ready) {
            let current = self.installation(&update.item.install_id)?;
            if serde_json::to_string(&current).map_err(|_| backend::invalid("安装配置无效。"))?
                != update.expected_configuration
                || self.relocation_save_paths(&update.item.install_id)? != update.saves
                || self.relocation_screenshot_paths(&update.item.install_id)? != update.screenshots
            {
                return Err(backend::invalid("关联配置已改变，请重新预览后再确认。"));
            }
        }
        let tx = self.connection.transaction()?;
        let mut changed = 0;
        for u in updates.iter().filter(|u| u.item.ready) {
            let current: Option<String> = tx
                .query_row(
                    "SELECT absolute_path FROM game_installations WHERE id=?",
                    [&u.item.install_id],
                    |r| r.get(0),
                )
                .optional()?;
            if current.as_deref() != Some(u.item.old_path.as_str()) {
                return Err(backend::invalid("原路径已改变，请重新预览。"));
            }
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM play_sessions WHERE install_id=? AND ended_at IS NULL)",[&u.item.install_id],|r|r.get::<_,bool>(0))? {return Err(backend::invalid("游戏已开始计时，请结束后重试。"));}
            tx.execute("UPDATE game_installations SET absolute_path=?1,executable_path=?2,working_directory=?3,launch_arguments_json=?4,environment_json=?5,folder_name=?6,updated_at=?7 WHERE id=?8",params![u.item.new_path,u.executable,u.working_directory,serde_json::to_string(&u.arguments).unwrap(),serde_json::to_string(&u.environment).unwrap(),std::path::Path::new(&u.item.new_path).file_name().unwrap_or_default().to_string_lossy(),backend::now(),u.item.install_id])?;
            for (id, source, _) in &u.saves {
                if let Some(mapped) = remap(source, &u.item.old_path, &u.item.new_path) {
                    tx.execute(
                        "UPDATE save_profiles SET source_path=?1,updated_at=?2 WHERE id=?3",
                        params![mapped, backend::now(), id],
                    )?;
                }
            }
            for (id, source, _) in &u.screenshots {
                if let Some(mapped) = remap(source, &u.item.old_path, &u.item.new_path) {
                    tx.execute(
                        "UPDATE screenshots SET absolute_path=?1 WHERE id=?2",
                        params![mapped, id],
                    )?;
                }
            }
            tx.execute(
                "DELETE FROM settings WHERE key=?",
                [format!("scan.candidates.{}", u.item.install_id)],
            )?;
            changed += 1;
        }
        tx.commit()?;
        Ok(changed)
    }
}
