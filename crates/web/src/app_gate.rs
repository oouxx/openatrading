//! `/app` 的入口门槛（隐藏入口，不是 API 鉴权）。
//!
//! 语义：落地页不放入口，只有知道 `/app?secret=<密码>` 的人才进得去。
//!
//! 密码来自 `~/.atrading/config.toml` 的 `[service] app_secret`（运行时读取，
//! 也支持 `${ENV}` 写法）。前端通过两个小接口交互，其余 `/api/*` 不做任何校验：
//!
//! - `GET  /api/app/gate`   → `{ "required": bool }`（只告诉前端要不要门槛）
//! - `POST /api/app/unlock` → 校验密码，正确返回 `{ "ok": true }`
//!
//! 没配置 `app_secret` 时 `required = false`，`/app` 直接可用。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::AppState;

/// 密码错误时的固定延迟，压掉在线爆破的节奏。
const FAILURE_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/app/gate", get(gate))
        .route("/api/app/unlock", post(unlock))
}

/// 等服务端是否配置了入口密码。
async fn gate(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({ "required": state.app_secret.is_some() }))
}

#[derive(Deserialize)]
struct UnlockBody {
    #[serde(default)]
    secret: String,
}

async fn unlock(State(state): State<Arc<AppState>>, Json(body): Json<UnlockBody>) -> Response {
    match state.app_secret.as_deref() {
        None => Json(json!({ "ok": true, "required": false })).into_response(),
        Some(expected) if secret_matches(expected, &body.secret) => {
            Json(json!({ "ok": true, "required": true })).into_response()
        }
        Some(expected) => {
            // 只记长度，不记密码本身；排障时能看出是「没带」「带错」还是「长度都不对」。
            openatrading_core::log::warn!(
                "[app-gate] 密码错误：收到 {} 字符，配置 {} 字符",
                body.secret.trim().chars().count(),
                expected.trim().chars().count()
            );
            tokio::time::sleep(FAILURE_DELAY).await;
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "密码错误" })),
            )
                .into_response()
        }
    }
}

/// 等长比较 + 逐字节异或，避免按字符提前返回。
#[must_use]
pub fn secret_matches(expected: &str, provided: &str) -> bool {
    let (expected, provided) = (expected.trim(), provided.trim());
    let (expected, provided) = (expected.as_bytes(), provided.as_bytes());
    if expected.len() != provided.len() {
        return false;
    }
    expected
        .iter()
        .zip(provided)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_comparison_trims_and_rejects_mismatch() {
        assert!(secret_matches("123456", "123456"));
        assert!(secret_matches(" 123456 ", "123456"));
        assert!(!secret_matches("123456", "123457"));
        assert!(!secret_matches("123456", "1234567"));
        assert!(!secret_matches("123456", ""));
    }
}
