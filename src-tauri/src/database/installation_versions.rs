use super::Database;
use crate::{
    backend::{self, hikarifield::Ownership, Result, ServiceError},
    domain::{models::GameDetail, protocol::ErrorCode},
};
use rusqlite::{params, OptionalExtension};

impl Database {
    pub(super) fn installation_origin(
        &self,
        id: &str,
        game: &str,
        source: &str,
        path: &str,
    ) -> Result<Option<String>> {
        if let Some(origin) = self.setting::<String>(&format!("launch.origin.{id}"))? {
            return Ok(Some(origin));
        }
        // Compatibility for downloads made before origin was explicitly recorded.
        if source == "local" {
            if let Some(ownership) =
                self.setting::<Ownership>(&format!("hikarifield.game.{game}"))?
            {
                let folder = ownership
                    .app
                    .install_path
                    .replace('\\', "/")
                    .trim_matches('/')
                    .to_lowercase();
                let path = path.replace('\\', "/").trim_end_matches('/').to_lowercase();
                if !folder.is_empty() && (path == folder || path.ends_with(&format!("/{folder}"))) {
                    return Ok(Some("hikarifield".into()));
                }
            }
        }
        Ok(None)
    }

    /// Hide the launch entry while retaining FK-linked saves, screenshots and sessions.
    pub fn remove_local_installation(&mut self, id: &str) -> Result<GameDetail> {
        let installation = self.installation(id)?;
        if matches!(
            installation.source,
            crate::domain::protocol::InstallSource::Steam
        ) || installation.import_origin.as_deref() == Some("hikarifield")
        {
            return Err(backend::invalid("这里只能移除本地版本。"));
        }
        self.remove_installation(id)
    }

    /// Removing an installation never removes its work or player-owned records.
    pub fn remove_installation(&mut self, id: &str) -> Result<GameDetail> {
        let installation = self.installation(id)?;
        let game_id = installation.game_id;
        let tx = self.connection.transaction()?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM play_sessions WHERE install_id=? AND ended_at IS NULL)",
            [id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "此版本正在运行，请结束游戏后再移除。",
            ));
        }
        tx.execute(
            "UPDATE game_installations SET scan_status='ignored',updated_at=?1 WHERE id=?2",
            params![backend::now(), id],
        )?;
        let preferred: Option<String> = tx
            .query_row(
                "SELECT json_extract(value_json,'$') FROM settings WHERE key=?",
                [format!("launch.preferred.{game_id}")],
                |r| r.get(0),
            )
            .optional()?;
        if preferred.as_deref() == Some(id) {
            tx.execute(
                "DELETE FROM settings WHERE key=?",
                [format!("launch.preferred.{game_id}")],
            )?;
        }
        tx.commit()?;
        self.get_game(&game_id)
    }
}

#[cfg(test)]
mod tests;
