//! 跨 native / wasm 的轻量本地存储：native 落 `{atrading_home}` 文件，wasm 用 localStorage。

#[cfg(not(target_family = "wasm"))]
fn path_for(name: &str) -> std::path::PathBuf {
    match name {
        "workspace-layouts.json" => openatrading_core::utils::workspace_layouts_path(),
        other => openatrading_core::atrading_home().join(other),
    }
}

/// 数据目录（仅 native 有真实路径；wasm 用占位路径满足文件对话框代码的编译）。
#[must_use]
pub fn data_dir() -> std::path::PathBuf {
    #[cfg(not(target_family = "wasm"))]
    {
        openatrading_core::atrading_home()
    }
    #[cfg(target_family = "wasm")]
    {
        std::path::PathBuf::from(".")
    }
}

#[cfg(not(target_family = "wasm"))]
pub fn read_text(name: &str) -> Option<String> {
    std::fs::read_to_string(path_for(name)).ok()
}

#[cfg(not(target_family = "wasm"))]
pub fn write_text(name: &str, text: &str) {
    let path = path_for(name);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
}

#[cfg(target_family = "wasm")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(target_family = "wasm")]
fn storage_key(name: &str) -> String {
    format!("openatrading:{name}")
}

#[cfg(target_family = "wasm")]
pub fn read_text(name: &str) -> Option<String> {
    local_storage()?.get_item(&storage_key(name)).ok().flatten()
}

#[cfg(target_family = "wasm")]
pub fn write_text(name: &str, text: &str) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(&storage_key(name), text);
    }
}
