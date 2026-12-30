//! 浏览器端不支持应用内自动更新。

use std::sync::Arc;

use gpui::*;

use crate::backend::Backend;

#[derive(Clone, Debug, PartialEq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    Latest,
    Available,
    Downloading { received: u64, total: Option<u64> },
    Installing,
    Ready,
    Error(String),
}

pub struct UpdateController {
    pub phase: UpdatePhase,
    pub current: String,
    pub latest: Option<String>,
    pub notes: String,
    pub can_install: bool,
}

impl UpdateController {
    pub fn new(_backend: Arc<Backend>) -> Self {
        Self {
            phase: UpdatePhase::Idle,
            current: env!("CARGO_PKG_VERSION").to_string(),
            latest: None,
            notes: "Web 版不支持应用内更新，请重新部署最新版本。".into(),
            can_install: false,
        }
    }

    pub fn start_background(&mut self, _cx: &mut Context<Self>) {}

    pub fn check_now(&mut self, cx: &mut Context<Self>) {
        self.phase = UpdatePhase::Latest;
        cx.notify();
    }

    pub fn download_and_install(&mut self, cx: &mut Context<Self>) {
        self.phase = UpdatePhase::Error("Web 版不支持应用内更新".into());
        cx.notify();
    }

    pub fn restart_app(&mut self, _cx: &mut Context<Self>) {
        crate::tray::restart_app(_cx);
    }
}
