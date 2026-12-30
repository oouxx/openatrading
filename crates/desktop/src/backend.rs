//! 桌面 / Web 共用的后端访问层。
//!
//! 所有数据与操作都通过 gateway 的 HTTP / SSE / WebSocket API 完成：
//! native 桌面端启动内嵌的 `127.0.0.1:<随机端口>` gateway，Web 端连接同源地址。

use std::future::Future;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use openatrading_protocol::attachments::{FileAttachment, ImageAttachment};

use crate::http::{encode_segment, query, Http};

pub type StreamMsg = Result<String, String>;

/// 解析行情流的一条 SSE 消息：`{"error": ...}` 视为失败，其余返回解析后的 JSON。
pub fn parse_stream(msg: StreamMsg) -> Result<Option<Value>, String> {
    match msg {
        Ok(text) => {
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if value.get("error").is_some() {
                return Err(value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("行情流错误")
                    .to_string());
            }
            Ok(Some(value))
        }
        Err(e) => Err(e),
    }
}

/// 后台订阅任务守卫：drop 时取消。
pub struct SubscriptionGuard(Option<Box<dyn FnOnce()>>);

impl SubscriptionGuard {
    pub(crate) fn new(cancel: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(cancel)))
    }
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.take() {
            cancel();
        }
    }
}

pub struct Backend {
    http: Http,
    #[cfg(not(target_family = "wasm"))]
    state: Arc<openatrading_web::AppState>,
    #[cfg(not(target_family = "wasm"))]
    rt: tokio::runtime::Handle,
    #[cfg(not(target_family = "wasm"))]
    services: DesktopServices,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
struct DesktopServices {
    mcp: tokio::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>,
    telegram: tokio::sync::Mutex<Option<tokio::sync::watch::Sender<bool>>>,
}

pub struct ChatHandle {
    events: mpsc::UnboundedReceiver<Value>,
    commands: ChatCommands,
}

pub struct ChatCommands {
    cmd_tx: mpsc::UnboundedSender<DirectChatCmd>,
    _guard: SubscriptionGuard,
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

impl ChatHandle {
    pub fn split(self) -> (mpsc::UnboundedReceiver<Value>, ChatCommands) {
        (self.events, self.commands)
    }
}

impl ChatCommands {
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

fn chat_command_json(cmd: &DirectChatCmd) -> String {
    let value = match cmd {
        DirectChatCmd::Prompt {
            text,
            images,
            files,
        } => json!({
            "type": "prompt",
            "text": text,
            "images": images,
            "files": files,
        }),
        DirectChatCmd::Interrupt => json!({"type": "interrupt"}),
        DirectChatCmd::Permission { id, approved } => json!({
            "type": "permission_response",
            "id": id,
            "approved": approved,
        }),
    };
    value.to_string()
}

impl Backend {
    /// Native：启动专属 Tokio runtime 与内嵌本地 gateway。
    #[cfg(not(target_family = "wasm"))]
    pub fn start() -> anyhow::Result<(Arc<Backend>, tokio::runtime::Runtime)> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?;
        let rt = runtime.handle().clone();

        let gateway = runtime.block_on(async { crate::server::start_local_gateway().await })?;
        let backend = Arc::new(Backend {
            http: Http::new(gateway.base_url),
            state: gateway.state,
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
        if let Ok(cfg) = openatrading_core::config::AppConfig::load() {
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

    /// WASM：连接同源 gateway。
    #[cfg(target_family = "wasm")]
    #[must_use]
    pub fn new() -> Self {
        Self {
            http: Http::new(String::new()),
        }
    }

    #[cfg(target_family = "wasm")]
    #[must_use]
    pub fn for_origin(origin: impl Into<String>) -> Self {
        Self {
            http: Http::new(origin.into()),
        }
    }

    fn get(&self, path: String) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let http = self.http.clone();
        #[cfg(not(target_family = "wasm"))]
        {
            self.run_future(async move { http.get_json(&path).await })
        }
        #[cfg(target_family = "wasm")]
        {
            async move { http.get_json(&path).await }
        }
    }

    fn send(
        &self,
        method: &'static str,
        path: String,
        body: Option<Value>,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let http = self.http.clone();
        #[cfg(not(target_family = "wasm"))]
        {
            self.run_future(async move { http.send_json(method, &path, body).await })
        }
        #[cfg(target_family = "wasm")]
        {
            async move { http.send_json(method, &path, body).await }
        }
    }

    // ── 会话 / 对话 ───────────────────────────────────────────────────────

    pub fn list_sessions(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/ai/sessions".into())
    }

    pub fn list_commands(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/ai/commands".into())
    }

    pub fn session_messages(
        &self,
        session_id: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/ai/sessions/{}/messages",
            encode_segment(&session_id)
        ))
    }

    pub fn delete_session(
        &self,
        session_id: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "DELETE",
            format!("/api/ai/sessions/{}", encode_segment(&session_id)),
            None,
        )
    }

    pub fn connect_chat(&self, session_id: String) -> ChatHandle {
        let path = format!("/api/ai/sessions/ws?id={}", encode_segment(&session_id));
        let url = self.http.ws_url(&path);
        let (event_tx, event_rx) = mpsc::unbounded_channel::<Value>();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<DirectChatCmd>();
        let guard = self.spawn_ws_client(url, event_tx, cmd_rx);
        ChatHandle {
            events: event_rx,
            commands: ChatCommands {
                cmd_tx,
                _guard: guard,
            },
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn spawn_ws_client(
        &self,
        url: String,
        event_tx: mpsc::UnboundedSender<Value>,
        mut cmd_rx: mpsc::UnboundedReceiver<DirectChatCmd>,
    ) -> SubscriptionGuard {
        use futures::{SinkExt as _, StreamExt as _};
        use tokio_tungstenite::tungstenite::Message;

        let task = self.rt.spawn(async move {
            let (stream, _) = match tokio_tungstenite::connect_async(&url).await {
                Ok(value) => value,
                Err(_) => return,
            };
            let (mut sink, mut stream) = stream.split();
            loop {
                tokio::select! {
                    message = stream.next() => {
                        match message {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                                    if event_tx.send(value).is_err() {
                                        break;
                                    }
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => break,
                            Some(Err(_)) => break,
                            _ => {}
                        }
                    }
                    command = cmd_rx.recv() => {
                        let Some(command) = command else { break };
                        let text = chat_command_json(&command);
                        if sink.send(Message::Text(text)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let handle = task.abort_handle();
        SubscriptionGuard::new(move || handle.abort())
    }

    #[cfg(target_family = "wasm")]
    fn spawn_ws_client(
        &self,
        url: String,
        event_tx: mpsc::UnboundedSender<Value>,
        mut cmd_rx: mpsc::UnboundedReceiver<DirectChatCmd>,
    ) -> SubscriptionGuard {
        use futures::FutureExt as _;
        use std::cell::RefCell;
        use std::rc::Rc;
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast as _;

        let (abort_tx, abort_rx) = futures::channel::oneshot::channel::<()>();
        wasm_bindgen_futures::spawn_local(async move {
            let Ok(ws) = web_sys::WebSocket::new(&url) else {
                return;
            };
            let event_tx = Rc::new(RefCell::new(Some(event_tx)));
            let (open_tx, open_rx) = futures::channel::oneshot::channel::<()>();
            let open_tx = Rc::new(RefCell::new(Some(open_tx)));
            let onopen = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                if let Some(tx) = open_tx.borrow_mut().take() {
                    let _ = tx.send(());
                }
            });
            ws.set_onopen(Some(onopen.as_ref().unchecked_ref()));

            let (close_tx, close_rx) = futures::channel::oneshot::channel::<()>();
            let close_tx = Rc::new(RefCell::new(Some(close_tx)));
            let event_tx_for_msg = Rc::clone(&event_tx);
            let onmessage = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
                move |event: web_sys::MessageEvent| {
                    let Some(text) = event.data().as_string() else {
                        return;
                    };
                    let Ok(value) = serde_json::from_str::<Value>(&text) else {
                        return;
                    };
                    if let Some(tx) = event_tx_for_msg.borrow().as_ref() {
                        let _ = tx.send(value);
                    }
                },
            );
            ws.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));

            let event_tx_for_close = Rc::clone(&event_tx);
            let onclose = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                event_tx_for_close.borrow_mut().take();
                if let Some(tx) = close_tx.borrow_mut().take() {
                    let _ = tx.send(());
                }
            });
            ws.set_onclose(Some(onclose.as_ref().unchecked_ref()));

            let abort_rx = abort_rx.fuse();
            futures::pin_mut!(abort_rx);
            futures::pin_mut!(open_rx);
            let opened = futures::future::select(open_rx, abort_rx.as_mut()).await;
            if !matches!(opened, futures::future::Either::Left((Ok(()), _))) {
                let _ = ws.close();
                return;
            }
            let close_rx = close_rx.fuse();
            futures::pin_mut!(close_rx);
            let abort_rx = abort_rx.fuse();
            futures::pin_mut!(abort_rx);
            loop {
                futures::select! {
                    _ = abort_rx.as_mut() => {
                        let _ = ws.close();
                        break;
                    }
                    _ = close_rx.as_mut() => break,
                    command = cmd_rx.recv().fuse() => {
                        let Some(command) = command else {
                            let _ = ws.close();
                            break;
                        };
                        let text = chat_command_json(&command);
                        if ws.send_with_str(&text).is_err() {
                            break;
                        }
                    }
                }
            }
            ws.set_onopen(None);
            ws.set_onmessage(None);
            ws.set_onclose(None);
            drop(onopen);
            drop(onmessage);
            drop(onclose);
        });
        SubscriptionGuard::new(move || {
            let _ = abort_tx.send(());
        })
    }

    // ── 自选 / 个股 ───────────────────────────────────────────────────────

    pub fn watchlist(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/watchlist".into())
    }

    pub fn add_watchlist(
        &self,
        code: String,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            "/api/watchlist".into(),
            Some(json!({"code": code, "name": name})),
        )
    }

    pub fn delete_watchlist(
        &self,
        code: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "DELETE",
            format!("/api/watchlist/{}", encode_segment(&code)),
            None,
        )
    }

    pub fn search_stocks(
        &self,
        query_text: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/search-stocks?{}",
            query(&[("q", query_text)])
        ))
    }

    pub fn realtime(
        &self,
        symbol: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!("/api/realtime/{}", encode_segment(&symbol)))
    }

    pub fn order_book(
        &self,
        symbol: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!("/api/order-book/{}", encode_segment(&symbol)))
    }

    pub fn plates_by_stock(
        &self,
        symbol: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/plates-by-any-stock/{}",
            encode_segment(&symbol)
        ))
    }

    pub fn plate_detail(
        &self,
        plate_code: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/plate-details/{}",
            encode_segment(&plate_code)
        ))
    }

    pub fn stock_fund_flow_detail(
        &self,
        symbol: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!("/api/fund-flow/stocks/{}", encode_segment(&symbol)))
    }

    // ── 行情视图 ──────────────────────────────────────────────────────────

    pub fn overview(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/overview".into())
    }

    pub fn limit_up(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/limit-up".into())
    }

    pub fn yesterday_limit_up(
        &self,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/yesterday-limit-up".into())
    }

    pub fn super_stock(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/super-stock".into())
    }

    pub fn plate_rankings(
        &self,
        rank_type: u8,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/plate-rankings?{}",
            query(&[("type", rank_type.to_string())])
        ))
    }

    pub fn board_fund_flow(
        &self,
        kind: String,
        order: String,
        limit: usize,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/fund-flow/boards?{}",
            query(&[
                ("type", kind),
                ("order", order),
                ("limit", limit.to_string())
            ])
        ))
    }

    pub fn stock_rankings(
        &self,
        order: String,
        market: String,
        exclude_st: bool,
        offset: usize,
        limit: usize,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/stock-rankings?{}",
            query(&[
                ("order", order),
                ("market", market),
                ("excludeSt", exclude_st.to_string()),
                ("offset", offset.to_string()),
                ("limit", limit.to_string()),
            ])
        ))
    }

    pub fn stock_fund_flow(
        &self,
        order: String,
        limit: usize,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/fund-flow/stocks?{}",
            query(&[("order", order), ("limit", limit.to_string())])
        ))
    }

    pub fn dragon_tiger_detail_for(
        &self,
        date: Option<String>,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let query_string = date.map_or_else(String::new, |date| query(&[("date", date)]));
        let path = if query_string.is_empty() {
            "/api/dragon-tiger/detail".to_string()
        } else {
            format!("/api/dragon-tiger/detail?{query_string}")
        };
        self.get(path)
    }

    pub fn dragon_tiger_stock_seat(
        &self,
        code: String,
        date: String,
        flag: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/dragon-tiger/stock-seat?{}",
            query(&[("code", code), ("date", date), ("flag", flag)])
        ))
    }

    pub fn dapan_abnormal(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/dapan-abnormal".into())
    }

    pub fn sentiment_history(
        &self,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/sentiment-history".into())
    }

    pub fn telegraph(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/telegraph?count=20".into())
    }

    pub fn telegraph_page(
        &self,
        last_time: i64,
        count: u32,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/telegraph?{}",
            query(&[
                ("last_time", last_time.to_string()),
                ("count", count.to_string()),
            ])
        ))
    }

    pub fn replay_days(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/replay/days?limit=30".into())
    }

    pub fn replay_day(
        &self,
        date: Option<String>,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let path = date.map_or_else(
            || "/api/replay/day".to_string(),
            |date| format!("/api/replay/day?{}", query(&[("date", date)])),
        );
        self.get(path)
    }

    pub fn refresh_replay_day(
        &self,
        date: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            format!("/api/replay/refresh?{}", query(&[("date", date)])),
            None,
        )
    }

    // ── 行情流（SSE）─────────────────────────────────────────────────────

    pub fn subscribe_realtime(
        &self,
        symbols: Vec<String>,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        let path = format!(
            "/api/realtime/stream?{}",
            query(&[("symbols", symbols.join(","))])
        );
        self.subscribe_sse(path)
    }

    pub fn subscribe_order_book(
        &self,
        symbols: Vec<String>,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        let path = format!(
            "/api/order-book/stream?{}",
            query(&[("symbols", symbols.join(","))])
        );
        self.subscribe_sse(path)
    }

    pub fn subscribe_kline(
        &self,
        symbol: String,
        period: String,
        count: u32,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        let path = format!(
            "/api/kline/stream?{}",
            query(&[
                ("symbols", symbol),
                ("period", period),
                ("count", count.to_string()),
            ])
        );
        self.subscribe_sse(path)
    }

    #[cfg(not(target_family = "wasm"))]
    fn subscribe_sse(
        &self,
        path: String,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        let (tx, rx) = mpsc::unbounded_channel();
        let http = self.http.clone();
        let task = self.rt.spawn(async move {
            http.stream_sse(&path, tx).await;
        });
        let handle = task.abort_handle();
        (rx, SubscriptionGuard::new(move || handle.abort()))
    }

    #[cfg(target_family = "wasm")]
    fn subscribe_sse(
        &self,
        path: String,
    ) -> (mpsc::UnboundedReceiver<StreamMsg>, SubscriptionGuard) {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast as _;

        let (tx, rx) = mpsc::unbounded_channel();
        let url = self.http.url(&path);
        let source = match web_sys::EventSource::new(&url) {
            Ok(source) => source,
            Err(error) => {
                let _ = tx.send(Err(format!("行情流连接失败: {error:?}")));
                return (rx, SubscriptionGuard::new(|| {}));
            }
        };
        let tx_clone = tx.clone();
        let onmessage = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
            move |event: web_sys::MessageEvent| {
                if let Some(data) = event.data().as_string() {
                    let _ = tx_clone.send(Ok(data));
                }
            },
        );
        source.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        let guard = SubscriptionGuard::new(move || {
            source.set_onmessage(None);
            source.close();
            drop(onmessage);
        });
        (rx, guard)
    }

    // ── 模拟盘 ────────────────────────────────────────────────────────────

    pub fn roles(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/roles".into())
    }

    pub fn create_role(
        &self,
        name: String,
        display_name: String,
        initial_capital: Option<f64>,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            "/api/roles".into(),
            Some(json!({
                "name": name,
                "display_name": display_name,
                "initial_capital": initial_capital,
            })),
        )
    }

    pub fn delete_role(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "DELETE",
            format!("/api/roles/{}", encode_segment(&name)),
            None,
        )
    }

    pub fn reset_role(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            format!("/api/roles/{}/reset", encode_segment(&name)),
            None,
        )
    }

    pub fn role_account(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!("/api/roles/{}/account", encode_segment(&name)))
    }

    pub fn role_positions(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!("/api/roles/{}/positions", encode_segment(&name)))
    }

    pub fn role_trades(
        &self,
        name: String,
        limit: u32,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/roles/{}/trades?{}",
            encode_segment(&name),
            query(&[("limit", limit.to_string())])
        ))
    }

    pub fn role_history(
        &self,
        name: String,
        limit: u32,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get(format!(
            "/api/roles/{}/history?{}",
            encode_segment(&name),
            query(&[("limit", limit.to_string())])
        ))
    }

    pub fn role_pnl_calendar(
        &self,
        name: String,
        from: Option<String>,
        to: Option<String>,
        granularity: Option<String>,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(from) = from.filter(|v| !v.is_empty()) {
            params.push(("from", from));
        }
        if let Some(to) = to.filter(|v| !v.is_empty()) {
            params.push(("to", to));
        }
        if let Some(granularity) = granularity.filter(|v| !v.is_empty()) {
            params.push(("granularity", granularity));
        }
        let suffix = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", query(&params))
        };
        self.get(format!(
            "/api/roles/{}/pnl-calendar{suffix}",
            encode_segment(&name)
        ))
    }

    pub fn place_order(
        &self,
        name: String,
        payload: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            format!("/api/roles/{}/orders", encode_segment(&name)),
            Some(payload),
        )
    }

    // ── 设置：Agent ───────────────────────────────────────────────────────

    pub fn agent_settings(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/agent/settings".into())
    }

    pub fn agent_models(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/agent/models".into())
    }

    pub fn agent_auth(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/agent/auth".into())
    }

    pub fn update_agent_settings(
        &self,
        provider: Option<String>,
        model: Option<String>,
        thinking_level: Option<String>,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let mut body = serde_json::Map::new();
        if let Some(provider) = provider {
            body.insert("defaultProvider".into(), Value::String(provider));
        }
        if let Some(model) = model {
            body.insert("defaultModel".into(), Value::String(model));
        }
        if let Some(level) = thinking_level {
            body.insert("thinkingLevel".into(), Value::String(level));
        }
        self.send(
            "POST",
            "/api/agent/settings".into(),
            Some(Value::Object(body)),
        )
    }

    pub fn set_api_key(
        &self,
        provider: String,
        key: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            "/api/agent/auth".into(),
            Some(json!({"provider": provider, "key": key})),
        )
    }

    pub fn delete_api_key(
        &self,
        provider: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "DELETE",
            format!("/api/agent/auth/{}", encode_segment(&provider)),
            None,
        )
    }

    // ── 设置：技能 / 扩展 / MCP / 缓存 / 关于 ────────────────────────────

    pub fn skills(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/skills".into())
    }

    pub fn save_skill(
        &self,
        name: String,
        description: String,
        content: String,
        disable_model_invocation: bool,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            "/api/skills".into(),
            Some(json!({
                "name": name,
                "description": description,
                "content": content,
                "disable-model-invocation": disable_model_invocation,
            })),
        )
    }

    pub fn delete_skill(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "DELETE",
            format!("/api/skills/{}", encode_segment(&name)),
            None,
        )
    }

    pub fn extensions(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/extensions".into())
    }

    pub fn update_extension(
        &self,
        id: String,
        enabled: bool,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "PUT",
            format!("/api/extensions/{}", encode_segment(&id)),
            Some(json!({"enabled": enabled})),
        )
    }

    pub fn update_extension_setting(
        &self,
        id: String,
        key: String,
        value: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "PUT",
            format!("/api/extensions/{}/settings", encode_segment(&id)),
            Some(json!({"key": key, "value": value})),
        )
    }

    pub fn mcp_servers(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/mcp/servers".into())
    }

    pub fn add_mcp_server(
        &self,
        payload: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send("POST", "/api/mcp/servers".into(), Some(payload))
    }

    pub fn update_mcp_server(
        &self,
        name: String,
        payload: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "PUT",
            format!("/api/mcp/servers/{}", encode_segment(&name)),
            Some(payload),
        )
    }

    pub fn delete_mcp_server(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "DELETE",
            format!("/api/mcp/servers/{}", encode_segment(&name)),
            None,
        )
    }

    pub fn toggle_mcp_server(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "GET",
            format!("/api/mcp/servers/{}/toggle", encode_segment(&name)),
            None,
        )
    }

    pub fn test_mcp_server(
        &self,
        name: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            format!("/api/mcp/servers/{}/test", encode_segment(&name)),
            None,
        )
    }

    pub fn cache_stats(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/cache/stats".into())
    }

    pub fn clear_cache(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send("POST", "/api/cache/clear".into(), None)
    }

    pub fn about(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/about".into())
    }

    // ── 配置 / 桌面服务 / 更新 ────────────────────────────────────────────

    pub fn app_config(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.get("/api/config".into())
    }

    pub fn set_config_value(
        &self,
        section: String,
        key: String,
        value: String,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            "/api/config/value".into(),
            Some(json!({"section": section, "key": key, "value": value})),
        )
    }

    pub fn set_config_bool(
        &self,
        section: String,
        key: String,
        value: bool,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.send(
            "POST",
            "/api/config/bool".into(),
            Some(json!({"section": section, "key": key, "value": value})),
        )
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn check_update(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        self.run_future(async move { crate::updater::check_for_update().await })
    }

    #[cfg(target_family = "wasm")]
    pub fn check_update(&self) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        async move {
            Ok(json!({
                "current": env!("CARGO_PKG_VERSION"),
                "latest": env!("CARGO_PKG_VERSION"),
                "has_update": false,
                "can_install": false,
                "notes": "Web 版不支持应用内更新，请重新部署最新版本。",
                "url": crate::update_store::RELEASES_PAGE,
            }))
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn download_and_install_update(
        &self,
        version: String,
        url: String,
    ) -> mpsc::UnboundedReceiver<crate::updater::UpdateEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.rt.spawn(async move {
            crate::updater::download_and_install(version, url, tx).await;
        });
        rx
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn set_desktop_service(
        self: &Arc<Self>,
        kind: &'static str,
        enabled: bool,
    ) -> impl Future<Output = Result<(), String>> + Send + 'static {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let this = self.clone();
        self.rt.spawn(async move {
            let result = this.apply_desktop_service(kind, enabled).await;
            let _ = tx.send(result);
        });
        async move { rx.await.unwrap_or_else(|_| Err("请求已取消".into())) }
    }

    #[cfg(target_family = "wasm")]
    pub fn set_desktop_service(
        self: &Arc<Self>,
        _kind: &'static str,
        _enabled: bool,
    ) -> impl Future<Output = Result<(), String>> + Send + 'static {
        async move { Err("Web 版不支持桌面服务开关".to_string()) }
    }

    #[cfg(not(target_family = "wasm"))]
    fn run_future<Fut>(
        &self,
        fut: Fut,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static
    where
        Fut: Future<Output = Result<Value, String>> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let result = fut.await;
            let _ = tx.send(result);
        });
        async move { rx.await.unwrap_or_else(|_| Err("请求已取消".to_string())) }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Backend {
    async fn apply_desktop_service(&self, kind: &str, enabled: bool) -> Result<(), String> {
        let cfg = openatrading_core::config::AppConfig::load()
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
            start_res?;
            if let Err(e) = openatrading_core::config::AppConfig::set_bool("desktop", key, true) {
                if kind == "mcp" {
                    self.stop_desktop_mcp().await;
                } else {
                    self.stop_desktop_telegram().await;
                }
                return Err(format!("保存设置失败: {e}"));
            }
        } else {
            openatrading_core::config::AppConfig::set_bool("desktop", key, false)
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
        cfg: &openatrading_core::config::AppConfig,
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
        let (tx, rx) = tokio::sync::watch::channel(false);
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
        cfg: &openatrading_core::config::AppConfig,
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
        let (tx, rx) = tokio::sync::watch::channel(false);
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

#[cfg(target_family = "wasm")]
impl Default for Backend {
    fn default() -> Self {
        Self::new()
    }
}
