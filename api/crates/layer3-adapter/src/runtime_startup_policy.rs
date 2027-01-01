//! Read back the effective startup policy from an identified Supervisor process.

use crate::RuntimeStatusRequest;

pub(crate) use cma_runtime_wire::runtime_startup_policy::MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES;
pub use cma_runtime_wire::runtime_startup_policy::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE;

pub type RetainedStartupPolicyReadback<'a> =
    cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyReadback<
        'a,
        RuntimeStatusRequest,
    >;
pub use cma_sandbox_contract::runtime_startup_policy::{
    RetainedStartupPolicyExpectation, RetainedStartupPolicyPredecessor,
    RetainedStartupPolicyUpgrade,
};

pub use cma_runtime_wire::runtime_startup_policy::RuntimeStartupPolicyObservation;

pub use cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyControl;
