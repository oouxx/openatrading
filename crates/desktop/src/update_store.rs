//! 应用更新状态与后台自动更新调度（GPUI 实体，供设置页与托盘共享）。

use std::sync::Arc;
use std::time::Duration;

use gpui::*;
use serde_json::Value;

use crate::backend::Backend;
use crate::updater::{UpdateEvent, UpdatePackage};

#[derive(Clone, Debug, PartialEq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    Latest,
    Available,
    Downloading { received: u64, total: Option<u64> },
    Verifying,
    Installing,
    Ready,
    Error(String),
}

pub struct UpdateController {
    backend: Arc<Backend>,
    pub phase: UpdatePhase,
    pub current: String,
    pub latest: Option<String>,
    pub notes: String,
    pub can_install: bool,
    package: Option<UpdatePackage>,
    generation: u64,
    busy: bool,
    auto_install: bool,
}

impl UpdateController {
    pub fn new(backend: Arc<Backend>) -> Self {
        Self {
            backend,
            phase: UpdatePhase::Idle,
            current: env!("CARGO_PKG_VERSION").to_string(),
            latest: None,
            notes: String::new(),
            can_install: false,
            package: None,
            generation: 0,
            busy: false,
            auto_install: false,
        }
    }

    /// 启动后台自动更新：启动后稍作等待检查一次，此后每 6 小时检查一次。
    pub fn start_background(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            loop {
                if this
                    .update(cx, |this, cx| this.check_internal(true, cx))
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(6 * 60 * 60))
                    .await;
            }
        })
        .detach();
    }

    /// 用户手动检查更新：发现新版本后停在「可下载」状态，由用户点击下载并安装。
    pub fn check_now(&mut self, cx: &mut Context<Self>) {
        self.check_internal(false, cx);
    }

    /// 用户点击「下载并安装」。
    pub fn download_and_install(&mut self, cx: &mut Context<Self>) {
        self.start_download_internal(cx);
    }

    /// 重启应用以完成更新。
    pub fn restart_app(&mut self, cx: &mut Context<Self>) {
        crate::tray::restart_app(cx);
    }

    fn check_internal(&mut self, auto_install: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if auto_install {
            if matches!(
                self.phase,
                UpdatePhase::Checking
                    | UpdatePhase::Available
                    | UpdatePhase::Downloading { .. }
                    | UpdatePhase::Verifying
                    | UpdatePhase::Installing
                    | UpdatePhase::Ready
            ) {
                return;
            }
        } else if matches!(
            self.phase,
            UpdatePhase::Checking
                | UpdatePhase::Downloading { .. }
                | UpdatePhase::Verifying
                | UpdatePhase::Installing
        ) {
            return;
        }
        self.busy = true;
        self.auto_install = auto_install;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.phase = UpdatePhase::Checking;
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend.check_update().await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.busy = false;
                match result {
                    Ok(info) => this.apply_check_result(info, cx),
                    Err(error) => {
                        if auto_install {
                            eprintln!("[desktop] 自动检查更新失败：{error}");
                            this.phase = UpdatePhase::Idle;
                        } else {
                            this.phase = UpdatePhase::Error(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_check_result(&mut self, info: Value, cx: &mut Context<Self>) {
        self.current = info
            .get("current")
            .and_then(Value::as_str)
            .unwrap_or(env!("CARGO_PKG_VERSION"))
            .to_string();
        let latest = info
            .get("latest")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.latest = if latest.is_empty() {
            None
        } else {
            Some(latest.clone())
        };
        self.notes = info
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_update = info
            .get("has_update")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.can_install = info
            .get("can_install")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if has_update {
            let url = info
                .get("download_url")
                .and_then(Value::as_str)
                .map(str::to_string);
            let signature = info
                .get("signature")
                .and_then(Value::as_str)
                .map(str::to_string);
            self.package = match (url, signature, self.can_install) {
                (Some(url), Some(signature), true) => Some(UpdatePackage {
                    version: latest.clone(),
                    url,
                    signature,
                }),
                _ => None,
            };
            self.phase = UpdatePhase::Available;
            if self.auto_install && self.package.is_some() {
                self.start_download_internal(cx);
            }
        } else {
            self.package = None;
            self.phase = UpdatePhase::Latest;
        }
    }

    fn start_download_internal(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(package) = self.package.clone() else {
            self.phase =
                UpdatePhase::Error("当前平台没有可自动安装的更新包，请打开下载页手动更新".into());
            cx.notify();
            return;
        };
        self.busy = true;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.phase = UpdatePhase::Downloading {
            received: 0,
            total: None,
        };
        cx.notify();

        let mut receiver = self.backend.download_and_install_update(
            package.version.clone(),
            package.url.clone(),
            package.signature.clone(),
        );
        cx.spawn(async move |this, cx| {
            while let Some(event) = receiver.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    match event {
                        UpdateEvent::Downloading { received, total } => {
                            this.phase = UpdatePhase::Downloading { received, total };
                        }
                        UpdateEvent::Verifying => {
                            this.phase = UpdatePhase::Verifying;
                        }
                        UpdateEvent::Installing => {
                            this.phase = UpdatePhase::Installing;
                        }
                        UpdateEvent::Installed { restart_required } => {
                            this.busy = false;
                            this.phase = UpdatePhase::Ready;
                            if restart_required {
                                let version = this.latest.clone().unwrap_or_default();
                                cx.show_system_notification(SystemNotification {
                                    tag: "update-ready".into(),
                                    title: "OpenATrading 更新已就绪".into(),
                                    body: format!("v{version} 已安装，重启应用后生效").into(),
                                    actions: Vec::new(),
                                });
                            }
                        }
                        UpdateEvent::Error(message) => {
                            this.busy = false;
                            this.phase = UpdatePhase::Error(message);
                        }
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation && this.busy {
                    this.busy = false;
                    this.phase = UpdatePhase::Error("更新进程意外结束".into());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
