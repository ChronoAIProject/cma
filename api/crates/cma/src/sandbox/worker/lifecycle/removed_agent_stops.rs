//! Settle the prior writers named by an admitted retained reopen.

use std::time::Duration;

use layer2_core::agent_ownership::{AgentPlacementTarget, OwnershipCoordinator};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer3_adapter::wire::v4::{MutationProvenance, StopAgentPayload};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AdapterError, AgentSlot, RuntimeHandle, SandboxAdapter};

use super::conversations::RetainedReopenDispatch;
use super::reopen_owned::RetainedReopenBatch;
use super::support::{retained_store_error, RetainedEffectError};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::with_confirmed_sandbox_receiver;
use crate::store::MongoSandboxStore;

pub(in crate::sandbox) async fn stop_removed_agents(
    store: &MongoSandboxStore,
    adapter: &dyn SandboxAdapter,
    owners: Option<&OwnershipCoordinator>,
    ctx: &OperationContext,
    runtime: &RuntimeHandle,
    dispatch: &RetainedReopenDispatch,
    batch: &RetainedReopenBatch,
) -> Result<(), RetainedEffectError> {
    batch.require_dispatch(runtime, dispatch)?;
    let request = batch.request();
    let receiver = &request
        .provenance
        .as_ref()
        .ok_or(RetainedEffectError::CustodyLost)?
        .runtime;
    let stops = store
        .reserve_retained_delete_stops(ctx, runtime, &dispatch.payload_sha256, request)
        .await
        .map_err(retained_store_error)?;
    for target in stops {
        let slot = target.agent.as_str();
        let operation = DeterministicKeyTree::new(slot, &receiver.boot_id, target.fence)
            .supervisor_operation_key("retained_delete_stop");
        let stop = FencedRequest::new_v4(
            target.fence,
            StopAgentPayload {
                rt_op_id: operation.to_string(),
                slot: AgentSlot::new(slot),
            },
            MutationProvenance {
                originating_fence: target.fence,
                runtime: receiver.clone(),
                workspace_id: Some(target.workspace.to_string()),
            },
        );
        // Replicas use the ordinary Agent owner route for this exact slot. A
        // Sandbox grant alone cannot be used as the authorization for Stop.
        let authority = match owners {
            Some(owners) => {
                let placement = AgentPlacementTarget {
                    agent_id: target.agent,
                    sandbox_id: ctx.sandbox_id.clone(),
                };
                let current = owners
                    .acquire_target(&placement)
                    .await
                    .map_err(|error| AdapterError::Unavailable(error.to_string()))?
                    .filter(|owner| owner.token.instance_id == ctx.lease.owner_member)
                    .ok_or_else(|| {
                        AdapterError::Unavailable("removed Agent owner unavailable".into())
                    })?;
                Some(current)
            }
            None => None,
        };
        let effect = async {
            let reply = match authority {
                Some(authority) => authority
                    .run(adapter.stop_agent(runtime, &stop))
                    .await
                    .map_err(|error| AdapterError::Unavailable(error.to_string()))?,
                None => adapter.stop_agent(runtime, &stop).await,
            }?;
            DurableAgentControlReceipt::stop(&stop, reply)?;
            Ok::<(), AdapterError>(())
        };
        with_confirmed_sandbox_receiver(ctx, runtime, receiver, effect)
            .await
            .map_err(retained_store_error)?
            .ok_or(RetainedEffectError::CustodyLost)??;
    }
    Ok(())
}

pub(in crate::sandbox) fn image_update_stop_error(
    error: RetainedEffectError,
) -> super::super::fenced_timeout::PhaseBError {
    use super::super::fenced_timeout::PhaseBError;
    match error {
        RetainedEffectError::CustodyLost => PhaseBError::CustodyLost,
        RetainedEffectError::Adapter(
            AdapterError::AccessRevoked | AdapterError::StaleFence { .. },
        ) => PhaseBError::CustodyLost,
        RetainedEffectError::Adapter(
            AdapterError::Unavailable(_) | AdapterError::RuntimeCapacity(_),
        ) => PhaseBError::RetryAfter(Duration::from_secs(1)),
        RetainedEffectError::Adapter(_) => PhaseBError::Fatal,
    }
}
