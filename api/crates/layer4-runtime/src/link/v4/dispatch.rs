use std::sync::Arc;

use axum::http::HeaderMap;

use super::{Action, IdentifiedPayload, Supervisor, Target};
use crate::{
    failure::Result,
    link::ownership::{invalid_target, MutationOwner},
    mutation_ledger::{Fenced, Mutation, MutationLifetime},
    supervisor::MutationObservation,
};
use layer3_adapter::wire::{FencedReceipt, FencedRequest};
use serde::{de::DeserializeOwned, Serialize};

pub(super) fn observe<P: IdentifiedPayload>(
    supervisor: &Supervisor,
    request: &FencedRequest<P>,
    target: &Target,
    fingerprint: &Result<[u8; 32]>,
    action: &'static str,
) -> MutationObservation {
    let slot = match target {
        Target::Slot(slot, _) | Target::Reopen(slot, _) => Some(slot.as_str()),
        Target::Sandbox | Target::Workspace(..) => None,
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
        effect,
        checks,
    }: Action<P, R>,
) -> Fenced<FencedReceipt<R>>
where
    P: IdentifiedPayload + Send + 'static,
    R: DeserializeOwned + Serialize + Send + 'static,
{
    let mut observation = observe(&supervisor, &request, &target, &fingerprint, action);
    let validated = (|| {
        let provenance = request.provenance.as_ref().ok_or_else(invalid_target)?;
        supervisor.verify_mutation_runtime(&provenance.runtime)?;
        let target = target.resolve(&supervisor, provenance)?;
        let owner = MutationOwner::from_headers(&headers, provenance, target.slot)?;
        observation.presented_owner_epoch = match &owner {
            MutationOwner::Agent(_, owner) => owner.as_ref().map(|owner| owner.epoch),
            MutationOwner::Sandbox(_, owner) => owner.as_ref().map(|owner| owner.epoch),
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
            observation.record(&result);
            return result;
        }
    };

    let fence = request.authority_fence;
    // The task retains the observation and permit if the HTTP waiter disconnects.
    // Dropping an unfinished observation records an interruption even without a waiter.
    let result = tokio::spawn(async move {
        let result = async {
            let session = owner.session(&supervisor).await?;
            observation.confirmed_owner_epoch = observation.presented_owner_epoch;
            let payload = request.request;
            let session = Some(&session);
            match checks {
                Some(checks) => {
                    supervisor
                        .dispatch_mutation_checked(
                            fence,
                            mutation,
                            payload,
                            session,
                            effect,
                            Some(checks),
                        )
                        .await
                }
                None => {
                    supervisor
                        .dispatch_mutation(fence, mutation, payload, session, effect)
                        .await
                }
            }
        }
        .await;
        observation.record(&result);
        result
    })
    .await
    .unwrap_or_else(|_| Err(MutationObservation::interrupted()));
    result.map(|result| result.map(|receipt| FencedReceipt::new(fence, receipt)))
}

#[cfg(test)]
mod tests;
