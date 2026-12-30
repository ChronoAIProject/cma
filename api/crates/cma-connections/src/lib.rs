//! Owner-bound connections and browser consent.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
mod http_projection_fixture;

mod connections;
mod rules;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

pub use rules::{AccessRequestReadError, ProvenanceReadError, RepositoryBindingObservations};

pub use connections::{
    router, subscription_store, BrowserConnections, CodexSubscriptions,
    ConnectionAccessRequestLookup, ConnectionAgentFacts, ConnectionBaselineLookup,
    ConnectionBindingSelection, ConnectionError, ConnectionIdentityPrerequisite,
    ConnectionLaunchFacts, ConnectionLaunchLookup, ConnectionPrerequisite, ConnectionProfileFacts,
    ConnectionProfileLookup, ConnectionProvenanceFacts, ConnectionProvenanceLookup,
    ConnectionResourceLookup, ConnectionSandboxFacts, ConnectionScopeSandbox,
    ConnectionServiceProfile, ConnectionTarget, ConnectionTargets, ConnectionWorkspaceFacts,
    ConsentCaller, RepositoryTarget, RuntimeSubscriptionAgent, RuntimeSubscriptionLookup,
    RuntimeSubscriptionLookupError, RuntimeSubscriptionSandbox, RuntimeSubscriptions,
    SandboxPrerequisiteFacts, SelectedRepositoryRequirement, StoredConnectionTargets,
    SubscriptionError, SubscriptionTokens,
};

pub mod github;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use connections::test_support;
