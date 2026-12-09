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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AgentStartupAccessTool(<protected>)")
    }
}

impl AgentStartupAccessTool {
    pub(crate) fn new(endpoint: String, credential: crate::RuntimeCredential) -> Self {
        Self {
            endpoint,
            credential,
        }
    }

    pub fn mcp_server(&self) -> crate::Result<serde_json::Value> {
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
            return Err(crate::AdapterError::Rejected(
                "invalid Agent startup access tool".into(),
            ));
        }
        Ok(serde_json::json!({
            "type": "http", "name": "cma_access", "url": self.endpoint,
            "headers": [{"name": "Authorization", "value": format!("Bearer {capability}")}],
        }))
    }
}
