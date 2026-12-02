//! 历史消息内联图片的落盘缓存。
//!
//! 会话 JSONL 里的图片是 base64，每拉一次历史就整段搬一遍：Web 端进浏览器堆、
//! 桌面端进 webview 堆，长会话里图片往往占八成以上的字节。
//!
//! 这里按内容 hash 把图片落到 `<数据根>/image-cache/`，接口只回
//! - `path`：绝对路径（桌面端用 Tauri asset 协议读，字节不进 webview 堆）
//! - `url`：`/api/images/<name>`（Web 端浏览器按需取，可被 HTTP 缓存）
//!
//! 同一张图只写一次；落盘失败时调用方保留原 base64，不丢图。

use std::path::{Path, PathBuf};

use axum::extract::Path as AxumPath;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use sha2::{Digest, Sha256};

/// 缓存文件名里的 hash 长度（sha256 十六进制）。
const HASH_HEX_LEN: usize = 64;

/// 缓存目录名（在数据根下，和 attachments / tmp 同级）。
pub const IMAGE_CACHE_DIR_NAME: &str = "image-cache";

/// 缓存目录（`<数据根>/image-cache`）。
#[must_use]
pub fn cache_dir() -> PathBuf {
    openatrading_core::atrading_home().join(IMAGE_CACHE_DIR_NAME)
}

/// 落盘结果：绝对路径给桌面端，文件名给 Web 端的 URL。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredImage {
    pub path: String,
    pub name: String,
}

/// 把一段 base64 图片写进缓存；同一内容只写一次。
#[must_use]
pub fn spill(data: &str, mime: &str) -> Option<StoredImage> {
    spill_in(&cache_dir(), data, mime)
}

fn spill_in(dir: &Path, data: &str, mime: &str) -> Option<StoredImage> {
    let data = data.trim();
    if data.is_empty() {
        return None;
    }
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine
        .decode(data)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data))
        .ok()?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let name = format!("{hash}.{}", extension_for(mime));
    let path = dir.join(&name);
    if !path.is_file() {
        std::fs::create_dir_all(dir).ok()?;
        // 先写临时文件再 rename：并发请求读到的一定是完整文件。
        let tmp = dir.join(format!("{hash}.part"));
        std::fs::write(&tmp, &bytes).ok()?;
        std::fs::rename(&tmp, &path).ok()?;
    }
    Some(StoredImage {
        path: path.to_string_lossy().to_string(),
        name,
    })
}

/// 解析 `/api/images/<name>`，只接受 `64 位 hex + 已知扩展名`，杜绝路径穿越。
#[must_use]
pub fn resolve(name: &str) -> Option<(PathBuf, &'static str)> {
    resolve_in(&cache_dir(), name)
}

fn resolve_in(dir: &Path, name: &str) -> Option<(PathBuf, &'static str)> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.len() != HASH_HEX_LEN || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mime = match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => return None,
    };
    let path = dir.join(name);
    path.is_file().then_some((path, mime))
}

/// `GET /api/images/:name` — 从缓存直接回图片字节。
pub async fn get_image(AxumPath(name): AxumPath<String>) -> Response {
    let Some((path, mime)) = resolve(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, mime),
                // 内容寻址：文件名变了内容才会变，可以永久缓存。
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        _ => "png",
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// 1x1 PNG。
    const PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    #[test]
    fn spill_is_content_addressed_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let first = spill_in(dir.path(), PIXEL_PNG, "image/png").unwrap();
        let second = spill_in(dir.path(), PIXEL_PNG, "image/png").unwrap();
        assert_eq!(first, second, "同一内容只写一次");
        assert!(first.name.ends_with(".png"));
        assert_eq!(first.name.len(), HASH_HEX_LEN + 4);
        assert!(Path::new(&first.path).is_file());
        // name 与 path 指向同一个文件
        assert!(first.path.ends_with(&first.name));
    }

    #[test]
    fn resolve_rejects_bad_names() {
        let dir = tempfile::tempdir().unwrap();
        let stored = spill_in(dir.path(), PIXEL_PNG, "image/png").unwrap();
        assert!(resolve_in(dir.path(), &stored.name).is_some());

        assert!(resolve_in(dir.path(), "../etc/passwd").is_none());
        assert!(resolve_in(dir.path(), "not-a-hash.png").is_none());
        assert!(
            resolve_in(dir.path(), &format!("{}.svg", "a".repeat(64))).is_none(),
            "不认识的扩展名"
        );
        assert!(
            resolve_in(dir.path(), &format!("{}.png", "a".repeat(64))).is_none(),
            "文件不存在"
        );
    }

    #[test]
    fn spill_keeps_original_extension() {
        let dir = tempfile::tempdir().unwrap();
        let jpeg = spill_in(dir.path(), PIXEL_PNG, "image/jpeg").unwrap();
        assert!(jpeg.name.ends_with(".jpg"));
        let unknown = spill_in(dir.path(), PIXEL_PNG, "image/avif").unwrap();
        assert!(unknown.name.ends_with(".png"), "未知类型回退 png");
    }

    #[test]
    fn empty_or_invalid_payload_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(spill_in(dir.path(), "   ", "image/png"), None);
        assert_eq!(spill_in(dir.path(), "not base64!!", "image/png"), None);
    }
}
