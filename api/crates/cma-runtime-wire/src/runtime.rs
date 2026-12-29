use crate::GithubRepositoryScope;
use serde::{Deserialize, Serialize};
use std::{borrow::Borrow, collections::BTreeMap};
pub const DEFAULT_HOME_DIRECTORY: &str = "/home/cma";
pub const DEFAULT_SUPERVISOR_PROGRAM: &str = "/usr/local/bin/layer4-runtime";
pub const DEFAULT_COMMAND_TIMEOUT_SECONDS: u64 = 600;
pub const DEFAULT_TOTAL_TIMEOUT_SECONDS: u64 = 1_800;
pub const DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES: u32 = 32 * 1024;
/// Provider-owned opaque runtime address.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuntimeHandle(pub String);

impl RuntimeHandle {
    // formal: no decision — Wrap the supplied opaque runtime address.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // formal: no decision — Borrow the exact opaque runtime address.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Borrow<String> for RuntimeHandle {
    // formal: no decision — Borrow the exact opaque runtime address.
    fn borrow(&self) -> &String {
        &self.0
    }
}

/// An image reference and the labels resolved from its manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeImage {
    pub uri: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}
/// Non-secret proof that one command completed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandReceipt {
    pub index: u32,
    pub exit_code: i32,
    pub stdout_sha256: String,
    pub stderr_sha256: String,
}
/// Opaque credential bytes. Debug output is always redacted.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuntimeCredential(String);

impl RuntimeCredential {
    // formal: no decision — Wrap the supplied string as the corresponding opaque value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // formal: no decision — Borrow the stored string without changing it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RuntimeCredential {
    // formal: no decision — Render the fixed redacted diagnostic string.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RuntimeCredential(<redacted>)")
    }
}

impl From<String> for RuntimeCredential {
    // formal: no decision — Forward the supplied string to the opaque credential constructor.
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for RuntimeCredential {
    // formal: no decision — Forward the supplied string to the opaque credential constructor.
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct GithubCredentialRoute {
    pub service_id: String,
    pub catalog_id: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub other_services: Vec<PlatformServiceRoute>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub repository_scope: Option<GithubRepositoryScope>,
}

impl GithubCredentialRoute {
    // formal: blocked — Require both primary selectors, the optional repository scope and at most 32 admissible service routes. | library conversion | The URL and per-service checks are unproved.
    pub fn is_valid(&self) -> bool {
        valid_proxy_selector(&self.service_id)
            && valid_proxy_selector(&self.catalog_id)
            && self
                .repository_scope
                .as_ref()
                .is_none_or(|scope| scope.is_valid(&self.service_id))
            && self.other_services.len() <= 32
            && self.other_services.iter().all(|service| {
                valid_proxy_selector(&service.service_id)
                    && valid_proxy_selector(&service.slug)
                    && service.service_id != self.service_id
                    && service.slug != "api-github"
                    && service
                        .catalog_id
                        .as_ref()
                        .is_none_or(|id| valid_proxy_selector(id) && id != &self.catalog_id)
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformServiceRoute {
    pub service_id: String,
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
}

// formal: blocked — Accept one through 128 ASCII alphanumerics, hyphens or underscores. | byte grammar | The production selector contract is open.
fn valid_proxy_selector(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
