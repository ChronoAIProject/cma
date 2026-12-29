//! Runtime lifecycle receipts and the independent native pool assignment protocol.
pub use cma_runtime_wire::runtime_bootstrap::{
    valid_pod_uid, MAX_RUNTIME_BOOTSTRAP_BYTES, NATIVE_ASSIGNMENT_DEADLINE,
    RUNTIME_BOOTSTRAP_LABEL, RUNTIME_BOOTSTRAP_SOCKET, RUNTIME_HOME_LAYOUT_LABEL,
};

use crate::{AdapterError, Result};
use cma_sandbox_contract::runtime::{pool_image_label_refusal, PoolImageLabelRefusal};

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
// formal: core — Apply the exact current runtime and bootstrap labels before pool admission. | runtime_bootstrap::require_pool_image_labels
pub fn admit_pool_image(image: &crate::RuntimeImage) -> Result<()> {
    require_pool_image_labels(
        image,
        crate::RUNTIME_CONTRACT_VERSION,
        crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
    )
}

// formal: blocked — Project the two image labels and retain the precise refusal details. | BTreeMap and String | The map supplies the two label observations. The neutral contract proves their refusal order. | pool_images_must_explicitly_support_both_runtime_and_assignment_contracts
pub(crate) fn require_pool_image_labels(
    image: &crate::RuntimeImage,
    runtime_version: &str,
    bootstrap_version: &str,
) -> Result<()> {
    let runtime = image.labels.get(crate::RUNTIME_CONTRACT_LABEL);
    let bootstrap = image.labels.get(RUNTIME_BOOTSTRAP_LABEL);
    match pool_image_label_refusal(
        runtime.map(String::as_str),
        bootstrap.map(String::as_str),
        runtime_version,
        bootstrap_version,
    ) {
        None => Ok(()),
        Some(PoolImageLabelRefusal::RuntimeContract) => Err(crate::RuntimeContract::mismatch(
            &image.uri,
            runtime_version,
            runtime,
        )),
        Some(PoolImageLabelRefusal::BootstrapContract) => Err(AdapterError::Rejected(
            "image does not support runtime pool assignment".into(),
        )),
    }
}

#[cfg(test)]
#[path = "runtime_bootstrap_tests.rs"]
mod tests;
