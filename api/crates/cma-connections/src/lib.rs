//! Owner-bound connections and browser consent.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
#[path = "../../cma/src/auth/http_projection.rs"]
mod http_projection_fixture;

mod connections;
mod rules;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub use connections::{
    router, subscription_store, BrowserConnections, CodexSubscriptions, ConnectionAgentFacts,
    ConnectionBaselineLookup, ConnectionError, ConnectionLaunchFacts, ConnectionLaunchLookup,
    ConnectionPrerequisite, ConnectionProfileFacts, ConnectionProfileLookup,
    ConnectionResourceLookup, ConnectionSandboxFacts, ConnectionSandboxStore, ConnectionTarget,
    ConnectionTargets, ConnectionWorkspaceFacts, ConsentCaller, InitialRepositoryRequirement,
    RepositoryTarget, RuntimeSubscriptionAgent, RuntimeSubscriptionLookup,
    RuntimeSubscriptionLookupError, RuntimeSubscriptionSandbox, RuntimeSubscriptions,
    SandboxPrerequisiteFacts, StoredConnectionTargets, SubscriptionError, SubscriptionTokens,
};

pub mod github;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use connections::test_support;
