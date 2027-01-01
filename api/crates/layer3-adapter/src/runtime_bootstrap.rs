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
// formal: blocked — Admit the current Runtime contract before checking its actual assignment label. | RuntimeContract admission and manifest-label lookup | Preserve the Runtime refusal, then require the exact current assignment label. | runtime_bootstrap::tests::pool_images_must_explicitly_support_both_runtime_and_assignment_contracts
pub fn admit_pool_image(image: &crate::RuntimeImage) -> Result<()> {
    crate::RuntimeContract::admit(&image.uri, &image.labels)?;
    let assignment = image.labels.get(RUNTIME_BOOTSTRAP_LABEL).map(String::as_str);
    if !cma_sandbox_adapter::management_plan_policy::current_pool_assignment_label_matches(
        assignment,
        crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
    )
    {
        return Err(AdapterError::Rejected(
            "image does not support runtime pool assignment".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "runtime_bootstrap_tests.rs"]
mod tests;
