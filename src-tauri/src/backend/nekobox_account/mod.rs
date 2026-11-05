//! NekoBox-hosted account and synchronization desktop service.
//!
//! The Tauri command layer uses [`execute`]; [`scheduler`] may be started once
//! by the application shell. Tokens remain in the native vault except for the
//! short-lived access token kept in this process.

mod client;
mod mapping;
mod media;
mod supplemental;
mod sync;
mod types;

pub use types::{Config, StatusView, StorageStatus, SyncStatusView, UserProfile};

use crate::backend::{Backend, Result};
use crate::database::hosted_sync;
use client::Service;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

pub fn execute(backend: &Backend, request: Value) -> Result<Value> {
    let service = Service::for_backend(backend)?;
    let result = execute_with(&service, backend, request);
    if let Err(error) = &result {
        let _ = sync::record_local_error(backend, error);
    }
    result
}

pub(crate) fn hosted_mode_enabled(backend: &Backend) -> Result<bool> {
    Ok(Service::has_refresh_token(backend)? && Service::cached_profile(backend)?.is_some())
}

pub fn scheduler(backend: Backend) {
    sync::scheduler(backend);
}

/// Capture edit time locally, without a network request. Run after a desktop
/// mutation and from the scheduler so background imports are also observed.
pub fn checkpoint_local_edits(backend: &Backend) -> Result<()> {
    let service = Service::for_backend(backend)?;
    if service.is_busy() {
        return Ok(());
    }
    let Some(profile) = Service::cached_profile(backend)? else {
        return Ok(());
    };
    let config = service.configured()?;
    let device = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
    let mut state = hosted_sync::load_state(&*backend.database()?, &profile.id, &device)?;
    if state.requires_reconcile {
        return Ok(());
    }
    let mut database = backend.database()?;
    let scope = hosted_sync::stable_scope(&profile.id);
    let snapshot = database.cloud_sync_snapshot(&scope, &device, &config.device_name)?;
    let mut projection = mapping::projection_from_snapshot(&snapshot)?;
    drop(database);
    projection
        .records
        .extend(supplemental::capture(backend, &state, &config)?.records);
    stamp_projection(&*backend.database()?, &mut state, &projection)?;
    hosted_sync::save_state(&*backend.database()?, &state)
}

fn stamp_projection(
    database: &crate::database::Database,
    state: &mut hosted_sync::HostedSyncState,
    projection: &mapping::CurrentProjection,
) -> Result<()> {
    use nekobox_account_sync_core::RecordKind as K;
    for edit in database.hosted_edits_after(state.local_revision)? {
        for record in projection.records.values() {
            let table = match record.kind {
                K::Game => "games",
                K::GamePlayerState => "game_player_state",
                K::GameExternalId => "game_external_ids",
                K::GameStoreOwnership => "game_store_ownerships",
                K::Metadata => "metadata_records",
                K::MetadataOverride => "metadata_overrides",
                K::MetadataPolicy => "game_metadata_policies",
                K::Alias => "aliases",
                K::Tag => "tags",
                K::GameTag => "game_tags",
                K::SmartFilter => "smart_filters",
                K::Collection => "collections",
                K::CollectionMember => "collection_members",
                K::PlaySession => "play_sessions",
                K::PlaySessionCorrection => "play_session_corrections",
                K::CustomFieldDefinition => "custom_field_definitions",
                K::CustomFieldValue => "game_custom_field_values",
                K::Setting => "settings",
                K::SupplementalDocument => "supplemental_snapshots",
                K::SupplementalLink => "game_supplemental_links",
            };
            if table != edit.table {
                continue;
            }
            let owns = record.id == edit.owner
                || record.fields.get("game_id").and_then(Value::as_str) == Some(&edit.owner)
                || record.fields.get("key").and_then(Value::as_str) == Some(&edit.owner)
                || record
                    .fields
                    .get("snapshot")
                    .and_then(|v| v.pointer("/source/snapshot_id"))
                    .and_then(Value::as_str)
                    == Some(&edit.owner);
            // Tags have a normalized sync ID; the local table ID is intentionally
            // not transmitted. A tag edit stamps only changed tag field names.
            if !owns && record.kind != K::Tag {
                continue;
            }
            for name in record.fields.keys() {
                if edit.fields.contains(name)
                    || matches!(record.kind, K::SupplementalDocument | K::SupplementalLink)
                    || record.kind == K::Setting && name == "value"
                {
                    state
                        .edit_times
                        .insert(format!("{}:{name}", record.key), edit.wall_ms);
                }
            }
            if record.deleted.is_some() {
                state
                    .edit_times
                    .insert(format!("{}:__deleted", record.key), edit.wall_ms);
            }
        }
        state.local_revision = edit.revision;
    }
    Ok(())
}

fn execute_with(service: &Service, backend: &Backend, request: Value) -> Result<Value> {
    let mut object = request
        .as_object()
        .cloned()
        .ok_or_else(|| crate::backend::invalid("NekoBox 账号动作必须是 JSON 对象。"))?;
    let action = object
        .remove("action")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| crate::backend::invalid("NekoBox 账号动作缺少 action。"))?;
    let payload = Value::Object(object);
    match action.as_str() {
        "status" => Ok(json!(sync::status(service, backend)?)),
        "configure" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                endpoint: String,
                automatic: bool,
                device_name: String,
            }
            let request: Request = parse(payload)?;
            if request.endpoint.trim().is_empty() {
                return Err(crate::backend::invalid("NekoBox 账号服务地址不能为空。"));
            }
            let _busy = service.begin()?;
            service.configure(
                backend,
                Config {
                    endpoint: request.endpoint,
                    automatic: request.automatic,
                    device_name: request.device_name,
                },
            )?;
            Ok(json!(sync::status(service, backend)?))
        }
        "register" | "login" => {
            let request: types::AuthRequest = parse(payload)?;
            let _busy = service.begin()?;
            let current = service.configured()?;
            service.configure(
                backend,
                Config {
                    endpoint: request.endpoint.clone(),
                    automatic: current.automatic,
                    device_name: request.device_name.clone(),
                },
            )?;
            let profile = if action == "register" {
                service.register(
                    backend,
                    &request.endpoint,
                    &request.username,
                    &request.password,
                    &request.device_name,
                )?
            } else {
                service.login(
                    backend,
                    &request.endpoint,
                    &request.username,
                    &request.password,
                    &request.device_name,
                )?
            };
            let _ = sync::refresh_avatar(service, backend, &profile);
            drop(_busy);
            if let Err(error) = sync::restore_empty_on_login(service, backend) {
                let _ = sync::record_local_error(backend, &error);
            }
            Ok(json!({
                "profile": profile,
                "status": sync::status(service, backend)?,
            }))
        }
        "logout" => {
            let _busy = service.begin()?;
            let remote_revoked = service.logout(backend)?;
            Ok(json!({
                "remote_revoked": remote_revoked,
                "status": sync::status(service, backend)?,
            }))
        }
        "profile" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                #[serde(default)]
                display_name: Option<String>,
                #[serde(default)]
                avatar_asset_id: Option<String>,
                #[serde(default)]
                avatar_path: Option<String>,
            }
            let request: Request = parse(payload)?;
            let _busy = service.begin()?;
            let profile = sync::require_profile(service, backend)?;
            let avatar_asset_id = if let Some(path) = request.avatar_path {
                let device_id = hosted_sync::load_or_create_device_id(&*backend.database()?)?;
                let mut state =
                    hosted_sync::load_state(&*backend.database()?, &profile.id, &device_id)?;
                let reference = media::upload_asset(service, backend, &mut state, &path)?;
                Some(reference.asset_id)
            } else {
                request.avatar_asset_id
            };
            let profile = if request.display_name.is_some() || avatar_asset_id.is_some() {
                service.patch_profile(
                    backend,
                    types::ProfilePatch {
                        display_name: request.display_name,
                        avatar_asset_id,
                    },
                )?
            } else {
                service.profile(backend)?
            };
            let _ = sync::refresh_avatar(service, backend, &profile);
            Ok(json!(profile))
        }
        "password" | "change_credentials" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                old_password: String,
                new_password: String,
            }
            let request: Request = parse(payload)?;
            let _busy = service.begin()?;
            let revoked_sessions = service.change_credentials(
                backend,
                &request.old_password,
                &request.new_password,
            )?;
            Ok(json!({ "revoked_sessions": revoked_sessions }))
        }
        "sessions" => {
            let _busy = service.begin()?;
            Ok(json!(service.sessions()?))
        }
        "revoke_session" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                session_id: String,
            }
            let request: Request = parse(payload)?;
            let _busy = service.begin()?;
            Ok(service.revoke_session(&request.session_id)?)
        }
        "preview" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                mode: String,
            }
            let request: Request = parse(payload)?;
            sync::preview(
                service,
                backend,
                types::ReconcileMode::parse(&request.mode)?,
            )
        }
        "reconcile" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                mode: String,
                preview_id: String,
            }
            let request: Request = parse(payload)?;
            sync::reconcile(
                service,
                backend,
                types::ReconcileMode::parse(&request.mode)?,
                &request.preview_id,
            )
        }
        "detached_installations" => Ok(json!(backend.database()?.detached_installations()?)),
        "reattach_installation" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                installation_id: String,
                game_id: String,
            }
            let request: Request = parse(payload)?;
            let _busy = service.begin()?;
            backend
                .database()?
                .reattach_hosted_installation(&request.installation_id, &request.game_id)?;
            Ok(json!(true))
        }
        "sync" => sync::sync_now(service, backend),
        _ => Err(crate::backend::invalid("不支持的 NekoBox 账号动作。")),
    }
}

fn parse<T: DeserializeOwned>(payload: Value) -> Result<T> {
    serde_json::from_value(payload)
        .map_err(|_| crate::backend::invalid("NekoBox 账号动作参数无效。"))
}

#[cfg(test)]
mod tests;
