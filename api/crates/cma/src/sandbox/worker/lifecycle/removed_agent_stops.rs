//! Settle the prior writers named by an admitted retained reopen.

use futures_util::future::BoxFuture;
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

/// Keep the retained Stop exchanges off the reopen worker's future stack.
// formal: blocked — Reserve each exact deleted slot under its durable dispatch and send its Stop under current Agent and Sandbox custody. | MongoDB and authenticated Runtime effects | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_after_offline_agent_delete_replays_lost_stop
pub(in crate::sandbox) fn stop_removed_agents<'a>(
    store: &'a MongoSandboxStore,
    adapter: &'a dyn SandboxAdapter,
    owners: Option<&'a OwnershipCoordinator>,
    ctx: &'a OperationContext,
    runtime: &'a RuntimeHandle,
    dispatch: &'a RetainedReopenDispatch,
    batch: &'a RetainedReopenBatch,
) -> BoxFuture<'a, Result<(), RetainedEffectError>> {
    Box::pin(async move {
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
                .ok_or(RetainedEffectError::CustodyLost)?
                .map_err(stop_error)?;
        }
        Ok(())
    })
}

fn stop_error(error: AdapterError) -> RetainedEffectError {
    match error {
        AdapterError::AccessRevoked | AdapterError::StaleFence { .. } => {
            RetainedEffectError::CustodyLost
        }
        AdapterError::RuntimeCapacity(_) => AdapterError::Unavailable(error.to_string()).into(),
        other => other.into(),
    }
}
