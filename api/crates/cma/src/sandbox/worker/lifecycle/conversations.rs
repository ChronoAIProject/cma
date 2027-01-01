//! Dispatch one fenced reopen to the verified retained runtime.

use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::RestoreAndReopenBatchResponse;
use layer3_adapter::{AdapterError, Result, RuntimeHandle, RuntimeStatusRequest, SandboxAdapter};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::reopen_owned::RetainedReopenBatch;

/// Record this identity with the operation before dispatch. An unchanged retry
/// must match the original payload, even when the receipt body omits part of it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetainedReopenDispatch {
    pub(crate) runtime_id: String,
    pub(crate) payload_sha256: String,
}

pub(crate) struct DispatchedRetainedReopen {
    batch: RetainedReopenBatch,
    runtime: RuntimeHandle,
    response: RestoreAndReopenBatchResponse,
}

impl DispatchedRetainedReopen {
    pub(crate) fn receipt(&self) -> &RestoreAndReopenBatchResponse {
        &self.response
    }

    pub(super) fn into_parts(
        self,
    ) -> (
        RetainedReopenBatch,
        RuntimeHandle,
        RestoreAndReopenBatchResponse,
    ) {
        (self.batch, self.runtime, self.response)
    }
}

impl RetainedReopenBatch {
    pub(crate) fn dispatch_identity(
        &self,
        runtime: &RuntimeHandle,
    ) -> Result<RetainedReopenDispatch> {
        let request = self.request();
        let payload = serde_json::to_vec(&(&request.provenance, &request.request, &self.positions))
            .map_err(|_| {
                AdapterError::Rejected("retained reopen payload cannot be encoded".into())
            })?;
        Ok(RetainedReopenDispatch {
            runtime_id: runtime.0.clone(),
            payload_sha256: format!("{:x}", Sha256::digest(payload)),
        })
    }

    pub(crate) async fn send(
        self,
        adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<DispatchedRetainedReopen> {
        self.require_dispatch(runtime, admitted)?;
        let request = self.request();
        let receiver = &request
            .provenance
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("retained reopen has no receiver".into()))?
            .runtime;
        let operation = &request.request.rt_op_id;
        tracing::debug!(
            %operation,
            fence = request.authority_fence,
            slots = request.request.agents.len(),
            tombstones = request.request.pending_dir_tombstones.len(),
            "sending retained reopen batch"
        );
        let response = match adapter.restore_and_reopen_batch(runtime, request).await {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!(
                    %operation,
                    fence = request.authority_fence,
                    "retained reopen batch acknowledgement unavailable or refused"
                );
                return Err(error);
            }
        };
        validate_reopen_batch_receipt(request, &response)?;

        // A stable handle may route to a different process while a response
        // is in flight. Observation completes before the publication session.
        let fetched;
        let observed = match response.runtime_status.as_ref() {
            Some(status) => status,
            None => {
                fetched = adapter.runtime_status(runtime).await?;
                &fetched
            }
        };
        observed.validate_for(&RuntimeStatusRequest {
            sandbox_id: receiver.sandbox_id.clone(),
            generation: receiver.generation,
            home_identity: receiver.home_identity.clone(),
        })?;
        if observed.boot_id != receiver.boot_id
            || !observed.installation_ready
            || !observed.credential_ready
            || observed.restore_pending
        {
            return Err(AdapterError::Unavailable(
                "retained reopen receiver changed before publication".into(),
            ));
        }
        Ok(DispatchedRetainedReopen {
            batch: self,
            runtime: runtime.clone(),
            response,
        })
    }

    pub(super) fn require_dispatch(
        &self,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<()> {
        if self.dispatch_identity(runtime)? != *admitted {
            return Err(AdapterError::Rejected(
                "retained reopen differs from its admitted dispatch".into(),
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn dispatched_fixture(
        self,
        runtime: RuntimeHandle,
        response: RestoreAndReopenBatchResponse,
    ) -> DispatchedRetainedReopen {
        DispatchedRetainedReopen {
            batch: self,
            runtime,
            response,
        }
    }
}

#[cfg(test)]
#[path = "conversations_tests.rs"]
mod tests;
