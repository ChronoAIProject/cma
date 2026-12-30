//! Durable external environment bindings and conversation ownership.
mod access;
mod commands;
mod conversation_retirement;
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
mod preparation_service;
mod profile;
mod profile_input;
mod profile_transfer;
pub use profile_transfer::{ProfileTransferReceipt, ProfileTransferRequest};
mod profiles;
pub use preparation_service::{BindingPreparationEvent, BindingPreparationInspection};
mod readiness;
mod resource_policy;
pub use reprovision::{
    BindingGenerationGuard, BindingPreparationIntent, BindingPreparationReceipt,
};
pub use resource_policy::BindingResourcePolicy;
mod recovery;
mod reset;
pub use reset::{
    reset_binding_eligibility, reset_eligibility, ConversationHead, ConversationResetFormat,
    ConversationResetReceipt, ConversationResetRequest, ConversationResetState,
};
mod service;
pub mod store;
pub use cma_sandbox_domain::binding::credential::{BindingCredentialCustody, ProvidedCredential};
pub(super) use cma_sandbox_domain::binding::endpoint::valid_tool_endpoint;
use cma_sandbox_domain::binding::{model, reprovision, validation};
pub use fence::{BindingAdmissionFence, BindingConversationFence};
pub use model::{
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
