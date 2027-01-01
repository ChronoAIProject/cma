use std::fmt;

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub(super) mod rules;
use rules::{check_startup_access, ParsedStartupEndpoint};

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

    // formal: core — Project the parsed URL, check the complete endpoint and capability, and emit the existing JSON. | URL and Serde | The libraries parse the URL and encode the JSON. | wire::v4::agent_startup_access_tool::rules::check_startup_access
    pub fn mcp_server(&self) -> Result<serde_json::Value, StartupAccessToolRefusal> {
        let endpoint = url::Url::parse(&self.endpoint).ok();
        let parsed = endpoint.as_ref().map(|endpoint| ParsedStartupEndpoint {
            scheme: endpoint.scheme(),
            host: endpoint.host_str(),
            username: endpoint.username(),
            password: endpoint.password(),
            query: endpoint.query(),
            fragment: endpoint.fragment(),
            path: endpoint.path(),
        });
        let capability = self.credential.expose();
        check_startup_access(self.endpoint.len(), parsed, capability.as_bytes())?;
        Ok(serde_json::json!({
            "type": "http", "name": "cma_access", "url": self.endpoint,
            "headers": [{"name": "Authorization", "value": format!("Bearer {capability}")}],
        }))
    }
}

/// The consent tool endpoint or its capability did not match the startup contract.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(not(verus_keep_ghost), error("invalid Agent startup access tool"))]
pub struct StartupAccessToolRefusal;
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for StartupAccessToolRefusal { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for StartupAccessToolRefusal {}
