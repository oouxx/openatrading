//! 乐咕乐股市场活跃度（赚钱效应）客户端。
//!
//! 数据源与 AKShare `stock_market_activity_legu` 相同，但额外解析页面中的
//! `data-chart` 隐藏字段，一次请求即可得到涨跌分布、涨跌停、停牌和活跃度。

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{FixedOffset, NaiveDateTime, TimeZone};
use reqwest::Client;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

const MARKET_ACTIVITY_URL: &str = "https://www.legulegu.com/stockdata/market-activity";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MIN_FETCH_INTERVAL: Duration = Duration::from_secs(10);
const MAX_RETRIES: u32 = 2;

#[derive(Clone)]
struct CachedMarketActivity {
    fetched_at: Instant,
    snapshot: MarketActivitySnapshot,
}

static MARKET_ACTIVITY_CACHE: OnceLock<Mutex<Option<CachedMarketActivity>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MarketActivitySnapshot {
    pub rise_count: u32,
    pub fall_count: u32,
    pub flat_count: u32,
    pub limit_up_count: u32,
    pub limit_down_count: u32,
    pub real_limit_up_count: u32,
    pub real_limit_down_count: u32,
    pub st_limit_up_count: u32,
    pub st_limit_down_count: u32,
    pub halt_count: u32,
    pub total_count: u32,
    /// 乐咕页面展示的活跃度，单位为百分比（0~100）。
    pub active_ratio: f64,
    pub timestamp: i64,
    /// 涨跌幅档位分布；键为档位编码：10/7/5/3/1/0/-1/-3/-5/-7/-10。
    pub buckets: BTreeMap<i32, u32>,
}

#[derive(Clone)]
pub struct LeguClient {
    client: Client,
}

impl Default for LeguClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LeguClient {
    /// # Panics
    /// Panics if the HTTP client cannot be built.
    #[must_use]
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .user_agent(USER_AGENT)
                .timeout(REQUEST_TIMEOUT)
                .build()
                .unwrap_or_else(|error| panic!("failed to build Legu HTTP client: {error}")),
        }
    }

    /// 获取当前交易日（或最近交易日）的市场活跃度快照。
    ///
    /// # Errors
    /// 请求失败、页面结构变化或关键字段缺失时返回错误。
    pub async fn market_activity(&self) -> Result<MarketActivitySnapshot> {
        let cache = MARKET_ACTIVITY_CACHE.get_or_init(|| Mutex::new(None));
        let mut guard = cache.lock().await;
        if let Some(entry) = guard.as_ref() {
            if entry.fetched_at.elapsed() < MIN_FETCH_INTERVAL {
                return Ok(entry.snapshot.clone());
            }
        }

        let snapshot = self.fetch_market_activity_remote().await?;
        *guard = Some(CachedMarketActivity {
            fetched_at: Instant::now(),
            snapshot: snapshot.clone(),
        });
        Ok(snapshot)
    }

    async fn fetch_market_activity_remote(&self) -> Result<MarketActivitySnapshot> {
        let mut last_error = None;
        for attempt in 0..=MAX_RETRIES {
            let response = self
                .client
                .get(MARKET_ACTIVITY_URL)
                .header(
                    "Referer",
                    "https://www.legulegu.com/stockdata/market-activity",
                )
                .send()
                .await;
            match response {
                Ok(response) => {
                    let status = response.status();
                    if status.is_success() {
                        let html = response
                            .text()
                            .await
                            .context("乐咕市场活跃度响应读取失败")?;
                        return parse_market_activity_html(&html);
                    }
                    let error = anyhow::anyhow!("HTTP {status}");
                    if status == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || status == reqwest::StatusCode::FORBIDDEN
                        || status == reqwest::StatusCode::REQUEST_TIMEOUT
                        || status.is_server_error()
                    {
                        last_error = Some(error);
                    } else {
                        return Err(error.context("乐咕市场活跃度返回 HTTP 错误"));
                    }
                }
                Err(error) => last_error = Some(anyhow::Error::new(error)),
            }
            if attempt < MAX_RETRIES {
                tokio::time::sleep(Duration::from_millis(u64::from(attempt + 1) * 300)).await;
            }
        }
        Err(last_error
            .unwrap_or_else(|| anyhow::anyhow!("未知网络错误"))
            .context("乐咕市场活跃度请求失败"))
    }
}

fn parse_market_activity_html(html: &str) -> Result<MarketActivitySnapshot> {
    let document = Html::parse_document(html);
    let chart_selector = Selector::parse("div[data-chart]")
        .map_err(|error| anyhow::anyhow!("涨跌分布选择器无效: {error:?}"))?;
    let mut charts = BTreeMap::new();
    for element in document.select(&chart_selector) {
        let Some(id) = element.value().attr("id") else {
            continue;
        };
        let Some(value) = element.value().attr("data-chart") else {
            continue;
        };
        if let Ok(count) = parse_u32(value) {
            charts.insert(id.to_string(), count);
        }
    }

    if !charts.contains_key("totalUp") && !charts.contains_key("totalDown") {
        bail!("乐咕市场活跃度页面缺少涨跌家数数据");
    }

    let rise_count = chart(&charts, "totalUp");
    let fall_count = chart(&charts, "totalDown");
    let flat_count = chart(&charts, "priceStop");
    let halt_count = chart(&charts, "pricePaused");
    let total_count = charts
        .get("total")
        .copied()
        .filter(|value| *value > 0)
        .unwrap_or_else(|| rise_count + fall_count + flat_count + halt_count);

    let (st_limit_up_count, st_limit_down_count) = parse_st_limit_counts(&document);
    let active_ratio = parse_active_ratio(&document).unwrap_or_else(|| {
        let breadth_total = rise_count + fall_count + flat_count;
        if breadth_total == 0 {
            0.0
        } else {
            f64::from(rise_count) / f64::from(breadth_total) * 100.0
        }
    });
    let timestamp = parse_activity_timestamp(&document)
        .unwrap_or_else(|| crate::utils::beijing_now().timestamp());

    let mut buckets = BTreeMap::new();
    for (key, id) in [
        (10, "up10To20"),
        (7, "up7To10"),
        (5, "up5To7"),
        (3, "up3To5"),
        (1, "up0To3"),
        (0, "priceStop"),
        (-1, "down0To3"),
        (-3, "down3To5"),
        (-5, "down5To7"),
        (-7, "down7To10"),
        (-10, "down10To20"),
    ] {
        buckets.insert(key, chart(&charts, id));
    }

    Ok(MarketActivitySnapshot {
        rise_count,
        fall_count,
        flat_count,
        limit_up_count: chart(&charts, "limitUp"),
        limit_down_count: chart(&charts, "limitDown"),
        real_limit_up_count: chart(&charts, "realLimitUp"),
        real_limit_down_count: chart(&charts, "realLimitDown"),
        st_limit_up_count,
        st_limit_down_count,
        halt_count,
        total_count,
        active_ratio,
        timestamp,
        buckets,
    })
}

fn chart(charts: &BTreeMap<String, u32>, id: &str) -> u32 {
    charts.get(id).copied().unwrap_or_default()
}

fn parse_u32(value: &str) -> Result<u32> {
    value
        .trim()
        .replace(',', "")
        .parse::<u32>()
        .with_context(|| format!("无法解析整数: {value}"))
}

fn parse_st_limit_counts(document: &Html) -> (u32, u32) {
    let Ok(row_selector) = Selector::parse("table tr") else {
        return (0, 0);
    };
    let Ok(cell_selector) = Selector::parse("td") else {
        return (0, 0);
    };

    let mut up = 0;
    let mut down = 0;
    for row in document.select(&row_selector) {
        let cells: Vec<String> = row
            .select(&cell_selector)
            .map(|cell| cell.text().collect::<String>().trim().to_string())
            .collect();
        if cells.len() < 2 {
            continue;
        }
        let first = cells[0].to_lowercase();
        if first.contains("st") && first.contains("涨停") {
            up = parse_u32(&cells[1]).unwrap_or_default();
        }
        if cells.len() >= 4 {
            let third = cells[2].to_lowercase();
            if third.contains("st") && third.contains("跌停") {
                down = parse_u32(&cells[3]).unwrap_or_default();
            }
        }
    }
    (up, down)
}

fn parse_active_ratio(document: &Html) -> Option<f64> {
    let selector = Selector::parse(".metric-activity .metric-value").ok()?;
    let text = document
        .select(&selector)
        .next()?
        .text()
        .collect::<String>();
    parse_percent(&text)
}

fn parse_activity_timestamp(document: &Html) -> Option<i64> {
    let selector = Selector::parse(".market-activity-time").ok()?;
    let text = document
        .select(&selector)
        .next()?
        .text()
        .collect::<String>();
    let naive = NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S").ok()?;
    let offset = FixedOffset::east_opt(8 * 3600)?;
    offset
        .from_local_datetime(&naive)
        .single()
        .map(|value| value.timestamp())
}

fn parse_percent(value: &str) -> Option<f64> {
    value
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f64>()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_html() -> &'static str {
        r#"
        <html><body>
          <div class="metric-activity"><span class="metric-value">30.77%</span></div>
          <div class="market-activity-time">2026-12-22 10:50:00</div>
          <table><tbody>
            <tr><td>上涨</td><td>1607</td><td>下跌</td><td>3421</td></tr>
            <tr><td>st st*涨停</td><td>4</td><td>st st*跌停</td><td>5</td></tr>
          </tbody></table>
          <div id="total" data-chart="5223"></div>
          <div id="totalUp" data-chart="1607"></div>
          <div id="totalDown" data-chart="3421"></div>
          <div id="limitUp" data-chart="31"></div>
          <div id="realLimitUp" data-chart="26"></div>
          <div id="limitDown" data-chart="22"></div>
          <div id="realLimitDown" data-chart="13"></div>
          <div id="up0To3" data-chart="1412"></div>
          <div id="up3To5" data-chart="104"></div>
          <div id="up5To7" data-chart="36"></div>
          <div id="up7To10" data-chart="25"></div>
          <div id="up10To20" data-chart="30"></div>
          <div id="down0To3" data-chart="2978"></div>
          <div id="down3To5" data-chart="308"></div>
          <div id="down5To7" data-chart="69"></div>
          <div id="down7To10" data-chart="15"></div>
          <div id="down10To20" data-chart="0"></div>
          <div id="priceStop" data-chart="187"></div>
          <div id="pricePaused" data-chart="8"></div>
        </body></html>
        "#
    }

    #[test]
    fn parses_market_activity_snapshot() {
        let snapshot = parse_market_activity_html(sample_html())
            .unwrap_or_else(|error| panic!("snapshot should parse: {error}"));
        assert_eq!(snapshot.rise_count, 1607);
        assert_eq!(snapshot.fall_count, 3421);
        assert_eq!(snapshot.flat_count, 187);
        assert_eq!(snapshot.halt_count, 8);
        assert_eq!(snapshot.total_count, 5223);
        assert_eq!(snapshot.limit_up_count, 31);
        assert_eq!(snapshot.limit_down_count, 22);
        assert_eq!(snapshot.st_limit_up_count, 4);
        assert_eq!(snapshot.st_limit_down_count, 5);
        assert!((snapshot.active_ratio - 30.77).abs() < 1e-6);
        assert_eq!(snapshot.buckets.get(&10), Some(&30));
        assert_eq!(snapshot.buckets.get(&-10), Some(&0));
        assert_eq!(snapshot.timestamp, 1_797_907_800);
    }
}
