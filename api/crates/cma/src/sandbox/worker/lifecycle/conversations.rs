//! Dispatch one fenced reopen to the verified retained runtime.

use cma_operation_runner::fenced_timeout::revive_rules::{
    qualify_retained_reopen_publication_boot, retained_reopen_send, ReopenSend, ReopenSendStep,
    ReviveBoot, ReviveSuccessorRefusal,
};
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

    // formal: blocked — Send only the admitted payload to its recorded receiver, validate the receipt, observe exactly one Runtime Status and return the original batch and reply. | Encoding, authenticated Wire transport and Runtime Status awaits | retained_reopen_send preserves dispatch, receiver, receipt and status selection, and qualify_retained_reopen_publication_boot checks status before boot readiness. | sandbox::worker::lifecycle::conversations::tests::retained_reopen_status_read_runs_only_when_the_receipt_omits_status
    pub(crate) async fn send(
        self,
        adapter: &dyn SandboxAdapter,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<DispatchedRetainedReopen> {
        self.require_dispatch(runtime, admitted)?;
        let request = self.request();
        let receiver = match retained_reopen_send::<(), _, (), (), AdapterError>(
            ReopenSend::Receiver(request.provenance.as_ref().map(|scope| &scope.runtime)),
        ) {
            ReopenSendStep::Transmit(receiver) => receiver,
            ReopenSendStep::MissingReceiver => {
                return Err(AdapterError::Rejected("retained reopen has no receiver".into()))
            }
            _ => unreachable!("the request receiver was just observed"),
        };
        let operation = &request.request.rt_op_id;
        tracing::debug!(
            %operation,
            fence = request.authority_fence,
            slots = request.request.agents.len(),
            tombstones = request.request.pending_dir_tombstones.len(),
            "sending retained reopen batch"
        );
        let transmitted = adapter.restore_and_reopen_batch(runtime, request).await;
        let response = match retained_reopen_send::<(), (), (), _, AdapterError>(
            ReopenSend::Transmitted(transmitted),
        ) {
            ReopenSendStep::CheckReceipt(response) => response,
            ReopenSendStep::Refused(error) => {
                tracing::warn!(
                    %operation,
                    fence = request.authority_fence,
                    "retained reopen batch acknowledgement unavailable or refused"
                );
                return Err(error);
            }
            _ => unreachable!("the transport result was just observed"),
        };

        // A stable handle may route to a different process while a response
        // is in flight. Observation completes before the publication session.
        let fetched;
        let receipt = validate_reopen_batch_receipt(request, &response)
            .map(|()| response.runtime_status.as_ref())
            .map_err(AdapterError::from);
        let observed = match retained_reopen_send::<(), (), _, (), _>(
            ReopenSend::Receipt(receipt),
        ) {
            ReopenSendStep::Observe(status) => status,
            ReopenSendStep::Fetch => {
                let result = adapter.runtime_status(runtime).await;
                fetched = match retained_reopen_send::<(), (), _, (), AdapterError>(
                    ReopenSend::Fetched(result),
                ) {
                    ReopenSendStep::UseFetched(status) => status,
                    ReopenSendStep::Refused(error) => return Err(error),
                    _ => unreachable!("the fallback status was just read"),
                };
                &fetched
            }
            ReopenSendStep::Refused(error) => return Err(error),
            _ => unreachable!("the receipt was just verified"),
        };
        let validated = observed.validate_for(&RuntimeStatusRequest {
            sandbox_id: receiver.sandbox_id.clone(),
            generation: receiver.generation,
            home_identity: receiver.home_identity.clone(),
        });
        let ready = qualify_retained_reopen_publication_boot(
            validated,
            &receiver.boot_id,
            ReviveBoot {
                id: &observed.boot_id,
                installation_ready: observed.installation_ready,
                restore_pending: observed.restore_pending,
            },
            observed.credential_ready,
        )
        .map_err(|refusal| match refusal {
            ReviveSuccessorRefusal::Status(error) => error.into(),
            ReviveSuccessorRefusal::Boot => AdapterError::Unavailable(
                "retained reopen receiver changed before publication".into(),
            ),
        });
        let material = ready.map(|()| DispatchedRetainedReopen {
            batch: self,
            runtime: runtime.clone(),
            response,
        });
        match retained_reopen_send::<(), (), (), _, AdapterError>(ReopenSend::Validated(material)) {
            ReopenSendStep::Complete(dispatched) => Ok(dispatched),
            ReopenSendStep::Refused(error) => Err(error),
            _ => unreachable!("the exact publication boot was just checked"),
        }
    }

    // formal: no decision — Encode the original payload and pass both dispatch identities to the comparison. | cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_send | sandbox::worker_tests::owned_reopen_tests::unchanged_retained_dispatch_replays_and_only_acknowledges_its_original_tombstones
    pub(super) fn require_dispatch(
        &self,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<()> {
        let computed = match retained_reopen_send::<_, (), (), (), AdapterError>(
            ReopenSend::Encoded(self.dispatch_identity(runtime)),
        ) {
            ReopenSendStep::Compare(dispatch) => dispatch,
            ReopenSendStep::Refused(error) => return Err(error),
            _ => unreachable!("the dispatch identity was just calculated"),
        };
        match retained_reopen_send::<(), (), (), (), AdapterError>(ReopenSend::Dispatch(
            (&computed.runtime_id, &computed.payload_sha256),
            (&admitted.runtime_id, &admitted.payload_sha256),
        )) {
            ReopenSendStep::ReadReceiver => Ok(()),
            ReopenSendStep::ChangedDispatch => Err(AdapterError::Rejected(
                "retained reopen differs from its admitted dispatch".into(),
            )),
            _ => unreachable!("the admitted dispatch was just compared"),
        }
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
