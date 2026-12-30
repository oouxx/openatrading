//! 桌面端内嵌的本地 HTTP gateway：只需绑定 127.0.0.1 随机端口，UI 通过 HTTP 访问它。

use std::sync::Arc;

use anyhow::Result;
use openatrading_web::gateway::Gateway;
use openatrading_web::AppState;

pub struct LocalGateway {
    pub base_url: String,
    pub state: Arc<AppState>,
}

pub async fn start_local_gateway() -> Result<LocalGateway> {
    let db_path = openatrading_core::atrading_home().join("data.db");
    let gateway = Gateway::init(&db_path)?;

    let app_config = openatrading_cli::cli::config::AppConfig::load().ok();
    let roles = app_config
        .as_ref()
        .map(openatrading_cli::cli::service_cmd::build_roles)
        .unwrap_or_default();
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

    let state = Arc::new(AppState {
        ctx: (*app_ctx).clone(),
        roles: Arc::new(tokio::sync::RwLock::new(roles)),
        mcp: mcp_config,
        cache: openatrading_web::cache::new_cache(),
        in_flight: openatrading_web::cache::InFlightRequests::new(),
        market_hub: openatrading_web::market_stream::MarketStreamHub::new(),
        automation: automation_hub,
        app_secret: None,
    });

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let router = openatrading_web::build_router(state.clone());
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("[desktop] 本地 gateway 退出: {error}");
        }
    });

    Ok(LocalGateway {
        base_url: format!("http://{addr}"),
        state,
    })
}
