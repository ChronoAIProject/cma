//! Codex-specific rendering for the shared hosted adapter.
use cma_runtime_wire::{
    agent::{AgentHomePlan, AgentHomeRequest, AgentLaunch, AgentOpenRequest},
    runtime_failure::WireValueError,
};
use serde_json::{json, Value};

use super::{
    config::CodexConfig,
    home::{render_agent_home, render_launch},
};

pub struct CodexRuntime {
    config: CodexConfig,
}

impl CodexRuntime {
    // formal: no decision — Retain the caller's existing Codex configuration.
    pub fn new(config: CodexConfig) -> Self {
        Self { config }
    }

    // formal: core — Render the provider Home plan using the retained configuration. | codex::home_plan::codex_launch_plan
    pub fn render_home(&self, request: &AgentHomeRequest) -> Result<AgentHomePlan, WireValueError> {
        render_agent_home(request, &self.config)
    }

    // formal: core — Render the provider launch from the original Agent options. | codex::home_plan::codex_launch_plan
    pub fn render_process(&self, request: &AgentOpenRequest) -> Result<AgentLaunch, WireValueError> {
        render_launch(request)
    }
}

// See cma-codex-acp/src/jsonrpc.rs, RpcError::already_initialized.
// formal: no decision — Render the fixed already-initialized envelope for the bundled Codex ACP bridge.
pub fn codex_already_initialized_error() -> Value {
    json!({
        "code": -32603,
        "message": "Internal error",
        "data": { "details": "Already initialized" },
    })
}
