//! 桌面端后端入口：直接调用 `openatrading-web` / `openatrading-core` 的
//! 数据层函数与 `SessionPool` / `MarketStreamHub`，不经过本地 HTTP / SSE /
//! WebSocket 桥接。
//!
//! GPUI 的前台 executor 不带 Tokio reactor，所有异步 / 阻塞任务仍放到专属
//! Tokio runtime 里执行，结果通过 oneshot / mpsc 通道回到 GPUI 侧。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use axum::extract::{Path, State};
use axum::Json;
use openatrading_core::api::eastmoney::{
    FundFlowBoardKind, FundFlowOrder, StockMarketFilter, StockRankingOrder,
};
use openatrading_core::api::xuangubao::PlateRankType;
use openatrading_core::llm::{
    McpConfigError, McpServerPayload, SessionEventPayload, TranscriptEvent,
};
use openatrading_core::skills::SkillRequest;
use openatrading_core::utils::attachments::{
    AttachmentScope, AttachmentService, FileAttachment, ImageAttachment,
};
use openatrading_web::gateway::Gateway;
use openatrading_web::{chat, handlers, mcp, AppState, RoleEntry};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;

pub type StreamMsg = Result<String, String>;

pub struct Backend {
    pub state: Arc<AppState>,
    pub rt: tokio::runtime::Handle,
    services: DesktopServices,
}

#[derive(Default)]
struct DesktopServices {
    mcp: tokio::sync::Mutex<Option<watch::Sender<bool>>>,
    telegram: tokio::sync::Mutex<Option<watch::Sender<bool>>>,
}

pub fn load_env() {
    let global_env = openatrading_core::atrading_home().join(".env");
    if global_env.exists() {
        dotenvy::from_path(&global_env).ok();
    }
    if let Ok(cwd) = std::env::current_dir() {
        let project_env = cwd.join(".atrading").join(".env");
        if project_env.exists() {
            dotenvy::from_path(&project_env).ok();
        }
    }
}

const fn default_true() -> bool {
    true
}

fn build_roles() -> Vec<RoleEntry> {
    let mut roles: Vec<RoleEntry> = Vec::new();
    let config_path = openatrading_core::atrading_home().join("config.toml");
    if config_path.exists() {
        if let Ok(raw) = std::fs::read_to_string(&config_path) {
            #[derive(serde::Deserialize)]
            struct RolesCfg {
                #[serde(default)]
                roles: Vec<RoleItem>,
            }
            #[derive(serde::Deserialize)]
            struct RoleItem {
                name: String,
                #[serde(default)]
                display_name: Option<String>,
                #[serde(default = "default_true")]
                readonly: bool,
                #[serde(default)]
                initial_capital: Option<f64>,
            }
            if let Ok(parsed) = toml::from_str::<RolesCfg>(&raw) {
                for rc in parsed.roles {
                    if !roles.iter().any(|r| r.name == rc.name) {
                        let display_name = rc.display_name.unwrap_or_else(|| rc.name.clone());
                        roles.push(RoleEntry {
                            name: rc.name,
                            display_name,
                            readonly: rc.readonly,
                            initial_capital: rc
                                .initial_capital
                                .unwrap_or(openatrading_core::roles::DEFAULT_INITIAL_CAPITAL),
                        });
                    }
                }
            }
        }
    }
    roles.extend(openatrading_core::roles::list_roles_from_disk());
    roles
}

impl Backend {
    /// 启动 Tokio runtime + 进程内网关（不监听任何端口）。
    /// 返回的 `Runtime` 必须由调用方持有到进程结束。
    pub fn start() -> Result<(Arc<Backend>, tokio::runtime::Runtime)> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?;
        let rt = runtime.handle().clone();

        let state = runtime.block_on(async { bootstrap_gateway().await })?;

        let backend = Arc::new(Backend {
            state,
            rt: rt.clone(),
            services: DesktopServices::default(),
        });

        // 启动桌面端调度器（与 gateway 共用租约）。
        let hub = backend.state.automation.clone();
        rt.spawn(async move {
            if let Err(e) = hub.start(None).await {
                eprintln!("[desktop] automation scheduler error: {e}");
            }
        });

        // 启动时恢复可选桌面服务（默认关闭）。
        if let Ok(cfg) = openatrading_cli::cli::config::AppConfig::load() {
            let desktop = cfg.desktop.clone().unwrap_or_default();
            let backend_clone = backend.clone();
            rt.spawn(async move {
                if desktop.mcp_server {
                    if let Err(e) = backend_clone.start_desktop_mcp(&cfg).await {
                        eprintln!("[desktop] MCP server 启动失败: {e}");
                    }
                }
                if desktop.telegram_bot {
                    if let Err(e) = backend_clone.start_desktop_telegram(&cfg).await {
                        eprintln!("[desktop] Telegram bot 启动失败: {e}");
                    }
                }
            });
        }

        Ok((backend, runtime))
    }

    /// 在 Tokio runtime 上执行一个返回 `Result<Value, String>` 的异步任务。
    fn run_future<Fut>(
        &self,
        fut: Fut,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static
    where
        Fut: std::future::Future<Output = Result<Value, String>> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let result = fut.await;
            let _ = tx.send(result);
        });
        async move { rx.await.unwrap_or_else(|_| Err("请求已取消".to_string())) }
    }

    fn run_sync<F>(
        &self,
        f: F,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static
    where
        F: FnOnce() -> Result<Value, String> + Send + 'static,
    {
        self.run_future(async move { f() })
    }

    // ── 会话 / 对话 ───────────────────────────────────────────────────────

    pub fn list_sessions(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::list_sessions_data(&state).await })
    }

    pub fn list_commands(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { handlers::get_ai_commands_data().await })
    }

    pub fn session_messages(
        &self,
        session_id: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(
            async move { handlers::get_session_messages_data(&state, &session_id).await },
        )
    }

    pub fn delete_session(
        &self,
        session_id: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::delete_session_data(&state, &session_id)
                .await
                .map(|_| Value::Null)
        })
    }

    /// 直接建立会话事件订阅与命令通道（替代原来的本地 WebSocket 连接）。
    pub fn connect_chat(&self, session_id: String) -> ChatHandle {
        let (event_tx, event_rx) = mpsc::unbounded_channel::<Value>();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<DirectChatCmd>();
        let state = self.state.clone();
        let task = self.rt.spawn(async move {
            let session = match openatrading_web::chat_session::ensure_session_with_events(
                &state.ctx.pool,
                &session_id,
            )
            .await
            {
                Ok(session) => session,
                Err(e) => {
                    let _ = event_tx.send(json!({
                        "schema_version": openatrading_core::llm::SCHEMA_VERSION,
                        "seq": 0,
                        "kind": "session",
                        "type": "notice",
                        "text": format!("failed to create session: {e}"),
                        "is_error": true,
                    }));
                    return;
                }
            };
            let openatrading_web::chat_session::SessionWithEvents {
                handle: _handle,
                tx,
                mut rx,
            } = session;
            run_chat_loop(state, session_id, event_tx, tx, &mut rx, cmd_rx).await;
        });
        let abort = task.abort_handle();
        ChatHandle {
            events: event_rx,
            commands: ChatCommands { cmd_tx, abort },
        }
    }

    // ── 自选 / 个股 ───────────────────────────────────────────────────────

    pub fn watchlist(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { handlers::get_watchlist_data().await })
    }

    pub fn add_watchlist(
        &self,
        code: String,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { handlers::add_watchlist_data(&code, &name).await })
    }

    pub fn delete_watchlist(
        &self,
        code: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { handlers::delete_watchlist_data(&code).await })
    }

    pub fn search_stocks(
        &self,
        query: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { handlers::search_stocks_data(&query).await })
    }

    pub fn realtime(
        &self,
        symbol: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_realtime_data(&state, &symbol).await })
    }

    pub fn order_book(
        &self,
        symbol: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_order_book_data(&state, &symbol).await })
    }

    pub fn plates_by_stock(
        &self,
        symbol: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(
            async move { handlers::get_plates_by_any_stock_data(&state, &symbol).await },
        )
    }

    pub fn plate_detail(
        &self,
        plate_code: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_plate_detail_data(&state, &plate_code).await })
    }

    pub fn stock_fund_flow_detail(
        &self,
        symbol: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(
            async move { handlers::get_stock_fund_flow_detail_data(&state, &symbol).await },
        )
    }

    pub fn kline(
        &self,
        symbol: String,
        period: String,
        count: u32,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(
            async move { handlers::get_kline_data(&state, &symbol, &period, count).await },
        )
    }

    // ── 行情视图 ──────────────────────────────────────────────────────────

    pub fn overview(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_overview_data(&state).await })
    }

    pub fn limit_up(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_limit_up_data(&state).await })
    }

    pub fn yesterday_limit_up(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_yesterday_limit_up_data(&state).await })
    }

    pub fn super_stock(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_super_stock_data(&state).await })
    }

    pub fn plate_rankings(
        &self,
        rank_type: u8,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            let rank_type = match rank_type {
                0 => PlateRankType::All,
                1 => PlateRankType::Concept,
                2 => PlateRankType::Industry,
                3 => PlateRankType::Style,
                _ => return Err("板块分类必须是 0、1、2 或 3".to_string()),
            };
            handlers::get_plate_rankings_data(&state, rank_type).await
        })
    }

    pub fn board_fund_flow(
        &self,
        kind: String,
        order: String,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            let kind = kind
                .parse::<FundFlowBoardKind>()
                .map_err(|e: anyhow::Error| e.to_string())?;
            let order = order
                .parse::<FundFlowOrder>()
                .map_err(|e: anyhow::Error| e.to_string())?;
            handlers::get_board_fund_flow_data(&state, kind, order, limit).await
        })
    }

    pub fn stock_rankings(
        &self,
        order: String,
        market: String,
        exclude_st: bool,
        offset: usize,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            let order = order
                .parse::<StockRankingOrder>()
                .map_err(|e: anyhow::Error| e.to_string())?;
            let market = market
                .parse::<StockMarketFilter>()
                .map_err(|e: anyhow::Error| e.to_string())?;
            handlers::get_stock_rankings_data(&state, order, market, exclude_st, offset, limit)
                .await
        })
    }

    pub fn stock_fund_flow(
        &self,
        order: String,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            let order = order
                .parse::<FundFlowOrder>()
                .map_err(|e: anyhow::Error| e.to_string())?;
            handlers::get_stock_fund_flow_data(&state, order, limit).await
        })
    }

    pub fn dragon_tiger_detail(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.dragon_tiger_detail_for(None)
    }

    pub fn dragon_tiger_detail_for(
        &self,
        date: Option<String>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::get_dragon_tiger_detail_data(&state, date.as_deref()).await
        })
    }

    pub fn dragon_tiger_stock_seat(
        &self,
        code: String,
        date: String,
        flag: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::get_dragon_tiger_stock_seat_data(&state, &code, &date, &flag).await
        })
    }

    pub fn dapan_abnormal(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_dapan_abnormal_data(&state).await })
    }

    pub fn sentiment_history(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_sentiment_history_data(&state).await })
    }

    pub fn telegraph(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(
            async move { handlers::get_telegraph_all_data(&state, None, Some(20)).await },
        )
    }

    pub fn telegraph_page(
        &self,
        last_time: i64,
        count: u32,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::get_telegraph_all_data(&state, Some(last_time), Some(count)).await
        })
    }

    pub fn replay_days(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_replay_days_data(&state, 30).await })
    }

    pub fn replay_day(
        &self,
        date: Option<String>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(
            async move { handlers::get_replay_day_data(&state, date.as_deref(), 0.0).await },
        )
    }

    pub fn refresh_replay_day(
        &self,
        date: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::refresh_replay_day_data(&state, Some(date.as_str())).await
        })
    }

    // ── 行情流（直接订阅 MarketStreamHub）────────────────────────────────

    pub fn subscribe_realtime(
        &self,
        symbols: Vec<String>,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        self.subscribe_hub_stream(
            move |state, symbols| async move {
                openatrading_web::web::subscribe_realtime_stream(&state, symbols).await
            },
            symbols,
        )
    }

    pub fn subscribe_order_book(
        &self,
        symbols: Vec<String>,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        self.subscribe_hub_stream(
            move |state, symbols| async move {
                openatrading_web::web::subscribe_order_book_stream(&state, symbols).await
            },
            symbols,
        )
    }

    pub fn subscribe_kline(
        &self,
        symbol: String,
        period: String,
        count: u32,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        self.subscribe_hub_stream(
            move |state, symbols| async move {
                openatrading_web::web::subscribe_kline_stream(&state, symbols, &period, count).await
            },
            vec![symbol],
        )
    }

    fn subscribe_hub_stream<F, Fut>(
        &self,
        subscribe: F,
        symbols: Vec<String>,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard)
    where
        F: FnOnce(Arc<AppState>, Vec<String>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = openatrading_web::market_stream::StreamSubscription>
            + Send
            + 'static,
    {
        let (ui_tx, ui_rx) = mpsc::unbounded_channel();
        let state = self.state.clone();
        let handle = self.rt.spawn(async move {
            if symbols.is_empty() {
                return;
            }
            let subscription = subscribe(state, symbols).await;
            let ((mut rx, last), _guard) = subscription.into_parts();
            let mut skip = last.clone();
            if let Some(json) = last {
                if ui_tx.send(Ok(json)).is_err() {
                    return;
                }
            }
            loop {
                match rx.recv().await {
                    Ok(json) => {
                        if skip.take().as_deref() == Some(json.as_str()) {
                            continue;
                        }
                        if ui_tx.send(Ok(json)).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        (ui_rx, SubscriptionGuard(handle.abort_handle()))
    }

    // ── 模拟盘 ────────────────────────────────────────────────────────────

    pub fn roles(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_roles_data(&state).await })
    }

    pub fn create_role(
        &self,
        name: String,
        display_name: String,
        initial_capital: Option<f64>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::create_role_data(&state, &name, &display_name, initial_capital).await
        })
    }

    pub fn delete_role(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::delete_role_data(&state, &name).await })
    }

    pub fn reset_role(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::reset_role_data(&state, &name).await })
    }

    pub fn role_account(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_role_account_data(&state, &name).await })
    }

    pub fn role_positions(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_role_positions_data(&state, &name).await })
    }

    pub fn role_trades(
        &self,
        name: String,
        limit: u32,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_role_trades_data(&state, &name, limit).await })
    }

    pub fn role_history(
        &self,
        name: String,
        limit: u32,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move { handlers::get_role_history_data(&state, &name, limit).await })
    }

    pub fn role_pnl_calendar(
        &self,
        name: String,
        from: Option<String>,
        to: Option<String>,
        granularity: Option<String>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::get_role_pnl_calendar_data(
                &state,
                &name,
                from.as_deref(),
                to.as_deref(),
                granularity.as_deref(),
            )
            .await
            .map_err(|(_, message)| message)
        })
    }

    pub fn place_order(
        &self,
        name: String,
        payload: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            handlers::place_order_data(&state, &name, payload)
                .await
                .map_err(|e| e.to_string())
        })
    }

    // ── 设置：Agent ───────────────────────────────────────────────────────

    pub fn agent_settings(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(handlers::get_pi_agent_settings_data)
    }

    pub fn agent_models(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(handlers::get_pi_agent_models_data)
    }

    pub fn agent_auth(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(handlers::get_pi_agent_auth_data)
    }

    pub fn update_agent_settings(
        &self,
        provider: Option<String>,
        model: Option<String>,
        thinking_level: Option<String>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(move || {
            handlers::update_pi_agent_settings_data(
                provider.as_deref(),
                model.as_deref(),
                thinking_level.as_deref(),
            )
            .map(|_| json!({"ok": true}))
        })
    }

    pub fn set_api_key(
        &self,
        provider: String,
        key: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(move || {
            handlers::set_pi_agent_api_key_data(&provider, &key)
                .map(|_| json!({"ok": true}))
                .map_err(|e| e.to_string())
        })
    }

    pub fn delete_api_key(
        &self,
        provider: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(move || {
            handlers::delete_pi_agent_api_key_data(&provider)
                .map(|_| Value::Null)
                .map_err(|e| e.to_string())
        })
    }

    // ── 设置：技能 / 扩展 / MCP / 缓存 / 关于 ────────────────────────────

    pub fn skills(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(|| {
            serde_json::to_value(handlers::get_skills_data()).map_err(|e| e.to_string())
        })
    }

    pub fn save_skill(
        &self,
        name: String,
        description: String,
        content: String,
        disable_model_invocation: bool,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(move || {
            let req = SkillRequest {
                name,
                description,
                content,
                disable_model_invocation,
            };
            handlers::save_skill_data(req)
                .and_then(|entry| serde_json::to_value(entry).map_err(|e| e.to_string()))
        })
    }

    pub fn delete_skill(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_sync(move || handlers::delete_skill_data(&name).map(|_| Value::Null))
    }

    pub fn extensions(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move {
            let Json(items) = chat::get_extensions().await;
            serde_json::to_value(items).map_err(|e| e.to_string())
        })
    }

    pub fn update_extension(
        &self,
        id: String,
        enabled: bool,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            match chat::update_extension(
                State(state),
                Path(id),
                Json(chat::UpdateExtensionRequest { enabled }),
            )
            .await
            {
                Ok(Json(items)) => serde_json::to_value(items).map_err(|e| e.to_string()),
                Err((_, Json(body))) => Err(body
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("更新扩展失败")
                    .to_string()),
            }
        })
    }

    pub fn update_extension_setting(
        &self,
        id: String,
        key: String,
        value: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move {
            match chat::update_extension_setting(
                Path(id),
                Json(chat::UpdateExtensionSettingRequest { key, value }),
            )
            .await
            {
                Ok(Json(items)) => serde_json::to_value(items).map_err(|e| e.to_string()),
                Err((_, Json(body))) => Err(body
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("更新扩展设置失败")
                    .to_string()),
            }
        })
    }

    pub fn mcp_servers(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_sync(move || {
            let resp = mcp::list_mcp_servers_data(&state);
            serde_json::to_value(resp).map_err(|e| e.to_string())
        })
    }

    pub fn add_mcp_server(
        &self,
        payload: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_sync(move || {
            let payload: McpServerPayload =
                serde_json::from_value(payload).map_err(|e| format!("配置不合法：{e}"))?;
            mcp::add_mcp_server_data(&state, payload)
                .map(|_| json!({"ok": true}))
                .map_err(mcp_error)
        })
    }

    pub fn update_mcp_server(
        &self,
        name: String,
        payload: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_sync(move || {
            let payload: McpServerPayload =
                serde_json::from_value(payload).map_err(|e| format!("配置不合法：{e}"))?;
            mcp::update_mcp_server_data(&state, &name, payload)
                .map(|_| json!({"ok": true}))
                .map_err(mcp_error)
        })
    }

    pub fn delete_mcp_server(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_sync(move || {
            mcp::delete_mcp_server_data(&state, &name)
                .map(|_| Value::Null)
                .map_err(mcp_error)
        })
    }

    pub fn toggle_mcp_server(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_sync(move || {
            mcp::toggle_mcp_server_data(&state, &name)
                .map(|_| Value::Null)
                .map_err(mcp_error)
        })
    }

    pub fn test_mcp_server(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            let result = mcp::test_mcp_server_data(&state, &name)
                .await
                .map_err(mcp_error)?;
            serde_json::to_value(result).map_err(|e| e.to_string())
        })
    }

    pub fn cache_stats(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            Ok(openatrading_web::cache_admin::get_cache_stats(State(state))
                .await
                .0)
        })
    }

    pub fn clear_cache(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        let state = self.state.clone();
        self.run_future(async move {
            Ok(openatrading_web::cache_admin::clear_cache(State(state))
                .await
                .0)
        })
    }

    pub fn about(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { Ok(openatrading_web::web::get_about().await.0) })
    }

    /// 检查 GitHub Releases 的 `latest.json`（与 Web/Tauri 更新清单同一来源）。
    /// 只做检查与提示，不自动替换安装包。
    pub fn check_update(
        &self,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move {
            let current = env!("CARGO_PKG_VERSION").to_string();
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .map_err(|e| format!("检查更新失败：{e}"))?;
            let resp = client
                .get("https://github.com/oouxx/openatrading/releases/latest/download/latest.json")
                .header("User-Agent", "openatrading-desktop")
                .send()
                .await
                .map_err(|e| format!("检查更新失败：{e}"))?;
            if !resp.status().is_success() {
                return Err(format!("检查更新失败：HTTP {}", resp.status()));
            }
            let value: Value = resp
                .json()
                .await
                .map_err(|e| format!("解析更新清单失败：{e}"))?;
            let latest = value
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_start_matches('v')
                .to_string();
            if latest.is_empty() {
                return Err("更新清单缺少版本号".into());
            }
            let has_update = version_greater(&latest, &current);
            Ok(json!({
                "current": current,
                "latest": latest,
                "has_update": has_update,
                "notes": value.get("notes").and_then(Value::as_str).unwrap_or(""),
                "url": "https://github.com/oouxx/openatrading/releases/latest",
            }))
        })
    }

    // ── 配置 / 桌面服务 ───────────────────────────────────────────────────

    pub fn app_config(&self) -> Result<Value, String> {
        let cfg = openatrading_cli::cli::config::AppConfig::load()
            .map_err(|e| format!("加载配置失败: {e}"))?;
        let social = cfg
            .social
            .as_ref()
            .map(|s| {
                let mut m = serde_json::Map::new();
                if let Some(ch) = &s.notify_channel {
                    m.insert("notify_channel".into(), Value::String(ch.clone()));
                }
                m.insert("notify_on_collect".into(), Value::Bool(s.notify_on_collect));
                m.insert("notify_on_news".into(), Value::Bool(s.notify_on_news));
                if let Some(tg) = &s.telegram {
                    m.insert(
                        "telegram_bot_token".into(),
                        tg.bot_token
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    );
                    m.insert(
                        "telegram_chat_id".into(),
                        tg.chat_id.clone().map(Value::String).unwrap_or(Value::Null),
                    );
                    m.insert("telegram_streaming".into(), Value::Bool(tg.streaming));
                    m.insert("telegram_enabled".into(), Value::Bool(tg.enabled));
                }
                if let Some(dc) = &s.discord {
                    m.insert(
                        "discord_bot_token".into(),
                        dc.bot_token
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    );
                    m.insert(
                        "discord_channel_id".into(),
                        dc.channel_id
                            .clone()
                            .map(Value::String)
                            .unwrap_or(Value::Null),
                    );
                }
                Value::Object(m)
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

    pub fn set_config_value(
        &self,
        section: String,
        key: String,
        value: String,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let res = openatrading_cli::cli::config::AppConfig::set_value(&section, &key, &value)
                .map_err(|e| format!("写入配置失败: {e}"));
            let _ = tx.send(res);
        });
        async move { rx.await.unwrap_or_else(|_| Err("请求已取消".into())) }
    }

    pub fn set_config_bool(
        &self,
        section: String,
        key: String,
        value: bool,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let res = openatrading_cli::cli::config::AppConfig::set_bool(&section, &key, value)
                .map_err(|e| format!("写入配置失败: {e}"));
            let _ = tx.send(res);
        });
        async move { rx.await.unwrap_or_else(|_| Err("请求已取消".into())) }
    }

    pub fn set_desktop_service(
        self: &Arc<Self>,
        kind: &'static str,
        enabled: bool,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let (tx, rx) = oneshot::channel();
        let this = self.clone();
        self.rt.spawn(async move {
            let res = this.apply_desktop_service(kind, enabled).await;
            let _ = tx.send(res);
        });
        async move { rx.await.unwrap_or_else(|_| Err("请求已取消".into())) }
    }

    async fn apply_desktop_service(&self, kind: &str, enabled: bool) -> Result<(), String> {
        let cfg = openatrading_cli::cli::config::AppConfig::load()
            .map_err(|e| format!("加载配置失败: {e}"))?;
        let key = if kind == "mcp" {
            "mcp_server"
        } else {
            "telegram_bot"
        };
        if enabled {
            let start_res = if kind == "mcp" {
                self.start_desktop_mcp(&cfg).await
            } else {
                self.start_desktop_telegram(&cfg).await
            };
            if let Err(e) = start_res {
                return Err(e);
            }
            if let Err(e) = openatrading_cli::cli::config::AppConfig::set_bool("desktop", key, true)
            {
                if kind == "mcp" {
                    self.stop_desktop_mcp().await;
                } else {
                    self.stop_desktop_telegram().await;
                }
                return Err(format!("保存设置失败: {e}"));
            }
        } else {
            openatrading_cli::cli::config::AppConfig::set_bool("desktop", key, false)
                .map_err(|e| format!("保存设置失败: {e}"))?;
            if kind == "mcp" {
                self.stop_desktop_mcp().await;
            } else {
                self.stop_desktop_telegram().await;
            }
        }
        Ok(())
    }

    async fn start_desktop_mcp(
        &self,
        cfg: &openatrading_cli::cli::config::AppConfig,
    ) -> Result<(), String> {
        let mut running = self.services.mcp.lock().await;
        if running.is_some() {
            return Ok(());
        }
        let bind: std::net::SocketAddr = cfg
            .mcp_server
            .bind
            .parse()
            .map_err(|e| format!("MCP 监听地址无效: {e}"))?;
        std::net::TcpListener::bind(bind).map_err(|e| format!("MCP 端口 {bind} 无法监听: {e}"))?;
        let (tx, rx) = watch::channel(false);
        let registry = Arc::new(openatrading_core::llm::create_registry());
        self.rt.spawn(async move {
            if let Err(e) = openatrading_core::llm::serve_http(registry, bind, rx).await {
                eprintln!("[desktop] MCP server error: {e}");
            }
        });
        *running = Some(tx);
        Ok(())
    }

    async fn stop_desktop_mcp(&self) {
        if let Some(tx) = self.services.mcp.lock().await.take() {
            let _ = tx.send(true);
        }
    }

    async fn start_desktop_telegram(
        &self,
        cfg: &openatrading_cli::cli::config::AppConfig,
    ) -> Result<(), String> {
        let mut running = self.services.telegram.lock().await;
        if running.is_some() {
            return Ok(());
        }
        let tg = cfg
            .social
            .as_ref()
            .and_then(|s| s.telegram.as_ref())
            .filter(|t| t.enabled)
            .ok_or_else(|| "请先在「通知渠道 → Telegram」中启用并填写配置".to_string())?;
        let bot_token = tg
            .bot_token
            .clone()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| "请先填写 Telegram Bot Token".to_string())?;
        let chat_id = tg
            .chat_id
            .clone()
            .filter(|c| !c.is_empty())
            .ok_or_else(|| "请先填写 Telegram Chat ID".to_string())?;
        let bot = openatrading_core::social::TelegramBot::new(
            openatrading_core::social::TelegramBotConfig {
                bot_token,
                chat_id,
                streaming: tg.streaming,
            },
            self.state.ctx.clone(),
        );
        let (tx, rx) = watch::channel(false);
        self.rt.spawn(async move {
            if let Err(e) = bot.start_polling_with_shutdown(rx).await {
                eprintln!("[desktop] Telegram bot error: {e}");
            }
        });
        *running = Some(tx);
        Ok(())
    }

    async fn stop_desktop_telegram(&self) {
        if let Some(tx) = self.services.telegram.lock().await.take() {
            let _ = tx.send(true);
        }
    }
}

/// 持有后台行情流订阅任务，drop 时取消（切换股票 / 视图销毁时释放连接）。
pub struct SubscriptionGuard(AbortHandle);

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct ChatHandle {
    events: mpsc::UnboundedReceiver<Value>,
    commands: ChatCommands,
}

pub struct ChatCommands {
    cmd_tx: mpsc::UnboundedSender<DirectChatCmd>,
    abort: AbortHandle,
}

impl ChatHandle {
    pub fn split(self) -> (mpsc::UnboundedReceiver<Value>, ChatCommands) {
        (self.events, self.commands)
    }
}

enum DirectChatCmd {
    Prompt {
        text: String,
        images: Vec<ImageAttachment>,
        files: Vec<FileAttachment>,
    },
    Interrupt,
    Permission {
        id: String,
        approved: bool,
    },
}

impl ChatCommands {
    pub fn send_prompt(&self, text: &str) -> Result<(), String> {
        self.send_prompt_with_attachments(text, Vec::new(), Vec::new())
    }

    pub fn send_prompt_with_attachments(
        &self,
        text: &str,
        images: Vec<ImageAttachment>,
        files: Vec<FileAttachment>,
    ) -> Result<(), String> {
        self.cmd_tx
            .send(DirectChatCmd::Prompt {
                text: text.to_string(),
                images,
                files,
            })
            .map_err(|_| "与本地 agent 服务的连接已断开".to_string())
    }

    pub fn interrupt(&self) {
        let _ = self.cmd_tx.send(DirectChatCmd::Interrupt);
    }

    pub fn respond_permission(&self, id: &str, approved: bool) {
        let _ = self.cmd_tx.send(DirectChatCmd::Permission {
            id: id.to_string(),
            approved,
        });
    }
}

impl Drop for ChatCommands {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

async fn run_chat_loop(
    state: Arc<AppState>,
    session_id: String,
    event_tx: mpsc::UnboundedSender<Value>,
    tx: mpsc::Sender<String>,
    rx: &mut mpsc::Receiver<String>,
    mut cmd_rx: mpsc::UnboundedReceiver<DirectChatCmd>,
) {
    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Some(json) => {
                        if let Ok(value) = serde_json::from_str::<Value>(&json) {
                            if event_tx.send(value).is_err() {
                                break;
                            }
                        }
                    }
                    None => break,
                }
            }
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    DirectChatCmd::Prompt { text, images, files } => {
                        spawn_prompt_task(
                            state.clone(),
                            session_id.clone(),
                            tx.clone(),
                            text,
                            images,
                            files,
                        );
                    }
                    DirectChatCmd::Interrupt => {
                        state.ctx.pool.signal_abort(&session_id).await;
                    }
                    DirectChatCmd::Permission { id, approved } => {
                        eprintln!(
                            "[desktop] permission response not yet wired: session={session_id} id={id} approved={approved}"
                        );
                    }
                }
            }
        }
    }
}

fn spawn_prompt_task(
    state: Arc<AppState>,
    session_id: String,
    notice_tx: mpsc::Sender<String>,
    text: String,
    images: Vec<ImageAttachment>,
    files: Vec<FileAttachment>,
) {
    let worker_sid = session_id.clone();
    let worker = tokio::spawn(async move {
        let session_id = worker_sid;
        if let Some((cmd_name, cmd_args)) = chat::parse_session_slash_command(&text) {
            let notice =
                chat::run_session_slash_command(&state.ctx.pool, &session_id, &cmd_name, &cmd_args)
                    .await;
            emit_chat_notice(&state, &notice_tx, &session_id, notice).await;
            return;
        }

        // 桌面端直接调用：附件按桌面作用域处理（本机路径不受附件目录限制）。
        let scope = AttachmentScope::desktop(session_id.clone());
        let sid = session_id.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            let _in_flight = openatrading_web::in_flight::InFlightGuard::register_paths(
                images
                    .iter()
                    .filter_map(|image| image.path.clone())
                    .chain(files.iter().filter_map(|file| file.path.clone())),
            );
            AttachmentService::prepare_prompt(&text, &images, &files, Some(&scope))
        })
        .await;

        match prepared {
            Ok(Ok(prepared)) => {
                if let Err(e) = state
                    .ctx
                    .pool
                    .prompt_with_opts(&sid, &prepared.text, prepared.options)
                    .await
                {
                    emit_chat_notice(
                        &state,
                        &notice_tx,
                        &sid,
                        SessionEventPayload::Notice {
                            text: e,
                            is_error: true,
                        },
                    )
                    .await;
                }
            }
            Ok(Err(e)) => {
                emit_chat_notice(
                    &state,
                    &notice_tx,
                    &sid,
                    SessionEventPayload::Notice {
                        text: e.to_string(),
                        is_error: true,
                    },
                )
                .await;
            }
            Err(e) => {
                eprintln!("[desktop] attachment task failed: {e}");
                emit_chat_notice(
                    &state,
                    &notice_tx,
                    &sid,
                    SessionEventPayload::Notice {
                        text: "附件处理失败，请重试".to_string(),
                        is_error: true,
                    },
                )
                .await;
            }
        }
    });
    // 观察任务，避免 panic 被静默吞掉。
    let sid = session_id;
    tokio::spawn(async move {
        if let Err(e) = worker.await {
            eprintln!("[desktop] prompt task panicked for {sid}: {e}");
        }
    });
}

async fn emit_chat_notice(
    state: &Arc<AppState>,
    notice_tx: &mpsc::Sender<String>,
    session_id: &str,
    notice: SessionEventPayload,
) {
    let event_state = state.ctx.pool.event_state(session_id).await;
    let json = event_state.emit(TranscriptEvent::Session(notice));
    let _ = notice_tx.send(json).await;
}

fn mcp_error(err: McpConfigError) -> String {
    match err {
        McpConfigError::Exists => "已存在同名服务器".into(),
        McpConfigError::NotFound => "服务器不存在或已被删除".into(),
        McpConfigError::ProjectScoped(_) => "该服务器由项目配置定义或覆盖，请直接编辑该文件".into(),
        McpConfigError::Invalid(msg) => format!("配置不合法：{msg}"),
        McpConfigError::Config(msg) => format!("服务端处理失败：{msg}"),
    }
}

async fn bootstrap_gateway() -> Result<Arc<AppState>> {
    let db_path = openatrading_core::atrading_home().join("data.db");
    let gateway = Gateway::init(&db_path)?;
    let roles = build_roles();

    let app_config = openatrading_cli::cli::config::AppConfig::load().ok();
    let social: Arc<dyn openatrading_core::social::NotificationSender> = app_config
        .as_ref()
        .and_then(|cfg| cfg.social.as_ref())
        .map(openatrading_cli::cli::service_cmd::create_notification_sender)
        .unwrap_or_else(|| Arc::new(openatrading_core::social::NoopChannel));

    let automation_hub = openatrading_core::automation::AutomationHub::with_owner(
        gateway.automation.clone(),
        "desktop",
    );
    let mcp_config = openatrading_core::llm::McpConfigStore::from_process()?;

    let app_ctx = Arc::new(
        openatrading_core::context::AppContext::build(openatrading_core::context::ContextParams {
            memory: gateway.memory.clone(),
            trade_store: gateway.trade.clone(),
            social,
            automations: Some(automation_hub.clone()),
        })
        .await,
    );
    automation_hub.attach(app_ctx.clone());

    Ok(Arc::new(AppState {
        ctx: (*app_ctx).clone(),
        roles: Arc::new(tokio::sync::RwLock::new(roles)),
        mcp: mcp_config,
        cache: openatrading_web::cache::new_cache(),
        in_flight: openatrading_web::cache::InFlightRequests::new(),
        market_hub: openatrading_web::market_stream::MarketStreamHub::new(),
        forward_tasks: Mutex::new(HashMap::new()),
        automation: automation_hub,
        app_secret: None,
    }))
}

fn version_greater(candidate: &str, current: &str) -> bool {
    let parse = |value: &str| -> Vec<u64> {
        value
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u64>()
                    .unwrap_or(0)
            })
            .collect()
    };
    let a = parse(candidate);
    let b = parse(current);
    for index in 0..a.len().max(b.len()) {
        let x = a.get(index).copied().unwrap_or(0);
        let y = b.get(index).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}
