//! 配置读写 HTTP API（桌面端与 Web 端设置页共用）。

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::error_response;
use crate::AppState;

/// `GET /api/config` —— 设置页需要的社会化/桌面端配置快照。
pub fn config_payload() -> Result<Value, String> {
    let cfg =
        openatrading_core::config::AppConfig::load().map_err(|e| format!("加载配置失败: {e}"))?;
    let social = cfg
        .social
        .as_ref()
        .map(|s| {
            let mut map = serde_json::Map::new();
            if let Some(ch) = &s.notify_channel {
                map.insert("notify_channel".into(), Value::String(ch.clone()));
            }
            map.insert("notify_on_collect".into(), Value::Bool(s.notify_on_collect));
            map.insert("notify_on_news".into(), Value::Bool(s.notify_on_news));
            if let Some(tg) = &s.telegram {
                map.insert(
                    "telegram_bot_token".into(),
                    tg.bot_token
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                );
                map.insert(
                    "telegram_chat_id".into(),
                    tg.chat_id.clone().map(Value::String).unwrap_or(Value::Null),
                );
                map.insert("telegram_streaming".into(), Value::Bool(tg.streaming));
                map.insert("telegram_enabled".into(), Value::Bool(tg.enabled));
            }
            if let Some(dc) = &s.discord {
                map.insert(
                    "discord_bot_token".into(),
                    dc.bot_token
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                );
                map.insert(
                    "discord_channel_id".into(),
                    dc.channel_id
                        .clone()
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                );
            }
            Value::Object(map)
        })
        .unwrap_or(Value::Null);
    let desktop = cfg.desktop.clone().unwrap_or_default();
    Ok(json!({
        "social": social,
        "desktop": {
            "close_to_tray": desktop.close_to_tray,
            "mcp_server": desktop.mcp_server,
            "telegram_bot": desktop.telegram_bot,
            "mcp_bind": cfg.mcp_server.bind,
        }
    }))
}

pub async fn get_config(State(_state): State<Arc<AppState>>) -> Response {
    match config_payload() {
        Ok(value) => Json(value).into_response(),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

#[derive(Deserialize)]
pub struct SetValueRequest {
    section: String,
    key: String,
    value: String,
}

pub async fn set_config_value(Json(req): Json<SetValueRequest>) -> Response {
    match openatrading_core::config::AppConfig::set_value(&req.section, &req.key, &req.value) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("写入配置失败: {error}"),
        ),
    }
}

#[derive(Deserialize)]
pub struct SetBoolRequest {
    section: String,
    key: String,
    value: bool,
}

pub async fn set_config_bool(Json(req): Json<SetBoolRequest>) -> Response {
    match openatrading_core::config::AppConfig::set_bool(&req.section, &req.key, req.value) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("写入配置失败: {error}"),
        ),
    }
}
