use cma_sandbox_adapter::guarded_close_telemetry::{self, GuardedMutationTrace};
use http::StatusCode;
use serde::de::DeserializeOwned;

use super::RuntimeEndpoint;
use crate::wire::{v4::MutationRefusal, FencedReceipt};
use crate::AdapterError;

type MutationReply<T> = crate::Result<Result<FencedReceipt<T>, MutationRefusal>>;

// formal: blocked — Forward the guarded response and the original route validators. | Cross-crate Adapter decode_guarded_mutation | Pass the original endpoint fields and return the typed result. | matching_guarded_receipt_records_its_fence
pub(in crate::hosted) fn decode_guarded_mutation<T: DeserializeOwned>(
    endpoint: &RuntimeEndpoint,
    operation: &'static str,
    rt_op_id: &str,
    request_fence: u64,
    status: StatusCode,
    bytes: &[u8],
    validate: impl FnOnce(&T) -> crate::Result<()>,
) -> MutationReply<T> {
    guarded_close_telemetry::decode_guarded_mutation(
        GuardedMutationTrace {
            operation,
            rt_op_id,
            request_fence,
            sandbox_id: endpoint
                .native_identity()
                .and_then(|identity| identity.sandbox_id.as_deref()),
            runtime_pod_uid: endpoint
                .native_binding()
                .map(|(_, pod)| pod.pod_uid.as_str()),
        },
        status,
        bytes,
        validate,
        || AdapterError::Rejected("invalid guarded runtime response".into()),
        |status| AdapterError::Unavailable(format!("guarded runtime request returned {status}")),
    )
}

#[cfg(test)]
#[path = "guarded_close_telemetry_tests.rs"]
mod tests;
