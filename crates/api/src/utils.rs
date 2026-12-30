use std::time::Duration;

use anyhow::{bail, Result};
use chrono::{Datelike, FixedOffset, NaiveDate, Utc};

/// 多数行情源码共用的浏览器 UA。
pub(crate) const BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";

/// 构造统一配置的 `reqwest` 客户端。
///
/// # Panics
/// Panics if the HTTP client cannot be built.
#[must_use]
pub(crate) fn build_http_client(user_agent: &str, timeout: Option<Duration>) -> reqwest::Client {
    let mut builder = reqwest::Client::builder().user_agent(user_agent);
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    builder
        .build()
        .unwrap_or_else(|error| panic!("failed to build reqwest client: {error}"))
}

/// 北京时间偏移（UTC+8）。
///
/// # Panics
/// Panics if the UTC+8 offset is invalid (should never happen).
#[must_use]
pub fn beijing_offset() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap_or_else(|| panic!("8*3600 is a valid offset"))
}

/// Get current datetime in Beijing timezone (UTC+8).
pub fn beijing_now() -> chrono::DateTime<FixedOffset> {
    chrono::Utc::now().with_timezone(&beijing_offset())
}

/// Get current timestamp in milliseconds (Beijing time).
///
/// # Panics
/// Panics if the UTC+8 offset is invalid (should never happen).
pub fn now_ts() -> i64 {
    Utc::now()
        .with_timezone(&beijing_offset())
        .timestamp_millis()
}

/// Get the last `n` trading days as date strings (YYYYMMDD).
///
/// # Panics
/// Panics if the date arithmetic underflows (should never happen with current dates).
pub fn last_n_trading_days(n: usize) -> Vec<String> {
    last_n_trading_dates(n)
        .into_iter()
        .map(|date| date.format("%Y%m%d").to_string())
        .collect()
}

/// Get the last `n` trading days as ISO date strings (YYYY-MM-DD).
///
/// # Panics
/// Panics if the date arithmetic underflows (should never happen with current dates).
pub fn last_n_trading_days_iso(n: usize) -> Vec<String> {
    last_n_trading_dates(n)
        .into_iter()
        .map(|date| date.format("%Y-%m-%d").to_string())
        .collect()
}

fn last_n_trading_dates(n: usize) -> Vec<NaiveDate> {
    let mut dates = Vec::with_capacity(n);
    let mut current = Utc::now().with_timezone(&beijing_offset()).date_naive();
    // If today is a weekend, start from Friday.
    while dates.len() < n {
        match current.weekday() {
            chrono::Weekday::Sat | chrono::Weekday::Sun => {
                current = current
                    .pred_opt()
                    .unwrap_or_else(|| panic!("current date is not NaiveDate::MIN"));
            }
            _ => {
                dates.push(current);
                current = current
                    .pred_opt()
                    .unwrap_or_else(|| panic!("current date is not NaiveDate::MIN"));
            }
        }
    }
    dates
}

/// 将 `YYYYMMDD` 或 `YYYY-MM-DD` 规范化为 `YYYYMMDD`。
///
/// # Errors
/// Returns an error if the input does not contain a valid calendar date.
pub fn compact_date(input: &str) -> Result<String> {
    let digits: String = input.chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 8 {
        bail!("日期必须是 YYYYMMDD 或 YYYY-MM-DD: {input}");
    }
    if let Err(error) = chrono::NaiveDate::parse_from_str(&digits, "%Y%m%d") {
        bail!("非法日期 {input}: {error}");
    }
    Ok(digits)
}

/// 将 A 股股票/指数代码规范化为 Yahoo Finance symbol
///
/// # Errors
/// Returns an error if the input code cannot be parsed or the exchange cannot be inferred.
pub fn to_yahoo_symbol(input: &str) -> Result<String> {
    let input = input.trim();

    // 1. 已经是 Yahoo 格式（含 .SS / .SZ / .BJ 等）
    if let Some((code, suffix)) = input.split_once('.') {
        let suffix_upper = suffix.to_uppercase();
        match suffix_upper.as_str() {
            "SS" | "SZ" | "BJ" | "HK" | "TW" => {
                let normalized_code = normalize_code(code)?;
                return Ok(format!("{normalized_code}.{suffix_upper}"));
            }
            _ => {}
        }
    }

    // 2. 带交易所前缀，如 SH600000 / SZ000001 / sh.600000 / bj430047
    let (maybe_exchange, raw_code) = parse_prefixed(input);

    // 3. 规范化为6位纯数字
    let code = normalize_code(raw_code)?;

    // 4. 确定交易所后缀
    let suffix = if let Some(ex) = maybe_exchange {
        match ex.to_uppercase().as_str() {
            "SH" | "SS" => "SS",
            "SZ" => "SZ",
            "BJ" => "BJ",
            _ => bail!("未知交易所前缀: {ex}"),
        }
    } else {
        infer_exchange(&code)?
    };

    Ok(format!("{code}.{suffix}"))
}

fn parse_prefixed(input: &str) -> (Option<&str>, &str) {
    let upper = input.to_uppercase();
    for prefix in ["SH", "SZ", "SS", "BJ"] {
        if upper.starts_with(prefix) {
            let rest = &input[prefix.len()..];
            let rest = rest.trim_start_matches(['.', '-', '_']);
            return (Some(&input[..prefix.len()]), rest);
        }
    }
    (None, input)
}

fn normalize_code(raw: &str) -> Result<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        bail!("输入不含任何数字: {raw:?}");
    }
    if digits.len() > 6 {
        bail!("代码位数超过6位: {digits}");
    }
    Ok(format!("{digits:0>6}"))
}

/// 北交所号段：43/83/87/88 存量代码、920 新代码段、899 北证指数。
pub fn is_bj_code(code: &str) -> bool {
    let p2 = code.get(0..2).unwrap_or_default();
    let p3 = code.get(0..3).unwrap_or_default();
    matches!(p2, "43" | "83" | "87" | "88") || p3 == "920" || p3 == "899"
}

/// 解析 `sh600519` / `sz000001` / `bj430047` 这类带交易所前缀的代码，
/// 返回 `(Yahoo symbol, 6 位代码)`。
#[must_use]
pub fn parse_prefixed_symbol(raw: &str) -> Option<(String, String)> {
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

/// 从 JSON 对象按 key 取数字；兼容上游把数字编码成字符串。
pub(crate) fn json_f64(row: &serde_json::Value, key: &str) -> Option<f64> {
    row.get(key).and_then(|value| {
        value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
    })
}

/// ST / *ST 股票名称判断。
pub(crate) fn is_st_name(name: &str) -> bool {
    name.to_ascii_uppercase().contains("ST")
}

/// 根据代码推断所属交易所
///
/// 返回值：
/// - "SS" 上海证券交易所（主板、科创板、ETF/LOF、债券、`000xxx` 上证指数等）
/// - "SZ" 深圳证券交易所（主板、创业板、ETF/LOF、可转债、`399xxx` 深证指数等）
/// - "BJ" 北京证券交易所（含 `899xxx` 北证指数）
///
/// 注意 `000xxx` 的**裸码**天然歧义（`000001` 既是上证指数也是平安银行），
/// 这里一律按深市个股处理；要指数必须带 `.SS` 后缀。
fn infer_exchange(code: &str) -> Result<&'static str> {
    if code.is_empty() {
        bail!("空代码");
    }
    if code.len() < 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        bail!("代码格式不正确，需为 6 位数字代码: '{code}'");
    }

    let p2 = &code[0..2];
    let p3 = &code[0..3];

    // 北交所号段深市没有，可以无条件推断。
    if is_bj_code(code) {
        return Ok("BJ");
    }

    // 深证指数：399xxx（深市个股、ETF、债券都不占这一段）
    if p3 == "399" {
        return Ok("SZ");
    }

    // 上海证券交易所：个股 + 全部场内基金（5xxxxx 是沪市基金专用段，
    // ETF/LOF/封闭式基金都在这儿，深市基金走 15/16/18 开头，不冲突）
    let is_sh = matches!(p3, "600" | "601" | "603" | "605" | "688" | "900")
        || code.starts_with('5')
        || matches!(p2, "10" | "11"); // 国债/公司债/可转债

    if is_sh {
        return Ok("SS");
    }

    // 深圳证券交易所
    let is_shenzhen = matches!(
        p3,
        "000" | "001" | "002" | "003" | "004"
            | "005" | "006" | "007" | "008"
            | "009"                           // 主板（含备用的 004-009 段）
            | "300" | "301"                     // 创业板
            | "200"                              // B股
    ) || matches!(p2, "15" | "16" | "18") // 场内基金
        || matches!(p3, "123" | "127" | "128" | "129" | "148" | "149"); // 可转债

    if is_shenzhen {
        return Ok("SZ");
    }

    bail!("无法推断交易所，代码 '{code}' 不在已知前缀范围内")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_standard_codes() {
        assert_eq!(
            to_yahoo_symbol("600000").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        ); // 浦发银行
        assert_eq!(
            to_yahoo_symbol("000001").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        ); // 平安银行
        assert_eq!(
            to_yahoo_symbol("300750").unwrap_or_else(|_| panic!("test failed")),
            "300750.SZ"
        ); // 宁德时代
        assert_eq!(
            to_yahoo_symbol("688981").unwrap_or_else(|_| panic!("test failed")),
            "688981.SS"
        ); // 中芯国际
        assert_eq!(
            to_yahoo_symbol("200001").unwrap_or_else(|_| panic!("test failed")),
            "200001.SZ"
        ); // 深市B股
        assert_eq!(
            to_yahoo_symbol("900901").unwrap_or_else(|_| panic!("test failed")),
            "900901.SS"
        ); // 沪市B股
    }

    #[test]
    fn test_pad_zeros() {
        assert_eq!(
            to_yahoo_symbol("1").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
        assert_eq!(
            to_yahoo_symbol("001").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
        assert_eq!(
            to_yahoo_symbol("6000").unwrap_or_else(|_| panic!("test failed")),
            "006000.SZ"
        ); // 首位0，深市
    }

    #[test]
    fn test_with_exchange_prefix() {
        assert_eq!(
            to_yahoo_symbol("SH600000").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        );
        assert_eq!(
            to_yahoo_symbol("SZ000001").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
        assert_eq!(
            to_yahoo_symbol("sh600000").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        );
        assert_eq!(
            to_yahoo_symbol("sz000001").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
        assert_eq!(
            to_yahoo_symbol("sh.600000").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        );
        assert_eq!(
            to_yahoo_symbol("sz.000001").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
        assert_eq!(
            to_yahoo_symbol("SH-600000").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        );
        assert_eq!(
            to_yahoo_symbol("SZ_000001").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
    }

    #[test]
    fn test_already_yahoo_format() {
        assert_eq!(
            to_yahoo_symbol("600000.SS").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        );
        assert_eq!(
            to_yahoo_symbol("000001.SZ").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
        assert_eq!(
            to_yahoo_symbol("600000.ss").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        ); // 小写后缀
        assert_eq!(
            to_yahoo_symbol("00700.HK").unwrap_or_else(|_| panic!("test failed")),
            "000700.HK"
        ); // 港股补零
    }

    #[test]
    fn test_whitespace() {
        assert_eq!(
            to_yahoo_symbol("  600000  ").unwrap_or_else(|_| panic!("test failed")),
            "600000.SS"
        );
        assert_eq!(
            to_yahoo_symbol("\t000001\n").unwrap_or_else(|_| panic!("test failed")),
            "000001.SZ"
        );
    }

    #[test]
    fn test_errors() {
        assert!(to_yahoo_symbol("abc").is_err()); // 无数字
        assert!(to_yahoo_symbol("12_345_678").is_err()); // 超过6位
        assert!(to_yahoo_symbol("700000").is_err()); // 首位7无法推断
        assert!(to_yahoo_symbol("").is_err()); // 空字符串
    }

    #[test]
    fn test_index_codes() {
        // 000xxx 裸码有歧义（指数 vs 深市个股），带 .SS 才是指数
        assert_eq!(
            to_yahoo_symbol("000001.SS").unwrap_or_default(),
            "000001.SS"
        ); // 上证指数
        assert_eq!(
            to_yahoo_symbol("000300.SS").unwrap_or_default(),
            "000300.SS"
        ); // 沪深300
        assert_eq!(to_yahoo_symbol("sh000001").unwrap_or_default(), "000001.SS"); // 新浪式前缀
                                                                                  // 399xxx / 899xxx 是深市与京市个股不占的号段，裸码也能推断
        assert_eq!(to_yahoo_symbol("399001").unwrap_or_default(), "399001.SZ"); // 深证成指
        assert_eq!(to_yahoo_symbol("399006").unwrap_or_default(), "399006.SZ"); // 创业板指
        assert_eq!(to_yahoo_symbol("899050").unwrap_or_default(), "899050.BJ"); // 北证50
    }

    #[test]
    fn test_fund_and_bond_codes() {
        // 沪市 5xxxxx 全是场内基金（ETF/LOF/封闭式），号码段不会撞股票
        for code in ["510300", "512880", "560010", "588000", "501050"] {
            assert_eq!(
                to_yahoo_symbol(code).unwrap_or_default(),
                format!("{code}.SS"),
                "{code} 是沪市基金"
            );
        }
        // 深市基金走 15/16/18 开头；可转债 12 开头
        for (code, expected) in [
            ("159915", "159915.SZ"),
            ("159919", "159919.SZ"),
            ("161725", "161725.SZ"),
            ("184801", "184801.SZ"),
            ("123245", "123245.SZ"),
        ] {
            assert_eq!(to_yahoo_symbol(code).unwrap_or_default(), expected);
        }
    }

    #[test]
    fn test_beijing_exchange_codes() {
        assert_eq!(to_yahoo_symbol("430047").unwrap_or_default(), "430047.BJ"); // 存量代码
        assert_eq!(to_yahoo_symbol("920819").unwrap_or_default(), "920819.BJ"); // 新代码段
        assert_eq!(
            to_yahoo_symbol("430047.BJ").unwrap_or_default(),
            "430047.BJ"
        ); // 后缀原样保留
        assert_eq!(to_yahoo_symbol("bj430047").unwrap_or_default(), "430047.BJ");
        // 前缀形式
    }

    #[test]
    fn test_compact_date() {
        assert_eq!(compact_date("20261021").unwrap_or_default(), "20261021");
        assert_eq!(compact_date("2026-10-21").unwrap_or_default(), "20261021");
        assert!(compact_date("2026-13-01").is_err());
        assert!(compact_date("202610").is_err());
    }

    #[test]
    fn parses_prefixed_symbols() {
        assert_eq!(
            parse_prefixed_symbol("sh603129"),
            Some(("603129.SS".to_string(), "603129".to_string()))
        );
        assert_eq!(
            parse_prefixed_symbol("sz000888"),
            Some(("000888.SZ".to_string(), "000888".to_string()))
        );
        assert_eq!(parse_prefixed_symbol("hk00700"), None);
    }

    #[test]
    fn test_error_messages() {
        match to_yahoo_symbol("abc") {
            Err(e) => assert!(e.to_string().contains("不含任何数字")),
            Ok(v) => panic!("expected Err, got Ok({v})"),
        }

        match to_yahoo_symbol("700000") {
            Err(e) => assert!(e.to_string().contains("无法推断交易所")),
            Ok(v) => panic!("expected Err, got Ok({v})"),
        }

        match to_yahoo_symbol("1_234_567") {
            Err(e) => assert!(e.to_string().contains("超过6位")),
            Ok(v) => panic!("expected Err, got Ok({v})"),
        }
    }
}
