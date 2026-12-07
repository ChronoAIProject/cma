use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;

use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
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
mod reuse;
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
    server_clock: Option<(i64, Instant)>,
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
    initial_receiver: Arc<std::sync::Mutex<Option<ConfirmedSandboxReceiver>>>,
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

    async fn read_matching_operation(
        &self,
        claim: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if !self.accepts_placement()
            || claim.sandbox_id != self.candidate.id
            || claim.lease.owner_member != self.claim.lease.owner_member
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
        Ok((committed == expected && self.accepts_placement()).then_some(committed))
    }

    async fn confirm_committed_receiver(
        &self,
        committed: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        if committed.owner_epoch != self.claim.owner_epoch
            && !self
                .store
                .bound_receiver_matches(committed, handle, identity)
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
        if committed.sandbox_id != self.candidate.id
            || committed.lease.owner_member != scope.member_instance_id
        {
            return Ok(None);
        }
        let Some(authority) = self.custody.confirm_operation(&scope, committed).await? else {
            return Ok(None);
        };
        if !authorizes_operation(committed, &authority) {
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
            phases.confirm_claim(committed).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) && self.accepts_placement();
        Ok(valid.then_some(receiver))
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
        let Some(committed) = self.read_matching_operation(claim).await? else {
            return Ok(None);
        };
        if let Some(receiver) = self
            .take_initial_receiver(&committed, handle, identity)
            .await?
        {
            return Ok(Some((receiver, committed)));
        }
        let Some(receiver) = self
            .confirm_committed_receiver(&committed, handle, identity)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some((receiver, committed)))
    }

    async fn renew_receiver(
        &self,
        committed: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Option<Instant> {
        let mut observed_grant: Option<(i64, Instant)> = None;
        for attempt in 0..2 {
            let Some(placement_until) = self.ensure_renewal_placement(previous).await else {
                return self.renewal_ended(receiver, "placement or lease expired", None);
            };
            let current = match self.read_matching_operation(committed).await {
                Ok(Some(current)) => current,
                Ok(None) => {
                    return self.renewal_ended(receiver, "admitted operation changed", None);
                }
                Err(error) => {
                    return self.renewal_ended(receiver, "operation read failed", Some(error));
                }
            };
            if observed_grant.is_some_and(|(prev_lease, prev_placement)| {
                current.lease.lease_until_ms <= prev_lease && placement_until <= prev_placement
            }) {
                return self.renewal_ended(receiver, "grant was not proved again", None);
            }
            observed_grant = Some((current.lease.lease_until_ms, placement_until));
            match self
                .confirm_committed_receiver(
                    &current,
                    &receiver.handle,
                    &receiver.acknowledgement.owner.runtime,
                )
                .await
            {
                Ok(Some(renewed)) => {
                    if let Some(until) = validate_renewed_receiver(
                        receiver,
                        &renewed,
                        previous,
                        self.accepts_placement(),
                    ) {
                        return Some(until);
                    }
                    return self.renewal_ended(
                        receiver,
                        "renewed receiver did not match pinned authority",
                        None,
                    );
                }
                Ok(None) if attempt == 0 => {
                    self.refresh_renewal_grant(&current).await;
                    continue;
                }
                Ok(None) => {
                    return self.renewal_ended(receiver, "grant was not proved again", None);
                }
                Err(error) => {
                    return self.renewal_ended(receiver, "custody was unavailable", Some(error));
                }
            }
        }
        None
    }

    fn renewal_ended(
        &self,
        receiver: &ConfirmedSandboxReceiver,
        reason: &'static str,
        error: Option<SandboxStoreError>,
    ) -> Option<Instant> {
        let owner = &receiver.acknowledgement.owner;
        tracing::warn!(
            sandbox_id = %owner.runtime.sandbox_id,
            operation = ?self.claim.lease.op_kind,
            op_fence = self.claim.lease.op_fence,
            owner_epoch = owner.epoch,
            reason,
            error = error.as_ref().map(tracing::field::display),
            "Sandbox operation receiver renewal ended the attempt"
        );
        None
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

/// Obtain current authority for a known boot immediately before a slotless send,
/// and keep renewing the confirmed receiver lease at the same pinned owner and
/// epoch while `effect` executes. Provisioning can replace the boot during the
/// enclosing operation.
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
    let (scope_ref, committed_ref, receiver_ref) = (&scope, &committed, &receiver);
    Ok(send_while_authorized(
        receiver_ref,
        handle,
        || scope_ref.accepts_placement(),
        || scope_ref.custody.dispatch_confirmed(committed_ref),
        effect,
        move |previous| async move {
            scope_ref
                .renew_receiver(committed_ref, receiver_ref, previous)
                .await
        },
    )
    .await)
}

fn validate_renewed_receiver(
    pinned: &ConfirmedSandboxReceiver,
    renewed: &ConfirmedSandboxReceiver,
    previous: Instant,
    placed: bool,
) -> Option<Instant> {
    (placed
        && renewed.handle == pinned.handle
        && renewed.acknowledgement == pinned.acknowledgement
        && Instant::now() < previous
        && Instant::now() < renewed.valid_until)
        .then_some(renewed.valid_until)
}

async fn send_while_authorized<F, R, Fut>(
    receiver: &ConfirmedSandboxReceiver,
    handle: &RuntimeHandle,
    accepts_placement: impl FnOnce() -> bool,
    accepted: impl FnOnce(),
    effect: F,
    renew: R,
) -> Option<F::Output>
where
    F: Future,
    R: FnMut(Instant) -> Fut,
    Fut: Future<Output = Option<Instant>>,
{
    if receiver.handle != *handle || !accepts_placement() || Instant::now() >= receiver.valid_until
    {
        return None;
    }
    accepted();
    receiver.send_renewing(handle, effect, renew).await
}

impl SandboxDispatchAuthority {
    pub(in crate::sandbox::worker) fn server_clock(&self) -> Option<(i64, Instant)> {
        self.server_clock
    }

    pub(in crate::sandbox::worker) async fn run<F: Future>(&self, effect: F) -> Option<F::Output> {
        if Instant::now() >= self.enter_before {
            return None;
        }
        let mut revisions = self.scope.routing.subscribe_placement_revision();
        let effect = async {
            if Instant::now() >= self.enter_before {
                return None;
            }
            if let Some(event) = self.entry_witness {
                crate::sandbox::scoped_sandbox_effects::trace_dispatch(&self.scope.claim, event);
            }
            Some(effect.await)
        };
        let placed = while_placed(
            || self.scope.placement_deadline(),
            RECEIVER_SCOPE.scope(self.scope.clone(), effect),
        );
        tokio::pin!(placed);
        loop {
            tokio::select! {
                biased;
                output = &mut placed => return output.flatten(),
                changed = revisions.changed() => {
                    if changed.is_err() || self.scope.placement_deadline().is_none() {
                        return None;
                    }
                }
            }
        }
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
        server_clock: None,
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
            initial_receiver: Arc::default(),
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

#[cfg(test)]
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
