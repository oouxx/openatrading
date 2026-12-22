//! 个股指标与组合标签。
//!
//! `StockMetricsClient` 把东财批量快照、涨跌停池和所属板块组合成原 agent 工具
//! 所需的数据结构，替代已不可用的选股宝 `stock/data` 与 `stock_label/labels`。

use ahash::AHashMap;
use anyhow::{bail, Result};
use chrono::NaiveDate;
use futures::StreamExt;

use crate::eastmoney::{EastmoneyClient, LimitDownStock, LimitUpStock, StockBoard, StockQuote};
use crate::stock_pool::seal_time_ts;
use crate::utils::{last_n_trading_days, to_yahoo_symbol};
use crate::xuangubao::{StockLabel, StockMetrics};

const POOL_DATE_LOOKBACK: usize = 12;
const BOARD_FETCH_CONCURRENCY: usize = 4;

#[derive(Clone)]
pub struct StockMetricsClient {
    eastmoney: EastmoneyClient,
}

impl Default for StockMetricsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl StockMetricsClient {
    #[must_use]
    pub fn new() -> Self {
        Self {
            eastmoney: EastmoneyClient::new(),
        }
    }

    /// 批量个股指标。
    ///
    /// `limit_status` 约定：1=当前涨停，-1=当前跌停，2=炸板，0=正常。
    ///
    /// # Errors
    /// 标的列表为空、代码无法识别或快照请求失败时返回错误。
    pub async fn fetch_stock_data(
        &self,
        symbols: &[&str],
    ) -> Result<AHashMap<String, StockMetrics>> {
        let normalized = normalize_symbols(symbols)?;
        if normalized.is_empty() {
            bail!("至少需要一个证券代码");
        }

        let date = self.latest_pool_date().await;
        let quote_future = self.eastmoney.quote_snapshots(&normalized);
        let pool_future = async {
            if let Some(date) = date.as_deref() {
                let (up, down, broken) = tokio::join!(
                    self.eastmoney.limit_up_pool(date),
                    self.eastmoney.limit_down_pool(date),
                    self.eastmoney.broken_board_pool(date),
                );
                (up, down, broken)
            } else {
                (Ok(Vec::new()), Ok(Vec::new()), Ok(Vec::new()))
            }
        };

        let (quotes, (limit_up, limit_down, broken)) = tokio::join!(quote_future, pool_future);
        let quotes = quotes?;
        let limit_up = limit_up.unwrap_or_else(|error| {
            tracing::warn!(%error, "涨停池获取失败，个股涨停指标降级");
            Vec::new()
        });
        let limit_down = limit_down.unwrap_or_else(|error| {
            tracing::warn!(%error, "跌停池获取失败，个股跌停指标降级");
            Vec::new()
        });
        let broken = broken.unwrap_or_else(|error| {
            tracing::warn!(%error, "炸板池获取失败，个股炸板状态降级");
            Vec::new()
        });

        let up_by_code: AHashMap<&str, &LimitUpStock> = limit_up
            .iter()
            .map(|item| (item.code.as_str(), item))
            .collect();
        let down_by_code: AHashMap<&str, &LimitDownStock> = limit_down
            .iter()
            .map(|item| (item.code.as_str(), item))
            .collect();
        let broken_codes: AHashMap<&str, ()> =
            broken.iter().map(|item| (item.code.as_str(), ())).collect();

        let mut result = AHashMap::with_capacity(quotes.len());
        for quote in &quotes {
            let limit_up_row = up_by_code.get(quote.code.as_str()).copied();
            let limit_down_row = down_by_code.get(quote.code.as_str()).copied();
            let is_broken = broken_codes.contains_key(quote.code.as_str());
            result.insert(
                quote.symbol.clone(),
                build_stock_metrics(
                    quote,
                    date.as_deref(),
                    limit_up_row,
                    limit_down_row,
                    is_broken,
                ),
            );
        }
        Ok(result)
    }

    /// 批量个股标签。
    ///
    /// 组合以下公开数据：风险警示、上市未满一年、破净、停牌/无成交、当前所属板块。
    /// 不再提供选股宝原有的“白马”等编辑标签。
    ///
    /// # Errors
    /// 标的列表为空、代码无法识别或快照请求失败时返回错误。
    pub async fn fetch_stock_labels(
        &self,
        symbols: &[&str],
    ) -> Result<AHashMap<String, Vec<StockLabel>>> {
        let normalized = normalize_symbols(symbols)?;
        if normalized.is_empty() {
            bail!("至少需要一个证券代码");
        }

        let quote_future = self.eastmoney.quote_snapshots(&normalized);
        let board_client = self.eastmoney.clone();
        let board_future = {
            let symbols = normalized.clone();
            async move {
                futures::stream::iter(symbols)
                    .map(|symbol| {
                        let client = board_client.clone();
                        async move {
                            let boards = client.stock_boards(&symbol).await;
                            (symbol, boards)
                        }
                    })
                    .buffer_unordered(BOARD_FETCH_CONCURRENCY)
                    .collect::<Vec<_>>()
                    .await
            }
        };
        let (quotes_result, board_results) = tokio::join!(quote_future, board_future);
        let quotes = quotes_result?;
        let quotes_by_symbol: AHashMap<String, StockQuote> = quotes
            .into_iter()
            .map(|quote| (quote.symbol.clone(), quote))
            .collect();
        let mut boards_by_symbol: AHashMap<String, Vec<StockBoard>> = AHashMap::new();
        for (symbol, result) in board_results {
            match result {
                Ok(boards) => {
                    boards_by_symbol.insert(symbol, boards);
                }
                Err(error) => {
                    tracing::warn!(%symbol, %error, "所属板块获取失败，标签中跳过板块");
                }
            }
        }

        let mut labels = AHashMap::with_capacity(normalized.len());
        for symbol in normalized {
            let quote = quotes_by_symbol.get(&symbol);
            let boards = boards_by_symbol.remove(&symbol).unwrap_or_default();
            labels.insert(symbol, build_stock_labels(quote, &boards));
        }
        Ok(labels)
    }

    async fn latest_pool_date(&self) -> Option<String> {
        for date in last_n_trading_days(POOL_DATE_LOOKBACK) {
            match self.eastmoney.limit_up_pool(&date).await {
                Ok(rows) if !rows.is_empty() => return Some(date),
                Ok(_) => {}
                Err(error) => tracing::warn!(%date, %error, "东财涨停池探测交易日失败"),
            }
        }
        None
    }
}

fn normalize_symbols(symbols: &[&str]) -> Result<Vec<String>> {
    let mut normalized = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        let symbol = to_yahoo_symbol(symbol)?;
        if !normalized.iter().any(|existing| existing == &symbol) {
            normalized.push(symbol);
        }
    }
    Ok(normalized)
}

fn build_stock_metrics(
    quote: &StockQuote,
    pool_date: Option<&str>,
    limit_up: Option<&LimitUpStock>,
    limit_down: Option<&LimitDownStock>,
    is_broken: bool,
) -> StockMetrics {
    let limit_status = if limit_up.is_some() {
        1
    } else if limit_down.is_some() {
        -1
    } else if is_broken {
        2
    } else {
        0
    };
    let limit_up_days = limit_up
        .and_then(|item| item.consecutive_boards)
        .unwrap_or_default();
    let last_limit_up = limit_up
        .and_then(|item| item.last_seal_time.as_deref())
        .and_then(|time| pool_date.map(|date| seal_time_ts(date, Some(time))))
        .unwrap_or_default();

    StockMetrics {
        symbol: quote.symbol.clone(),
        stock_chi_name: quote.name.clone(),
        change_percent: quote.change_percent.unwrap_or_default() / 100.0,
        price: quote.price.unwrap_or_default(),
        turnover_ratio: quote.turnover_rate.unwrap_or_default() / 100.0,
        non_restricted_capital: quote.float_market_cap.unwrap_or_default(),
        total_capital: quote.total_market_cap.unwrap_or_default(),
        per: quote.pe.unwrap_or_default(),
        limit_up_days,
        last_limit_up,
        limit_status,
        nearly_new_acc_pcp: 0.0,
    }
}

fn build_stock_labels(quote: Option<&StockQuote>, boards: &[StockBoard]) -> Vec<StockLabel> {
    let mut labels = Vec::new();
    let Some(quote) = quote else {
        return labels;
    };
    let normalized_symbol = quote.symbol.as_str();
    let stock_name = quote.name.as_str();

    if stock_name.to_ascii_uppercase().contains("ST") {
        labels.push(label(
            normalized_symbol,
            stock_name,
            "风险警示",
            "risk",
            "股票简称包含 ST 风险警示标识",
            -1,
        ));
    }

    if let Some(pb) = quote.pb.filter(|pb| *pb > 0.0 && *pb < 1.0) {
        labels.push(label(
            normalized_symbol,
            stock_name,
            "破净",
            "valuation",
            &format!("市净率 {pb:.2}"),
            0,
        ));
    }

    if let Some(listing_date) = quote
        .listing_date
        .as_deref()
        .and_then(|value| NaiveDate::parse_from_str(value, "%Y%m%d").ok())
    {
        let today = crate::utils::beijing_now().date_naive();
        let days = today.signed_duration_since(listing_date).num_days();
        if (0..=365).contains(&days) {
            labels.push(label(
                normalized_symbol,
                stock_name,
                "新股",
                "new_stock",
                "上市未满一年",
                0,
            ));
        }
    }

    if quote.volume.unwrap_or_default() == 0.0 && quote.amount.unwrap_or_default() == 0.0 {
        labels.push(label(
            normalized_symbol,
            stock_name,
            "停牌/无成交",
            "trading",
            "当前无成交量或成交额",
            -1,
        ));
    }

    for board in boards {
        let description = board.change_percent.map_or_else(
            || format!("所属板块 {}", board.code),
            |pct| format!("所属板块 {}，涨跌幅 {pct:.2}%", board.code),
        );
        labels.push(label(
            normalized_symbol,
            stock_name,
            &board.name,
            "board",
            &description,
            0,
        ));
    }

    labels
}

fn label(
    code: &str,
    name: &str,
    label_name: &str,
    label_type: &str,
    description: &str,
    effect: i32,
) -> StockLabel {
    StockLabel {
        code: code.to_string(),
        symbol: name.to_string(),
        label_name: label_name.to_string(),
        label_type: label_type.to_string(),
        description: description.to_string(),
        effect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eastmoney::StockQuote;

    fn sample_quote() -> StockQuote {
        StockQuote {
            symbol: "600519.SS".to_string(),
            code: "600519".to_string(),
            name: "贵州茅台".to_string(),
            price: Some(1517.24),
            change_percent: Some(1.09),
            volume: Some(16_446.0),
            amount: Some(2_479_974_906.0),
            turnover_rate: Some(0.13),
            pe: Some(22.07),
            volume_ratio: Some(1.08),
            total_market_cap: Some(1_896_673_808_301.0),
            float_market_cap: Some(1_896_673_808_301.0),
            pb: Some(7.93),
            listing_date: Some("20010827".to_string()),
        }
    }

    #[test]
    fn builds_stock_metrics_with_limit_status() {
        let quote = sample_quote();
        let limit_up = LimitUpStock {
            code: "600519".to_string(),
            name: "贵州茅台".to_string(),
            price: Some(1517.24),
            change_percent: Some(10.0),
            amount: None,
            float_market_cap: None,
            total_market_cap: None,
            turnover_rate: None,
            consecutive_boards: Some(2),
            first_seal_time: None,
            last_seal_time: Some("10:30:00".to_string()),
            seal_funds: None,
            broken_times: None,
            industry: None,
            limit_up_stats: None,
        };
        let metrics = build_stock_metrics(&quote, Some("20261222"), Some(&limit_up), None, false);
        assert_eq!(metrics.limit_status, 1);
        assert_eq!(metrics.limit_up_days, 2);
        assert!((metrics.change_percent - 0.0109).abs() < 1e-9);
        assert!((metrics.turnover_ratio - 0.0013).abs() < 1e-9);
        assert_eq!(
            metrics.last_limit_up,
            seal_time_ts("20261222", Some("10:30:00"))
        );
    }

    #[test]
    fn builds_composed_stock_labels() {
        let mut quote = sample_quote();
        quote.name = "ST测试".to_string();
        quote.pb = Some(0.81);
        quote.volume = Some(0.0);
        quote.amount = Some(0.0);
        let boards = vec![StockBoard {
            code: "BK0477".to_string(),
            name: "酿酒概念".to_string(),
            change_percent: Some(1.5),
            rise_count: 10,
            fall_count: 2,
            stay_count: 1,
            leading_stock: None,
            leading_stock_pct: None,
        }];
        let labels = build_stock_labels(Some(&quote), &boards);
        assert!(labels.iter().any(|label| label.label_type == "risk"));
        assert!(labels.iter().any(|label| label.label_name == "破净"));
        assert!(labels.iter().any(|label| label.label_type == "trading"));
        assert!(labels.iter().any(|label| label.label_name == "酿酒概念"));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn live_stock_metrics_and_labels() {
        let client = StockMetricsClient::new();
        let metrics = client
            .fetch_stock_data(&["600519.SS", "000001.SZ"])
            .await
            .unwrap_or_else(|error| panic!("stock data failed: {error:#}"));
        assert_eq!(metrics.len(), 2);
        assert!(metrics.values().all(|item| item.price > 0.0));

        let labels = client
            .fetch_stock_labels(&["600519.SS"])
            .await
            .unwrap_or_else(|error| panic!("stock labels failed: {error:#}"));
        assert!(labels
            .get("600519.SS")
            .is_some_and(|items| items.iter().any(|label| label.label_type == "board")));
    }
}
