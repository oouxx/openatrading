//! Market data extension — A-share trading tools for the agent.
//!
//! This extension registers a set of A-share market-data tools (limit-up
//! boards, realtime quotes, K-line, dragon-tiger list, news telegraph, …)
//! and dispatches their execution to the `openatrading-api` clients via the
//! `HookHandler::handle_tool_call` bridge.
//!
//! The agent runtime collects the registered [`ToolDefinition`]s through
//! `ExtensionRegistry::collect_tools` and routes tool calls whose name
//! matches a registered tool to `handle_tool_call`. The first extension that
//! returns `Some(ToolCallOutput)` wins, so each tool name below is unique.

use anyhow::Context;
use async_trait::async_trait;
use pi_extension_api::{
    ExtensionContext, HookHandler, ToolCallOutput, ToolDefinition, ToolRegistry,
};
use serde_json::{json, Value};

use openatrading_api::cls::ClsClient;
use openatrading_api::cninfo::{CninfoClient, CninfoMarket, CninfoQuery};
use openatrading_api::eastmoney::{
    FundFlowOrder, LhbClient, ReportCategory, SeatFlag, StatsCycle, StockMarketFilter,
    StockRankingOrder, StockRankingRequest,
};
use openatrading_api::market_events::MarketEventsClient;
use openatrading_api::market_overview::MarketOverviewClient;
use openatrading_api::sina::SinaQuoteClient;
use openatrading_api::stock_metrics::StockMetricsClient;
use openatrading_api::stock_pool::StockPoolClient;
use openatrading_api::tencent::{BoardKind, TencentClient};
use openatrading_api::utils::to_yahoo_symbol;
use openatrading_api::xuangubao::{KlinePeriod, PlateRankType, XuanguBaoClient};
use openatrading_api::Client as ApiClient;

/// Market data extension providing A-share market-data tools.
///
/// 交易不在 agent 侧：模拟盘改为用户在 Web/桌面端手动记录
/// （见 `openatrading_core::trade`），因此本扩展无状态，只提供行情/资讯工具。
pub struct MarketDataExtension;

impl MarketDataExtension {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Market-data tool definitions.
    fn market_definitions() -> Vec<ToolDefinition> {
        vec![
            limit_up_tool(),
            limit_down_tool(),
            super_stock_tool(),
            market_overview_tool(),
            yesterday_limit_up_tool(),
            dapan_abnormal_tool(),
            realtime_quote_tool(),
            plates_by_stock_tool(),
            market_trend_tool(),
            plate_abnormal_tool(),
            plate_rankings_tool(),
            plate_detail_tool(),
            kline_tool(),
            market_indicators_tool(),
            market_pcp_distribution_tool(),
            fund_flow_tool(),
            stock_data_tool(),
            stock_labels_tool(),
            security_type_tool(),
            telegraph_tool(),
            telegraph_allday_tool(),
            all_day_events_tool(),
            auction_quotes_tool(),
            lhb_detail_tool(),
            lhb_combined_tool(),
            lhb_active_yyb_tool(),
            reports_tool(),
            stock_reports_tool(),
            report_detail_tool(),
            search_stocks_tool(),
            order_book_tool(),
            stock_rankings_tool(),
            broken_board_pool_tool(),
            stock_fund_flow_ranking_tool(),
            stock_fund_flow_history_tool(),
            board_fund_flow_ranking_tool(),
            announcements_tool(),
            index_quotes_tool(),
            lhb_stock_seat_tool(),
            lhb_stock_statistic_tool(),
        ]
    }

    /// Dispatch a tool call to the matching handler.
    ///
    /// Returns `Some(output)` when `tool_name` is handled by this extension,
    /// `None` otherwise (so other extensions / built-ins can handle it).
    async fn dispatch(&self, tool_name: &str, params: Value) -> Option<ToolCallOutput> {
        let result: Result<serde_json::Value, String> = match tool_name {
            "get_limit_up" => {
                call(|| async { StockPoolClient::new().fetch_limit_up().await }).await
            }
            "get_limit_down" => {
                call(|| async { StockPoolClient::new().fetch_limit_down().await }).await
            }
            "get_super_stock" => {
                call(|| async { StockPoolClient::new().fetch_super_stock().await }).await
            }
            "get_market_overview" => {
                call(|| async { MarketOverviewClient::new().fetch_market_overview().await }).await
            }
            "get_yesterday_limit_up" => {
                call(|| async { StockPoolClient::new().fetch_yesterday_limit_up().await }).await
            }
            "get_dapan_abnormal" => {
                call(|| async { XuanguBaoClient::new().fetch_dapan_abnormal().await }).await
            }
            "get_realtime_quote" => {
                let symbol = str_arg(&params, "symbol");
                call(|| async move { XuanguBaoClient::new().fetch_realtime(&symbol).await }).await
            }
            "get_plates_by_stock" => {
                let symbol = str_arg(&params, "symbol");
                call(|| async move { LhbClient::new().stock_boards(&symbol).await }).await
            }
            "get_market_trend" => {
                let symbol = str_arg(&params, "symbol");
                call(|| async move { XuanguBaoClient::new().fetch_market_trend(&symbol).await })
                    .await
            }
            "get_plate_abnormal" => {
                let count = parse_usize_arg(&params, "count", 30, 500);
                match count {
                    Ok(count) => {
                        call(|| async move {
                            MarketEventsClient::new().fetch_plate_abnormal(count).await
                        })
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            "get_plate_rankings" => {
                let rank_type = parse_rank_type(&str_arg(&params, "type"));
                let limit = parse_usize_arg(&params, "limit", 10, 50);
                match (rank_type, limit) {
                    (Ok(rank_type), Ok(limit)) => {
                        let kinds = match rank_type {
                            PlateRankType::All => vec![BoardKind::Industry, BoardKind::Concept],
                            PlateRankType::Industry => vec![BoardKind::Industry],
                            PlateRankType::Concept | PlateRankType::Style => {
                                vec![BoardKind::Concept]
                            }
                        };
                        call(|| async move {
                            let client = TencentClient::new();
                            let mut gainers = Vec::new();
                            let mut losers = Vec::new();
                            for kind in kinds {
                                let (up, down) = tokio::try_join!(
                                    client.board_rankings(kind, StockRankingOrder::Gainers, limit),
                                    client.board_rankings(kind, StockRankingOrder::Losers, limit),
                                )?;
                                gainers.extend(up);
                                losers.extend(down);
                            }
                            Ok::<_, anyhow::Error>(json!({
                                "gainers": gainers,
                                "losers": losers,
                            }))
                        })
                        .await
                    }
                    (Err(error), _) | (_, Err(error)) => Err(error),
                }
            }
            "get_plate_detail" => {
                let code = {
                    let from_code = str_arg(&params, "code");
                    if from_code.is_empty() {
                        str_arg(&params, "plate_id")
                    } else {
                        from_code
                    }
                };
                if code.trim().is_empty() {
                    return Some(ToolCallOutput {
                        content: vec![json!({ "type": "text", "text": "缺少板块代码" })],
                        details: None,
                        is_error: true,
                        terminate: None,
                    });
                }
                call(|| async move {
                    let rows = if code.trim().to_ascii_lowercase().starts_with("pt") {
                        serde_json::to_value(
                            TencentClient::new().board_constituents(&code, 200).await?,
                        )?
                    } else {
                        serde_json::to_value(
                            LhbClient::new().board_constituents(&code, 200).await?,
                        )?
                    };
                    Ok::<_, anyhow::Error>(rows)
                })
                .await
            }
            "get_kline" => {
                let symbol = str_arg(&params, "symbol");
                let period = match str_arg(&params, "period").as_str() {
                    "Minute" => KlinePeriod::Minute,
                    "Week" => KlinePeriod::Week,
                    "Month" => KlinePeriod::Month,
                    _ => KlinePeriod::Day,
                };
                let count = params
                    .get("count")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(100)
                    .min(500) as u32;
                call(|| async move {
                    XuanguBaoClient::new()
                        .fetch_kline(&symbol, period, count)
                        .await
                })
                .await
            }
            "get_market_indicators" => {
                call(|| async {
                    MarketOverviewClient::new()
                        .fetch_market_indicator_line()
                        .await
                })
                .await
            }
            "get_market_pcp_distribution" => {
                call(|| async {
                    MarketOverviewClient::new()
                        .fetch_market_pcp_distribution()
                        .await
                })
                .await
            }
            "get_fund_flow" => {
                let codes = parse_codes_arg(&params, "codes");
                let day_count = parse_usize_arg(&params, "day_count", 5, 30);
                match (codes, day_count) {
                    (Ok(codes), Ok(day_count)) => {
                        call(|| async move {
                            let refs = codes.iter().map(String::as_str).collect::<Vec<_>>();
                            let data = XuanguBaoClient::new()
                                .fetch_fund_flow_batch(&refs, day_count)
                                .await?;
                            Ok::<_, anyhow::Error>(
                                data.into_iter()
                                    .collect::<std::collections::BTreeMap<_, _>>(),
                            )
                        })
                        .await
                    }
                    (Err(error), _) | (_, Err(error)) => Err(error),
                }
            }
            "get_stock_data" => {
                let codes = parse_codes_arg(&params, "codes");
                match codes {
                    Ok(codes) => {
                        call(|| async move {
                            let refs = codes.iter().map(String::as_str).collect::<Vec<_>>();
                            let data = StockMetricsClient::new().fetch_stock_data(&refs).await?;
                            Ok::<_, anyhow::Error>(
                                data.into_iter()
                                    .collect::<std::collections::BTreeMap<_, _>>(),
                            )
                        })
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            "get_stock_labels" => {
                let codes = parse_codes_arg(&params, "codes");
                match codes {
                    Ok(codes) => {
                        call(|| async move {
                            let refs = codes.iter().map(String::as_str).collect::<Vec<_>>();
                            let data = StockMetricsClient::new().fetch_stock_labels(&refs).await?;
                            Ok::<_, anyhow::Error>(
                                data.into_iter()
                                    .collect::<std::collections::BTreeMap<_, _>>(),
                            )
                        })
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            "get_security_type" => {
                let symbol = str_arg(&params, "symbol");
                call(|| async move { XuanguBaoClient::new().fetch_security_type(&symbol).await })
                    .await
            }
            "get_telegraph" => {
                let category = str_arg(&params, "category");
                call(|| async move { ClsClient::new().fetch_telegraph(&category, None, 20).await })
                    .await
            }
            "get_telegraph_allday" => {
                call(|| async { ClsClient::new().fetch_telegraph_allday("").await }).await
            }
            "get_all_day_events" => {
                call(|| async { MarketEventsClient::new().fetch_all_day_events().await }).await
            }
            "get_auction_quotes" => {
                let codes_str = str_arg(&params, "codes");
                let codes: Vec<&str> = codes_str
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if codes.is_empty() {
                    Err("codes 不能为空".to_string())
                } else {
                    let client = SinaQuoteClient::new();
                    call(|| async move { client.fetch_quotes(&codes).await }).await
                }
            }
            "get_lhb_detail" => {
                let start_date = str_arg(&params, "start_date");
                let end_date = str_arg(&params, "end_date");
                call(|| async move { LhbClient::new().lhb_detail(&start_date, &end_date).await })
                    .await
            }
            "get_lhb_combined" => {
                let start_date = str_arg(&params, "start_date");
                let end_date = str_arg(&params, "end_date");
                call(|| async move { LhbClient::new().lhb_combined(&start_date, &end_date).await })
                    .await
            }
            "get_lhb_active_yyb" => {
                let start_date = str_arg(&params, "start_date");
                let end_date = str_arg(&params, "end_date");
                call(|| async move {
                    LhbClient::new()
                        .lhb_active_yyb(&start_date, &end_date)
                        .await
                })
                .await
            }
            "get_reports" => {
                let category = str_arg(&params, "category");
                let page = params
                    .get("page")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(1) as u32;
                let size = params
                    .get("size")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(20) as u32;
                let cat = match category.as_str() {
                    "macresearch" => ReportCategory::MacroResearch,
                    "brokerreport" => ReportCategory::BrokerReport,
                    "industry" => ReportCategory::Industry,
                    "stock" => ReportCategory::Stock,
                    _ => ReportCategory::StrategyReport,
                };
                call(|| async move { LhbClient::new().reports(cat, page, size).await }).await
            }
            "get_stock_reports" => {
                let page = params
                    .get("page")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(1) as u32;
                let size = params
                    .get("size")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(20) as u32;
                call(|| async move { LhbClient::new().stock_reports(page, size).await }).await
            }
            "get_report_detail" => {
                let info_code = str_arg(&params, "info_code");
                let category = str_arg(&params, "category");
                let cat = match category.as_str() {
                    "macresearch" => ReportCategory::MacroResearch,
                    "brokerreport" => ReportCategory::BrokerReport,
                    "industry" => ReportCategory::Industry,
                    "stock" => ReportCategory::Stock,
                    _ => ReportCategory::StrategyReport,
                };
                call(|| async move { LhbClient::new().report_detail(&info_code, cat).await }).await
            }
            "search_stocks" => {
                let keyword = str_arg(&params, "keyword");
                if keyword.trim().is_empty() {
                    Err("keyword 不能为空".to_string())
                } else {
                    call(|| async move { LhbClient::new().search_stocks(&keyword).await }).await
                }
            }
            "get_order_book" => {
                let symbol = str_arg(&params, "symbol");
                if symbol.trim().is_empty() {
                    Err("symbol 不能为空".to_string())
                } else {
                    call(|| async move { ApiClient::new().fetch_order_book(&symbol).await }).await
                }
            }
            "get_stock_rankings" => {
                let parsed = (|| -> Result<StockRankingRequest, String> {
                    let order = parse_optional::<StockRankingOrder>(
                        &params,
                        "order",
                        StockRankingOrder::Gainers,
                    )?;
                    let market = parse_optional::<StockMarketFilter>(
                        &params,
                        "market",
                        StockMarketFilter::All,
                    )?;
                    let exclude_st = parse_bool_arg(&params, "exclude_st", false);
                    let offset = parse_nonnegative_arg(&params, "offset", 0, 10_000)?;
                    let limit = parse_usize_arg(&params, "limit", 20, 100)?;
                    Ok(StockRankingRequest {
                        order,
                        market,
                        exclude_st,
                        offset,
                        limit,
                    })
                })();
                match parsed {
                    Ok(request) => {
                        call(|| async move {
                            let sina = SinaQuoteClient::new();
                            match sina.stock_rankings(request).await {
                                Ok(page) => Ok(page),
                                Err(primary) => LhbClient::new()
                                    .stock_rankings(request)
                                    .await
                                    .map_err(|fallback| {
                                        anyhow::Error::msg(format!(
                                            "新浪排行失败: {primary}; 东财回退失败: {fallback}"
                                        ))
                                    }),
                            }
                        })
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            "get_broken_board_pool" => {
                call(|| async { StockPoolClient::new().fetch_broken_board_pool().await }).await
            }
            "get_stock_fund_flow_ranking" => {
                let order =
                    parse_optional::<FundFlowOrder>(&params, "order", FundFlowOrder::Inflow);
                let limit = parse_usize_arg(&params, "limit", 20, 100);
                match (order, limit) {
                    (Ok(order), Ok(limit)) => {
                        call(|| async move {
                            let sina = SinaQuoteClient::new();
                            match sina.stock_fund_flow_ranking(order, limit).await {
                                Ok(rows) => Ok(rows),
                                Err(primary) => LhbClient::new()
                                    .stock_fund_flow_ranking(order, limit)
                                    .await
                                    .map_err(|fallback| {
                                        anyhow::Error::msg(format!(
                                        "新浪资金流排行失败: {primary}; 东财回退失败: {fallback}"
                                    ))
                                    }),
                            }
                        })
                        .await
                    }
                    (Err(error), _) | (_, Err(error)) => Err(error),
                }
            }
            "get_stock_fund_flow_history" => {
                let symbol = str_arg(&params, "symbol");
                let days = parse_usize_arg(&params, "days", 20, 20);
                match (symbol.trim().is_empty(), days) {
                    (true, _) => Err("symbol 不能为空".to_string()),
                    (_, Err(error)) => Err(error),
                    (false, Ok(days)) => {
                        call(|| async move {
                            let rows =
                                match SinaQuoteClient::new().individual_fund_flow(&symbol).await {
                                    Ok(rows) => rows,
                                    Err(primary) => LhbClient::new()
                                        .individual_fund_flow(&symbol)
                                        .await
                                        .map_err(|fallback| {
                                            anyhow::Error::msg(format!(
                                        "新浪资金流历史失败: {primary}; 东财回退失败: {fallback}"
                                    ))
                                        })?,
                                };
                            let start = rows.len().saturating_sub(days);
                            Ok::<_, anyhow::Error>(rows[start..].to_vec())
                        })
                        .await
                    }
                }
            }
            "get_board_fund_flow_ranking" => {
                let kind = parse_board_kind(&params);
                let order =
                    parse_optional::<FundFlowOrder>(&params, "order", FundFlowOrder::Inflow);
                let limit = parse_usize_arg(&params, "limit", 20, 50);
                match (kind, order, limit) {
                    (Ok(kind), Ok(order), Ok(limit)) => {
                        call(|| async move {
                            TencentClient::new()
                                .board_money_flow_ranking(kind, order, limit)
                                .await
                        })
                        .await
                    }
                    (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => Err(error),
                }
            }
            "get_announcements" => {
                let parsed = (|| -> Result<CninfoQuery, String> {
                    let symbol = str_arg(&params, "symbol");
                    let keyword = str_arg(&params, "keyword");
                    let market =
                        parse_optional::<CninfoMarket>(&params, "market", CninfoMarket::Szse)?;
                    let page_size = parse_usize_arg(&params, "page_size", 30, 100)?;
                    let max_pages = parse_usize_arg(&params, "max_pages", 2, 20)?;
                    let start_date = str_arg(&params, "start_date");
                    let end_date = str_arg(&params, "end_date");

                    let mut query = CninfoQuery::new(symbol)
                        .market(market)
                        .page_size(page_size)
                        .max_pages(max_pages);
                    if !keyword.trim().is_empty() {
                        query = query.keyword(keyword);
                    }
                    if !start_date.trim().is_empty() || !end_date.trim().is_empty() {
                        let start = if start_date.trim().is_empty() {
                            query.start_date.clone()
                        } else {
                            start_date
                        };
                        let end = if end_date.trim().is_empty() {
                            query.end_date.clone()
                        } else {
                            end_date
                        };
                        query = query.date_range(start, end);
                    }
                    Ok(query)
                })();
                match parsed {
                    Ok(query) => {
                        call(|| async move { CninfoClient::new().announcements(&query).await })
                            .await
                    }
                    Err(error) => Err(error),
                }
            }
            "get_index_quotes" => {
                call(|| async {
                    XuanguBaoClient::new()
                        .fetch_market_real(&["000001.SS", "399001.SZ", "399006.SZ"])
                        .await
                })
                .await
            }
            "get_lhb_stock_seat" => {
                let symbol = str_arg(&params, "symbol");
                let code = to_yahoo_symbol(&symbol).map(|value| {
                    let code = value.split_once('.').map(|(code, _)| code.to_string());
                    code.unwrap_or(value)
                });
                let date = str_arg(&params, "date");
                let side = parse_seat_flag(&params);
                match (code, date.trim().is_empty(), side) {
                    (Err(error), _, _) => Err(error.to_string()),
                    (Ok(_), true, _) => Err("date 不能为空（YYYYMMDD）".to_string()),
                    (Ok(_), _, Err(error)) => Err(error),
                    (Ok(code), false, Ok(side)) => call(|| async move {
                        LhbClient::new().lhb_stock_seat(&code, &date, side).await
                    })
                    .await,
                }
            }
            "get_lhb_stock_statistic" => {
                let cycle = parse_stats_cycle(&params);
                match cycle {
                    Ok(cycle) => {
                        call(|| async move { LhbClient::new().lhb_stock_statistic(cycle).await })
                            .await
                    }
                    Err(error) => Err(error),
                }
            }
            _ => return None,
        };

        Some(match result {
            Ok(value) => ToolCallOutput {
                content: vec![
                    json!({ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default() }),
                ],
                details: None,
                is_error: false,
                terminate: None,
            },
            Err(err) => {
                tracing::warn!(tool = tool_name, error = %err, "market tool failed");
                ToolCallOutput {
                    content: vec![json!({ "type": "text", "text": err })],
                    details: None,
                    is_error: true,
                    terminate: None,
                }
            }
        })
    }
}

impl Default for MarketDataExtension {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HookHandler for MarketDataExtension {
    fn name(&self) -> &'static str {
        "openatrading-market"
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        for def in Self::market_definitions() {
            registry.register(&def.name.clone(), def);
        }
    }

    async fn handle_tool_call(
        &self,
        tool_name: &str,
        params: Value,
        _ctx: &ExtensionContext,
        _invocation: &pi_extension_api::ToolInvocation,
    ) -> Option<ToolCallOutput> {
        self.dispatch(tool_name, params).await
    }
}

// ─── Tool definition builders ───────────────────────────────────────────────

fn limit_up_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_limit_up".into(),
        label: Some("涨停板".into()),
        description: "获取今日涨停股票完整列表。每只股票包含：代码(symbol)、名称(stock_chi_name)、现价、涨跌幅、\
            连板天数(limit_up_days)、首次/最后封板时间、炸板次数、换手率、总市值、涨停原因(surge_reason)等。\
            用法：与 get_yesterday_limit_up 对比得出连板晋级率，构建连板天梯，计算炸板率。".into(),
        prompt_guidelines: Some(vec![
            "盘前/盘中调用以判断市场连板强度与封板质量".into(),
            "结合 get_yesterday_limit_up 计算晋级率（>50% 强势，<30% 退潮）".into(),
        ]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn limit_down_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_limit_down".into(),
        label: Some("跌停板".into()),
        description:
            "获取今日跌停股票列表。包含代码、名称、连跌天数(limit_down_days)、最后封板时间、开板次数、换手率和市值等。\
            用法：判断市场亏钱效应与恐慌程度——跌停数/昨日涨停数 = 亏钱效应比率。"
                .into(),
        prompt_guidelines: Some(vec!["用于识别退潮与系统性风险信号".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn super_stock_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_super_stock".into(),
        label: Some("强势股".into()),
        description: "获取强势股列表（未涨停但走势强劲的个股）。数据结构与涨停列表相同。\
            用法：结合 get_realtime_quote 判断是否有封板潜力（换手、量比、涨幅）。"
            .into(),
        prompt_guidelines: Some(vec!["用于发现潜在涨停候选与盘中异动".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn market_overview_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_market_overview".into(),
        label: Some("市场全景".into()),
        description:
            "获取市场全景概览：上涨家数、下跌家数、涨停家数、跌停家数、炸板率、市场温度(0~100)、\
            昨日涨停今日平均涨幅。市场温度采用乐咕活跃度（涨跌宽度代理）。\
            用法：首先调用，快速判断市场整体强弱——温度>60且炸板率<0.2为强势。"
                .into(),
        prompt_guidelines: Some(vec!["每次市场分析的第一步，用于定调整体情绪".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn yesterday_limit_up_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_yesterday_limit_up".into(),
        label: Some("昨日涨停".into()),
        description:
            "获取昨日涨停股票列表及今日表现。用法：与今日涨停对比计算连板晋级率、构建连板天梯、\
            判断亏钱效应与溢价率。"
                .into(),
        prompt_guidelines: Some(vec!["用于连板梯队分析与晋级率计算".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn dapan_abnormal_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_dapan_abnormal".into(),
        label: Some("大盘异动".into()),
        description: "获取大盘异动事件（全市场级别的异常波动）。包含异动类型、触发板块、时间戳。\
            用法：检测系统性风险——大盘异动频发 = 市场不稳定，应降低仓位或回避。"
            .into(),
        prompt_guidelines: Some(vec!["用于识别系统性风险".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn realtime_quote_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_realtime_quote".into(),
        label: Some("实时行情".into()),
        description: "获取单只股票的实时行情：现价、涨跌幅、开高低、振幅、换手率、量比、市值、市盈率、市净率。\
            用法：查看涨停候选股的实时盘口——换手率适中(5-15%)+量比>2 = 活跃。".into(),
        prompt_guidelines: Some(vec!["分析个股盘口强弱时使用".into()]),
        parameters: Some(str_schema(&[(
            "symbol",
            "股票代码，如 600519.SS",
        )])),
        ..Default::default()
    }
}

fn plates_by_stock_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_plates_by_stock".into(),
        label: Some("个股所属板块".into()),
        description: "获取指定股票所属的所有概念/行业板块，及每个板块的当前涨跌幅。\
            用法：判断涨停股的板块效应——所属板块涨幅>2%且有其他涨停股 = 板块助攻。"
            .into(),
        prompt_guidelines: Some(vec!["判断板块效应与主线持续性".into()]),
        parameters: Some(str_schema(&[("symbol", "股票代码，如 600519.SS")])),
        ..Default::default()
    }
}

fn market_trend_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_market_trend".into(),
        label: Some("分时走势".into()),
        description: "获取个股分时走势数据（日内价格+成交量序列）。\
            用法：分析盘中走势形态——均价线上方运行 = 强势；多次回踩均价线不破 = 有支撑。"
            .into(),
        prompt_guidelines: Some(vec!["分析日内走势形态时使用".into()]),
        parameters: Some(str_schema(&[("symbol", "股票代码，如 600519.SS")])),
        ..Default::default()
    }
}

fn plate_abnormal_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_plate_abnormal".into(),
        label: Some("板块异动".into()),
        description: "获取当日板块异动聚合：板块涨跌幅、主力净流入、异动总次数、最活跃个股及方向、异动类型统计。\
            用法：发现资金攻击方向——异动次数持续靠前且资金净流入的板块可能形成主线。"
            .into(),
        prompt_guidelines: Some(vec!["用于发现资金主线与轮动节奏".into()]),
        parameters: Some(str_schema(&[("count", "返回条数，默认30")])),
        ..Default::default()
    }
}

fn plate_rankings_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_plate_rankings".into(),
        label: Some("板块涨跌榜".into()),
        description: "获取板块涨幅榜和跌幅榜，返回板块代码、名称、涨跌幅、5日/20日涨幅、领涨股。type 可选 0=全部、1=概念、2=行业、3=风格（当前按概念口径返回）。".into(),
        prompt_guidelines: Some(vec![
            "分析市场主线、板块轮动与资金聚焦方向时优先使用".into(),
            "涨幅榜和跌幅榜应分别解读，不要把 0% 板块混入任一侧".into(),
        ]),
        parameters: Some(mixed_str_schema(
            &[],
            &[
                ("type", "板块分类：0=全部（默认）、1=概念、2=行业、3=风格"),
                ("limit", "每侧返回数量，默认10，最大50"),
            ],
        )),
        ..Default::default()
    }
}

fn plate_detail_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_plate_detail".into(),
        label: Some("板块成分股".into()),
        description: "获取板块成分股，返回代码、名称、现价、涨跌幅、换手率、市盈率、市值等。支持腾讯代码（pt...）和东财 BK 代码，可直接使用 get_plate_rankings / get_plates_by_stock 返回的 code。".into(),
        prompt_guidelines: Some(vec!["从板块排行下钻到成分股时使用".into()]),
        parameters: Some(str_schema(&[("code", "板块代码，如 pt01801881 或 BK0477")])),
        ..Default::default()
    }
}

fn market_indicators_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_market_indicators".into(),
        label: Some("市场指标快照".into()),
        description:
            "获取当前最新市场指标快照：涨跌家数、涨跌停、炸板家数/比例、市场温度和昨日涨停平均涨幅。公开源暂无原生分时序列，返回单点时点。"
                .into(),
        prompt_guidelines: Some(vec!["分析盘中市场宽度和情绪变化时使用".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn market_pcp_distribution_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_market_pcp_distribution".into(),
        label: Some("涨跌幅分布".into()),
        description: "获取全市场涨跌幅档位分布（buckets 键 10/7/5/3/1/0/-1/-3/-5/-7/-10 分别对应各涨跌幅区间）、涨跌停数量、ST 涨跌停、停牌和总股票数。".into(),
        prompt_guidelines: Some(vec!["判断市场赚钱效应和涨跌幅结构时使用".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn fund_flow_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_fund_flow".into(),
        label: Some("资金流向".into()),
        description: "批量获取股票最近若干交易日资金流。上游中间指标列为厂商定义，工具按原顺序返回，不臆造主力/大单等列名。".into(),
        prompt_guidelines: Some(vec!["分析个股连续资金流变化时使用".into()]),
        parameters: Some(mixed_str_schema(
            &[("codes", "逗号分隔的股票代码，如 000001.SZ,600519.SS")],
            &[("day_count", "返回交易日数量，默认5，最大30")],
        )),
        ..Default::default()
    }
}

fn stock_data_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_stock_data".into(),
        label: Some("股票指标".into()),
        description:
            "批量获取股票价格、涨跌幅、换手率、流通/总市值、PE、连板天数、最新涨停时间和涨停状态(limit_status: 1=涨停/-1=跌停/2=炸板/0=正常)。"
                .into(),
        prompt_guidelines: Some(vec!["补充连板、市值和涨停时间等个股指标时使用".into()]),
        parameters: Some(str_schema(&[(
            "codes",
            "逗号分隔的股票代码，如 000001.SZ,600519.SS",
        )])),
        ..Default::default()
    }
}

fn stock_labels_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_stock_labels".into(),
        label: Some("股票标签".into()),
        description: "批量获取组合标签：风险警示、新股、破净、停牌/无成交、当前所属行业/概念板块。包含标签名称、类型、说明和 effect 方向编码。".into(),
        prompt_guidelines: Some(vec!["识别 ST、破净、新股、停牌和板块归属时使用".into()]),
        parameters: Some(str_schema(&[(
            "codes",
            "逗号分隔的股票代码，如 000001.SZ,600519.SS",
        )])),
        ..Default::default()
    }
}

fn security_type_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_security_type".into(),
        label: Some("证券类型".into()),
        description: "获取证券的市场类型、证券类型和子类型元数据，例如股票、指数、ETF。".into(),
        prompt_guidelines: Some(vec!["需要确认证券类别时使用".into()]),
        parameters: Some(str_schema(&[("symbol", "证券代码，如 000001.SS")])),
        ..Default::default()
    }
}

fn kline_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_kline".into(),
        label: Some("K线".into()),
        description: "获取个股历史K线数据（OHLCV）。支持日线、周线、月线、分钟线。\
            每根K线包含：时间戳、开高低收、成交量、涨跌幅。用法：查看技术形态——突破前高、均线支撑、量价配合。".into(),
        prompt_guidelines: Some(vec!["技术形态分析时使用，周期参数用枚举值".into()]),
        parameters: Some(str_schema(&[
            ("symbol", "股票代码，如 600519.SS"),
            (
                "period",
                "K线周期：Minute(分钟), Day(日线), Week(周线), Month(月线)",
            ),
            ("count", "返回K线数量，默认100"),
        ])),
        ..Default::default()
    }
}

fn telegraph_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_telegraph".into(),
        label: Some("财联社电报".into()),
        description:
            "获取财联社分类电报（最新N条）。category 可选值：\"\"(全部)、\"stock\"(股市)、\
            \"macro\"(宏观)、\"industry\"(行业)、\"company\"(公司)。用法：扫描突发新闻与政策消息。"
                .into(),
        prompt_guidelines: Some(vec!["捕捉突发新闻与事件驱动".into()]),
        parameters: Some(str_schema(&[(
            "category",
            "分类，可选 '' 'stock' 'macro' 'industry' 'company'",
        )])),
        ..Default::default()
    }
}

fn telegraph_allday_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_telegraph_allday".into(),
        label: Some("全天电报".into()),
        description: "获取财联社当天 00:00 至当前的全部电报（全部分类，自动翻页）。用法：盘后复盘时按时间线梳理事件脉络。".into(),
        prompt_guidelines: Some(vec!["盘后复盘梳理全天事件".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn all_day_events_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_all_day_events".into(),
        label: Some("全天异动".into()),
        description: "获取今日个股盘口异动（22 类：火箭发射、大笔买入、封涨停板、打开涨停板、60日新高等）及板块异动聚合。\
            个股事件按时间倒序，板块按异动总次数降序。用法：盘中/盘后复盘资金异动与板块联动。"
            .into(),
        prompt_guidelines: Some(vec!["复盘全天异动时间线".into()]),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn auction_quotes_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_auction_quotes".into(),
        label: Some("集合竞价".into()),
        description: "获取指定股票的集合竞价实时数据（9:15-9:25）。每只股票包含：代码、名称、前收盘价、\
            竞价撮合价、涨跌幅、买卖一价量、累计撮合量额、数据时间。用法：竞价期判断开盘方向，支持批量查询。".into(),
        prompt_guidelines: Some(vec!["竞价期(9:15-9:25)调用判断开盘方向".into()]),
        parameters: Some(str_schema(&[(
            "codes",
            "逗号分隔的股票代码，如 000001,600519",
        )])),
        ..Default::default()
    }
}

fn lhb_detail_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_lhb_detail".into(),
        label: Some("龙虎榜明细".into()),
        description: "获取龙虎榜明细数据。包含上榜股票、买入/卖出营业部、买卖金额、净买入等。\
            用法：判断主力动向——知名游资买入 = 短线看多信号。日期格式 YYYYMMDD。"
            .into(),
        prompt_guidelines: Some(vec!["分析主力与游资动向".into()]),
        parameters: Some(str_schema(&[
            ("start_date", "起始日期，如 20260615"),
            ("end_date", "结束日期，如 20260615"),
        ])),
        ..Default::default()
    }
}

fn lhb_combined_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_lhb_combined".into(),
        label: Some("龙虎榜合并".into()),
        description:
            "获取龙虎榜合并数据（按股票汇总买卖席位）。直接显示每只股票的总买入额、总卖出额、\
            净买入额、上榜营业部数量。用法：快速扫描当日龙虎榜——净买入前10、知名席位动向。"
                .into(),
        prompt_guidelines: Some(vec!["快速扫描龙虎榜净买入排名".into()]),
        parameters: Some(str_schema(&[
            ("start_date", "起始日期，如 20260615"),
            ("end_date", "结束日期，如 20260615"),
        ])),
        ..Default::default()
    }
}

fn reports_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_reports".into(),
        label: Some("研究报告".into()),
        description: "获取东方财富研究报告列表。支持分类：strategyreport(策略报告)、macresearch(宏观研究)、\
            brokerreport(券商晨报)、industry(行业研报)、stock(个股研报)。\
            返回报告标题、作者、机构、发布日期等。注意：个股研报请用 get_stock_reports（含盈利预测）。".into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "category": {
                    "type": "string",
                    "description": "研报分类：strategyreport/macresearch/brokerreport/industry/stock",
                    "default": "strategyreport"
                },
                "page": {
                    "type": "integer",
                    "description": "页码，从1开始",
                    "default": 1
                },
                "size": {
                    "type": "integer",
                    "description": "每页条数",
                    "default": 20
                }
            },
            "required": []
        })),
        ..Default::default()
    }
}

fn stock_reports_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_stock_reports".into(),
        label: Some("个股研报".into()),
        description: "获取东方财富个股研报列表（含盈利预测）。返回股票名称、代码、机构、评级、            盈利预测(EPS/PE)、评级变动等。用法：分析机构对特定个股的观点变化，            结合盈利预测判断业绩趋势。".into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "page": {
                    "type": "integer",
                    "description": "页码，从1开始",
                    "default": 1
                },
                "size": {
                    "type": "integer",
                    "description": "每页条数",
                    "default": 20
                }
            },
            "required": []
        })),
        ..Default::default()
    }
}

fn report_detail_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_report_detail".into(),
        label: Some("研报详情".into()),
        description: "获取东方财富研报详情，返回 PDF 下载链接和纯文本正文摘要（description）。\
            需要提供 info_code（从 get_reports/get_stock_reports 返回的 encodeUrl 或 infoCode）\
            和 category（研报分类）。注意：industry 分类传 infoCode，其余非个股分类传 encodeUrl。"
            .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "info_code": {
                    "type": "string",
                    "description": "研报 infoCode（个股研报）或 encodeUrl（非个股研报）"
                },
                "category": {
                    "type": "string",
                    "description": "研报分类：strategyreport/macresearch/brokerreport/industry/stock"
                }
            },
            "required": ["info_code", "category"]
        })),
        ..Default::default()
    }
}

fn lhb_active_yyb_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_lhb_active_yyb".into(),
        label: Some("活跃营业部".into()),
        description:
            "获取近期活跃营业部排名。包含营业部名称、上榜次数、买入总额、卖出总额、跟投胜率等。\
            用法：识别当前活跃的游资席位——跟投胜率高的席位 = 正向跟随信号。日期格式 YYYYMMDD。"
                .into(),
        prompt_guidelines: Some(vec!["识别活跃游资席位与跟随信号".into()]),
        parameters: Some(str_schema(&[
            ("start_date", "起始日期，如 20260615"),
            ("end_date", "结束日期，如 20260615"),
        ])),
        ..Default::default()
    }
}

fn search_stocks_tool() -> ToolDefinition {
    ToolDefinition {
        name: "search_stocks".into(),
        label: Some("搜索证券".into()),
        description:
            "按名称或代码搜索沪深京、指数、基金、债券等证券，返回 code、name、symbol、kind。\
            用法：调用其他行情工具前，先用它把名称或模糊代码解析成规范 Yahoo symbol。"
                .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "keyword": { "type": "string", "description": "名称或代码，如 贵州茅台、600519、上证指数" }
            },
            "required": ["keyword"]
        })),
        ..Default::default()
    }
}

fn order_book_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_order_book".into(),
        label: Some("五档盘口".into()),
        description: "获取单只沪深 A 股的买卖五档盘口、最新价、涨跌幅、成交量与成交额。\
            用法：观察短线承接、封单和抛压时使用。"
            .into(),
        parameters: Some(str_schema(&[("symbol", "股票代码，如 600519.SS")])),
        ..Default::default()
    }
}

fn stock_rankings_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_stock_rankings".into(),
        label: Some("全市场排行".into()),
        description:
            "获取全市场个股涨幅/跌幅排行（新浪主源，东财自动回退），支持主板/创业板/科创板过滤、\n            排除 ST 和分页。用法：快速扫描当日领涨领跌、筛选候选股。"
                .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "order": { "type": "string", "description": "gainers(涨幅榜) / losers(跌幅榜)", "default": "gainers" },
                "market": { "type": "string", "description": "all/main/chinext/star", "default": "all" },
                "exclude_st": { "type": "boolean", "description": "是否排除 ST 股票", "default": false },
                "offset": { "type": "integer", "description": "分页偏移，默认 0", "default": 0 },
                "limit": { "type": "integer", "description": "返回条数，1~100，默认 20", "default": 20 }
            },
            "required": []
        })),
        ..Default::default()
    }
}

fn broken_board_pool_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_broken_board_pool".into(),
        label: Some("炸板股池".into()),
        description:
            "获取最近交易日曾触及涨停但当前未封住的炸板股池，包含首次封板时间、炸板次数、振幅、涨速、行业等。"
                .into(),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn stock_fund_flow_ranking_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_stock_fund_flow_ranking".into(),
        label: Some("个股资金流排行".into()),
        description:
            "获取全市场个股主力资金流排行（新浪主源，东财自动回退），返回主力净流入、净占比、超大单等信息。"
                .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "order": { "type": "string", "description": "inflow(净流入) / outflow(净流出)", "default": "inflow" },
                "limit": { "type": "integer", "description": "返回条数，1~100，默认 20", "default": 20 }
            },
            "required": []
        })),
        ..Default::default()
    }
}

fn stock_fund_flow_history_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_stock_fund_flow_history".into(),
        label: Some("个股资金流历史".into()),
        description:
            "获取个股最近若干交易日的主力/超大单/大单/中单/小单资金流历史，默认最近 20 个交易日。"
                .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "symbol": { "type": "string", "description": "股票代码，如 600519.SS" },
                "days": { "type": "integer", "description": "返回最近交易日数，1~20，默认 20", "default": 20 }
            },
            "required": ["symbol"]
        })),
        ..Default::default()
    }
}

fn board_fund_flow_ranking_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_board_fund_flow_ranking".into(),
        label: Some("板块资金流排行".into()),
        description:
            "获取行业或概念板块主力资金流排行，包含涨跌幅、主力净额、主力净占比、涨跌家数和领涨股。"
                .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "kind": { "type": "string", "description": "industry(行业) / concept(概念)", "default": "industry" },
                "order": { "type": "string", "description": "inflow(净流入) / outflow(净流出)", "default": "inflow" },
                "limit": { "type": "integer", "description": "返回条数，1~50，默认 20", "default": 20 }
            },
            "required": []
        })),
        ..Default::default()
    }
}

fn announcements_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_announcements".into(),
        label: Some("巨潮公告".into()),
        description:
            "检索巨潮资讯公告，返回标题、代码、公告时间、分类、详情链接和 PDF 链接。\n            可传 symbol、keyword、日期范围和市场；不传 symbol/keyword 时做全市场检索。"
                .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "symbol": { "type": "string", "description": "股票代码或 Yahoo symbol，如 600519.SS；留空可全市场检索" },
                "keyword": { "type": "string", "description": "公告标题关键词" },
                "market": { "type": "string", "description": "szse/hke/third/fund/bond/regulator/pre_disclosure", "default": "szse" },
                "start_date": { "type": "string", "description": "起始日期 YYYYMMDD 或 YYYY-MM-DD" },
                "end_date": { "type": "string", "description": "结束日期 YYYYMMDD 或 YYYY-MM-DD" },
                "page_size": { "type": "integer", "description": "每页条数 1~100，默认 30", "default": 30 },
                "max_pages": { "type": "integer", "description": "最多页数 1~20，默认 2", "default": 2 }
            },
            "required": []
        })),
        ..Default::default()
    }
}

fn index_quotes_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_index_quotes".into(),
        label: Some("指数行情".into()),
        description: "获取上证指数、深证成指、创业板指三个主要指数的实时行情快照。".into(),
        parameters: Some(empty_schema()),
        ..Default::default()
    }
}

fn lhb_stock_seat_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_lhb_stock_seat".into(),
        label: Some("龙虎榜席位".into()),
        description: "获取指定股票在指定交易日的龙虎榜买入或卖出前五席位明细。日期格式 YYYYMMDD。"
            .into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "symbol": { "type": "string", "description": "股票代码，如 000788 或 000788.SZ" },
                "date": { "type": "string", "description": "交易日 YYYYMMDD，如 20260615" },
                "side": { "type": "string", "description": "buy(买入) / sell(卖出)，默认 buy", "default": "buy" }
            },
            "required": ["symbol", "date"]
        })),
        ..Default::default()
    }
}

fn lhb_stock_statistic_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_lhb_stock_statistic".into(),
        label: Some("龙虎榜个股统计".into()),
        description:
            "获取近一月/三月/六月/一年龙虎榜个股上榜统计，包含上榜次数、涨跌幅、净买入等。".into(),
        parameters: Some(json!({
            "type": "object",
            "properties": {
                "cycle": { "type": "string", "description": "one_month/three_months/six_months/one_year", "default": "one_month" }
            },
            "required": []
        })),
        ..Default::default()
    }
}

// ─── Helpers ────────────────────────────────────────────────────────────────

/// Run an async API call, converting success into a JSON string and errors
/// into a display string (so the tool result carries the error text).
async fn call<F, Fut, T, E>(f: F) -> Result<serde_json::Value, String>
where
    F: FnOnce() -> Fut + Send,
    Fut: std::future::Future<Output = Result<T, E>> + Send,
    T: serde::Serialize,
    E: std::fmt::Display,
{
    f().await
        .map(|v| serde_json::to_value(v).unwrap_or(serde_json::Value::Null))
        .map_err(|e| e.to_string())
}

fn str_arg(params: &Value, name: &str) -> String {
    params
        .get(name)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn parse_rank_type(value: &str) -> Result<PlateRankType, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "all" | "全部" => Ok(PlateRankType::All),
        "1" | "concept" | "概念" => Ok(PlateRankType::Concept),
        "2" | "industry" | "行业" => Ok(PlateRankType::Industry),
        "3" | "style" | "风格" => Ok(PlateRankType::Style),
        other => Err(format!(
            "非法板块分类 {other}，可选 0=全部、1=概念、2=行业、3=风格"
        )),
    }
}

fn parse_usize_arg(
    params: &Value,
    name: &str,
    default: usize,
    max: usize,
) -> Result<usize, String> {
    let Some(value) = params.get(name) else {
        return Ok(default);
    };
    let parsed = value
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .or_else(|| value.as_str()?.trim().parse::<usize>().ok())
        .with_context(|| format!("{name} 必须是非负整数"))
        .map_err(|error| error.to_string())?;
    if parsed == 0 || parsed > max {
        return Err(format!("{name} 必须在 1..={max}"));
    }
    Ok(parsed)
}

fn parse_nonnegative_arg(
    params: &Value,
    name: &str,
    default: usize,
    max: usize,
) -> Result<usize, String> {
    let Some(value) = params.get(name) else {
        return Ok(default);
    };
    let parsed = value
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .or_else(|| value.as_str()?.trim().parse::<usize>().ok())
        .ok_or_else(|| format!("{name} 必须是非负整数"))?;
    if parsed > max {
        return Err(format!("{name} 必须在 0..={max}"));
    }
    Ok(parsed)
}

fn parse_bool_arg(params: &Value, name: &str, default: bool) -> bool {
    match params.get(name) {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => match value.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "是" => true,
            "false" | "0" | "no" | "否" => false,
            _ => default,
        },
        _ => default,
    }
}

fn parse_optional<T>(params: &Value, name: &str, default: T) -> Result<T, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let raw = str_arg(params, name);
    if raw.trim().is_empty() {
        Ok(default)
    } else {
        raw.trim().parse::<T>().map_err(|error| error.to_string())
    }
}

fn parse_board_kind(params: &Value) -> Result<BoardKind, String> {
    match str_arg(params, "kind").trim().to_ascii_lowercase().as_str() {
        "" | "industry" | "hy" | "行业" => Ok(BoardKind::Industry),
        "concept" | "gn" | "概念" => Ok(BoardKind::Concept),
        other => Err(format!(
            "不支持的板块类型: {other}（可选 industry/concept）"
        )),
    }
}

fn parse_seat_flag(params: &Value) -> Result<SeatFlag, String> {
    match str_arg(params, "side").trim().to_ascii_lowercase().as_str() {
        "" | "buy" | "买入" => Ok(SeatFlag::Buy),
        "sell" | "卖出" => Ok(SeatFlag::Sell),
        other => Err(format!("不支持的席位方向: {other}（可选 buy/sell）")),
    }
}

fn parse_stats_cycle(params: &Value) -> Result<StatsCycle, String> {
    match str_arg(params, "cycle")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "one_month" | "1m" | "month" | "近一月" => Ok(StatsCycle::OneMonth),
        "three_months" | "3m" | "近三月" => Ok(StatsCycle::ThreeMonths),
        "six_months" | "6m" | "近六月" => Ok(StatsCycle::SixMonths),
        "one_year" | "1y" | "year" | "近一年" => Ok(StatsCycle::OneYear),
        other => Err(format!(
            "不支持的统计周期: {other}（可选 one_month/three_months/six_months/one_year）"
        )),
    }
}

fn parse_codes_arg(params: &Value, name: &str) -> Result<Vec<String>, String> {
    let raw = str_arg(params, name);
    let mut seen = std::collections::HashSet::new();
    let codes: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .filter(|code| seen.insert((*code).to_string()))
        .map(str::to_string)
        .collect();
    if codes.is_empty() {
        return Err(format!("{name} 不能为空"));
    }
    Ok(codes)
}

fn empty_schema() -> Value {
    json!({ "type": "object", "properties": {}, "required": [] })
}

fn str_schema(params: &[(&str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> = params
        .iter()
        .map(|(name, desc)| {
            (
                (*name).to_string(),
                json!({ "type": "string", "description": desc }),
            )
        })
        .collect();
    let required: Vec<String> = params.iter().map(|(n, _)| (*n).to_string()).collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

fn mixed_str_schema(required: &[(&str, &str)], optional: &[(&str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> = required
        .iter()
        .chain(optional)
        .map(|(name, desc)| {
            (
                (*name).to_string(),
                json!({ "type": "string", "description": desc }),
            )
        })
        .collect();
    let required: Vec<String> = required
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plate_rank_categories_and_limits() {
        assert_eq!(
            parse_rank_type("0").unwrap_or(PlateRankType::All),
            PlateRankType::All
        );
        assert_eq!(
            parse_rank_type("概念").unwrap_or(PlateRankType::All),
            PlateRankType::Concept
        );
        assert_eq!(
            parse_rank_type("2").unwrap_or(PlateRankType::All),
            PlateRankType::Industry
        );
        assert_eq!(
            parse_rank_type("style").unwrap_or(PlateRankType::All),
            PlateRankType::Style
        );
        assert!(parse_rank_type("4").is_err());
        assert_eq!(parse_usize_arg(&json!({}), "limit", 10, 50), Ok(10));
        assert!(parse_usize_arg(&json!({"limit": "0"}), "limit", 10, 50).is_err());
        assert!(parse_usize_arg(&json!({"limit": "51"}), "limit", 10, 50).is_err());
    }

    #[test]
    fn parses_and_deduplicates_code_lists() {
        let codes = parse_codes_arg(
            &json!({"codes": " 600519.SS,000001.SZ,600519.SS "}),
            "codes",
        )
        .unwrap_or_else(|error| panic!("codes should parse: {error}"));
        assert_eq!(codes, vec!["600519.SS", "000001.SZ"]);
        assert!(parse_codes_arg(&json!({"codes": " , "}), "codes").is_err());
    }

    #[test]
    fn parses_new_tool_options() {
        assert_eq!(
            parse_nonnegative_arg(&json!({"offset": 0}), "offset", 0, 100),
            Ok(0)
        );
        assert_eq!(
            parse_nonnegative_arg(&json!({"offset": 5}), "offset", 0, 100),
            Ok(5)
        );
        assert!(parse_nonnegative_arg(&json!({"offset": 101}), "offset", 0, 100).is_err());
        assert!(parse_bool_arg(
            &json!({"exclude_st": true}),
            "exclude_st",
            false
        ));
        assert!(parse_bool_arg(
            &json!({"exclude_st": "是"}),
            "exclude_st",
            false
        ));
        assert!(matches!(
            parse_board_kind(&json!({"kind": "concept"})),
            Ok(BoardKind::Concept)
        ));
        assert!(matches!(
            parse_seat_flag(&json!({"side": "sell"})),
            Ok(SeatFlag::Sell)
        ));
        assert!(matches!(
            parse_stats_cycle(&json!({"cycle": "six_months"})),
            Ok(StatsCycle::SixMonths)
        ));
    }

    #[test]
    fn market_tools_include_rank_detail_and_capital_flow() {
        let tools = MarketDataExtension::market_definitions();
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(tools.len(), 40);
        for expected in [
            "get_plate_rankings",
            "get_plate_detail",
            "get_market_indicators",
            "get_market_pcp_distribution",
            "get_fund_flow",
            "get_stock_data",
            "get_stock_labels",
            "get_security_type",
            "search_stocks",
            "get_order_book",
            "get_stock_rankings",
            "get_broken_board_pool",
            "get_stock_fund_flow_ranking",
            "get_stock_fund_flow_history",
            "get_board_fund_flow_ranking",
            "get_announcements",
            "get_index_quotes",
            "get_lhb_stock_seat",
            "get_lhb_stock_statistic",
        ] {
            assert!(names.contains(&expected), "missing tool: {expected}");
        }
        assert!(!names.contains(&"get_community"));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn live_fixed_and_added_tool_handlers() {
        let extension = MarketDataExtension::new();
        let mut cases = vec![
            ("get_market_overview", json!({})),
            ("get_market_indicators", json!({})),
            ("get_market_pcp_distribution", json!({})),
            ("get_plate_abnormal", json!({"count": 5})),
            ("get_all_day_events", json!({})),
            ("get_stock_data", json!({"codes": "600519.SS,000001.SZ"})),
            ("get_stock_labels", json!({"codes": "600519.SS"})),
            ("get_telegraph_allday", json!({})),
            (
                "get_reports",
                json!({"category": "stock", "page": 2, "size": 3}),
            ),
            ("get_stock_reports", json!({"page": 2, "size": 3})),
            ("search_stocks", json!({"keyword": "贵州茅台"})),
            ("get_order_book", json!({"symbol": "600519.SS"})),
            (
                "get_stock_rankings",
                json!({"order": "gainers", "limit": 5}),
            ),
            ("get_broken_board_pool", json!({})),
            ("get_stock_fund_flow_ranking", json!({"limit": 5})),
            (
                "get_stock_fund_flow_history",
                json!({"symbol": "600519.SS", "days": 5}),
            ),
            ("get_board_fund_flow_ranking", json!({"limit": 5})),
            (
                "get_announcements",
                json!({"symbol": "600519.SS", "page_size": 3, "max_pages": 1}),
            ),
            ("get_index_quotes", json!({})),
            ("get_lhb_stock_statistic", json!({"cycle": "one_month"})),
        ];

        if let Some(board) = LhbClient::new()
            .stock_boards("600519.SS")
            .await
            .ok()
            .and_then(|boards| boards.into_iter().next())
        {
            cases.push(("get_plate_detail", json!({"code": board.code})));
        }

        let dates = openatrading_api::utils::last_n_trading_days(10);
        let start = dates.last().cloned().unwrap_or_default();
        let end = dates.first().cloned().unwrap_or_default();
        if let Ok(details) = LhbClient::new().lhb_detail(&start, &end).await {
            if let Some(first) = details.first() {
                let date: String = first
                    .trade_date
                    .chars()
                    .filter(char::is_ascii_digit)
                    .take(8)
                    .collect();
                cases.push((
                    "get_lhb_stock_seat",
                    json!({"symbol": first.code, "date": date, "side": "buy"}),
                ));
            }
        }

        let mut failures = Vec::new();
        for (name, params) in cases {
            match extension.dispatch(name, params).await {
                Some(output) if !output.is_error => {}
                Some(output) => failures.push(format!("{name}: {:?}", output.content)),
                None => failures.push(format!("{name}: not dispatched")),
            }
        }
        assert!(
            failures.is_empty(),
            "tool failures:\n{}",
            failures.join("\n")
        );
    }
}
