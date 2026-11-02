use super::DomainState;
use crate::backend::{self, playtime::MAX_DURATION, Result, ServiceError};
use crate::domain::protocol::ErrorCode;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlaySessionOrigin {
    Automatic,
    ManualEntry,
    ExternalImport,
}

impl PlaySessionOrigin {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::ManualEntry => "manual_entry",
            Self::ExternalImport => "external_import",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SessionCreation {
    pub id: String,
    pub game_id: String,
    pub install_id: Option<String>,
    pub started_at: String,
    pub process_name: Option<String>,
    pub origin: PlaySessionOrigin,
    pub origin_device_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PlaySessionCorrectionRequest {
    pub session_id: String,
    pub expected_duration_seconds: u64,
    pub duration_seconds: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlaySessionCorrection {
    pub id: String,
    pub session_id: String,
    pub sequence: u32,
    pub previous_seconds: u64,
    pub duration_seconds: u64,
    pub reason: String,
    pub corrected_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuntimeCheckpoint {
    pub session_id: String,
    pub occurred_at: String,
    pub duration_seconds: u64,
}

impl DomainState<'_> {
    pub(crate) fn begin_play_session(&self, session: &SessionCreation) -> Result<()> {
        if session.id.trim().is_empty()
            || session.game_id.trim().is_empty()
            || session.origin_device_id.trim().is_empty()
            || session.started_at.is_empty()
        {
            return Err(backend::invalid("游玩会话缺少必要字段。"));
        }
        if session.origin == PlaySessionOrigin::Automatic && session.install_id.is_none() {
            return Err(backend::invalid("自动计时会话必须关联安装。"));
        }
        self.connection.execute(
            "INSERT INTO play_sessions(
                id,game_id,install_id,started_at,process_name,origin_kind,
                origin_device_id,updated_at
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                session.id,
                session.game_id,
                session.install_id,
                session.started_at,
                session.process_name,
                session.origin.as_str(),
                session.origin_device_id,
                backend::now()
            ],
        )?;
        Ok(())
    }

    /// The duration update and its append-only correction row commit together.
    pub(crate) fn correct_play_session(
        &mut self,
        request: &PlaySessionCorrectionRequest,
    ) -> Result<PlaySessionCorrection> {
        let reason = request.reason.trim();
        if reason.is_empty() || reason.chars().count() > 500 || reason.chars().any(char::is_control)
        {
            return Err(backend::invalid("修正原因不能为空且不能超过 500 个字符。"));
        }
        if request.duration_seconds > MAX_DURATION {
            return Err(backend::invalid("游玩时长超出允许范围。"));
        }
        let tx = self.connection.unchecked_transaction()?;
        let session: Option<(Option<String>, Option<String>, u64)> = tx
            .query_row(
                "SELECT ended_at,end_reason,duration_seconds
                 FROM play_sessions WHERE id=?1",
                [&request.session_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        super::super::library::unsigned(row, 2)?,
                    ))
                },
            )
            .optional()?;
        let Some((ended_at, end_reason, current_duration)) = session else {
            return Err(backend::missing());
        };
        if ended_at.is_none() || end_reason.as_deref() == Some("launch_failed") {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "只能修正已经结束的有效游玩会话。",
            ));
        }
        if current_duration != request.expected_duration_seconds {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "游玩时长已更新，请刷新后重试。",
            ));
        }
        let sequence: u32 = tx.query_row(
            "SELECT COALESCE(max(sequence),0)+1 FROM play_session_corrections WHERE session_id=?1",
            [&request.session_id],
            |row| row.get(0),
        )?;
        let id = backend::id();
        let corrected_at = backend::now();
        let changed = tx.execute(
            "UPDATE play_sessions SET duration_seconds=?1,updated_at=?2
             WHERE id=?3 AND duration_seconds=?4 AND ended_at IS NOT NULL",
            params![
                request.duration_seconds as i64,
                corrected_at,
                request.session_id,
                request.expected_duration_seconds as i64
            ],
        )?;
        if changed != 1 {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "游玩时长已更新，请刷新后重试。",
            ));
        }
        tx.execute(
            "INSERT INTO play_session_corrections(
                id,session_id,sequence,previous_seconds,duration_seconds,reason,corrected_at
             ) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                id,
                request.session_id,
                sequence,
                request.expected_duration_seconds as i64,
                request.duration_seconds as i64,
                reason,
                corrected_at
            ],
        )?;
        tx.execute(
            "DELETE FROM play_session_corrections
             WHERE session_id=?1 AND sequence NOT IN (
                 SELECT sequence FROM play_session_corrections
                 WHERE session_id=?1 ORDER BY sequence DESC LIMIT 32
             )",
            [&request.session_id],
        )?;
        tx.commit()?;
        Ok(PlaySessionCorrection {
            id,
            session_id: request.session_id.clone(),
            sequence,
            previous_seconds: request.expected_duration_seconds,
            duration_seconds: request.duration_seconds,
            reason: reason.to_owned(),
            corrected_at,
        })
    }

    pub(crate) fn put_runtime_checkpoint(&mut self, checkpoint: &RuntimeCheckpoint) -> Result<()> {
        if checkpoint.duration_seconds > MAX_DURATION {
            return Err(backend::invalid("检查点时长超出允许范围。"));
        }
        let tx = self.connection.unchecked_transaction()?;
        let session: Option<(Option<String>, u64, String)> = tx
            .query_row(
                "SELECT ended_at,duration_seconds,started_at FROM play_sessions
                 WHERE id=?1",
                [&checkpoint.session_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        super::super::library::unsigned(row, 1)?,
                        row.get(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((ended_at, current, started_at)) = session else {
            return Err(backend::missing());
        };
        if ended_at.is_some() {
            return Err(ServiceError(ErrorCode::Conflict, "会话已结束。"));
        }
        let start = chrono::DateTime::parse_from_rfc3339(&started_at)
            .map_err(|_| backend::invalid("开始时间无效。"))?;
        let occurred_at = chrono::DateTime::parse_from_rfc3339(&checkpoint.occurred_at)
            .map_err(|_| backend::invalid("检查点时间无效。"))?;
        if !checkpoint.occurred_at.ends_with('Z') || occurred_at < start {
            return Err(backend::invalid("检查点时间无效。"));
        }
        if checkpoint.duration_seconds < current {
            return Err(backend::invalid("检查点时长不能倒退。"));
        }
        tx.execute(
            "UPDATE play_sessions SET duration_seconds=?1,updated_at=?2
             WHERE id=?3 AND ended_at IS NULL",
            params![
                checkpoint.duration_seconds as i64,
                backend::now(),
                checkpoint.session_id
            ],
        )?;
        tx.execute(
            "INSERT INTO play_session_runtime(
                session_id,occurred_at,duration_seconds,updated_at
             ) VALUES(?1,?2,?3,?4)
             ON CONFLICT(session_id) DO UPDATE SET
                 occurred_at=excluded.occurred_at,
                 duration_seconds=excluded.duration_seconds,
                 updated_at=excluded.updated_at",
            params![
                checkpoint.session_id,
                checkpoint.occurred_at,
                checkpoint.duration_seconds as i64,
                backend::now()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
}
