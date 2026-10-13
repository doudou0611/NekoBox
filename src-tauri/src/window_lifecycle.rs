use crate::{
    backend::{self, types::EmptyRequest},
    domain::{
        protocol::{valid_request_id, ErrorCode},
        ApiRequest, ApiResponse,
    },
};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager};

#[derive(Default)]
pub struct CloseState {
    pending: AtomicBool,
}

pub fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if window.label() != "main" {
        return;
    }
    let tauri::WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    // Intercept natively, including closes before the frontend has subscribed.
    api.prevent_close();
    let app = window.app_handle();
    if duplicate_instance(app) {
        app.exit(0);
        return;
    }
    let behavior = app
        .try_state::<backend::BackendState>()
        .and_then(|state| {
            state
                .0
                .as_ref()
                .ok()
                .and_then(|b| backend::app_settings::get(b).ok())
        })
        .map(|settings| settings.close_behavior)
        .unwrap_or_else(|| "ask".into());
    match behavior.as_str() {
        "exit" => app.exit(0),
        "tray" if window.hide().is_ok() => {}
        _ => {
            app.state::<CloseState>()
                .pending
                .store(true, Ordering::SeqCst);
            show_main(app);
            let _ = window.emit("app:close-requested", ());
        }
    }
}

pub fn duplicate_instance(app: &tauri::AppHandle) -> bool {
    app.try_state::<backend::BackendState>().is_some_and(|state| {
        matches!(&state.0, Err(error) if error.0 == ErrorCode::Conflict && error.1 == "NekoBox 已在运行。")
    })
}

#[tauri::command]
pub fn get_window_close_request(
    app: tauri::AppHandle,
    request: ApiRequest<EmptyRequest>,
) -> ApiResponse<bool> {
    if !valid_request_id(&request.request_id) {
        return ApiResponse::error(String::new(), ErrorCode::InvalidRequest, "请求标识无效。");
    }
    ApiResponse::ok(
        request.request_id,
        app.state::<CloseState>().pending.load(Ordering::SeqCst),
        "关闭状态已读取。",
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseAction {
    Cancel,
    Tray,
    Exit,
}
#[derive(Deserialize)]
pub struct ResolveCloseRequest {
    pub action: CloseAction,
}

#[tauri::command]
pub fn resolve_window_close(
    app: tauri::AppHandle,
    request: ApiRequest<ResolveCloseRequest>,
) -> ApiResponse<bool> {
    if !valid_request_id(&request.request_id) {
        return ApiResponse::error(String::new(), ErrorCode::InvalidRequest, "请求标识无效。");
    }
    if let CloseAction::Tray = request.payload.action {
        let hidden = app
            .get_webview_window("main")
            .is_some_and(|window| window.hide().is_ok());
        if !hidden {
            return ApiResponse::error(
                request.request_id,
                ErrorCode::InternalError,
                "窗口收起失败，请重试。",
            );
        }
    }
    app.state::<CloseState>()
        .pending
        .store(false, Ordering::SeqCst);
    if let CloseAction::Exit = request.payload.action {
        app.exit(0);
    }
    ApiResponse::ok(request.request_id, true, "关闭选择已应用。")
}
