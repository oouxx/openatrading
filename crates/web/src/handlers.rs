//! Tauri-compatible handler wrappers.
//!
//! Each function takes `&Arc<AppState>` and returns `Result<serde_json::Value, String>`,
//! making them callable from both axum route handlers and Tauri IPC commands.
//! The axum handlers in `handlers.rs` and `chat.rs` are thin wrappers around these.

use std::sync::Arc;

use axum::http::StatusCode;
use openatrading_core::api::eastmoney::{
    FundFlowBoardKind, FundFlowOrder, StockMarketFilter, StockRankingOrder, StockRankingPage,
    StockRankingRequest,
};
use openatrading_core::api::xuangubao::{
    PlateLeaderStocks, PlateRankType, RealtimeQuote, StockLabel, StockMetrics,
};
use serde::Serialize;

use crate::cache::{self, CachePolicy};
use crate::AppState;

const PLATE_RANKING_LIMIT: usize = 10;
const PLATE_DETAIL_QUOTE_BATCH_SIZE: usize = 200;
const PLATE_DETAIL_STOCK_DATA_BATCH_SIZE: usize = 200;
const PLATE_DETAIL_STOCK_LABEL_BATCH_SIZE: usize = 200;
const STOCK_RANKING_MAX_LIMIT: usize = 500;
const FUND_FLOW_MAX_LIMIT: usize = 100;
const FUND_FLOW_HISTORY_DAYS: usize = 20;

async fn fetch_stock_rankings_with_fallback<Primary, Fallback>(
    primary: Primary,
    fallback: Fallback,
) -> Result<StockRankingPage, (anyhow::Error, anyhow::Error)>
where
    Primary: std::future::Future<Output = anyhow::Result<StockRankingPage>>,
    Fallback: std::future::Future<Output = anyhow::Result<StockRankingPage>>,
{
    match primary.await {
        Ok(page) => Ok(page),
        Err(primary_error) => {
            openatrading_core::log::warn!("新浪个股排行失败，回退东方财富: {primary_error}");
            match fallback.await {
                Ok(page) => Ok(page),
                Err(fallback_error) => Err((primary_error, fallback_error)),
            }
        }
    }
}

fn annotate_stock_ranking_freshness(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(object) = value.as_object_mut() {
        if !object.contains_key("stale") {
            object.insert("stale".to_string(), serde_json::Value::Bool(false));
        }
        if !object.contains_key("generated_at") {
            object.insert(
                "generated_at".to_string(),
                serde_json::Value::from(openatrading_core::utils::time::beijing_now().timestamp()),
            );
        }
    }
    value
}

#[derive(Debug, Serialize)]
struct PlateRankingsResponse {
    generated_at: i64,
    gainers: Vec<PlateRankItem>,
    losers: Vec<PlateRankItem>,
}

#[derive(Debug, Clone, Serialize)]
struct PlateRankItem {
    plate_id: i64,
    plate_name: String,
    pcp: f64,
    fund_flow: Option<f64>,
    rise_count: u32,
    fall_count: u32,
    stay_count: u32,
    limit_up_count: u32,
    core_avg_pcp_rank: Option<i32>,
    core_avg_pcp_rank_change: Option<i32>,
    top_n_stocks: PlateLeaderStocks,
    bottom_n_stocks: PlateLeaderStocks,
}

fn build_plate_rankings(
    plates: Vec<PlateRankItem>,
    limit: usize,
    generated_at: i64,
) -> PlateRankingsResponse {
    let mut seen = std::collections::HashSet::with_capacity(plates.len());
    let mut unique: Vec<PlateRankItem> = plates
        .into_iter()
        .filter(|plate| seen.insert(plate.plate_id))
        .collect();
    unique.sort_by(|left, right| {
        right
            .pcp
            .total_cmp(&left.pcp)
            .then_with(|| left.plate_id.cmp(&right.plate_id))
    });

    let gainers = unique
        .iter()
        .filter(|plate| plate.pcp > 0.0)
        .take(limit)
        .cloned()
        .collect();
    let mut losers: Vec<PlateRankItem> = unique
        .iter()
        .filter(|plate| plate.pcp < 0.0)
        .cloned()
        .collect();
    losers.sort_by(|left, right| {
        left.pcp
            .total_cmp(&right.pcp)
            .then_with(|| left.plate_id.cmp(&right.plate_id))
    });
    losers.truncate(limit);

    PlateRankingsResponse {
        generated_at,
        gainers,
        losers,
    }
}

fn ensure_positive_plate_id(plate_id: i64) -> Result<(), String> {
    if plate_id <= 0 {
        return Err("板块 ID 必须大于 0".to_string());
    }
    Ok(())
}

fn ensure_stock_ranking_limit(limit: usize) -> Result<(), String> {
    if !(1..=STOCK_RANKING_MAX_LIMIT).contains(&limit) {
        return Err(format!(
            "个股排行数量必须在 1 到 {STOCK_RANKING_MAX_LIMIT} 之间"
        ));
    }
    Ok(())
}

fn merge_realtime_quote(
    stock: &mut serde_json::Value,
    quote: &RealtimeQuote,
) -> Result<(), String> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(quote).map_err(|error| format!("成分股行情序列化失败: {error}"))?
    else {
        return Err("成分股行情不是对象".to_string());
    };
    let stock = stock
        .as_object_mut()
        .ok_or_else(|| "成分股数据不是对象".to_string())?;
    stock.extend(fields);
    Ok(())
}

fn merge_limit_up_fields(
    stock: &mut serde_json::Value,
    metrics: &StockMetrics,
) -> Result<(), String> {
    let stock = stock
        .as_object_mut()
        .ok_or_else(|| "成分股数据不是对象".to_string())?;
    stock.insert(
        "limit_up_days".to_string(),
        serde_json::json!(metrics.limit_up_days),
    );
    stock.insert(
        "last_limit_up".to_string(),
        serde_json::json!(metrics.last_limit_up),
    );
    stock.insert(
        "limit_status".to_string(),
        serde_json::json!(metrics.limit_status),
    );
    stock.insert(
        "nearly_new_acc_pcp".to_string(),
        serde_json::json!(metrics.nearly_new_acc_pcp),
    );
    Ok(())
}

fn merge_stock_labels(stock: &mut serde_json::Value, labels: &[StockLabel]) -> Result<(), String> {
    let stock = stock
        .as_object_mut()
        .ok_or_else(|| "成分股数据不是对象".to_string())?;
    stock.insert(
        "labels".to_string(),
        serde_json::to_value(labels).map_err(|error| format!("股票标签序列化失败: {error}"))?,
    );
    Ok(())
}

async fn enrich_plate_detail_with_quotes(
    state: &Arc<AppState>,
    detail: openatrading_core::api::xuangubao::PlateDetail,
) -> Result<serde_json::Value, String> {
    let symbols: Vec<String> = detail
        .stocks
        .iter()
        .map(|stock| stock.symbol.clone())
        .collect();
    let mut quotes = std::collections::HashMap::with_capacity(symbols.len());
    for chunk in symbols.chunks(PLATE_DETAIL_QUOTE_BATCH_SIZE) {
        let batch = state
            .ctx
            .api
            .xuangubao
            .fetch_realtime_batch(chunk)
            .await
            .map_err(|error| format!("成分股行情获取失败: {error}"))?;
        quotes.extend(batch);
    }
    let mut stock_metrics = std::collections::HashMap::with_capacity(symbols.len());
    for chunk in symbols.chunks(PLATE_DETAIL_STOCK_DATA_BATCH_SIZE) {
        let symbol_refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
        let batch = state
            .ctx
            .api
            .xuangubao
            .fetch_stock_data(&symbol_refs)
            .await
            .map_err(|error| format!("成分股涨停数据获取失败: {error}"))?;
        stock_metrics.extend(batch);
    }
    let mut stock_labels = std::collections::HashMap::with_capacity(symbols.len());
    for chunk in symbols.chunks(PLATE_DETAIL_STOCK_LABEL_BATCH_SIZE) {
        let symbol_refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
        let batch = state
            .ctx
            .api
            .xuangubao
            .fetch_stock_labels(&symbol_refs)
            .await
            .map_err(|error| format!("成分股标签获取失败: {error}"))?;
        stock_labels.extend(batch);
    }
    let chain_names: std::collections::HashMap<i64, String> = detail
        .industrial_chains
        .iter()
        .map(|chain| (chain.id, chain.name.clone()))
        .collect();

    let mut value =
        serde_json::to_value(detail).map_err(|error| format!("板块详情序列化失败: {error}"))?;
    if let Some(stocks) = value
        .get_mut("stocks")
        .and_then(serde_json::Value::as_array_mut)
    {
        for stock in stocks {
            let Some(symbol) = stock
                .get("symbol")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            if let Some(quote) = quotes.get(&symbol) {
                merge_realtime_quote(stock, quote)?;
            }
            if let Some(metrics) = stock_metrics.get(&symbol) {
                merge_limit_up_fields(stock, metrics)?;
            }
            if let Some(labels) = stock_labels.get(&symbol) {
                merge_stock_labels(stock, labels)?;
            }
            if let Some(chain_id) = stock
                .get("industrial_chain_id")
                .and_then(serde_json::Value::as_i64)
            {
                if let Some(chain_name) = chain_names.get(&chain_id) {
                    stock["industrial_chain_name"] = serde_json::Value::String(chain_name.clone());
                }
            }
        }
    }
    Ok(value)
}

// ── Cache helper ──────────────────────────────────────────────────────────

/// Tauri-compatible version of `cache::get_or_fetch_json` that returns
/// `Result<serde_json::Value, String>` instead of `Result<Json<...>, StatusCode>`.
async fn get_or_fetch_json_tauri<F, Fut, T>(
    cache: &crate::cache::AppCache,
    key: &str,
    policy: CachePolicy,
    fetch: F,
) -> Result<serde_json::Value, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
    T: serde::Serialize,
{
    if let Some(cached) = cache::get(cache, key) {
        return Ok(serde_json::from_str(&cached).unwrap_or_default());
    }

    // 失败退避窗口内不再回源：上游挂着的时候，前端的定时轮询不应该每个请求
    // 都去撞一次超时（板块排行、概览这些接口的上游超时是 10~20 秒）。
    if cache::upstream_backoff_active(cache, key) {
        return Err(format!("上游暂不可用，{key} 正在退避重试"));
    }

    let value = fetch().await.map_err(|error| {
        cache::record_failure(cache, key);
        // 上层会把错误折成 HTTP 500（空 body），这里留下原因，便于排查上游异常。
        tracing::error!("[cache] {key} 拉取失败: {error}");
        error
    })?;
    let json_string = serde_json::to_string(&value).unwrap_or_default();
    let json_value: serde_json::Value = serde_json::from_str(&json_string).unwrap_or_default();
    cache::set(cache, key, &json_string, policy);
    Ok(json_value)
}

// ── Market data handlers ─────────────────────────────────────────────────

/// GET /api/overview — market overview + risk level + decision summary
pub async fn get_overview_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "overview",
        CachePolicy::overview(),
        || async {
            let client = XuanguBaoClient::new();
            let overview = client
                .fetch_market_overview()
                .await
                .map_err(|e| format!("overview error: {e}"))?;

            let ratio = f64::from(overview.rise_count) / f64::from(overview.fall_count.max(1));
            let risk_level = if ratio < 0.8 && overview.bomb_rate > 0.3 {
                "高"
            } else if ratio < 1.2 || overview.bomb_rate > 0.2 {
                "中"
            } else {
                "低"
            };

            let decision_summary = format!(
                "风险等级：{}；上涨{}家，下跌{}家，涨停{}只，跌停{}只",
                risk_level,
                overview.rise_count,
                overview.fall_count,
                overview.limit_up_count,
                overview.limit_down_count,
            );

            let resp = crate::web::OverviewResponse {
                date: openatrading_core::utils::time::beijing_now()
                    .format("%Y-%m-%d %H:%M")
                    .to_string(),
                rise_count: overview.rise_count,
                fall_count: overview.fall_count,
                limit_up_count: overview.limit_up_count,
                limit_down_count: overview.limit_down_count,
                bomb_rate: overview.bomb_rate,
                risk_level: risk_level.to_string(),
                decision_summary,
                market_temperature: overview.market_temperature,
                yesterday_limit_up_avg_pcp: overview.yesterday_limit_up_avg_pcp,
            };

            Ok(resp)
        },
    )
    .await
}

/// GET /api/limit-up
pub async fn get_limit_up_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "limit_up",
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client.fetch_limit_up().await.map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/limit-down
pub async fn get_limit_down_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "limit_down",
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client.fetch_limit_down().await.map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/super-stock
pub async fn get_super_stock_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "super_stock",
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .fetch_super_stock()
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/yesterday-limit-up
pub async fn get_yesterday_limit_up_data(
    state: &Arc<AppState>,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "yesterday_limit_up",
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .fetch_yesterday_limit_up()
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/index-quotes
pub async fn get_index_quotes_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "index_quotes",
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .fetch_market_real(&["000001.SS", "399001.SZ", "399006.SZ"])
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/dapan-abnormal
pub async fn get_dapan_abnormal_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    get_or_fetch_json_tauri(
        &state.cache,
        "dapan_abnormal",
        CachePolicy::realtime(),
        || async {
            let data = state
                .ctx
                .api
                .xuangubao
                .fetch_dapan_abnormal()
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/telegraph
pub async fn get_telegraph_all_data(
    state: &Arc<AppState>,
    last_time: Option<i64>,
    count: Option<u32>,
) -> Result<serde_json::Value, String> {
    let count = count.unwrap_or(20);

    if let Some(lt) = last_time {
        // Pagination mode: bypass cache, call roll API
        let data = state
            .ctx
            .api
            .cls
            .fetch_telegraph("cls", Some(lt), count)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(serde_json::to_value(data).unwrap_or_default());
    }

    get_or_fetch_json_tauri(
        &state.cache,
        "telegraph_all",
        CachePolicy::telegraph(),
        || async {
            let data = state
                .ctx
                .api
                .cls
                .fetch_telegraph("", None, count)
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/ai/roles
pub async fn get_ai_roles_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    let roles = state.roles.read().await;
    let result: Vec<serde_json::Value> = roles
        .iter()
        .map(|r| {
            serde_json::json!({
                "name": r.name,
                "display_name": r.display_name,
                "readonly": r.readonly,
            })
        })
        .collect();
    Ok(serde_json::to_value(result).unwrap_or_default())
}

/// GET /api/ai/commands
pub async fn get_ai_commands_data() -> Result<serde_json::Value, String> {
    let commands = crate::chat::get_ai_commands_inner().await;
    Ok(serde_json::to_value(commands).unwrap_or_default())
}

/// GET /api/ai/sessions
pub async fn list_sessions_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    let sessions = crate::chat::list_sessions_inner(state).await;
    Ok(serde_json::to_value(sessions).unwrap_or_default())
}

/// GET /api/sentiment-history
pub async fn get_sentiment_history_data(
    state: &Arc<AppState>,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        "sentiment_history",
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let trading_days = XuanguBaoClient::last_n_trading_days(10);
            let mut days: Vec<serde_json::Value> = Vec::with_capacity(trading_days.len());
            for date in &trading_days {
                match client.fetch_market_overview_for_date(date).await {
                    Ok(Some(d)) => {
                        let rise_ratio = f64::from(d.rise_count) / f64::from(d.fall_count.max(1));
                        days.push(serde_json::json!({
                            "date": d.date,
                            "sentiment": (d.market_temperature * 10.0).round() / 10.0,
                            "limit_up_count": d.limit_up_count,
                            "bomb_rate": (d.bomb_rate * 100.0).round() / 100.0,
                            "rise_ratio": (rise_ratio * 100.0).round() / 100.0,
                        }));
                    }
                    Ok(None) => {
                        openatrading_core::log::error!("sentiment_history: no data for {date}");
                    }
                    Err(e) => {
                        openatrading_core::log::error!("sentiment_history error for {date}: {e}");
                    }
                }
            }
            days.reverse();
            Ok(days)
        },
    )
    .await
}

/// GET /api/plate-abnormal
pub async fn get_plate_abnormal_data(
    state: &Arc<AppState>,
    date: Option<String>,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    let date = date.unwrap_or_else(|| {
        openatrading_core::api::utils::last_n_trading_days(1)
            .first()
            .cloned()
            .unwrap_or_default()
    });

    get_or_fetch_json_tauri(
        &state.cache,
        &format!("plate_abnormal_{date}"),
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .fetch_plate_abnormal_str(&date)
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/plate-rankings — 指定分类的当日涨幅/跌幅前 10 板块。
pub async fn get_plate_rankings_data(
    state: &Arc<AppState>,
    rank_type: PlateRankType,
) -> Result<serde_json::Value, String> {
    get_or_fetch_json_tauri(
        &state.cache,
        &format!("plate_rankings_{}", rank_type.as_str()),
        CachePolicy::realtime(),
        || async {
            let plate_ids = state
                .ctx
                .api
                .xuangubao
                .fetch_plate_rank_ids(rank_type)
                .await
                .map_err(|e| format!("板块排行获取失败: {e}"))?;
            let summaries = state
                .ctx
                .api
                .xuangubao
                .fetch_plate_summaries(&plate_ids)
                .await
                .map_err(|e| format!("板块排行详情获取失败: {e}"))?;
            let plates = summaries
                .into_iter()
                .filter_map(|summary| {
                    let pcp = summary.core_avg_pcp?;
                    Some(PlateRankItem {
                        plate_id: summary.plate_id,
                        plate_name: summary.plate_name,
                        pcp,
                        fund_flow: summary.fund_flow,
                        rise_count: summary.rise_count,
                        fall_count: summary.fall_count,
                        stay_count: summary.stay_count,
                        limit_up_count: summary.limit_up_count,
                        core_avg_pcp_rank: summary.core_avg_pcp_rank,
                        core_avg_pcp_rank_change: summary.core_avg_pcp_rank_change,
                        top_n_stocks: summary.top_n_stocks,
                        bottom_n_stocks: summary.bottom_n_stocks,
                    })
                })
                .collect();
            let rankings = build_plate_rankings(
                plates,
                PLATE_RANKING_LIMIT,
                openatrading_core::utils::time::beijing_now().timestamp(),
            );
            serde_json::to_value(rankings).map_err(|e| format!("板块排行序列化失败: {e}"))
        },
    )
    .await
}

/// GET /api/plate-details/:plate_id — 板块详情与成分股。
pub async fn get_plate_detail_data(
    state: &Arc<AppState>,
    plate_id: i64,
) -> Result<serde_json::Value, String> {
    ensure_positive_plate_id(plate_id)?;
    get_or_fetch_json_tauri(
        &state.cache,
        &format!("plate_detail_{plate_id}"),
        CachePolicy::snapshot(),
        || async {
            let detail = state
                .ctx
                .api
                .xuangubao
                .fetch_plate_detail(plate_id)
                .await
                .map_err(|e| format!("板块详情获取失败: {e}"))?;
            enrich_plate_detail_with_quotes(state, detail).await
        },
    )
    .await
}

fn ensure_fund_flow_limit(limit: usize) -> Result<(), String> {
    if !(1..=FUND_FLOW_MAX_LIMIT).contains(&limit) {
        return Err(format!(
            "资金流榜单数量必须在 1 到 {FUND_FLOW_MAX_LIMIT} 之间"
        ));
    }
    Ok(())
}

fn fund_flow_generated_at() -> i64 {
    openatrading_core::utils::time::beijing_now().timestamp()
}

/// 资金流面板的上游（东财 push2）会偶发掐连接：统一走带 single-flight 的
/// stale-if-error 缓存，失败时继续给最近一次成功数据并在响应里标 `stale`。
const FUND_FLOW_STALE_WINDOW: std::time::Duration = std::time::Duration::from_secs(1800);

async fn fund_flow_cached<F, Fut>(
    state: &Arc<AppState>,
    key: &str,
    what: &str,
    fetch: F,
) -> Result<serde_json::Value, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<serde_json::Value, String>>,
{
    let response = cache::get_or_fetch_json_resilient(
        &state.cache,
        &state.in_flight,
        key,
        CachePolicy::fund_flow(),
        FUND_FLOW_STALE_WINDOW,
        || async {
            fetch().await.map_err(|error| {
                openatrading_core::log::warn!("{what}获取失败: {error}");
                StatusCode::BAD_GATEWAY
            })
        },
    )
    .await
    .map_err(|status| format!("{what}获取失败: HTTP {status}"))?;
    let axum::Json(value) = response;
    // 上游抖动时 resilient 缓存会把旧数据带着 `stale` 返回。把它按 30 秒 TTL
    // 重新写回：这一路（东财 f62）在被限流时最怕轮询继续怼，退避一下；
    // 同时保留 30 分钟 stale 窗口，退避结束后仍然能兜底。
    if value.get("stale").and_then(serde_json::Value::as_bool) == Some(true) {
        cache::set_with_stale(
            &state.cache,
            key,
            &value.to_string(),
            CachePolicy::Always(std::time::Duration::from_secs(30)),
            Some(FUND_FLOW_STALE_WINDOW),
        );
    }
    Ok(value)
}

/// GET /api/fund-flow/stocks — 全市场个股主力资金流排行。
pub async fn get_stock_fund_flow_data(
    state: &Arc<AppState>,
    order: FundFlowOrder,
    limit: usize,
) -> Result<serde_json::Value, String> {
    ensure_fund_flow_limit(limit)?;
    let key = format!("fund_flow_stocks_{}_{limit}", order.as_str());
    fund_flow_cached(state, &key, "个股资金流排行", || async {
        let items = state
            .ctx
            .api
            .eastmoney
            .stock_fund_flow_ranking(order, limit)
            .await
            .map_err(|error| format!("{error:#}"))?;
        Ok(serde_json::json!({ "generated_at": fund_flow_generated_at(), "items": items }))
    })
    .await
}

/// GET /api/fund-flow/stocks/:symbol — 个股资金流：近 N 日明细 + 当日分时。
pub async fn get_stock_fund_flow_detail_data(
    state: &Arc<AppState>,
    symbol: &str,
) -> Result<serde_json::Value, String> {
    let symbol = symbol.trim();
    if symbol.is_empty() {
        return Err("股票代码不能为空".to_string());
    }
    let key = format!("fund_flow_stock_{symbol}");
    fund_flow_cached(state, &key, "个股资金流", || async {
        let daily = state
            .ctx
            .api
            .eastmoney
            .individual_fund_flow(symbol)
            .await
            .map_err(|error| format!("历史 {error:#}"))?;
        let start = daily.len().saturating_sub(FUND_FLOW_HISTORY_DAYS);
        let daily = &daily[start..];
        Ok(serde_json::json!({
            "generated_at": fund_flow_generated_at(),
            "daily": daily,
        }))
    })
    .await
}

/// GET /api/fund-flow/boards — 板块主力资金流排行（行业/概念）。
pub async fn get_board_fund_flow_data(
    state: &Arc<AppState>,
    kind: FundFlowBoardKind,
    order: FundFlowOrder,
    limit: usize,
) -> Result<serde_json::Value, String> {
    ensure_fund_flow_limit(limit)?;
    let key = format!(
        "fund_flow_boards_{}_{}_{limit}",
        kind.as_str(),
        order.as_str()
    );
    fund_flow_cached(state, &key, "板块资金流排行", || async {
        let items = state
            .ctx
            .api
            .eastmoney
            .board_fund_flow_ranking(kind, order, limit)
            .await
            .map_err(|error| format!("{error:#}"))?;
        Ok(serde_json::json!({ "generated_at": fund_flow_generated_at(), "items": items }))
    })
    .await
}

/// GET /api/fund-flow/boards/:code — 板块当日资金流分时 + 成分股资金流。
pub async fn get_board_fund_flow_detail_data(
    state: &Arc<AppState>,
    code: &str,
    order: FundFlowOrder,
    limit: usize,
) -> Result<serde_json::Value, String> {
    let code = code.trim();
    if !code.to_ascii_uppercase().starts_with("BK") {
        return Err("板块代码必须形如 BK0475".to_string());
    }
    ensure_fund_flow_limit(limit)?;
    let key = format!("fund_flow_board_{code}_{}_{limit}", order.as_str());
    fund_flow_cached(state, &key, "板块资金流", || async {
        let days = state
            .ctx
            .api
            .eastmoney
            .board_fund_flow_history(code)
            .await
            .map_err(|error| format!("日线 {error:#}"))?;
        let start = days.len().saturating_sub(FUND_FLOW_HISTORY_DAYS);
        let days = &days[start..];
        let stocks = state
            .ctx
            .api
            .eastmoney
            .board_constituent_fund_flow(code, order, limit)
            .await
            .map_err(|error| format!("成分股 {error:#}"))?;
        Ok(serde_json::json!({
            "generated_at": fund_flow_generated_at(),
            "code": code,
            "days": days,
            "stocks": stocks,
        }))
    })
    .await
}

/// GET /api/stock-rankings — 全市场个股涨幅/跌幅榜。
pub async fn get_stock_rankings_data(
    state: &Arc<AppState>,
    order: StockRankingOrder,
    market: StockMarketFilter,
    exclude_st: bool,
    offset: usize,
    limit: usize,
) -> Result<serde_json::Value, String> {
    ensure_stock_ranking_limit(limit)?;
    let cache_key = format!(
        "stock_rankings_{}_{}_{}_{}_{}",
        match order {
            StockRankingOrder::Gainers => "gainers",
            StockRankingOrder::Losers => "losers",
        },
        match market {
            StockMarketFilter::All => "all",
            StockMarketFilter::MainBoard => "main",
            StockMarketFilter::ChiNext => "chinext",
            StockMarketFilter::StarMarket => "star",
        },
        u8::from(exclude_st),
        offset,
        limit,
    );

    let response = cache::get_or_fetch_json_resilient(
        &state.cache,
        &state.in_flight,
        &cache_key,
        CachePolicy::stock_ranking(),
        std::time::Duration::from_secs(60),
        || async {
            let request = StockRankingRequest {
                order,
                market,
                exclude_st,
                offset,
                limit,
            };
            let rankings = fetch_stock_rankings_with_fallback(
                state.ctx.api.sina.stock_rankings(request),
                state.ctx.api.eastmoney.stock_rankings(request),
            )
            .await
            .map_err(|(sina_error, eastmoney_error)| {
                openatrading_core::log::warn!(
                    "个股排行主备数据源均失败: 新浪={sina_error}; 东方财富={eastmoney_error}"
                );
                StatusCode::BAD_GATEWAY
            })?;
            serde_json::to_value(rankings).map_err(|error| {
                openatrading_core::log::error!("个股排行序列化失败: {error}");
                StatusCode::INTERNAL_SERVER_ERROR
            })
        },
    )
    .await
    .map_err(|status| format!("个股排行获取失败: HTTP {status}"))?;
    let axum::Json(value) = response;
    let value = annotate_stock_ranking_freshness(value);
    Ok(value)
}

/// GET /api/market-trend/:symbol
pub async fn get_market_trend_data(
    state: &Arc<AppState>,
    symbol: &str,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        &format!("market_trend_{symbol}"),
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .fetch_market_trend(symbol)
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/plates-by-any-stock/:symbol
pub async fn get_plates_by_any_stock_data(
    state: &Arc<AppState>,
    symbol: &str,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    get_or_fetch_json_tauri(
        &state.cache,
        &format!("plates_by_any_stock_{symbol}"),
        // 板块涨幅跟着盘面走：和盘口同档 3 秒，前端也是 3 秒一轮
        CachePolicy::tick(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .plates_by_any_stock(symbol)
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

// ── Kline ─────────────────────────────────────────────────────────────────

/// GET /api/kline/:symbol
pub async fn get_kline_data(
    state: &Arc<AppState>,
    symbol: &str,
    period: &str,
    count: u32,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::{KlinePeriod, XuanguBaoClient};

    let kline_period = match period {
        "week" => KlinePeriod::Week,
        "month" => KlinePeriod::Month,
        "minute" => KlinePeriod::Minute,
        _ => KlinePeriod::Day,
    };
    let cache_key = format!("kline_{symbol}_{period}_{count}");
    get_or_fetch_json_tauri(&state.cache, &cache_key, CachePolicy::daily(), || async {
        let client = XuanguBaoClient::new();
        let data = client
            .fetch_kline(symbol, kline_period, count)
            .await
            .map_err(|e| format!("kline error: {e}"))?;
        Ok(data)
    })
    .await
}

/// GET /api/realtime/:symbol
pub async fn get_realtime_data(
    state: &Arc<AppState>,
    symbol: &str,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;

    let cache_key = format!("realtime_{symbol}");
    get_or_fetch_json_tauri(
        &state.cache,
        &cache_key,
        CachePolicy::realtime(),
        || async {
            let client = XuanguBaoClient::new();
            let data = client
                .fetch_realtime(symbol)
                .await
                .map_err(|e| format!("realtime error: {e}"))?;
            Ok(data)
        },
    )
    .await
}

/// GET /api/order-book/:symbol —— 盘口五档 + 涨跌停。
pub async fn get_order_book_data(
    state: &Arc<AppState>,
    symbol: &str,
) -> Result<serde_json::Value, String> {
    let cache_key = format!("order_book_{symbol}");
    get_or_fetch_json_tauri(
        &state.cache,
        &cache_key,
        CachePolicy::order_book(),
        || async {
            let data = state
                .ctx
                .api
                .fetch_order_book(symbol)
                .await
                .map_err(|e| format!("order book error: {e}"))?;
            serde_json::to_value(data).map_err(|e| format!("order book serialize error: {e}"))
        },
    )
    .await
}

/// GET /api/telegraph/:category
pub async fn get_telegraph_data(
    state: &Arc<AppState>,
    category: &str,
) -> Result<serde_json::Value, String> {
    let cache_key = format!("telegraph_{category}");
    get_or_fetch_json_tauri(
        &state.cache,
        &cache_key,
        CachePolicy::telegraph(),
        || async {
            let data = state
                .ctx
                .api
                .cls
                .fetch_telegraph(category, None, 20)
                .await
                .map_err(|e| e.to_string())?;
            Ok(data)
        },
    )
    .await
}

// ── Roles ─────────────────────────────────────────────────────────────────

/// GET /api/roles
pub async fn get_roles_data(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    let roles_guard = state.roles.read().await;
    Ok(serde_json::to_value(roles_guard.clone()).unwrap_or_default())
}

/// 解析角色的初始资金；角色不存在或未声明时用默认值。
async fn initial_capital_of(state: &Arc<AppState>, name: &str) -> f64 {
    state
        .roles
        .read()
        .await
        .iter()
        .find(|r| r.name == name)
        .map_or(openatrading_core::roles::DEFAULT_INITIAL_CAPITAL, |r| {
            r.initial_capital
        })
}

/// GET /api/roles/:name/positions
pub async fn get_role_positions_data(
    state: &Arc<AppState>,
    name: &str,
) -> Result<serde_json::Value, String> {
    let (positions, _valuation_complete) = state
        .ctx
        .trade
        .positions(name)
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(positions).unwrap_or_default())
}

/// GET /api/roles/:name/account
pub async fn get_role_account_data(
    state: &Arc<AppState>,
    name: &str,
) -> Result<serde_json::Value, String> {
    let capital = initial_capital_of(state, name).await;
    let account = state
        .ctx
        .trade
        .account(name, capital)
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(account).unwrap_or_default())
}

/// GET /api/roles/:name/trades
pub async fn get_role_trades_data(
    state: &Arc<AppState>,
    name: &str,
    limit: u32,
) -> Result<serde_json::Value, String> {
    let trades = state
        .ctx
        .trade
        .trades(name, limit)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(trades).unwrap_or_default())
}

/// GET /api/roles/:name/pnl-history
pub async fn get_role_pnl_history_data(
    state: &Arc<AppState>,
    name: &str,
    days: usize,
) -> Result<serde_json::Value, String> {
    let capital = initial_capital_of(state, name).await;
    let points = state
        .ctx
        .trade
        .pnl_history(name, capital, days)
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"points": points, "initial_capital": capital}))
}

/// GET /api/roles/:name/pnl-calendar?from=&to=&granularity=
///
/// `granularity` 取 `day` / `month` / `year`；`from`/`to` 为 `YYYY-MM-DD`（含当天）。
/// 缺省时返回「本月」，与前端默认维度一致。
pub async fn get_role_pnl_calendar_data(
    state: &Arc<AppState>,
    name: &str,
    from: Option<&str>,
    to: Option<&str>,
    granularity: Option<&str>,
) -> Result<serde_json::Value, (StatusCode, String)> {
    use openatrading_core::trade::{Granularity, PnlCalendarRequest};

    let today = openatrading_core::utils::time::beijing_now()
        .format("%Y-%m-%d")
        .to_string();
    let to = to.map_or(today.clone(), str::to_string);
    let from = from.map_or_else(|| month_start(&today), str::to_string);
    let granularity = granularity
        .map_or(Some(Granularity::Day), Granularity::parse)
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "granularity 只支持 day / month / year".to_string(),
            )
        })?;

    for (label, date) in [("from", &from), ("to", &to)] {
        if !is_iso_date(date) {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("{label} 需要 YYYY-MM-DD 格式，收到 {date}"),
            ));
        }
    }
    if from > to {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("起始日期 {from} 晚于结束日期 {to}"),
        ));
    }

    let capital = initial_capital_of(state, name).await;
    let calendar = state
        .ctx
        .trade
        .pnl_calendar(&PnlCalendarRequest {
            role: name.to_string(),
            initial_capital: capital,
            from,
            to,
            granularity,
        })
        .await
        .map_err(|e| {
            openatrading_core::log::error!("区间收益分析失败: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "区间收益分析失败，请查看服务端日志".to_string(),
            )
        })?;

    Ok(serde_json::json!({
        "initial_capital": capital,
        "calendar": calendar,
    }))
}

/// `2026-10-21` → `2026-10-01`
fn month_start(date: &str) -> String {
    format!("{}-01", date.get(..7).unwrap_or(date))
}

fn is_iso_date(value: &str) -> bool {
    value.len() == 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
}

/// GET /api/roles/:name/history
pub async fn get_role_history_data(
    state: &Arc<AppState>,
    name: &str,
    limit: u32,
) -> Result<serde_json::Value, String> {
    let closed = state
        .ctx
        .trade
        .closed_trades(name, limit)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(closed).unwrap_or_default())
}

// ── Replay ────────────────────────────────────────────────────────────────

/// GET /api/replay/days
pub async fn get_replay_days_data(
    state: &Arc<AppState>,
    limit: u32,
) -> Result<serde_json::Value, String> {
    let days = state
        .ctx
        .memory
        .replay()
        .days(limit)
        .map_err(|e| format!("读取回放日列表失败: {e}"))?;
    Ok(serde_json::to_value(days).unwrap_or_default())
}

/// GET /api/replay/day
pub async fn get_replay_day_data(
    state: &Arc<AppState>,
    date: Option<&str>,
    min_pcp: f64,
) -> Result<serde_json::Value, String> {
    if let Some(date) = date {
        validate_replay_date(date)?;
    }
    let data = if let Some(date) = date {
        openatrading_core::replay::ensure_day(&state.ctx, date).await
    } else {
        openatrading_core::replay::ensure_latest_day(&state.ctx).await
    }
    .map_err(|e| format!("加载回放数据失败: {e}"))?;

    let events: Vec<_> = data
        .events
        .into_iter()
        .filter(|event| event.pcp.is_some_and(|pcp| pcp.abs() >= min_pcp))
        .collect();
    let returned_count = events.len();

    Ok(serde_json::json!({
        "date": data.day.date,
        "status": data.day.status,
        "event_count": data.day.event_count,
        "returned_count": returned_count,
        "first_event_timestamp": data.day.first_event_timestamp,
        "last_event_timestamp": data.day.last_event_timestamp,
        "events": events,
        "index": data.index,
    }))
}

/// POST /api/replay/refresh
pub async fn refresh_replay_day_data(
    state: &Arc<AppState>,
    date: Option<&str>,
) -> Result<serde_json::Value, String> {
    let date = date.map_or_else(
        openatrading_core::api::xuangubao::XuanguBaoClient::latest_completed_trade_date,
        std::string::ToString::to_string,
    );
    validate_replay_date(&date)?;
    let request = openatrading_core::replay::CaptureRequest {
        date,
        min_pcp: openatrading_core::replay::PERSIST_MIN_PCP,
        finalize: true,
    };
    let day = openatrading_core::replay::capture_day(&state.ctx, &request)
        .await
        .map_err(|e| format!("刷新回放数据失败: {e}"))?;
    Ok(serde_json::to_value(day).unwrap_or_default())
}

/// GET /api/replay/index
pub async fn get_replay_index_data(
    state: &Arc<AppState>,
    date: Option<&str>,
) -> Result<serde_json::Value, String> {
    if let Some(date) = date {
        validate_replay_date(date)?;
    }
    let data = if let Some(date) = date {
        openatrading_core::replay::ensure_day(&state.ctx, date).await
    } else {
        openatrading_core::replay::ensure_latest_day(&state.ctx).await
    }
    .map_err(|e| format!("加载回放指数失败: {e}"))?;
    Ok(data.index.unwrap_or(serde_json::Value::Null))
}

fn validate_replay_date(date: &str) -> Result<(), String> {
    if !is_iso_date(date) {
        return Err(format!("非法交易日: {date}"));
    }
    let today = openatrading_core::utils::time::beijing_now()
        .format("%Y-%m-%d")
        .to_string();
    if date > today.as_str() {
        return Err(format!("{date} 不在可回放范围内"));
    }
    Ok(())
}

/// GET /api/replay/events — 兼容旧调用，返回按幅度过滤后的事件列表。
pub async fn get_replay_events_data(
    state: &Arc<AppState>,
    date: Option<&str>,
    min_pcp: f64,
) -> Result<serde_json::Value, String> {
    get_replay_day_data(state, date, min_pcp).await
}

/// GET /api/replay/snapshots
pub async fn get_replay_snapshots_data() -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;
    let client = XuanguBaoClient::new();
    let events = client
        .fetch_all_day_events(0.03)
        .await
        .map_err(|e| e.to_string())?;
    let snapshots = openatrading_core::api::xuangubao::build_replay_snapshots(&events);
    Ok(serde_json::to_value(snapshots).unwrap_or_default())
}

/// GET /api/replay/news
pub async fn get_replay_news_data(
    tailmark: Option<i64>,
    msg_id_mark: Option<String>,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::xuangubao::XuanguBaoClient;
    let client = XuanguBaoClient::new();
    let (items, next_tail, next_msg) = client
        .fetch_news_stream(tailmark, msg_id_mark.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "items": items,
        "tailmark": next_tail,
        "msgIdMark": next_msg,
    }))
}

// ── Dragon Tiger ─────────────────────────────────────────────────────────

/// 单个交易日的龙虎榜个股
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DragonTigerStock {
    #[serde(flatten)]
    pub detail: openatrading_core::api::eastmoney::LhbDetail,
    /// 该股上榜的交易日（单日接口下只有一个）
    pub trade_dates: Vec<String>,
    /// 去重后的上榜原因
    pub reasons: Vec<String>,
    /// 当日参与该股的营业部（买卖席位合并）
    pub dept_names: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct DragonTigerDataset {
    items: Vec<DragonTigerStock>,
    depts: Vec<String>,
}

#[derive(Debug)]
struct DragonTigerDay {
    date: String,
    detail: openatrading_core::api::eastmoney::LhbDetail,
    reasons: Vec<String>,
}

/// `2026-10-21 00:00:00` → `2026-10-21`
fn dragon_tiger_day(value: &str) -> String {
    value.split(' ').next().unwrap_or(value).to_string()
}

/// 「连续 N 个交易日」「累计」属于跨日口径，和当日口径的净买入不是同一个数。
fn is_multi_day_reason(reason: &str) -> bool {
    reason.contains("连续") || reason.contains("累计")
}

/// 同一天同一只股票可能有多条上榜原因，金额字段可能重复。
/// 优先取当日口径的那条，避免把跨日累计金额和当日金额混在一起。
fn pick_daily_detail(
    rows: &[openatrading_core::api::eastmoney::LhbDetail],
) -> Option<&openatrading_core::api::eastmoney::LhbDetail> {
    rows.iter()
        .find(|row| {
            row.explanation
                .as_deref()
                .map_or(true, |reason| !is_multi_day_reason(reason))
        })
        .or_else(|| rows.first())
}

fn split_reasons(explanation: Option<&str>) -> impl Iterator<Item = &str> {
    explanation
        .into_iter()
        .flat_map(|text| text.split([';', '；']))
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
}

fn sum_days(
    days: &[DragonTigerDay],
    get: impl Fn(&openatrading_core::api::eastmoney::LhbDetail) -> Option<f64>,
) -> Option<f64> {
    let mut total = 0.0;
    let mut found = false;
    for day in days {
        if let Some(value) = get(&day.detail) {
            total += value;
            found = true;
        }
    }
    found.then_some(total)
}

/// 把龙虎榜明细和席位合并成「一只股票一行」。
///
/// 同一只股票在同一交易日的多条上榜原因会去重合并；金额只取当日口径，
/// 避免同日重复行把净买入翻倍。
fn build_dragon_tiger_dataset(
    details: Vec<openatrading_core::api::eastmoney::LhbDetail>,
    seats: Vec<openatrading_core::api::eastmoney::LhbSeatRecord>,
) -> DragonTigerDataset {
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    // (code, date) → 参与该股的营业部
    let mut seats_by_day: HashMap<String, HashMap<String, BTreeSet<String>>> = HashMap::new();
    for seat in seats {
        if seat.dept_name.is_empty() {
            continue;
        }
        seats_by_day
            .entry(seat.code)
            .or_default()
            .entry(seat.trade_date)
            .or_default()
            .insert(seat.dept_name);
    }

    // 先按 (code, date) 归组，再按 code 合并
    let mut by_day: BTreeMap<(String, String), Vec<_>> = BTreeMap::new();
    for item in details {
        let date = dragon_tiger_day(&item.trade_date);
        by_day
            .entry((item.code.clone(), date))
            .or_default()
            .push(item);
    }

    let mut by_stock: BTreeMap<String, Vec<DragonTigerDay>> = BTreeMap::new();
    for ((code, date), rows) in by_day {
        let Some(canonical) = pick_daily_detail(&rows) else {
            continue;
        };
        let mut reasons: Vec<String> = Vec::new();
        for row in &rows {
            for reason in split_reasons(row.explanation.as_deref()) {
                if !reasons.iter().any(|existing| existing == reason) {
                    reasons.push(reason.to_string());
                }
            }
        }
        by_stock.entry(code).or_default().push(DragonTigerDay {
            date,
            detail: canonical.clone(),
            reasons,
        });
    }

    let mut items: Vec<DragonTigerStock> = by_stock
        .into_iter()
        .filter_map(|(code, mut days)| {
            days.sort_by(|a, b| b.date.cmp(&a.date));
            let latest = days.first()?;
            let mut detail = latest.detail.clone();
            detail.trade_date.clone_from(&latest.date);
            detail.billboard_net_amt = sum_days(&days, |d| d.billboard_net_amt);
            detail.billboard_buy_amt = sum_days(&days, |d| d.billboard_buy_amt);
            detail.billboard_sell_amt = sum_days(&days, |d| d.billboard_sell_amt);
            detail.billboard_deal_amt = sum_days(&days, |d| d.billboard_deal_amt);

            let mut reasons: Vec<String> = Vec::new();
            let mut dept_names: BTreeSet<String> = BTreeSet::new();
            for day in &days {
                for reason in &day.reasons {
                    if !reasons.contains(reason) {
                        reasons.push(reason.clone());
                    }
                }
                if let Some(depts) = seats_by_day.get(&code).and_then(|m| m.get(&day.date)) {
                    dept_names.extend(depts.iter().cloned());
                }
            }
            detail.explanation = if reasons.is_empty() {
                None
            } else {
                Some(reasons.join("；"))
            };

            Some(DragonTigerStock {
                detail,
                trade_dates: days.iter().map(|day| day.date.clone()).collect(),
                reasons,
                dept_names: dept_names.into_iter().collect(),
            })
        })
        .collect();

    items.sort_by(|a, b| {
        b.detail
            .trade_date
            .cmp(&a.detail.trade_date)
            .then_with(|| {
                b.detail
                    .billboard_net_amt
                    .unwrap_or(0.0)
                    .total_cmp(&a.detail.billboard_net_amt.unwrap_or(0.0))
            })
            .then_with(|| a.detail.code.cmp(&b.detail.code))
    });

    let mut dept_counts: HashMap<String, usize> = HashMap::new();
    for item in &items {
        for dept in &item.dept_names {
            *dept_counts.entry(dept.clone()).or_default() += 1;
        }
    }
    let mut depts: Vec<String> = dept_counts.keys().cloned().collect();
    depts.sort_by(|a, b| {
        dept_counts
            .get(b.as_str())
            .copied()
            .unwrap_or(0)
            .cmp(&dept_counts.get(a.as_str()).copied().unwrap_or(0))
            .then_with(|| a.cmp(b))
    });

    DragonTigerDataset { items, depts }
}

async fn fetch_dragon_tiger_dataset(
    state: &Arc<AppState>,
    date: &str,
) -> Result<DragonTigerDataset, String> {
    use openatrading_core::api::eastmoney::SeatFlag;

    let client = &state.ctx.api.eastmoney;

    let (details, buy_seats, sell_seats) = tokio::try_join!(
        client.lhb_detail(date, date),
        client.lhb_seats_range(date, date, SeatFlag::Buy),
        client.lhb_seats_range(date, date, SeatFlag::Sell),
    )
    .map_err(|e| e.to_string())?;

    let mut seats = buy_seats;
    seats.extend(sell_seats);
    Ok(build_dragon_tiger_dataset(details, seats))
}

/// GET /api/dragon-tiger/detail?date=YYYY-MM-DD
///
/// 只返回指定交易日的龙虎榜数据；不传 `date` 时使用最近一个交易日。
pub async fn get_dragon_tiger_detail_data(
    state: &Arc<AppState>,
    date: Option<&str>,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::utils::{compact_date, last_n_trading_days};

    let latest = last_n_trading_days(1);
    let latest = latest
        .first()
        .cloned()
        .ok_or_else(|| "no trading days".to_string())?;
    let date = match date.map(str::trim).filter(|date| !date.is_empty()) {
        Some(date) => compact_date(date).map_err(|e| e.to_string())?,
        None => latest.clone(),
    };

    // 当日龙虎榜在收盘后才会陆续发布：短 TTL 避免盘中把空结果缓存 6 小时。
    // 历史日期数据稳定，沿用 daily 缓存。
    let policy = if date == latest {
        CachePolicy::Always(std::time::Duration::from_secs(60))
    } else {
        CachePolicy::daily()
    };

    let cache_key = format!("dragon_tiger_dataset_v3_{date}");
    let cached = get_or_fetch_json_tauri(&state.cache, &cache_key, policy, || {
        fetch_dragon_tiger_dataset(state, &date)
    })
    .await?;
    let dataset: DragonTigerDataset = serde_json::from_value(cached)
        .map_err(|e| format!("dragon tiger cache decode error: {e}"))?;

    let date_label = format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]);
    Ok(serde_json::json!({
        "date": date_label,
        "data": dataset.items,
        "depts": dataset.depts,
    }))
}

/// GET /api/dragon-tiger/stock-seat
pub async fn get_dragon_tiger_stock_seat_data(
    state: &Arc<AppState>,
    code: &str,
    date: &str,
    flag: &str,
) -> Result<serde_json::Value, String> {
    use openatrading_core::api::eastmoney::SeatFlag;
    let seat_flag = match flag {
        "buy" => SeatFlag::Buy,
        "sell" => SeatFlag::Sell,
        _ => return Err("flag must be 'buy' or 'sell'".to_string()),
    };
    let seats = state
        .ctx
        .api
        .eastmoney
        .lhb_stock_seat(code, date, seat_flag)
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(seats).unwrap_or_default())
}

// ── Search ────────────────────────────────────────────────────────────────

/// GET /api/search-stocks?q=keyword
pub async fn search_stocks_data(q: &str) -> Result<serde_json::Value, String> {
    use openatrading_core::api::eastmoney::LhbClient;
    if q.is_empty() {
        return Err("missing q".to_string());
    }
    let client = LhbClient::new();
    let items = client.search_stocks(q).await.map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(items).unwrap_or_default())
}

// ── Watchlist ────────────────────────────────────────────────────────────

fn watchlist_path() -> std::path::PathBuf {
    openatrading_core::atrading_home().join("watchlist.json")
}

/// 把自选股代码统一为 Yahoo 格式（`XXXXXX.SS/.SZ/.BJ`）。
///
/// 前端各入口传入的 code 可能是裸数字（`600519`）、带交易所前缀（`sh600519`）
/// 或已是 Yahoo 格式（`600519.SS`），不统一会导致同一股票重复出现在自选股里。
/// 归一化失败（如非 A 股代码）时回退原始输入，保持容错。
fn normalize_watchlist_code(raw: &str) -> String {
    openatrading_core::api::utils::to_yahoo_symbol(raw).unwrap_or_else(|_| raw.trim().to_string())
}

fn load_watchlist() -> Vec<serde_json::Value> {
    let path = watchlist_path();
    if !path.exists() {
        return Vec::new();
    }
    let items: Vec<serde_json::Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let (items, changed) = normalize_watchlist_items(items);
    if changed {
        // 迁移落盘为尽力而为：失败不影响本次读取
        if let Err(e) = save_watchlist(&items) {
            openatrading_core::log::warn!("watchlist migration save failed: {e}");
        }
    }
    items
}

/// 迁移自选股条目：统一为 Yahoo 格式并按规范后的 code 去重。
///
/// 返回 `(去重后的条目, 是否有改动)`。同一股票以多种格式（如 `600519` 与
/// `600519.SS`）同时存在时只保留先添加的一条。
fn normalize_watchlist_items(mut items: Vec<serde_json::Value>) -> (Vec<serde_json::Value>, bool) {
    let mut seen = std::collections::HashSet::new();
    let mut changed = false;
    items.retain_mut(|item| {
        let Some(raw_code) = item.get("code").and_then(|v| v.as_str()) else {
            return true;
        };
        let canonical = normalize_watchlist_code(raw_code);
        if canonical != raw_code {
            item["code"] = serde_json::Value::String(canonical.clone());
            changed = true;
        }
        seen.insert(canonical)
    });
    (items, changed)
}

fn save_watchlist(items: &[serde_json::Value]) -> Result<(), String> {
    let path = watchlist_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(items).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

/// GET /api/watchlist
pub async fn get_watchlist_data() -> Result<serde_json::Value, String> {
    let items = load_watchlist();
    Ok(serde_json::to_value(items).unwrap_or_default())
}

/// POST /api/watchlist
pub async fn add_watchlist_data(code: &str, name: &str) -> Result<serde_json::Value, String> {
    let canonical_code = normalize_watchlist_code(code);
    let mut items = load_watchlist();
    if items
        .iter()
        .any(|i| i.get("code").and_then(|v| v.as_str()) == Some(canonical_code.as_str()))
    {
        return Err("already exists".to_string());
    }
    let now = chrono::Utc::now().to_rfc3339();
    items.push(serde_json::json!({
        "code": canonical_code,
        "name": name,
        "added_at": now,
    }));
    save_watchlist(&items)?;
    Ok(serde_json::to_value(items).unwrap_or_default())
}

/// DELETE /api/watchlist/:code
pub async fn delete_watchlist_data(code: &str) -> Result<serde_json::Value, String> {
    let canonical_code = normalize_watchlist_code(code);
    let mut items = load_watchlist();
    let before = items.len();
    items.retain(|i| i.get("code").and_then(|v| v.as_str()) != Some(canonical_code.as_str()));
    if items.len() == before {
        return Err(format!("not found: {code}"));
    }
    save_watchlist(&items)?;
    Ok(serde_json::to_value(items).unwrap_or_default())
}

// ── Role CRUD ────────────────────────────────────────────────────────────

/// POST /api/roles — create a new role
///
/// 角色名是账户主键，已存在时直接报错而不是静默更新：否则前端把两个
/// 不同的显示名归一到同一个 slug 时，会悄悄合并成同一个账户。
pub async fn create_role_data(
    state: &Arc<AppState>,
    name: &str,
    display_name: &str,
    initial_capital: Option<f64>,
) -> Result<serde_json::Value, String> {
    let exists_in_state = {
        let roles = state.roles.read().await;
        roles.iter().any(|r| r.name == name)
    };
    let exists = exists_in_state
        || openatrading_core::roles::list_roles_from_disk()
            .iter()
            .any(|r| r.name == name);
    if exists {
        return Err(format!("角色已存在：{name}，请换一个名称"));
    }

    let capital = initial_capital.unwrap_or(openatrading_core::roles::DEFAULT_INITIAL_CAPITAL);
    if !capital.is_finite() || capital <= 0.0 {
        return Err("初始资金必须是正数".to_string());
    }

    // 名字可能来自一次「删除失败但文件已删」的旧角色：先清掉同名残留流水，
    // 保证新建账户不会继承旧数据。
    state
        .ctx
        .trade
        .reset(name)
        .map_err(|e| format!("清理同名旧交易数据失败: {e}"))?;
    openatrading_core::roles::save_role(&openatrading_core::roles::RoleSave {
        name,
        display_name,
        initial_capital: capital,
    })
    .map_err(|e| format!("保存角色失败: {e}"))?;

    let mut roles = state.roles.write().await;
    roles.push(crate::RoleEntry {
        name: name.to_string(),
        display_name: display_name.to_string(),
        readonly: false,
        initial_capital: capital,
    });
    Ok(serde_json::json!({"ok": true}))
}

/// DELETE /api/roles/:name — delete role and all its data
pub async fn delete_role_data(
    state: &Arc<AppState>,
    name: &str,
) -> Result<serde_json::Value, String> {
    // Reject deletion of config-toml readonly roles
    {
        let roles = state.roles.read().await;
        if let Some(role) = roles.iter().find(|r| r.name == name) {
            if role.readonly {
                return Err("角色为只读，不能删除".to_string());
            }
        }
    }

    // 先删角色文件再看交易库：文件删成功后即使清流水失败，也不会在重启后
    // 以「删除了但没删干净」的状态复活；失败时保留内存角色让用户可以重试。
    openatrading_core::roles::delete_role(name).map_err(|e| format!("删除角色文件失败: {e}"))?;
    state
        .ctx
        .trade
        .reset(name)
        .map_err(|e| format!("清空交易数据失败: {e}"))?;
    {
        let mut roles = state.roles.write().await;
        roles.retain(|r| r.name != name);
    }
    Ok(serde_json::json!({"ok": true}))
}

/// POST /api/roles/:name/reset — 清空该角色的持仓与流水
pub async fn reset_role_data(
    state: &Arc<AppState>,
    name: &str,
) -> Result<serde_json::Value, String> {
    state
        .ctx
        .trade
        .reset(name)
        .map_err(|e| format!("重置交易数据失败: {e}"))?;
    Ok(serde_json::json!({"ok": true}))
}

/// POST /api/roles/:name/orders — 手动下单
///
/// 返回 [`openatrading_core::trade::OrderError`] 而非 `String`，让 web 层能按
/// `is_client_error()` 区分 400（输入有误，原因要展示给用户）与 500。
pub async fn place_order_data(
    state: &Arc<AppState>,
    name: &str,
    body: serde_json::Value,
) -> Result<serde_json::Value, openatrading_core::trade::OrderError> {
    let request: openatrading_core::trade::OrderRequest = serde_json::from_value(body)
        .map_err(|e| openatrading_core::trade::OrderError::InvalidSymbol(e.to_string()))?;
    let capital = initial_capital_of(state, name).await;
    let outcome = state.ctx.trade.place_order(name, capital, &request).await?;
    Ok(serde_json::json!({
        "trade": outcome.trade,
        "position": outcome.position,
    }))
}

// ── Session CRUD ─────────────────────────────────────────────────────────

/// GET /api/ai/sessions/:id/messages — read messages from a session.
///
/// Thin Tauri-side wrapper that delegates to the shared history reader
/// (`chat::read_messages_from_disk` + `chat::messages_to_session_messages`),
/// so the web and Tauri paths produce identical history shapes and neither
/// materializes an `AgentSessionRuntime` in the LRU pool just to read past
/// messages. Tool results are joined onto their `ToolUse` block here too.
pub async fn get_session_messages_data(
    _state: &Arc<AppState>,
    id: &str,
) -> Result<serde_json::Value, String> {
    use crate::chat;
    use openatrading_core::log;

    // File parsing is synchronous; offload it so we don't stall the executor.
    let id = id.to_string();
    let messages =
        match tokio::task::spawn_blocking(move || chat::read_messages_from_disk(&id)).await {
            Ok(m) => m,
            Err(join_err) => {
                log::error!("get_session_messages_data: read task failed: {join_err}");
                Vec::new()
            }
        };
    let session_messages = chat::messages_to_session_messages_cached(&messages);
    Ok(serde_json::to_value(session_messages).unwrap_or_default())
}

/// POST /api/ai/sessions — create a new session
pub async fn create_session_data(
    state: &Arc<AppState>,
    _name: Option<&str>,
    session_id: Option<&str>,
    _message: &str,
) -> Result<serde_json::Value, String> {
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    let sid = state
        .ctx
        .pool
        .create_session_with_id(&cwd, session_id)
        .await
        .map_err(|e| e.to_string())?;

    // Ask the actor to flush the session JSONL to disk so list_sessions can
    // find it, and return its metadata.
    let (session_file, session_name) = match state.ctx.pool.get_session(&sid).await {
        Some(handle) => match handle.flush_to_disk().await {
            Ok((file, name)) => (file, name),
            Err(e) => {
                openatrading_core::log::error!("create_session_data: flush failed: {e}");
                (None, None)
            }
        },
        None => (None, None),
    };

    Ok(serde_json::json!({
        "success": true,
        "id": sid,
        "name": session_name,
        "path": session_file.map(|p| p.to_string_lossy().to_string()),
        "message_count": 0,
    }))
}

/// DELETE /api/ai/sessions/:id — delete a saved session
pub async fn delete_session_data(
    state: &Arc<AppState>,
    id: &str,
) -> Result<serde_json::Value, String> {
    // Remove the live facade from the shared pool so the agent stops.
    state.ctx.pool.close_session(id).await;

    let path = crate::chat::find_session_file(id).ok_or_else(|| "not found".to_string())?;
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        // 附件跟着会话走：会话没了，`attachments/<id>/` 就是垃圾。
        // 失败不影响删除结果——GC 之后还会兜底扫一遍。
        let removed = openatrading_core::utils::attachment_store::remove_session(
            &openatrading_core::atrading_home(),
            id,
        );
        if !removed {
            openatrading_core::log::debug!("delete_session: {id} 没有附件目录或删除失败");
        }
        Ok(serde_json::json!({"ok": true}))
    } else {
        Err("not found".to_string())
    }
}

/// PATCH /api/ai/sessions/:id — rename a session
pub async fn rename_session_data(id: &str, new_name: &str) -> Result<serde_json::Value, String> {
    let path = crate::chat::find_session_file(id).ok_or_else(|| "not found".to_string())?;
    if !path.exists() {
        return Err("not found".to_string());
    }

    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Err("empty session file".to_string());
    }

    let mut header: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(lines[0]).map_err(|e| e.to_string())?;
    header.insert(
        "name".to_string(),
        serde_json::Value::String(new_name.to_string()),
    );

    let new_header = serde_json::to_string(&header).map_err(|e| e.to_string())?;
    lines[0] = &new_header;

    std::fs::write(&path, lines.join("\n")).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"ok": true}))
}

/// GET /api/ai/sessions/:id/tool-results/:tool_call_id — fetch full tool result content
pub async fn get_tool_result_data(
    session_id: &str,
    tool_call_id: &str,
) -> Result<serde_json::Value, String> {
    let path = crate::chat::find_session_file(session_id).ok_or_else(|| "not found".to_string())?;
    let content = std::fs::read_to_string(&path).map_err(|_| "not found".to_string())?;

    for line in content.lines().skip(1) {
        if let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) {
            if entry.get("type").and_then(|v| v.as_str()) != Some("message") {
                continue;
            }
            if let Some(msg) = entry.get("message") {
                if msg.get("role").and_then(|v| v.as_str()) != Some("toolResult") {
                    continue;
                }
                if msg.get("tool_call_id").and_then(|v| v.as_str()) != Some(tool_call_id) {
                    continue;
                }
                let text: String = msg
                    .get("content")
                    .and_then(|v| v.as_array())
                    .map(|blocks| {
                        blocks
                            .iter()
                            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                return Ok(serde_json::json!({
                    "tool_call_id": tool_call_id,
                    "content": text,
                }));
            }
        }
    }

    Err("not found".to_string())
}

// ── Skills (Tauri-compatible wrappers) ────────────────────────────────────

pub fn get_skills_data() -> Vec<openatrading_core::skills::SkillEntry> {
    openatrading_core::skills::list_skill_entries()
}

pub fn save_skill_data(
    req: openatrading_core::skills::SkillRequest,
) -> Result<openatrading_core::skills::SkillEntry, String> {
    openatrading_core::skills::validate_skill_name(&req.name)?;
    openatrading_core::skills::install_skill(&req)
        .map_err(|e| format!("failed to save skill: {e}"))?;
    openatrading_core::skills::list_skill_entries()
        .into_iter()
        .find(|s| s.name == req.name)
        .ok_or_else(|| "skill not found after save".to_string())
}

pub fn delete_skill_data(name: &str) -> Result<(), String> {
    openatrading_core::skills::uninstall_skill(name)
        .map_err(|e| format!("failed to delete skill '{name}': {e}"))
}

// ── pi-rs agent settings (default provider / model / thinking level) ─────

fn pi_settings_manager() -> pi_coding_agent::core::settings_manager::SettingsManager {
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    pi_coding_agent::core::settings_manager::SettingsManager::create(&cwd, None)
}

/// Read pi-rs `settings.json` defaults: `defaultProvider` / `defaultModel` /
/// `thinkingLevel`.
pub fn get_pi_agent_settings_data() -> Result<serde_json::Value, String> {
    let mgr = pi_settings_manager();
    Ok(serde_json::json!({
        "defaultProvider": mgr.get_default_provider(),
        "defaultModel": mgr.get_default_model(),
        "thinkingLevel": mgr.get_default_thinking_level(),
    }))
}

/// Update pi-rs `settings.json` defaults. Only non-empty fields are written.
pub fn update_pi_agent_settings_data(
    provider: Option<&str>,
    model: Option<&str>,
    thinking_level: Option<&str>,
) -> Result<(), String> {
    let mut mgr = pi_settings_manager();
    if let Some(p) = provider.filter(|s| !s.is_empty()) {
        mgr.set_default_provider(p);
    }
    if let Some(m) = model.filter(|s| !s.is_empty()) {
        mgr.set_default_model(m);
    }
    if let Some(t) = thinking_level.filter(|s| !s.is_empty()) {
        mgr.set_default_thinking_level(t);
    }
    Ok(())
}

/// GET /api/agent/models — pi-rs 可选模型列表（按 provider 分组）。
///
/// 复用 pi-coding-agent 的 `ModelRegistry`（与会话工厂同一来源），返回
/// provider + 模型元数据，供前端 ModelPicker 选择默认 provider/model。
pub fn get_pi_agent_models_data() -> Result<serde_json::Value, String> {
    // `wired_model_registry` 内部已 `wire_auth_resolver`——少了这一步，
    // `has_configured_auth` 看不到 auth.json 里存的 key，模型列表会把已配置的
    // provider 整片判成未配置（全部置灰）。
    let registry = openatrading_core::llm::wired_model_registry();

    let mut providers: Vec<serde_json::Value> = Vec::new();
    for provider in registry.get_providers() {
        let mut models: Vec<serde_json::Value> = registry
            .get_models_for_provider(&provider)
            .into_iter()
            .map(|m| {
                serde_json::json!({
                    "id": m.id,
                    "name": m.name,
                    "reasoning": m.reasoning,
                    "contextWindow": m.context_window,
                    "maxTokens": m.max_tokens,
                    // 思考级别档位随模型不同：`xhigh`/`max` 需要模型在
                    // `thinkingLevelMap` 里声明，部分推理模型还不允许 `off`。
                    // 直接复用 pi-rs 的判定，前端只展示模型真正支持的档位。
                    "thinkingLevels": pi_coding_agent::pi_agent_core::pi_ai_types::get_supported_thinking_levels(&m),
                    "available": registry.has_configured_auth(&m),
                })
            })
            .collect();
        models.sort_by(|a, b| {
            a.get("id")
                .and_then(|v| v.as_str())
                .cmp(&b.get("id").and_then(|v| v.as_str()))
        });
        providers.push(serde_json::json!({ "name": provider, "models": models }));
    }
    Ok(serde_json::json!({ "providers": providers }))
}

// ── Provider API Key（pi-rs `auth.json`）──────────────────────────────────

/// GET /api/agent/auth — 已知 provider 及其凭据状态。
///
/// 只返回状态（`source` / `label`），**不回显密钥原文**。
pub fn get_pi_agent_auth_data() -> Result<serde_json::Value, String> {
    let store = openatrading_core::llm::AgentAuthStore::from_pi_rs();
    let providers = serde_json::to_value(store.providers())
        .map_err(|e| format!("序列化 provider 凭据状态失败: {e}"))?;
    Ok(serde_json::json!({ "providers": providers }))
}

/// POST /api/agent/auth — 写入某个 provider 的 API Key。
pub fn set_pi_agent_api_key_data(
    provider: &str,
    key: &str,
) -> Result<(), openatrading_core::llm::AgentAuthError> {
    openatrading_core::llm::AgentAuthStore::from_pi_rs().set_api_key(provider, key)
}

/// DELETE /api/agent/auth/{provider} — 删除某个 provider 已保存的 API Key。
pub fn delete_pi_agent_api_key_data(
    provider: &str,
) -> Result<(), openatrading_core::llm::AgentAuthError> {
    openatrading_core::llm::AgentAuthStore::from_pi_rs().delete_api_key(provider)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate_mover(plate_id: i64, pcp: f64) -> PlateRankItem {
        PlateRankItem {
            plate_id,
            plate_name: format!("板块{plate_id}"),
            pcp,
            fund_flow: Some(1_000.0),
            rise_count: 1,
            fall_count: 2,
            stay_count: 3,
            limit_up_count: 4,
            core_avg_pcp_rank: Some(5),
            core_avg_pcp_rank_change: Some(1),
            top_n_stocks: PlateLeaderStocks::default(),
            bottom_n_stocks: PlateLeaderStocks::default(),
        }
    }

    #[test]
    fn plate_rankings_keep_top_gainers_and_losers_separate() {
        let mut plates = Vec::new();
        for index in 1_i32..=12 {
            plates.push(plate_mover(i64::from(index), f64::from(index) / 100.0));
            plates.push(plate_mover(
                100 + i64::from(index),
                -f64::from(index) / 100.0,
            ));
        }
        plates.push(plate_mover(1, 0.99));
        plates.push(plate_mover(999, 0.0));

        let rankings = build_plate_rankings(plates, 10, 1_793_070_587);

        assert_eq!(rankings.gainers.len(), 10);
        assert_eq!(rankings.gainers[0].plate_id, 12);
        assert_eq!(rankings.gainers[0].pcp, 0.12);
        assert_eq!(rankings.gainers[0].fund_flow, Some(1_000.0));
        assert_eq!(rankings.gainers[0].rise_count, 1);
        assert_eq!(rankings.gainers[0].limit_up_count, 4);
        assert_eq!(rankings.gainers[0].core_avg_pcp_rank, Some(5));
        assert!(rankings.gainers.iter().all(|plate| plate.pcp > 0.0));
        assert_eq!(rankings.losers.len(), 10);
        assert_eq!(rankings.losers[0].plate_id, 112);
        assert_eq!(rankings.losers[0].pcp, -0.12);
        assert!(rankings.losers.iter().all(|plate| plate.pcp < 0.0));
        assert_eq!(rankings.generated_at, 1_793_070_587);
    }

    #[test]
    fn plate_rankings_return_only_available_directional_items() {
        let rankings = build_plate_rankings(
            vec![
                plate_mover(2, 0.02),
                plate_mover(1, 0.01),
                plate_mover(3, -0.01),
                plate_mover(4, 0.0),
            ],
            10,
            10,
        );

        assert_eq!(rankings.gainers.len(), 2);
        assert_eq!(
            rankings
                .gainers
                .iter()
                .map(|plate| plate.plate_id)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(rankings.losers.len(), 1);
        assert_eq!(rankings.losers[0].plate_id, 3);
    }

    fn ranking_page(code: &str) -> StockRankingPage {
        StockRankingPage {
            items: vec![openatrading_core::api::eastmoney::MarketStock {
                code: code.to_string(),
                symbol: format!("{code}.SZ"),
                name: format!("股票{code}"),
                price: Some(10.0),
                change_percent: Some(1.0),
                turnover_rate: Some(1.0),
                total_market_cap: Some(1_000_000.0),
                float_market_cap: Some(500_000.0),
            }],
            next_offset: None,
        }
    }

    #[tokio::test]
    async fn stock_rankings_use_sina_without_polling_eastmoney() {
        let fallback_calls = std::sync::atomic::AtomicUsize::new(0);
        let result =
            fetch_stock_rankings_with_fallback(async { Ok(ranking_page("300001")) }, async {
                fallback_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(ranking_page("600000"))
            })
            .await;

        let page = match result {
            Ok(page) => page,
            Err((sina_error, eastmoney_error)) => {
                panic!("both sources failed: 新浪={sina_error}; 东方财富={eastmoney_error}")
            }
        };
        assert_eq!(page.items[0].code, "300001");
        assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn stock_rankings_fall_back_to_eastmoney_after_sina_error() {
        let result = fetch_stock_rankings_with_fallback(
            async { Err(anyhow::anyhow!("sina unavailable")) },
            async { Ok(ranking_page("600000")) },
        )
        .await;

        let page = match result {
            Ok(page) => page,
            Err((sina_error, eastmoney_error)) => {
                panic!("both sources failed: 新浪={sina_error}; 东方财富={eastmoney_error}")
            }
        };
        assert_eq!(page.items[0].code, "600000");
    }

    #[tokio::test]
    async fn stock_rankings_report_when_both_sources_fail() {
        let result = fetch_stock_rankings_with_fallback(
            async { Err(anyhow::anyhow!("sina unavailable")) },
            async { Err(anyhow::anyhow!("eastmoney unavailable")) },
        )
        .await;

        let (sina_error, eastmoney_error) = match result {
            Ok(_) => panic!("both failing sources must not report success"),
            Err(errors) => errors,
        };
        assert!(sina_error.to_string().contains("sina unavailable"));
        assert!(eastmoney_error
            .to_string()
            .contains("eastmoney unavailable"));
    }

    #[test]
    fn stock_ranking_freshness_metadata_survives_stale_cache() {
        let stale = annotate_stock_ranking_freshness(serde_json::json!({
            "items": [],
            "next_offset": null,
            "stale": true,
            "generated_at": 123
        }));
        assert_eq!(stale["stale"], true);
        assert_eq!(stale["generated_at"], 123);

        let fresh = annotate_stock_ranking_freshness(serde_json::json!({
            "items": [],
            "next_offset": null
        }));
        assert_eq!(fresh["stale"], false);
        assert!(fresh["generated_at"].as_i64().unwrap_or_default() > 0);
    }

    #[test]
    fn plate_id_must_be_positive() {
        assert!(ensure_positive_plate_id(0).is_err());
        assert!(ensure_positive_plate_id(-1).is_err());
        assert!(ensure_positive_plate_id(1).is_ok());
    }

    #[test]
    fn stock_ranking_limit_is_bounded() {
        assert!(ensure_stock_ranking_limit(1).is_ok());
        assert!(ensure_stock_ranking_limit(500).is_ok());
        assert!(ensure_stock_ranking_limit(0).is_err());
        assert!(ensure_stock_ranking_limit(501).is_err());
    }

    #[test]
    fn component_stock_merges_complete_realtime_quote_fields() {
        let quote = RealtimeQuote {
            symbol: "002080.SZ".to_string(),
            name: "中材科技".to_string(),
            last_px: 35.67,
            px_change: -1.21,
            px_change_rate: -3.2809,
            open_px: 37.5,
            high_px: 37.74,
            low_px: 35.6,
            preclose_px: 36.88,
            amplitude: 5.8026,
            turnover_ratio: 2.1868,
            turnover_volume: 36_696_888.0,
            turnover_value: 1_347_322_899.29,
            market_value: 62_968_446_293.25,
            circulation_value: 59_858_668_241.28,
            pe_rate: 28.96,
            dyn_pe: 24.728,
            dyn_pb_rate: 2.0921,
            volume_ratio: 0.8687,
            circulation_shares: 1_678_123_584.0,
            total_shares: 1_765_305_475.0,
            trade_status: "TRADE".to_string(),
            update_time: 1_793_084_052,
        };
        let mut stock = serde_json::json!({
            "symbol": "002080.SZ",
            "core_flag": 100,
            "desc": "玻璃纤维"
        });

        merge_realtime_quote(&mut stock, &quote)
            .unwrap_or_else(|error| panic!("quote should merge: {error}"));

        assert_eq!(stock["name"], "中材科技");
        assert_eq!(stock["last_px"], 35.67);
        assert_eq!(stock["px_change_rate"], -3.2809);
        assert_eq!(stock["open_px"], 37.5);
        assert_eq!(stock["turnover_ratio"], 2.1868);
        assert_eq!(stock["turnover_value"], 1_347_322_899.29);
        assert_eq!(stock["market_value"], 62_968_446_293.25);
        assert_eq!(stock["dyn_pe"], 24.728);
        assert_eq!(stock["dyn_pb_rate"], 2.0921);
        assert_eq!(stock["core_flag"], 100);
        assert_eq!(stock["desc"], "玻璃纤维");
    }

    #[test]
    fn component_stock_merges_limit_up_fields() {
        let metrics = StockMetrics {
            symbol: "300539.SZ".to_string(),
            stock_chi_name: "横河精密".to_string(),
            change_percent: 0.2,
            price: 19.68,
            turnover_ratio: 0.1144,
            non_restricted_capital: 4_299_386_024.16,
            total_capital: 5_287_566_548.16,
            per: 110.9983,
            limit_up_days: 2,
            last_limit_up: 1_793_066_691,
            limit_status: 1,
            nearly_new_acc_pcp: 0.01,
        };
        let mut stock = serde_json::json!({"symbol": "300539.SZ"});

        merge_limit_up_fields(&mut stock, &metrics)
            .unwrap_or_else(|error| panic!("limit fields should merge: {error}"));

        assert_eq!(stock["limit_up_days"], 2);
        assert_eq!(stock["last_limit_up"], 1_793_066_691);
        assert_eq!(stock["limit_status"], 1);
        assert_eq!(stock["nearly_new_acc_pcp"], 0.01);
    }

    #[test]
    fn component_stock_merges_labels() {
        let labels = vec![StockLabel {
            code: "000333.SZ".to_string(),
            symbol: "美的集团".to_string(),
            label_name: "白马".to_string(),
            label_type: "bai_ma".to_string(),
            description: "业绩稳定且优良的行业龙头公司。".to_string(),
            effect: 1,
        }];
        let mut stock = serde_json::json!({"symbol": "000333.SZ"});

        merge_stock_labels(&mut stock, &labels)
            .unwrap_or_else(|error| panic!("labels should merge: {error}"));

        assert_eq!(stock["labels"][0]["label_name"], "白马");
        assert_eq!(stock["labels"][0]["effect"], 1);
        assert_eq!(
            stock["labels"][0]["description"],
            "业绩稳定且优良的行业龙头公司。"
        );
    }

    fn item(code: &str, name: &str) -> serde_json::Value {
        serde_json::json!({ "code": code, "name": name, "added_at": "2026-01-01T00:00:00+00:00" })
    }

    fn codes(items: &[serde_json::Value]) -> Vec<String> {
        items
            .iter()
            .filter_map(|i| i.get("code").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    }

    #[test]
    fn normalize_watchlist_items_unifies_to_yahoo_and_dedups() {
        // 同一股票以裸数字、交易所前缀、Yahoo 格式三种形式出现，只保留先添加的一条
        let items = vec![
            item("603773", "沃格光电"),
            item("sh600721", "百花医药"),
            item("600519.SS", "贵州茅台"),
            item("603773.SS", "沃格光电(重复)"),
        ];
        let (items, changed) = normalize_watchlist_items(items);
        assert!(changed, "duplicates must be detected");
        assert_eq!(
            codes(&items),
            vec!["603773.SS", "600721.SS", "600519.SS"],
            "格式应统一为 Yahoo 且按 code 去重"
        );
    }

    #[test]
    fn normalize_watchlist_items_keeps_canonical_entries_unchanged() {
        let items = vec![item("600519.SS", "贵州茅台"), item("300308.SZ", "中际旭创")];
        let (items, changed) = normalize_watchlist_items(items);
        assert!(!changed);
        assert_eq!(codes(&items), vec!["600519.SS", "300308.SZ"]);
    }

    #[test]
    fn normalize_watchlist_items_keeps_index_and_stock_apart() {
        // 指数与个股同代码：`000001.SS` 是上证指数、`000001.SZ` 是平安银行。
        // 两条都要原样留下——把指数改写成深市个股就等于自选里凭空换了标的。
        let items = vec![item("000001.SS", "上证指数"), item("000001.SZ", "平安银行")];
        let (items, changed) = normalize_watchlist_items(items);
        assert!(!changed, "canonical index symbols must not be rewritten");
        assert_eq!(codes(&items), vec!["000001.SS", "000001.SZ"]);
    }

    #[test]
    fn normalize_watchlist_code_falls_back_on_non_ashare() {
        // 非 A 股 / 无法推断交易所的输入回退原样，不破坏已有条目
        assert_eq!(normalize_watchlist_code("AAPL"), "AAPL");
        assert_eq!(normalize_watchlist_code("600000.SS"), "600000.SS");
    }

    fn lhb_detail(
        code: &str,
        date: &str,
        reason: &str,
        net: f64,
    ) -> openatrading_core::api::eastmoney::LhbDetail {
        openatrading_core::api::eastmoney::LhbDetail {
            code: code.into(),
            name: "测试股".into(),
            trade_date: format!("{date} 00:00:00"),
            close_price: Some(10.0),
            change_rate: Some(1.0),
            billboard_net_amt: Some(net),
            billboard_buy_amt: Some(net + 10.0),
            billboard_sell_amt: Some(10.0),
            billboard_deal_amt: Some(net.abs() + 20.0),
            accum_amount: Some(1000.0),
            turnover_rate: Some(1.0),
            free_market_cap: Some(100.0),
            explanation: Some(reason.into()),
            d1_chg: None,
            d2_chg: None,
            d5_chg: None,
            d10_chg: None,
        }
    }

    fn lhb_seat(
        code: &str,
        date: &str,
        dept: &str,
    ) -> openatrading_core::api::eastmoney::LhbSeatRecord {
        openatrading_core::api::eastmoney::LhbSeatRecord {
            code: code.into(),
            trade_date: date.into(),
            dept_name: dept.into(),
        }
    }

    #[test]
    fn dragon_tiger_merges_same_day_reasons_and_amounts() {
        let details = vec![
            // 同一只股票同一天多条原因：金额取当日口径，不能把多行金额相加
            lhb_detail(
                "600241",
                "2026-10-21",
                "连续三个交易日内，涨幅偏离值累计达到20%的证券",
                999.0,
            ),
            lhb_detail("600241", "2026-10-21", "日换手率达到20%的前5只证券", 50.0),
            lhb_detail(
                "600241",
                "2026-10-21",
                "日涨幅偏离值达到7%的前5只证券",
                50.0,
            ),
            lhb_detail(
                "000001",
                "2026-10-21",
                "日涨幅偏离值达到7%的前5只证券",
                -30.0,
            ),
        ];
        let seats = vec![
            lhb_seat("600241", "2026-10-21", "华鑫证券上海分公司"),
            lhb_seat("600241", "2026-10-21", "机构专用"),
            lhb_seat("000001", "2026-10-21", "机构专用"),
        ];

        let dataset = build_dragon_tiger_dataset(details, seats);
        assert_eq!(dataset.items.len(), 2, "同一只股票应合并成一行");

        let item = dataset
            .items
            .iter()
            .find(|item| item.detail.code == "600241")
            .unwrap_or_else(|| panic!("600241 should exist"));
        assert_eq!(item.trade_dates, vec!["2026-10-21"]);
        assert_eq!(item.detail.trade_date, "2026-10-21");
        assert_eq!(
            item.detail.billboard_net_amt,
            Some(50.0),
            "同日重复行不能把净买入相加，且不能取跨日累计口径的金额"
        );
        assert_eq!(item.reasons.len(), 3, "重复原因需要去重");
        assert!(item
            .reasons
            .contains(&"日涨幅偏离值达到7%的前5只证券".to_string()));
        assert_eq!(
            item.dept_names,
            vec!["华鑫证券上海分公司".to_string(), "机构专用".to_string()],
            "买卖席位里的营业部应合并到个股上"
        );

        assert_eq!(dataset.depts.first().map(String::as_str), Some("机构专用"));
    }

    #[test]
    fn pi_agent_models_returns_providers_with_models() {
        // pi-rs 内置模型数据在编译期嵌入，注册表必然非空
        let data = get_pi_agent_models_data().unwrap_or_else(|e| panic!("models data: {e}"));
        let providers = data["providers"]
            .as_array()
            .unwrap_or_else(|| panic!("providers array"));
        assert!(!providers.is_empty(), "至少有一个 provider");
        let first = &providers[0];
        assert!(first["name"].is_string());
        let models = first["models"]
            .as_array()
            .unwrap_or_else(|| panic!("models array"));
        assert!(!models.is_empty(), "每个 provider 至少有一个模型");
        let model = &models[0];
        assert!(model["id"].is_string());
        assert!(model["name"].is_string());
        assert!(model["available"].is_boolean());
        // 思考级别必须按模型给出，前端据此过滤下拉选项（与 pi-rs 对齐）
        let levels = model["thinkingLevels"]
            .as_array()
            .unwrap_or_else(|| panic!("thinkingLevels array"));
        assert!(!levels.is_empty(), "每个模型至少支持一个思考级别");
        assert!(
            levels.iter().all(|level| level.is_string()),
            "思考级别是字符串（off/minimal/low/medium/high/xhigh/max）"
        );
    }
}
