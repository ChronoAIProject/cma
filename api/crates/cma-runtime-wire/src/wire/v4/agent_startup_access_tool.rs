use std::fmt;

use serde::{Deserialize, Serialize};

/// A control-plane consent tool for the native startup handshake.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStartupAccessTool {
    endpoint: String,
    credential: crate::RuntimeCredential,
}

impl fmt::Debug for AgentStartupAccessTool {
    // formal: no decision — Render a fixed diagnostic without exposing the endpoint or credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AgentStartupAccessTool(<protected>)")
    }
}

impl AgentStartupAccessTool {
    // formal: no decision — Store the supplied endpoint and credential.
    pub fn new(endpoint: String, credential: crate::RuntimeCredential) -> Self {
        Self {
            endpoint,
            credential,
        }
    }

    // formal: blocked — Require the HTTPS endpoint and capability grammar before constructing the MCP request. | library conversion | URL parsing and JSON construction are unproved.
    pub fn mcp_server(&self) -> Result<serde_json::Value, StartupAccessToolRefusal> {
        let endpoint = url::Url::parse(&self.endpoint).ok().filter(|endpoint| {
            self.endpoint.len() <= 2_048
                && endpoint.scheme() == "https"
                && endpoint.host_str().is_some()
                && endpoint.username().is_empty()
                && endpoint.password().is_none()
                && endpoint.query().is_none()
                && endpoint.fragment().is_none()
                && endpoint.path() == "/api/v1/agent-tools"
        });
        let capability = self.credential.expose();
        if endpoint.is_none()
            || !capability
                .strip_prefix("cma_at_")
                .is_some_and(crate::provider_finality::digest)
        {
            return Err(StartupAccessToolRefusal);
        }
        Ok(serde_json::json!({
            "type": "http", "name": "cma_access", "url": self.endpoint,
            "headers": [{"name": "Authorization", "value": format!("Bearer {capability}")}],
        }))
    }
}

/// The consent tool endpoint or its capability did not match the startup contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid Agent startup access tool")]
pub struct StartupAccessToolRefusal;
