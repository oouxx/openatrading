//! 应用更新状态机：native 读写更新包，wasm 仅提示不支持应用内更新。

/// GitHub Releases 最新版本页地址。
pub const RELEASES_PAGE: &str = "https://github.com/oouxx/openatrading/releases/latest";

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::{UpdateController, UpdatePhase};

#[cfg(target_family = "wasm")]
mod wasm;
#[cfg(target_family = "wasm")]
pub use wasm::{UpdateController, UpdatePhase};
