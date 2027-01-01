//! Runtime lifecycle receipts and the independent native pool assignment protocol.
pub use cma_runtime_wire::runtime_bootstrap::{
    valid_pod_uid, MAX_RUNTIME_BOOTSTRAP_BYTES, NATIVE_ASSIGNMENT_DEADLINE,
    RUNTIME_BOOTSTRAP_LABEL, RUNTIME_BOOTSTRAP_SOCKET, RUNTIME_HOME_LAYOUT_LABEL,
};

pub use crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION;
pub use crate::wire::v4::{
    AgentFault, AgentReopenOutcome, BootstrapRuntimeReceipt, BootstrapRuntimeRequest,
    BootstrapRuntimeResponse, PublishedWorkspace, Reopened, RestoreAndReopenBatchReceipt,
    RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse,
};

pub use cma_runtime_wire::runtime_bootstrap::{
    RuntimeBootstrapReceipt, RuntimeBootstrapRequest, StagingStartupFailure,
};

pub use cma_runtime_wire::runtime_bootstrap::{
    validate_bootstrap_receipt, validate_bootstrap_receipt_for_home, validate_reopen_batch_receipt,
};

pub use cma_sandbox_adapter::native_pool_spec_admission::admit_pool_image;

#[cfg(test)]
#[path = "runtime_bootstrap_tests.rs"]
mod tests;
