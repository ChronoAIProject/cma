//! Choose the durable transition before the worker can schedule another effect.
use crate::store::native_prepared::NativePreparedWorkspaceProof;
use cma_sandbox_ops::worker::prepared_create_rules::{prepared_completion, PreparedCompletion};
use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer3_adapter::{AdapterError, Result};

pub(super) type PreparedStep = (WarmSandbox, Option<NativePreparedWorkspaceProof>);

pub(in crate::sandbox) fn complete_step(
    original: &WarmSandbox,
    original_proof: Option<&NativePreparedWorkspaceProof>,
    result: Result<PreparedStep>,
) -> (WarmSandbox, Option<NativePreparedWorkspaceProof>, u64) {
    match result {
        Ok((next, proof)) => {
            let completion = prepared_completion(Ok(next.state == WarmSandboxState::Ready));
            (next, proof, completion.delay_seconds)
        }
        Err(error) => {
            // Readiness is not retirement authority during initial preparation.
            // Ready maintenance exhausts its retry inside the original claim.
            let completion = prepared_completion(Err((
                matches!(
                    original.state,
                    WarmSandboxState::Preparing | WarmSandboxState::Bootstrapping
                ),
                matches!(
                    error,
                    AdapterError::RuntimeStartupHold(_)
                        | AdapterError::Unavailable(_)
                        | AdapterError::NativeClaimNotReady(_)
                ),
            )));
            let retry = completion.action == PreparedCompletion::KeepOriginal;
            // Runtime error details can contain output. Log only safe identity and disposition.
            tracing::warn!(sandbox_id = %original.id, retry, "native preparation effect deferred");
            let mut next = original.clone();
            if retry {
                (next, original_proof.cloned(), completion.delay_seconds)
            } else {
                next.state = WarmSandboxState::Retiring;
                (next, None, completion.delay_seconds)
            }
        }
    }
}
