//! 行情 SSE payload 的通用解析辅助。

use serde_json::Value;

fn bare(code: &str) -> String {
    let trimmed = code.trim();
    let without_prefix: String = {
        let upper = trimmed.to_ascii_uppercase();
        for p in ["SH", "SZ", "BJ"] {
            if upper.starts_with(p) {
                return trimmed[p.len()..]
                    .trim_start_matches(|c| c == '.' || c == '-' || c == '_')
                    .trim_end_matches(|c| c == '.' || c == '!' || c == '^')
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .to_string();
            }
        }
        trimmed.to_string()
    };
    let base = without_prefix.split('.').next().unwrap_or("");
    base.trim_end_matches(|c: char| c == '!' || c == '^')
        .to_string()
}

fn exchange_of(code: &str) -> Option<String> {
    let trimmed = code.trim();
    let upper = trimmed.to_ascii_uppercase();
    if let Some(idx) = upper.rfind('.') {
        let suffix = &upper[idx + 1..];
        if matches!(suffix, "SS" | "SZ" | "BJ" | "HK" | "TW") {
            return Some(suffix.to_string());
        }
    }
    for p in ["SH", "SZ", "BJ"] {
        if upper.starts_with(p) {
            return Some(if p == "SH" {
                "SS".to_string()
            } else {
                p.to_string()
            });
        }
    }
    None
}

fn same_symbol(a: &str, b: &str) -> bool {
    let ba = bare(a);
    if ba.is_empty() || ba != bare(b) {
        return false;
    }
    match (exchange_of(a), exchange_of(b)) {
        (Some(ea), Some(eb)) => ea == eb,
        _ => true,
    }
}

/// 后端行情流是批量映射 `{ "600519.SS": {...} }`；按目标代码取自己那一只，
/// 找不到时绝不回退到别的票。
pub fn pick_symbol_payload(payload: &Value, symbol: &str) -> Option<Value> {
    let obj = payload.as_object()?;
    if let Some(v) = obj.get(symbol) {
        return Some(v.clone());
    }
    for (key, value) in obj {
        if same_symbol(key, symbol) {
            return Some(value.clone());
        }
    }
    let declared = obj.get("symbol").and_then(Value::as_str).unwrap_or("");
    if !declared.is_empty() && same_symbol(declared, symbol) && !obj.contains_key("error") {
        return Some(payload.clone());
    }
    None
}

pub fn encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn encode_path_segment(input: &str) -> String {
    encode_query(input)
}

/// 把 A 股代码归一成 Yahoo 风格（与后端 `to_yahoo_symbol` 对齐的简化版）。
pub fn normalize_symbol(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.contains('.') {
        let mut parts = trimmed.splitn(2, '.');
        let code = parts.next().unwrap_or("");
        let suffix = parts.next().unwrap_or("").to_ascii_uppercase();
        if matches!(suffix.as_str(), "SS" | "SZ" | "BJ" | "HK" | "TW") {
            let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() <= 6 {
                return format!("{:0>6}.{}", digits, suffix);
            }
        }
    }
    let upper = trimmed.to_ascii_uppercase();
    let mut exchange: Option<&str> = None;
    let mut rest = trimmed;
    for p in ["SH", "SZ", "BJ"] {
        if upper.starts_with(p) {
            exchange = Some(if p == "SH" { "SS" } else { p });
            rest = trimmed[p.len()..].trim_start_matches(|c| c == '.' || c == '-' || c == '_');
            break;
        }
    }
    let digits: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return trimmed.to_string();
    }
    let code = format!("{:0>6}", digits.chars().take(6).collect::<String>());
    if let Some(ex) = exchange {
        return format!("{code}.{ex}");
    }
    let p2 = &code[..2];
    let p3 = &code[..3];
    let suffix = if matches!(p2, "43" | "83" | "87" | "88") || p3 == "920" || p3 == "899" {
        "BJ"
    } else if p3 == "399"
        || matches!(
            p3,
            "000"
                | "001"
                | "002"
                | "003"
                | "004"
                | "005"
                | "006"
                | "007"
                | "008"
                | "009"
                | "300"
                | "301"
                | "200"
                | "123"
                | "127"
                | "128"
                | "129"
                | "148"
                | "149"
        )
        || matches!(p2, "15" | "16" | "18")
    {
        "SZ"
    } else {
        "SS"
    };
    format!("{code}.{suffix}")
}
/// 与旧前端 `classifySymbol` 对齐的指数判断（只依赖 Yahoo 代码/带前后缀的代码）。
/// 裸码 `000001` 按个股处理；`000001.SS` / `sh000001` 是指数。
pub fn is_index_symbol(input: &str) -> bool {
    let trimmed = input.trim();
    let upper = trimmed.to_ascii_uppercase();
    let (code, suffix): (String, Option<String>) = if let Some((c, s)) = upper.rsplit_once('.') {
        (c.to_string(), Some(s.to_string()))
    } else if let Some(rest) = upper.strip_prefix("SH") {
        (
            rest.trim_start_matches(['.', '-', '_']).to_string(),
            Some("SS".into()),
        )
    } else if let Some(rest) = upper.strip_prefix("SZ") {
        (
            rest.trim_start_matches(['.', '-', '_']).to_string(),
            Some("SZ".into()),
        )
    } else if let Some(rest) = upper.strip_prefix("BJ") {
        (
            rest.trim_start_matches(['.', '-', '_']).to_string(),
            Some("BJ".into()),
        )
    } else {
        (upper.clone(), None)
    };
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let p3 = &code[..3];
    if p3 == "399" || p3 == "899" {
        return true;
    }
    p3 == "000" && suffix.as_deref() == Some("SS")
}
