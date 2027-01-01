//! Only the original bound-runtime inspection can authorize parking.
use std::{
    future::Future,
    sync::{Arc, OnceLock},
    time::SystemTime,
};

use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentWorkerStore, SandboxStoreError},
        Agent, RuntimeBinding, Sandbox,
    },
};
use layer3_adapter::owner_protocol::{
    InspectionRefusal, OwnershipFailure, OwnershipFailureReason, StagingInspectionRefusal,
};

use super::{
    inspection_park_rules::{
        inspection_start_route, matches_inspection_refusal, InspectionOwner, InspectionRefusalClass,
    },
    support::WorkerFailure,
};

pub struct Inspection {
    claimed: Agent,
    lease: ActiveOpLease,
    binding: RuntimeBinding,
    refusal: InspectionRefusal,
}

tokio::task_local! {
    pub static ATTEMPT: Option<Arc<OnceLock<Inspection>>>;
}

// formal: blocked — Observe refusal from the original scoped runtime read and retain its original claim and lease. | Tokio task-local scope and Adapter observation | qualify_numbered_inspection | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
pub async fn observe<F: Future>(
    agent: &Agent,
    sandbox: &Sandbox,
    lease: Option<&ActiveOpLease>,
    staging_expiry: Option<SystemTime>,
    read: F,
) -> F::Output {
    if let (Ok(Some(attempt)), Some(binding), Some(lease)) =
        (ATTEMPT.try_with(Clone::clone), &sandbox.runtime, lease)
    {
        let claimed = agent.clone();
        let lease = lease.clone();
        let binding = binding.clone();
        let staging_refusal = staging_expiry
            .map(|expiry| StagingInspectionRefusal::new(binding.runtime_id.clone(), expiry));
        return layer3_adapter::owner_protocol::observe_inspection_failure(
            move |refusal| {
                let _ = attempt.set(Inspection {
                    claimed: claimed.clone(),
                    lease: lease.clone(),
                    binding: binding.clone(),
                    refusal,
                });
            },
            staging_refusal,
            read,
        )
        .await;
    }
    read.await
}

const INSPECTION_HANDOFF: &str = "agent_inspection_handoff_unconfirmed";

// formal: blocked — Confirm the observed binding through the configured Store and preserve the retry diagnostic. | Store feature and Store future | qualify_numbered_inspection | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
pub async fn confirm_inspection(
    store: &dyn AgentWorkerStore,
    agent: &Agent,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<(), WorkerFailure> {
    if !store.agent_inspection_parking_enabled() {
        return Ok(());
    }
    if let Some(binding) = &sandbox.runtime {
        store
            .confirm_agent_inspection(agent, lease, binding)
            .await
            .map_err(|_| {
                WorkerFailure::retryable(
                    INSPECTION_HANDOFF,
                    "inspection handoff could not be confirmed",
                )
            })?;
    }
    Ok(())
}

// formal: blocked — Park only the qualified numbered inspection and pass its exact original provenance to the Store. | Store future | inspection_start_route | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
pub async fn park_numbered_inspection(
    store: &dyn AgentWorkerStore,
    token: &OwnershipToken,
    observed: &OnceLock<Inspection>,
) -> Result<bool, SandboxStoreError> {
    let Some(inspection) = qualify_numbered_inspection(observed, token) else {
        return Ok(false);
    };
    store
        .park_agent_inspection(
            token,
            inspection.claimed,
            inspection.lease,
            inspection.binding,
            inspection.failure,
        )
        .await
}

struct QualifiedInspection<'a> {
    pub claimed: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub binding: &'a RuntimeBinding,
    pub failure: OwnershipFailure,
}

// formal: blocked — Project the original Adapter reason into the downstream proof and preserve the exact lease and binding. | Adapter inspection evidence and OnceLock | inspection_start_route | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
fn qualify_numbered_inspection<'a>(
    observed: &'a OnceLock<Inspection>,
    token: &OwnershipToken,
) -> Option<QualifiedInspection<'a>> {
    let inspection = observed.get()?;
    let refusal = &inspection.refusal;
    let (returned, admitted) = inspection_owners(refusal, token);
    let failure = inspection_failure_class(refusal.failure.reason);
    if !inspection_start_route(
        returned,
        admitted,
        refusal.receiver.runtime_id(),
        Some(&inspection.binding.runtime_id),
        inspection.lease.op_kind,
        failure,
    ) {
        return None;
    }
    Some(QualifiedInspection {
        claimed: &inspection.claimed,
        lease: &inspection.lease,
        binding: &inspection.binding,
        failure: refusal.failure,
    })
}

// formal: blocked — Classify every original Adapter refusal for the StartAgent timeout exception. | Adapter OwnershipFailureReason | inspection_start_route | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
pub fn inspection_failure_class(reason: OwnershipFailureReason) -> InspectionRefusalClass {
    match reason {
        OwnershipFailureReason::Deadline => InspectionRefusalClass::Deadline,
        OwnershipFailureReason::TransportUnavailable => {
            InspectionRefusalClass::TransportUnavailable
        }
        OwnershipFailureReason::MissingRoute
        | OwnershipFailureReason::ProtocolMismatch
        | OwnershipFailureReason::LeaseMismatch
        | OwnershipFailureReason::HttpAuthRefused
        | OwnershipFailureReason::HttpRefused
        | OwnershipFailureReason::MalformedReply
        | OwnershipFailureReason::LocalCapacityRefused
        | OwnershipFailureReason::AuthorityLost => InspectionRefusalClass::Other,
    }
}

// formal: blocked — Borrow the actual Adapter and admitted owner for the retained runtime check. | opaque Adapter receiver and owner | matches_inspection_refusal | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
pub fn matches_retained_inspection(
    refusal: &InspectionRefusal,
    token: &OwnershipToken,
    bound_runtime: Option<&str>,
) -> bool {
    let (returned, admitted) = inspection_owners(refusal, token);
    matches_inspection_refusal(
        returned,
        admitted,
        refusal.receiver.runtime_id(),
        bound_runtime,
    )
}

// formal: no decision — Borrow the raw owner fields without changing their source.
fn inspection_owners<'a>(
    refusal: &'a InspectionRefusal,
    token: &'a OwnershipToken,
) -> (InspectionOwner<'a>, InspectionOwner<'a>) {
    (
        InspectionOwner {
            agent: &refusal.owner.agent_id,
            member: &refusal.owner.instance_id,
            epoch: refusal.owner.epoch,
            protocol: refusal.owner.protocol,
        },
        InspectionOwner {
            agent: token.agent_id.as_str(),
            member: &token.instance_id,
            epoch: token.epoch,
            protocol: token.protocol,
        },
    )
}
