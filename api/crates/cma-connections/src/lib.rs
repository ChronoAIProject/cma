//! Owner-bound connections and browser consent.

mod connections;

pub use connections::{
    router, subscription_store, BrowserConnections, CodexSubscriptions, ConnectionError,
    ConnectionPrerequisite, ConnectionSandboxStore, ConnectionTarget, ConnectionTargets,
    RepositoryTarget, RuntimeSubscriptions, StoredConnectionTargets, SubscriptionError,
    SubscriptionTokens,
};

pub mod github;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use connections::test_support;
