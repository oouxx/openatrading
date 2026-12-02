//! Telegram 消息渲染：GitHub 风格 Markdown → Bot API HTML。
//!
//! Bot API 的 `parse_mode = "Markdown"` 是**旧版**标记，只认 `*粗*`、`_斜_`、
//! `[文字](链接)`、`` `代码` ``、``` ```代码块``` ```。模型输出的是 GFM
//! （`**粗体**`、`# 标题`、`- 列表`、表格、`---`），旧解析器要么原样显示，
//! 要么因为 `*` / `_` / 反引号不成对直接 400（消息就停在「正在思考」）。
//!
//! 这里把 GFM 转成 Bot API 支持的 HTML 子集（`<b> <i> <s> <code> <pre> <a>`
//! `<blockquote>`），所有文本先做 HTML 转义，任何字符都不会让 Telegram 解析
//! 失败；表格整块放进 `<pre>`，等宽字体下仍能对齐。

use std::fmt::Write as _;

/// 单条消息的 UTF-16 长度上限。Bot API 的 4096 是「字符」数，实按 UTF-16
/// 计（emoji 占 2），这里留出实体标签的余量。
const MESSAGE_LIMIT_UTF16: usize = 3800;

/// 渲染整段 markdown 为 Telegram HTML。
#[must_use]
pub fn to_html(markdown: &str) -> String {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out = String::with_capacity(markdown.len() * 2);
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();

        // 围栏代码块 ```lang ... ```
        if let Some(info) = fence_open(trimmed) {
            let mut body = String::new();
            i += 1;
            while i < lines.len() && !is_fence(lines[i].trim()) {
                body.push_str(lines[i]);
                body.push('\n');
                i += 1;
            }
            i += 1; // 跳过闭合围栏（缺失时直接吃到末尾）
            if body.ends_with('\n') {
                body.pop();
            }
            match info {
                Some(lang) if !lang.is_empty() => {
                    let _ = writeln!(
                        out,
                        "<pre><code class=\"language-{}\">{}</code></pre>",
                        escape(lang),
                        escape(&body)
                    );
                }
                _ => {
                    let _ = writeln!(out, "<pre>{}</pre>", escape(&body));
                }
            }
            continue;
        }

        // 表格：整块塞进 <pre>，去掉 |---|---| 分隔行
        if trimmed.starts_with('|') {
            let mut rows: Vec<&str> = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                let row = lines[i].trim_end();
                if !is_table_separator(row) {
                    rows.push(row);
                }
                i += 1;
            }
            let _ = writeln!(out, "<pre>{}</pre>", escape(&rows.join("\n")));
            continue;
        }

        // 引用块
        if trimmed.starts_with('>') {
            let mut quoted: Vec<String> = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let content = lines[i].trim_start().trim_start_matches('>');
                quoted.push(inline(content.trim_start()));
                i += 1;
            }
            let _ = writeln!(out, "<blockquote>{}</blockquote>", quoted.join("\n"));
            continue;
        }

        // 标题 → 粗体
        if let Some(rest) = heading(trimmed) {
            let _ = writeln!(out, "<b>{}</b>", inline(rest));
            i += 1;
            continue;
        }

        // 分隔线
        if is_rule(trimmed) {
            out.push_str("────────\n");
            i += 1;
            continue;
        }

        // 无序列表 → 圆点；有序列表保留序号
        if let Some((marker, rest)) = list_item(line) {
            let _ = writeln!(out, "{marker} {}", inline(rest));
            i += 1;
            continue;
        }

        out.push_str(&inline(line));
        out.push('\n');
        i += 1;
    }

    out.truncate(out.trim_end().len());
    out
}

/// HTML 转义（`& < >` 三个就够，Telegram 只按这三个解析实体）。
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 按行切分到多条消息（Bot API 单条上限 4096），代码块跨条时补上围栏。
#[must_use]
pub fn split(markdown: &str) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_fence = false;

    for line in markdown.lines() {
        // 超长单行（模型偶尔给一整段没有换行）：按字符硬切
        if utf16_len(line) > MESSAGE_LIMIT_UTF16 {
            if !current.is_empty() {
                close_fence(&mut current, in_fence);
                chunks.push(std::mem::take(&mut current));
                if in_fence {
                    current.push_str("```\n");
                }
            }
            let mut rest = line;
            while utf16_len(rest) > MESSAGE_LIMIT_UTF16 {
                let cut = floor_utf16_boundary(rest, MESSAGE_LIMIT_UTF16);
                chunks.push(rest[..cut].to_string());
                rest = &rest[cut..];
            }
            current.push_str(rest);
            current.push('\n');
            continue;
        }

        let needed = utf16_len(line) + 1;
        if !current.is_empty() && utf16_len(&current) + needed > MESSAGE_LIMIT_UTF16 {
            close_fence(&mut current, in_fence);
            chunks.push(std::mem::take(&mut current));
            if in_fence {
                current.push_str("```\n");
            }
        }
        current.push_str(line);
        current.push('\n');

        if fence_open(line.trim()).is_some() {
            in_fence = !in_fence;
        }
    }

    if !current.trim().is_empty() {
        chunks.push(current);
    }
    chunks
}

fn close_fence(chunk: &mut String, in_fence: bool) {
    if in_fence {
        chunk.push_str("```\n");
    }
}

fn fence_open(trimmed: &str) -> Option<Option<&str>> {
    let rest = trimmed.strip_prefix("```")?;
    if rest.starts_with('`') {
        return None;
    }
    Some(Some(rest.trim()))
}

fn is_fence(trimmed: &str) -> bool {
    trimmed.starts_with("```") && trimmed.trim_start_matches('`').trim().is_empty()
}

fn heading(trimmed: &str) -> Option<&str> {
    let level = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = trimmed[level..].strip_prefix(' ')?;
    Some(rest.trim())
}

fn is_rule(trimmed: &str) -> bool {
    let marks: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3
        && marks.iter().all(|c| *c == '-' || *c == '*' || *c == '_')
        && marks.windows(2).all(|pair| pair[0] == pair[1])
}

fn is_table_separator(row: &str) -> bool {
    let body = row.trim().trim_start_matches('|').trim_end_matches('|');
    !body.is_empty()
        && body
            .chars()
            .all(|c| c == '-' || c == ':' || c == '|' || c == ' ')
}

/// 列表项 → (`•` 或 `1.`, 正文)。
fn list_item(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim_start();
    let indented = line.len() - trimmed.len() >= 4;
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            let marker = if indented { "  •" } else { "•" };
            return Some((marker.to_string(), rest));
        }
    }
    let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() {
        if let Some(rest) = trimmed[digits.len()..].strip_prefix(". ") {
            return Some((format!("{digits}."), rest));
        }
    }
    None
}

/// 行内标记：`**粗**` `*斜*` `~~删除~~` `` `代码` `` `[文字](链接)`。
fn inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];

        if ch == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                let code: String = chars[i + 1..end].iter().collect();
                if !code.is_empty() && !code.contains('\n') {
                    let _ = write!(out, "<code>{}</code>", escape(&code));
                    i = end + 1;
                    continue;
                }
            }
            out.push('`');
            i += 1;
            continue;
        }

        if ch == '[' {
            if let Some((label, url, next)) = parse_link(&chars, i) {
                let _ = write!(out, "<a href=\"{}\">{}</a>", escape(&url), inline(&label));
                i = next;
                continue;
            }
            out.push('[');
            i += 1;
            continue;
        }

        // **粗体** / __粗体__ / ~~删除~~ / *斜体* / _斜体_
        let paired = [
            ("**", "<b>", "</b>"),
            ("__", "<b>", "</b>"),
            ("~~", "<s>", "</s>"),
            ("*", "<i>", "</i>"),
            ("_", "<i>", "</i>"),
        ];
        let mut handled = false;
        for (marker, open, close) in paired {
            let marker_chars: Vec<char> = marker.chars().collect();
            if starts_with(&chars, i, &marker_chars) {
                let inner_start = i + marker_chars.len();
                if let Some(end) = find_sequence(&chars, inner_start, &marker_chars) {
                    let inner: String = chars[inner_start..end].iter().collect();
                    // `_` 只做词间强调：snake_case_name 里的下划线保持原样。
                    let intraword = marker == "_"
                        && (i > 0 && chars[i - 1].is_alphanumeric()
                            || chars.get(end + 1).is_some_and(|c| c.is_alphanumeric()));
                    if !intraword && !inner.trim().is_empty() && !inner.contains('\n') {
                        let _ = write!(out, "{open}{}{close}", inline(&inner));
                        i = end + marker_chars.len();
                        handled = true;
                    }
                }
                if handled {
                    break;
                }
            }
        }
        if handled {
            continue;
        }

        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
        i += 1;
    }

    out
}

fn parse_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let close = find_char(chars, start + 1, ']')?;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let url_end = find_char(chars, close + 2, ')')?;
    let label: String = chars[start + 1..close].iter().collect();
    let url: String = chars[close + 2..url_end].iter().collect();
    if label.is_empty() || url.is_empty() {
        return None;
    }
    Some((label, url, url_end + 1))
}

fn find_char(chars: &[char], from: usize, target: char) -> Option<usize> {
    chars
        .iter()
        .skip(from)
        .position(|c| *c == target)
        .map(|pos| pos + from)
}

fn find_sequence(chars: &[char], from: usize, needle: &[char]) -> Option<usize> {
    if needle.is_empty() || chars.len() < needle.len() {
        return None;
    }
    (from..=chars.len() - needle.len()).find(|start| starts_with(chars, *start, needle))
}

fn starts_with(chars: &[char], at: usize, needle: &[char]) -> bool {
    chars.len() >= at + needle.len() && chars[at..at + needle.len()] == *needle
}

/// UTF-16 长度（Bot API 的计数口径）。
#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// 小于等于 `limit` 的最大字符边界（按 UTF-16 计数）。
fn floor_utf16_boundary(text: &str, limit: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        let next = units + ch.len_utf16();
        if next > limit {
            return index;
        }
        units = next;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn inline_markers_become_html() {
        assert_eq!(to_html("**粗体**"), "<b>粗体</b>");
        assert_eq!(to_html("__粗体__"), "<b>粗体</b>");
        assert_eq!(to_html("*斜体*"), "<i>斜体</i>");
        assert_eq!(to_html("~~删除~~"), "<s>删除</s>");
        assert_eq!(to_html("`code`"), "<code>code</code>");
        assert_eq!(
            to_html("[文档](https://example.com)"),
            "<a href=\"https://example.com\">文档</a>"
        );
        assert_eq!(
            to_html("**粗 `code` 混合**"),
            "<b>粗 <code>code</code> 混合</b>"
        );
    }

    #[test]
    fn unmatched_markers_stay_literal() {
        // 旧版 Markdown 会在这里 400；转成 HTML 后只是普通字符。
        assert_eq!(to_html("2 * 3 = 6"), "2 * 3 = 6");
        assert_eq!(to_html("snake_case_name"), "snake_case_name");
        assert_eq!(to_html("[未闭合"), "[未闭合");
        assert_eq!(to_html("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }

    #[test]
    fn blocks_render_to_telegram_html() {
        assert_eq!(to_html("## 标题"), "<b>标题</b>");
        assert_eq!(to_html("- 一\n- 二"), "• 一\n• 二");
        assert_eq!(to_html("1. 一\n2. 二"), "1. 一\n2. 二");
        assert_eq!(to_html("---"), "────────");
        assert_eq!(to_html("> 引用"), "<blockquote>引用</blockquote>");
        assert_eq!(
            to_html("```python\nprint(1)\n```"),
            "<pre><code class=\"language-python\">print(1)</code></pre>"
        );
        assert_eq!(to_html("```\nplain\n```"), "<pre>plain</pre>");
    }

    #[test]
    fn table_renders_in_pre_without_separator() {
        let html = to_html("| 板块 | 涨幅 |\n|---|---|\n| 银行 | 1.2% |");
        assert_eq!(html, "<pre>| 板块 | 涨幅 |\n| 银行 | 1.2% |</pre>");
    }

    #[test]
    fn split_keeps_each_message_under_limit() {
        let long = "一".repeat(4000);
        let chunks = split(&format!("{long}\n\n尾段"));
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            assert!(
                utf16_len(chunk) <= MESSAGE_LIMIT_UTF16,
                "{}",
                utf16_len(chunk)
            );
        }
        assert!(chunks.concat().contains("尾段"));
    }

    #[test]
    fn split_reopens_code_fence_across_messages() {
        let code = "行\n".repeat(3000); // ~9000 字符
        for opening in ["```", "```python"] {
            let chunks = split(&format!("{opening}\n{code}```"));
            assert!(chunks.len() >= 2, "{opening} 应被拆成多条");
            // 每块围栏数都是偶数（自己闭合）
            for chunk in &chunks {
                let fences = chunk
                    .lines()
                    .filter(|line| line.trim_start().starts_with("```"))
                    .count();
                assert_eq!(fences % 2, 0, "chunk 围栏不成对: {fences}\n{chunk}");
            }
        }
    }
}
