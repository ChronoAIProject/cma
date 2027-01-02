use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;

use cma_operation_runner::fenced_timeout::receiver_authority_rules::{
    sandbox_authority, scope_binding, scope_claim, scope_completion, scope_entry,
    scope_read_identity, scope_receiver_binding, scope_renewed_read, ReceiverBinding,
    SandboxAuthorityObservation, SandboxOwnerToken, ScopeCompletion,
};
use cma_operation_runner::fenced_timeout::receiver_composition_rules::{
    receiver_confirmation_plan, scoped_receiver_plan, ReceiverConfirmationObservation,
    ReceiverConfirmationPlan, ScopedReceiverObservation, ScopedReceiverPlan,
};
use cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::AuthorityDecision;
use cma_operation_runner::receiver::{
    receiver_renewal_plan, receiver_renewal_progress, receiver_scope_identity_matches,
    receiver_send_action, renewed_receiver_deadline, worker_claim_matches, ReceiverClaimPurpose,
    ReceiverRenewal, ReceiverSendAction, ReceiverSendObservation, WorkerReceiverAuthority,
};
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
mod placement;
mod provider_replay;
mod reuse;
pub(in crate::sandbox) use provider_replay::{
    image_update_replay_permit, pause_suspend_replay_permit, revive_resume_replay_permit,
};
use provider_replay::{read_provider_replay, ProviderReplay};

// formal: blocked — Apply the proved receiver choice before sampling its deadline. | Tokio monotonic clock | AuthorityDecision::Observe is the only route that samples the deadline. | sandbox::worker::scheduling::receiver_authority::tests::operation_authority_refuses_expired_and_foreign_receivers
fn authorizes_operation(claim: &OperationContext, authority: &SandboxOperationAuthority) -> bool {
    let (observed, valid_until) = match authority {
        SandboxOperationAuthority::Receiver(receiver) => {
            let owner = &receiver.acknowledgement.owner;
            (
                SandboxAuthorityObservation::Receiver(WorkerReceiverAuthority {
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
                }),
                receiver.valid_until,
            )
        }
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => (
            SandboxAuthorityObservation::UndispatchedCreate,
            *valid_until,
        ),
    };
    if sandbox_authority(claim, observed, None) != AuthorityDecision::Observe {
        return false;
    }
    let remaining = valid_until
        .saturating_duration_since(Instant::now())
        .as_nanos();
    sandbox_authority(claim, observed, Some(remaining)) == AuthorityDecision::Authorize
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
    fn accepts_placement(&self) -> bool {
        self.placement_deadline().is_some()
    }

    // formal: blocked — Read placement only for the original scoped claim. | Tokio placement clock | The proved scope_claim decision controls when to read and how to apply the observation. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    fn accepts_claim(&self, claim: &OperationContext) -> bool {
        scope_claim(&self.claim, claim, None) == AuthorityDecision::Observe
            && scope_claim(&self.claim, claim, Some(self.accepts_placement()))
                == AuthorityDecision::Authorize
    }

    // formal: blocked — Apply the checked scope identity and renewal dispositions around the fresh store read. | Async store and placement clock | Check current placement before reading and resample only after an exact renewal. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn read_matching_operation(
        &self,
        claim: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        if !scope_read_identity(
            self.accepts_placement(),
            claim,
            self.candidate.id.as_str(),
            &self.claim.lease.owner_member,
        ) {
            return Ok(None);
        }
        let Some(committed) = self
            .store
            .read_admitted_sandbox_operation(&claim.sandbox_id, self.candidate.shard_id)
            .await?
        else {
            return Ok(None);
        };
        if scope_renewed_read(claim, &committed, None) != AuthorityDecision::Observe {
            return Ok(None);
        }
        Ok(
            (scope_renewed_read(claim, &committed, Some(self.accepts_placement()))
                == AuthorityDecision::Authorize)
                .then_some(committed),
        )
    }

    // formal: blocked — Apply the checked epoch, placement, owner and receiver binding dispositions in order. | Async store and custody ports | Epoch drift reads the durable binding before the challenge, then the actual acknowledgement precedes final placement. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn confirm_committed_receiver(
        &self,
        committed: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        let original_epoch = self.claim.owner_epoch;
        match scope_binding(original_epoch, committed.owner_epoch, None) {
            AuthorityDecision::Refuse => return Ok(None),
            AuthorityDecision::Authorize => (),
            AuthorityDecision::Observe => {
                let observed = self
                    .store
                    .bound_receiver_matches(committed, handle, identity)
                    .await?;
                if scope_binding(original_epoch, committed.owner_epoch, Some(observed))
                    != AuthorityDecision::Authorize
                {
                    return Ok(None);
                }
            }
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
        let actual = &receiver.acknowledgement.owner.runtime;
        let requested = ReceiverBinding {
            handle: handle.as_str(),
            sandbox: &identity.sandbox_id,
            generation: identity.generation,
            boot: &identity.boot_id,
            home: &identity.home_identity,
        };
        let observed = ReceiverBinding {
            handle: receiver.handle.as_str(),
            sandbox: &actual.sandbox_id,
            generation: actual.generation,
            boot: &actual.boot_id,
            home: &actual.home_identity,
        };
        // Fresh custody already checked the live phase and binding after the
        // acknowledgement. Only the cached initial receiver needs a new read.
        if scope_receiver_binding(requested, observed, None) != AuthorityDecision::Observe {
            return Ok(None);
        }
        Ok(
            (scope_receiver_binding(requested, observed, Some(self.accepts_placement()))
                == AuthorityDecision::Authorize)
                .then_some(receiver),
        )
    }

    // formal: blocked — Read an exact operation before accepting its cached or freshly confirmed receiver. | Async Store and custody | The checked claim and confirmation plan order the prepared or ordinary read, optional cached read, and fresh confirmation while retaining the observed operation. | sandbox::worker::scheduling::receiver_authority::tests::prepared_scope_binds_before_read_and_arms_only_the_exact_confirmation
    async fn confirm_receiver(
        &self,
        claim: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
        prepared_hooks: &PreparedReceiverHooks<'_>,
    ) -> Result<Option<(ConfirmedSandboxReceiver, OperationContext)>, SandboxStoreError> {
        if !worker_claim_matches(
            self.claim.receiver_claim(),
            claim.receiver_claim(),
            ReceiverClaimPurpose::ConfirmReceiver,
        ) {
            return Ok(None);
        }
        use ReceiverConfirmationObservation as Observation;
        use ReceiverConfirmationPlan as Plan;
        let prepared = (prepared_hooks.is_prepared)();
        let mut observed = Observation::Prepared(prepared);
        loop {
            observed = match receiver_confirmation_plan(observed) {
                Plan::ReadPrepared => Observation::Committed {
                    prepared,
                    observed: self.refresh_revive_acquisition(claim).await,
                },
                Plan::ReadOrdinary => Observation::Committed {
                    prepared,
                    observed: self.read_matching_operation(claim).await,
                },
                Plan::ReadInitial(committed) => Observation::Initial {
                    observed: self
                        .take_initial_receiver(&committed, handle, identity)
                        .await,
                    committed,
                },
                Plan::ReadFresh(committed) => Observation::Fresh {
                    observed: self
                        .confirm_committed_receiver(&committed, handle, identity)
                        .await,
                    committed,
                },
                Plan::Confirmed(receiver, committed) => return Ok(Some((receiver, committed))),
                Plan::Absent => return Ok(None),
                Plan::Failed(error) => return Err(error),
            };
        }
    }

    // formal: blocked — Refresh current placement and then renew the exact pinned receiver. | Async Store and receiver, Tokio clock | Read only the current grant, qualify both deadlines before placement, and retry the original claim once only after a strictly later grant. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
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
            let view = self.routing.snapshot(Instant::now())?;
            let scope = view.work_scope().filter(|scope| self.holds_shard(scope))?;
            // The custody port rechecks the bound receiver on the live operation
            // before and after the exchange. Read separately only when a retry
            // needs to establish that the grant was extended.
            let current = retry.as_ref().unwrap_or(committed);
            let observed = self
                .custody
                .renew_operation_receiver(&scope, current, receiver, previous)
                .await;
            match receiver_renewal_plan(observed, retry.is_some()) {
                ReceiverRenewal::Validate(until) => {
                    let now = Instant::now();
                    let live = renewed_receiver_deadline(
                        previous.saturating_duration_since(now).as_nanos(),
                        until.saturating_duration_since(now).as_nanos(),
                        until,
                    );
                    if let Some(until) = live.filter(|_| self.accepts_placement()) {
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
                    let previous_ms = committed.lease.lease_until_ms;
                    let refreshed_ms = refreshed.lease.lease_until_ms;
                    if !receiver_renewal_progress(previous_ms, refreshed_ms, 0)
                        && !receiver_renewal_progress(
                            previous_ms,
                            refreshed_ms,
                            self.placement_deadline().map_or(0, |until| {
                                until.saturating_duration_since(placement_until).as_nanos()
                            }),
                        )
                    {
                        return self.renewal_ended(receiver, "grant was not proved again", None);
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
    let placed = RECEIVER_SCOPE
        .try_with(|scope| scope.accepts_claim(claim))
        .unwrap_or(false);
    #[cfg(test)]
    tests::observe_replay(tests::ReplayEvent::Placement(placed));
    if placed {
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

type ReceiverPlacementCheck = Box<dyn Fn() -> bool + Send>;

struct PreparedReceiverHooks<'a> {
    is_prepared: &'a (dyn Fn() -> bool + Sync),
    bind_placement: &'a (dyn Fn(ReceiverPlacementCheck) + Sync),
    arm_send: &'a (dyn Fn(Instant) + Sync),
}

const HOSTED_PREPARED_RECEIVER: PreparedReceiverHooks<'static> = PreparedReceiverHooks {
    is_prepared: &layer3_adapter::hosted::has_prepared_revive_receiver,
    bind_placement: &layer3_adapter::hosted::bind_prepared_revive_placement,
    arm_send: &layer3_adapter::hosted::arm_prepared_revive_send,
};

/// Obtain current authority for a known boot immediately before a slotless send,
/// and keep renewing the confirmed receiver lease at the same pinned owner and
/// epoch while `effect` executes. Provisioning can replace the boot during the
/// enclosing operation.
// formal: blocked — Confirm the scoped operation with the real hosted hooks before polling an effect. | Tokio task local, async Store and provider | Use the existing adapter scope and the exact ordered receiver plan. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install
pub(in crate::sandbox) async fn with_confirmed_sandbox_receiver<F: Future>(
    claim: &OperationContext,
    handle: &RuntimeHandle,
    identity: &RuntimeIdentity,
    effect: F,
) -> Result<Option<F::Output>, SandboxStoreError> {
    with_receiver_hooks(claim, handle, identity, effect, &HOSTED_PREPARED_RECEIVER).await
}

// formal: blocked — Bind placement before confirming custody and arm the exact prepared receiver before its guarded send. | Tokio task local, async Store and provider | The scoped receiver plan controls both hooks and the send guard orders handle, placement, deadline and acceptance. Layer 3 prepared_revive_refreshes_warm_control_and_refuses_a_replaced_pod exercises concrete adapter placement, send arm and Pod replacement. | sandbox::worker::scheduling::receiver_authority::tests::prepared_scope_binds_before_read_and_arms_only_the_exact_confirmation
async fn with_receiver_hooks<F: Future>(
    claim: &OperationContext,
    handle: &RuntimeHandle,
    identity: &RuntimeIdentity,
    effect: F,
    prepared_hooks: &PreparedReceiverHooks<'_>,
) -> Result<Option<F::Output>, SandboxStoreError> {
    use ScopedReceiverObservation as Observation;
    use ScopedReceiverPlan as Plan;
    let mut observed = Observation::Scope(RECEIVER_SCOPE.try_with(Clone::clone).ok());
    let (scope, receiver, committed) = loop {
        observed = match scoped_receiver_plan(observed) {
            Plan::ReadPrepared(scope) => Observation::Prepared {
                scope,
                prepared: (prepared_hooks.is_prepared)(),
            },
            Plan::Confirm {
                scope,
                bind_placement,
            } => {
                if bind_placement {
                    let placed = scope.clone();
                    (prepared_hooks.bind_placement)(Box::new(move || placed.accepts_placement()));
                }
                Observation::Confirmed {
                    observed: scope
                        .confirm_receiver(claim, handle, identity, prepared_hooks)
                        .await,
                    scope,
                    prepared: bind_placement,
                }
            }
            Plan::Send {
                scope,
                receiver: (receiver, committed),
                arm,
            } => {
                if arm {
                    (prepared_hooks.arm_send)(receiver.valid_until);
                }
                break (scope, receiver, committed);
            }
            Plan::Absent => return Ok(None),
            Plan::Failed(error) => return Err(error),
        };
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

// formal: blocked — Perform the handle, placement and clock checks before dispatch acceptance. | Tokio clock and async effect | receiver_send_action orders all three observations before witness and renewing send. | sandbox::worker::scheduling::receiver_authority::tests::refused_receiver_send_emits_no_dispatch_witness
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
    use ReceiverSendAction as Action;
    use ReceiverSendObservation as Observation;
    if receiver_send_action(Observation::Handle {
        pinned: receiver.handle.as_str(),
        requested: handle.as_str(),
    }) != Action::ReadPlacement
        || receiver_send_action(Observation::Placement {
            assigned: accepts_placement(),
        }) != Action::ReadLease
        || receiver_send_action(Observation::Lease {
            remaining: receiver
                .valid_until
                .saturating_duration_since(Instant::now())
                .as_nanos(),
        }) != Action::Dispatch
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

    // formal: blocked — Run the scoped effect with the Tokio monotonic clock. | Async delegation | Pass the same effect and the two clock reads to run_with_entry_clock. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    pub(in crate::sandbox::worker) async fn run<F: Future>(&self, effect: F) -> Option<F::Output> {
        self.run_with_entry_clock(Instant::now, effect).await
    }

    // formal: blocked — Apply the checked entry decision on both samples, then carry the exact scoped completion or record placement loss. | Async routing and Tokio clock | Subscribe between the two entry samples, trace before polling, and log a lost placement on the outer absence. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn run_with_entry_clock<F: Future>(
        &self,
        entry_now: impl Fn() -> Instant,
        effect: F,
    ) -> Option<F::Output> {
        let remaining = self
            .enter_before
            .saturating_duration_since(entry_now())
            .as_nanos();
        let _ = scope_entry(remaining, None)?;
        let mut revisions = self.scope.routing.subscribe_placement_revision();
        let effect = async {
            let remaining = self
                .enter_before
                .saturating_duration_since(entry_now())
                .as_nanos();
            let witness = scope_entry(remaining, self.entry_witness)?;
            if let Some(event) = witness {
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
        match scope_completion(placed) {
            ScopeCompletion::PlacementEnded => {
                let current_revision = *revisions.borrow();
                self.scope.placement_ended(current_revision);
                None
            }
            ScopeCompletion::Complete(output) => output,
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
