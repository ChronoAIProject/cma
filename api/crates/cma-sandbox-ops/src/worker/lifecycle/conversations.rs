//! Dispatch one fenced reopen to the verified retained runtime.

use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::RestoreAndReopenBatchResponse;
use layer3_adapter::{AdapterError, Result, RuntimeHandle, RuntimeStatusRequest, SandboxAdapter};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::reopen_owned::RetainedReopenBatch;
use super::reopen_rules::{reopen_dispatch_matches, reopen_receiver_ready};

/// Record this identity with the operation before dispatch. An unchanged retry
/// must match the original payload, even when the receipt body omits part of it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedReopenDispatch {
    pub runtime_id: String,
    pub payload_sha256: String,
}

pub struct DispatchedRetainedReopen {
    batch: RetainedReopenBatch,
    runtime: RuntimeHandle,
    response: RestoreAndReopenBatchResponse,
}

impl DispatchedRetainedReopen {
    // formal: no decision — Borrow the exact provider response.
    pub fn receipt(&self) -> &RestoreAndReopenBatchResponse {
        &self.response
    }

    // formal: no decision — Return the dispatched batch, runtime and response in that order.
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
    #[expect(
        clippy::result_large_err,
        reason = "Preserve the legacy adapter contract"
    )]
    // formal: blocked — Bind the dispatch to the handle and exact serialized payload. | serde_json::to_vec and sha2::Sha256 | Include provenance, request and positions in order. The dispatch comparison is proved by reopen_dispatch_matches. | reopen::dispatch_refuses_changed_payload_before_provider_io
    pub fn dispatch_identity(&self, runtime: &RuntimeHandle) -> Result<RetainedReopenDispatch> {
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

    // formal: blocked — Dispatch and confirm the serving replacement boot. | SandboxAdapter async calls and runtime_bootstrap::validate_reopen_batch_receipt | require_dispatch precedes provider I/O. Check the wire receipt before status fallback, then use reopen_receiver_ready on the observed boot. | reopen::dispatch_confirms_the_receipt_before_requesting_status
    pub async fn send(
        self,
        adapter: &dyn SandboxAdapter,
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
        if !reopen_receiver_ready(
            &receiver.boot_id,
            &observed.boot_id,
            observed.installation_ready,
            observed.credential_ready,
            observed.restore_pending,
        ) {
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

    #[expect(
        clippy::result_large_err,
        reason = "Preserve the legacy adapter contract"
    )]
    // formal: blocked — Check the recorded dispatch against the current request. | serde_json::to_vec and sha2::Sha256 in dispatch_identity | Compare the exact handle and digest with reopen_dispatch_matches. | reopen::dispatch_refuses_changed_payload_before_provider_io
    pub(super) fn require_dispatch(
        &self,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<()> {
        let requested = self.dispatch_identity(runtime)?;
        if !reopen_dispatch_matches(
            (&admitted.runtime_id, &admitted.payload_sha256),
            (&requested.runtime_id, &requested.payload_sha256),
        ) {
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
