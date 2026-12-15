//! 腾讯行情客户端（板块排行 / 板块成分股 / 板块资金榜）。
//!
//! 选股宝 `flash-api` 下线、东财 push2 家族又经常被掐连接后，板块类数据改走腾讯
//! 公开接口：这些接口不需要 token、字段稳定，适合做主源。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

use crate::eastmoney::{FundFlowOrder, StockRankingOrder};

const BOARD_RANK_URL: &str = "https://ifzq.gtimg.cn/appstock/app/mktHs/rank";
const BOARD_STOCK_URL: &str = "https://proxy.finance.qq.com/cgi/cgi-bin/rank/hs/getBoardRankList";
const BOARD_FLOW_URL: &str = "https://proxy.finance.qq.com/cgi/cgi-bin/rank/pt/getRank";
const BOARD_STOCK_PAGE_SIZE: usize = 100;
const BOARD_FLOW_FETCH_SIZE: usize = 200;

/// 腾讯板块分类（行业 / 概念）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardKind {
    Industry,
    Concept,
}

impl BoardKind {
    const fn rank_type(self) -> &'static str {
        match self {
            Self::Industry => "01",
            Self::Concept => "02",
        }
    }

    const fn flow_type(self) -> &'static str {
        match self {
            Self::Industry => "hy",
            Self::Concept => "gn",
        }
    }
}

/// 腾讯板块涨幅榜条目（`mktHs/rank`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TencentBoard {
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub change: Option<f64>,
    /// 涨跌幅，单位：%。
    pub change_percent: Option<f64>,
    pub change_percent_5d: Option<f64>,
    pub change_percent_20d: Option<f64>,
    pub leading_stock_code: Option<String>,
    pub leading_stock_name: Option<String>,
    pub leading_stock_pct: Option<f64>,
}

/// 腾讯板块成分股（`getBoardRankList`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TencentBoardStock {
    pub symbol: String,
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub change: Option<f64>,
    /// 涨跌幅，单位：%。
    pub change_percent: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub pe_rate: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub float_market_cap: Option<f64>,
}

/// 腾讯板块资金榜条目（`pt/getRank`，金额已换算成元）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TencentBoardFlow {
    pub code: String,
    pub name: String,
    pub change_percent: Option<f64>,
    pub main_net: Option<f64>,
    pub main_net_ratio: Option<f64>,
    pub rise_count: u32,
    pub fall_count: u32,
    pub stay_count: u32,
    pub leading_stock: Option<String>,
    pub leading_stock_pct: Option<f64>,
}

#[derive(Clone)]
pub struct TencentClient {
    client: reqwest::Client,
}

impl Default for TencentClient {
    fn default() -> Self {
        Self::new()
    }
}

impl TencentClient {
    /// Create a new `TencentClient`.
    ///
    /// # Panics
    /// Panics if the HTTP client cannot be built.
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36")
                .timeout(Duration::from_secs(8))
                .build()
                .unwrap_or_else(|error| panic!("failed to build tencent http client: {error}")),
        }
    }

    /// 板块涨幅/跌幅榜（行业或概念）。
    ///
    /// `limit` 为返回条数；内部按涨跌幅再排一次，避免上游方向参数漂移。
    ///
    /// # Errors
    /// `limit` 为 0、请求失败或响应结构不符合约定时返回错误。
    pub async fn board_rankings(
        &self,
        kind: BoardKind,
        order: StockRankingOrder,
        limit: usize,
    ) -> Result<Vec<TencentBoard>> {
        if limit == 0 {
            bail!("板块排行数量必须大于 0");
        }
        let ask = limit.min(500);
        let direction = match order {
            StockRankingOrder::Gainers => "0",
            StockRankingOrder::Losers => "1",
        };
        let url = format!(
            "{BOARD_RANK_URL}?l={ask}&p=1&t={}/averatio&o={direction}",
            kind.rank_type()
        );
        let response: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("腾讯板块排行请求失败")?
            .json()
            .await
            .context("腾讯板块排行响应不是合法 JSON")?;
        if response["code"].as_i64().unwrap_or_default() != 0 {
            let message = response["msg"].as_str().unwrap_or("未知错误");
            bail!("腾讯板块排行返回错误: {message}");
        }
        let rows = response["data"]
            .as_array()
            .context("腾讯板块排行响应缺少 data 数组")?;
        let mut boards: Vec<TencentBoard> = rows.iter().filter_map(parse_board_row).collect();
        boards.sort_by(|left, right| {
            let left_pct = left.change_percent.unwrap_or(f64::NEG_INFINITY);
            let right_pct = right.change_percent.unwrap_or(f64::NEG_INFINITY);
            match order {
                StockRankingOrder::Gainers => right_pct.total_cmp(&left_pct),
                StockRankingOrder::Losers => left_pct.total_cmp(&right_pct),
            }
            .then_with(|| left.code.cmp(&right.code))
        });
        boards.truncate(limit);
        Ok(boards)
    }

    /// 板块成分股（按涨跌幅从高到低，自动翻页）。
    ///
    /// # Errors
    /// `limit` 为 0、板块代码为空、请求失败或响应结构不符合约定时返回错误。
    pub async fn board_constituents(
        &self,
        board_code: &str,
        limit: usize,
    ) -> Result<Vec<TencentBoardStock>> {
        if limit == 0 {
            bail!("板块成分股数量必须大于 0");
        }
        let board_code = board_code.trim();
        if board_code.is_empty() || !board_code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            bail!("板块代码不合法: {board_code}");
        }
        let mut out = Vec::with_capacity(limit.min(400));
        let mut offset = 0usize;
        while out.len() < limit {
            let url = format!(
                "{BOARD_STOCK_URL}?board_code={board_code}&sort_type=PriceRatio&direct=down&offset={offset}&count={BOARD_STOCK_PAGE_SIZE}"
            );
            let response: Value = self
                .client
                .get(&url)
                .send()
                .await
                .context("腾讯板块成分股请求失败")?
                .json()
                .await
                .context("腾讯板块成分股响应不是合法 JSON")?;
            if response["code"].as_i64().unwrap_or_default() != 0 {
                let message = response["msg"].as_str().unwrap_or("未知错误");
                bail!("腾讯板块成分股返回错误: {message}");
            }
            let rows = response["data"]["rank_list"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if rows.is_empty() {
                break;
            }
            let page_len = rows.len();
            for row in &rows {
                if let Some(stock) = parse_board_stock_row(row) {
                    out.push(stock);
                }
            }
            offset += BOARD_STOCK_PAGE_SIZE;
            if page_len < BOARD_STOCK_PAGE_SIZE {
                break;
            }
        }
        out.truncate(limit);
        Ok(out)
    }

    /// 板块资金榜（行业或概念，按主力净额排序）。
    ///
    /// # Errors
    /// `limit` 为 0、请求失败或响应结构不符合约定时返回错误。
    pub async fn board_money_flow_ranking(
        &self,
        kind: BoardKind,
        order: FundFlowOrder,
        limit: usize,
    ) -> Result<Vec<TencentBoardFlow>> {
        if limit == 0 {
            bail!("板块资金榜数量必须大于 0");
        }
        let url = format!(
            "{BOARD_FLOW_URL}?board_type={}&sort_type=price&direct=down&offset=0&count={BOARD_FLOW_FETCH_SIZE}",
            kind.flow_type()
        );
        let response: Value = self
            .client
            .get(&url)
            .send()
            .await
            .context("腾讯板块资金榜请求失败")?
            .json()
            .await
            .context("腾讯板块资金榜响应不是合法 JSON")?;
        if response["code"].as_i64().unwrap_or_default() != 0 {
            let message = response["msg"].as_str().unwrap_or("未知错误");
            bail!("腾讯板块资金榜返回错误: {message}");
        }
        let rows = response["data"]["rank_list"]
            .as_array()
            .context("腾讯板块资金榜响应缺少 data.rank_list")?;
        let mut boards: Vec<TencentBoardFlow> =
            rows.iter().filter_map(parse_board_flow_row).collect();
        boards.sort_by(|left, right| {
            let left_net = left.main_net.unwrap_or(f64::NEG_INFINITY);
            let right_net = right.main_net.unwrap_or(f64::NEG_INFINITY);
            match order {
                FundFlowOrder::Inflow => right_net.total_cmp(&left_net),
                FundFlowOrder::Outflow => left_net.total_cmp(&right_net),
            }
            .then_with(|| left.code.cmp(&right.code))
        });
        boards.truncate(limit);
        Ok(boards)
    }
}

fn parse_board_row(row: &Value) -> Option<TencentBoard> {
    let code = row["bd_code"].as_str()?.trim();
    let name = row["bd_name"].as_str()?.trim();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    Some(TencentBoard {
        code: code.to_string(),
        name: name.to_string(),
        price: json_number(row, "bd_zxj"),
        change: json_number(row, "bd_zd"),
        change_percent: json_number(row, "bd_zdf"),
        change_percent_5d: json_number(row, "bd_zdf5"),
        change_percent_20d: json_number(row, "bd_zdf20"),
        leading_stock_code: non_empty_str(row, "nzg_code"),
        leading_stock_name: non_empty_str(row, "nzg_name"),
        leading_stock_pct: json_number(row, "nzg_zdf"),
    })
}

fn parse_board_stock_row(row: &Value) -> Option<TencentBoardStock> {
    let raw_code = row["code"].as_str()?.trim();
    let name = row["name"].as_str()?.trim();
    let (symbol, code) = tencent_stock_symbol(raw_code)?;
    if name.is_empty() {
        return None;
    }
    Some(TencentBoardStock {
        symbol,
        code,
        name: name.to_string(),
        price: json_number(row, "zxj"),
        change: json_number(row, "zd"),
        change_percent: json_number(row, "zdf"),
        turnover_rate: json_number(row, "hsl"),
        pe_rate: json_number(row, "pe_ttm"),
        total_market_cap: json_number(row, "zsz").map(|value| value * 1e8),
        float_market_cap: json_number(row, "ltsz").map(|value| value * 1e8),
    })
}

fn parse_board_flow_row(row: &Value) -> Option<TencentBoardFlow> {
    let code = row["code"].as_str()?.trim();
    let name = row["name"].as_str()?.trim();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    let (rise_count, fall_count) = row["zgb"]
        .as_str()
        .and_then(|text| text.split_once('/'))
        .map(|(rise, fall)| {
            (
                rise.trim().parse().unwrap_or(0),
                fall.trim().parse().unwrap_or(0),
            )
        })
        .unwrap_or((0, 0));
    Some(TencentBoardFlow {
        code: code.to_string(),
        name: name.to_string(),
        change_percent: json_number(row, "zdf"),
        main_net: json_number(row, "zljlr").map(|value| value * 10_000.0),
        main_net_ratio: None,
        rise_count,
        fall_count,
        stay_count: 0,
        leading_stock: row["lzg"]["name"].as_str().map(str::to_string),
        leading_stock_pct: json_number(&row["lzg"], "zdf"),
    })
}

/// 腾讯 `sh600519` / `sz000001` → `600519.SS` / `000001.SZ`。
#[must_use]
pub fn tencent_stock_symbol(raw: &str) -> Option<(String, String)> {
    let prefix = raw.get(..2)?;
    let code = raw.get(2..)?;
    if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let suffix = match prefix {
        "sh" => "SS",
        "sz" => "SZ",
        "bj" => "BJ",
        _ => return None,
    };
    Some((format!("{code}.{suffix}"), code.to_string()))
}

fn non_empty_str(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "-")
        .map(str::to_string)
}

fn json_number(row: &Value, key: &str) -> Option<f64> {
    row.get(key).and_then(|value| {
        value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_board_rank_and_flow_rows() {
        let board = parse_board_row(&serde_json::json!({
            "bd_code": "pt01801881",
            "bd_name": "摩托车及其他",
            "bd_zxj": "3398.71",
            "bd_zd": "108.23",
            "bd_zdf": "3.29",
            "bd_zdf5": "4.67",
            "bd_zdf20": "5.64",
            "nzg_code": "sh603129",
            "nzg_name": "春风动力",
            "nzg_zdf": "7.48"
        }))
        .unwrap_or_else(|| panic!("board row should parse"));
        assert_eq!(board.code, "pt01801881");
        assert_eq!(board.change_percent, Some(3.29));
        assert_eq!(board.leading_stock_name.as_deref(), Some("春风动力"));

        let flow = parse_board_flow_row(&serde_json::json!({
            "code": "pt01801120",
            "name": "食品饮料",
            "zdf": "0.19",
            "zljlr": "-28455.88",
            "zgb": "30/122",
            "lzg": {"name": "立高食品", "zdf": "3.53"}
        }))
        .unwrap_or_else(|| panic!("board flow row should parse"));
        assert_eq!(flow.main_net, Some(-284_558_800.0));
        assert_eq!((flow.rise_count, flow.fall_count), (30, 122));
        assert_eq!(flow.leading_stock_pct, Some(3.53));
    }

    #[test]
    fn converts_tencent_stock_symbols() {
        assert_eq!(
            tencent_stock_symbol("sh603129"),
            Some(("603129.SS".to_string(), "603129".to_string()))
        );
        assert_eq!(
            tencent_stock_symbol("sz000888"),
            Some(("000888.SZ".to_string(), "000888".to_string()))
        );
        assert_eq!(tencent_stock_symbol("hk00700"), None);
    }
}
