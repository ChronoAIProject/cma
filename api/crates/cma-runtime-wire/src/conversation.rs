use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("conversation_spec.rs");

/// Opaque adapter-owned route used to answer a durable permission request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PermissionLocator(String);

impl PermissionLocator {
    // formal: blocked — Store the complete opaque locator text. | conversion | The generic Into implementation supplies the string. | serde_diagnostics::permission_locator_preserves_text_and_redacts_diagnostics
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // Rule — Borrow the complete opaque locator text without changing its spelling.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures locator_text_rule(self, result)))]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Debug for PermissionLocator {
    // formal: blocked — Write the fixed opaque diagnostic. | formatting | std::fmt owns the formatter write and its result. | serde_diagnostics::permission_locator_preserves_text_and_redacts_diagnostics
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PermissionLocator(<opaque>)")
    }
}

impl Serialize for PermissionLocator {
    // formal: core — Serialize the complete opaque locator as a transparent string. | conversation::PermissionLocator::as_str
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PermissionLocator {
    // formal: blocked — Decode the retained transparent locator string. | serde | Serde owns the string decoder. | serde_diagnostics::permission_locator_preserves_text_and_redacts_diagnostics
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

pub use agent_client_protocol_schema::v1::{
    PermissionOptionKind, PromptResponse, RequestPermissionRequest,
};
