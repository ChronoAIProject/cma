use std::future::Future;
use std::sync::Arc;

use cma_operation_runner::receiver::CachedReceiver;
use cma_operation_runner::receiver::{
    receiver_epoch_requires_binding, receiver_renewal_plan, receiver_renewal_progress,
    receiver_scope_identity_matches, receiver_send_action, receiver_window_live,
    renewed_receiver_deadline, renewed_receiver_matches, worker_claim_matches,
    worker_receiver_authorizes, worker_receiver_token, worker_unbound_create_authorizes,
    ReceiverAcknowledgement, ReceiverClaimPurpose, ReceiverIdentity, ReceiverRenewal,
    ReceiverSendAction, ReceiverSendObservation, RetainedReceiver, TakeoverTarget,
    WorkerReceiverAuthority,
};
#[cfg(test)]
use cma_sandbox_ops::worker::receiver_placement::while_placed;
use cma_sandbox_ops::worker::{
    receiver_placement::{self, RENEWAL_GRANT_MIN_REMAINING},
    receiver_reuse::{self, CachedReceiverRequest},
};
use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use layer3_adapter::owner_protocol::SandboxOwnerToken;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeHandle};
#[cfg(test)]
use tokio::time::sleep_until;
use tokio::time::Instant;

use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::execution::persisted_sandbox_status;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceTarget, TimeoutPersistence,
};
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::store::MongoSandboxStore;

mod acquire;
#[path = "receiver_authority/placement_ports.rs"]
mod placement;
mod replay_ports;
pub(in crate::sandbox) use replay_ports::{
    image_update_replay_permit, pause_suspend_replay_permit, revive_resume_replay_permit,
};
use replay_ports::{read_provider_replay, ProviderReplay};

// formal: core — Project the wire token, the sampled deadline and the exact retained target. | receiver::worker_receiver_authorizes
fn authorizes_operation(claim: &OperationContext, authority: &SandboxOperationAuthority) -> bool {
    match authority {
        SandboxOperationAuthority::Receiver(receiver) => {
            let owner = &receiver.acknowledgement.owner;
            let retained = match &claim.quiescence_target {
                QuiescenceTarget::RetainedRuntime {
                    runtime_id,
                    boot_id,
                    home_identity,
                } => Some(RetainedReceiver {
                    generation: claim.runtime_generation,
                    identity: ReceiverIdentity {
                        runtime: runtime_id,
                        boot: boot_id,
                        home: home_identity,
                    },
                }),
                _ => None,
            };
            let Some(token) = worker_receiver_token(
                &claim.lease.owner_member,
                claim.owner_epoch,
                claim.sandbox_id.as_str(),
                WorkerReceiverAuthority {
                    token: SandboxOwnerToken {
                        protocol: owner.protocol,
                        member: &owner.instance_id,
                        epoch: owner.epoch,
                        sandbox: &owner.runtime.sandbox_id,
                        generation: owner.runtime.generation,
                        boot: &owner.runtime.boot_id,
                        home: &owner.runtime.home_identity,
                    },
                    handle: receiver.handle.as_str(),
                },
            ) else {
                return false;
            };
            worker_receiver_authorizes(
                claim.lease.op_kind,
                retained,
                token,
                receiver
                    .valid_until
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            )
        }
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
            let target = match &claim.quiescence_target {
                QuiescenceTarget::Allocation {
                    claim, controller, ..
                } => TakeoverTarget::Allocation {
                    claim_present: claim.is_some(),
                    controller_present: controller.is_some(),
                },
                QuiescenceTarget::RetainedRuntime { .. } => TakeoverTarget::RetainedRuntime,
                QuiescenceTarget::AgentSlot { .. } => TakeoverTarget::AgentSlot,
            };
            worker_unbound_create_authorizes(
                claim.lease.op_kind,
                target,
                valid_until
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            )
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
    // formal: blocked — Relay the original placement observation and refresh future while retaining the prior deadline. | DispatchRouting and Tokio Instant | receiver_placement::ensure_renewal_placement | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn ensure_renewal_placement(&self, previous: Instant) -> Option<Instant> {
        receiver_placement::ensure_renewal_placement(
            previous,
            || self.placement_deadline(),
            self.routing
                .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING),
        )
        .await
    }

    // formal: blocked — Relay the original Store and placement refresh ports. | MongoSandboxStore and DispatchRouting | receiver_placement::refresh_renewal_grant | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn refresh_renewal_grant(&self, committed: &OperationContext) {
        receiver_placement::refresh_renewal_grant(
            committed.lease.op_kind,
            |status| async move {
                self.store
                    .sandbox_phases(status.as_str())
                    .renew_owned_operation_lease(committed)
                    .await
            },
            || self.placement_deadline(),
            self.routing
                .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING),
        )
        .await;
    }

    // formal: blocked — Supply the original receiver slot, durable claim and placement observation. | MongoSandboxStore and DispatchRouting | receiver_reuse::take_initial_receiver | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn take_initial_receiver(
        &self,
        committed: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        receiver_reuse::take_initial_receiver(
            &self.initial_receiver,
            CachedReceiverRequest {
                scope_epoch: self.claim.owner_epoch,
                committed_parent: committed.sandbox_id.as_str(),
                candidate_parent: self.candidate.id.as_str(),
                requested: CachedReceiver {
                    member: &committed.lease.owner_member,
                    epoch: committed.owner_epoch,
                    sandbox: &identity.sandbox_id,
                    generation: identity.generation,
                    identity: ReceiverIdentity {
                        runtime: handle.as_str(),
                        boot: &identity.boot_id,
                        home: &identity.home_identity,
                    },
                },
            },
            |receiver| {
                let owner = &receiver.acknowledgement.owner;
                (
                    CachedReceiver {
                        member: &owner.instance_id,
                        epoch: owner.epoch,
                        sandbox: &owner.runtime.sandbox_id,
                        generation: owner.runtime.generation,
                        identity: ReceiverIdentity {
                            runtime: receiver.handle.as_str(),
                            boot: &owner.runtime.boot_id,
                            home: &owner.runtime.home_identity,
                        },
                    },
                    receiver.valid_until,
                )
            },
            async {
                let phases = self
                    .store
                    .sandbox_phases(persisted_sandbox_status(committed.lease.op_kind)?.as_str());
                phases.confirm_claim(committed).await
            },
            || self.accepts_placement(),
        )
        .await
    }

    fn accepts_placement(&self) -> bool {
        self.placement_deadline().is_some()
    }

    // formal: core — Compare the resource and target and sample placement after matching the claim. | receiver::worker_claim_matches
    fn accepts_claim(&self, claim: &OperationContext) -> bool {
        worker_claim_matches(
            self.claim.receiver_claim(),
            claim.receiver_claim(),
            ReceiverClaimPurpose::ProviderPlacement,
        ) && self.accepts_placement()
    }

    // formal: core — Check the observed scope, read the operation and confirm that placement still holds. | receiver::receiver_scope_identity_matches
    async fn read_matching_operation(
        &self,
        claim: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if !self.accepts_placement()
            || !receiver_scope_identity_matches(
                self.candidate.id.as_str(),
                &self.claim.lease.owner_member,
                claim.sandbox_id.as_str(),
                &claim.lease.owner_member,
            )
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
        Ok(
            (committed.renews_receiver_operation(claim) && self.accepts_placement())
                .then_some(committed),
        )
    }

    // formal: core — Verify a changed owner’s binding before reading placement and confirming custody. | receiver::receiver_epoch_requires_binding
    async fn confirm_committed_receiver(
        &self,
        committed: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        if receiver_epoch_requires_binding(self.claim.owner_epoch, committed.owner_epoch)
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
        let Some(scope) = view.work_scope().filter(|scope| self.holds_shard(scope)) else {
            return Ok(None);
        };
        if !receiver_scope_identity_matches(
            self.candidate.id.as_str(),
            scope.member_instance_id,
            committed.sandbox_id.as_str(),
            &committed.lease.owner_member,
        ) {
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
        // Fresh custody already checked the live phase and binding after the
        // acknowledgement. Only the cached initial receiver needs a new read.
        Ok(self.accepts_placement().then_some(receiver))
    }

    // formal: core — Compare the resource and target, then perform the admitted read and custody confirmation. | receiver::worker_claim_matches
    async fn confirm_receiver(
        &self,
        claim: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<(ConfirmedSandboxReceiver, OperationContext)>, SandboxStoreError> {
        if !worker_claim_matches(
            self.claim.receiver_claim(),
            claim.receiver_claim(),
            ReceiverClaimPurpose::ConfirmReceiver,
        ) {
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

    // formal: core — Execute the selected refresh at most once and confirm the retained receiver. | receiver::receiver_renewal_plan
    async fn renew_receiver(
        &self,
        committed: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Option<Instant> {
        let mut retry = None;
        loop {
            let Some(placement_until) = self.ensure_renewal_placement(previous).await else {
                return self.renewal_ended(receiver, "placement or lease expired", None);
            };
            // Confirmation observes the live operation under this pin. Read
            // separately only to establish that a retry has a newer grant.
            let current = retry.as_ref().unwrap_or(committed);
            let observed = self
                .confirm_committed_receiver(
                    current,
                    &receiver.handle,
                    &receiver.acknowledgement.owner.runtime,
                )
                .await;
            match receiver_renewal_plan(observed, retry.is_some()) {
                ReceiverRenewal::Validate(renewed) => {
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
                ReceiverRenewal::Refresh => {
                    self.refresh_renewal_grant(current).await;
                    let refreshed = match self.read_matching_operation(committed).await {
                        Ok(Some(next)) => next,
                        Ok(None) => {
                            return self.renewal_ended(
                                receiver,
                                "admitted operation changed",
                                None,
                            );
                        }
                        Err(error) => {
                            return self.renewal_ended(
                                receiver,
                                "operation read failed",
                                Some(error),
                            );
                        }
                    };
                    let before = committed.lease.lease_until_ms;
                    let after = refreshed.lease.lease_until_ms;
                    if !receiver_renewal_progress(before, after, 0) {
                        let extension = self.placement_deadline().map_or(0, |until| {
                            until.saturating_duration_since(placement_until).as_nanos()
                        });
                        if !receiver_renewal_progress(before, after, extension) {
                            return self.renewal_ended(
                                receiver,
                                "grant was not proved again",
                                None,
                            );
                        }
                    }
                    retry = Some(refreshed);
                }
                ReceiverRenewal::Missing => {
                    return self.renewal_ended(receiver, "grant was not proved again", None);
                }
                ReceiverRenewal::Unavailable(error) => {
                    return self.renewal_ended(receiver, "custody was unavailable", Some(error));
                }
            }
        }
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

// formal: core — Project the exact wire acknowledgement and sample both live deadlines. | receiver::renewed_receiver_matches
fn validate_renewed_receiver(
    pinned: &ConfirmedSandboxReceiver,
    renewed: &ConfirmedSandboxReceiver,
    previous: Instant,
    placed: bool,
) -> Option<Instant> {
    if !renewed_receiver_matches(
        placed,
        receiver_acknowledgement(pinned),
        receiver_acknowledgement(renewed),
    ) {
        return None;
    }
    let previous_remaining = previous
        .saturating_duration_since(Instant::now())
        .as_nanos();
    if !receiver_window_live(previous_remaining) {
        return None;
    }
    renewed_receiver_deadline(
        previous_remaining,
        renewed
            .valid_until
            .saturating_duration_since(Instant::now())
            .as_nanos(),
        renewed.valid_until,
    )
}

// formal: no decision — Copy the exact wire owner and runtime identity into the runner observation.
fn receiver_acknowledgement(receiver: &ConfirmedSandboxReceiver) -> ReceiverAcknowledgement<'_> {
    let owner = &receiver.acknowledgement.owner;
    ReceiverAcknowledgement {
        protocol: owner.protocol,
        member: &owner.instance_id,
        epoch: owner.epoch,
        sandbox: &owner.runtime.sandbox_id,
        receiver: RetainedReceiver {
            generation: owner.runtime.generation,
            identity: ReceiverIdentity {
                runtime: receiver.handle.as_str(),
                boot: &owner.runtime.boot_id,
                home: &owner.runtime.home_identity,
            },
        },
    }
}

// formal: core — Read each effectful observation only when the previous step permits it. | receiver::receiver_send_action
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
    if receiver_send_action(ReceiverSendObservation::Handle {
        pinned: receiver.handle.as_str(),
        requested: handle.as_str(),
    }) != ReceiverSendAction::ReadPlacement
        || receiver_send_action(ReceiverSendObservation::Placement {
            assigned: accepts_placement(),
        }) != ReceiverSendAction::ReadLease
        || receiver_send_action(ReceiverSendObservation::Lease {
            remaining: receiver
                .valid_until
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        }) != ReceiverSendAction::Dispatch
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
        let placed = placement::while_held(
            &mut revisions,
            || self.scope.placement_deadline(),
            RECEIVER_SCOPE.scope(self.scope.clone(), effect),
        )
        .await;
        if placed.is_none() {
            let current_revision = *revisions.borrow();
            self.scope.placement_ended(current_revision);
        }
        placed.flatten()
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
