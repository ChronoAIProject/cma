//! Owner-bound connections and browser consent.

mod connections;
mod rules;

#[cfg(verus_keep_ghost)]
pub use rules::*;

pub use connections::{
    router, subscription_store, BrowserConnections, CodexSubscriptions, ConnectionError,
    ConnectionPrerequisite, ConnectionProfileStore, ConnectionSandboxStore, ConnectionTarget,
    ConnectionTargets, ConnectionTriggerStore, RepositoryTarget, RuntimeSubscriptions,
    StoredConnectionTargets, SubscriptionError, SubscriptionTokens,
};

pub mod github;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use connections::test_support;
