//! 设置页：外观、布局、Agent、技能、扩展、通知、MCP、缓存、关于。

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, EventEmitter, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _},
    checkbox::Checkbox,
    description_list::{DescriptionItem, DescriptionList},
    form::{field, v_form},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    progress::Progress,
    scroll::ScrollableElement as _,
    sidebar::{
        Sidebar, SidebarCollapsible, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
    },
    switch::Switch,
    v_flex, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::*;
use serde_json::{json, Value};

use crate::backend::Backend;
use crate::format;
use crate::layout::{format_combo, LayoutModel, ShortcutModel};
use crate::prefs::UiPrefs;
use crate::theme::{self, palette};
use crate::ui::common;
use crate::update_store::{UpdateController, UpdatePhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Layouts,
    Agent,
    Skills,
    Extensions,
    Social,
    Mcp,
    Cache,
    About,
}

impl SettingsTab {
    fn label(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "外观",
            SettingsTab::Layouts => "布局",
            SettingsTab::Agent => "Agent",
            SettingsTab::Skills => "技能",
            SettingsTab::Extensions => "扩展",
            SettingsTab::Social => "通知",
            SettingsTab::Mcp => "MCP 服务器",
            SettingsTab::Cache => "缓存",
            SettingsTab::About => "关于",
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsTab::Appearance => IconName::Palette,
            SettingsTab::Layouts => IconName::LayoutPanelLeft,
            SettingsTab::Agent => IconName::Cpu,
            SettingsTab::Skills => IconName::Puzzle,
            SettingsTab::Extensions => IconName::Blocks,
            SettingsTab::Social => IconName::Bell,
            SettingsTab::Mcp => IconName::Plug,
            SettingsTab::Cache => IconName::HardDrive,
            SettingsTab::About => IconName::Info,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutTransferMode {
    Import,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateAction {
    Check,
    Install,
    OpenRelease,
    Restart,
}

/// 请求主窗口切到「工作台」页（设置里点使用/编辑/新建布局时发出）。
pub struct OpenWorkspace;

struct SkillEditor {
    original_name: Option<String>,
    scope: String,
    file_path: String,
    readonly: bool,
    name: Entity<InputState>,
    description: Entity<InputState>,
    content: Entity<TextareaState>,
    disable_invocation: bool,
    baseline_name: String,
    baseline_description: String,
    baseline_content: String,
    baseline_disable_invocation: bool,
}

impl SkillEditor {
    fn is_dirty(&self, cx: &App) -> bool {
        self.name.read(cx).value() != self.baseline_name
            || self.description.read(cx).value() != self.baseline_description
            || self.content.read(cx).value() != self.baseline_content
            || self.disable_invocation != self.baseline_disable_invocation
    }

    fn mark_clean(&mut self, cx: &App) {
        self.baseline_name = self.name.read(cx).value().to_string();
        self.baseline_description = self.description.read(cx).value().to_string();
        self.baseline_content = self.content.read(cx).value().to_string();
        self.baseline_disable_invocation = self.disable_invocation;
    }
}

pub struct SettingsView {
    backend: Arc<Backend>,
    active_tab: SettingsTab,
    layout: Entity<LayoutModel>,
    shortcuts: Entity<ShortcutModel>,
    updates: Entity<UpdateController>,
    layout_rename: Entity<InputState>,
    layout_renaming: Option<String>,
    layout_transfer: Option<LayoutTransferMode>,
    layout_import_text: Entity<TextareaState>,
    layout_export_text: Entity<TextareaState>,
    layout_transfer_message: Option<(bool, String)>,
    layout_export_all: bool,
    agent_loaded: bool,
    agent_settings: Value,
    agent_models: Value,
    agent_auth: Value,
    agent_error: Option<String>,
    agent_message: Option<(bool, String)>,
    key_edit: Option<String>,
    key_input: Entity<InputState>,
    skills: Vec<Value>,
    skills_loading: bool,
    skills_error: Option<String>,
    skills_message: Option<(bool, String)>,
    skill_editor: Option<SkillEditor>,
    skill_saving: bool,
    skills_search: Entity<InputState>,
    skills_search_text: String,
    skill_tab: &'static str,
    extensions: Vec<Value>,
    ext_loaded: bool,
    ext_error: Option<String>,
    ext_message: Option<(bool, String)>,
    ext_setting_edit: Option<(String, String, String, String)>,
    ext_setting_input: Entity<InputState>,
    social_config: Value,
    social_message: Option<(bool, String)>,
    notify_channel: String,
    notify_on_collect: bool,
    notify_on_news: bool,
    tg_enabled: bool,
    tg_streaming: bool,
    tg_token: Entity<InputState>,
    tg_chat: Entity<InputState>,
    dc_token: Entity<InputState>,
    dc_channel: Entity<InputState>,
    close_to_tray: bool,
    desktop_mcp: bool,
    desktop_telegram: bool,
    mcp_bind: String,
    mcp_servers: Vec<Value>,
    mcp_errors: Vec<String>,
    mcp_loaded: bool,
    mcp_error: Option<String>,
    mcp_message: Option<(bool, String)>,
    mcp_transport: &'static str,
    mcp_exposure: &'static str,
    mcp_editing_original: Option<String>,
    mcp_show_add: bool,
    mcp_name: Entity<InputState>,
    mcp_command: Entity<InputState>,
    mcp_args: Entity<TextareaState>,
    mcp_env: Entity<TextareaState>,
    mcp_headers: Entity<TextareaState>,
    mcp_cwd: Entity<InputState>,
    mcp_url: Entity<InputState>,
    mcp_search: Entity<InputState>,
    mcp_search_text: String,
    mcp_test: Option<(String, bool, String)>,
    mcp_testing: Option<String>,
    mcp_saving: bool,
    cache_stats: Option<Value>,
    cache_message: Option<(bool, String)>,
    about: Option<Value>,
    about_error: Option<String>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<OpenWorkspace> for SettingsView {}

impl SettingsView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        layout: Entity<LayoutModel>,
        shortcuts: Entity<ShortcutModel>,
        updates: Entity<UpdateController>,
    ) -> Self {
        let updates_sub = cx.observe(&updates, |_, _, cx| cx.notify());
        let mk = |cx: &mut Context<InputState>, window: &mut Window, ph: &'static str| {
            InputState::new(window, cx).placeholder(ph)
        };
        let _ = mk;
        let key_input = cx.new(|cx| InputState::new(window, cx).placeholder("API Key"));
        let skills_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索技能…"));
        let skills_search_sub = cx.subscribe_in(
            &skills_search,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.skills_search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let ext_setting_input = cx.new(|cx| InputState::new(window, cx).placeholder("设置值"));
        let tg_token =
            cx.new(|cx| InputState::new(window, cx).placeholder("Bot Token（留空保持不变）"));
        let tg_chat =
            cx.new(|cx| InputState::new(window, cx).placeholder("Chat ID（留空保持不变）"));
        let dc_token =
            cx.new(|cx| InputState::new(window, cx).placeholder("Bot Token（留空保持不变）"));
        let dc_channel =
            cx.new(|cx| InputState::new(window, cx).placeholder("Channel ID（留空保持不变）"));
        let mcp_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("服务器名称（字母/数字/_-）"));
        let mcp_command = cx.new(|cx| InputState::new(window, cx).placeholder("命令，如 npx"));
        let mcp_args =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("参数，每行一个（可选）"));
        let mcp_env = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("环境变量，每行 KEY=VALUE（可选）")
        });
        let mcp_headers = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("Headers，每行 KEY=VALUE（可选）")
        });
        let mcp_cwd = cx.new(|cx| {
            InputState::new(window, cx).placeholder("工作目录（可选，留空则用会话工作目录）")
        });
        let mcp_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("URL，如 https://example.com/mcp"));
        let mcp_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索 MCP 服务器…"));
        let mcp_search_sub = cx.subscribe_in(
            &mcp_search,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.mcp_search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let layout_rename = cx.new(|cx| InputState::new(window, cx).placeholder("布局名称"));
        let layout_import_text =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("粘贴布局 JSON…"));
        let layout_export_text =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("导出的布局 JSON"));
        let layout_sub = cx.observe(&layout, |_, _, cx| cx.notify());
        let shortcut_sub = cx.observe(&shortcuts, |_, _, cx| cx.notify());
        Self {
            backend,
            active_tab: SettingsTab::Appearance,
            layout,
            shortcuts,
            updates,
            layout_rename,
            layout_renaming: None,
            layout_transfer: None,
            layout_import_text,
            layout_export_text,
            layout_transfer_message: None,
            layout_export_all: false,
            agent_loaded: false,
            agent_settings: Value::Null,
            agent_models: Value::Null,
            agent_auth: Value::Null,
            agent_error: None,
            agent_message: None,
            key_edit: None,
            key_input,
            skills: Vec::new(),
            skills_loading: false,
            skills_error: None,
            skills_message: None,
            skill_editor: None,
            skill_saving: false,
            skills_search,
            skills_search_text: String::new(),
            skill_tab: "manifest",
            extensions: Vec::new(),
            ext_loaded: false,
            ext_error: None,
            ext_message: None,
            ext_setting_edit: None,
            ext_setting_input,
            social_config: Value::Null,
            social_message: None,
            notify_channel: String::new(),
            notify_on_collect: true,
            notify_on_news: true,
            tg_enabled: false,
            tg_streaming: true,
            tg_token,
            tg_chat,
            dc_token,
            dc_channel,
            close_to_tray: true,
            desktop_mcp: false,
            desktop_telegram: false,
            mcp_bind: String::new(),
            mcp_servers: Vec::new(),
            mcp_errors: Vec::new(),
            mcp_loaded: false,
            mcp_error: None,
            mcp_message: None,
            mcp_transport: "stdio",
            mcp_exposure: "direct",
            mcp_editing_original: None,
            mcp_show_add: false,
            mcp_name,
            mcp_command,
            mcp_args,
            mcp_env,
            mcp_headers,
            mcp_cwd,
            mcp_url,
            mcp_search,
            mcp_search_text: String::new(),
            mcp_test: None,
            mcp_testing: None,
            mcp_saving: false,
            cache_stats: None,
            cache_message: None,
            about: None,
            about_error: None,
            _subs: vec![
                layout_sub,
                shortcut_sub,
                skills_search_sub,
                mcp_search_sub,
                updates_sub,
            ],
        }
    }

    fn reload_config(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let config = backend.app_config().await.unwrap_or(Value::Null);
            let _ = this.update(cx, |view, cx| {
                view.apply_config(config);
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_config(&mut self, config: Value) {
        if let Some(social) = config.get("social").filter(|v| v.is_object()) {
            self.notify_channel = social
                .get("notify_channel")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            self.notify_on_collect = social
                .get("notify_on_collect")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            self.notify_on_news = social
                .get("notify_on_news")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            self.tg_enabled = social
                .get("telegram_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            self.tg_streaming = social
                .get("telegram_streaming")
                .and_then(Value::as_bool)
                .unwrap_or(true);
        }
        if let Some(desktop) = config.get("desktop") {
            self.close_to_tray = desktop
                .get("close_to_tray")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            self.desktop_mcp = desktop
                .get("mcp_server")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            self.desktop_telegram = desktop
                .get("telegram_bot")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            self.mcp_bind = desktop
                .get("mcp_bind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
        self.social_config = config;
    }

    fn set_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        match tab {
            SettingsTab::Agent if !self.agent_loaded => self.load_agent(cx),
            SettingsTab::Skills => self.load_skills(cx),
            SettingsTab::Extensions if !self.ext_loaded => self.load_extensions(cx),
            SettingsTab::Mcp if !self.mcp_loaded => self.load_mcp(cx),
            SettingsTab::Cache => self.load_cache(cx),
            SettingsTab::About => {
                self.load_about(cx);
                let updates = self.updates.clone();
                updates.update(cx, |controller, cx| {
                    if matches!(controller.phase, UpdatePhase::Idle) {
                        controller.check_now(cx);
                    }
                });
            }
            SettingsTab::Social => self.reload_config(cx),
            _ => {}
        }
        cx.notify();
    }

    // ── Agent ─────────────────────────────────────────────────────────────

    fn load_agent(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let settings = backend.agent_settings().await;
            let models = backend.agent_models().await;
            let auth = backend.agent_auth().await;
            let _ = this.update(cx, |view, cx| {
                view.agent_loaded = true;
                let mut err = None;
                match settings {
                    Ok(v) => view.agent_settings = v,
                    Err(e) => err = Some(e),
                }
                match models {
                    Ok(v) => view.agent_models = v,
                    Err(e) => err = err.or(Some(e)),
                }
                match auth {
                    Ok(v) => view.agent_auth = v,
                    Err(e) => err = err.or(Some(e)),
                }
                view.agent_error = err;
                cx.notify();
            });
        })
        .detach();
    }

    fn save_agent_settings(
        &mut self,
        provider: Option<String>,
        model: Option<String>,
        level: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let current = self.agent_settings.clone();
        let payload = json!({
            "defaultProvider": provider.or_else(|| current.get("defaultProvider").and_then(Value::as_str).map(str::to_string)),
            "defaultModel": model.or_else(|| current.get("defaultModel").and_then(Value::as_str).map(str::to_string)),
            "thinkingLevel": level.or_else(|| current.get("thinkingLevel").and_then(Value::as_str).map(str::to_string)),
        });
        cx.spawn(async move |this, cx| {
            let res = backend
                .update_agent_settings(
                    payload
                        .get("defaultProvider")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    payload
                        .get("defaultModel")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    payload
                        .get("thinkingLevel")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                )
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.agent_message = Some((true, "已保存默认模型设置".into()));
                        view.load_agent(cx);
                    }
                    Err(e) => view.agent_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_api_key(&mut self, provider: &str, cx: &mut Context<Self>) {
        let key = self.key_input.read(cx).value().trim().to_string();
        if key.is_empty() {
            self.agent_message = Some((false, "请填写 API Key".into()));
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        let provider = provider.to_string();
        cx.spawn(async move |this, cx| {
            let res = backend.set_api_key(provider.clone(), key).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.agent_message = Some((true, format!("{provider} 的 API Key 已保存")));
                        view.key_edit = None;
                        view.load_agent(cx);
                    }
                    Err(e) => view.agent_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_api_key(&mut self, provider: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.delete_api_key(provider.clone()).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.agent_message = Some((true, format!("已删除 {provider} 的 API Key")));
                        view.load_agent(cx);
                    }
                    Err(e) => view.agent_message = Some((false, format!("删除失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Skills ────────────────────────────────────────────────────────────

    fn load_skills(&mut self, cx: &mut Context<Self>) {
        self.skills_loading = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.skills().await;
            let _ = this.update(cx, |view, cx| {
                view.skills_loading = false;
                match res {
                    Ok(value) => {
                        view.skills = value.as_array().cloned().unwrap_or_default();
                        view.skills_error = None;
                    }
                    Err(e) => view.skills_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_skill_editor(
        &mut self,
        existing: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, description, content, disable) = match &existing {
            Some(v) => (
                v.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                v.get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                v.get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                v.get("disable_model_invocation")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
            None => (String::new(), String::new(), String::new(), false),
        };
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("技能名称（小写字母/数字/-）")
                .default_value(name.clone())
        });
        let desc_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("一句话描述")
                .default_value(description.clone())
        });
        let content_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("SKILL.md 正文（Markdown）")
                .default_value(content.clone())
                .auto_grow(8, 20)
        });
        let name_sub = cx.subscribe_in(&name_input, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let desc_sub = cx.subscribe_in(&desc_input, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let content_sub =
            cx.subscribe_in(&content_input, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let original_name = existing
            .as_ref()
            .and_then(|v| v.get("name").and_then(Value::as_str))
            .map(str::to_string);
        let scope = existing
            .as_ref()
            .and_then(|v| v.get("scope").and_then(Value::as_str))
            .unwrap_or("user")
            .to_string();
        let file_path = existing
            .as_ref()
            .and_then(|v| v.get("file_path").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let readonly = existing.is_some() && scope != "user";
        self.skill_editor = Some(SkillEditor {
            original_name,
            scope,
            file_path,
            readonly,
            name: name_input,
            description: desc_input,
            content: content_input,
            disable_invocation: disable,
            baseline_name: name.clone(),
            baseline_description: description.clone(),
            baseline_content: content.clone(),
            baseline_disable_invocation: disable,
        });
        self._subs.push(name_sub);
        self._subs.push(desc_sub);
        self._subs.push(content_sub);
        self.skill_tab = "manifest";
        self.skills_message = None;
        self.skill_saving = false;
        cx.notify();
    }

    fn request_skill_editor(
        &mut self,
        existing: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty = self
            .skill_editor
            .as_ref()
            .is_some_and(|editor| editor.is_dirty(cx));
        if dirty {
            let weak = cx.weak_entity();
            let next = existing.clone();
            window.open_alert_dialog(cx, move |alert, _, _| {
                let weak_ok = weak.clone();
                let next_ok = next.clone();
                alert
                    .title("放弃未保存的更改？")
                    .description(SharedString::from(
                        "当前技能有未保存的修改，切换后会丢失这些内容。",
                    ))
                    .ok_text("放弃更改")
                    .cancel_text("继续编辑")
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| {
                        if let Some(root) = weak_ok.clone().upgrade() {
                            root.update(cx, |this, cx| {
                                this.open_skill_editor(next_ok.clone(), window, cx);
                            });
                        }
                        true
                    })
            });
            return;
        }
        self.open_skill_editor(existing, window, cx);
    }

    fn request_close_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = self
            .skill_editor
            .as_ref()
            .is_some_and(|editor| editor.is_dirty(cx));
        if dirty {
            let weak = cx.weak_entity();
            window.open_alert_dialog(cx, move |alert, _, _| {
                let weak_ok = weak.clone();
                alert
                    .title("放弃未保存的更改？")
                    .description(SharedString::from(
                        "当前技能有未保存的修改，关闭后会丢失这些内容。",
                    ))
                    .ok_text("放弃更改")
                    .cancel_text("继续编辑")
                    .show_cancel(true)
                    .on_ok(move |_, _, cx| {
                        if let Some(root) = weak_ok.clone().upgrade() {
                            root.update(cx, |this, cx| {
                                this.skill_editor = None;
                                this.skill_saving = false;
                                this.skills_message = None;
                                cx.notify();
                            });
                        }
                        true
                    })
            });
            return;
        }
        self.skill_editor = None;
        self.skills_message = None;
        cx.notify();
    }

    pub(crate) fn try_save_skill_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &self.skill_editor else {
            return false;
        };
        if editor.readonly || self.skill_saving || !editor.is_dirty(cx) {
            return false;
        }
        self.save_skill(cx);
        true
    }

    fn save_skill(&mut self, cx: &mut Context<Self>) {
        if self.skill_saving {
            return;
        }
        let Some(editor) = &self.skill_editor else {
            return;
        };
        if editor.readonly {
            self.skills_message = Some((false, "只读技能不能在这里保存".into()));
            cx.notify();
            return;
        }
        if !editor.is_dirty(cx) {
            return;
        }
        let name = editor.name.read(cx).value().trim().to_string();
        let description = editor
            .description
            .read(cx)
            .value()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let content = editor.content.read(cx).value().to_string();
        let disable = editor.disable_invocation;
        let original_name = editor.original_name.clone();
        if name.is_empty() {
            self.skills_message = Some((false, "请填写技能名称".into()));
            cx.notify();
            return;
        }
        if original_name.is_none() {
            if name.len() > 64 {
                self.skills_message = Some((false, "技能名称不能超过 64 个字符".into()));
                cx.notify();
                return;
            }
            let valid = !name.starts_with('-')
                && !name.ends_with('-')
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
            if !valid {
                self.skills_message = Some((
                    false,
                    "名称只能使用小写字母、数字和连字符，且不能以连字符开头或结尾".into(),
                ));
                cx.notify();
                return;
            }
            if self
                .skills
                .iter()
                .any(|skill| skill.get("name").and_then(Value::as_str) == Some(name.as_str()))
            {
                self.skills_message = Some((false, "已存在同名技能，请换一个名称".into()));
                cx.notify();
                return;
            }
        }
        if description.is_empty() {
            self.skills_message = Some((false, "请填写技能描述".into()));
            cx.notify();
            return;
        }
        if description.chars().count() > 1024 {
            self.skills_message = Some((false, "技能描述不能超过 1024 个字符".into()));
            cx.notify();
            return;
        }
        self.skill_saving = true;
        self.skills_message = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            if let Some(old_name) = original_name {
                if old_name != name {
                    let _ = backend.delete_skill(old_name).await;
                }
            }
            let res = backend
                .save_skill(name.clone(), description.clone(), content.clone(), disable)
                .await;
            let _ = this.update(cx, |view, cx| {
                view.skill_saving = false;
                match res {
                    Ok(_) => {
                        view.skills_message = Some((true, format!("技能「{name}」已保存")));
                        if let Some(editor) = &mut view.skill_editor {
                            editor.original_name = Some(name.clone());
                            editor.scope = "user".into();
                            editor.readonly = false;
                            editor.file_path.clear();
                            editor.mark_clean(cx);
                        }
                        view.load_skills(cx);
                    }
                    Err(e) => view.skills_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_delete_skill(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        let del_name = name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak_ok = weak.clone();
            let del_name_ok = del_name.clone();
            alert
                .title("删除技能")
                .description(SharedString::from(format!(
                    "删除会连同技能目录一起移除技能「{del_name}」中的 SKILL.md 与附带文件，无法恢复。"
                )))
                .ok_text("确认删除")
                .cancel_text("取消")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    if let Some(root) = weak_ok.clone().upgrade() {
                        root.update(cx, |this, cx| {
                            this.delete_skill(del_name_ok.clone(), cx);
                        });
                    }
                    true
                })
        });
    }

    fn delete_skill(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.delete_skill(name.clone()).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.skills_message = Some((true, format!("技能「{name}」已删除")));
                        if view
                            .skill_editor
                            .as_ref()
                            .and_then(|editor| editor.original_name.as_deref())
                            == Some(name.as_str())
                        {
                            view.skill_editor = None;
                        }
                        view.load_skills(cx);
                    }
                    Err(e) => view.skills_message = Some((false, format!("删除失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Extensions ────────────────────────────────────────────────────────

    fn load_extensions(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.extensions().await;
            let _ = this.update(cx, |view, cx| {
                view.ext_loaded = true;
                match res {
                    Ok(value) => {
                        view.extensions = value.as_array().cloned().unwrap_or_default();
                        view.ext_error = None;
                    }
                    Err(e) => view.ext_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_extension(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.update_extension(id.clone(), enabled).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(value) => {
                        view.extensions = value.as_array().cloned().unwrap_or_default();
                        view.ext_message = Some((
                            true,
                            format!("扩展「{id}」已{}", if enabled { "启用" } else { "停用" }),
                        ));
                    }
                    Err(e) => view.ext_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_extension_setting(&mut self, cx: &mut Context<Self>) {
        let Some((ext_id, key, _label, _old)) = self.ext_setting_edit.clone() else {
            return;
        };
        let value = self.ext_setting_input.read(cx).value().to_string();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend
                .update_extension_setting(ext_id.clone(), key.clone(), value)
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(value) => {
                        view.extensions = value.as_array().cloned().unwrap_or_default();
                        view.ext_setting_edit = None;
                        view.ext_message = Some((true, format!("已保存设置 {key}")));
                    }
                    Err(e) => view.ext_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Social ────────────────────────────────────────────────────────────

    fn save_social_value(
        &mut self,
        section: &'static str,
        key: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend
                .set_config_value(section.into(), key.into(), value)
                .await;
            let config = if res.is_ok() {
                backend.app_config().await.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.social_message = Some((true, format!("已保存 {section}.{key}")));
                        view.apply_config(config);
                    }
                    Err(e) => view.social_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_social_bool(
        &mut self,
        section: &'static str,
        key: &'static str,
        value: bool,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend
                .set_config_bool(section.into(), key.into(), value)
                .await;
            let config = if res.is_ok() {
                backend.app_config().await.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.social_message = Some((true, format!("已保存 {section}.{key}")));
                        view.apply_config(config);
                    }
                    Err(e) => view.social_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_telegram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.tg_token.read(cx).value().trim().to_string();
        let chat = self.tg_chat.read(cx).value().trim().to_string();
        let streaming = self.tg_streaming;
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut last_error = None;
            let mut saved_any = false;
            if !token.is_empty() {
                match backend
                    .set_config_value("social.telegram".into(), "bot_token".into(), token)
                    .await
                {
                    Ok(_) => saved_any = true,
                    Err(e) => last_error = Some(e),
                }
            }
            if !chat.is_empty() {
                match backend
                    .set_config_value("social.telegram".into(), "chat_id".into(), chat)
                    .await
                {
                    Ok(_) => saved_any = true,
                    Err(e) => last_error = Some(e),
                }
            }
            let _ = backend
                .set_config_bool("social.telegram".into(), "streaming".into(), streaming)
                .await;
            let res = match last_error {
                Some(e) => Err(e),
                None => Ok(()),
            };
            let config = if res.is_ok() {
                backend.app_config().await.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = this.update_in(cx, |view, window, cx| {
                match res {
                    Ok(_) => {
                        view.social_message = Some((
                            true,
                            if saved_any {
                                "Telegram 配置已保存".into()
                            } else {
                                "已保存流式开关".into()
                            },
                        ));
                        view.tg_token
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.tg_chat.update(cx, |s, cx| s.set_value("", window, cx));
                        view.apply_config(config);
                    }
                    Err(e) => view.social_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_discord(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.dc_token.read(cx).value().trim().to_string();
        let channel = self.dc_channel.read(cx).value().trim().to_string();
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut last_error = None;
            if !token.is_empty() {
                if let Err(e) = backend
                    .set_config_value("social.discord".into(), "bot_token".into(), token)
                    .await
                {
                    last_error = Some(e);
                }
            }
            if !channel.is_empty() {
                if let Err(e) = backend
                    .set_config_value("social.discord".into(), "channel_id".into(), channel)
                    .await
                {
                    last_error = Some(e);
                }
            }
            let config = if last_error.is_none() {
                backend.app_config().await.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = this.update_in(cx, |view, window, cx| {
                match last_error {
                    Some(e) => view.social_message = Some((false, format!("保存失败：{e}"))),
                    None => {
                        view.social_message = Some((true, "Discord 配置已保存".into()));
                        view.dc_token
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.dc_channel
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.apply_config(config);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_desktop_service(
        &mut self,
        kind: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if kind == "close_to_tray" {
            self.close_to_tray = enabled;
            self.save_social_bool("desktop", "close_to_tray", enabled, cx);
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.set_desktop_service(kind, enabled).await;
            let config = if res.is_ok() {
                backend.app_config().await.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.social_message = Some((true, format!("桌面服务 {kind} 已更新")));
                        view.apply_config(config);
                    }
                    Err(e) => view.social_message = Some((false, format!("更新失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── MCP ───────────────────────────────────────────────────────────────

    fn load_mcp(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.mcp_servers().await;
            let _ = this.update(cx, |view, cx| {
                view.mcp_loaded = true;
                match res {
                    Ok(value) => {
                        view.mcp_servers = value
                            .get("servers")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        view.mcp_errors = value
                            .get("errors")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        view.mcp_error = None;
                    }
                    Err(e) => view.mcp_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_mcp(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.toggle_mcp_server(name.clone()).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => view.load_mcp(cx),
                    Err(e) => view.mcp_message = Some((false, format!("切换失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_mcp_editor(
        &mut self,
        server: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mcp_message = None;
        self.mcp_test = None;
        match server {
            Some(server) => {
                let name = server
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let transport = server.get("transport").cloned().unwrap_or(Value::Null);
                let ttype = transport
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("stdio");
                self.mcp_transport = match ttype {
                    "http" => "http",
                    "sse" => "sse",
                    _ => "stdio",
                };
                let exposure = server
                    .get("exposure")
                    .and_then(Value::as_str)
                    .unwrap_or("direct");
                self.mcp_exposure = match exposure {
                    "hidden" => "hidden",
                    "deferred" | "codemode" => "deferred",
                    _ => "direct",
                };
                let command = transport
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args = transport
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let env = map_to_lines(transport.get("env"));
                let headers = map_to_lines(transport.get("headers"));
                let cwd = transport
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let url = transport
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.mcp_editing_original = Some(name.clone());
                self.mcp_name
                    .update(cx, |state, cx| state.set_value(name, window, cx));
                self.mcp_command
                    .update(cx, |state, cx| state.set_value(command, window, cx));
                self.mcp_args
                    .update(cx, |state, cx| state.set_value(args, window, cx));
                self.mcp_env
                    .update(cx, |state, cx| state.set_value(env, window, cx));
                self.mcp_headers
                    .update(cx, |state, cx| state.set_value(headers, window, cx));
                self.mcp_cwd
                    .update(cx, |state, cx| state.set_value(cwd, window, cx));
                self.mcp_url
                    .update(cx, |state, cx| state.set_value(url, window, cx));
            }
            None => {
                self.mcp_editing_original = None;
                self.mcp_transport = "stdio";
                self.mcp_exposure = "direct";
                self.mcp_name
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.mcp_command
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.mcp_args
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.mcp_env
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.mcp_headers
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.mcp_cwd
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.mcp_url
                    .update(cx, |state, cx| state.set_value("", window, cx));
            }
        }
        self.mcp_show_add = true;
        cx.notify();
    }

    fn confirm_delete_mcp(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        let del_name = name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak_ok = weak.clone();
            let del_name_ok = del_name.clone();
            alert
                .title("删除 MCP 服务器")
                .description(SharedString::from(format!(
                    "删除「{del_name}」后，之后新建的会话将无法再使用该服务器。"
                )))
                .ok_text("确认删除")
                .cancel_text("取消")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    if let Some(root) = weak_ok.clone().upgrade() {
                        root.update(cx, |this, cx| {
                            this.delete_mcp(del_name_ok.clone(), cx);
                        });
                    }
                    true
                })
        });
    }

    fn delete_mcp(&mut self, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.delete_mcp_server(name.clone()).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.mcp_message = Some((true, format!("已删除 {name}")));
                        if view.mcp_editing_original.as_deref() == Some(name.as_str()) {
                            view.mcp_editing_original = None;
                            view.mcp_show_add = false;
                        }
                        view.load_mcp(cx);
                    }
                    Err(e) => view.mcp_message = Some((false, format!("删除失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn test_mcp(&mut self, name: String, cx: &mut Context<Self>) {
        if self.mcp_testing.is_some() {
            return;
        }
        self.mcp_testing = Some(name.clone());
        self.mcp_test = None;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.test_mcp_server(name.clone()).await;
            let _ = this.update(cx, |view, cx| {
                view.mcp_testing = None;
                match res {
                    Ok(value) => {
                        let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
                        let count = value.get("toolCount").and_then(Value::as_u64).unwrap_or(0);
                        let duration = value.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
                        let text = if ok {
                            format!("连接成功：{count} 个工具，耗时 {duration} ms")
                        } else {
                            format!(
                                "连接失败：{}",
                                value
                                    .get("error")
                                    .and_then(Value::as_str)
                                    .unwrap_or("未知错误")
                            )
                        };
                        view.mcp_test = Some((name.clone(), ok, text));
                    }
                    Err(e) => view.mcp_test = Some((name.clone(), false, format!("测试失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mcp_saving {
            return;
        }
        let name = self.mcp_name.read(cx).value().trim().to_string();
        let transport = self.mcp_transport;
        let command = self.mcp_command.read(cx).value().trim().to_string();
        let args_text = self.mcp_args.read(cx).value().to_string();
        let env_text = self.mcp_env.read(cx).value().to_string();
        let headers_text = self.mcp_headers.read(cx).value().to_string();
        let cwd = self.mcp_cwd.read(cx).value().trim().to_string();
        let url = self.mcp_url.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.mcp_message = Some((false, "请填写服务器名称".into()));
            cx.notify();
            return;
        }
        if !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            self.mcp_message = Some((false, "名称仅支持字母、数字、下划线和连字符".into()));
            cx.notify();
            return;
        }
        let duplicate = self.mcp_servers.iter().any(|server| {
            server.get("name").and_then(Value::as_str) == Some(name.as_str())
                && self.mcp_editing_original.as_deref() != Some(name.as_str())
        });
        if duplicate {
            self.mcp_message = Some((false, "已存在同名服务器".into()));
            cx.notify();
            return;
        }
        let args: Vec<String> = args_text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        let env = lines_to_map(&env_text);
        let headers = lines_to_map(&headers_text);
        let transport_json = match transport {
            "stdio" => {
                if command.is_empty() {
                    self.mcp_message = Some((false, "请填写启动命令".into()));
                    cx.notify();
                    return;
                }
                let mut obj = json!({
                    "type": "stdio",
                    "command": command,
                    "args": args,
                    "env": env,
                });
                if !cwd.is_empty() {
                    obj["cwd"] = Value::String(cwd);
                }
                obj
            }
            "http" => {
                if url.is_empty() {
                    self.mcp_message = Some((false, "请填写 URL".into()));
                    cx.notify();
                    return;
                }
                json!({"type": "http", "url": url, "headers": headers})
            }
            _ => {
                if url.is_empty() {
                    self.mcp_message = Some((false, "请填写 URL".into()));
                    cx.notify();
                    return;
                }
                json!({"type": "sse", "url": url, "headers": headers})
            }
        };
        let exposure = self.mcp_exposure;
        let enabled = self
            .mcp_editing_original
            .as_ref()
            .and_then(|original| {
                self.mcp_servers.iter().find(|server| {
                    server.get("name").and_then(Value::as_str) == Some(original.as_str())
                })
            })
            .and_then(|server| server.get("enabled").and_then(Value::as_bool))
            .unwrap_or(true);
        let payload = json!({
            "name": name,
            "enabled": enabled,
            "transport": transport_json,
            "exposure": exposure,
        });
        let editing_original = self.mcp_editing_original.clone();
        let backend = self.backend.clone();
        self.mcp_saving = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = match editing_original.clone() {
                Some(original) => backend.update_mcp_server(original, payload).await,
                None => backend.add_mcp_server(payload).await,
            };
            let _ = this.update_in(cx, |view, window, cx| {
                view.mcp_saving = false;
                match res {
                    Ok(_) => {
                        let verb = if editing_original.is_some() {
                            "已更新"
                        } else {
                            "已添加"
                        };
                        view.mcp_message = Some((true, format!("{verb} {name}")));
                        view.mcp_name
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_command
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_args
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_env.update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_headers
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_cwd.update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_url.update(cx, |s, cx| s.set_value("", window, cx));
                        view.mcp_show_add = false;
                        view.mcp_editing_original = None;
                        view.load_mcp(cx);
                    }
                    Err(e) => view.mcp_message = Some((false, format!("保存失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Cache / About ─────────────────────────────────────────────────────

    fn load_cache(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.cache_stats().await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(v) => {
                        view.cache_stats = Some(v);
                    }
                    Err(e) => view.cache_message = Some((false, format!("加载失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_clear_cache(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let total = self
            .cache_stats
            .as_ref()
            .and_then(|stats| stats.get("totalBytes").and_then(Value::as_u64))
            .unwrap_or(0);
        let weak = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak_ok = weak.clone();
            alert
                .title("清除临时缓存？")
                .description(SharedString::from(format!(
                    "将删除行情接口缓存、附件落盘缓存、临时文件与历史图片缓存，共 {}。会话记录、角色与模拟盘数据不会被删除。",
                    format::format_file_size(total)
                )))
                .ok_text("确认清除")
                .cancel_text("取消")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    if let Some(root) = weak_ok.clone().upgrade() {
                        root.update(cx, |this, cx| this.clear_cache(cx));
                    }
                    true
                })
        });
    }

    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.clear_cache().await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(value) => {
                        let freed = value.get("freedBytes").and_then(Value::as_u64).unwrap_or(0);
                        let removed = value
                            .get("removedFiles")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let entries = value
                            .get("httpCacheEntries")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        view.cache_message = Some((
                            true,
                            format!(
                                "已清理 {removed} 个文件与 {entries} 条接口缓存，释放 {}",
                                format::format_file_size(freed)
                            ),
                        ));
                        view.load_cache(cx);
                    }
                    Err(e) => view.cache_message = Some((false, format!("清理失败：{e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_about(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.about().await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(v) => {
                        view.about = Some(v);
                        view.about_error = None;
                    }
                    Err(e) => view.about_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Rendering ─────────────────────────────────────────────────────────

    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let menu = |tabs: &[SettingsTab], weak: &gpui::WeakEntity<Self>| -> SidebarMenu {
            let items = tabs.iter().map(|tab| {
                let tab = *tab;
                let weak_click = weak.clone();
                SidebarMenuItem::new(tab.label())
                    .id(SharedString::from(format!("settings-tab-{}", tab.label())))
                    .icon(tab.icon())
                    .active(self.active_tab == tab)
                    .on_click(move |_, _, cx| {
                        if let Some(root) = weak_click.upgrade() {
                            root.update(cx, |this, cx| this.set_tab(tab, cx));
                        }
                    })
            });
            SidebarMenu::new().children(items)
        };
        let prefs_group = SidebarGroup::new("偏好").child(menu(
            &[
                SettingsTab::Appearance,
                SettingsTab::Layouts,
                SettingsTab::Social,
            ],
            &weak,
        ));
        let agent_group = SidebarGroup::new("Agent").child(menu(
            &[
                SettingsTab::Agent,
                SettingsTab::Skills,
                SettingsTab::Extensions,
                SettingsTab::Mcp,
            ],
            &weak,
        ));
        let system_group =
            SidebarGroup::new("系统").child(menu(&[SettingsTab::Cache, SettingsTab::About], &weak));

        Sidebar::new("settings-sidebar")
            .collapsible(SidebarCollapsible::None)
            .w(px(184.))
            .header(
                SidebarHeader::new()
                    .px(px(14.))
                    .py(px(12.))
                    .child(div().text_xl().font_semibold().child("设置")),
            )
            .child(prefs_group)
            .child(agent_group)
            .child(system_group)
            .into_any_element()
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let dark = theme::is_dark(cx);
        let card = |is_dark: bool, label: &'static str, cx: &mut Context<Self>| -> AnyElement {
            let selected = dark == is_dark;
            let preview_bg: gpui::Hsla = if is_dark {
                theme::color(0x26_26_24)
            } else {
                theme::color(0xFA_F9_F5)
            };
            let preview_fg: gpui::Hsla = if is_dark {
                theme::color(0xE8_E6_E1)
            } else {
                theme::color(0x1F_1E_1D)
            };
            div()
                .id(SharedString::from(format!("theme-card-{label}")))
                .w(px(170.))
                .p(px(8.))
                .rounded(px(8.))
                .border_2()
                .border_color(if selected { c.primary } else { c.border })
                .cursor_pointer()
                .on_click(cx.listener(move |_this, _, _, cx| {
                    theme::set_theme(
                        if is_dark {
                            gpui_kit::component::ThemeMode::Dark
                        } else {
                            gpui_kit::component::ThemeMode::Light
                        },
                        cx,
                    );
                    let mut prefs = UiPrefs::load();
                    prefs.theme = if is_dark { "dark" } else { "light" }.into();
                    prefs.save();
                }))
                .child(
                    v_flex()
                        .w_full()
                        .h(px(86.))
                        .p(px(10.))
                        .gap(px(6.))
                        .rounded(px(6.))
                        .bg(preview_bg)
                        .child(
                            h_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::color(0xFF_5F_57)),
                                )
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::color(0xFE_BC_2E)),
                                )
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::color(0x28_C8_40)),
                                ),
                        )
                        .child(div().w(px(90.)).h(px(6.)).rounded(px(3.)).bg(preview_fg))
                        .child(
                            div()
                                .w(px(120.))
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(preview_fg)
                                .opacity(0.5),
                        )
                        .child(
                            div()
                                .w(px(70.))
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(preview_fg)
                                .opacity(0.35),
                        ),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .text_sm()
                        .when(selected, |this| this.font_medium())
                        .child(label),
                )
                .into_any_element()
        };
        v_flex()
            .gap(px(14.))
            .child(div().text_sm().font_medium().child("主题"))
            .child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("暖灰极简风格：低饱和中性底 + 单一暖杏强调色 + 细描边分层。"),
            )
            .child(
                h_flex()
                    .gap(px(12.))
                    .child(card(false, "浅色", cx))
                    .child(card(true, "深色", cx)),
            )
            .into_any_element()
    }

    fn refresh_export_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        let json = self
            .layout
            .read(cx)
            .export_layouts_json(self.layout_export_all);
        self.layout_export_text
            .update(cx, |state, cx| state.set_value(json, window, cx));
    }

    fn render_layouts(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let model = self.layout.read(cx);
        let layouts = model.layouts.clone();
        let active_id = model.active_id.clone();
        let preset_kinds = model.preset_kinds.clone();
        let preset_symbols = model.preset_symbols.clone();
        let custom_count = layouts.iter().filter(|layout| !layout.builtin).count();

        let header =
            h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(div().text_sm().font_medium().child("工作区布局"))
                        .child(div().text_xs().text_color(c.muted_fg).child(
                            "把工作台拆成任意分屏；面板宽度只保存在本机，布局结构随快照同步。",
                        )),
                )
                .child(div().flex_1())
                .child(
                    Button::new("layout-new")
                        .outline()
                        .small()
                        .icon(IconName::Plus)
                        .label("新建布局")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.layout.update(cx, |model, cx| {
                                model.create_blank_layout(cx);
                            });
                            this.layout_transfer = None;
                            this.layout_transfer_message = None;
                            cx.emit(OpenWorkspace);
                        })),
                )
                .child(
                    Button::new("layout-import-open")
                        .ghost()
                        .small()
                        .icon(IconName::Upload)
                        .label("导入")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.layout_transfer = Some(LayoutTransferMode::Import);
                            this.layout_transfer_message = None;
                            this.layout_import_text
                                .update(cx, |state, cx| state.set_value("", window, cx));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("layout-export-open")
                        .ghost()
                        .small()
                        .icon(IconName::Download)
                        .label("导出")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.layout_transfer = Some(LayoutTransferMode::Export);
                            this.layout_transfer_message = None;
                            this.layout_export_all = false;
                            this.refresh_export_text(window, cx);
                            cx.notify();
                        })),
                );

        let mut rows: Vec<AnyElement> = Vec::new();
        for (layout_index, layout) in layouts.iter().cloned().enumerate() {
            let id = layout.id.clone();
            let name = layout.name.clone();
            let builtin = layout.builtin;
            let is_active = id == active_id;
            let renaming = self.layout_renaming.as_deref() == Some(id.as_str());
            let has_overrides = preset_kinds
                .get(&id)
                .map(|entries| !entries.is_empty())
                .unwrap_or(false)
                || preset_symbols
                    .get(&id)
                    .map(|entries| !entries.is_empty())
                    .unwrap_or(false);
            let icon = match id.as_str() {
                "review" => IconName::LayoutPanelLeft,
                "ledger" => IconName::Wallet,
                _ => IconName::LayoutGrid,
            };
            let mut row = h_flex()
                .w_full()
                .gap(px(10.))
                .items_center()
                .px(px(12.))
                .py(px(10.))
                .border_b_1()
                .border_color(c.hairline)
                .child(Icon::new(icon).size(px(16.)).text_color(if is_active {
                    c.primary
                } else {
                    c.muted_fg
                }));

            if renaming {
                let save_id = id.clone();
                let cancel_id = id.clone();
                row = row
                    .child(Input::new(&self.layout_rename).small().w(px(220.)))
                    .child(div().flex_1())
                    .child(
                        Button::new("layout-rename-save")
                            .primary()
                            .xsmall()
                            .label("保存")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let value = this.layout_rename.read(cx).value().to_string();
                                this.layout.update(cx, |model, cx| {
                                    model.rename_layout(&save_id, value, cx);
                                });
                                this.layout_renaming = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("layout-rename-cancel")
                            .ghost()
                            .xsmall()
                            .label("取消")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = &cancel_id;
                                this.layout_renaming = None;
                                cx.notify();
                            })),
                    );
                rows.push(row.into_any_element());
                continue;
            }

            row = row.child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().text_sm().font_medium().child(name.clone()))
                            .when(is_active, |this| {
                                this.child(
                                    Icon::new(IconName::Check)
                                        .size(px(13.))
                                        .text_color(c.primary),
                                )
                            }),
                    )
                    .child(div().text_xs().text_color(c.muted_fg).child(if builtin {
                        "内置布局"
                    } else {
                        "自定义布局"
                    })),
            );

            let mac = cx.platform_info().is_mac();
            let combo = self.shortcuts.read(cx).combo_for(&id, layout_index, mac);
            let custom_shortcut = self.shortcuts.read(cx).is_custom(&id);
            let recording = self.shortcuts.read(cx).recording.as_deref() == Some(id.as_str());
            let shortcut_error = if recording {
                self.shortcuts.read(cx).recording_error.clone()
            } else {
                None
            };
            let chip_label = if recording {
                "按下快捷键…".to_string()
            } else {
                combo
                    .as_deref()
                    .map(format_combo)
                    .unwrap_or_else(|| "无".into())
            };
            let rec_id = id.clone();
            row = row.child(
                Button::new(SharedString::from(format!("layout-shortcut-{id}")))
                    .ghost()
                    .xsmall()
                    .when(recording || custom_shortcut, |button| button.outline())
                    .label(chip_label)
                    .tooltip(if recording {
                        "按下新的组合键（Esc 取消，Backspace 清除）"
                    } else {
                        "点击修改快捷键"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shortcuts.update(cx, |model, cx| {
                            model.start_recording(rec_id.clone(), cx);
                        });
                    })),
            );
            if custom_shortcut && !recording {
                let reset_id = id.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("layout-shortcut-reset-{id}")))
                        .ghost()
                        .xsmall()
                        .label("恢复")
                        .tooltip("恢复默认快捷键")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shortcuts.update(cx, |model, cx| {
                                model.reset_combo(&reset_id, cx);
                            });
                        })),
                );
            }
            if let Some(err) = shortcut_error {
                row = row.child(div().text_xs().text_color(c.danger).child(err));
            }

            if !is_active {
                let use_id = id.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("layout-use-{id}")))
                        .ghost()
                        .xsmall()
                        .label("使用")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.layout
                                .update(cx, |model, cx| model.set_active(use_id.clone(), cx));
                            cx.emit(OpenWorkspace);
                        })),
                );
            }

            let edit_id = id.clone();
            row = row.child(
                Button::new(SharedString::from(format!("layout-edit-{id}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Pencil)
                    .label(if builtin {
                        "克隆并编辑"
                    } else {
                        "编辑结构"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.layout.update(cx, |model, cx| {
                            model.start_editing(&edit_id, cx);
                        });
                        cx.emit(OpenWorkspace);
                    })),
            );

            if !builtin {
                let rename_id = id.clone();
                let rename_name = name.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("layout-rename-{id}")))
                        .ghost()
                        .xsmall()
                        .label("重命名")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.layout_renaming = Some(rename_id.clone());
                            this.layout_rename.update(cx, |state, cx| {
                                state.set_value(rename_name.clone(), window, cx);
                                state.focus(window, cx);
                            });
                            cx.notify();
                        })),
                );
                let del_id = id.clone();
                let del_name = name.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("layout-delete-{id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Trash)
                        .tooltip("删除布局")
                        .on_click(cx.listener(move |_this, _, window, cx| {
                            let weak = cx.weak_entity();
                            let del_id = del_id.clone();
                            let del_name = del_name.clone();
                            window.open_alert_dialog(cx, move |alert, _, _| {
                                let weak_ok = weak.clone();
                                let del_id = del_id.clone();
                                alert
                                    .title("删除布局")
                                    .description(SharedString::from(format!(
                                        "将删除布局「{del_name}」及其自定义面板结构，操作不可恢复。"
                                    )))
                                    .ok_text("确认删除")
                                    .cancel_text("取消")
                                    .show_cancel(true)
                                    .on_ok(move |_, _, cx| {
                                        if let Some(root) = weak_ok.clone().upgrade() {
                                            root.update(cx, |this, cx| {
                                                this.layout.update(cx, |model, cx| {
                                                    model.delete_layout(&del_id, cx);
                                                });
                                            });
                                        }
                                        true
                                    })
                            });
                        })),
                );
            }

            if builtin && has_overrides {
                let reset_id = id.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("layout-reset-{id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::RotateCcw)
                        .tooltip("恢复默认内容")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.layout.update(cx, |model, cx| {
                                model.reset_preset(&reset_id, cx);
                            });
                        })),
                );
            }
            rows.push(row.into_any_element());
        }

        let list = GroupBox::new()
            .outline()
            .title(div().text_sm().font_medium().child("布局列表"))
            .content_style(StyleRefinement::default().p_0())
            .child(v_flex().w_full().children(rows));

        let mut transfer_panel: Option<AnyElement> = None;
        match self.layout_transfer {
            Some(LayoutTransferMode::Import) => {
                let import_value = self.layout_import_text.read(cx).value().to_string();
                let mut content = v_flex()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("粘贴布局 JSON，导入后自动切换到新布局。"),
                    )
                    .child(Textarea::new(&self.layout_import_text).h(px(220.)).w_full());
                if let Some((ok, msg)) = &self.layout_transfer_message {
                    let alert = if *ok {
                        Alert::success("layout-transfer-msg", msg.clone())
                    } else {
                        Alert::error("layout-transfer-msg", msg.clone())
                    };
                    content = content.child(alert.small());
                }
                content = content.child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            Button::new("layout-import-file")
                                .ghost()
                                .small()
                                .icon(IconName::Upload)
                                .label("选择文件")
                                .on_click(cx.listener(|_this, _, window, cx| {
                                    let rx = cx.prompt_for_paths(PathPromptOptions {
                                        files: true,
                                        directories: false,
                                        multiple: false,
                                        prompt: Some("选择布局 JSON".into()),
                                    });
                                    cx.spawn_in(window, async move |this, cx| {
                                        let result = rx.await;
                                        let _ =
                                            this.update_in(cx, |view, window, cx| match result {
                                                Ok(Ok(Some(paths))) => {
                                                    if let Some(path) = paths.first() {
                                                        match std::fs::read_to_string(path) {
                                                            Ok(text) => {
                                                                view.layout_import_text.update(
                                                                    cx,
                                                                    |state, cx| {
                                                                        state.set_value(
                                                                            text, window, cx,
                                                                        )
                                                                    },
                                                                );
                                                                view.layout_transfer_message = None;
                                                            }
                                                            Err(e) => {
                                                                view.layout_transfer_message =
                                                                    Some((
                                                                        false,
                                                                        format!(
                                                                            "读取文件失败：{e}"
                                                                        ),
                                                                    ))
                                                            }
                                                        }
                                                    }
                                                    cx.notify();
                                                }
                                                Ok(Err(e)) => {
                                                    view.layout_transfer_message =
                                                        Some((false, format!("选择文件失败：{e}")));
                                                    cx.notify();
                                                }
                                                _ => {}
                                            });
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            Button::new("layout-import-confirm")
                                .primary()
                                .small()
                                .label("导入")
                                .disabled(import_value.trim().is_empty())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let text = this.layout_import_text.read(cx).value().to_string();
                                    let result = this.layout.update(cx, |model, cx| {
                                        model.import_layouts_json(&text, cx)
                                    });
                                    match result {
                                        Ok(count) => {
                                            this.layout_transfer_message =
                                                Some((true, format!("已导入 {count} 个布局")));
                                            this.layout_transfer = None;
                                            this.layout_import_text.update(cx, |state, cx| {
                                                state.set_value("", window, cx);
                                            });
                                            cx.emit(OpenWorkspace);
                                        }
                                        Err(e) => {
                                            this.layout_transfer_message = Some((false, e));
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("layout-import-cancel")
                                .ghost()
                                .small()
                                .label("取消")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.layout_transfer = None;
                                    this.layout_transfer_message = None;
                                    cx.notify();
                                })),
                        ),
                );
                transfer_panel = Some(
                    GroupBox::new()
                        .outline()
                        .title(div().text_sm().font_medium().child("导入布局"))
                        .content_style(StyleRefinement::default().p_3())
                        .child(content)
                        .into_any_element(),
                );
            }
            Some(LayoutTransferMode::Export) => {
                let mut content = v_flex().w_full().gap(px(8.)).child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("复制 JSON 发给别人，在「导入布局」里粘贴即可。"),
                );
                if custom_count > 0 {
                    let selected_idx = if self.layout_export_all { 1 } else { 0 };
                    content = content.child(
                        ToggleGroup::new("layout-export-scope")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("导出范围")
                            .child(
                                Toggle::new("layout-export-current")
                                    .label("当前布局")
                                    .checked(selected_idx == 0),
                            )
                            .child(
                                Toggle::new("layout-export-all")
                                    .label(format!("全部自定义（{custom_count}）"))
                                    .checked(selected_idx == 1),
                            )
                            .on_click(cx.listener(|this, checked: &Vec<bool>, window, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.layout_export_all = idx == 1;
                                    this.refresh_export_text(window, cx);
                                    cx.notify();
                                }
                            })),
                    );
                }
                content = content.child(
                    Textarea::new(&self.layout_export_text)
                        .readonly(true)
                        .h(px(220.))
                        .w_full(),
                );
                if let Some((ok, msg)) = &self.layout_transfer_message {
                    let alert = if *ok {
                        Alert::success("layout-transfer-msg", msg.clone())
                    } else {
                        Alert::error("layout-transfer-msg", msg.clone())
                    };
                    content = content.child(alert.small());
                }
                content = content.child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            Button::new("layout-export-save")
                                .ghost()
                                .small()
                                .icon(IconName::Download)
                                .label("保存为文件")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let dir = crate::storage::data_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let json = this
                                        .layout
                                        .read(cx)
                                        .export_layouts_json(this.layout_export_all);
                                    let suggested = if this.layout_export_all {
                                        "openatrading-layouts.json".to_string()
                                    } else {
                                        let name =
                                            this.layout.read(cx).active_layout().name.clone();
                                        let safe: String = name
                                            .chars()
                                            .map(|ch| {
                                                if ch.is_ascii_alphanumeric()
                                                    || ch == '-'
                                                    || ch == '_'
                                                {
                                                    ch
                                                } else {
                                                    '_'
                                                }
                                            })
                                            .collect();
                                        format!("openatrading-layout-{safe}.json")
                                    };
                                    let rx = cx.prompt_for_new_path(&dir, Some(suggested.as_str()));
                                    cx.spawn_in(window, async move |this, cx| {
                                        let result = rx.await;
                                        let _ =
                                            this.update_in(cx, |view, _window, cx| match result {
                                                Ok(Ok(Some(path))) => {
                                                    match std::fs::write(&path, json) {
                                                        Ok(()) => {
                                                            view.layout_transfer_message = Some((
                                                                true,
                                                                format!(
                                                                    "已保存到 {}",
                                                                    path.display()
                                                                ),
                                                            ));
                                                        }
                                                        Err(e) => {
                                                            view.layout_transfer_message = Some((
                                                                false,
                                                                format!("保存失败：{e}"),
                                                            ));
                                                        }
                                                    }
                                                    cx.notify();
                                                }
                                                Ok(Err(e)) => {
                                                    view.layout_transfer_message =
                                                        Some((false, format!("保存失败：{e}")));
                                                    cx.notify();
                                                }
                                                _ => {}
                                            });
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            Button::new("layout-export-copy")
                                .primary()
                                .small()
                                .icon(IconName::Copy)
                                .label("复制 JSON")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let json = this
                                        .layout
                                        .read(cx)
                                        .export_layouts_json(this.layout_export_all);
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(json));
                                    this.layout_transfer_message =
                                        Some((true, "已复制到剪贴板".into()));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("layout-export-close")
                                .ghost()
                                .small()
                                .label("关闭")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.layout_transfer = None;
                                    this.layout_transfer_message = None;
                                    cx.notify();
                                })),
                        ),
                );
                transfer_panel = Some(
                    GroupBox::new()
                        .outline()
                        .title(div().text_sm().font_medium().child("导出布局"))
                        .content_style(StyleRefinement::default().p_3())
                        .child(content)
                        .into_any_element(),
                );
            }
            None => {}
        }

        v_flex()
            .w_full()
            .gap(px(12.))
            .child(header)
            .when_some(transfer_panel, |this, panel| this.child(panel))
            .child(list)
            .child(
                v_flex()
                    .gap(px(2.))
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("· 面板宽度属于这台机器，不同步；结构、内容、固定标的与当前布局会写入布局快照。")
                    .child("· 工作台里每格右上角可以放大到全屏、切换内容；编辑结构时可左右/上下拆分或删除面板。"),
            )
            .into_any_element()
    }

    fn render_agent(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if !self.agent_loaded {
            return loading_block("加载模型配置…", c);
        }
        let provider = self
            .agent_settings
            .get("defaultProvider")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let model = self
            .agent_settings
            .get("defaultModel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let thinking = self
            .agent_settings
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let providers = self
            .agent_models
            .get("providers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(div().text_sm().font_medium().child("默认模型"))
                        .child(div().text_xs().text_color(c.muted_fg).child(format!(
                            "当前：{} / {} · 思考级别 {}",
                            if provider.is_empty() {
                                "未设置"
                            } else {
                                &provider
                            },
                            if model.is_empty() {
                                "未设置"
                            } else {
                                &model
                            },
                            if thinking.is_empty() {
                                "默认"
                            } else {
                                &thinking
                            },
                        ))),
                )
                .when_some(self.agent_error.clone(), |this, err| {
                    this.child(div().text_xs().text_color(c.danger).child(err))
                })
                .into_any_element(),
        );

        for p in providers.iter() {
            let pname = p
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let models = p
                .get("models")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let any_available = models
                .iter()
                .any(|m| m.get("available").and_then(Value::as_bool).unwrap_or(false));
            if !any_available && pname != provider {
                continue;
            }
            let mut model_buttons: Vec<AnyElement> = Vec::new();
            for m in models {
                let mid = m
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mname = m
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&mid)
                    .to_string();
                let available = m.get("available").and_then(Value::as_bool).unwrap_or(false);
                let selected = provider == pname && model == mid;
                let provider_for_click = pname.clone();
                let model_for_click = mid.clone();
                model_buttons.push(
                    h_flex()
                        .id(SharedString::from(format!("agent-model-{pname}-{mid}")))
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .when(selected, |this| this.bg(c.hover))
                        .cursor_pointer()
                        .hover(|s| s.bg(c.hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_agent_settings(
                                Some(provider_for_click.clone()),
                                Some(model_for_click.clone()),
                                None,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .when(selected, |this| this.text_color(c.primary).font_medium())
                                .text_sm()
                                .child(mname),
                        )
                        .child(div().text_xs().text_color(c.muted_fg).child(mid.clone()))
                        .when(!available, |this| {
                            this.child(chip("未配置 Key", c.warning, c.muted))
                        })
                        .when(selected, |this| {
                            this.child(div().text_xs().text_color(c.primary).child("当前"))
                        })
                        .into_any_element(),
                );
            }
            if model_buttons.is_empty() {
                continue;
            }
            children.push(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .px(px(8.))
                            .pt(px(6.))
                            .text_xs()
                            .font_medium()
                            .text_color(c.muted_fg)
                            .child(pname.clone()),
                    )
                    .children(model_buttons)
                    .into_any_element(),
            );
        }

        let current_model_meta = providers
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(provider.as_str()))
            .and_then(|p| p.get("models").and_then(Value::as_array))
            .and_then(|models| {
                models
                    .iter()
                    .find(|m| m.get("id").and_then(Value::as_str) == Some(model.as_str()))
            });
        let levels: Vec<String> = current_model_meta
            .and_then(|m| m.get("thinkingLevels").and_then(Value::as_array))
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_else(|| {
                vec![
                    "off".into(),
                    "minimal".into(),
                    "low".into(),
                    "medium".into(),
                    "high".into(),
                ]
            });
        if !levels.is_empty() {
            let levels_for_click = levels.clone();
            children.push(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child("思考级别"))
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        ToggleGroup::new("thinking-levels")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("思考级别")
                            .children(levels.iter().map(|level| {
                                Toggle::new(SharedString::from(format!("thinking-{level}")))
                                    .label(level.clone())
                                    .checked(thinking == *level)
                            }))
                            .on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    if let Some(level) = levels_for_click.get(idx) {
                                        this.save_agent_settings(
                                            None,
                                            None,
                                            Some(level.clone()),
                                            cx,
                                        );
                                    }
                                }
                            })),
                    )
                    .into_any_element(),
            );
        }

        let auth_providers = self
            .agent_auth
            .get("providers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut key_rows: Vec<AnyElement> = Vec::new();
        for item in auth_providers {
            let pname = item
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let display = item
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or(&pname)
                .to_string();
            let configured = item
                .get("configured")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let source = item
                .get("source")
                .and_then(Value::as_str)
                .map(str::to_string);
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let editing = self.key_edit.as_deref() == Some(pname.as_str());
            let pname_for_edit = pname.clone();
            let pname_for_save = pname.clone();
            let pname_for_delete = pname.clone();
            let status_text = if configured {
                match source.as_deref() {
                    Some("stored") => format!(
                        "已配置（auth.json）{}",
                        if label.is_empty() {
                            String::new()
                        } else {
                            format!(" {label}")
                        }
                    ),
                    Some("environment") => format!("已配置（环境变量）{label}"),
                    _ => "已配置".to_string(),
                }
            } else {
                "未配置".to_string()
            };
            let mut row = v_flex()
                .w_full()
                .gap(px(6.))
                .p(px(8.))
                .border_b_1()
                .border_color(c.hairline)
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .child(div().text_sm().font_medium().child(display.clone()))
                        .child(div().text_xs().text_color(c.muted_fg).child(pname.clone()))
                        .child(div().flex_1())
                        .child(if configured {
                            chip("已配置", c.success, c.muted)
                        } else {
                            chip("未配置", c.warning, c.muted)
                        })
                        .child(div().text_xs().text_color(c.muted_fg).child(status_text))
                        .when(!editing && configured, |this| {
                            this.child(
                                Button::new(SharedString::from(format!("del-key-{pname}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_api_key(pname_for_delete.clone(), cx);
                                    })),
                            )
                        })
                        .when(!editing, |this| {
                            this.child(
                                Button::new(SharedString::from(format!("edit-key-{pname}")))
                                    .outline()
                                    .xsmall()
                                    .label(if configured {
                                        "更换 Key"
                                    } else {
                                        "设置 Key"
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.key_edit = Some(pname_for_edit.clone());
                                        this.key_input
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .when(editing, |this| {
                    this.child(
                        v_form()
                            .gap(px(6.))
                            .child(
                                field()
                                    .label(format!("{display} API Key"))
                                    .child(Input::new(&self.key_input).small()),
                            )
                            .footer(
                                h_flex()
                                    .gap(px(8.))
                                    .child(
                                        Button::new("save-key")
                                            .primary()
                                            .small()
                                            .label("保存")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.save_api_key(&pname_for_save, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("cancel-key")
                                            .ghost()
                                            .small()
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.key_edit = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                });
            let _ = &mut row;
            key_rows.push(row.into_any_element());
        }
        if !key_rows.is_empty() {
            children.push(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child("Provider API Key"))
                    .footer("API Key 仅保存在本机 pi-rs 的 auth.json，不会明文回传。")
                    .content_style(StyleRefinement::default().p_2())
                    .child(v_flex().w_full().gap(px(4.)).children(key_rows))
                    .into_any_element(),
            );
        }

        if let Some((ok, msg)) = &self.agent_message {
            children.push(
                div()
                    .text_xs()
                    .text_color(if *ok { c.success } else { c.danger })
                    .child(msg.clone())
                    .into_any_element(),
            );
        }

        v_flex()
            .w_full()
            .gap(px(14.))
            .children(children)
            .into_any_element()
    }

    fn render_skills(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let header = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(div().text_sm().font_medium().child("技能"))
                    .child(div().text_xs().text_color(c.muted_fg).child(
                        "SKILL.md 通过 /skill:<name> 按需加载；目录：~/.pi-rs/agent/skills",
                    )),
            )
            .child(div().flex_1())
            .child(
                Button::new("new-skill")
                    .primary()
                    .small()
                    .icon(IconName::Plus)
                    .label("新建技能")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request_skill_editor(None, window, cx);
                    })),
            )
            .child(
                Button::new("refresh-skills")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label("刷新")
                    .on_click(cx.listener(|this, _, _, cx| this.load_skills(cx))),
            );

        let needle = self.skills_search_text.trim().to_lowercase();
        let scope_rank = |skill: &Value| -> u8 {
            match skill.get("scope").and_then(Value::as_str).unwrap_or("user") {
                "user" => 0,
                "project" => 1,
                "temporary" => 2,
                _ => 9,
            }
        };
        let mut filtered: Vec<Value> = self
            .skills
            .iter()
            .filter(|skill| {
                if needle.is_empty() {
                    return true;
                }
                let name = skill.get("name").and_then(Value::as_str).unwrap_or("");
                let description = skill
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let path = skill.get("file_path").and_then(Value::as_str).unwrap_or("");
                name.to_lowercase().contains(&needle)
                    || description.to_lowercase().contains(&needle)
                    || path.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        filtered.sort_by(|a, b| {
            scope_rank(a).cmp(&scope_rank(b)).then_with(|| {
                let na = a.get("name").and_then(Value::as_str).unwrap_or("");
                let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
                na.cmp(nb)
            })
        });

        let selected_name = self
            .skill_editor
            .as_ref()
            .and_then(|editor| editor.original_name.clone());
        let scope_chip = |scope: &str| -> AnyElement {
            let (label, color) = match scope {
                "project" => ("项目", c.primary),
                "temporary" => ("临时", c.warning),
                _ => ("用户", c.muted_fg),
            };
            chip(label, color, c.muted)
        };

        let mut list_rows: Vec<AnyElement> = Vec::new();
        for skill in &filtered {
            let name = skill
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = skill
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let scope = skill
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("user")
                .to_string();
            let disable = skill
                .get("disable_model_invocation")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let selected = selected_name.as_deref() == Some(name.as_str());
            let existing = skill.clone();
            let mut row = v_flex()
                .id(SharedString::from(format!("skill-row-{name}")))
                .role(gpui::Role::Button)
                .aria_label(format!("选择技能 {name}"))
                .w_full()
                .min_w_0()
                .gap(px(2.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(if selected { c.primary } else { c.hairline })
                .bg(if selected { c.hover } else { c.surface })
                .cursor_pointer()
                .hover(|style| style.bg(c.hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.request_skill_editor(Some(existing.clone()), window, cx);
                }))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(6.))
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_medium()
                                .child(name.clone()),
                        )
                        .child(scope_chip(&scope))
                        .when(disable, |this| this.child(chip("手动", c.warning, c.muted))),
                );
            if !description.is_empty() {
                row = row.child(
                    div()
                        .w_full()
                        .truncate()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(description),
                );
            }
            list_rows.push(row.into_any_element());
        }

        let mut left = v_flex()
            .w(px(250.))
            .flex_shrink_0()
            .gap(px(8.))
            .pr(px(12.))
            .border_r_1()
            .border_color(c.hairline)
            .child(Input::new(&self.skills_search).small().cleanable(true))
            .child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(if needle.is_empty() {
                        format!("{} 个已安装", self.skills.len())
                    } else {
                        format!("{} / {} 个技能", filtered.len(), self.skills.len())
                    }),
            );
        if self.skills_loading {
            left = left.child(div().text_xs().text_color(c.muted_fg).child("加载中…"));
        }
        if let Some(err) = &self.skills_error {
            left = left.child(
                div()
                    .text_xs()
                    .text_color(c.danger)
                    .child(format!("加载失败：{err}")),
            );
        }
        if filtered.is_empty() && !self.skills_loading && self.skills_error.is_none() {
            left = left.child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(if needle.is_empty() {
                        "还没有技能，点击「新建技能」创建第一个 SKILL.md"
                    } else {
                        "没有匹配的技能"
                    }),
            );
        }
        left = left.children(list_rows);

        let right: AnyElement = if let Some(editor) = &self.skill_editor {
            let is_new = editor.original_name.is_none();
            let dirty = editor.is_dirty(cx);
            let saving = self.skill_saving;
            let title = if is_new {
                "新建技能".to_string()
            } else {
                editor
                    .original_name
                    .clone()
                    .unwrap_or_else(|| "技能".into())
            };
            let path_label = if is_new {
                "保存后写入用户技能目录".to_string()
            } else if editor.file_path.is_empty() {
                "已保存到用户技能目录".to_string()
            } else {
                editor.file_path.clone()
            };
            let tab = self.skill_tab;
            let mut head = h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .child(
                    v_flex()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_medium()
                                        .child(title),
                                )
                                .when(!is_new, |this| this.child(scope_chip(&editor.scope)))
                                .when(editor.readonly, |this| {
                                    this.child(div().text_xs().text_color(c.muted_fg).child("只读"))
                                })
                                .when(dirty, |this| {
                                    this.child(
                                        div().text_xs().text_color(c.warning).child("未保存"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(path_label),
                        ),
                )
                .child(div().flex_1());
            if !is_new && !editor.readonly && editor.scope == "user" {
                let del_name = editor.original_name.clone().unwrap_or_default();
                head = head.child(
                    Button::new("skill-delete")
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .tooltip("删除技能")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_delete_skill(del_name.clone(), window, cx);
                        })),
                );
            }
            if !editor.readonly {
                head = head.child(
                    Button::new("save-skill")
                        .primary()
                        .small()
                        .icon(IconName::Check)
                        .label(if saving { "保存中…" } else { "保存" })
                        .disabled(saving || !dirty)
                        .on_click(cx.listener(|this, _, _, cx| this.save_skill(cx))),
                );
            }
            head = head.child(
                Button::new("close-skill")
                    .ghost()
                    .small()
                    .label("关闭")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request_close_skill(window, cx);
                    })),
            );

            let mut panel = v_flex().flex_1().min_w_0().gap(px(10.)).child(head);
            if editor.readonly {
                let file_path = if editor.file_path.is_empty() {
                    "该技能文件".to_string()
                } else {
                    editor.file_path.clone()
                };
                panel = panel.child(
                    Alert::info(
                        "skill-readonly",
                        format!("只读技能。请直接编辑 {file_path} 后点击刷新。"),
                    )
                    .small(),
                );
            }
            panel = panel.child(
                ToggleGroup::new("skill-tabs")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("技能编辑页签")
                    .child(
                        Toggle::new("skill-tab-manifest")
                            .label("配置")
                            .checked(tab == "manifest"),
                    )
                    .child(
                        Toggle::new("skill-tab-content")
                            .label("内容")
                            .checked(tab == "content"),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            this.skill_tab = if idx == 0 { "manifest" } else { "content" };
                            cx.notify();
                        }
                    })),
            );

            if tab == "content" {
                let content_value = editor.content.read(cx).value().to_string();
                let lines = if content_value.is_empty() {
                    0
                } else {
                    content_value.lines().count()
                };
                panel = panel.child(
                    GroupBox::new()
                        .outline()
                        .title(div().text_sm().font_medium().child("指令内容"))
                        .content_style(StyleRefinement::default().p_3())
                        .child(
                            v_flex()
                                .w_full()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child("Markdown 正文；保存时会自动生成 frontmatter。"),
                                )
                                .child(
                                    Textarea::new(&editor.content)
                                        .disabled(editor.readonly)
                                        .h(px(360.))
                                        .w_full(),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_end()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(format!(
                                            "{lines} 行 · {} 字符",
                                            content_value.chars().count()
                                        )),
                                ),
                        ),
                );
            } else {
                let desc_value = editor.description.read(cx).value().to_string();
                let name_value = editor.name.read(cx).value().to_string();
                panel = panel
                    .child(
                        GroupBox::new()
                            .outline()
                            .title(div().text_sm().font_medium().child("基本信息"))
                            .content_style(StyleRefinement::default().p_3())
                            .child(
                                v_form()
                                    .gap(px(10.))
                                    .child(
                                        field().label("名称").child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(4.))
                                                .child(
                                                    Input::new(&editor.name)
                                                        .small()
                                                        .disabled(!is_new),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(c.muted_fg)
                                                        .child(if is_new {
                                                            "小写字母、数字和连字符，例如 market-review"
                                                        } else {
                                                            "名称创建后不可修改"
                                                        }),
                                                ),
                                        ),
                                    )
                                    .child(
                                        field().label("描述").child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(4.))
                                                .child(
                                                    Input::new(&editor.description)
                                                        .small()
                                                        .disabled(editor.readonly),
                                                )
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .justify_between()
                                                        .text_xs()
                                                        .text_color(c.muted_fg)
                                                        .child("单行描述，保存时会自动合并换行")
                                                        .child(format!(
                                                            "{} / 1024",
                                                            desc_value.chars().count()
                                                        )),
                                                ),
                                        ),
                                    )
                                    .when(name_value.trim().is_empty() && !is_new, |this| {
                                        this
                                    }),
                            ),
                    )
                    .child(
                        GroupBox::new()
                            .outline()
                            .title(div().text_sm().font_medium().child("调用行为"))
                            .content_style(StyleRefinement::default().p_3())
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap(px(8.))
                                    .child(
                                        Checkbox::new("skill-auto-invoke")
                                            .label("允许模型自动调用")
                                            .checked(!editor.disable_invocation)
                                            .disabled(editor.readonly)
                                            .on_click(cx.listener(
                                                |this, checked: &bool, _, cx| {
                                                    if let Some(editor) = &mut this.skill_editor {
                                                        editor.disable_invocation = !*checked;
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .when(editor.disable_invocation, |this| {
                                        let skill_name = if name_value.trim().is_empty() {
                                            "skill-name".to_string()
                                        } else {
                                            name_value.trim().to_string()
                                        };
                                        this.child(
                                            div()
                                                .w_full()
                                                .rounded(px(6.))
                                                .bg(c.bg)
                                                .px(px(8.))
                                                .py(px(6.))
                                                .text_xs()
                                                .text_color(c.secondary_fg)
                                                .child(format!(
                                                    "已关闭自动调用，只能用 /skill:{skill_name} 手动触发。"
                                                )),
                                        )
                                    }),
                            ),
                    );
            }
            panel.into_any_element()
        } else {
            v_flex()
                .flex_1()
                .min_h(px(240.))
                .items_center()
                .justify_center()
                .child(common::empty_block(
                    "选择一个技能或新建技能",
                    Some("左侧选择技能，或点击右上角新建".into()),
                    Some(IconName::Puzzle),
                ))
                .into_any_element()
        };

        let body = h_flex()
            .w_full()
            .items_start()
            .gap(px(12.))
            .child(left)
            .child(right);

        v_flex()
            .w_full()
            .gap(px(10.))
            .child(header)
            .when_some(self.skills_message.clone(), |this, (ok, msg)| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(if ok { c.success } else { c.danger })
                        .child(msg),
                )
            })
            .child(body)
            .into_any_element()
    }

    fn render_extensions(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if !self.ext_loaded {
            return loading_block("加载扩展…", c);
        }
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(err) = &self.ext_error {
            children.push(
                div()
                    .text_xs()
                    .text_color(c.danger)
                    .child(format!("加载失败：{err}"))
                    .into_any_element(),
            );
        }
        if let Some((ok, msg)) = &self.ext_message {
            children.push(
                div()
                    .text_xs()
                    .text_color(if *ok { c.success } else { c.danger })
                    .child(msg.clone())
                    .into_any_element(),
            );
        }
        if let Some((ext_id, key, label, _old)) = &self.ext_setting_edit {
            let ext_id_save = ext_id.clone();
            let key_save = key.clone();
            let mut options: Vec<(String, String)> = Vec::new();
            let mut is_secret = false;
            if let Some(setting) = self
                .extensions
                .iter()
                .find(|ext| ext.get("id").and_then(Value::as_str) == Some(ext_id.as_str()))
                .and_then(|ext| ext.get("settings").and_then(Value::as_array))
                .and_then(|settings| {
                    settings.iter().find(|setting| {
                        setting.get("key").and_then(Value::as_str) == Some(key.as_str())
                    })
                })
            {
                is_secret = setting
                    .get("secret")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                options = setting
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|opt| {
                                let value = opt.get("value").and_then(Value::as_str)?.to_string();
                                let label = opt
                                    .get("label")
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| value.clone());
                                Some((label, value))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            let selected_value = self.ext_setting_input.read(cx).value().to_string();
            let control: AnyElement = if options.is_empty() {
                let input = Input::new(&self.ext_setting_input).small();
                if is_secret {
                    input.mask_toggle().into_any_element()
                } else {
                    input.into_any_element()
                }
            } else {
                let weak = cx.weak_entity();
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .flex_wrap()
                    .children(options.into_iter().map(|(label, value)| {
                        let selected = selected_value == value;
                        let weak_click = weak.clone();
                        let value_click = value.clone();
                        Button::new(SharedString::from(format!("ext-option-{value}")))
                            .xsmall()
                            .when(selected, |button| button.primary())
                            .when(!selected, |button| button.outline())
                            .label(label)
                            .on_click(move |_, window, cx| {
                                if let Some(view) = weak_click.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.ext_setting_input.update(cx, |state, cx| {
                                            state.set_value(value_click.clone(), window, cx)
                                        });
                                        cx.notify();
                                    });
                                }
                            })
                            .into_any_element()
                    }))
                    .into_any_element()
            };
            children.push(
                GroupBox::new()
                    .outline()
                    .title(
                        div()
                            .text_sm()
                            .font_medium()
                            .child(format!("编辑扩展设置：{label}")),
                    )
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        v_form()
                            .gap(px(8.))
                            .child(field().label(label.clone()).child(control))
                            .footer(
                                h_flex()
                                    .gap(px(8.))
                                    .child(
                                        Button::new("save-ext-setting")
                                            .primary()
                                            .small()
                                            .label("保存")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some((id, k, l, _)) = &this.ext_setting_edit
                                                {
                                                    this.ext_setting_edit = Some((
                                                        id.clone(),
                                                        k.clone(),
                                                        l.clone(),
                                                        this.ext_setting_input
                                                            .read(cx)
                                                            .value()
                                                            .to_string(),
                                                    ));
                                                }
                                                let _ = (&ext_id_save, &key_save);
                                                this.save_extension_setting(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("cancel-ext-setting")
                                            .ghost()
                                            .small()
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ext_setting_edit = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }
        for ext in &self.extensions {
            let id = ext
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = ext
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = ext
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let enabled = ext.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let tools = ext
                .get("tools")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            let settings = ext
                .get("settings")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let settings_note = ext
                .get("settingsNote")
                .and_then(Value::as_str)
                .map(str::to_string);
            let id_toggle = id.clone();
            let mut card = GroupBox::new()
                .outline()
                .title(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(div().text_sm().font_medium().child(name.clone()))
                        .child(chip(format!("{tools} 个工具"), c.muted_fg, c.muted)),
                )
                .content_style(StyleRefinement::default().p_3())
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(description),
                        )
                        .child(
                            Switch::new(SharedString::from(format!("ext-toggle-{id}")))
                                .checked(enabled)
                                .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                                    this.toggle_extension(id_toggle.clone(), *checked, cx);
                                })),
                        ),
                );
            if !settings.is_empty() {
                card = card.child(
                    h_flex().w_full().gap(px(6.)).items_center().child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(format!("扩展设置（{} 项）", settings.len())),
                    ),
                );
                for setting in settings {
                    let key = setting
                        .get("key")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let label = setting
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or(&key)
                        .to_string();
                    let hint = setting
                        .get("hint")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let placeholder = setting
                        .get("placeholder")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let value = setting
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let secret = setting
                        .get("secret")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let options: Vec<String> = setting
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|o| o.get("value").and_then(Value::as_str))
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let shown = if secret && !value.is_empty() {
                        "••••••••".into()
                    } else if value.is_empty() {
                        "未设置".into()
                    } else {
                        value.clone()
                    };
                    let ext_id_edit = id.clone();
                    let key_edit = key.clone();
                    let label_edit = label.clone();
                    card = card.child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap(px(6.))
                                            .items_center()
                                            .child(
                                                div().text_xs().font_medium().child(label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(c.muted_fg)
                                                    .child(key.clone()),
                                            ),
                                    )
                                    .when(!hint.is_empty(), |this| {
                                        this.child(
                                            div().text_xs().text_color(c.muted_fg).child(hint),
                                        )
                                    })
                                    .when(!options.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(c.muted_fg)
                                                .child(format!("可选值：{}", options.join(" / "))),
                                        )
                                    })
                                    .when(!placeholder.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(c.muted_fg)
                                                .child(format!("示例：{placeholder}")),
                                        )
                                    }),
                            )
                            .child(div().text_xs().text_color(c.fg).child(shown))
                            .child(
                                Button::new(SharedString::from(format!("edit-ext-{id}-{key}")))
                                    .outline()
                                    .xsmall()
                                    .label("编辑")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ext_setting_edit = Some((
                                            ext_id_edit.clone(),
                                            key_edit.clone(),
                                            label_edit.clone(),
                                            value.clone(),
                                        ));
                                        let secret_edit = secret;
                                        this.ext_setting_input.update(cx, |s, cx| {
                                            s.set_value(value.clone(), window, cx);
                                            s.set_masked(secret_edit, window, cx);
                                        });
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                if let Some(note) = settings_note {
                    card = card.child(div().text_xs().text_color(c.muted_fg).child(note));
                }
            }
            children.push(card.into_any_element());
        }
        if self.extensions.is_empty() && self.ext_error.is_none() {
            children.push(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("没有可用扩展")
                    .into_any_element(),
            );
        }
        v_flex()
            .w_full()
            .gap(px(10.))
            .children(children)
            .into_any_element()
    }

    fn render_social(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let channels = [
            ("telegram", "Telegram"),
            ("discord", "Discord"),
            ("slack", "Slack"),
            ("lark", "Lark"),
        ];
        let channel_now = self.notify_channel.clone();
        let channel_keys: Vec<&'static str> = channels.iter().map(|(key, _)| *key).collect();
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            GroupBox::new()
                .outline()
                .title(div().text_sm().font_medium().child("通知渠道"))
                .content_style(StyleRefinement::default().p_3())
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(10.))
                        .child(
                            ToggleGroup::new("notify-channel")
                                .small()
                                .outline()
                                .segmented()
                                .single()
                                .accessibility_label("通知渠道")
                                .children(channels.iter().map(|(key, label)| {
                                    Toggle::new(format!("notify-channel-{key}"))
                                        .label(*label)
                                        .checked(channel_now == *key)
                                }))
                                .on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
                                    if let Some(idx) = checked.iter().position(|v| *v) {
                                        if let Some(key) = channel_keys.get(idx) {
                                            let value = key.to_string();
                                            this.notify_channel = value.clone();
                                            this.save_social_value(
                                                "social",
                                                "notify_channel",
                                                value,
                                                cx,
                                            );
                                        }
                                    }
                                })),
                        )
                        .child(
                            h_flex()
                                .gap(px(16.))
                                .items_center()
                                .child(
                                    Checkbox::new("notify-collect")
                                        .label("采集完成通知")
                                        .checked(self.notify_on_collect)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.notify_on_collect = *checked;
                                            this.save_social_bool(
                                                "social",
                                                "notify_on_collect",
                                                *checked,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Checkbox::new("notify-news")
                                        .label("新闻推送通知")
                                        .checked(self.notify_on_news)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.notify_on_news = *checked;
                                            this.save_social_bool(
                                                "social",
                                                "notify_on_news",
                                                *checked,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        );
        children.push(
            GroupBox::new()
                .outline()
                .title(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(div().text_sm().font_medium().child("Telegram"))
                        .child(if self.tg_enabled {
                            chip("已启用", c.success, c.muted)
                        } else {
                            chip("未启用", c.muted_fg, c.muted)
                        }),
                )
                .content_style(StyleRefinement::default().p_3())
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(10.))
                        .child(
                            v_form()
                                .gap(px(8.))
                                .columns(2)
                                .child(
                                    field()
                                        .label("Bot Token")
                                        .child(Input::new(&self.tg_token).small()),
                                )
                                .child(
                                    field()
                                        .label("Chat ID")
                                        .child(Input::new(&self.tg_chat).small()),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(14.))
                                .items_center()
                                .child(
                                    Checkbox::new("tg-enabled")
                                        .label("启用 Telegram")
                                        .checked(self.tg_enabled)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.tg_enabled = *checked;
                                            this.save_social_bool(
                                                "social.telegram",
                                                "enabled",
                                                *checked,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Checkbox::new("tg-streaming")
                                        .label("流式编辑消息")
                                        .checked(self.tg_streaming)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.tg_streaming = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("save-telegram")
                                        .primary()
                                        .small()
                                        .label("保存 Telegram")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_telegram(window, cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        );
        children.push(
            GroupBox::new()
                .outline()
                .title(div().text_sm().font_medium().child("Discord"))
                .content_style(StyleRefinement::default().p_3())
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(10.))
                        .child(
                            v_form()
                                .gap(px(8.))
                                .columns(2)
                                .child(
                                    field()
                                        .label("Bot Token")
                                        .child(Input::new(&self.dc_token).small()),
                                )
                                .child(
                                    field()
                                        .label("Channel ID")
                                        .child(Input::new(&self.dc_channel).small()),
                                ),
                        )
                        .child(
                            Button::new("save-discord")
                                .primary()
                                .small()
                                .label("保存 Discord")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_discord(window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        );
        if !cfg!(target_family = "wasm") {
            let mcp_bind = self.mcp_bind.clone();
            children.push(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child("桌面端行为"))
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_sm().child("关闭窗口后隐藏到后台"))
                            .child(
                                Switch::new("desktop-close-to-tray")
                                    .checked(self.close_to_tray)
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        this.close_to_tray = *checked;
                                        this.toggle_desktop_service("close_to_tray", *checked, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap(px(1.))
                                    .child(div().text_sm().child("桌面端 MCP server"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(c.muted_fg)
                                            .child(format!("监听 {mcp_bind}，对外暴露行情工具")),
                                    ),
                            )
                            .child(
                                Switch::new("desktop-mcp")
                                    .checked(self.desktop_mcp)
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        this.desktop_mcp = *checked;
                                        this.toggle_desktop_service("mcp", *checked, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap(px(1.))
                                    .child(div().text_sm().child("桌面端 Telegram 交互 bot"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(c.muted_fg)
                                            .child("复用 [social.telegram] 凭据"),
                                    ),
                            )
                            .child(
                                Switch::new("desktop-telegram")
                                    .checked(self.desktop_telegram)
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        this.desktop_telegram = *checked;
                                        this.toggle_desktop_service("telegram", *checked, cx);
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if let Some((ok, msg)) = &self.social_message {
            children.push(
                div()
                    .text_xs()
                    .text_color(if *ok { c.success } else { c.danger })
                    .child(msg.clone())
                    .into_any_element(),
            );
        }
        v_flex()
            .w_full()
            .gap(px(12.))
            .children(children)
            .into_any_element()
    }

    fn render_mcp(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if !self.mcp_loaded {
            return loading_block("加载 MCP 服务器…", c);
        }
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(div().text_sm().font_medium().child("MCP 服务器"))
                        .child(div().text_xs().text_color(c.muted_fg).child(
                            "外部 MCP server 配置（pi-rs 的 mcp.json）；新建/修改对后续会话生效",
                        )),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .w(px(170.))
                        .child(Input::new(&self.mcp_search).small().cleanable(true)),
                )
                .child(
                    Button::new("mcp-toggle-add")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .label("添加服务器")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.mcp_show_add {
                                this.mcp_show_add = false;
                                this.mcp_editing_original = None;
                                cx.notify();
                            } else {
                                this.open_mcp_editor(None, window, cx);
                            }
                        })),
                )
                .child(
                    Button::new("refresh-mcp")
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .label("刷新")
                        .on_click(cx.listener(|this, _, _, cx| this.load_mcp(cx))),
                )
                .into_any_element(),
        );
        if self.mcp_show_add {
            let transport = self.mcp_transport;
            let transport_keys = ["stdio", "http", "sse"];
            let form_title = if self.mcp_editing_original.is_some() {
                "编辑 MCP 服务器"
            } else {
                "添加 MCP 服务器"
            };
            let exposure = self.mcp_exposure;
            children.push(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child(form_title))
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        v_form()
                            .gap(px(8.))
                            .child(
                                field().label_indent(false).child(
                                    ToggleGroup::new("mcp-transport")
                                        .small()
                                        .outline()
                                        .segmented()
                                        .single()
                                        .accessibility_label("传输方式")
                                        .children(
                                            [("stdio", "STDIO"), ("http", "HTTP"), ("sse", "SSE")]
                                                .into_iter()
                                                .map(|(key, label)| {
                                                    Toggle::new(format!("mcp-transport-{key}"))
                                                        .label(label)
                                                        .checked(transport == key)
                                                }),
                                        )
                                        .on_click(cx.listener(
                                            move |this, checked: &Vec<bool>, _, cx| {
                                                if let Some(idx) = checked.iter().position(|v| *v) {
                                                    if let Some(key) = transport_keys.get(idx) {
                                                        this.mcp_transport = key;
                                                        cx.notify();
                                                    }
                                                }
                                            },
                                        )),
                                ),
                            )
                            .child(
                                field()
                                    .label("名称")
                                    .child(Input::new(&self.mcp_name).small()),
                            )
                            .when(transport == "stdio", |this| {
                                this.child(
                                    field()
                                        .label("命令")
                                        .child(Input::new(&self.mcp_command).small()),
                                )
                                .child(
                                    field()
                                        .label("参数（每行一个）")
                                        .child(Textarea::new(&self.mcp_args).h(px(72.)).w_full()),
                                )
                                .child(
                                    field()
                                        .label("环境变量（每行 KEY=VALUE）")
                                        .child(Textarea::new(&self.mcp_env).h(px(72.)).w_full()),
                                )
                                .child(
                                    field()
                                        .label("工作目录（可选）")
                                        .child(Input::new(&self.mcp_cwd).small()),
                                )
                            })
                            .when(transport != "stdio", |this| {
                                this.child(
                                    field()
                                        .label("URL")
                                        .child(Input::new(&self.mcp_url).small()),
                                )
                                .child(
                                    field().label("Headers（每行 KEY=VALUE）").child(
                                        Textarea::new(&self.mcp_headers).h(px(72.)).w_full(),
                                    ),
                                )
                            })
                            .child(
                                field().label("工具暴露").child(
                                    ToggleGroup::new("mcp-exposure")
                                        .small()
                                        .outline()
                                        .segmented()
                                        .single()
                                        .accessibility_label("工具暴露方式")
                                        .children(
                                            [
                                                ("direct", "直接可用"),
                                                ("deferred", "按需搜索"),
                                                ("hidden", "隐藏"),
                                            ]
                                            .into_iter()
                                            .map(
                                                |(key, label)| {
                                                    Toggle::new(format!("mcp-exposure-{key}"))
                                                        .label(label)
                                                        .checked(exposure == key)
                                                },
                                            ),
                                        )
                                        .on_click(cx.listener(
                                            move |this, checked: &Vec<bool>, _, cx| {
                                                if let Some(idx) = checked.iter().position(|v| *v) {
                                                    this.mcp_exposure =
                                                        ["direct", "deferred", "hidden"][idx];
                                                    cx.notify();
                                                }
                                            },
                                        )),
                                ),
                            )
                            .footer(
                                h_flex()
                                    .gap(px(8.))
                                    .child(
                                        Button::new("save-mcp")
                                            .primary()
                                            .small()
                                            .label("保存服务器")
                                            .loading(self.mcp_saving)
                                            .disabled(self.mcp_saving)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_mcp(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("cancel-mcp")
                                            .ghost()
                                            .small()
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mcp_show_add = false;
                                                this.mcp_editing_original = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if let Some((ok, msg)) = &self.mcp_message {
            children.push(
                div()
                    .text_xs()
                    .text_color(if *ok { c.success } else { c.danger })
                    .child(msg.clone())
                    .into_any_element(),
            );
        }
        if let Some(err) = &self.mcp_error {
            children.push(
                div()
                    .text_xs()
                    .text_color(c.danger)
                    .child(format!("加载失败：{err}"))
                    .into_any_element(),
            );
        }
        for err in &self.mcp_errors {
            children.push(
                div()
                    .text_xs()
                    .text_color(c.warning)
                    .child(format!("配置解析警告：{err}"))
                    .into_any_element(),
            );
        }
        let needle = self.mcp_search_text.trim().to_lowercase();
        let filtered_servers: Vec<&Value> = self
            .mcp_servers
            .iter()
            .filter(|server| {
                if needle.is_empty() {
                    return true;
                }
                let name = server.get("name").and_then(Value::as_str).unwrap_or("");
                let source = server.get("source").and_then(Value::as_str).unwrap_or("");
                let transport = server.get("transport").cloned().unwrap_or(Value::Null);
                let ttype = transport.get("type").and_then(Value::as_str).unwrap_or("");
                let target = if ttype == "stdio" {
                    let cmd = transport
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let args = transport
                        .get("args")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    format!("{cmd} {args}")
                } else {
                    transport
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                name.to_lowercase().contains(&needle)
                    || source.to_lowercase().contains(&needle)
                    || ttype.to_lowercase().contains(&needle)
                    || target.to_lowercase().contains(&needle)
            })
            .collect();
        for server in filtered_servers {
            let name = server
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let enabled = server
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let scope = server
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("global")
                .to_string();
            let source = server
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let transport = server.get("transport").cloned().unwrap_or(Value::Null);
            let ttype = transport
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("stdio");
            let target = if ttype == "stdio" {
                let cmd = transport
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args = transport
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                format!("{cmd} {args}").trim().to_string()
            } else {
                transport
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            let exposure = server
                .get("exposure")
                .and_then(Value::as_str)
                .unwrap_or("direct")
                .to_string();
            let name_toggle = name.clone();
            let name_del = name.clone();
            let name_test = name.clone();
            let readonly_project = scope == "project";
            let mut card = GroupBox::new()
                .outline()
                .title(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(div().text_sm().font_medium().child(name.clone()))
                        .child(chip(ttype.to_uppercase(), c.info, c.muted))
                        .child(chip(
                            if scope == "project" {
                                "项目级"
                            } else {
                                "全局"
                            },
                            c.muted_fg,
                            c.muted,
                        ))
                        .child(chip(
                            match exposure.as_str() {
                                "hidden" => "隐藏",
                                "direct" => "直接可用",
                                _ => "按需搜索",
                            },
                            c.muted_fg,
                            c.muted,
                        )),
                )
                .content_style(StyleRefinement::default().p_3())
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .child(div().text_xs().text_color(c.muted_fg).child(target))
                        .when(!source.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(format!("来源：{source}")),
                            )
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    Button::new(SharedString::from(format!("mcp-test-{name}")))
                                        .outline()
                                        .xsmall()
                                        .label("测试")
                                        .loading(self.mcp_testing.as_deref() == Some(name.as_str()))
                                        .disabled(self.mcp_testing.is_some())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.test_mcp(name_test.clone(), cx);
                                        })),
                                )
                                .when(!readonly_project, |this| {
                                    let server_edit = server.clone();
                                    this.child(
                                        Button::new(SharedString::from(format!("mcp-edit-{name}")))
                                            .ghost()
                                            .xsmall()
                                            .label("编辑")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_mcp_editor(
                                                    Some(server_edit.clone()),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!("mcp-del-{name}")))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .tooltip("删除 MCP 服务器")
                                            .accessibility_label("删除 MCP 服务器")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.confirm_delete_mcp(
                                                    name_del.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child(div().flex_1())
                                .child(
                                    Switch::new(SharedString::from(format!("mcp-toggle-{name}")))
                                        .checked(enabled)
                                        .disabled(readonly_project)
                                        .on_change(cx.listener(
                                            move |this, _checked: &bool, _, cx| {
                                                this.toggle_mcp(name_toggle.clone(), cx);
                                            },
                                        )),
                                ),
                        ),
                );
            if let Some((test_name, ok, text)) = &self.mcp_test {
                if test_name == &name {
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(if *ok { c.success } else { c.danger })
                            .child(text.clone()),
                    );
                }
            }
            children.push(card.into_any_element());
        }
        if self.mcp_servers.is_empty() && self.mcp_error.is_none() {
            children.push(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("还没有配置 MCP 服务器")
                    .into_any_element(),
            );
        } else if !needle.is_empty()
            && self.mcp_servers.iter().all(|server| {
                let name = server
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                !name.contains(&needle)
            })
        {
            children.push(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("没有匹配的 MCP 服务器")
                    .into_any_element(),
            );
        }
        if self.mcp_servers.is_empty() && !self.mcp_show_add {
            let mut cards: Vec<AnyElement> = Vec::new();
            for (key, title, desc) in [
                (
                    "stdio",
                    "本地进程",
                    "通过命令启动本地 MCP server，适合文件、数据库等本机工具。",
                ),
                (
                    "http",
                    "远程服务",
                    "连接支持 Streamable HTTP 的远端 server，适合托管服务。",
                ),
                (
                    "sse",
                    "旧版远程",
                    "兼容 2024-11-05 的 HTTP+SSE 协议，仅在服务端不支持 HTTP 时使用。",
                ),
            ] {
                cards.push(
                    v_flex()
                        .flex_1()
                        .min_w(px(180.))
                        .gap(px(6.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c.hairline)
                        .bg(c.surface)
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .child(div().text_sm().font_medium().child(title))
                                .child(chip(key.to_uppercase(), c.muted_fg, c.muted)),
                        )
                        .child(div().text_xs().text_color(c.muted_fg).child(desc))
                        .child(
                            Button::new(SharedString::from(format!("mcp-template-{key}")))
                                .outline()
                                .xsmall()
                                .label("使用模板")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_mcp_editor(None, window, cx);
                                    this.mcp_transport = key;
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                );
            }
            children.push(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child("快速开始"),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_stretch()
                            .children(cards),
                    )
                    .into_any_element(),
            );
        }
        children.push(
            div()
                .w_full()
                .rounded(px(6.))
                .border_1()
                .border_color(c.hairline)
                .bg(c.surface)
                .px(px(10.))
                .py(px(8.))
                .text_xs()
                .text_color(c.muted_fg)
                .child("新增与修改写入 pi-rs 的全局 $PI_RS_HOME/agent/mcp.json，对之后新建的会话生效；项目级条目只读，需直接编辑项目内 mcp.json。")
                .into_any_element(),
        );
        v_flex()
            .w_full()
            .gap(px(10.))
            .children(children)
            .into_any_element()
    }

    fn render_cache(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(div().text_sm().font_medium().child("缓存"))
                        .child(
                            div().text_xs().text_color(c.muted_fg).child(
                                "以下数据都可以重新生成；清理不会影响会话、角色与模拟盘数据",
                            ),
                        ),
                )
                .child(div().flex_1())
                .child(
                    Button::new("clear-cache")
                        .danger()
                        .small()
                        .icon(IconName::Trash)
                        .label("清理全部缓存")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_clear_cache(window, cx);
                        })),
                )
                .child(
                    Button::new("refresh-cache")
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .label("刷新")
                        .on_click(cx.listener(|this, _, _, cx| this.load_cache(cx))),
                )
                .into_any_element(),
        );
        if let Some((ok, msg)) = &self.cache_message {
            let alert = if *ok {
                Alert::success("cache-message", msg.clone())
            } else {
                Alert::error("cache-message", msg.clone())
            };
            children.push(alert.small().into_any_element());
        }
        if let Some(stats) = &self.cache_stats {
            let mut items: Vec<DescriptionItem> = Vec::new();
            let http_cache = stats.get("httpCache").cloned().unwrap_or(Value::Null);
            let entries = http_cache
                .get("entries")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let bytes = http_cache.get("bytes").and_then(Value::as_u64).unwrap_or(0);
            items.push(DescriptionItem::new("接口内存缓存").value(format!(
                "{entries} 条 · {}",
                format::format_file_size(bytes)
            )));
            for (label, key) in [
                ("附件", "attachments"),
                ("工具临时文件", "temp"),
                ("历史图片缓存", "images"),
            ] {
                let dir = stats.get(key).cloned().unwrap_or(Value::Null);
                let files = dir.get("files").and_then(Value::as_u64).unwrap_or(0);
                let bytes = dir.get("bytes").and_then(Value::as_u64).unwrap_or(0);
                let path = dir.get("path").and_then(Value::as_str).unwrap_or("");
                let mut value = format!("{files} 个文件 · {}", format::format_file_size(bytes));
                if !path.is_empty() {
                    value.push_str(&format!(" · {path}"));
                }
                items.push(DescriptionItem::new(label).value(value));
            }
            let total = stats.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
            items.push(DescriptionItem::new("总占用").value(format::format_file_size(total)));
            let last_cleared = stats
                .get("lastClearedAt")
                .and_then(Value::as_u64)
                .and_then(|ms| chrono::DateTime::from_timestamp_millis(ms as i64))
                .map(|dt| {
                    format!(
                        "{} · 释放 {}",
                        dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"),
                        format::format_file_size(
                            stats
                                .get("lastFreedBytes")
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                        )
                    )
                })
                .unwrap_or_else(|| "从未清理".into());
            items.push(DescriptionItem::new("上次清理").value(last_cleared));
            children.push(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child("缓存占用"))
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        DescriptionList::new()
                            .columns(1)
                            .small()
                            .bordered(false)
                            .children(items),
                    )
                    .into_any_element(),
            );
        } else {
            children.push(loading_block("加载缓存统计…", c));
        }
        v_flex()
            .w_full()
            .gap(px(10.))
            .children(children)
            .into_any_element()
    }

    fn render_update_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if cfg!(target_family = "wasm") {
            return GroupBox::new()
                .outline()
                .title(div().text_sm().font_medium().child("应用更新"))
                .content_style(StyleRefinement::default().p_3())
                .child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("Web 版随服务端重新部署更新。"),
                )
                .into_any_element();
        }
        let updates = self.updates.clone();
        let (phase, latest, notes, can_install, current) = {
            let controller = updates.read(cx);
            (
                controller.phase.clone(),
                controller.latest.clone().unwrap_or_default(),
                controller.notes.clone(),
                controller.can_install,
                controller.current.clone(),
            )
        };
        let action = match &phase {
            UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Installing => {
                None
            }
            UpdatePhase::Available if can_install => Some(UpdateAction::Install),
            UpdatePhase::Available => Some(UpdateAction::OpenRelease),
            UpdatePhase::Ready => Some(UpdateAction::Restart),
            UpdatePhase::Error(_) => Some(UpdateAction::Check),
            UpdatePhase::Latest | UpdatePhase::Idle => Some(UpdateAction::Check),
        };
        let label = match &phase {
            UpdatePhase::Checking => "检查中…",
            UpdatePhase::Available if can_install => "下载并安装",
            UpdatePhase::Available => "打开下载页",
            UpdatePhase::Downloading { .. } => "下载中…",
            UpdatePhase::Installing => "安装中…",
            UpdatePhase::Ready => "重启应用",
            UpdatePhase::Error(_) => "重试",
            UpdatePhase::Latest => "重新检查",
            UpdatePhase::Idle => "检查更新",
        };
        let button_id = match action {
            Some(UpdateAction::Install) => "install-update",
            Some(UpdateAction::OpenRelease) => "open-release",
            Some(UpdateAction::Restart) => "restart-update",
            _ => "check-update",
        };
        let base_button = match action {
            Some(UpdateAction::Install) | Some(UpdateAction::Restart) => {
                Button::new(button_id).primary().small()
            }
            _ => Button::new(button_id).outline().small(),
        };
        let button = match action {
            Some(UpdateAction::Install) | Some(UpdateAction::OpenRelease) => base_button
                .icon(IconName::Download)
                .label(label)
                .on_click(move |_, _, cx| {
                    let action = action;
                    match action {
                        Some(UpdateAction::Install) => updates.update(cx, |controller, cx| {
                            controller.download_and_install(cx);
                        }),
                        Some(UpdateAction::OpenRelease) => {
                            cx.open_url(crate::update_store::RELEASES_PAGE);
                        }
                        _ => {}
                    }
                }),
            Some(UpdateAction::Restart) => base_button
                .icon(IconName::RefreshCw)
                .label(label)
                .on_click(move |_, _, cx| {
                    updates.update(cx, |controller, cx| controller.restart_app(cx));
                }),
            _ => {
                let disabled = action.is_none();
                base_button
                    .icon(IconName::RefreshCw)
                    .label(label)
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        updates.update(cx, |controller, cx| controller.check_now(cx));
                    })
            }
        };

        let mut content = v_flex().w_full().gap(px(8.)).child(
            h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(format!("当前版本 v{current}")),
                )
                .child(div().flex_1())
                .child(button),
        );
        match phase {
            UpdatePhase::Checking => {
                content = content.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("正在检查更新…"),
                );
            }
            UpdatePhase::Latest => {
                content = content.child(Alert::success("update-latest", "已是最新版本").small());
            }
            UpdatePhase::Available => {
                content = content.child(
                    Alert::info(
                        "update-available",
                        format!("新版本 v{latest} 可用；当前版本 v{current}"),
                    )
                    .small(),
                );
                if !notes.trim().is_empty() {
                    content = content.child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .line_clamp(4)
                            .child(notes.clone()),
                    );
                }
                if !can_install {
                    content = content.child(
                        Alert::warning(
                            "update-no-package",
                            "当前平台没有可自动安装的更新包，请打开下载页手动下载",
                        )
                        .small(),
                    );
                }
            }
            UpdatePhase::Downloading { received, total } => {
                let percent = total
                    .filter(|total| *total > 0)
                    .map(|total| (received as f32 / total as f32 * 100.).clamp(0., 100.));
                let hint = match (percent, total) {
                    (Some(percent), Some(total)) => format!(
                        "正在下载更新 v{latest}：{}%（{} / {}）",
                        percent.round(),
                        format::format_file_size(received),
                        format::format_file_size(total)
                    ),
                    _ => "正在下载更新…".to_string(),
                };
                content = content
                    .child(div().text_xs().text_color(c.muted_fg).child(hint))
                    .child(
                        Progress::new("update-progress")
                            .small()
                            .loading(total.is_none())
                            .value(percent.unwrap_or(0.))
                            .accessibility_label("更新下载进度"),
                    );
            }
            UpdatePhase::Installing => {
                content = content.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("正在安装更新…"),
                );
            }
            UpdatePhase::Ready => {
                content = content.child(
                    Alert::success(
                        "update-ready",
                        format!("更新 v{latest} 已安装，重启应用后生效"),
                    )
                    .small(),
                );
            }
            UpdatePhase::Error(message) => {
                content = content.child(Alert::error("update-error", message).small());
            }
            UpdatePhase::Idle => {}
        }
        GroupBox::new()
            .outline()
            .title(div().text_sm().font_medium().child("应用更新"))
            .content_style(StyleRefinement::default().p_3())
            .child(content)
            .into_any_element()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if let Some(err) = &self.about_error {
            return Alert::error("about-error", format!("加载失败：{err}"))
                .small()
                .into_any_element();
        }
        let Some(about) = &self.about else {
            return loading_block("加载版本信息…", c);
        };
        let name = about
            .get("app_name")
            .and_then(Value::as_str)
            .unwrap_or("OpenATrading");
        let version = about.get("version").and_then(Value::as_str).unwrap_or("—");
        let git = about
            .get("git_version")
            .and_then(Value::as_str)
            .unwrap_or("—");
        let engine = about.get("engine").and_then(Value::as_str).unwrap_or("—");
        v_flex()
            .gap(px(12.))
            .child(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child("关于"))
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(8.))
                            .child(div().text_sm().font_medium().child(name.to_string()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child("A 股短线行情与舆情工作台"),
                            )
                            .child(
                                DescriptionList::new()
                                    .columns(3)
                                    .small()
                                    .bordered(false)
                                    .children([
                                        DescriptionItem::new("版本").value(version.to_string()),
                                        DescriptionItem::new("构建").value(git.to_string()),
                                        DescriptionItem::new("引擎").value(engine.to_string()),
                                    ]),
                            ),
                    ),
            )
            .child(self.render_update_section(cx))
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let content = match self.active_tab {
            SettingsTab::Appearance => self.render_appearance(cx),
            SettingsTab::Layouts => self.render_layouts(cx),
            SettingsTab::Agent => self.render_agent(cx),
            SettingsTab::Skills => self.render_skills(cx),
            SettingsTab::Extensions => self.render_extensions(cx),
            SettingsTab::Social => self.render_social(cx),
            SettingsTab::Mcp => self.render_mcp(cx),
            SettingsTab::Cache => self.render_cache(cx),
            SettingsTab::About => self.render_about(cx),
        };
        v_flex().size_full().bg(c.bg).text_color(c.fg).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(self.render_sidebar(cx))
                .child(
                    v_flex()
                        .id("settings-content")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scrollbar()
                        .p(px(24.))
                        .child(div().w_full().max_w(px(900.)).child(content)),
                ),
        )
    }
}

fn lines_to_map(text: &str) -> Value {
    let mut map = serde_json::Map::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            if !key.is_empty() {
                map.insert(key.to_string(), Value::String(value.trim().to_string()));
            }
        }
    }
    Value::Object(map)
}

fn map_to_lines(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, value)| {
                    format!(
                        "{key}={}",
                        value
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| value.to_string())
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn loading_block(text: &'static str, c: crate::theme::Palette) -> AnyElement {
    h_flex()
        .gap(px(8.))
        .items_center()
        .text_color(c.muted_fg)
        .child(gpui_kit::component::spinner::Spinner::new().small())
        .child(div().text_sm().child(text))
        .into_any_element()
}

fn chip(text: impl Into<SharedString>, color: gpui::Hsla, bg: gpui::Hsla) -> AnyElement {
    crate::ui::common::chip(text, color, bg).into_any_element()
}
