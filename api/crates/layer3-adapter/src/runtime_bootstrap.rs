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
// formal: no decision — Select the current image route in cma_sandbox_contract::native_pool::native_pool_image.
pub fn admit_pool_image(image: &crate::RuntimeImage) -> Result<()> {
    qualify_pool_image(image, false)
}

// formal: no decision — Pass both exact labels to cma_sandbox_contract::native_pool::native_pool_image and carry its reason into the original AdapterError.
pub(crate) fn qualify_pool_image(image: &crate::RuntimeImage, recorded: bool) -> Result<()> {
    use cma_sandbox_contract::native_pool::{native_pool_image, NativePoolImage};

    let contract = image
        .labels
        .get(crate::RUNTIME_CONTRACT_LABEL)
        .map(String::as_str);
    let bootstrap = image
        .labels
        .get(RUNTIME_BOOTSTRAP_LABEL)
        .map(String::as_str);
    let current = crate::RUNTIME_CONTRACT_VERSION;
    match native_pool_image(
        recorded,
        contract,
        bootstrap,
        current,
        crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
    ) {
        NativePoolImage::ContractMismatch => Err(crate::RuntimeContractMismatch {
            image: image.uri.clone(),
            expected: current.into(),
            found: contract.map(str::to_owned),
        }
        .into()),
        NativePoolImage::BootstrapMismatch(detail) => Err(AdapterError::Rejected(detail.into())),
        NativePoolImage::Accepted => Ok(()),
    }
}

#[cfg(test)]
#[path = "runtime_bootstrap_tests.rs"]
mod tests;
