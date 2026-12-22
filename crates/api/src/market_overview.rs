//! 市场全景与市场指标。
//!
//! 乐咕乐股提供涨跌家数、涨跌停和涨跌幅分布；东财涨停/炸板/昨日涨停池
//! 补充炸板率和昨日涨停今日平均涨幅，替代已不可用的选股宝 flash-api。

use anyhow::Result;

use crate::eastmoney::{EastmoneyClient, YesterdayLimitUpStock};
use crate::legu::{LeguClient, MarketActivitySnapshot};
use crate::utils::last_n_trading_days;
use crate::xuangubao::{MarketIndicatorPoint, MarketOverview, MarketPcpDistribution};

const POOL_DATE_LOOKBACK: usize = 12;

#[derive(Clone)]
pub struct MarketOverviewClient {
    eastmoney: EastmoneyClient,
    legu: LeguClient,
}

impl Default for MarketOverviewClient {
    fn default() -> Self {
        Self::new()
    }
}

impl MarketOverviewClient {
    #[must_use]
    pub fn new() -> Self {
        Self {
            eastmoney: EastmoneyClient::new(),
            legu: LeguClient::new(),
        }
    }

    /// 市场全景概览。
    ///
    /// `market_temperature` 使用乐咕的活跃度（0~100）作为市场宽度代理指标，
    /// 与选股宝原始温度算法不同，但方向一致且可从公开源稳定获得。
    ///
    /// # Errors
    /// 乐咕市场活跃度请求失败时返回错误；东财炸板/昨日涨停补充失败时降级为 0。
    pub async fn fetch_market_overview(&self) -> Result<MarketOverview> {
        let (activity, broken_count, yesterday_avg) = self.fetch_context().await?;
        Ok(MarketOverview {
            rise_count: activity.rise_count,
            fall_count: activity.fall_count,
            limit_up_count: activity.limit_up_count,
            limit_down_count: activity.limit_down_count,
            bomb_rate: bomb_rate(activity.limit_up_count, broken_count),
            market_temperature: activity.active_ratio,
            yesterday_limit_up_avg_pcp: yesterday_avg,
        })
    }

    /// 当前市场指标快照。
    ///
    /// 公开源没有选股宝原生的分时历史曲线，这里返回当前最新时点；调用方可按需
    /// 周期性采样落库构建自己的分时序列。
    ///
    /// # Errors
    /// 乐咕市场活跃度请求失败时返回错误。
    pub async fn fetch_market_indicator_line(&self) -> Result<Vec<MarketIndicatorPoint>> {
        let (activity, broken_count, yesterday_avg) = self.fetch_context().await?;
        let broken_ratio = bomb_rate(activity.limit_up_count, broken_count);
        Ok(vec![MarketIndicatorPoint {
            timestamp: activity.timestamp,
            rise_count: Some(activity.rise_count),
            fall_count: Some(activity.fall_count),
            limit_up_count: Some(activity.limit_up_count),
            limit_down_count: Some(activity.limit_down_count),
            limit_up_broken_count: Some(broken_count),
            limit_up_broken_ratio: Some(broken_ratio),
            market_temperature: Some(activity.active_ratio),
            yesterday_limit_up_avg_pcp: Some(yesterday_avg),
        }])
    }

    /// 全市场涨跌幅分布。
    ///
    /// # Errors
    /// 乐咕市场活跃度请求失败时返回错误。
    pub async fn fetch_market_pcp_distribution(&self) -> Result<MarketPcpDistribution> {
        let activity = self.legu.market_activity().await?;
        Ok(MarketPcpDistribution {
            buckets: activity.buckets,
            limit_up_count: activity.limit_up_count,
            limit_down_count: activity.limit_down_count,
            st_limit_up_count: activity.st_limit_up_count,
            st_limit_down_count: activity.st_limit_down_count,
            halt_count: activity.halt_count,
            total_count: activity.total_count,
            timestamp: activity.timestamp,
        })
    }

    async fn fetch_context(&self) -> Result<(MarketActivitySnapshot, u32, f64)> {
        let trade_date = self.latest_pool_date().await;

        let (activity_result, broken_result, yesterday_result) = tokio::join!(
            self.legu.market_activity(),
            self.eastmoney.broken_board_pool(&trade_date),
            self.eastmoney.yesterday_limit_up_pool(&trade_date),
        );

        let activity = activity_result?;
        let broken_count = match broken_result {
            Ok(rows) => u32::try_from(rows.len()).unwrap_or(u32::MAX),
            Err(error) => {
                tracing::warn!(date = %trade_date, %error, "东财炸板池请求失败，市场全景中炸板数降级为 0");
                0
            }
        };
        let yesterday_avg = match yesterday_result {
            Ok(rows) => average_change_ratio(&rows),
            Err(error) => {
                tracing::warn!(date = %trade_date, %error, "东财昨日涨停池请求失败，平均涨幅降级为 0");
                0.0
            }
        };

        Ok((activity, broken_count, yesterday_avg))
    }

    async fn latest_pool_date(&self) -> String {
        let dates = last_n_trading_days(POOL_DATE_LOOKBACK);
        for date in &dates {
            match self.eastmoney.limit_up_pool(date).await {
                Ok(rows) if !rows.is_empty() => return date.clone(),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(date = %date, %error, "东财涨停池探测交易日失败");
                }
            }
        }
        dates
            .into_iter()
            .next()
            .unwrap_or_else(|| crate::utils::beijing_now().format("%Y%m%d").to_string())
    }
}

fn bomb_rate(limit_up_count: u32, broken_count: u32) -> f64 {
    let denominator = limit_up_count.saturating_add(broken_count);
    if denominator == 0 {
        0.0
    } else {
        f64::from(broken_count) / f64::from(denominator)
    }
}

fn average_change_ratio(rows: &[YesterdayLimitUpStock]) -> f64 {
    let mut sum = 0.0;
    let mut count = 0u32;
    for value in rows.iter().filter_map(|row| row.change_percent) {
        sum += value;
        count = count.saturating_add(1);
    }
    if count == 0 {
        0.0
    } else {
        sum / f64::from(count) / 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_bomb_rate_and_yesterday_average() {
        assert!((bomb_rate(27, 18) - 0.4).abs() < 1e-9);
        assert_eq!(bomb_rate(0, 0), 0.0);

        let rows = vec![
            YesterdayLimitUpStock {
                code: "000001".to_string(),
                name: "A".to_string(),
                price: Some(10.0),
                limit_up_price: None,
                change_percent: Some(4.0),
                amount: None,
                float_market_cap: None,
                total_market_cap: None,
                turnover_rate: None,
                amplitude: None,
                speed: None,
                yesterday_first_seal_time: None,
                yesterday_consecutive_boards: None,
                industry: None,
                limit_up_stats: None,
            },
            YesterdayLimitUpStock {
                code: "000002".to_string(),
                name: "B".to_string(),
                price: Some(10.0),
                limit_up_price: None,
                change_percent: Some(-2.0),
                amount: None,
                float_market_cap: None,
                total_market_cap: None,
                turnover_rate: None,
                amplitude: None,
                speed: None,
                yesterday_first_seal_time: None,
                yesterday_consecutive_boards: None,
                industry: None,
                limit_up_stats: None,
            },
        ];
        assert!((average_change_ratio(&rows) - 0.01).abs() < 1e-9);
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn live_market_overview_and_distribution() {
        let client = MarketOverviewClient::new();
        let overview = client
            .fetch_market_overview()
            .await
            .unwrap_or_else(|error| panic!("overview failed: {error:#}"));
        assert!(overview.rise_count + overview.fall_count > 0);
        let points = client
            .fetch_market_indicator_line()
            .await
            .unwrap_or_else(|error| panic!("indicator line failed: {error:#}"));
        assert_eq!(points.len(), 1);
        let distribution = client
            .fetch_market_pcp_distribution()
            .await
            .unwrap_or_else(|error| panic!("distribution failed: {error:#}"));
        assert!(distribution.total_count > 0);
    }
}
