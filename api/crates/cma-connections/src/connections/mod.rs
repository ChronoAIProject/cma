//! Owner-bound connections, completed before resource admission.

mod browser;
mod native_codex;
mod prerequisite;
mod runtime;
pub mod subscription_store;
mod subscription_tokens;
mod subscriptions;
mod targets;

pub use browser::{router, BrowserConnections, ConnectionError, ConsentCaller};
pub use prerequisite::ConnectionPrerequisite;
pub use runtime::RuntimeSubscriptions;
pub use subscription_tokens::SubscriptionTokens;
pub use subscriptions::CodexSubscriptions;
pub use targets::{
    ConnectionProfileStore, ConnectionSandboxStore, ConnectionTarget, ConnectionTargets,
    ConnectionTriggerStore, RepositoryTarget, StoredConnectionTargets,
};

#[cfg(feature = "test-support")]
pub mod test_support {
    pub use super::browser::repository_access::{report, RepositoryAccessRequest};
    pub use super::browser::tests::{authorization_fixture, repository_fixture, repository_target};
    pub use super::targets::scope::resolve;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SubscriptionError {
    #[error("Sign in with Codex subscription to continue")]
    SignInRequired,
    #[error("Codex subscription sign-in expired; please try again")]
    Expired,
    #[error("Codex subscription sign-in was cancelled")]
    Cancelled,
    #[error("Codex subscription connection is temporarily unavailable")]
    Unavailable,
    #[error("Codex subscription returned an unusable account")]
    InvalidAccount,
    #[error("Codex subscription connection changed; please retry")]
    Changed,
}
