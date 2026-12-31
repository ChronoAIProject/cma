use cma_runtime_wire::{agent::RuntimeOptions, runtime_failure::WireValueError};
use super::config_policy::{
    codex_model_has_text, codex_permission_settings, codex_provider_mode, select_codex_model,
    CodexProviderMode,
};

type Result<T> = std::result::Result<T, WireValueError>;
pub const MODEL_PROXY_BASE_URL: &str = "http://127.0.0.1:9091";

/// Inputs to the Codex configuration renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexConfig {
    pub default_model: String,
    pub managed_base_url: String,
    pub managed_wire_api: String,
}

impl Default for CodexConfig {
    // formal: no decision — Return the fixed managed Codex defaults.
    fn default() -> Self {
        Self {
            default_model: "gpt-5.6-sol".into(),
            managed_base_url: MODEL_PROXY_BASE_URL.into(),
            managed_wire_api: "responses".into(),
        }
    }
}

/// Wait for stream activity before Codex treats the connection as lost. This
/// is Codex's own default, kept explicit so a Codex upgrade cannot change it
/// silently. Long reasoning can be quiet for minutes, so it is not shortened.
pub const MANAGED_STREAM_IDLE_TIMEOUT_MS: u64 = 300_000;
/// Re-run a sampling request at most once after its stream fails or goes
/// idle. Codex's default of five re-runs kept a turn whose upstream had
/// stalled in `Working` for about thirty minutes before it reported a failure.
pub const MANAGED_STREAM_MAX_RETRIES: u64 = 1;
/// Retry a failed HTTP request (5xx or transport) twice per sampling attempt.
/// Fast refusals are still covered, but a slow gateway timeout is not repeated
/// five times inside every sampling attempt.
pub const MANAGED_REQUEST_MAX_RETRIES: u64 = 2;

/// Render the exact config.toml for one agent home.
///
/// Managed access through the loopback provider states bounded stream and
/// request limits. A stalled model call then ends the turn with a reported
/// failure in about ten minutes in the worst case, and an accepted turn is
/// never resubmitted. Changing these bytes changes the rendered home, so a
/// caller that replays a prepared home must give it a new preparation
/// identity.
// formal: core — Apply the checked model, permission and provider choices before rendering the fixed TOML. | codex::config_policy::codex_provider_mode
pub fn render_config(options: &RuntimeOptions, config: &CodexConfig) -> Result<String> {
    let model = select_codex_model(options.model.as_deref(), &config.default_model);
    if !codex_model_has_text(model.trim()) {
        return Err(WireValueError::Rejected("Codex model is empty".into()));
    }
    let model = toml_string(model)?;
    let effort = options.reasoning_effort.as_str();
    let (approval, sandbox) = codex_permission_settings(options.permission);

    match codex_provider_mode(
        options.own_credential,
        config.managed_base_url.trim(),
        config.managed_wire_api.trim(),
    ) {
        CodexProviderMode::OwnCredential => {
            return Ok(format!(
                "model = {model}\n\
                 model_reasoning_effort = \"{effort}\"\n\
                 approval_policy = \"{approval}\"\n\
                 sandbox_mode = \"{sandbox}\"\n"
            ));
        }
        CodexProviderMode::MissingManagedSettings => {
            return Err(WireValueError::Rejected(
                "managed model access requires a loopback provider configuration".into(),
            ));
        }
        CodexProviderMode::Managed => {}
    }
    let base_url = toml_string(config.managed_base_url.trim_end_matches('/'))?;
    let wire_api = toml_string(&config.managed_wire_api);
    let wire_api = wire_api?;
    let environment_name = cma_sandbox_contract::provider_selection::MANAGED_PROXY_ENVIRONMENT_NAME;
    Ok(format!(
        "model = {model}\n\
         model_provider = \"cma\"\n\
         model_reasoning_effort = \"{effort}\"\n\
         approval_policy = \"{approval}\"\n\
         sandbox_mode = \"{sandbox}\"\n\
         \n\
         [model_providers.cma]\n\
         name = \"CMA Loopback\"\n\
         base_url = {base_url}\n\
         env_key = \"{environment_name}\"\n\
         wire_api = {wire_api}\n\
         request_max_retries = {MANAGED_REQUEST_MAX_RETRIES}\n\
         stream_max_retries = {MANAGED_STREAM_MAX_RETRIES}\n\
         stream_idle_timeout_ms = {MANAGED_STREAM_IDLE_TIMEOUT_MS}\n"
    ))
}

// formal: no decision — Quote the selected setting and map the Serde formatter's error.
fn toml_string(value: &str) -> Result<String> {
    serde_json::to_string(value)
        .map_err(|error| WireValueError::Rejected(format!("could not quote Codex setting: {error}")))
}
