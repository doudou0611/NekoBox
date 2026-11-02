use super::Database;
use crate::{
    backend::{self, Result, ServiceError},
    domain::{models::GameDetail, protocol::ErrorCode},
};
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InstallationPathSemantics {
    Windows,
    Posix,
}

pub(super) fn installation_path_semantics_for(path: &str) -> InstallationPathSemantics {
    match super::domain_state::path_semantics_for_path(path) {
        super::domain_state::PathSemantics::Windows => InstallationPathSemantics::Windows,
        super::domain_state::PathSemantics::Posix => InstallationPathSemantics::Posix,
    }
}

pub(super) fn normalize_installation_path(path: &str) -> String {
    let semantics = match installation_path_semantics_for(path) {
        InstallationPathSemantics::Windows => super::domain_state::PathSemantics::Windows,
        InstallationPathSemantics::Posix => super::domain_state::PathSemantics::Posix,
    };
    super::domain_state::normalize_installation_path(path, semantics)
}

pub(super) fn current_device_id(connection: &Connection) -> Result<String> {
    Ok(connection
        .query_row(
            "SELECT json_extract(value_json,'$.device_id') FROM settings
             WHERE key='cloud_sync.device'
               AND json_type(value_json,'$.device_id')='text'
               AND length(trim(json_extract(value_json,'$.device_id')))>0",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_else(|| "legacy-local".into()))
}

impl Database {
    pub(super) fn installation_origin(
        &self,
        id: &str,
        game: &str,
        source: &str,
        path: &str,
    ) -> Result<Option<String>> {
        let origin: Option<String> = self
            .connection
            .query_row(
                "SELECT import_origin FROM game_installations WHERE id=?",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(origin) = origin.filter(|origin| origin != "local_scan") {
            return Ok(Some(origin));
        }
        // Compatibility for downloads made before origin was explicitly recorded.
        if source == "local" {
            let owned_path: Option<String> = self
                .connection
                .query_row(
                    "SELECT json_extract(app_json,'$.install_path')
                     FROM game_store_ownerships
                     WHERE game_id=?1 AND provider='hikarifield'
                     ORDER BY owner_order,id LIMIT 1",
                    [game],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(folder) = owned_path {
                let folder = folder.replace('\\', "/").trim_matches('/').to_lowercase();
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
            "UPDATE game_installations
             SET scan_status='ignored',removed_at=COALESCE(removed_at,?1),updated_at=?1
             WHERE id=?2",
            params![backend::now(), id],
        )?;
        tx.execute(
            "DELETE FROM game_default_installations WHERE installation_id=?",
            [id],
        )?;
        tx.commit()?;
        self.get_game(&game_id)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod path_tests {
    use super::normalize_installation_path;

    #[test]
    fn normalized_paths_follow_the_current_platform_case_rule() {
        let path = "/Games/NekoBox/";
        let normalized = normalize_installation_path(path);
        if cfg!(windows) {
            assert_eq!(normalized, "/games/nekobox");
        } else {
            assert_eq!(normalized, "/Games/NekoBox");
        }
    }
}
