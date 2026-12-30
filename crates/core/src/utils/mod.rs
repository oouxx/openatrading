pub mod attachment_store;
pub mod attachments;
pub mod db;
pub mod temp_files;

/// 工作区布局快照文件路径（Web 与桌面端共用）。
#[must_use]
pub fn workspace_layouts_path() -> std::path::PathBuf {
    crate::atrading_home().join("workspace-layouts.json")
}

/// 名字能否作为单层路径片段：非空、不含路径分隔符、不含 `..`。
///
/// 用于角色名 / 技能名这类会被拼进文件路径的标识符，防止路径穿越。
#[must_use]
pub fn is_safe_path_segment(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..")
}

/// Parse YAML frontmatter from `---\n...\n---` delimited content.
///
/// 委托 pi-rs 的 frontmatter 解析器（`pi_coding_agent::utils::frontmatter`），
/// 与 Skills / Prompt 模板使用的是同一套规则。返回 `(frontmatter JSON, body)`；
/// 没有 frontmatter 时 frontmatter 为空对象、body 为原文；frontmatter 存在但
/// YAML 非法时同样退回原文（编辑器场景宁可展示全文，也不丢用户内容）。
pub fn parse_yaml_frontmatter(raw: &str) -> (serde_json::Value, String) {
    match pi_coding_agent::utils::frontmatter::try_parse_frontmatter(raw) {
        Ok(parsed) => (parsed.frontmatter, parsed.body),
        Err(_) => (
            serde_json::Value::Object(serde_json::Map::new()),
            raw.to_string(),
        ),
    }
}
