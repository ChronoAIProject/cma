use serde::Serialize;

use crate::Result;

pub use cma_sandbox_contract::provider_finality::{
    RuntimeFinalityReceipt, RuntimeProviderIncarnation, RuntimeProvisionReceipt,
};

// formal: no decision — Forward the same input to the Wire digest and preserve its error.
pub fn provider_request_digest(value: &impl Serialize) -> Result<String> {
    cma_runtime_wire::provider_finality::provider_request_digest(value).map_err(Into::into)
}
pub(crate) use cma_runtime_wire::provider_finality::{digest, identifier};
