//! Owner-bound connections, completed before resource admission.

use layer3_adapter::ingress_budget::{AdmissionRefusal, AllocationPlan};

mod browser;
mod native_codex;
mod prerequisite;
mod runtime;
pub mod subscription_store;
mod subscription_tokens;
mod subscriptions;
mod target_access_requests;
mod target_baseline;
mod target_profiles;
mod target_provenance;
mod target_resources;
mod targets;

pub use crate::rules::SubscriptionError;
pub use browser::{router, BrowserConnections, ConnectionError, ConsentCaller};
pub use prerequisite::{
    ConnectionPrerequisite, InitialRepositoryRequirement, SandboxPrerequisiteFacts,
};
pub use runtime::{
    RuntimeSubscriptionAgent, RuntimeSubscriptionLookup, RuntimeSubscriptionLookupError,
    RuntimeSubscriptionSandbox, RuntimeSubscriptions,
};
pub use subscription_tokens::SubscriptionTokens;
pub use subscriptions::CodexSubscriptions;
pub use target_access_requests::ConnectionAccessRequestLookup;
pub use target_baseline::ConnectionBaselineLookup;
pub use target_profiles::{
    ConnectionProfileFacts, ConnectionProfileLookup, ConnectionServiceProfile,
};
pub use target_provenance::{
    ConnectionBindingSelection, ConnectionProvenanceFacts, ConnectionProvenanceLookup,
    ConnectionScopeContent, ConnectionScopeSandbox,
};
pub use target_resources::{
    ConnectionAgentFacts, ConnectionResourceLookup, ConnectionSandboxFacts,
    ConnectionWorkspaceFacts,
};
pub use targets::{
    ConnectionLaunchFacts, ConnectionLaunchLookup, ConnectionTarget, ConnectionTargets,
    RepositoryTarget, StoredConnectionTargets,
};

// formal: blocked — Map proved totals to the adapter's typed allocation plan. | admitted_record_copy_preserves_every_optional_field_and_authority
fn ingress_plan(
    phase: &'static str,
    requested: Option<usize>,
) -> Result<AllocationPlan, AdmissionRefusal> {
    AllocationPlan::checked(
        phase,
        &[requested.ok_or(AdmissionRefusal::InvalidPlan { phase })?],
    )
}

#[cfg(feature = "test-support")]
pub mod test_support {
    pub use super::browser::repository_access::{report, RepositoryAccessRequest};
    pub use super::browser::tests::{
        authorization_fixture, changing_authorization_fixture, repository_fixture,
        repository_target,
    };
    pub use super::targets::scope::resolve;
}
