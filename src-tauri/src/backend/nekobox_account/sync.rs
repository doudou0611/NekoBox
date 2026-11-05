use super::{
    client::Service,
    mapping::{
        candidate_records, merge_known, projection_from_snapshot, queue_local_changes,
        snapshot_from_remote,
    },
    media::{rewrite_for_local, rewrite_for_upload},
    types::{
        preview_body, reconcile_body, BootstrapResponse, ChangesResponse, Config, PushResponse,
        ReconcileMode, StatusView, SyncStatusView, UserProfile,
    },
};
use crate::{
    backend::{application_backup, cloud_sync, invalid, permission, Backend, Result, ServiceError},
    database::{
        cloud_sync::Snapshot,
        hosted_sync::{self, HostedSyncState, PreviewReference},
    },
    domain::protocol::ErrorCode,
};
use nekobox_account_sync_core::Record as AccountRecord;
use reqwest::Method;
use serde_json::{json, Value};
use std::{collections::BTreeSet, time::Duration};

const PAGE_LIMIT: usize = 200;
const PUSH_OPERATIONS: usize = 100;
const PUSH_BYTES: usize = 4 * 1024 * 1024;
const MAX_PAGES: usize = 10_000;
const SCHEDULER_TICK: Duration = Duration::from_secs(15);
const AUTOMATIC_INTERVAL: chrono::Duration = chrono::Duration::minutes(15);

pub(crate) fn status(service: &Service, backend: &Backend) -> Result<StatusView> {
    let config = service.configured()?;
    let signed_in = service.is_signed_in()?;
    let profile = signed_in
        .then(|| Service::cached_profile(backend))
        .transpose()?
        .flatten();
    let storage = signed_in
        .then(|| Service::cached_storage(backend))
        .transpose()?
        .flatten();
    let device_id = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let state = match &profile {
        Some(profile) => Some(hosted_sync::load_state(
            &*backend.database()?,
            &profile.id,
            &device_id,
        )?),
        None => None,
    };
    let requires_reconcile = profile.is_some()
        && state
            .as_ref()
            .is_none_or(|state| state.requires_reconcile || state.generation.is_none());
    let mut phase = state
        .as_ref()
        .map(|state| state.phase.clone())
        .unwrap_or_else(|| {
            if profile.is_some() {
                "reconcile_required".into()
            } else {
                "signed_out".into()
            }
        });
    if service.is_busy() && phase == "idle" {
        phase = "running".into();
    }
    let avatar_path = profile
        .as_ref()
        .and_then(|p| p.avatar_asset_id.as_ref())
        .and_then(|id| state.as_ref()?.assets_by_id.get(id))
        .and_then(|reference| super::media::cover_preview_path(backend, reference).ok());
    Ok(StatusView {
        avatar_path,
        config,
        user: profile,
        status: SyncStatusView {
            phase,
            running: service.is_busy(),
            last_sync_at: state.as_ref().and_then(|state| state.last_sync_at.clone()),
            last_applied_at: state
                .as_ref()
                .and_then(|state| state.last_applied_at.clone()),
            error: state.as_ref().and_then(|state| state.last_error.clone()),
            pending_uploads: state
                .as_ref()
                .map_or(0, |state| state.outbox.len() + state.pending_media.len()),
        },
        storage,
        requires_reconcile,
    })
}

pub(crate) fn refresh_avatar(
    service: &Service,
    backend: &Backend,
    profile: &UserProfile,
) -> Result<()> {
    if let Some(id) = &profile.avatar_asset_id {
        let device = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
        let mut state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device)?;
        let reference = super::media::download_asset(service, backend, &mut state, id)?;
        super::media::cover_preview_path(backend, &reference)?;
    }
    Ok(())
}

pub(crate) fn restore_empty_on_login(service: &Service, backend: &Backend) -> Result<()> {
    let profile = require_profile(service, backend)?;
    let device = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let config = service.configured()?;
    let state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device)?;
    if !state.requires_reconcile {
        return Ok(());
    }
    let snapshot = backend.database()?.cloud_sync_snapshot(
        &hosted_sync::stable_scope(&profile.id),
        &device,
        &config.device_name,
    )?;
    if snapshot.records.values().any(|r| {
        r.tombstone.is_none() && r.kind != crate::database::cloud_sync::RecordKind::Setting
    }) {
        return Ok(());
    }
    let proposal = preview(service, backend, ReconcileMode::Cloud)?;
    let id = proposal
        .get("preview_id")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("云端恢复预览无效。"))?;
    reconcile(service, backend, ReconcileMode::Cloud, id)?;
    Ok(())
}

pub(crate) fn require_profile(_service: &Service, backend: &Backend) -> Result<UserProfile> {
    if !Service::has_refresh_token(backend)? {
        return Err(permission("NekoBox 账号未登录或刷新会话已失效。"));
    }
    Service::cached_profile(backend)?
        .ok_or_else(|| permission("NekoBox 账号资料缺失，请刷新账号资料或重新登录。"))
}

pub(crate) fn sync_now(service: &Service, backend: &Backend) -> Result<Value> {
    super::checkpoint_local_edits(backend)?;
    let _busy = service.begin()?;
    let profile = require_profile(service, backend)?;
    ensure_old_sync_disabled(backend)?;
    let capabilities = service.capabilities()?;
    if capabilities
        .get("min_client_protocol_version")
        .and_then(Value::as_u64)
        .is_some_and(|v| v > nekobox_account_sync_core::PROTOCOL_VERSION as u64)
    {
        return Err(invalid("服务器需要更新版本的 NekoBox，请先升级客户端。"));
    }
    if let Some(server_time) = capabilities.get("server_time_ms").and_then(Value::as_i64) {
        let limit = capabilities
            .get("clock_skew_ms")
            .and_then(Value::as_i64)
            .unwrap_or(300_000);
        if chrono::Utc::now().timestamp_millis().abs_diff(server_time) > limit as u64 {
            return Err(invalid("本机时间与服务器偏差过大，请校准系统时间后重试。"));
        }
    }
    let device_id = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let config = service.configured()?;
    let mut state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device_id)?;
    if state.requires_reconcile || state.generation.is_none() {
        state.phase = "reconcile_required".into();
        state.last_error = Some("首次登录或资料库代次变化后需要先完成同步方式选择。".into());
        hosted_sync::save_state(&*backend.database()?, &state)?;
        return Err(ServiceError(
            ErrorCode::Conflict,
            "首次登录或资料库代次变化后需要先完成同步方式选择。",
        ));
    }
    state.phase = "syncing".into();
    state.last_error = None;
    state.push_log("info", "sync_started", "开始 NekoBox 账号同步。");
    hosted_sync::save_state(&*backend.database()?, &state)?;

    let result = sync_locked(service, backend, &config, &profile, &mut state);
    match result {
        Ok(partial_errors) => {
            state.phase = if partial_errors.is_empty() {
                "idle".into()
            } else {
                "partial".into()
            };
            if partial_errors.is_empty() {
                state.last_sync_at = Some(crate::backend::now());
            }
            state.last_error = (!partial_errors.is_empty()).then(|| partial_errors.join("；"));
            state.push_log(
                if partial_errors.is_empty() {
                    "info"
                } else {
                    "warn"
                },
                "sync_completed",
                if partial_errors.is_empty() {
                    "NekoBox 账号同步完成。"
                } else {
                    "NekoBox 账号资料同步完成，部分媒体仍需重试。"
                },
            );
            hosted_sync::save_state(&*backend.database()?, &state)?;
            service.refresh_storage(backend).ok();
            Ok(serde_json::to_value(status(service, backend)?).unwrap_or(Value::Null))
        }
        Err(error) => {
            state.phase = "error".into();
            state.last_error = Some(error.1.into());
            state.push_log("error", "sync_failed", error.1);
            if matches!(error.0, ErrorCode::Conflict) {
                state.requires_reconcile = true;
            }
            hosted_sync::save_state(&*backend.database()?, &state)?;
            Err(error)
        }
    }
}

fn sync_locked(
    service: &Service,
    backend: &Backend,
    config: &Config,
    profile: &UserProfile,
    state: &mut HostedSyncState,
) -> Result<Vec<String>> {
    ensure_playtime_idle(backend)?;
    let scope = hosted_sync::stable_scope(&profile.id);
    state.phase = "uploading".into();
    hosted_sync::save_state(&*backend.database()?, state)?;
    let (snapshot, projection, mut partial_errors) =
        capture_for_account(service, backend, profile, state, config)?;
    let queued = queue_local_changes(state, &projection, chrono::Utc::now().timestamp_millis())?;
    if queued > 0 {
        state.push_log(
            "info",
            "outbox_queued",
            format!("已持久化 {queued} 条本地账号同步变更。"),
        );
        hosted_sync::save_state(&*backend.database()?, state)?;
    }
    push_outbox(
        service,
        backend,
        profile,
        state,
        &scope,
        &mut partial_errors,
    )?;
    state.phase = "downloading".into();
    hosted_sync::save_state(&*backend.database()?, state)?;
    pull_changes(
        service,
        backend,
        profile,
        state,
        &scope,
        &mut partial_errors,
    )?;
    let retry_records = state.known.values().cloned().collect::<Vec<_>>();
    if !retry_records.is_empty() {
        let errors = apply_remote_records(service, backend, profile, state, &scope, retry_records)?;
        partial_errors.extend(errors);
    }
    partial_errors.sort();
    partial_errors.dedup();
    let _ = snapshot;
    Ok(partial_errors)
}

fn capture_for_account(
    service: &Service,
    backend: &Backend,
    profile: &UserProfile,
    state: &mut HostedSyncState,
    config: &Config,
) -> Result<(Snapshot, super::mapping::CurrentProjection, Vec<String>)> {
    let scope = hosted_sync::stable_scope(&profile.id);
    let snapshot = {
        let mut database = backend.database()?;
        database.cloud_sync_snapshot(&scope, &state.device_id, &config.device_name)?
    };
    let mut full_projection = projection_from_snapshot(&snapshot)?;
    full_projection
        .records
        .extend(super::supplemental::capture(backend, state, config)?.records);
    super::stamp_projection(&*backend.database()?, state, &full_projection)?;
    let mut records = candidate_records(
        &full_projection,
        &state.device_id,
        &state.clock,
        chrono::Utc::now().timestamp_millis(),
    )?
    .0;
    let mut media_errors = rewrite_for_upload(service, backend, state, &snapshot, &mut records)?;
    media_errors.extend(super::supplemental::prepare_uploads(
        service,
        backend,
        state,
        &mut records,
    )?);
    if !media_errors.is_empty() {
        for error in &media_errors {
            state.push_log("warn", "media_upload_pending", error.clone());
        }
    }
    let mut projection = super::mapping::CurrentProjection::default();
    for record in records {
        projection.records.insert(
            record.key(),
            super::mapping::CurrentRecord {
                key: record.key(),
                id: record.id,
                kind: record.kind,
                fields: record
                    .fields
                    .into_iter()
                    .map(|(k, v)| (k, v.value))
                    .collect(),
                deleted: record.deleted.as_ref().map(super::mapping::local_version),
            },
        );
    }
    Ok((snapshot, projection, media_errors))
}

fn push_outbox(
    service: &Service,
    backend: &Backend,
    profile: &UserProfile,
    state: &mut HostedSyncState,
    scope: &str,
    partial_errors: &mut Vec<String>,
) -> Result<()> {
    while !state.outbox.is_empty() {
        let generation = state.generation.ok_or(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号资料库代次缺失。",
        ))?;
        let mut end = 0usize;
        let mut bytes = 0usize;
        for operation in state.outbox.iter().take(PUSH_OPERATIONS) {
            let encoded = serde_json::to_vec(operation)
                .map_err(|_| invalid("NekoBox 账号同步操作无法编码。"))?;
            if end > 0 && bytes.saturating_add(encoded.len()) > PUSH_BYTES {
                break;
            }
            bytes = bytes.saturating_add(encoded.len());
            end += 1;
        }
        if end == 0 {
            return Err(invalid("NekoBox 账号同步操作大小异常。"));
        }
        let body = serde_json::to_value(json!({
            "generation": generation,
            "operations": &state.outbox[..end],
        }))
        .map_err(|_| invalid("NekoBox 账号推送请求无法编码。"))?;
        let response: PushResponse =
            match service.authorized_json(Method::POST, "/sync/push", Some(&body)) {
                Ok(response) => response,
                Err(error) if error.0 == ErrorCode::Conflict => {
                    state.requires_reconcile = true;
                    hosted_sync::save_state(&*backend.database()?, state)?;
                    return Err(error);
                }
                Err(error) => return Err(error),
            };
        if response.seq < state.after_seq {
            return Err(invalid("服务端提交序号倒退。"));
        }
        if response.generation != generation {
            state.requires_reconcile = true;
            state.last_error =
                Some("NekoBox 账号资料库代次已变化，需要重新选择首次同步方式。".into());
            hosted_sync::save_state(&*backend.database()?, state)?;
            return Err(ServiceError(
                ErrorCode::Conflict,
                "NekoBox 账号资料库代次已变化，需要重新选择首次同步方式。",
            ));
        }
        if !response.aliases.is_empty() {
            let before_aliases = state.clone();
            state.aliases.extend(response.aliases.clone());
            let acknowledged = response.acknowledged.iter().collect::<BTreeSet<_>>();
            state
                .outbox
                .retain(|op| !acknowledged.contains(&op.operation_id));
            for op in &mut state.outbox {
                op.record = nekobox_account_sync_core::identity::remap(&op.record, &state.aliases);
            }
            let bootstrap: BootstrapResponse =
                service.authorized_json(Method::POST, "/sync/bootstrap", Some(&json!({})))?;
            state.known.clear();
            state.after_seq = bootstrap.seq;
            let errors = match apply_remote_records(
                service,
                backend,
                profile,
                state,
                scope,
                bootstrap.records,
            ) {
                Ok(errors) => errors,
                Err(error) => {
                    *state = before_aliases;
                    return Err(error);
                }
            };
            partial_errors.extend(errors);
            state.after_seq = bootstrap.seq;
            hosted_sync::save_state(&*backend.database()?, state)?;
            continue;
        }
        if !response.records.is_empty() {
            let remote_errors = apply_remote_records(
                service,
                backend,
                profile,
                state,
                scope,
                response.records.clone(),
            )?;
            partial_errors.extend(remote_errors);
        } else {
            merge_known(state, &response.records);
        }
        let acknowledged = response.acknowledged.into_iter().collect::<BTreeSet<_>>();
        let before = state.outbox.len();
        state
            .outbox
            .retain(|operation| !acknowledged.contains(&operation.operation_id));
        if state.outbox.len() == before {
            return Err(ServiceError(
                ErrorCode::InvalidResponse,
                "NekoBox 账号服务未确认任何已提交操作。",
            ));
        }
        state.push_log(
            "info",
            "outbox_acknowledged",
            format!(
                "服务端已确认 {} 条账号同步操作。",
                before - state.outbox.len()
            ),
        );
        hosted_sync::save_state(&*backend.database()?, state)?;
    }
    Ok(())
}

fn pull_changes(
    service: &Service,
    backend: &Backend,
    profile: &UserProfile,
    state: &mut HostedSyncState,
    scope: &str,
    partial_errors: &mut Vec<String>,
) -> Result<()> {
    let generation = state.generation.ok_or(ServiceError(
        ErrorCode::Conflict,
        "NekoBox 账号资料库代次缺失。",
    ))?;
    let mut until_seq = None;
    for _ in 0..MAX_PAGES {
        let mut path = format!(
            "/sync/changes?generation={generation}&after_seq={}&limit={PAGE_LIMIT}",
            state.after_seq
        );
        if let Some(until) = until_seq {
            path.push_str(&format!("&until_seq={until}"));
        }
        let response: ChangesResponse = service.authorized_json(Method::GET, &path, None)?;
        until_seq = Some(response.until_seq);
        if response.generation != generation {
            state.requires_reconcile = true;
            state.last_error =
                Some("NekoBox 账号资料库代次已变化，需要重新选择首次同步方式。".into());
            hosted_sync::save_state(&*backend.database()?, state)?;
            return Err(ServiceError(
                ErrorCode::Conflict,
                "NekoBox 账号资料库代次已变化，需要重新选择首次同步方式。",
            ));
        }
        if response.next_seq < state.after_seq
            || response.next_seq
                < response
                    .changes
                    .iter()
                    .map(|change| change.seq)
                    .max()
                    .unwrap_or(0)
            || response.next_seq > response.until_seq
        {
            return Err(ServiceError(
                ErrorCode::InvalidResponse,
                "NekoBox 账号增量游标响应无效。",
            ));
        }
        if !response.aliases.is_empty() {
            state.aliases.extend(response.aliases.clone());
            let mut mapped = std::collections::BTreeMap::<String, AccountRecord>::new();
            for previous in state.known.values() {
                let record = nekobox_account_sync_core::identity::remap(previous, &state.aliases);
                if record.key() != previous.key() && previous.deleted.is_some() {
                    continue;
                }
                let record = if let Some(existing) = mapped.remove(&record.key()) {
                    nekobox_account_sync_core::merge(&existing, &record)
                        .map_err(|_| invalid("身份映射合并失败。"))?
                } else {
                    record
                };
                mapped.insert(record.key(), record);
            }
            state.known = mapped;
        }
        let records = response
            .changes
            .iter()
            .map(|change| change.record.clone())
            .collect::<Vec<_>>();
        let previous_seq = state.after_seq;
        state.after_seq = response.next_seq;
        if !records.is_empty() {
            let remote_errors = match apply_remote_records(
                service,
                backend,
                profile,
                state,
                scope,
                records.clone(),
            ) {
                Ok(errors) => errors,
                Err(error) => {
                    state.after_seq = previous_seq;
                    return Err(error);
                }
            };
            partial_errors.extend(remote_errors);
        }
        if response.next_seq == previous_seq && response.has_more {
            return Err(ServiceError(
                ErrorCode::InvalidResponse,
                "NekoBox 账号增量分页未推进。",
            ));
        }
        state.after_seq = response.next_seq;
        hosted_sync::save_state(&*backend.database()?, state)?;
        if !response.has_more {
            return Ok(());
        }
    }
    Err(ServiceError(
        ErrorCode::InvalidResponse,
        "NekoBox 账号增量分页数量异常。",
    ))
}

fn retain_pending_local_media(state: &HostedSyncState, records: &mut [AccountRecord]) {
    for record in records {
        let key = record.key();
        for (name, field) in &mut record.fields {
            if let Some(value) = state.pending_media.get(&format!("{key}:{name}")) {
                field.value = value.clone();
            }
        }
    }
}

pub(super) fn apply_remote_records(
    service: &Service,
    backend: &Backend,
    profile: &UserProfile,
    state: &mut HostedSyncState,
    scope: &str,
    records: Vec<AccountRecord>,
) -> Result<Vec<String>> {
    let before = state.clone();
    let result = apply_remote_records_inner(service, backend, profile, state, scope, records);
    if result.is_err() {
        *state = before;
    }
    result
}

fn apply_remote_records_inner(
    service: &Service,
    backend: &Backend,
    profile: &UserProfile,
    state: &mut HostedSyncState,
    _scope: &str,
    server_records: Vec<AccountRecord>,
) -> Result<Vec<String>> {
    let original_records = server_records.clone();
    if backend.database()?.hosted_revision()? != state.local_revision {
        return Err(invalid(
            "本地资料在同步期间发生变化，已保留编辑，请重新同步。",
        ));
    }
    merge_known(state, &original_records);
    let mut local_records = state.known.values().cloned().collect::<Vec<_>>();
    let report = rewrite_for_local(service, backend, state, &mut local_records)?;
    retain_pending_local_media(state, &mut local_records);
    let all_records = state.known.values().cloned().collect::<Vec<_>>();
    let (supplemental, mut errors) =
        super::supplemental::prepare(service, backend, state, &all_records)?;
    let snapshot = snapshot_from_remote(&local_records, &state.device_id, "NekoBox 账号同步")?
        .unwrap_or_else(|| Snapshot::empty(&state.device_id, "NekoBox 账号同步"));
    ensure_playtime_idle(backend)?;
    {
        let mut database = backend.database()?;
        database.ensure_recovery_idle_except(None)?;
        state.last_applied_at = Some(crate::backend::now());
        database.apply_hosted_snapshot(
            &snapshot,
            &hosted_sync::state_key(&state.account_id, &state.server_endpoint),
            &serde_json::to_value(&*state).map_err(|_| invalid("同步状态无法编码。"))?,
            &supplemental,
        )?;
    }
    let _ = profile;
    if !report.failures.is_empty() {
        errors.push(format!(
            "{} 个 NekoBox 账号媒体待下载。",
            report.failures.len()
        ));
        state.push_log(
            "warn",
            "media_download_pending",
            format!(
                "{} 个账号媒体未下载，资料文字已应用。",
                report.failures.len()
            ),
        );
    }
    hosted_sync::save_state(&*backend.database()?, state)?;
    Ok(errors)
}

pub(crate) fn preview(service: &Service, backend: &Backend, mode: ReconcileMode) -> Result<Value> {
    let _busy = service.begin()?;
    let profile = require_profile(service, backend)?;
    ensure_old_sync_disabled(backend)?;
    ensure_playtime_idle(backend)?;
    let device_id = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let config = service.configured()?;
    let mut state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device_id)?;
    let scope = hosted_sync::stable_scope(&profile.id);
    let snapshot = {
        let mut database = backend.database()?;
        database.cloud_sync_snapshot(&scope, &device_id, &config.device_name)?
    };
    let mut projection = projection_from_snapshot(&snapshot)?;
    projection
        .records
        .extend(super::supplemental::capture(backend, &state, &config)?.records);
    super::stamp_projection(&*backend.database()?, &mut state, &projection)?;
    let (mut records, _) = candidate_records(
        &projection,
        &device_id,
        &state.clock,
        chrono::Utc::now().timestamp_millis(),
    )?;
    let mut media_errors = Vec::new();
    if matches!(mode, ReconcileMode::Cloud) {
        records.clear();
        state.pending_media.clear();
    } else {
        media_errors = rewrite_for_upload(service, backend, &mut state, &snapshot, &mut records)?;
        media_errors.extend(super::supplemental::prepare_uploads(
            service,
            backend,
            &mut state,
            &mut records,
        )?);
    }
    for error in &media_errors {
        state.push_log("warn", "media_preview_pending", error.clone());
    }
    let body = preview_body(mode, state.generation, &device_id, &records);
    let mut response: Value =
        service.authorized_json(Method::POST, "/sync/reconcile/preview", Some(&body))?;
    response["local_games"] = json!(projection
        .records
        .values()
        .filter(|r| r.kind == nekobox_account_sync_core::RecordKind::Game && r.deleted.is_none())
        .count());
    let preview_id = response
        .get("preview_id")
        .or_else(|| response.get("id"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 512)
        .ok_or({
            ServiceError(
                ErrorCode::InvalidResponse,
                "NekoBox 账号首次同步预览缺少 preview_id。",
            )
        })?;
    state.last_preview = Some(PreviewReference {
        preview_id: preview_id.into(),
        mode: match mode {
            ReconcileMode::Local => "local",
            ReconcileMode::Cloud => "cloud",
            ReconcileMode::Merge => "merge",
        }
        .into(),
        created_at: crate::backend::now(),
    });
    state.phase = "awaiting_reconcile".into();
    state.last_error = None;
    state.push_log(
        "info",
        "reconcile_previewed",
        format!("首次同步预览方式：{}.", mode.as_str()),
    );
    hosted_sync::save_state(&*backend.database()?, &state)?;
    Ok(response)
}

pub(crate) fn reconcile(
    service: &Service,
    backend: &Backend,
    mode: ReconcileMode,
    preview_id: &str,
) -> Result<Value> {
    if preview_id.trim().is_empty() || preview_id.len() > 512 {
        return Err(invalid("NekoBox 账号首次同步 preview_id 无效。"));
    }
    let _busy = service.begin()?;
    let profile = require_profile(service, backend)?;
    ensure_old_sync_disabled(backend)?;
    ensure_playtime_idle(backend)?;
    let device_id = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let config = service.configured()?;
    let mut state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device_id)?;
    if state
        .last_preview
        .as_ref()
        .is_none_or(|preview| preview.preview_id != preview_id || preview.mode != mode.as_str())
    {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号首次同步预览已变化，请重新预览。",
        ));
    }
    if backend.database()?.hosted_revision()? != state.local_revision {
        return Err(invalid("预览后本地资料已变化，请重新预览。"));
    }
    state.phase = "backing_up".into();
    hosted_sync::save_state(&*backend.database()?, &state)?;
    let backup = create_backup(backend, "nekobox_account_reconcile")?;
    if backend.database()?.hosted_revision()? != state.local_revision {
        return Err(invalid("备份期间本地资料已变化，请重新预览。"));
    }
    state.remember_backup(&backup);
    state.push_log(
        "info",
        "backup_created",
        format!("首次同步前备份已创建：{}。", backup.backup_id),
    );
    hosted_sync::save_state(&*backend.database()?, &state)?;
    state.phase = "reconciling".into();
    hosted_sync::save_state(&*backend.database()?, &state)?;
    let body = reconcile_body(mode, preview_id);
    let _committed: Value =
        match service.authorized_json(Method::POST, "/sync/reconcile/commit", Some(&body)) {
            Ok(response) => response,
            Err(error) => {
                state.phase = "reconcile_required".into();
                state.last_error = Some(error.1.into());
                state.push_log("error", "reconcile_failed", error.1);
                hosted_sync::save_state(&*backend.database()?, &state)?;
                return Err(error);
            }
        };
    let response: BootstrapResponse =
        service.authorized_json(Method::POST, "/sync/bootstrap", Some(&json!({})))?;
    state.aliases = response.aliases.clone();
    let original_records = response.records.clone();
    let mut local_records = response.records;
    let mut media_report = rewrite_for_local(service, backend, &mut state, &mut local_records)?;
    retain_pending_local_media(&state, &mut local_records);
    let (supplemental, supplemental_errors) =
        super::supplemental::prepare(service, backend, &mut state, &original_records)?;
    media_report.failures.extend(supplemental_errors);
    state.generation = Some(response.generation);
    state.after_seq = response.seq;
    state.known.clear();
    merge_known(&mut state, &original_records);
    state.outbox.clear();
    state.requires_reconcile = false;
    state.last_applied_at = Some(crate::backend::now());
    let apply_result = (|| -> Result<()> {
        let snapshot = snapshot_from_remote(&local_records, &device_id, &config.device_name)?
            .unwrap_or_else(|| Snapshot::empty(&device_id, &config.device_name));
        {
            let mut database = backend.database()?;
            database.ensure_recovery_idle_except(None)?;
            database.apply_hosted_snapshot(
                &snapshot,
                &hosted_sync::state_key(&state.account_id, &state.server_endpoint),
                &serde_json::to_value(&state).map_err(|_| invalid("同步状态无法编码。"))?,
                &supplemental,
            )?;
        }
        Ok(())
    })();
    if let Err(error) = apply_result {
        state.phase = "reconcile_required".into();
        state.requires_reconcile = true;
        state.last_error =
            Some("云端已提交，本地事务未应用；本机资料和期间的新编辑均已保留，请重新预览。".into());
        state.push_log(
            "error",
            "reconcile_apply_failed",
            state.last_error.clone().unwrap(),
        );
        hosted_sync::save_state(&*backend.database()?, &state)?;
        return Err(error);
    }
    state.generation = Some(response.generation);
    state.after_seq = response.seq;
    state.requires_reconcile = false;
    state.known.clear();
    merge_known(&mut state, &original_records);
    state.outbox.clear();
    state.last_preview = None;
    state.phase = if media_report.failures.is_empty() {
        "idle".into()
    } else {
        "media_pending".into()
    };
    if media_report.failures.is_empty() {
        state.last_sync_at = Some(crate::backend::now());
    }
    state.last_error = (!media_report.failures.is_empty()).then(|| {
        format!(
            "{} 个 NekoBox 账号媒体待下载。",
            media_report.failures.len()
        )
    });
    state.push_log(
        "info",
        "reconcile_committed",
        format!("首次同步已提交：{}.", mode.as_str()),
    );
    hosted_sync::save_state(&*backend.database()?, &state)?;
    service.refresh_storage(backend).ok();
    Ok(json!({
        "status": status(service, backend)?,
        "generation": response.generation,
        "seq": response.seq,
        "downloaded_media": media_report.downloaded,
        "pending_media": media_report.failures.len(),
        "backup_id": backup.backup_id,
        "backup_path": backup.path,
        "local_database_snapshot": format!("{}.sqlite3",backup.path),
    }))
}

fn create_backup(backend: &Backend, reason: &str) -> Result<application_backup::Backup> {
    let directory = backend.data_directory.join("nekobox-account-backups");
    std::fs::create_dir_all(&directory)
        .map_err(|_| permission("无法创建 NekoBox 账号同步备份目录。"))?;
    let mut backup = application_backup::create(
        backend,
        application_backup::CreateRequest {
            categories: Vec::new(),
            directory: crate::backend::path_text(&directory)?,
            password: None,
            mode: application_backup::BackupMode::LibraryExport,
        },
    )?;
    // The portable archive contains images; the adjacent SQLite snapshot also
    // retains device bindings and account journals for complete local recovery.
    let snapshot_path = format!("{}.sqlite3", backup.path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&snapshot_path)
        .map_err(|_| permission("无法创建账号同步的本机数据库快照。"))?;
    let mut snapshot = crate::database::Database::open(&snapshot_path)?;
    snapshot.restore_verified_snapshot(&*backend.database()?)?;
    backup.reason = reason.into();
    Ok(backup)
}

fn ensure_old_sync_disabled(backend: &Backend) -> Result<()> {
    let database = backend.database()?;
    if database
        .setting::<cloud_sync::Config>(cloud_sync::CONFIG_KEY)?
        .is_some_and(|config| config.enabled)
    {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "请先关闭现有跨设备云同步，再使用 NekoBox 账号同步。",
        ));
    }
    if database
        .setting::<cloud_sync::Status>(cloud_sync::STATUS_KEY)?
        .is_some_and(|status| status.running)
    {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "现有跨设备云同步任务尚未结束，请稍后重试。",
        ));
    }
    Ok(())
}

fn ensure_playtime_idle(backend: &Backend) -> Result<()> {
    if !backend
        .active_playtime
        .lock()
        .map_err(|_| invalid("游戏计时服务需要重新启动。"))?
        .is_empty()
    {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "游戏正在运行，结束后再同步 NekoBox 账号资料。",
        ));
    }
    Ok(())
}

pub(crate) fn scheduler(backend: Backend) {
    loop {
        std::thread::sleep(SCHEDULER_TICK);
        let Ok(service) = Service::for_backend(&backend) else {
            continue;
        };
        if service.is_busy() {
            continue;
        }
        let _ = super::checkpoint_local_edits(&backend);
        let Ok(config) = service.configured() else {
            continue;
        };
        if !config.automatic || config.endpoint.is_empty() {
            continue;
        }
        let Ok(Some(profile)) = Service::cached_profile(&backend) else {
            continue;
        };
        let Ok(device_id) = hosted_sync::load_or_create_device_id(&*match backend.database() {
            Ok(database) => database,
            Err(_) => continue,
        }) else {
            continue;
        };
        let Ok(state) = hosted_sync::load_state(
            &*match backend.database() {
                Ok(database) => database,
                Err(_) => continue,
            },
            &profile.id,
            &device_id,
        ) else {
            continue;
        };
        if state.requires_reconcile || state.generation.is_none() {
            continue;
        }
        let due = state
            .last_sync_at
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .is_none_or(|last| {
                chrono::Utc::now().signed_duration_since(last.with_timezone(&chrono::Utc))
                    >= AUTOMATIC_INTERVAL
            });
        if due {
            let _ = sync_now(&service, &backend);
        }
    }
}

pub(crate) fn record_local_error(backend: &Backend, error: &ServiceError) -> Result<()> {
    let device_id = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let Some(profile) = Service::cached_profile(backend)? else {
        return Ok(());
    };
    let mut state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device_id)?;
    state.phase = "error".into();
    state.last_error = Some(error.1.into());
    state.push_log("error", "account_action_failed", error.1);
    hosted_sync::save_state(&*backend.database()?, &state)
}
