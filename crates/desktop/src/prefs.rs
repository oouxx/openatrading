//! 桌面端界面偏好（主题 / 模式 / 侧栏状态 / 行情页签 / 表格列宽）。存于 `{atrading_home}/desktop-ui.json`。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

const PREFS_FILE: &str = "desktop-ui.json";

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
    pub fn load() -> Self {
        crate::storage::read_text(PREFS_FILE)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            crate::storage::write_text(PREFS_FILE, &json);
        }
    }
}
