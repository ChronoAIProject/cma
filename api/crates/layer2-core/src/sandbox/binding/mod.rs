//! Durable external environment bindings and conversation ownership.
mod access;
mod commands;
mod conversation_retirement;
mod credential;
mod existing;
mod inspection;
pub use access::{
    BindingAccessService, BindingConversationAuthority, BindingPrincipal, BindingSubmissionPolicy,
};
pub use inspection::{
    BindingConversationCatalog, BindingConversationInspection, BindingProfileDrift,
    DesiredProfileDrift,
};
mod fence;
mod model;
mod preparation_service;
mod profile;
mod profile_input;
mod profile_transfer;
pub use profile_transfer::{ProfileTransferReceipt, ProfileTransferRequest};
mod profiles;
pub use preparation_service::{BindingPreparationEvent, BindingPreparationInspection};
mod readiness;
mod reprovision;
pub use reprovision::{
    BindingGenerationGuard, BindingPreparationIntent, BindingPreparationReceipt,
};
mod recovery;
mod reset;
pub use reset::{
    reset_binding_eligibility, reset_eligibility, ConversationHead, ConversationResetFormat,
    ConversationResetReceipt, ConversationResetRequest, ConversationResetState,
};
mod retry;
mod rotation;
mod service;
pub mod store;
mod validation;
pub use cma_sandbox_domain::credential_endpoint::valid_binding_tool_endpoint;
pub use credential::{BindingCredentialCustody, ProvidedCredential};
pub use fence::{BindingAdmissionFence, BindingConversationFence};
pub use model::{
    valid_id,
    BindingConversation, BindingConversationState, BindingState, BindingWork, ExistingBindingAgent,
    PreviousBindingEnvironment, ProviderBinding, BINDING_CONFORMANCE_LEVEL,
    EXISTING_AGENT_CONVERSATION,
};
pub use profile::{
    map_profile, BindingEnvironmentPlan, BindingFieldRefusal, BindingProfilePlan, SessionAffinity,
};
pub use store::BindingStore;
#[cfg(verus_keep_ghost)]
include!("validation_exports_spec.rs");

#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod reset_format_tests;

pub use service::{
    BindingError, BindingPolicy, BindingResources, BindingService, BindingServiceStore,
};

#[cfg(test)]
mod service_tests;

pub(super) fn valid_binding_id(id: &str) -> bool {
    model::valid_id(id, 1)
}

// Transport parsing belongs to the interface and adapter. Retained authority
// still requires one bounded, nonempty destination without control characters.
// formal: no decision — Forward the present binding destination to cma_sandbox_domain::credential_endpoint::valid_binding_tool_endpoint.
pub(super) fn valid_tool_endpoint(value: &str) -> bool {
    valid_binding_tool_endpoint(Some(value))
}
