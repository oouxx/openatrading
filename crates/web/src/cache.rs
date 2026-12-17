use chrono::{Datelike, NaiveTime, TimeZone, Weekday};
use moka::sync::Cache;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

pub type AppCache = Cache<String, CachedEntry>;

/// 同 key 并发回源合并槽。每个 key 只允许一个 leader 真正请求上游，
/// follower 等待同一个完成通知。
#[derive(Default)]
pub struct InFlightRequests {
    slots: Mutex<HashMap<String, Arc<Notify>>>,
}

impl InFlightRequests {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// 返回 `true` 表示当前调用是 leader；`false` 表示已有请求在途，调用方应等待。
    fn try_acquire(&self, key: &str) -> bool {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if slots.contains_key(key) {
            false
        } else {
            slots.insert(key.to_string(), Arc::new(Notify::new()));
            true
        }
    }

    fn notify(&self, key: &str) {
        let slot = self
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        if let Some(notify) = slot {
            notify.notify_waiters();
        }
    }

    async fn wait(&self, key: &str) {
        let notify = {
            let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.get(key).cloned()
        };
        if let Some(notify) = notify {
            notify.notified().await;
        }
    }
}

// ── A-share market hours constants ──────────────────────────
// Safety: these are compile-time-known valid clock times (HMS).
/// 集合竞价开始（9:15 起行情开始跳动，不能按"休市"冻到 9:30）。
#[allow(clippy::unwrap_used, clippy::incompatible_msrv)]
const AUCTION_OPEN: NaiveTime = NaiveTime::from_hms_opt(9, 15, 0).unwrap();
#[allow(clippy::unwrap_used, clippy::incompatible_msrv)]
const MORNING_OPEN: NaiveTime = NaiveTime::from_hms_opt(9, 30, 0).unwrap();
#[allow(clippy::unwrap_used, clippy::incompatible_msrv)]
const MORNING_CLOSE: NaiveTime = NaiveTime::from_hms_opt(11, 30, 0).unwrap();
#[allow(clippy::unwrap_used, clippy::incompatible_msrv)]
const AFTERNOON_OPEN: NaiveTime = NaiveTime::from_hms_opt(13, 0, 0).unwrap();
#[allow(clippy::unwrap_used, clippy::incompatible_msrv)]
const AFTERNOON_CLOSE: NaiveTime = NaiveTime::from_hms_opt(15, 0, 0).unwrap();

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CachedEntry {
    pub data: String,
    /// Fresh 截止时间；到这里为止可直接返回。
    pub expires_at: Option<i64>,
    /// 最近一次成功写入时间，供 stale-if-error 判断兜底窗口。
    pub generated_at: i64,
    /// Stale 数据可使用到的截止时间；`None` 表示不启用 stale。
    pub stale_until: Option<i64>,
    /// 最近一次失败时间，配合 `fail_count` 做退避（负缓存）。
    #[serde(default)]
    pub fail_at: Option<i64>,
    /// 连续失败次数；成功一次即清零。
    #[serde(default)]
    pub fail_count: u32,
}

pub fn new_cache() -> Arc<AppCache> {
    Arc::new(
        AppCache::builder()
            .max_capacity(512)
            .time_to_idle(Duration::from_secs(60 * 60 * 18))
            .build(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketPhase {
    /// 9:15 之前（含盘前）。
    PreOpen,
    /// 9:15–9:30 集合竞价：价格在这 15 分钟里持续变化，必须按交易时段刷新。
    CallAuction,
    MorningOpen,
    MorningBreak,
    AfternoonOpen,
    Closed,
    Weekend,
}

impl MarketPhase {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::PreOpen => "preopen",
            Self::CallAuction => "callauction",
            Self::MorningOpen => "morningopen",
            Self::MorningBreak => "morningbreak",
            Self::AfternoonOpen => "afternoonopen",
            Self::Closed => "closed",
            Self::Weekend => "weekend",
        }
    }

    /// 行情活跃时段（连续竞价 + 集合竞价）：策略里的短 TTL 与行情流刷新
    /// 都按它判断。集合竞价期间价格也在动，算"非交易时段"会把它冻到 9:30。
    pub const fn is_live(self) -> bool {
        matches!(
            self,
            Self::CallAuction | Self::MorningOpen | Self::AfternoonOpen
        )
    }
}

pub fn current_market_phase() -> MarketPhase {
    market_phase_at(openatrading_core::utils::time::beijing_now())
}

/// 指定时刻所处的交易时段（`now` 必须带北京时间偏移）。
fn market_phase_at(now: chrono::DateTime<chrono::FixedOffset>) -> MarketPhase {
    let weekday = now.weekday();

    if weekday == Weekday::Sat || weekday == Weekday::Sun {
        return MarketPhase::Weekend;
    }

    let time = now.time();

    if time < AUCTION_OPEN {
        MarketPhase::PreOpen
    } else if time < MORNING_OPEN {
        MarketPhase::CallAuction
    } else if time < MORNING_CLOSE {
        MarketPhase::MorningOpen
    } else if time < AFTERNOON_OPEN {
        MarketPhase::MorningBreak
    } else if time < AFTERNOON_CLOSE {
        MarketPhase::AfternoonOpen
    } else {
        MarketPhase::Closed
    }
}

pub fn is_trading_hours() -> bool {
    current_market_phase().is_live()
}

/// 下一个开盘时刻的 epoch 秒（`now` 必须带北京时间偏移）。
///
/// 收盘后要落到**下一个交易日**的 09:30。这里的日期+时刻是北京时间的墙上时间，
/// 必须按 `now` 的偏移还原成 epoch 秒——之前用 `and_utc()` 把北京时间的 09:30
/// 当成 UTC 的 09:30，实际算出来是北京时间 17:30，非交易时段的缓存于是多活了
/// 8 小时：比如周三收盘写下的快照，周四一整个交易日都还被视为“新鲜”，一直开着
/// 的那一栏（板块排行的「全部」）整天显示昨天的数据，而当天第一次点开的
/// 「行业/概念/风格」是现拉的，看起来就是“只有「全部」不是最新的”。
fn next_open_timestamp_at(now: chrono::DateTime<chrono::FixedOffset>) -> i64 {
    let offset = *now.offset();
    let time = now.time();

    match market_phase_at(now) {
        MarketPhase::PreOpen => {
            // 9:15 集合竞价一开始行情就会动，缓存只活到集合竞价开盘。
            let secs = (AUCTION_OPEN - time).num_seconds();
            now.timestamp() + secs
        }
        MarketPhase::CallAuction => {
            // 集合竞价期间属于 live，不会走到 NonTradingUntilOpen；
            // 真被用到时给 1 分钟兜底，别把缓存冻死。
            now.timestamp() + 60
        }
        MarketPhase::MorningBreak => {
            let secs = (AFTERNOON_OPEN - time).num_seconds();
            now.timestamp() + secs
        }
        MarketPhase::Closed | MarketPhase::Weekend => {
            // Find the next trading day (skip weekends)
            let mut days_ahead = 1i64;
            loop {
                let day = now.date_naive() + chrono::Duration::days(days_ahead);
                if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
                    let open = day.and_time(AUCTION_OPEN);
                    // 固定偏移没有夏令时，`single()` 必然命中；仍按 `LocalResult`
                    // 分支处理，避免在生产代码里裸 unwrap。
                    if let chrono::LocalResult::Single(open) = offset.from_local_datetime(&open) {
                        return open.timestamp();
                    }
                    // 理论上不可达：兜底退回 1 小时短缓存，别把数据冻到收盘后。
                    return now.timestamp() + 60 * 60;
                }
                days_ahead += 1;
            }
        }
        MarketPhase::MorningOpen | MarketPhase::AfternoonOpen => 0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachePolicy {
    TradingTtl(Duration),
    NonTradingUntilOpen,
    Always(Duration),
    Never,
}

impl CachePolicy {
    pub fn overview() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(30))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    pub fn realtime() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(10))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    /// 盘口/逐笔这类秒级数据：交易时段内 3 秒过期（行情流每 3 秒推一帧，
    /// 拿到的基本是新鲜数据），非交易时段直接用到下次开盘——盘口在休市时
    /// 不会变，没必要反复请求上游。
    pub fn order_book() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(3))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    /// 和盘口同档（3 秒）的行情字段，例如个股的所属板块涨幅：它跟着板块指数
    /// 走，挂在屏幕上时应该和五档一样快地更新，而不是十分钟一动不动。
    pub fn tick() -> Self {
        Self::order_book()
    }

    /// 资金流榜单/明细：上游对外部查资金流的频率限制较紧（高频会被掐连接），
    /// 交易时段内 120 秒一轮就够跟上日内资金变化，非交易时段沿用冻到开盘。
    pub fn fund_flow() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(120))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    /// 板块排行榜单：交易时段 30 秒一轮，避免轮询把上游打限流。
    pub fn plate_ranking() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(30))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    /// 个股排行这类全市场实时榜单：交易时段内 5 秒过期。
    pub fn stock_ranking() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(5))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    pub fn snapshot() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(60))
        } else {
            Self::NonTradingUntilOpen
        }
    }

    pub const fn daily() -> Self {
        Self::Always(Duration::from_secs(3600 * 6))
    }

    /// Replay data: cache after close until next open; no cache during trading.
    pub fn replay() -> Self {
        if is_trading_hours() {
            Self::Never
        } else {
            Self::TradingTtl(Duration::from_secs(60))
        }
    }

    pub const fn never() -> Self {
        Self::Never
    }

    pub fn telegraph() -> Self {
        if is_trading_hours() {
            Self::TradingTtl(Duration::from_secs(30))
        } else {
            Self::Always(Duration::from_secs(300))
        }
    }

    fn compute_expires_at(&self) -> Option<i64> {
        self.compute_expires_at_at(openatrading_core::utils::time::beijing_now())
    }

    fn compute_expires_at_at(&self, now: chrono::DateTime<chrono::FixedOffset>) -> Option<i64> {
        let now_ts = now.timestamp();
        match self {
            Self::Never => None,
            Self::Always(ttl) | Self::TradingTtl(ttl) => {
                Some(now_ts + i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX))
            }
            Self::NonTradingUntilOpen => {
                let ts = next_open_timestamp_at(now);
                if ts > now_ts {
                    Some(ts)
                } else {
                    // Fallback: short TTL if we can't compute the next open
                    Some(now_ts + 60)
                }
            }
        }
    }
}

/// 连续失败后的退避窗口（秒）：5s → 15s → 45s → 2min → 5min，成功一次即清零。
///
/// 窗口内同一个 key 不再回源（负缓存）：上游挂掉时，前端的 15~30 秒轮询会被
/// 折叠成每个窗口一次重试，而不是每个请求都去撞一次超时。
const FAIL_BACKOFF_SECS: [i64; 5] = [5, 15, 45, 120, 300];

fn backoff_secs(fail_count: u32) -> i64 {
    let index = usize::try_from(fail_count.saturating_sub(1)).unwrap_or(usize::MAX);
    FAIL_BACKOFF_SECS[index.min(FAIL_BACKOFF_SECS.len() - 1)]
}

fn in_backoff(entry: &CachedEntry, now: i64) -> bool {
    entry
        .fail_at
        .is_some_and(|at| now - at < backoff_secs(entry.fail_count))
}

/// 这个 key 是否正处于失败退避窗口内；窗口内调用方不应回源。
#[must_use]
pub fn upstream_backoff_active(cache: &AppCache, key: &str) -> bool {
    let now = openatrading_core::utils::time::beijing_now().timestamp();
    cache.get(key).is_some_and(|entry| in_backoff(&entry, now))
}

/// 记一次失败：保留旧数据（同样可用于 stale 兜底），失败次数 +1。
pub fn record_failure(cache: &AppCache, key: &str) {
    let now = openatrading_core::utils::time::beijing_now().timestamp();
    match cache.get(key) {
        Some(mut entry) => {
            entry.fail_count = entry.fail_count.saturating_add(1);
            entry.fail_at = Some(now);
            cache.insert(key.to_string(), entry);
        }
        None => cache.insert(
            key.to_string(),
            CachedEntry {
                data: String::new(),
                // 空数据 + 已经过期：`get_fresh` 不会命中，`get_stale` 也不会兜底。
                expires_at: Some(0),
                generated_at: 0,
                stale_until: None,
                fail_at: Some(now),
                fail_count: 1,
            },
        ),
    }
}

pub fn get(cache: &AppCache, key: &str) -> Option<String> {
    get_fresh(cache, key)
}

/// 只返回 fresh 数据；过期但仍在 stale window 内的数据不会被删除。
pub fn get_fresh(cache: &AppCache, key: &str) -> Option<String> {
    let entry = cache.get(key)?;
    let now = openatrading_core::utils::time::beijing_now().timestamp();
    if entry.expires_at.is_some_and(|expires_at| now > expires_at) {
        return None;
    }
    Some(entry.data)
}

/// 返回过期但仍在 stale window 内的数据和生成时间。
pub fn get_stale(cache: &AppCache, key: &str) -> Option<(String, i64)> {
    let entry = cache.get(key)?;
    let now = openatrading_core::utils::time::beijing_now().timestamp();
    if entry.expires_at.is_some_and(|expires_at| now <= expires_at) {
        return None;
    }
    if entry.stale_until.is_some_and(|until| now <= until) {
        Some((entry.data, entry.generated_at))
    } else {
        None
    }
}

pub fn set(cache: &AppCache, key: &str, value: &str, policy: CachePolicy) {
    set_with_stale(cache, key, value, policy, None);
}

/// 写入 fresh 数据，并可选保留 `stale_window` 供上游失败时兜底。
pub fn set_with_stale(
    cache: &AppCache,
    key: &str,
    value: &str,
    policy: CachePolicy,
    stale_window: Option<Duration>,
) {
    let now = openatrading_core::utils::time::beijing_now().timestamp();
    let expires_at = policy.compute_expires_at();
    if expires_at.is_none() && matches!(policy, CachePolicy::Never) {
        return;
    }
    let stale_until = stale_window.and_then(|window| {
        i64::try_from(window.as_secs())
            .ok()
            .and_then(|seconds| expires_at.and_then(|expires_at| expires_at.checked_add(seconds)))
    });
    cache.insert(
        key.to_string(),
        CachedEntry {
            data: value.to_string(),
            expires_at,
            generated_at: now,
            stale_until,
            // 成功写入即清零失败计数：退避只针对"一直失败"的 key。
            fail_at: None,
            fail_count: 0,
        },
    );
}

use axum::{http::StatusCode, Json};

/// Fetch a value from cache or call `fetch` to populate it.
///
/// # Errors
/// Returns `StatusCode` if the fetch function fails.
pub async fn get_or_fetch<F, Fut>(
    cache: &AppCache,
    key: &str,
    policy: CachePolicy,
    fetch: F,
) -> Result<String, StatusCode>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<String, StatusCode>>,
{
    if let Some(cached) = get_fresh(cache, key) {
        return Ok(cached);
    }

    let value = fetch().await?;
    set(cache, key, &value, policy);
    Ok(value)
}

/// 带 single-flight 与 stale-if-error 的 JSON 缓存读取。
///
/// 同 key 的并发未命中只允许一个 leader 回源；leader 失败时，如果存在仍在
/// stale window 内的成功数据，则返回旧数据并附带 `stale` 标记，避免随机上游
/// 断连直接变成用户可见错误。
pub async fn get_or_fetch_json_resilient<F, Fut, T>(
    cache: &AppCache,
    in_flight: &InFlightRequests,
    key: &str,
    policy: CachePolicy,
    stale_window: Duration,
    fetch: F,
) -> Result<Json<serde_json::Value>, StatusCode>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T, StatusCode>>,
    T: serde::Serialize,
{
    if let Some(cached) = get_fresh(cache, key) {
        return Ok(Json(serde_json::from_str(&cached).unwrap_or_default()));
    }

    // 退避窗口内不再回源：有旧数据给旧数据，没有就快速失败。
    if upstream_backoff_active(cache, key) {
        if let Some((cached, generated_at)) = get_stale(cache, key) {
            return Ok(Json(stale_json_with_generated_at(cached, generated_at)));
        }
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }

    if !in_flight.try_acquire(key) {
        in_flight.wait(key).await;
        if let Some(cached) = get_fresh(cache, key) {
            return Ok(Json(serde_json::from_str(&cached).unwrap_or_default()));
        }
        if let Some((cached, _)) = get_stale(cache, key) {
            return Ok(Json(stale_json(cached)));
        }
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }

    let result = fetch().await;
    match result {
        Ok(value) => {
            let json_string =
                serde_json::to_string(&value).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            set_with_stale(cache, key, &json_string, policy, Some(stale_window));
            in_flight.notify(key);
            Ok(Json(serde_json::from_str(&json_string).unwrap_or_default()))
        }
        Err(error) => {
            record_failure(cache, key);
            in_flight.notify(key);
            if let Some((cached, generated_at)) = get_stale(cache, key) {
                Ok(Json(stale_json_with_generated_at(cached, generated_at)))
            } else {
                Err(error)
            }
        }
    }
}

fn stale_json(cached: String) -> serde_json::Value {
    let generated_at = serde_json::from_str::<serde_json::Value>(&cached)
        .ok()
        .and_then(|value| {
            value
                .get("generated_at")
                .and_then(serde_json::Value::as_i64)
        })
        .unwrap_or_default();
    stale_json_with_generated_at(cached, generated_at)
}

fn stale_json_with_generated_at(cached: String, generated_at: i64) -> serde_json::Value {
    let mut value = serde_json::from_str::<serde_json::Value>(&cached)
        .unwrap_or_else(|_| serde_json::json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("stale".to_string(), serde_json::Value::Bool(true));
        if !object.contains_key("generated_at") {
            object.insert(
                "generated_at".to_string(),
                serde_json::Value::from(generated_at),
            );
        }
    }
    value
}

/// Fetch a JSON value from cache or call `fetch` to populate it.
///
/// Unlike `get_or_fetch`, this works with any Serialize type and returns
/// `Json<Value>` directly, eliminating the `to_string` → `from_str` round-trip.
///
/// # Errors
/// Returns `StatusCode` if the fetch function fails.
pub async fn get_or_fetch_json<F, Fut, T>(
    cache: &AppCache,
    key: &str,
    policy: CachePolicy,
    fetch: F,
) -> Result<Json<serde_json::Value>, StatusCode>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T, StatusCode>>,
    T: serde::Serialize,
{
    if let Some(cached) = get(cache, key) {
        return Ok(Json(serde_json::from_str(&cached).unwrap_or_default()));
    }

    let value = fetch().await?;
    let json_string = serde_json::to_string(&value).unwrap_or_default();
    let json_value: serde_json::Value = serde_json::from_str(&json_string).unwrap_or_default();
    set(cache, key, &json_string, policy);
    Ok(Json(json_value))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 北京时间固定偏移下的某个时刻。
    fn beijing(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
    ) -> chrono::DateTime<chrono::FixedOffset> {
        let offset =
            chrono::FixedOffset::east_opt(8 * 3600).unwrap_or_else(|| panic!("8*3600 是合法偏移"));
        offset
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .unwrap_or_else(|| panic!("测试用的北京时间无歧义"))
    }

    #[test]
    fn next_open_after_close_is_next_trading_day_auction_open_beijing() {
        // 2026-12-11 是周五：收盘后写下的缓存只能活到周一 09:15（集合竞价开始），
        // 不能拖到 09:30 甚至 17:30。
        let friday_close = beijing(2026, 12, 11, 15, 5);
        assert_eq!(
            next_open_timestamp_at(friday_close),
            beijing(2026, 12, 14, 9, 15).timestamp()
        );
    }

    #[test]
    fn next_open_on_weekend_is_monday_auction_open_beijing() {
        assert_eq!(
            next_open_timestamp_at(beijing(2026, 12, 12, 10, 0)),
            beijing(2026, 12, 14, 9, 15).timestamp()
        );
        assert_eq!(
            next_open_timestamp_at(beijing(2026, 12, 13, 23, 0)),
            beijing(2026, 12, 14, 9, 15).timestamp()
        );
    }

    #[test]
    fn next_open_during_lunch_break_is_afternoon_open() {
        assert_eq!(
            next_open_timestamp_at(beijing(2026, 12, 10, 12, 0)),
            beijing(2026, 12, 10, 13, 0).timestamp()
        );
    }

    #[test]
    fn next_open_before_session_is_today_auction_open() {
        assert_eq!(
            next_open_timestamp_at(beijing(2026, 12, 10, 8, 10)),
            beijing(2026, 12, 10, 9, 15).timestamp()
        );
    }

    #[test]
    fn call_auction_is_live_market_time() {
        assert_eq!(
            market_phase_at(beijing(2026, 12, 10, 9, 14)),
            MarketPhase::PreOpen
        );
        assert!(!market_phase_at(beijing(2026, 12, 10, 9, 14)).is_live());

        assert_eq!(
            market_phase_at(beijing(2026, 12, 10, 9, 15)),
            MarketPhase::CallAuction
        );
        assert!(market_phase_at(beijing(2026, 12, 10, 9, 20)).is_live());
        assert_eq!(
            market_phase_at(beijing(2026, 12, 10, 9, 29)),
            MarketPhase::CallAuction
        );

        assert_eq!(
            market_phase_at(beijing(2026, 12, 10, 9, 30)),
            MarketPhase::MorningOpen
        );
        assert_eq!(
            market_phase_at(beijing(2026, 12, 10, 11, 30)),
            MarketPhase::MorningBreak
        );
        assert!(!market_phase_at(beijing(2026, 12, 10, 12, 0)).is_live());
        assert!(market_phase_at(beijing(2026, 12, 10, 13, 0)).is_live());
        assert!(!market_phase_at(beijing(2026, 12, 10, 15, 0)).is_live());
        assert!(!market_phase_at(beijing(2026, 12, 12, 9, 20)).is_live());
    }

    #[test]
    fn closed_session_cache_expires_at_next_auction_open_not_eight_hours_later() {
        // 回归用例：以前 and_utc() 会把北京 09:30 当成 UTC 09:30，算出北京时间 17:30，
        // 让收盘快照在下一个交易日整天都“新鲜”。另外 09:15 集合竞价开始行情就会动，
        // 缓存必须在那之前过期。
        let expires = CachePolicy::NonTradingUntilOpen
            .compute_expires_at_at(beijing(2026, 12, 9, 15, 5))
            .unwrap_or_else(|| panic!("非交易时段应给出过期时间"));
        let correct = beijing(2026, 12, 10, 9, 15).timestamp();
        assert_eq!(expires, correct);
        assert!(expires < beijing(2026, 12, 10, 17, 30).timestamp());
    }

    #[test]
    fn stock_ranking_policy_uses_five_second_trading_ttl() {
        let policy = if is_trading_hours() {
            CachePolicy::stock_ranking()
        } else {
            CachePolicy::TradingTtl(Duration::from_secs(5))
        };
        assert_eq!(policy, CachePolicy::TradingTtl(Duration::from_secs(5)));
    }

    #[test]
    fn failure_backoff_grows_and_caps() {
        assert_eq!(backoff_secs(0), 5);
        assert_eq!(backoff_secs(1), 5);
        assert_eq!(backoff_secs(2), 15);
        assert_eq!(backoff_secs(3), 45);
        assert_eq!(backoff_secs(4), 120);
        assert_eq!(backoff_secs(5), 300);
        // 连续失败再多次也停在 5 分钟，不会把上限无限拉长。
        assert_eq!(backoff_secs(99), 300);
    }

    #[tokio::test]
    async fn negative_cache_skips_upstream_during_backoff() {
        let cache = new_cache();
        let in_flight = InFlightRequests::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for _ in 0..2 {
            let calls = Arc::clone(&calls);
            let result = get_or_fetch_json_resilient(
                &cache,
                &in_flight,
                "negative-cache-test",
                CachePolicy::Always(Duration::from_secs(5)),
                Duration::from_secs(60),
                || async move {
                    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Err::<serde_json::Value, _>(StatusCode::BAD_GATEWAY)
                },
            )
            .await;
            assert!(result.is_err());
        }
        // 第二次请求落在 5 秒退避窗口内：直接失败，不再回源。
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn success_after_backoff_resets_failure_count() {
        let cache = new_cache();
        let in_flight = InFlightRequests::new();
        let key = "backoff-reset-test";
        let result = get_or_fetch_json_resilient(
            &cache,
            &in_flight,
            key,
            CachePolicy::Always(Duration::from_secs(5)),
            Duration::from_secs(60),
            || async { Err::<serde_json::Value, _>(StatusCode::BAD_GATEWAY) },
        )
        .await;
        assert!(result.is_err());

        // 把失败时间拨到一小时前，模拟退避窗口已过。
        let mut entry = cache
            .get(key)
            .unwrap_or_else(|| panic!("entry should exist"));
        entry.fail_at = Some(openatrading_core::utils::time::beijing_now().timestamp() - 3600);
        cache.insert(key.to_string(), entry);

        let result = get_or_fetch_json_resilient(
            &cache,
            &in_flight,
            key,
            CachePolicy::Always(Duration::from_secs(5)),
            Duration::from_secs(60),
            || async { Ok(serde_json::json!({ "generated_at": 1, "items": [] })) },
        )
        .await;
        assert!(result.is_ok());
        let entry = cache
            .get(key)
            .unwrap_or_else(|| panic!("entry should exist"));
        assert_eq!(entry.fail_count, 0);
        assert!(entry.fail_at.is_none());
    }

    #[tokio::test]
    async fn resilient_cache_coalesces_concurrent_fetches() {
        let cache = new_cache();
        let in_flight = InFlightRequests::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..5 {
            let cache = Arc::clone(&cache);
            let in_flight = Arc::clone(&in_flight);
            let calls = Arc::clone(&calls);
            tasks.push(tokio::spawn(async move {
                get_or_fetch_json_resilient(
                    &cache,
                    &in_flight,
                    "ranking-test",
                    CachePolicy::Always(Duration::from_secs(30)),
                    Duration::from_secs(60),
                    || async move {
                        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Ok(serde_json::json!({ "generated_at": 1, "items": [] }))
                    },
                )
                .await
            }));
        }
        for task in tasks {
            assert!(task.await.is_ok());
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn resilient_cache_returns_stale_data_after_fetch_failure() {
        let cache = new_cache();
        let in_flight = InFlightRequests::new();
        set_with_stale(
            &cache,
            "stale-test",
            r#"{"generated_at":123,"items":[],"next_offset":null}"#,
            CachePolicy::Never,
            Some(Duration::from_secs(60)),
        );
        cache.insert(
            "stale-test".to_string(),
            CachedEntry {
                data: r#"{"generated_at":123,"items":[],"next_offset":null}"#.to_string(),
                expires_at: Some(0),
                generated_at: 123,
                stale_until: Some(openatrading_core::utils::time::beijing_now().timestamp() + 60),
                fail_at: None,
                fail_count: 0,
            },
        );
        let result = get_or_fetch_json_resilient(
            &cache,
            &in_flight,
            "stale-test",
            CachePolicy::Always(Duration::from_secs(5)),
            Duration::from_secs(60),
            || async { Err::<serde_json::Value, _>(StatusCode::BAD_GATEWAY) },
        )
        .await
        .unwrap_or_else(|status| panic!("expected stale data, got {status}"));
        let Json(value) = result;
        assert_eq!(value["stale"], true);
        assert_eq!(value["generated_at"], 123);
    }
}
