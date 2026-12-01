//! Dispatch one fenced reopen to the verified retained runtime.

use layer3_adapter::wire::v4::RestoreAndReopenBatchResponse;
use layer3_adapter::{AdapterError, Result, RuntimeHandle, RuntimeStatusRequest, SandboxAdapter};

use super::reopen_owned::RetainedReopenBatch;

impl RetainedReopenBatch {
    pub(crate) async fn send(
        &self,
        adapter: &dyn SandboxAdapter,
        runtime: &RuntimeHandle,
    ) -> Result<RestoreAndReopenBatchResponse> {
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

        // The handle can route to a replacement boot while a prior response is
        // in flight. Take the final receiver observation before the DB session.
        let observed = adapter.runtime_status(runtime).await?;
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
        Ok(response)
    }
}
