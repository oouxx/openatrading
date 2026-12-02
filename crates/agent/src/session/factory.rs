use std::path::Path;
use std::sync::Arc;

use pi_coding_agent::core::agent_session::AgentSession;
use pi_coding_agent::core::agent_session_services::{
    create_agent_session_services, AgentSessionServices, CreateAgentSessionServicesOptions,
};
use pi_coding_agent::core::model_registry::ModelRegistry;
use pi_coding_agent::core::resource_loader::ResourceLoaderOptions;
use pi_coding_agent::core::sdk::{CreateAgentSessionOptions, SessionStartEvent};
use pi_coding_agent::core::session_manager::SessionManager;
use pi_coding_agent::pi_ai_types::Model;
use pi_extension_api::ToolDefinition;

use super::extensions::ExtensionToggles;
use crate::PROJECT_SKILLS_DIR;

/// Options for [`create_factory`].
///
/// Bundling these into a struct keeps `create_factory` to a single parameter
/// (per the project's ≤3-params rule).
pub struct FactoryOptions {
    /// pi-rs agent directory (`$PI_RS_HOME/agent`).
    pub agent_dir: String,
    /// Override the model resolved from settings; `None` = use settings.
    pub model: Option<Model>,
    /// Restrict the tool set to these names; `None` = all tools.
    pub tools: Option<Vec<String>>,
    /// Extra custom tool definitions to register.
    pub custom_tools: Option<Vec<ToolDefinition>>,
}

impl FactoryOptions {
    /// 默认选项：模型由 settings 解析，注册全部工具。
    #[must_use]
    pub fn new(agent_dir: impl Into<String>) -> Self {
        Self {
            agent_dir: agent_dir.into(),
            model: None,
            tools: None,
            custom_tools: None,
        }
    }
}

/// Parameters for creating one session via the factory.
///
/// Bundled into a struct (per the project's ≤3-params rule).
pub struct CreateSessionParams {
    pub cwd: String,
    pub agent_dir: String,
    /// 会话级工具排除清单(如只读自动化排除 bash/edit/write);None = 不限制。
    pub exclude_tools: Option<Vec<String>>,
    pub session_manager: SessionManager,
    /// Session start event metadata, passed through to pi-rs so extensions
    /// receive `session_start` with the correct reason and previous session
    /// file (used on resume).
    pub session_start_event: Option<SessionStartEvent>,
}

/// A freshly created session, ready to be owned by a session actor.
///
/// `services` must be kept alive for the session's lifetime (it holds the
/// cwd-bound services and extension registry the session depends on).
pub struct CreatedSession {
    pub session: Arc<AgentSession>,
    pub services: AgentSessionServices,
    pub cwd: String,
    /// Active tool names immediately after creation, before extension toggles
    /// were applied. The actor uses this as the restore baseline so toggling an
    /// extension back on does not accidentally re-enable tools excluded by the
    /// session's own configuration (automation read-only sets, `defaultTools`).
    pub baseline_tools: Vec<String>,
    /// Built-in extension tools currently disabled.
    pub disabled_tools: Vec<String>,
    /// Built-in extension slash commands currently disabled.
    pub disabled_commands: Vec<String>,
}

/// Factory type for creating one [`CreatedSession`].
///
/// The factory closes over process-global fixed inputs and recreates
/// cwd-bound services for the effective cwd, then creates the session.
pub type CreateSessionFactory = Arc<
    dyn Fn(
            CreateSessionParams,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<CreatedSession, String>> + Send>,
        > + Send
        + Sync,
>;

/// Create a factory closure that produces [`CreatedSession`] instances.
///
/// The factory captures configuration once and reuses it for every session,
/// avoiding repeated setup. The extension registry is created fresh for each
/// session via `openatrading_extension::create_registry()` since
/// `ExtensionRegistry` does not implement `Clone`.
pub fn create_factory(opts: FactoryOptions) -> CreateSessionFactory {
    let agent_dir = opts.agent_dir;
    let model = opts.model;
    let tools = opts.tools;
    let custom_tools = opts.custom_tools;

    Arc::new(move |params: CreateSessionParams| {
        let agent_dir = agent_dir.clone();
        let model = model.clone();
        let tools = tools.clone();
        let custom_tools = custom_tools.clone();

        Box::pin(async move {
            // Ensure API providers are registered before any LLM calls
            pi_coding_agent::pi_agent_core::pi_ai::providers::register_builtins::register_built_in_api_providers();

            // Only configure the standard project directory here. pi-rs owns
            // Skill discovery, parsing, prompt injection and `/skill:` expansion.
            let resource_loader_options = ResourceLoaderOptions {
                cwd: params.cwd.clone(),
                agent_dir: Some(agent_dir.clone()),
                include_defaults: true,
                skill_paths: vec![Path::new(&params.cwd)
                    .join(PROJECT_SKILLS_DIR)
                    .to_string_lossy()
                    .to_string()],
                ..ResourceLoaderOptions::default()
            };
            let services = create_agent_session_services(CreateAgentSessionServicesOptions {
                cwd: params.cwd.clone(),
                agent_dir: Some(agent_dir),
                auth_storage: None,
                settings_manager: None,
                model_registry: Some(ModelRegistry::new(ModelRegistry::builtin_models_list())),
                resource_loader_options: Some(resource_loader_options.clone()),
            })
            .await;

            for d in &services.diagnostics {
                eprintln!("[session-factory] {d:?}");
            }

            // Resolve model from settings if not explicitly provided
            let resolved_model = model.clone().or_else(|| {
                let settings = services.settings_manager.get_settings();
                let provider = settings.default_provider.as_deref();
                let model_id = settings.default_model.as_deref();
                match (provider, model_id) {
                    (Some(p), Some(m)) => services.model_registry.find(p, m),
                    _ => None,
                }
            });

            // Built-in extension toggles are read fresh for every session, so
            // a settings change applies to sessions created afterwards without
            // restarting the process. The live-session path is handled by the
            // actor's `ApplyExtensionToggles` message.
            let toggles = ExtensionToggles::from_enabled_map(
                &services.settings_manager.get_extensions_enabled(),
            );
            let disabled_tools = toggles.disabled_tools();
            let disabled_commands = toggles.disabled_commands();

            // Create a fresh extension registry for each session. The registry
            // always contains all built-ins: toggles are applied by filtering
            // the active tool set, which keeps re-enabling possible at runtime.
            //
            // `web_search` / `web_fetch` read their backends from settings
            // `webSearch` / `webFetch` (pi-rs v1.87.17+ splits the two). An
            // explicit `webSearch.deepseek.apiKey` wins (支持 `${ENV}` 模板，
            // 因此这里先解析模板）；否则用模型注册表解析到的 DeepSeek 凭据
            // （auth.json → models.json/注册 provider → 环境变量），
            // 这样「Agent → API Key」里存的 key 直接可用于 SearXNG 下的
            // `web_fetch`（auto 回退到 DeepSeek）与 DeepSeek 后端的抓取。
            let mut web_search = services.settings_manager.get_web_search_config();
            let configured_key = web_search
                .deepseek
                .as_ref()
                .and_then(|deepseek| deepseek.api_key.as_deref())
                .and_then(pi_coding_agent::core::resolve_config_value::resolve_config_value);
            let api_key = configured_key
                .or_else(|| services.model_registry.get_api_key_for_provider("deepseek"));
            web_search
                .deepseek
                .get_or_insert_with(Default::default)
                .api_key = api_key;
            let web_fetch = services.settings_manager.get_web_fetch_config();
            let ext_registry =
                openatrading_extension::create_registry_with_configs(&web_search, &web_fetch);

            // pi-rs' service wrapper currently drops resource-loader options, so
            // call its SDK entry point directly to preserve `.agents/skills`.
            let (session, _result) =
                pi_coding_agent::core::sdk::create_agent_session(CreateAgentSessionOptions {
                    cwd: services.cwd.clone(),
                    agent_dir: Some(services.agent_dir.clone()),
                    model: resolved_model,
                    thinking_level: None,
                    scoped_models: None,
                    no_tools: None,
                    tools,
                    exclude_tools: params.exclude_tools.clone(),
                    custom_prompt: None,
                    append_system_prompt: None,
                    session_name: None,
                    stream_fn: None,
                    convert_to_llm: None,
                    custom_tools,
                    tools_options: None,
                    extension_flags: None,
                    extension_paths: Vec::new(),
                    enable_extensions: false,
                    extension_registry: Some(ext_registry),
                    cli_provider: None,
                    cli_model: None,
                    persist_session: false,
                    session_file: None,
                    fork_from: None,
                    session_dir: None,
                    auth_storage: None,
                    model_registry: None,
                    resource_loader: Some(resource_loader_options),
                    session_manager: Some(params.session_manager),
                    settings_manager: None,
                    session_start_event: params.session_start_event,
                    ui_context: None,
                    trust_override: None,
                    default_project_trust: None,
                })
                .await
                .map_err(|e| format!("Failed to create session: {e}"))?;

            // Capture the fully-resolved active set *before* removing disabled
            // extensions. This respects built-in `defaultTools` filtering and
            // the caller's `exclude_tools` while still allowing a later
            // re-enable to restore every extension tool.
            let baseline_tools = session.get_active_tool_names().await;
            if disabled_tools
                .iter()
                .any(|tool| baseline_tools.contains(tool))
            {
                let active: Vec<String> = baseline_tools
                    .iter()
                    .filter(|name| !disabled_tools.contains(name))
                    .cloned()
                    .collect();
                session.set_active_tools_by_name(&active).await;
            }

            Ok(CreatedSession {
                session: Arc::new(session),
                services,
                cwd: params.cwd,
                baseline_tools,
                disabled_tools,
                disabled_commands,
            })
        })
    })
}
