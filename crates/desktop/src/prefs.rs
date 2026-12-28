//! 桌面端界面偏好（主题 / 模式 / 侧栏状态 / 行情页签 / 表格列宽）。存于 `{atrading_home}/desktop-ui.json`。

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: String,
    pub mode: String,
    pub collapsed: bool,
    pub market_tab: String,
    /// 拖动表头改过的列宽，按表格 id 存；没存过的列用默认宽度。
    pub table_columns: HashMap<String, Vec<f32>>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            mode: "workspace".into(),
            collapsed: false,
            market_tab: "strong".into(),
            table_columns: HashMap::new(),
        }
    }
}

impl UiPrefs {
    fn path() -> PathBuf {
        openatrading_core::atrading_home().join("desktop-ui.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}
