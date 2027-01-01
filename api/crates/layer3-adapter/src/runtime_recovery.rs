//! Provider-owned graceful recovery of an unpublished runtime incarnation.

use crate::{RuntimeAdoptionRequest, RuntimeHandle, RuntimeStatusRequest};

pub use cma_sandbox_contract::runtime_recovery::{
    RecoveryConversation, RecoveryConversationHistory, RuntimeRecoveryInspection,
    RuntimeRecoveryQuiescence,
};

pub type RuntimeRecoveryInspectionRequest =
    cma_sandbox_contract::runtime_recovery::RuntimeRecoveryInspectionRequest<
        RuntimeHandle,
        RuntimeStatusRequest,
    >;
pub type RuntimeRecoveryQuiescenceRequest =
    cma_sandbox_contract::runtime_recovery::RuntimeRecoveryQuiescenceRequest<
        RuntimeHandle,
        RuntimeStatusRequest,
    >;

pub type NonexecutingRecoveryVerification =
    cma_sandbox_contract::runtime_recovery::NonexecutingRecoveryVerification<RuntimeAdoptionRequest>;

pub use cma_sandbox_contract::runtime_recovery::{RuntimeRecovery, RuntimeRecoveryInspectionError};
