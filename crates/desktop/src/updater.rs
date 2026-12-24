//! 应用内更新：检查 GitHub Releases `latest.json`、下载、minisign 验签并安装。
//!
//! 清单与签名格式与 Tauri updater 完全一致（见 `src-tauri/tauri.conf.json`
//! 与 `scripts/generate-latest-json.sh`），公钥直接从 tauri.conf.json 内嵌，
//! 避免两份配置漂移。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures::StreamExt;
use minisign_verify::{PublicKey, Signature};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

pub const RELEASES_PAGE: &str = "https://github.com/oouxx/openatrading/releases/latest";
const MAX_UPDATE_BYTES: usize = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct UpdatePackage {
    pub version: String,
    pub url: String,
    pub signature: String,
}

#[derive(Debug)]
pub enum UpdateEvent {
    Downloading { received: u64, total: Option<u64> },
    Verifying,
    Installing,
    Installed { restart_required: bool },
    Error(String),
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::os::unix::fs::PermissionsExt;

pub fn version_greater(candidate: &str, current: &str) -> bool {
    let a = version_parts(candidate);
    let b = version_parts(current);
    for index in 0..a.len().max(b.len()) {
        let x = a.get(index).copied().unwrap_or(0);
        let y = b.get(index).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn version_parts(value: &str) -> Vec<u64> {
    value
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

fn same_version(left: &str, right: &str) -> bool {
    let a = version_parts(left);
    let b = version_parts(right);
    for index in 0..a.len().max(b.len()) {
        if a.get(index).copied().unwrap_or(0) != b.get(index).copied().unwrap_or(0) {
            return false;
        }
    }
    true
}

fn platform_targets() -> Vec<&'static str> {
    if cfg!(target_os = "macos") {
        // 发布流水线自 v0.29 起只提供 Apple Silicon 更新包。
        if cfg!(target_arch = "aarch64") {
            vec!["darwin-aarch64"]
        } else {
            Vec::new()
        }
    } else if cfg!(target_os = "linux") {
        if cfg!(target_arch = "aarch64") {
            vec!["linux-aarch64"]
        } else if cfg!(target_arch = "x86_64") {
            vec!["linux-x86_64"]
        } else {
            Vec::new()
        }
    } else if cfg!(target_os = "windows") {
        vec![
            "windows-x86_64-nsis",
            "windows-x86_64-msi",
            "windows-x86_64",
        ]
    } else {
        Vec::new()
    }
}

pub async fn check_for_update() -> Result<Value, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let endpoint = update_endpoint()?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(format!("openatrading-desktop/{current}"))
        .build()
        .map_err(|e| format!("检查更新失败：{e}"))?;
    let resp = client
        .get(endpoint)
        .header("User-Agent", "openatrading-desktop")
        .send()
        .await
        .map_err(|e| format!("检查更新失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("检查更新失败：HTTP {}", resp.status()));
    }
    let value: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析更新清单失败：{e}"))?;
    let latest = value
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    if latest.is_empty() {
        return Err("更新清单缺少版本号".into());
    }
    let has_update = version_greater(&latest, &current);
    let notes = value
        .get("notes")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pub_date = value.get("pub_date").cloned().unwrap_or(Value::Null);

    let mut target: Option<String> = None;
    let mut download_url: Option<String> = None;
    let mut signature: Option<String> = None;
    if let Some(platforms) = value.get("platforms").and_then(Value::as_object) {
        for key in platform_targets() {
            let Some(entry) = platforms.get(key) else {
                continue;
            };
            let Some(url) = entry.get("url").and_then(Value::as_str) else {
                continue;
            };
            let Some(sig) = entry.get("signature").and_then(Value::as_str) else {
                continue;
            };
            if url.is_empty() || sig.is_empty() {
                continue;
            }
            target = Some(key.to_string());
            download_url = Some(url.to_string());
            signature = Some(sig.to_string());
            break;
        }
    }
    let https_url = download_url
        .as_deref()
        .is_some_and(|url| url.starts_with("https://"));
    let can_install =
        has_update && https_url && signature.as_deref().is_some_and(|sig| !sig.is_empty());
    Ok(json!({
        "current": current,
        "latest": latest,
        "has_update": has_update,
        "notes": notes,
        "pub_date": pub_date,
        "url": RELEASES_PAGE,
        "target": target,
        "download_url": if can_install { download_url.clone() } else { None },
        "signature": if can_install { signature.clone() } else { None },
        "can_install": can_install,
    }))
}

fn updater_config() -> Result<Value, String> {
    serde_json::from_str(include_str!("../../../src-tauri/tauri.conf.json"))
        .map_err(|e| format!("读取更新配置失败：{e}"))
}

fn update_endpoint() -> Result<String, String> {
    let config = updater_config()?;
    config
        .pointer("/plugins/updater/endpoints/0")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "更新配置缺少清单地址".to_string())
}

fn updater_pubkey() -> Result<String, String> {
    let config = updater_config()?;
    let encoded = config
        .pointer("/plugins/updater/pubkey")
        .and_then(Value::as_str)
        .ok_or_else(|| "更新配置缺少公钥".to_string())?;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|e| format!("更新公钥解码失败：{e}"))?;
    String::from_utf8(decoded).map_err(|e| format!("更新公钥格式错误：{e}"))
}

pub fn verify_signature(data: &[u8], signature_b64: &str, version: &str) -> Result<(), String> {
    let pubkey_text = updater_pubkey()?;
    let public_key = PublicKey::decode(&pubkey_text).map_err(|e| format!("更新公钥无效：{e}"))?;
    let signature_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64)
        .map_err(|e| format!("更新签名解码失败：{e}"))?;
    let signature_text =
        String::from_utf8(signature_bytes).map_err(|e| format!("更新签名格式错误：{e}"))?;
    let signature = Signature::decode(&signature_text).map_err(|e| format!("更新签名无效：{e}"))?;
    public_key
        .verify(data, &signature, true)
        .map_err(|e| format!("更新包签名校验失败：{e}"))?;
    if let Some(signed_version) = signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
    {
        if !same_version(signed_version, version) {
            return Err(format!(
                "更新包签名版本（{signed_version}）与清单版本（{version}）不一致"
            ));
        }
    }
    Ok(())
}

pub async fn download_and_install(
    version: String,
    url: String,
    signature: String,
    tx: UnboundedSender<UpdateEvent>,
) {
    let result = run_download_and_install(&version, &url, &signature, &tx).await;
    match result {
        Ok(restart_required) => {
            let _ = tx.send(UpdateEvent::Installed { restart_required });
        }
        Err(error) => {
            let _ = tx.send(UpdateEvent::Error(error));
        }
    }
}

async fn run_download_and_install(
    version: &str,
    url: &str,
    signature: &str,
    tx: &UnboundedSender<UpdateEvent>,
) -> Result<bool, String> {
    if !url.starts_with("https://") {
        return Err("更新地址必须使用 HTTPS".into());
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .user_agent(format!(
            "openatrading-desktop/{}",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .map_err(|e| format!("创建下载请求失败：{e}"))?;
    let response = client
        .get(url)
        .header("Accept", "application/octet-stream")
        .send()
        .await
        .map_err(|e| format!("下载更新失败：{e}"))?;
    if !response.status().is_success() {
        return Err(format!("下载更新失败：HTTP {}", response.status()));
    }
    let total = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let _ = tx.send(UpdateEvent::Downloading { received: 0, total });
    let mut received = 0u64;
    let mut last_report = Instant::now();
    let mut bytes = Vec::with_capacity(
        total
            .unwrap_or(0)
            .min(8 * 1024 * 1024)
            .try_into()
            .unwrap_or(0),
    );
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("下载更新失败：{e}"))?;
        received = received.saturating_add(chunk.len() as u64);
        if bytes.len().saturating_add(chunk.len()) > MAX_UPDATE_BYTES {
            return Err("更新包超过大小限制".into());
        }
        bytes.extend_from_slice(&chunk);
        if last_report.elapsed() >= Duration::from_millis(150) {
            last_report = Instant::now();
            let _ = tx.send(UpdateEvent::Downloading { received, total });
        }
    }
    let _ = tx.send(UpdateEvent::Downloading {
        received,
        total: Some(total.unwrap_or(received)),
    });
    let _ = tx.send(UpdateEvent::Verifying);
    verify_signature(&bytes, signature, version)?;
    let _ = tx.send(UpdateEvent::Installing);
    let version = version.to_string();
    let result = tokio::task::spawn_blocking(move || install_payload(&bytes, &version))
        .await
        .map_err(|e| format!("安装更新任务异常：{e}"))?;
    result
}

#[cfg(target_os = "macos")]
fn install_payload(bytes: &[u8], _version: &str) -> Result<bool, String> {
    install_macos(bytes)
}

#[cfg(target_os = "linux")]
fn install_payload(bytes: &[u8], _version: &str) -> Result<bool, String> {
    install_appimage(bytes)
}

#[cfg(target_os = "windows")]
fn install_payload(bytes: &[u8], version: &str) -> Result<bool, String> {
    install_windows(bytes, version)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn install_payload(_bytes: &[u8], _version: &str) -> Result<bool, String> {
    Err("当前平台不支持自动更新".into())
}

#[cfg(target_os = "macos")]
fn install_macos(bytes: &[u8]) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败：{e}"))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bundle = exe
        .ancestors()
        .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("app"))
        .ok_or_else(|| "当前不是 .app 应用包，无法自动安装更新（请从发布页手动下载）".to_string())?
        .to_path_buf();
    install_macos_bundle(bytes, &bundle)
}

#[cfg(target_os = "macos")]
fn install_macos_bundle(bytes: &[u8], bundle: &std::path::Path) -> Result<bool, String> {
    use std::path::Component;

    let parent = bundle
        .parent()
        .ok_or_else(|| "无法确定应用包所在目录".to_string())?
        .to_path_buf();

    let extracted = tempfile::Builder::new()
        .prefix(".openatrading-update-")
        .tempdir_in(&parent)
        .map_err(|e| format!("创建更新临时目录失败：{e}"))?;
    let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("解析更新包失败：{e}"))?;
    let mut unpacked = 0usize;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("读取更新包失败：{e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("读取更新包路径失败：{e}"))?
            .into_owned();
        let mut components = path.components();
        if components.next().is_none() {
            continue;
        }
        let relative: PathBuf = components.as_path().to_path_buf();
        if relative.as_os_str().is_empty() {
            continue;
        }
        if !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
        {
            return Err("更新包包含非法路径".into());
        }
        let destination = extracted.path().join(&relative);
        if let Some(dir) = destination.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("解压更新包失败：{e}"))?;
        }
        entry
            .unpack(&destination)
            .map_err(|e| format!("解压更新包失败：{e}"))?;
        unpacked += 1;
    }
    if unpacked == 0 || !extracted.path().join("Contents").is_dir() {
        return Err("更新包格式无效（不是完整的 .app）".into());
    }
    std::fs::set_permissions(extracted.path(), std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("设置应用权限失败：{e}"))?;

    let staged = extracted.keep();
    let backup = parent.join(format!(
        ".openatrading-backup-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    ));
    std::fs::rename(bundle, &backup).map_err(|e| {
        let _ = std::fs::remove_dir_all(&staged);
        format!("无法替换应用包（{}）：{e}", bundle.display())
    })?;
    match std::fs::rename(&staged, bundle) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&backup);
            let _ = std::process::Command::new("touch").arg(bundle).status();
            Ok(true)
        }
        Err(error) => {
            let _ = std::fs::rename(&backup, bundle);
            let _ = std::fs::remove_dir_all(&staged);
            Err(format!("替换应用包失败：{error}"))
        }
    }
}

#[cfg(target_os = "linux")]
fn install_appimage(bytes: &[u8]) -> Result<bool, String> {
    if bytes.len() < 4 || &bytes[..4] != b"\x7fELF" {
        return Err("更新包不是有效的 AppImage".into());
    }
    let path = std::env::var_os("APPIMAGE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            (exe.extension().and_then(|ext| ext.to_str()) == Some("AppImage")).then_some(exe)
        })
        .ok_or_else(|| "当前不是 AppImage 运行，无法自动安装更新".to_string())?;
    let parent = path
        .parent()
        .ok_or_else(|| "无法确定 AppImage 所在目录".to_string())?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("openatrading.AppImage");
    let tmp = parent.join(format!(".{name}.update-{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入更新包失败：{e}"))?;
    let mut permissions = std::fs::metadata(&path)
        .map(|meta| meta.permissions())
        .unwrap_or_else(|_| std::fs::Permissions::from_mode(0o755));
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmp, permissions).map_err(|e| format!("设置更新包权限失败：{e}"))?;
    let backup = parent.join(format!(".{name}.backup-{}", std::process::id()));
    std::fs::rename(&path, &backup).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("无法替换 AppImage：{e}")
    })?;
    match std::fs::rename(&tmp, &path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            Ok(true)
        }
        Err(error) => {
            let _ = std::fs::rename(&backup, &path);
            let _ = std::fs::remove_file(&tmp);
            Err(format!("替换 AppImage 失败：{error}"))
        }
    }
}

#[cfg(target_os = "windows")]
fn install_windows(bytes: &[u8], version: &str) -> Result<bool, String> {
    use std::os::windows::process::CommandExt as _;
    use std::path::Path;
    use std::process::Command;

    fn hidden_command(program: &str) -> Command {
        let mut command = Command::new(program);
        command.creation_flags(0x0800_0000);
        command
    }

    fn find_installer(dir: &Path) -> Option<PathBuf> {
        let entries = std::fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = find_installer(&path) {
                    return Some(found);
                }
            } else {
                let ext = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.to_ascii_lowercase());
                if matches!(ext.as_deref(), Some("exe") | Some("msi")) {
                    return Some(path);
                }
            }
        }
        None
    }

    let dir = std::env::temp_dir().join(format!(
        "openatrading-update-{}-{}",
        version,
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建更新临时目录失败：{e}"))?;
    let installer = if bytes.starts_with(b"PK\x03\x04") {
        let zip_path = dir.join("update.zip");
        std::fs::write(&zip_path, bytes).map_err(|e| format!("写入更新包失败：{e}"))?;
        let escaped_zip = zip_path.to_string_lossy().replace('\'', "''");
        let escaped_dir = dir.to_string_lossy().replace('\'', "''");
        let script = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            escaped_zip, escaped_dir
        );
        let status = hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .status()
            .map_err(|e| format!("解压更新包失败：{e}"))?;
        if !status.success() {
            return Err("解压更新包失败".into());
        }
        find_installer(&dir).ok_or_else(|| "更新包中未找到安装程序".to_string())?
    } else if bytes.starts_with(b"MZ") {
        let path = dir.join("openatrading-update.exe");
        std::fs::write(&path, bytes).map_err(|e| format!("写入更新程序失败：{e}"))?;
        path
    } else {
        let path = dir.join("openatrading-update.msi");
        std::fs::write(&path, bytes).map_err(|e| format!("写入更新程序失败：{e}"))?;
        path
    };
    let extension = installer
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase());
    let escaped_installer = installer.to_string_lossy().replace('\'', "''");
    let script = if extension.as_deref() == Some("msi") {
        format!(
            "Start-Process -FilePath 'msiexec.exe' -ArgumentList '/i','{}','/passive','/promptrestart','AUTOLAUNCHAPP=True'",
            escaped_installer
        )
    } else {
        format!(
            "Start-Process -FilePath '{}' -ArgumentList '/P','/UPDATE','/R'",
            escaped_installer
        )
    };
    let status = hidden_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .map_err(|e| format!("启动更新安装程序失败：{e}"))?;
    if !status.success() {
        return Err("启动更新安装程序失败".into());
    }
    std::process::exit(0);
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn version_ordering() {
        assert!(version_greater("0.30.0", "0.29.12"));
        assert!(!version_greater("0.29.12", "0.29.12"));
        assert!(version_greater("v0.29.13", "0.29.12"));
    }

    #[test]
    fn macos_bundle_swap() {
        let root = tempfile::tempdir().unwrap();
        let bundle = root.path().join("Fake.app");
        std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        std::fs::write(bundle.join("Contents/Info.plist"), "old").unwrap();
        std::fs::write(bundle.join("Contents/MacOS/openatrading"), "oldbin").unwrap();

        let src = root.path().join("src").join("Fake.app");
        std::fs::create_dir_all(src.join("Contents/MacOS")).unwrap();
        std::fs::write(src.join("Contents/Info.plist"), "new").unwrap();
        std::fs::write(src.join("Contents/MacOS/openatrading"), "newbin").unwrap();

        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        {
            let mut tar = tar::Builder::new(&mut gz);
            tar.append_dir_all("Fake.app", &src).unwrap();
            tar.finish().unwrap();
        }
        let bytes = gz.finish().unwrap();
        install_macos_bundle(&bytes, &bundle).unwrap();
        assert_eq!(
            std::fs::read_to_string(bundle.join("Contents/Info.plist")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(bundle.join("Contents/MacOS/openatrading")).unwrap(),
            "newbin"
        );
        let names: Vec<String> = std::fs::read_dir(root.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["Fake.app", "src"]);
    }
}
