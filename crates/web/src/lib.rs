pub mod agent_ws;
pub mod app_gate;
pub mod attachments_api;
pub mod automations;
pub mod cache;
pub mod cache_admin;
pub mod chat;
pub mod chat_session;
pub mod config_api;
pub mod gateway;
pub mod handlers;
pub mod image_store;
pub mod in_flight;
pub mod layouts;
pub mod market_stream;
pub mod mcp;
pub mod session_index;
pub mod static_web;
pub mod web;

use cache::AppCache;
use std::sync::Arc;
use tokio::sync::RwLock;

use axum::{
    extract::DefaultBodyLimit,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use openatrading_core::log::Level;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing_subscriber::fmt::time::LocalTime;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use openatrading_core::context::AppContext;
use openatrading_core::llm::McpConfigStore;
pub use openatrading_core::RoleEntry;

/// 统一的 JSON 错误响应（`{"error": ...}`）。
pub(crate) fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

pub struct AppState {
    pub ctx: AppContext,
    pub roles: Arc<RwLock<Vec<RoleEntry>>>,
    /// 外部 MCP server 的配置读写入口（文件为唯一事实源）。
    pub mcp: McpConfigStore,
    pub cache: Arc<AppCache>,
    /// 同 key 并发回源合并（single-flight），主要保护不稳定上游。
    pub in_flight: Arc<cache::InFlightRequests>,
    /// Shared multiplexer for market SSE streams (kline/realtime). One upstream
    /// poll per symbol set, fanned out to every SSE connection.
    pub market_hub: Arc<market_stream::MarketStreamHub>,
    /// 自动化调度中枢(定时任务 CRUD/触发/收件箱)。
    pub automation: Arc<openatrading_core::automation::AutomationHub>,
    /// `/app` 的入口密码（`[service] app_secret`）；`None` = 不做门槛。
    ///
    /// 只用于 `/api/app/*` 的入口校验，**不是** API 鉴权：其余 `/api/*` 仍然开放。
    pub app_secret: Option<String>,
}

/// 唯一的 API 路由表。
///
/// Web 模式由 `Gateway` 直接 serve 这个 Router；桌面端直接调用同一套 handler
/// 数据层。新增/修改接口只改这里，避免多端再维护第二份路径匹配。
pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);
    let timer = LocalTime::rfc_3339();
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with(tracing_subscriber::fmt::layer().with_timer(timer))
        .try_init();

    Router::new()
        .route("/", get(static_web::root))
        .route("/app", get(static_web::index))
        .route("/app/", get(static_web::index))
        .route("/app/*path", get(static_web::asset))
        .route("/api/overview", get(web::get_overview))
        .route("/api/search-stocks", get(web::search_stocks))
        .route("/api/sentiment-history", get(web::get_sentiment_history))
        .route("/api/limit-up", get(web::get_limit_up))
        .route("/api/limit-down", get(web::get_limit_down))
        .route("/api/plate-abnormal", get(web::get_plate_abnormal))
        .route("/api/plate-rankings", get(web::get_plate_rankings))
        .route("/api/plate-details/:plate_code", get(web::get_plate_detail))
        .route("/api/stock-rankings", get(web::get_stock_rankings))
        .route("/api/fund-flow/stocks", get(web::get_fund_flow_stocks))
        .route(
            "/api/fund-flow/stocks/:symbol",
            get(web::get_fund_flow_stock_detail),
        )
        .route("/api/fund-flow/boards", get(web::get_fund_flow_boards))
        .route("/api/kline/stream", get(web::get_kline_stream))
        .route("/api/kline/:symbol", get(web::get_kline))
        .route("/api/realtime/stream", get(web::get_realtime_stream))
        .route("/api/realtime/:symbol", get(web::get_realtime))
        .route("/api/order-book/stream", get(web::get_order_book_stream))
        .route("/api/order-book/:symbol", get(web::get_order_book))
        .route("/api/yesterday-limit-up", get(web::get_yesterday_limit_up))
        .route("/api/super-stock", get(web::get_super_stock))
        .route("/api/index-quotes", get(web::get_index_quotes))
        .route("/api/telegraph", get(web::get_telegraph_all))
        .route("/api/telegraph/:category", get(web::get_telegraph))
        .route("/api/dapan-abnormal", get(web::get_dapan_abnormal))
        .route("/api/market-trend/:symbol", get(web::get_market_trend))
        .route("/api/ai/sessions/ws", get(agent_ws::ws_handler))
        .route("/api/ai/roles", get(chat::get_ai_roles))
        .route("/api/ai/commands", get(chat::get_ai_commands))
        .route("/api/agent/settings", get(chat::get_agent_settings))
        .route("/api/agent/settings", post(chat::update_agent_settings))
        .route("/api/agent/models", get(chat::get_agent_models))
        .route("/api/extensions", get(chat::get_extensions))
        .route("/api/extensions/:id", put(chat::update_extension))
        .route(
            "/api/extensions/:id/settings",
            put(chat::update_extension_setting),
        )
        .route("/api/agent/auth", get(chat::get_agent_auth))
        .route("/api/agent/auth", post(chat::set_agent_api_key))
        .route(
            "/api/agent/auth/:provider",
            delete(chat::delete_agent_api_key),
        )
        .route("/api/skills", get(chat::get_skills))
        .route("/api/skills", post(chat::save_skill))
        .route("/api/skills/:name", delete(chat::delete_skill))
        .route("/api/tools", get(chat::get_tools))
        .route(
            "/api/plates-by-any-stock/:symbol",
            get(web::get_plates_by_any_stock),
        )
        .route("/api/roles", get(web::get_roles))
        .route("/api/roles/:name/positions", get(web::get_role_positions))
        .route("/api/roles/:name/account", get(web::get_role_account))
        .route("/api/roles/:name/trades", get(web::get_role_trades))
        .route("/api/roles", post(web::create_role))
        .route("/api/roles/:name", delete(web::delete_role))
        .route("/api/roles/:name/reset", post(web::reset_role))
        .route("/api/roles/:name/orders", post(web::place_order))
        .route(
            "/api/roles/:name/pnl-history",
            get(web::get_role_pnl_history),
        )
        .route(
            "/api/roles/:name/pnl-calendar",
            get(web::get_role_pnl_calendar),
        )
        .route("/api/roles/:name/history", get(web::get_role_history))
        .route("/api/replay/days", get(web::get_replay_days))
        .route("/api/replay/day", get(web::get_replay_day))
        .route("/api/replay/refresh", post(web::refresh_replay_day))
        .route("/api/replay/events", get(web::get_replay_events))
        .route("/api/replay/index", get(web::get_replay_index))
        .route("/api/replay/news", get(web::get_replay_news))
        .route("/api/replay/snapshots", get(web::get_replay_snapshots))
        .route(
            "/api/dragon-tiger/detail",
            get(web::get_dragon_tiger_detail),
        )
        .route(
            "/api/dragon-tiger/stock-seat",
            get(web::get_dragon_tiger_stock_seat),
        )
        .route("/api/ai/sessions", get(chat::list_sessions))
        .route(
            "/api/ai/sessions/:id/messages",
            get(chat::get_session_messages),
        )
        .route("/api/ai/sessions/:id", delete(chat::delete_session))
        .route("/api/ai/sessions/:id", patch(chat::rename_session))
        .route(
            "/api/ai/sessions/:id/tool-results/:tool_call_id",
            get(chat::get_tool_result),
        )
        .route(
            "/api/automations",
            get(automations::list_automations).post(automations::create_automation),
        )
        .route(
            "/api/automations/:id",
            put(automations::update_automation).delete(automations::delete_automation),
        )
        .route(
            "/api/automations/:id/trigger",
            post(automations::trigger_automation),
        )
        .route("/api/automations/runs", get(automations::list_runs))
        .route(
            "/api/automations/runs/:id/read",
            post(automations::mark_run_read),
        )
        .route(
            "/api/automations/runs/:id/archive",
            post(automations::archive_run),
        )
        .route(
            "/api/layouts",
            get(layouts::get_layouts).put(layouts::save_layouts),
        )
        .route("/api/mcp/servers", get(mcp::list_handler))
        .route("/api/mcp/servers", post(mcp::add_handler))
        .route(
            "/api/mcp/servers/:name",
            delete(mcp::delete_handler).put(mcp::update_handler),
        )
        .route("/api/mcp/servers/:name/toggle", get(mcp::toggle_handler))
        .route("/api/mcp/servers/:name/test", post(mcp::test_handler))
        .route("/api/watchlist", get(web::get_watchlist))
        .route("/api/watchlist", post(web::add_watchlist))
        .route("/api/watchlist/:code", delete(web::delete_watchlist))
        .route("/api/about", get(web::get_about))
        .route("/api/config", get(config_api::get_config))
        .route("/api/config/value", post(config_api::set_config_value))
        .route("/api/config/bool", post(config_api::set_config_bool))
        .route("/api/images/:name", get(image_store::get_image))
        .merge(app_gate::routes())
        .route(
            "/api/attachments",
            // 体积限制由 handler 自己按单文件/会话配额执行，这里必须关掉
            // axum 默认的 2MB body 限制，否则大附件连解析都进不去。
            post(attachments_api::upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/cache/stats", get(cache_admin::get_cache_stats))
        .route("/api/cache/clear", post(cache_admin::clear_cache))
        .layer(cors)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(
                    DefaultMakeSpan::new()
                        .level(Level::INFO)
                        .include_headers(false),
                )
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state)
}
