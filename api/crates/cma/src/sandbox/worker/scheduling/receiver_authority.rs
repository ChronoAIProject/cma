use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;

use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::hosted::with_acknowledged_sandbox_owner;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeHandle};
use tokio::time::{sleep_until, Instant};

use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::execution::persisted_sandbox_status;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceTarget, TimeoutPersistence,
};
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::store::MongoSandboxStore;

mod acquire;
mod provider_replay;
pub(in crate::sandbox) use provider_replay::{
    image_update_replay_permit, pause_suspend_replay_permit, revive_resume_replay_permit,
};
use provider_replay::{read_provider_replay, ProviderReplay};

fn authorizes_operation(claim: &OperationContext, authority: &SandboxOperationAuthority) -> bool {
    match authority {
        SandboxOperationAuthority::Receiver(receiver) => {
            let owner = &receiver.acknowledgement.owner;
            claim.owner_epoch > 0
                && owner.validate().is_ok()
                && !receiver.handle.0.is_empty()
                && owner.epoch == claim.owner_epoch
                && owner.instance_id == claim.lease.owner_member
                && owner.runtime.sandbox_id == claim.sandbox_id.as_str()
                && Instant::now() < receiver.valid_until
                && (claim.lease.op_kind != MajorOpKind::PauseSandbox
                    || matches!(
                        &claim.quiescence_target,
                        QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity }
                            if receiver.handle.as_str() == runtime_id
                                && owner.runtime.generation == claim.runtime_generation
                                && &owner.runtime.boot_id == boot_id
                                && &owner.runtime.home_identity == home_identity
                    ))
        }
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
            claim.lease.op_kind == MajorOpKind::ProvisionSandbox
                && matches!(
                    claim.quiescence_target,
                    QuiescenceTarget::Allocation {
                        claim: None,
                        controller: None,
                        ..
                    }
                )
                && Instant::now() < *valid_until
        }
    }
}

pub(in crate::sandbox::worker) struct SandboxDispatchAuthority {
    enter_before: Instant,
    entry_witness: Option<&'static str>,
    scope: ReceiverScope,
}

#[derive(Clone)]
struct ReceiverScope {
    routing: DispatchRouting,
    candidate: ScopedCandidate<SandboxId>,
    claim: OperationContext,
    store: Arc<MongoSandboxStore>,
    custody: Arc<dyn SandboxReceiverCustody>,
    stopped: Option<RetainedStartupPolicyPredecessor>,
    provider_replay: Option<ProviderReplay>,
}

tokio::task_local! {
    static RECEIVER_SCOPE: ReceiverScope;
}

impl ReceiverScope {
    fn placement_deadline(&self) -> Option<Instant> {
        let view = self.routing.snapshot(Instant::now())?;
        view.work_scope().filter(|scope| {
            scope.member_instance_id == self.claim.lease.owner_member
                && scope.accepts(&self.candidate)
        })?;
        Some(view.valid_until())
    }

    fn accepts_placement(&self) -> bool {
        self.placement_deadline().is_some()
    }

    fn accepts_claim(&self, claim: &OperationContext) -> bool {
        let mut expected = self.claim.clone();
        expected.lease.lease_until_ms = claim.lease.lease_until_ms;
        expected == *claim && self.accepts_placement()
    }

    async fn confirm_receiver(
        &self,
        claim: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<(ConfirmedSandboxReceiver, OperationContext)>, SandboxStoreError> {
        let mut expected = self.claim.clone();
        expected.lease.lease_until_ms = claim.lease.lease_until_ms;
        expected.owner_epoch = claim.owner_epoch;
        if expected != *claim || claim.owner_epoch < self.claim.owner_epoch {
            return Ok(None);
        }
        if claim.owner_epoch != self.claim.owner_epoch
            && !self
                .store
                .bound_receiver_matches(claim, handle, identity)
                .await?
        {
            return Ok(None);
        }
        let Some(view) = self.routing.snapshot(Instant::now()) else {
            return Ok(None);
        };
        let Some(scope) = view
            .work_scope()
            .filter(|scope| scope.accepts(&self.candidate))
        else {
            return Ok(None);
        };
        if claim.sandbox_id != self.candidate.id
            || claim.lease.owner_member != scope.member_instance_id
        {
            return Ok(None);
        }
        let Some(committed) = self
            .store
            .read_admitted_sandbox_operation(&claim.sandbox_id, self.candidate.shard_id)
            .await?
        else {
            return Ok(None);
        };
        let mut expected = claim.clone();
        expected.lease.lease_until_ms = committed.lease.lease_until_ms;
        if committed != expected || !self.accepts_placement() {
            return Ok(None);
        }
        let Some(authority) = self.custody.confirm_operation(&scope, &committed).await? else {
            return Ok(None);
        };
        if !authorizes_operation(&committed, &authority) {
            return Ok(None);
        }
        let SandboxOperationAuthority::Receiver(receiver) = authority else {
            return Ok(None);
        };
        if receiver.handle != *handle || receiver.acknowledgement.owner.runtime != *identity {
            return Ok(None);
        }
        let status = persisted_sandbox_status(committed.lease.op_kind)?;
        let phases = self.store.sandbox_phases(status.as_str());
        let valid = matches!(
            phases.confirm_claim(&committed).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) && self.accepts_placement();
        Ok(valid.then_some((receiver, committed)))
    }
}

pub(in crate::sandbox) fn require_sandbox_provider_placement(
    claim: &OperationContext,
) -> Result<(), PhaseBError> {
    if RECEIVER_SCOPE
        .try_with(|scope| scope.accepts_claim(claim))
        .unwrap_or(false)
    {
        return Ok(());
    }
    Err(PhaseBError::CustodyLost)
}

pub(in crate::sandbox) fn stopped_sandbox_provider(
    claim: &OperationContext,
) -> Result<Option<RetainedStartupPolicyPredecessor>, PhaseBError> {
    require_sandbox_provider_placement(claim)?;
    RECEIVER_SCOPE
        .try_with(|scope| scope.stopped.clone())
        .map_err(|_| PhaseBError::CustodyLost)
}

/// Obtain current authority for a known boot immediately before a slotless send.
/// Provisioning can replace the boot during the enclosing operation.
pub(in crate::sandbox) async fn with_confirmed_sandbox_receiver<F: Future>(
    claim: &OperationContext,
    handle: &RuntimeHandle,
    identity: &RuntimeIdentity,
    effect: F,
) -> Result<Option<F::Output>, SandboxStoreError> {
    let Ok(scope) = RECEIVER_SCOPE.try_with(Clone::clone) else {
        return Ok(None);
    };
    let Some((receiver, committed)) = scope.confirm_receiver(claim, handle, identity).await? else {
        return Ok(None);
    };
    Ok(send_while_authorized(
        receiver.valid_until,
        || scope.accepts_placement(),
        || scope.custody.dispatch_confirmed(&committed),
        with_acknowledged_sandbox_owner(handle, &receiver.acknowledgement, effect),
    )
    .await)
}

async fn send_while_authorized<F: Future>(
    valid_until: Instant,
    accepts_placement: impl FnOnce() -> bool,
    accepted: impl FnOnce(),
    effect: F,
) -> Option<F::Output> {
    run_until(valid_until, async {
        if !accepts_placement() || Instant::now() >= valid_until {
            return None;
        }
        accepted();
        Some(effect.await)
    })
    .await
    .flatten()
}

impl SandboxDispatchAuthority {
    pub(in crate::sandbox::worker) async fn run<F: Future>(&self, effect: F) -> Option<F::Output> {
        if Instant::now() >= self.enter_before {
            return None;
        }
        let effect = async {
            if Instant::now() >= self.enter_before {
                return None;
            }
            if let Some(event) = self.entry_witness {
                crate::sandbox::scoped_sandbox_effects::trace_dispatch(&self.scope.claim, event);
            }
            Some(effect.await)
        };
        while_placed(
            || self.scope.placement_deadline(),
            RECEIVER_SCOPE.scope(self.scope.clone(), effect),
        )
        .await
        .flatten()
    }
}

#[cfg(test)]
pub(in crate::sandbox) async fn with_fixture_receiver_scope<F: Future>(
    store: Arc<MongoSandboxStore>,
    claim: &OperationContext,
    routing: DispatchRouting,
    custody: Arc<dyn SandboxReceiverCustody>,
    stopped: Option<RetainedStartupPolicyPredecessor>,
    effect: F,
) -> Result<Option<F::Output>, SandboxStoreError> {
    let Some(view) = routing.snapshot(Instant::now()) else {
        return Ok(None);
    };
    let Some(scope) = view.work_scope() else {
        return Ok(None);
    };
    if scope.member_instance_id != claim.lease.owner_member {
        return Ok(None);
    }
    let provider_replay = read_provider_replay(&store, claim).await?;
    let authority = SandboxDispatchAuthority {
        enter_before: view.valid_until(),
        entry_witness: None,
        scope: ReceiverScope {
            routing,
            candidate: ScopedCandidate {
                id: claim.sandbox_id.clone(),
                sandbox_id: claim.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(claim.sandbox_id.as_str()),
                placement_revision: scope.placement_revision,
            },
            claim: claim.clone(),
            store,
            custody,
            stopped,
            provider_replay,
        },
    };
    Ok(authority.run(effect).await)
}

async fn while_placed<F: Future>(
    placement_deadline: impl Fn() -> Option<Instant>,
    effect: F,
) -> Option<F::Output> {
    let mut effect = std::pin::pin!(effect);
    let mut expiry = std::pin::pin!(sleep_until(Instant::now()));
    poll_fn(|cx| loop {
        let Some(deadline) = placement_deadline().filter(|until| Instant::now() < *until) else {
            return Poll::Ready(None);
        };
        if expiry.deadline() != deadline {
            expiry.as_mut().reset(deadline);
        }
        if expiry.as_mut().poll(cx).is_pending() {
            return effect.as_mut().poll(cx).map(Some);
        }
    })
    .await
}

async fn run_until<F: Future>(valid_until: Instant, effect: F) -> Option<F::Output> {
    if Instant::now() >= valid_until {
        return None;
    }
    tokio::select! {
        biased;
        () = sleep_until(valid_until) => None,
        output = effect => Some(output),
    }
}

#[cfg(test)]
#[path = "receiver_authority/tests.rs"]
mod tests;
