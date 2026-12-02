//! 会话列表的轻量扫描。
//!
//! pi-rs 的 `list_sessions_concurrent` 会把每个会话文件完整反序列化成
//! `FileEntry`，并把所有消息正文拼成 `all_messages_text`——而本应用会把这个
//! 字段直接丢掉。会话一多、单文件一大，列一次会话就是一个内存尖峰。
//!
//! 这里改成逐行流式扫描：只解析 header、`session_info`（名字）和第一条用户
//! 消息，消息条数按行首前缀计数，`modified` 取最后一条消息/改名记录的时间戳
//! （只解析那一行）。输出与 pi-rs 的 `build_session_info` 对齐：
//! `all_messages_text` 恒为空，`first_message` 缺省为 `"(no messages)"`。

use std::io::BufRead;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use pi_coding_agent::core::session_manager::SessionInfo;

const MESSAGE_PREFIX: &str = "{\"type\":\"message\"";
const SESSION_INFO_PREFIX: &str = "{\"type\":\"session_info\"";

/// 扫描目录下的会话文件（只认顶层 `*.jsonl`，与 pi-rs 的行为一致）。
#[must_use]
pub fn list_sessions(dir: &Path) -> Vec<SessionInfo> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                paths.push(path);
            }
        }
    }

    let mut sessions = scan_paths(paths);
    // 与 pi-rs 一致：最近活动的排在前面。
    sessions.sort_by_key(|session| std::cmp::Reverse(session.modified));
    sessions
}

/// 并发扫文件（纯阻塞 IO；调用方应放在 `spawn_blocking` 里）。
fn scan_paths(paths: Vec<PathBuf>) -> Vec<SessionInfo> {
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .min(8)
        .min(paths.len().max(1));
    if workers <= 1 {
        return paths.iter().filter_map(|path| scan_file(path)).collect();
    }
    let chunk_size = paths.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = paths
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|path| scan_file(path))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    })
}

fn scan_file(path: &Path) -> Option<SessionInfo> {
    let file = std::fs::File::open(path).ok()?;
    let modified_fallback = file
        .metadata()
        .ok()
        .and_then(|meta| meta.modified().ok())
        .map(DateTime::<Utc>::from);
    let mut lines = std::io::BufReader::new(file).lines();

    // 第一行必须是 session header，否则不是会话文件。
    let header: serde_json::Value = serde_json::from_str(lines.next()?.ok()?.trim_start()).ok()?;
    if header.get("type").and_then(|value| value.as_str()) != Some("session") {
        return None;
    }
    let id = header.get("id")?.as_str()?.to_string();
    let cwd = header.get("cwd")?.as_str()?.to_string();
    let created = DateTime::parse_from_rfc3339(header.get("timestamp")?.as_str()?)
        .ok()?
        .to_utc();
    let parent_session_path = header
        .get("parentSession")
        .and_then(|value| value.as_str())
        .map(str::to_string);

    let mut message_count = 0usize;
    let mut name = None;
    let mut first_message = String::new();
    // 只留最后一条消息/改名记录的原文，循环结束后解析一次拿时间戳。
    let mut last_activity_line: Option<String> = None;

    for line in lines {
        let Ok(line) = line else { break };
        let trimmed = line.trim_start();
        let is_message = trimmed.starts_with(MESSAGE_PREFIX);
        let is_session_info = !is_message && trimmed.starts_with(SESSION_INFO_PREFIX);
        if !is_message && !is_session_info {
            continue;
        }

        if is_message {
            message_count += 1;
            // 第一条用户消息通常在最前面，解析到就停。
            if first_message.is_empty() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
                    if let Some(message) = value.get("message") {
                        if message.get("role").and_then(|role| role.as_str()) == Some("user") {
                            if let Some(text) = message_text(message) {
                                first_message = text;
                            }
                        }
                    }
                }
            }
        } else if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(entry_name) = value.get("name").and_then(|value| value.as_str()) {
                name = Some(entry_name.to_string());
            }
        }

        last_activity_line = Some(line);
    }

    let modified = last_activity_line
        .as_deref()
        .and_then(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .and_then(|value| {
            value
                .get("timestamp")
                .and_then(|value| value.as_str())
                .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
                .map(|dt| dt.to_utc())
        })
        .or(modified_fallback)
        .unwrap_or(created);

    Some(SessionInfo {
        path: path.to_path_buf(),
        id,
        cwd,
        name,
        parent_session_path,
        created,
        modified,
        message_count,
        first_message: if first_message.is_empty() {
            "(no messages)".to_string()
        } else {
            first_message
        },
        // 应用层不使用（列表接口会移除），保持空串避免整段正文进内存。
        all_messages_text: String::new(),
    })
}

/// 一条消息的文本：`content` 是字符串就直接用，是块数组就把 text 块用空格连接。
fn message_text(message: &serde_json::Value) -> Option<String> {
    let content = message.get("content")?;
    if let Some(text) = content.as_str() {
        return (!text.is_empty()).then(|| text.to_string());
    }
    let blocks = content.as_array()?;
    let texts: Vec<&str> = blocks
        .iter()
        .filter(|block| block.get("type").and_then(|kind| kind.as_str()) == Some("text"))
        .filter_map(|block| block.get("text").and_then(|text| text.as_str()))
        .collect();
    (!texts.is_empty()).then(|| texts.join(" "))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn write_session(dir: &Path, id: &str, body: &[&str]) -> PathBuf {
        let path = dir.join(format!("{id}.jsonl"));
        let mut text = format!(
            "{{\"type\":\"session\",\"version\":1,\"id\":\"{id}\",\"timestamp\":\"2026-12-01T01:00:00Z\",\"cwd\":\"/tmp/proj\"}}\n"
        );
        for line in body {
            text.push_str(line);
            text.push('\n');
        }
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn scans_header_messages_and_rename() {
        let dir = tempfile::tempdir().unwrap();
        write_session(
            dir.path(),
            "s1",
            &[
                "{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-01T01:01:00Z\",\"message\":{\"role\":\"user\",\"content\":\"你好\"}}",
                "{\"type\":\"usage\",\"id\":\"u1\",\"timestamp\":\"2026-12-01T01:01:30Z\",\"kind\":\"cache_warm\",\"provider\":\"p\",\"model\":\"m\",\"usage\":{}}",
                "{\"type\":\"message\",\"id\":\"m2\",\"timestamp\":\"2026-12-01T01:02:00Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"你好！\"}]}}",
                "{\"type\":\"session_info\",\"id\":\"i1\",\"timestamp\":\"2026-12-01T01:03:00Z\",\"name\":\"上证复盘\"}",
            ],
        );

        let sessions = list_sessions(dir.path());
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.id, "s1");
        assert_eq!(session.cwd, "/tmp/proj");
        assert_eq!(session.message_count, 2, "usage 行不算消息");
        assert_eq!(session.first_message, "你好");
        assert_eq!(session.name.as_deref(), Some("上证复盘"));
        // 改名记录的时间戳比最后一条消息新
        assert_eq!(session.modified.to_rfc3339(), "2026-12-01T01:03:00+00:00");
    }

    #[test]
    fn first_message_joins_text_blocks_and_defaults_when_empty() {
        let dir = tempfile::tempdir().unwrap();
        write_session(
            dir.path(),
            "s2",
            &["{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-01T01:01:00Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"第一段\"},{\"type\":\"image\",\"data\":\"x\"},{\"type\":\"text\",\"text\":\"第二段\"}]}}"],
        );
        write_session(dir.path(), "s3", &[]);

        let sessions = list_sessions(dir.path());
        let s2 = sessions.iter().find(|s| s.id == "s2").unwrap();
        assert_eq!(s2.first_message, "第一段 第二段");
        let s3 = sessions.iter().find(|s| s.id == "s3").unwrap();
        assert_eq!(s3.first_message, "(no messages)");
        assert_eq!(s3.message_count, 0);
    }

    #[test]
    fn skips_non_session_files_and_orders_by_modified_desc() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("junk.jsonl"), "{\"type\":\"other\"}\n").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();
        write_session(
            dir.path(),
            "old",
            &["{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-01T01:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"old\"}}"],
        );
        write_session(
            dir.path(),
            "new",
            &["{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-02T01:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"new\"}}"],
        );

        let sessions = list_sessions(dir.path());
        let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["new", "old"]);
    }
}
