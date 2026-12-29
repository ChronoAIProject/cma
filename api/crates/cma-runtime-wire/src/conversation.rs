use serde::{Deserialize, Serialize};
/// Opaque adapter-owned route used to answer a durable permission request.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PermissionLocator(String);

impl PermissionLocator {
    // formal: no decision — Wrap the supplied string as the corresponding opaque value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // formal: no decision — Borrow the stored string without changing it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for PermissionLocator {
    // formal: no decision — Render the fixed redacted diagnostic string.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PermissionLocator(<opaque>)")
    }
}

pub use agent_client_protocol_schema::v1::{
    PermissionOptionKind, PromptResponse, RequestPermissionRequest,
};
