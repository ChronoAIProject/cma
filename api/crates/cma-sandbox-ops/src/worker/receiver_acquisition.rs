//! Execute the Store calls for the selected receiver acquisition path.

use std::{future::Future, time::Duration};

use cma_operation_runner::{
    fenced_timeout::{
        image_recovery::ImageRecoveryFailure, Confirmed, OperationContext, PhaseBError,
        RollbackCause,
    },
    receiver::{
        advance_receiver_server_time, provider_entry, provider_startup_window_ms,
        receiver_grant_plan, receiver_renewal_progress, receiver_rollback_plan,
        receiver_window_live, renewed_receiver_deadline, worker_lease_acquisition,
        DisplacedClaimAction, ProviderEntry, ReceiverAcknowledgement, ReceiverClaim,
        ReceiverGrantPlan, ReceiverGrantRefresh, ReceiverGrantStep, ReceiverGrantWindow,
        ReceiverRollbackPlan, ReceiverSendAction, WorkerLeaseAcquisition, WorkerReclaim,
    },
};
use cma_runtime_wire::owner_protocol::SANDBOX_RECEIVER_LEASE_MS;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    placement::{ScopedCandidate, WorkScope},
    status::SandboxStatus,
};
use cma_types::SandboxId;
use tokio::time::Instant;

use crate::receiver_incarnation::resolve_receiver_server_clock;

use super::receiver_placement::RENEWAL_GRANT_MIN_REMAINING;
use super::receiver_placement_observation::{observe_displaced_claim, receiver_candidate_in_scope};

use super::receiver_acquisition_rules::{
    confirmed_receiver_send, confirmed_receiver_target, operation_grant_readback,
    pinned_provider_placement, provider_dispatch_source, provider_entry_outcome,
    provider_preparation, provider_unavailable_detail, receiver_authority_live,
    receiver_authority_window, receiver_binding_action, receiver_claim_gate, receiver_dispatch,
    receiver_dispatch_witness, receiver_grant_clock_window, receiver_initial_renewal,
    receiver_operation_support, receiver_provider_window, receiver_qualification_displaced,
    receiver_refresh_progress, receiver_renewed_window, receiver_rollback_entry,
    reclaimed_receiver, refreshed_grant_readback, scoped_receiver_read, scoped_receiver_readback,
    stopped_provider_observation, stopped_provider_window, ConfirmedReceiverTarget,
    ObservedProviderEntry, OperationGrantRenewal, PinnedProviderPlacement, ProviderPreparation,
    ReceiverAuthorityObservation, ReceiverBindingAction, ReceiverClaimGate, ReceiverDispatch,
    ReceiverDispatchSource, ReceiverOperationAdmission, ReceiverRefreshProgress,
    ReceiverRollbackEntry, RefreshedGrantReadback, ScopedReceiverReadback,
};

// formal: blocked — Wake immediately for retained placement or after the selected release finishes. | Store release future and discovery notification | displaced_claim_action | receiver_placement::displacement_finishes_release_before_waking_discovery
pub async fn settle_displaced_receiver<Release: Future<Output = ()>>(
    action: DisplacedClaimAction,
    release: impl FnOnce(SandboxStatus) -> Release,
    wake: impl FnOnce(),
) {
    match action {
        DisplacedClaimAction::Ignore => return,
        DisplacedClaimAction::Wake => {}
        DisplacedClaimAction::ReleaseThenWake(status) => release(status).await,
    }
    wake();
}

// formal: blocked — Observe displacement for the original claim, then complete a selected release before waking discovery. | routing snapshots and Store futures | displaced_claim_action | receiver_incarnation::displaced_receiver_releases_the_original_claim_before_waking
pub async fn handle_displaced_receiver<'claim, View, Release: Future<Output = ()>>(
    claim: &'claim OperationContext,
    shard: u16,
    still_placed: impl FnOnce() -> bool,
    snapshot: impl FnOnce(Instant) -> Option<View>,
    scope: impl for<'a> FnOnce(&'a View) -> Option<WorkScope<'a>>,
    release: impl FnOnce(SandboxStatus, &'claim OperationContext) -> Release,
    wake: impl FnOnce(),
) {
    let action = observe_displaced_claim(
        still_placed,
        snapshot,
        scope,
        &claim.lease.owner_member,
        shard,
        claim.lease.op_kind,
    );
    settle_displaced_receiver(action, |status| release(status, claim), wake).await;
}

// formal: blocked — Finish displacement only after qualification refuses or fails, retaining its original result. | displacement future | receiver_qualification_displaced | receiver_incarnation::receiver_qualification_finishes_displacement_before_returning
pub async fn finish_receiver_qualification<Claim, Error>(
    qualified: Result<Option<Claim>, Error>,
    displace: impl Future<Output = ()>,
) -> Result<Option<Claim>, Error> {
    if receiver_qualification_displaced(&qualified) {
        displace.await;
    }
    qualified
}

/// A selected worker lease with the original phase used by its Store calls.
pub struct AcquiredWorkerLease<Phase> {
    pub claim: OperationContext,
    pub clock: Option<(i64, Instant)>,
    pub phase: Phase,
}

// formal: blocked — Observe admission, acquire its lease, then finish qualification using the final claim for displacement. | Store, provider and routing futures | receiver_candidate_scoped, worker_lease_acquisition, receiver_qualification_displaced | receiver_incarnation::acquisition_keeps_the_selected_phase_and_final_claim
pub async fn drive_receiver_acquisition<Phase, Claim, Error, Acquire, Qualify, Displace>(
    observation: impl Future<Output = Result<Option<(OperationContext, (i64, Instant))>, Error>>,
    acquire: impl FnOnce(OperationContext, (i64, Instant)) -> Acquire,
    qualify: impl FnOnce(AcquiredWorkerLease<Phase>) -> Qualify,
    displace: impl FnOnce(OperationContext) -> Displace,
) -> Result<Option<Claim>, Error>
where
    Acquire: Future<Output = Result<Option<AcquiredWorkerLease<Phase>>, Error>>,
    Qualify: Future<Output = (OperationContext, Result<Option<Claim>, Error>)>,
    Displace: Future<Output = ()>,
{
    let Some((incumbent, sample)) = observation.await? else {
        return Ok(None);
    };
    let Some(lease) = acquire(incumbent, sample).await? else {
        return Ok(None);
    };
    let (claim, qualified) = qualify(lease).await;
    finish_receiver_qualification(qualified, async move { displace(claim).await }).await
}

// formal: blocked — Query provider capability only after the exact operation passes admission. | configured provider capability | receiver_operation_support | receiver_placement::receiver_admission_observes_only_an_eligible_provider
pub fn observe_receiver_operation_support(
    expected: Option<&str>,
    durable: &str,
    kind: MajorOpKind,
    supports: impl FnOnce(MajorOpKind) -> bool,
) -> bool {
    match receiver_operation_support(expected, durable, kind, None) {
        ReceiverOperationAdmission::Refuse => false,
        ReceiverOperationAdmission::CheckSupport => matches!(
            receiver_operation_support(expected, durable, kind, Some(supports(kind))),
            ReceiverOperationAdmission::Proceed
        ),
        ReceiverOperationAdmission::Proceed => true,
    }
}

// formal: blocked — First qualify the original candidate, then sample the local clock and poll the admitted Store observation. | Tokio Instant, Store read and provider capability | receiver_candidate_scoped, receiver_operation_support | receiver_incarnation::receiver_acquisition_reads_only_the_pinned_candidate
pub async fn read_receiver_acquisition<Error>(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<SandboxId>,
    expected_operation: Option<&str>,
    read: impl Future<Output = Result<Option<(OperationContext, i64)>, Error>>,
    supports: impl FnOnce(MajorOpKind) -> bool,
) -> Result<Option<(OperationContext, (i64, Instant))>, Error> {
    if !receiver_candidate_in_scope(scope, candidate) {
        return Ok(None);
    }
    let sampled_at = Instant::now();
    let Some((incumbent, now_ms)) = read.await? else {
        return Ok(None);
    };
    if !observe_receiver_operation_support(
        expected_operation,
        &incumbent.lease.op_id,
        incumbent.lease.op_kind,
        supports,
    ) {
        return Ok(None);
    }
    Ok(Some((incumbent, (now_ms, sampled_at))))
}

// formal: blocked — Poll only the selected reclaim write, checking the predecessor first for live takeover. | Store futures | worker_lease_acquisition, reclaimed_receiver | receiver_placement::receiver_reclaim_reads_and_writes_only_the_selected_route
pub async fn reclaim_receiver<Claim, Error>(
    source: WorkerReclaim,
    expired: impl Future<Output = Result<Confirmed<Claim>, Error>>,
    unclaimed: impl Future<Output = Result<Confirmed<Claim>, Error>>,
    terminated: impl Future<Output = Result<bool, Error>>,
    after_termination: impl Future<Output = Result<Confirmed<Claim>, Error>>,
) -> Result<Option<Claim>, Error> {
    let result = match source {
        WorkerReclaim::Expired => expired.await,
        WorkerReclaim::Unclaimed => unclaimed.await,
        WorkerReclaim::AfterTermination => {
            if !terminated.await? {
                return Ok(None);
            }
            after_termination.await
        }
    }?;
    Ok(reclaimed_receiver(result))
}

// formal: blocked — Execute only the selected initial lease action and retain the sampled clock on Keep. | Store and displacement futures | worker_lease_acquisition, receiver_initial_renewal | receiver_placement::worker_lease_execution_keeps_the_selected_claim_and_clock
pub async fn acquire_worker_lease<Claim: Clone, Error, Release, Reclaim, Renew>(
    plan: WorkerLeaseAcquisition,
    incumbent: Claim,
    sample: (i64, Instant),
    release: impl FnOnce(Claim) -> Release,
    reclaim: impl FnOnce(Claim, u64, WorkerReclaim) -> Reclaim,
    renew: impl FnOnce(Claim) -> Renew,
    exhausted: Error,
) -> Result<Option<(Claim, Option<(i64, Instant)>)>, Error>
where
    Release: Future<Output = ()>,
    Reclaim: Future<Output = Result<Option<Claim>, Error>>,
    Renew: Future<Output = Result<OperationGrantRenewal<Claim>, Error>>,
{
    match plan {
        WorkerLeaseAcquisition::Yield => Ok(None),
        WorkerLeaseAcquisition::ReleaseDisplaced => {
            release(incumbent).await;
            Ok(None)
        }
        WorkerLeaseAcquisition::EpochExhausted => Err(exhausted),
        WorkerLeaseAcquisition::Reclaim { epoch, source } => Ok(reclaim(incumbent, epoch, source)
            .await?
            .map(|claim| (claim, None))),
        WorkerLeaseAcquisition::Renew => {
            let result = renew(incumbent.clone()).await?;
            Ok(receiver_initial_renewal(incumbent, result).map(|claim| (claim, None)))
        }
        WorkerLeaseAcquisition::Keep => Ok(Some((incumbent, Some(sample)))),
    }
}

pub struct WorkerLeasePorts<Release, Reclaim, Renew> {
    pub release: Release,
    pub reclaim: Reclaim,
    pub renew: Renew,
}

// formal: blocked — Sample placement for the admitted claim and execute the selected lease action. | live routing, Tokio Instant and Store futures | worker_lease_acquisition, receiver_initial_renewal | receiver_incarnation::worker_lease_plans_from_the_admitted_claim_and_clock
pub async fn acquire_observed_worker_lease<Error, Release, Reclaim, Renew>(
    incumbent: OperationContext,
    sample: (i64, Instant),
    member: &str,
    placement: impl FnOnce() -> bool,
    ports: WorkerLeasePorts<
        impl FnOnce(OperationContext) -> Release,
        impl FnOnce(OperationContext, u64, WorkerReclaim) -> Reclaim,
        impl FnOnce(OperationContext) -> Renew,
    >,
    exhausted: Error,
) -> Result<Option<(OperationContext, Option<(i64, Instant)>)>, Error>
where
    Release: Future<Output = ()>,
    Reclaim: Future<Output = Result<Option<OperationContext>, Error>>,
    Renew: Future<Output = Result<OperationGrantRenewal<OperationContext>, Error>>,
{
    let plan = worker_lease_acquisition(
        &incumbent.lease,
        incumbent.owner_epoch,
        member,
        sample.0,
        placement(),
        i64::try_from(SANDBOX_RECEIVER_LEASE_MS + 1_000).unwrap_or(2_000),
    );
    acquire_worker_lease(
        plan,
        incumbent,
        sample,
        ports.release,
        ports.reclaim,
        ports.renew,
        exhausted,
    )
    .await
}

// formal: blocked — Read placement progress only if the numbered Store lease has not advanced. | live routing and Tokio Instant | receiver_renewal_progress | receiver_incarnation::receiver_retry_observes_placement_only_without_store_progress
pub fn observed_receiver_renewal_progress(
    previous: i64,
    refreshed: i64,
    placement_until: Instant,
    placement: impl FnOnce() -> Option<Instant>,
) -> bool {
    if receiver_renewal_progress(previous, refreshed, 0) {
        return true;
    }
    let extension = placement().map_or(0, |until| {
        until.saturating_duration_since(placement_until).as_nanos()
    });
    receiver_renewal_progress(previous, refreshed, extension)
}

// formal: blocked — Read the renewed placement only after refresh succeeds and report a strict deadline advance. | routing refresh future and Tokio Instant | receiver_window_live, receiver_grant_in_scope | receiver_placement::receiver_grant_refresh_keeps_exact_placement_expiry
pub async fn refresh_grant_placement(
    prior: Instant,
    refresh: impl Future<Output = bool>,
    observe: impl FnOnce(Instant) -> Option<Instant>,
) -> Option<bool> {
    if !refresh.await {
        return Some(false);
    }
    let current = observe(Instant::now())?;
    Some(receiver_window_live(
        current.saturating_duration_since(prior).as_nanos(),
    ))
}

// formal: blocked — Read one placed operation and recheck placement only for exact renewed custody. | Store future and live routing | scoped_receiver_read, scoped_receiver_readback | receiver_incarnation::scoped_receiver_readback_rechecks_only_renewed_custody
pub async fn read_scoped_receiver<Error>(
    parent: &str,
    member: &str,
    expected: &OperationContext,
    placement: impl Fn() -> bool,
    read: impl Future<Output = Result<Option<OperationContext>, Error>>,
) -> Result<Option<OperationContext>, Error> {
    if !scoped_receiver_read(parent, member, expected.receiver_claim(), placement()) {
        return Ok(None);
    }
    let Some(observed) = read.await? else {
        return Ok(None);
    };
    let received = observed.receiver_claim();
    let expected = expected.receiver_claim();
    match scoped_receiver_readback(received, expected, None) {
        ScopedReceiverReadback::Refuse => Ok(None),
        ScopedReceiverReadback::CheckPlacement => Ok(matches!(
            scoped_receiver_readback(received, expected, Some(placement())),
            ScopedReceiverReadback::Adopt
        )
        .then_some(observed)),
        ScopedReceiverReadback::Adopt => Ok(Some(observed)),
    }
}

// formal: blocked — Read the sampled Store grant and confirm only the matching claim without a held row. | Store futures and Tokio Instant | refreshed_grant_readback | receiver_incarnation::refreshed_grant_readback_keeps_custody_and_clock_order
pub async fn read_refreshed_grant<Held, Error, Confirmation>(
    expected: &OperationContext,
    read: impl Future<Output = Result<Option<(OperationContext, i64, Option<Held>)>, Error>>,
    confirm: impl FnOnce(OperationContext) -> Confirmation,
) -> Result<Option<(OperationContext, i64, Instant)>, Error>
where
    Confirmation: Future<Output = Result<Confirmed<()>, Error>>,
{
    let sampled_at = Instant::now();
    let Some((observed, store_ms, held)) = read.await? else {
        return Ok(None);
    };
    match refreshed_grant_readback(
        observed.receiver_claim(),
        expected.receiver_claim(),
        held.is_some(),
    ) {
        RefreshedGrantReadback::Refuse => Ok(None),
        RefreshedGrantReadback::ConfirmOnly => {
            confirm(observed).await?;
            Ok(None)
        }
        RefreshedGrantReadback::Adopt => Ok(Some((observed, store_ms, sampled_at))),
    }
}

// formal: blocked — Read Store confirmation before sampling placement and carry its exact error. | Store future and routing observation | receiver_claim_gate | receiver_placement::receiver_confirmation_checks_placement_after_a_committed_claim
pub async fn confirm_placed_receiver<Error>(
    confirm: impl Future<Output = Result<Confirmed<()>, Error>>,
    placement: impl FnOnce() -> bool,
) -> Result<bool, Error> {
    let confirmed = confirm.await?;
    match receiver_claim_gate(confirmed, None) {
        ReceiverClaimGate::Refuse => Ok(false),
        ReceiverClaimGate::ObservePlacement => Ok(matches!(
            receiver_claim_gate(confirmed, Some(placement())),
            ReceiverClaimGate::Proceed
        )),
        ReceiverClaimGate::Proceed => Ok(true),
    }
}

// formal: blocked — Preserve the selected dispatch evidence and return it only after the final Store confirmation and placement sample. | Store future and routing observation | receiver_dispatch, receiver_claim_gate | receiver_incarnation::receiver_dispatch_retains_evidence_after_final_confirmation
pub async fn confirm_receiver_dispatch<Stopped, Receiver, Error>(
    claim: &OperationContext,
    source: ReceiverDispatchSource<Instant, Stopped, Receiver>,
    confirm: impl Future<Output = Result<Confirmed<()>, Error>>,
    placement: impl FnOnce() -> bool,
) -> Result<Option<ReceiverDispatch<Instant, Stopped, Receiver>>, Error> {
    let dispatch = receiver_dispatch(source, claim.lease.op_kind, claim.lease.phase);
    Ok(confirm_placed_receiver(confirm, placement)
        .await?
        .then_some(dispatch))
}

// formal: blocked — Confirm the placed claim before provider qualification, then install the exact returned context before rechecking placement. | Store and provider futures, routing | receiver_claim_gate | receiver_incarnation::receiver_observation_keeps_the_qualified_claim_after_placement_loss
pub async fn qualify_placed_receiver<Error, Confirm, Qualify>(
    claim: &mut OperationContext,
    confirm: impl FnOnce(OperationContext) -> Confirm,
    qualify: impl FnOnce(OperationContext) -> Qualify,
    placement: impl Fn() -> bool,
) -> Result<bool, Error>
where
    Confirm: Future<Output = Result<Confirmed<()>, Error>>,
    Qualify: Future<Output = Result<OperationContext, Error>>,
{
    if !confirm_placed_receiver(confirm(claim.clone()), &placement).await? {
        return Ok(false);
    }
    *claim = qualify(claim.clone()).await?;
    Ok(placement())
}

// formal: blocked — Check placement before polling only the chosen rollback write. | routing observation and Store futures | receiver_rollback_plan, receiver_rollback_entry | receiver_placement::receiver_rollback_uses_the_selected_fence_and_reread
pub async fn enter_receiver_rollback<Error>(
    plan: ReceiverRollbackPlan,
    placement: impl FnOnce() -> bool,
    deadline: impl Future<Output = Result<Confirmed<RollbackCause>, Error>>,
    predecessor_issuance: impl Future<Output = Result<Confirmed<RollbackCause>, Error>>,
) -> Result<ReceiverRollbackEntry, Error> {
    let confirmed = match plan {
        ReceiverRollbackPlan::FenceDeadline => {
            if !placement() {
                return Ok(ReceiverRollbackEntry::Refuse);
            }
            deadline.await?
        }
        ReceiverRollbackPlan::CheckPredecessorIssuance => {
            if !placement() {
                return Ok(ReceiverRollbackEntry::Refuse);
            }
            predecessor_issuance.await?
        }
        ReceiverRollbackPlan::Continue | ReceiverRollbackPlan::ReadClock => {
            return Ok(ReceiverRollbackEntry::Continue);
        }
    };
    Ok(receiver_rollback_entry(plan, confirmed))
}

// formal: blocked — Advance the Store clock by the elapsed whole monotonic milliseconds. | Tokio Instant | advance_receiver_server_time | receiver_incarnation::receiver_rollback_reads_the_selected_clock_and_custody
pub fn advance_server_time_ms(sampled_ms: i64, sampled_at: Instant) -> i64 {
    advance_receiver_server_time(sampled_ms, sampled_at.elapsed().as_millis())
}

// formal: blocked — Read time only when needed and perform the original rollback write and reread. | Store futures, routing and Tokio Instant | receiver_rollback_plan, receiver_rollback_entry, receiver_operation_renews | receiver_incarnation::receiver_rollback_reads_the_selected_clock_and_custody
pub async fn prepare_receiver_rollback<Error, Deadline, Predecessor, Reread>(
    claim: &mut OperationContext,
    clock: &mut Option<(i64, Instant)>,
    server_time: impl Future<Output = Result<i64, Error>>,
    placement: impl FnOnce() -> bool,
    fence_deadline: impl FnOnce(OperationContext) -> Deadline,
    fence_predecessor: impl FnOnce(OperationContext) -> Predecessor,
    reread: impl FnOnce(SandboxId) -> Reread,
) -> Result<bool, Error>
where
    Deadline: Future<Output = Result<Confirmed<RollbackCause>, Error>>,
    Predecessor: Future<Output = Result<Confirmed<RollbackCause>, Error>>,
    Reread: Future<Output = Result<Option<OperationContext>, Error>>,
{
    let rollback = match receiver_rollback_plan(&claim.lease, None) {
        ReceiverRollbackPlan::ReadClock => {
            let (sampled_ms, sampled_at) =
                resolve_receiver_server_clock(clock, server_time).await?;
            let now_ms = advance_server_time_ms(sampled_ms, sampled_at);
            receiver_rollback_plan(&claim.lease, Some(now_ms))
        }
        plan => plan,
    };
    match enter_receiver_rollback(
        rollback,
        placement,
        async { fence_deadline(claim.clone()).await },
        async { fence_predecessor(claim.clone()).await },
    )
    .await?
    {
        ReceiverRollbackEntry::Refuse => Ok(false),
        ReceiverRollbackEntry::Continue => Ok(true),
        ReceiverRollbackEntry::Reread { discard_clock } => {
            if discard_clock {
                *clock = None;
            }
            let sandbox = claim.sandbox_id.clone();
            reread_receiver_rollback(claim, async { reread(sandbox).await }).await
        }
    }
}

/// The existing Store, routing and provider operations that qualify a claim.
pub struct ReceiverQualificationPorts<
    Clock,
    Placement,
    Deadline,
    Predecessor,
    Reread,
    Confirm,
    Qualify,
> {
    pub server_time: Clock,
    pub placement: Placement,
    pub fence_deadline: Deadline,
    pub fence_predecessor: Predecessor,
    pub reread: Reread,
    pub confirm: Confirm,
    pub qualify: Qualify,
}

// formal: blocked — Complete selected rollback before confirming placement and qualifying the resulting claim. | Store, provider and routing calls | receiver_rollback_plan, receiver_rollback_entry, receiver_operation_renews, receiver_claim_gate | receiver_incarnation::receiver_claim_qualifies_only_after_rollback_readback
pub async fn qualify_receiver_claim<Error, Deadline, Predecessor, Reread, Confirm, Qualify>(
    claim: &mut OperationContext,
    clock: &mut Option<(i64, Instant)>,
    ports: ReceiverQualificationPorts<
        impl Future<Output = Result<i64, Error>>,
        impl Fn() -> bool,
        impl FnOnce(OperationContext) -> Deadline,
        impl FnOnce(OperationContext) -> Predecessor,
        impl FnOnce(SandboxId) -> Reread,
        impl FnOnce(OperationContext) -> Confirm,
        impl FnOnce(OperationContext) -> Qualify,
    >,
) -> Result<bool, Error>
where
    Deadline: Future<Output = Result<Confirmed<RollbackCause>, Error>>,
    Predecessor: Future<Output = Result<Confirmed<RollbackCause>, Error>>,
    Reread: Future<Output = Result<Option<OperationContext>, Error>>,
    Confirm: Future<Output = Result<Confirmed<()>, Error>>,
    Qualify: Future<Output = Result<OperationContext, Error>>,
{
    if !prepare_receiver_rollback(
        claim,
        clock,
        ports.server_time,
        &ports.placement,
        ports.fence_deadline,
        ports.fence_predecessor,
        ports.reread,
    )
    .await?
    {
        return Ok(false);
    }
    qualify_placed_receiver(claim, ports.confirm, ports.qualify, ports.placement).await
}

// formal: blocked — Mark the local claim as fencing before the durable reread, then install only its exact renewed custody. | Store future | receiver_operation_renews | receiver_incarnation::rollback_reread_keeps_the_original_fence_and_phase
pub async fn reread_receiver_rollback<Error>(
    claim: &mut OperationContext,
    read: impl Future<Output = Result<Option<OperationContext>, Error>>,
) -> Result<bool, Error> {
    claim.lease.phase = OpExecPhase::FencingRollback;
    let Some(current) = read.await? else {
        return Ok(false);
    };
    if !current.renews_receiver_operation(claim) {
        return Ok(false);
    }
    *claim = current;
    Ok(true)
}

// formal: blocked — Read fresh admission before any selected clock and placement check. | Store reads, routing and Tokio Instant | provider_preparation, provider_startup_window_ms, receiver_provider_window | receiver_incarnation::receiver_preparation_preserves_replay_and_fresh_read_order
pub async fn prepare_provider_entry<Error>(
    lease: &ActiveOpLease,
    replayed: bool,
    clock: &mut Option<(i64, Instant)>,
    admit_unpublished: impl Future<Output = Result<bool, Error>>,
    server_time: impl Future<Output = Result<i64, Error>>,
    placement: impl FnOnce() -> bool,
) -> Result<Option<(bool, Option<Instant>)>, Error> {
    let preparation = provider_preparation(lease.op_kind, replayed);
    if matches!(preparation, ProviderPreparation::Replay) {
        return Ok(Some((false, None)));
    }
    let unpublished = admit_unpublished.await?;
    if !matches!(preparation, ProviderPreparation::ReadAdmissionAndClock) {
        return Ok(Some((unpublished, None)));
    }
    let (current_ms, sampled) = resolve_receiver_server_clock(clock, server_time).await?;
    let remaining = provider_startup_window_ms(
        lease.phase,
        lease.lease_until_ms,
        lease.deadline_at_ms,
        current_ms,
    );
    Ok(observe_provider_window(sampled, remaining, placement)
        .map(|until| (unpublished, Some(until))))
}

pub struct ProviderEntryPorts<Replay, Admit, Clock, Placement, Probe, ReplayDeadline, MapError> {
    pub replay: Replay,
    pub admit_unpublished: Admit,
    pub server_time: Clock,
    pub placement: Placement,
    pub probe: Probe,
    pub replay_deadline: ReplayDeadline,
    pub provider_error: MapError,
}

pub struct ReceiverProviderEntry<Replay, Proof> {
    pub replay: Option<Replay>,
    pub observed: ObservedProviderEntry<Instant, Proof>,
}

// formal: blocked — Read replay first, then observe only the selected admission and provider evidence. | Store and provider futures, routing and Tokio Instant | provider_preparation, stopped_provider_window, provider_entry_outcome, provider_unavailable_detail | receiver_incarnation::receiver_entry_keeps_replay_and_fresh_observations_in_order
pub async fn read_provider_entry<Replay, Proof, Error, Delay, Wake, Stopped>(
    lease: &ActiveOpLease,
    clock: &mut Option<(i64, Instant)>,
    ports: ProviderEntryPorts<
        impl Future<Output = Result<Option<Replay>, Error>>,
        impl Future<Output = Result<bool, Error>>,
        impl Future<Output = Result<i64, Error>>,
        impl FnOnce() -> bool,
        impl FnOnce(Instant) -> Stopped,
        impl FnOnce() -> Option<Instant>,
        impl FnOnce(Option<&'static str>) -> Error,
    >,
) -> Result<Option<ReceiverProviderEntry<Replay, Proof>>, Error>
where
    Stopped: Future<Output = Result<Option<Proof>, PhaseBError<Delay, Wake>>>,
{
    let replay = ports.replay.await?;
    let replayed = replay.is_some();
    let Some((unpublished, provider_until)) = prepare_provider_entry(
        lease,
        replayed,
        clock,
        ports.admit_unpublished,
        ports.server_time,
        ports.placement,
    )
    .await?
    else {
        return Ok(None);
    };
    let observed = qualify_provider_entry(
        provider_until,
        unpublished,
        replayed,
        ports.probe,
        ports.replay_deadline,
    )
    .await
    .map_err(|failure| (ports.provider_error)(provider_unavailable_detail(failure)))?;
    Ok(Some(ReceiverProviderEntry { replay, observed }))
}

// formal: blocked — Preserve direct provider evidence and poll only a selected receiver challenge. | receiver challenge future | provider_dispatch_source | receiver_incarnation::provider_dispatch_polls_only_the_selected_challenge
pub async fn select_receiver_dispatch<Proof, Receiver, Error>(
    observed: ObservedProviderEntry<Instant, Proof>,
    challenge: impl Future<
        Output = Result<Option<ReceiverDispatchSource<Instant, Proof, Receiver>>, Error>,
    >,
) -> Result<Option<ReceiverDispatchSource<Instant, Proof, Receiver>>, Error> {
    match provider_dispatch_source(observed) {
        None => Ok(None),
        Some(Some(source)) => Ok(Some(source)),
        Some(None) => challenge.await,
    }
}

/// The exact claim and clock observed when a receiver challenge finishes.
pub struct ReceiverChallengeResult<Proof, Receiver, Error> {
    pub claim: OperationContext,
    pub clock: Option<(i64, Instant)>,
    pub result: Result<Option<ReceiverDispatchSource<Instant, Proof, Receiver>>, Error>,
}

// formal: blocked — Adopt the exact challenged claim and clock, then confirm the selected provider or receiver dispatch. | Store and receiver futures and live routing | provider_dispatch_source, receiver_dispatch, receiver_claim_gate | receiver_incarnation::receiver_entry_confirms_the_exact_selected_dispatch
pub async fn confirm_receiver_entry<Proof, Receiver, Error, Challenge, Confirm>(
    claim: &mut OperationContext,
    clock: &mut Option<(i64, Instant)>,
    entry: ObservedProviderEntry<Instant, Proof>,
    challenge: impl FnOnce(OperationContext, Option<(i64, Instant)>) -> Challenge,
    confirm: impl FnOnce(OperationContext) -> Confirm,
    placement: impl FnOnce() -> bool,
) -> Result<Option<ReceiverDispatch<Instant, Proof, Receiver>>, Error>
where
    Challenge: Future<Output = ReceiverChallengeResult<Proof, Receiver, Error>>,
    Confirm: Future<Output = Result<Confirmed<()>, Error>>,
{
    let Some(source) = select_receiver_dispatch(entry, async {
        let observed = challenge(claim.clone(), *clock).await;
        *claim = observed.claim;
        *clock = observed.clock;
        observed.result
    })
    .await?
    else {
        return Ok(None);
    };
    confirm_receiver_dispatch(
        claim,
        source,
        async { confirm(claim.clone()).await },
        placement,
    )
    .await
}

// formal: blocked — Form the deadline before sampling placement. Read the clock only for a placed receiver. | Tokio Instant and routing observation | receiver_provider_window | receiver_placement::provider_window_requires_placement_and_a_live_exact_deadline
pub fn observe_provider_window(
    sampled: Instant,
    remaining_ms: u64,
    placement: impl FnOnce() -> bool,
) -> Option<Instant> {
    let until = sampled.checked_add(Duration::from_millis(remaining_ms))?;
    current_provider_window(until, placement).then_some(until)
}

// formal: blocked — Sample placement first and check the exact monotonic deadline. | routing observation and Tokio Instant | receiver_provider_window | receiver_placement::provider_window_requires_placement_and_a_live_exact_deadline
pub fn current_provider_window(until: Instant, placement: impl FnOnce() -> bool) -> bool {
    let placed = placement();
    let remaining_ns = if placed {
        until.saturating_duration_since(Instant::now()).as_nanos()
    } else {
        0
    };
    receiver_provider_window(placed, remaining_ns)
}

// formal: blocked — Read the selected stopped source and the placement deadline only when replay requests it. | provider probe future and routing snapshot | stopped_provider_window, stopped_provider_observation, provider_entry, provider_entry_outcome | receiver_placement::stopped_source_precedes_replay_and_preserves_provider_refusals
pub async fn qualify_provider_entry<Proof, Delay, Wake, Stopped>(
    provider_until: Option<Instant>,
    unpublished: bool,
    replayed: bool,
    probe: impl FnOnce(Instant) -> Stopped,
    replay_deadline: impl FnOnce() -> Option<Instant>,
) -> Result<ObservedProviderEntry<Instant, Proof>, ImageRecoveryFailure>
where
    Stopped: Future<Output = Result<Option<Proof>, PhaseBError<Delay, Wake>>>,
{
    let stopped = match stopped_provider_window(provider_until, unpublished) {
        Some(until) => match stopped_provider_observation(probe(until).await)? {
            Some(proof) => proof.map(|proof| (until, proof)),
            None => return Ok(ObservedProviderEntry::Refuse),
        },
        None => None,
    };
    let entry = provider_entry(stopped, unpublished, provider_until, replayed);
    Ok(observe_provider_entry(entry, replay_deadline))
}

// formal: blocked — Read the clock for a deadline or read placement for a replay according to the selected entry. | Tokio Instant and routing observation | provider_entry, provider_entry_outcome | receiver_placement::provider_entry_reads_only_its_selected_deadline
pub fn observe_provider_entry<Proof>(
    entry: ProviderEntry<Instant, Proof>,
    replay_deadline: impl FnOnce() -> Option<Instant>,
) -> ObservedProviderEntry<Instant, Proof> {
    let (remaining, replay) = match &entry {
        ProviderEntry::CheckStopped(deadline, _) | ProviderEntry::CheckUnpublished(deadline) => (
            deadline
                .saturating_duration_since(Instant::now())
                .as_nanos(),
            None,
        ),
        ProviderEntry::ReadReplayPlacement => (0, replay_deadline()),
        ProviderEntry::ChallengeReceiver | ProviderEntry::Refuse => (0, None),
    };
    provider_entry_outcome(entry, remaining, replay)
}

// formal: blocked — Poll selected renewal and placement refreshes in plan order and preserve the exact replacement claim. | Store and routing futures | receiver_grant_plan, operation_grant_readback, receiver_refresh_progress | receiver_placement::receiver_refresh_keeps_effect_order_and_readback
pub async fn refresh_receiver_grants<Claim: Clone, Error, Renewal, Placement>(
    refreshes: [Option<ReceiverGrantRefresh>; 2],
    claim: &mut Claim,
    mut renew: impl FnMut(Claim) -> Renewal,
    mut placement: impl FnMut() -> Placement,
) -> Result<Option<ReceiverRefreshProgress>, Error>
where
    Renewal: Future<Output = Result<OperationGrantRenewal<Claim>, Error>>,
    Placement: Future<Output = Option<bool>>,
{
    let mut progress = ReceiverRefreshProgress::KeepClock;
    for refresh in refreshes.into_iter().flatten() {
        let advanced = match refresh {
            ReceiverGrantRefresh::RenewOperation => {
                let Some(updated) = operation_grant_readback(renew(claim.clone()).await?) else {
                    return Ok(None);
                };
                match updated {
                    Some(updated) => {
                        *claim = updated;
                        true
                    }
                    None => false,
                }
            }
            ReceiverGrantRefresh::RefreshPlacement => {
                let Some(advanced) = placement().await else {
                    return Ok(None);
                };
                advanced
            }
        };
        progress = receiver_refresh_progress(progress, advanced);
    }
    Ok(Some(progress))
}

// formal: blocked — Observe server elapsed time before the placement interval and pass the exact lease. | Tokio Instant | receiver_grant_clock_window | receiver_incarnation::receiver_challenge_window_keeps_lease_and_clock_observations
pub fn observe_receiver_grant_window(
    lease: &ActiveOpLease,
    clock: (i64, Instant),
    placement: Instant,
) -> ReceiverGrantWindow {
    let elapsed_ms = clock.1.elapsed().as_millis();
    let placement_ms = placement
        .saturating_duration_since(Instant::now())
        .as_millis();
    receiver_grant_clock_window(lease, clock.0, elapsed_ms, placement_ms)
}

// formal: blocked — Observe the router only for the original worker custody. | live routing observation | pinned_provider_placement | receiver_incarnation::provider_placement_checks_custody_before_the_router
pub fn observe_pinned_provider_placement(
    pinned: ReceiverClaim<'_>,
    requested: ReceiverClaim<'_>,
    placement: impl FnOnce() -> bool,
) -> bool {
    match pinned_provider_placement(pinned, requested, None) {
        PinnedProviderPlacement::Refuse => false,
        PinnedProviderPlacement::CheckPlacement => matches!(
            pinned_provider_placement(pinned, requested, Some(placement())),
            PinnedProviderPlacement::Accept
        ),
        PinnedProviderPlacement::Accept => true,
    }
}

// formal: blocked — Sample placement after the handle check and read the clock only while placed. | live routing and monotonic clock callbacks | confirmed_receiver_send | receiver_incarnation::receiver_send_reads_placement_before_the_lease_clock
pub fn observe_confirmed_receiver_send(
    pinned: &str,
    requested: &str,
    placement: impl FnOnce() -> bool,
    remaining: impl FnOnce() -> u128,
) -> bool {
    if !matches!(
        confirmed_receiver_send(pinned, requested, None, None),
        ReceiverSendAction::ReadPlacement
    ) {
        return false;
    }
    let placed = Some(placement());
    if !matches!(
        confirmed_receiver_send(pinned, requested, placed, None),
        ReceiverSendAction::ReadLease
    ) {
        return false;
    }
    matches!(
        confirmed_receiver_send(pinned, requested, placed, Some(remaining())),
        ReceiverSendAction::Dispatch
    )
}

// formal: blocked — At first poll, sample the dispatch deadline and emit the exact witness before running the effect. | Tokio Instant and effect future | receiver_dispatch_witness | receiver_incarnation::placed_dispatch_checks_expiry_before_witness_and_effect
pub async fn run_receiver_dispatch<F: Future>(
    enter_before: Instant,
    witness: Option<&'static str>,
    emit: impl FnOnce(&'static str),
    effect: F,
) -> Option<F::Output> {
    let remaining = enter_before
        .saturating_duration_since(Instant::now())
        .as_nanos();
    if let Some(event) = receiver_dispatch_witness(remaining, witness)? {
        emit(event);
    }
    Some(effect.await)
}

// formal: blocked — Read the original receiver binding only for a changed owner epoch. | Store binding future | receiver_binding_action | receiver_incarnation::receiver_confirmation_reads_binding_only_after_an_epoch_change
pub async fn observe_receiver_binding<Error>(
    pinned: u64,
    committed: u64,
    read: impl Future<Output = Result<bool, Error>>,
) -> Result<bool, Error> {
    Ok(match receiver_binding_action(pinned, committed, None) {
        ReceiverBindingAction::Proceed => true,
        ReceiverBindingAction::ReadBinding => matches!(
            receiver_binding_action(pinned, committed, Some(read.await?)),
            ReceiverBindingAction::Proceed
        ),
        ReceiverBindingAction::Refuse => false,
    })
}

// formal: blocked — Recheck placement only for the original runtime and handle. | live routing observation | confirmed_receiver_target | receiver_incarnation::confirmed_receiver_requires_the_exact_target_before_placement
pub fn confirm_receiver_target(
    sandbox: &str,
    generation: u64,
    requested: cma_operation_runner::receiver::ReceiverIdentity<'_>,
    observed: cma_operation_runner::receiver::WorkerReceiverAuthority<'_>,
    placement: impl FnOnce() -> bool,
) -> bool {
    match confirmed_receiver_target(sandbox, generation, requested, observed, None) {
        ConfirmedReceiverTarget::Refuse => false,
        ConfirmedReceiverTarget::CheckPlacement => matches!(
            confirmed_receiver_target(sandbox, generation, requested, observed, Some(placement())),
            ConfirmedReceiverTarget::Accept
        ),
        ConfirmedReceiverTarget::Accept => true,
    }
}

// formal: blocked — Read the prior deadline before the renewed deadline and only for matching custody. | monotonic clock observations | receiver_renewed_window, receiver_window_live, renewed_receiver_deadline | receiver_incarnation::renewed_receiver_reads_the_two_live_windows_in_order
pub fn observe_renewed_receiver(
    placed: bool,
    pinned: ReceiverAcknowledgement<'_>,
    renewed: ReceiverAcknowledgement<'_>,
    previous: Instant,
    current: Instant,
    mut now: impl FnMut() -> Instant,
) -> Option<Instant> {
    let window = receiver_renewed_window(placed, pinned, renewed, current)?;
    let previous = previous.saturating_duration_since(now()).as_nanos();
    if !receiver_window_live(previous) {
        return None;
    }
    let renewed = window.deadline.saturating_duration_since(now()).as_nanos();
    renewed_receiver_deadline(previous, renewed, window.deadline)
}

// formal: blocked — Sample time only for an accepted token or eligible cold allocation. | monotonic time callback | receiver_authority_window, receiver_authority_live | receiver_incarnation::receiver_authority_requires_the_owner_window_and_exact_target
pub fn authorize_receiver<'a>(
    claim: cma_operation_runner::receiver::ReceiverClaim<'a>,
    observed: ReceiverAuthorityObservation<'a>,
    remaining: impl FnOnce() -> u128,
) -> bool {
    let Some(window) = receiver_authority_window(claim, observed) else {
        return false;
    };
    receiver_authority_live(window, remaining())
}

// formal: blocked — Poll only the selected challenge then compare the actual returned authority. | receiver future and authority observation | receiver_grant_plan, worker_receiver_authorizes, worker_unbound_create_authorizes | receiver_placement::receiver_challenge_requires_the_committed_plan_and_authority
pub async fn challenge_receiver<Authority, Error>(
    plan: ReceiverGrantPlan,
    confirm: impl Future<Output = Result<Option<Authority>, Error>>,
    authorizes: impl FnOnce(&Authority) -> bool,
) -> Result<Option<Authority>, Error> {
    if !matches!(plan, ReceiverGrantPlan::Challenge) {
        return Ok(None);
    }
    Ok(confirm.await?.filter(authorizes))
}

/// The original placement, Store and receiver operations for grant acquisition.
pub struct ReceiverGrantPorts<
    Placement,
    Time,
    Renew,
    Refresh,
    Readback,
    Confirm,
    Challenge,
    Authorize,
> {
    pub placement: Placement,
    pub server_time: Time,
    pub renew: Renew,
    pub refresh: Refresh,
    pub readback: Readback,
    pub confirm: Confirm,
    pub challenge: Challenge,
    pub authorizes: Authorize,
}

// formal: blocked — Read placement and time, execute the selected refreshes, and challenge only the committed grant. | routing, clock, Store and receiver futures | receiver_grant_plan, receiver_refresh_progress, refreshed_grant_readback | receiver_incarnation::receiver_grant_driver_checks_the_committed_custody
pub async fn acquire_receiver_grant<
    Held,
    Authority,
    Error,
    Time,
    Renew,
    Refresh,
    Readback,
    Confirm,
    Challenge,
>(
    claim: &mut OperationContext,
    clock: &mut Option<(i64, Instant)>,
    ports: ReceiverGrantPorts<
        impl Fn(Instant) -> Option<Instant>,
        impl Fn() -> Time,
        impl FnMut(OperationContext) -> Renew,
        impl FnMut(Duration) -> Refresh,
        impl FnOnce(OperationContext) -> Readback,
        impl FnOnce(OperationContext) -> Confirm,
        impl FnOnce(OperationContext) -> Challenge,
        impl FnOnce(&OperationContext, &Authority) -> bool,
    >,
) -> Result<Option<Authority>, Error>
where
    Time: Future<Output = Result<i64, Error>>,
    Renew: Future<Output = Result<OperationGrantRenewal<OperationContext>, Error>>,
    Refresh: Future<Output = bool>,
    Readback: Future<Output = Result<Option<(OperationContext, i64, Option<Held>)>, Error>>,
    Confirm: Future<Output = Result<Confirmed<()>, Error>>,
    Challenge: Future<Output = Result<Option<Authority>, Error>>,
{
    let ReceiverGrantPorts {
        placement,
        server_time,
        renew,
        mut refresh,
        readback,
        confirm,
        challenge,
        authorizes,
    } = ports;
    let lease_floor_ms = i64::try_from(SANDBOX_RECEIVER_LEASE_MS).unwrap_or(1_000);
    let refresh_below_ms = i64::try_from(RENEWAL_GRANT_MIN_REMAINING.as_millis()).unwrap_or(2_000);
    let Some(previous_placement) = placement(Instant::now()) else {
        return Ok(None);
    };
    let sampled = resolve_receiver_server_clock(clock, async { server_time().await }).await?;
    let ReceiverGrantPlan::CheckAgain { refreshes } = receiver_grant_plan(
        observe_receiver_grant_window(&claim.lease, sampled, previous_placement),
        lease_floor_ms,
        ReceiverGrantStep::Prepare { refresh_below_ms },
    ) else {
        return Ok(None);
    };
    let Some(progress) = refresh_receiver_grants(refreshes, claim, renew, || {
        refresh_grant_placement(
            previous_placement,
            refresh(RENEWAL_GRANT_MIN_REMAINING),
            &placement,
        )
    })
    .await?
    else {
        return Ok(None);
    };
    match progress {
        ReceiverRefreshProgress::KeepClock => {}
        ReceiverRefreshProgress::ResampleClock => *clock = None,
        ReceiverRefreshProgress::Readback => {
            *clock = None;
            let Some((persisted, now, sampled_at)) =
                read_refreshed_grant(claim, async { readback(claim.clone()).await }, confirm)
                    .await?
            else {
                return Ok(None);
            };
            *claim = persisted;
            *clock = Some((now, sampled_at));
        }
    }
    let Some(committed_placement) = placement(Instant::now()) else {
        return Ok(None);
    };
    let sampled = resolve_receiver_server_clock(clock, async { server_time().await }).await?;
    let plan = receiver_grant_plan(
        observe_receiver_grant_window(&claim.lease, sampled, committed_placement),
        lease_floor_ms,
        ReceiverGrantStep::BeforeChallenge,
    );
    let claim = &*claim;
    challenge_receiver(
        plan,
        async { challenge(claim.clone()).await },
        |authority| authorizes(claim, authority),
    )
    .await
}
