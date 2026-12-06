use std::sync::Arc;

use axum::http::HeaderMap;

use super::{Action, IdentifiedPayload, Supervisor, Target};
use crate::{
    failure::Result,
    link::ownership::{invalid_target, MutationOwner},
    mutation_ledger::{Fenced, Mutation, MutationLifetime},
    supervisor::MutationObservation,
};
use layer3_adapter::wire::{AgentStartupAccessTool, FencedReceipt, FencedRequest};
use serde::{de::DeserializeOwned, Serialize};

tokio::task_local! {
    static STARTUP_ACCESS_TOOL: Option<AgentStartupAccessTool>;
}

pub(crate) fn startup_access_tool() -> Option<serde_json::Value> {
    STARTUP_ACCESS_TOOL
        .try_with(|tool| tool.as_ref().and_then(|tool| tool.mcp_server().ok()))
        .ok()
        .flatten()
}

pub(super) fn observe<P: IdentifiedPayload>(
    supervisor: &Supervisor,
    request: &FencedRequest<P>,
    target: &Target,
    fingerprint: &Result<[u8; 32]>,
    action: &'static str,
) -> MutationObservation {
    let slot = match target {
        Target::Slot(slot, _) | Target::Reopen(slot, _) => Some(slot.as_str()),
        Target::Sandbox | Target::Credential | Target::Workspace(..) => None,
    };
    MutationObservation::new(
        supervisor,
        action,
        request.request.rt_op_id(),
        request.authority_fence,
        request.provenance.as_ref(),
        fingerprint.as_ref().ok(),
        slot,
    )
}

pub(super) async fn dispatch<P, R>(
    supervisor: Arc<Supervisor>,
    headers: HeaderMap,
    request: FencedRequest<P>,
    target: Target,
    fingerprint: Result<[u8; 32]>,
    Action {
        name: action,
        descendants,
        home_bound,
        sandbox_owner_for_slot,
        effect,
        checks,
    }: Action<P, R>,
) -> Fenced<FencedReceipt<R>>
where
    P: IdentifiedPayload + Send + 'static,
    R: DeserializeOwned + Serialize + Send + 'static,
{
    let mut observation = observe(&supervisor, &request, &target, &fingerprint, action);
    let started = std::time::Instant::now();
    let trace_op = request.request.rt_op_id().to_owned();
    let trace_slot = match &target {
        Target::Slot(slot, _) | Target::Reopen(slot, _) => Some(slot.as_str().to_owned()),
        Target::Sandbox | Target::Credential | Target::Workspace(..) => None,
    };
    let trace_origin_fence = request.provenance.as_ref().map(|p| p.originating_fence);
    crate::restart_spans::emit_receive(
        action,
        supervisor.boot_id(),
        supervisor.runtime_generation(),
        &trace_op,
        trace_slot.as_deref(),
        request.authority_fence,
        trace_origin_fence,
        None,
    );
    let validated = (|| {
        if request.startup_access_tool.as_ref().is_some_and(|tool| {
            !matches!(action, "open_agent_complete" | "restart_agent") || tool.mcp_server().is_err()
        }) {
            return Err(invalid_target());
        }
        let provenance = request.provenance.as_ref().ok_or_else(invalid_target)?;
        supervisor.verify_mutation_runtime(&provenance.runtime)?;
        let target = target.resolve(&supervisor, provenance)?;
        let owner =
            MutationOwner::from_headers(&headers, provenance, target.slot, sandbox_owner_for_slot)?;
        observation.presented_owner_epoch = match &owner {
            MutationOwner::Agent(_, owner) => owner.as_ref().map(|owner| owner.epoch),
            MutationOwner::Sandbox(_, owner) | MutationOwner::PreparedSlot { owner, .. } => {
                owner.as_ref().map(|owner| owner.epoch)
            }
        };
        let mutation = Mutation {
            scope: target.scope,
            action,
            rt_op_id: request.request.rt_op_id().to_owned(),
            originating_fence: provenance.originating_fence,
            fingerprint: fingerprint?,
            descendants,
            lifetime: if home_bound {
                MutationLifetime::Home
            } else {
                MutationLifetime::Runtime {
                    boot_id: provenance.runtime.boot_id.clone(),
                }
            },
            historical_workspace: target.workspace,
            historical_worktree: target.worktree,
        };
        Ok((owner, mutation))
    })();
    let (owner, mutation) = match validated {
        Ok(ready) => ready,
        Err(error) => {
            let result = Err(error);
            crate::restart_spans::emit_ack(
                action,
                supervisor.boot_id(),
                supervisor.runtime_generation(),
                &trace_op,
                trace_slot.as_deref(),
                request.authority_fence,
                trace_origin_fence,
                observation.presented_owner_epoch,
                false,
                None,
                started,
                &result,
            );
            observation.record(&result);
            return result;
        }
    };

    let fence = request.authority_fence;
    // The task retains the observation and permit if the HTTP waiter disconnects.
    // Dropping an unfinished observation records an interruption even without a waiter.
    let result = tokio::spawn(async move {
        let ((result, replayed), recorded_decision) =
            crate::restart_spans::scope_ledger_decision(crate::supervisor::scope_mutation_replay(
                STARTUP_ACCESS_TOOL.scope(request.startup_access_tool, async {
                    // Validate both precheck permits before operation_gate and
                    // reacquire both live under operation_gate inside dispatch.
                    let prepared_slot = match &owner {
                        MutationOwner::PreparedSlot { slot, .. } => {
                            Some(supervisor.manager_ownership.session(slot, None).await?)
                        }
                        _ => None,
                    };
                    let session = owner.session(&supervisor).await?;
                    let mut sessions = Vec::with_capacity(2);
                    if let Some(slot) = prepared_slot.as_ref() {
                        sessions.push(slot);
                    }
                    sessions.push(&session);
                    observation.confirmed_owner_epoch = observation.presented_owner_epoch;
                    let payload = request.request;
                    supervisor
                        .dispatch_mutation_with_sessions(
                            fence, mutation, payload, &sessions, effect, checks,
                        )
                        .await
                }),
            ))
            .await;
        crate::restart_spans::emit_ack(
            action,
            supervisor.boot_id(),
            supervisor.runtime_generation(),
            &trace_op,
            trace_slot.as_deref(),
            fence,
            trace_origin_fence,
            observation.confirmed_owner_epoch,
            replayed,
            recorded_decision,
            started,
            &result,
        );
        observation.replayed = replayed;
        observation.record(&result);
        result
    })
    .await
    .unwrap_or_else(|_| Err(MutationObservation::interrupted()));
    result.map(|result| result.map(|receipt| FencedReceipt::new(fence, receipt)))
}

#[cfg(test)]
mod tests;
