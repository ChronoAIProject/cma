//! Runtime lifecycle receipts and the independent native pool assignment protocol.
pub use cma_runtime_wire::runtime_bootstrap::{
    valid_pod_uid, MAX_RUNTIME_BOOTSTRAP_BYTES, NATIVE_ASSIGNMENT_DEADLINE,
    RUNTIME_BOOTSTRAP_LABEL, RUNTIME_BOOTSTRAP_SOCKET, RUNTIME_HOME_LAYOUT_LABEL,
};

use crate::{AdapterError, Result};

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

/// Pool templates require explicit assignment support in addition to the runtime contract.
// formal: no decision — Preserve the original Runtime contract result and check the actual assignment label through cma_sandbox_adapter::pool_model_admission::pool_model_label_matches.
pub fn admit_pool_image(image: &crate::RuntimeImage) -> Result<()> {
    crate::RuntimeContract::admit(&image.uri, &image.labels)?;
    if !cma_sandbox_adapter::pool_model_admission::pool_model_label_matches(
        image
            .labels
            .get(RUNTIME_BOOTSTRAP_LABEL)
            .map(String::as_str),
        crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
    ) {
        return Err(AdapterError::Rejected(
            "image does not support runtime pool assignment".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "runtime_bootstrap_tests.rs"]
mod tests;
