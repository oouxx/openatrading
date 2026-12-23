//! 展示格式化工具，口径与 Web 前端 `lib/format.ts` 一致。

use gpui::Hsla;

pub fn fmt_money(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let neg = v < 0.;
    let abs = v.abs();
    let mut whole = abs.floor() as u64;
    let cents = ((abs - abs.floor()) * 100.0).round() as u64;
    let mut groups: Vec<u64> = Vec::new();
    if whole == 0 {
        groups.push(0);
    }
    while whole > 0 {
        groups.push(whole % 1000);
        whole /= 1000;
    }
    groups.reverse();
    let mut joined = String::new();
    for (idx, part) in groups.iter().enumerate() {
        if idx > 0 {
            joined.push(',');
        }
        if idx == 0 {
            joined.push_str(&part.to_string());
        } else {
            joined.push_str(&format!("{part:03}"));
        }
    }
    format!("{}{}.{:02}", if neg { "-" } else { "" }, joined, cents)
}

pub fn fmt_signed_money(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    format!("{}¥{}", if v >= 0. { "+" } else { "-" }, fmt_money(v.abs()))
}

/// 已带百分号的数值（如 `5.23` → `+5.23%`）。
pub fn fmt_pct(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    format!("{}{:.2}%", if v >= 0. { "+" } else { "" }, v)
}

pub fn fmt_pct_unsigned(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    format!("{:.2}%", v)
}

pub fn pct_color(cx: &gpui::App, v: Option<f64>) -> Hsla {
    use gpui_kit::component::ActiveTheme as _;
    match v {
        Some(x) if x > 0.0 => cx.theme().chart_bullish,
        Some(x) if x < 0.0 => cx.theme().chart_bearish,
        _ => cx.theme().foreground,
    }
}

pub fn fmt_compact(value: Option<f64>) -> String {
    let Some(v) = value.filter(|v| v.is_finite() && *v != 0.0) else {
        return "—".into();
    };
    let abs = v.abs();
    if abs >= 1e12 {
        format!("{:.2}万亿", v / 1e12)
    } else if abs >= 1e8 {
        format!("{:.2}亿", v / 1e8)
    } else if abs >= 1e4 {
        format!("{:.2}万", v / 1e4)
    } else {
        format!("{:.0}", v)
    }
}

pub fn num(v: Option<f64>, digits: usize) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{:.*}", digits, x),
        _ => "—".into(),
    }
}

pub fn fmt_price(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() && x > 0.0 => format!("{:.2}", x),
        _ => "—".into(),
    }
}

pub fn fmt_qty(v: f64) -> String {
    if !v.is_finite() {
        "—".into()
    } else {
        format!("{:.0}", v)
    }
}

pub fn format_trade_time(value: &str) -> String {
    value.replace('T', " ").chars().take(16).collect()
}

pub fn format_relative_time(iso: &str) -> String {
    let normalized = iso.replace(' ', "T");
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(&normalized) else {
        return iso.replace('T', " ").chars().take(16).collect();
    };
    let at = at.with_timezone(&chrono::Local);
    let now = chrono::Local::now();
    let elapsed = now.signed_duration_since(at);
    let secs = elapsed.num_seconds();
    if secs >= 0 && secs < 60 {
        return "刚刚".into();
    }
    if secs >= 0 && secs < 3600 {
        return format!("{} 分钟前", secs / 60);
    }
    if at.date_naive() == now.date_naive() {
        return at.format("%H:%M").to_string();
    }
    let yesterday = (now.date_naive() - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    if at.format("%Y-%m-%d").to_string() == yesterday {
        return format!("昨天 {}", at.format("%H:%M"));
    }
    at.format("%m-%d %H:%M").to_string()
}

pub fn format_file_size(size: u64) -> String {
    if size >= 1024 * 1024 {
        format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
    } else if size >= 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{size} B")
    }
}

/// 把带正负号的金额格式化，用于曲线图表标签。
pub fn fmt_yuan_compact(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if v.abs() < 1.0 {
        return "0".into();
    }
    let sign = if v >= 0. { "+" } else { "-" };
    format!("{sign}{}", fmt_compact(Some(v.abs())))
}

pub fn fmt_i64_ts(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}
