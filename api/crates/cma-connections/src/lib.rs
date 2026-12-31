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
    router, subscription_store, BrowserConnections, CodexSubscriptions,
    ConnectionAccessRequestLookup, ConnectionAgentFacts, ConnectionBaselineLookup,
    ConnectionBindingSelection, ConnectionError, ConnectionLaunchFacts, ConnectionLaunchLookup,
    ConnectionPrerequisite, ConnectionProfileFacts, ConnectionProfileLookup,
    ConnectionProvenanceFacts, ConnectionProvenanceLookup, ConnectionResourceLookup,
    ConnectionSandboxFacts, ConnectionScopeContent, ConnectionScopeSandbox,
    ConnectionServiceProfile, ConnectionTarget, ConnectionTargets, ConnectionWorkspaceFacts,
    ConsentCaller, InitialRepositoryRequirement, RepositoryTarget, RuntimeSubscriptionAgent,
    RuntimeSubscriptionLookup, RuntimeSubscriptionLookupError, RuntimeSubscriptionSandbox,
    RuntimeSubscriptions, SandboxPrerequisiteFacts, StoredConnectionTargets, SubscriptionError,
    SubscriptionTokens,
};

pub use rules::{
    AccessRequestReadError, ConnectionCredentialKind, ProvenanceReadError,
    RepositoryBindingObservations,
};

pub mod github;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use connections::test_support;
