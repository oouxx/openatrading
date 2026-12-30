//! Prompt 附件传输结构。

use serde::{Deserialize, Serialize};

/// 单条 prompt 的附件数上限。
pub const MAX_ATTACHMENTS: usize = 20;

/// 图片附件：base64 载荷（粘贴）或绝对路径（文件选择器 / 拖拽）二选一。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ImageAttachment {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, rename = "mimeType")]
    pub mime_type: Option<String>,
}

/// 非图片附件：同样 `data` / `path` 二选一。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct FileAttachment {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// 按扩展名粗判 MIME：只用于 UI 分类，真正的类型由 prompt 时的字节判定。
#[must_use]
pub fn guess_mime_from_name(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "md" => "text/markdown",
        "txt" => "text/plain",
        "json" => "application/json",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
}
