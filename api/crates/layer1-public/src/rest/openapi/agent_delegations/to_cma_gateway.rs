//! Definitions that move to `cma-gateway`.

use super::*;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentDelegationIdentityRequest {
    /// Current gateway event capability or CMA-issued callback continuation.
    pub event_ref: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentDelegationOperationRequest {
    /// Resolves the user from a verified event; never accepts a claimed user token.
    pub event_ref: String,
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub owner: Option<layer2_core::resource_access::ResourceOwner>,
    pub method: String,
    /// Canonical allowlisted CMA path, optionally including its normal query.
    pub path: String,
    #[serde(default)]
    pub body: Option<Value>,
    /// Required for every mutation. Reuse it for exact uncertain retries.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}
