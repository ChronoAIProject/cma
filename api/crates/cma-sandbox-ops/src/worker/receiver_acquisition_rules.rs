//! Qualify the identities presented to a Sandbox operation receiver.

use cma_operation_runner::{
    fenced_timeout::{
        image_recovery::{classify_image_recovery, ImageRecoveryFailure},
        Confirmed, Outcome, PhaseBError, RollbackCause,
    },
    receiver::{
        advance_receiver_server_time, cached_receiver_has_headroom, cached_receiver_matches,
        provider_startup_window_required, receiver_epoch_requires_binding,
        receiver_operation_renews, receiver_scope_identity_matches, receiver_send_action,
        receiver_window_live, renewed_receiver_matches, worker_claim_matches,
        worker_receiver_authorizes, worker_receiver_token, worker_unbound_create_authorizes,
        CachedReceiver, ProviderEntry, ReceiverAcknowledgement, ReceiverClaim,
        ReceiverClaimPurpose, ReceiverGrantWindow, ReceiverIdentity, ReceiverQuiescence,
        ReceiverRollbackPlan, ReceiverSendAction, ReceiverSendObservation, RetainedReceiver,
        TakeoverTarget, WorkerReceiverAuthority, WorkerReceiverToken,
    },
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    placement::WorkScope,
};

use super::authority_rules::{claim_matches, rollback_requested};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_acquisition_rules_spec.rs");

// Rule — A live dispatch carries the original witness, including its absence.
#[cfg_attr(verus_keep_ghost, verus_spec(dispatch => ensures receiver_dispatch_witness_rule(remaining, witness, dispatch)))]
pub fn receiver_dispatch_witness(remaining: u128, witness: Option<&str>) -> Option<Option<&str>> {
    if receiver_window_live(remaining) {
        Some(witness)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverBindingAction {
    Refuse,
    ReadBinding,
    Proceed,
}

// Rule — Any changed receiver epoch requires the exact durable binding before confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures receiver_binding_action_rule(pinned, committed, binding, action)))]
pub fn receiver_binding_action(
    pinned: u64,
    committed: u64,
    binding: Option<bool>,
) -> ReceiverBindingAction {
    if !receiver_epoch_requires_binding(pinned, committed) {
        return ReceiverBindingAction::Proceed;
    }
    match binding {
        None => ReceiverBindingAction::ReadBinding,
        Some(true) => ReceiverBindingAction::Proceed,
        Some(false) => ReceiverBindingAction::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PinnedProviderPlacement {
    Refuse,
    CheckPlacement,
    Accept,
}

// Rule — Only the original claim and epoch can request or use a live placement observation.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures pinned_provider_placement_rule(pinned, requested, placed, route)))]
pub fn pinned_provider_placement(
    pinned: ReceiverClaim<'_>,
    requested: ReceiverClaim<'_>,
    placed: Option<bool>,
) -> PinnedProviderPlacement {
    if !worker_claim_matches(pinned, requested, ReceiverClaimPurpose::ProviderPlacement) {
        return PinnedProviderPlacement::Refuse;
    }
    match placed {
        None => PinnedProviderPlacement::CheckPlacement,
        Some(true) => PinnedProviderPlacement::Accept,
        Some(false) => PinnedProviderPlacement::Refuse,
    }
}

// Rule — A send requires the pinned handle, current placement and a positive remaining lease.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures confirmed_receiver_send_rule(pinned, requested, placed, remaining, action)))]
pub fn confirmed_receiver_send(
    pinned: &str,
    requested: &str,
    placed: Option<bool>,
    remaining: Option<u128>,
) -> ReceiverSendAction {
    if !matches!(
        receiver_send_action(ReceiverSendObservation::Handle { pinned, requested }),
        ReceiverSendAction::ReadPlacement
    ) {
        return ReceiverSendAction::Refuse;
    }
    let Some(assigned) = placed else {
        return ReceiverSendAction::ReadPlacement;
    };
    if !matches!(
        receiver_send_action(ReceiverSendObservation::Placement { assigned }),
        ReceiverSendAction::ReadLease
    ) {
        return ReceiverSendAction::Refuse;
    }
    match remaining {
        None => ReceiverSendAction::ReadLease,
        Some(remaining) => receiver_send_action(ReceiverSendObservation::Lease { remaining }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CachedReceiverSlot {
    Refuse,
    ReadClock,
    Take,
}

// Rule — Take the exact cached receiver only when its remaining lease exceeds the headroom floor.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cached_receiver_slot_rule(scope_epoch, parent, candidate, requested, cached, remaining, route)))]
pub fn cached_receiver_slot(
    scope_epoch: u64,
    parent: &str,
    candidate: &str,
    requested: CachedReceiver<'_>,
    cached: CachedReceiver<'_>,
    remaining: Option<u128>,
) -> CachedReceiverSlot {
    if !cached_receiver_matches(scope_epoch, parent, candidate, requested, cached) {
        return CachedReceiverSlot::Refuse;
    }
    match remaining {
        None => CachedReceiverSlot::ReadClock,
        Some(remaining) if cached_receiver_has_headroom(remaining) => CachedReceiverSlot::Take,
        Some(_) => CachedReceiverSlot::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CachedReceiverReturn {
    Refuse,
    CheckPlacement,
    ReadClock,
    Return,
}

// Rule — Returning the taken receiver requires published custody, live placement and a live lease.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cached_receiver_return_rule(confirmed, placed, remaining, route)))]
pub fn cached_receiver_return(
    confirmed: Confirmed<()>,
    placed: Option<bool>,
    remaining: Option<u128>,
) -> CachedReceiverReturn {
    if reclaimed_receiver(confirmed).is_none() {
        return CachedReceiverReturn::Refuse;
    }
    match (placed, remaining) {
        (None, _) => CachedReceiverReturn::CheckPlacement,
        (Some(true), None) => CachedReceiverReturn::ReadClock,
        (Some(true), Some(remaining)) if receiver_window_live(remaining) => {
            CachedReceiverReturn::Return
        }
        _ => CachedReceiverReturn::Refuse,
    }
}

// Rule — A Sandbox receiver reads a candidate only for its exact parent.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_candidate_parent_rule(candidate, parent, accepted)))]
pub fn receiver_candidate_parent(candidate: &str, parent: &str) -> bool {
    candidate == parent
}

// Rule — Read only the exact Sandbox candidate in its current assigned shard.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_candidate_scoped_rule(scope, candidate, parent, revision, recorded, canonical, accepted)))]
pub fn receiver_candidate_scoped(
    scope: &WorkScope<'_>,
    candidate: &str,
    parent: &str,
    revision: u64,
    recorded: u16,
    canonical: u16,
) -> bool {
    receiver_candidate_parent(candidate, parent)
        && scope.accepts_placement(revision, recorded, canonical)
}

// Rule — Retirement never enters receiver acquisition. A pinned operation must match the durable ID.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_operation_admitted_rule(expected, durable, kind, accepted)))]
pub fn receiver_operation_admitted(
    expected: Option<&str>,
    durable: &str,
    kind: MajorOpKind,
) -> bool {
    let expected_matches = match expected {
        Some(expected) => expected == durable,
        None => true,
    };
    expected_matches && !matches!(kind, MajorOpKind::RetireSandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverOperationAdmission {
    Refuse,
    CheckSupport,
    Proceed,
}

// Rule — Require the requested durable operation before asking whether the provider supports it.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures receiver_operation_support_rule(expected, durable, kind, supported, route)))]
pub fn receiver_operation_support(
    expected: Option<&str>,
    durable: &str,
    kind: MajorOpKind,
    supported: Option<bool>,
) -> ReceiverOperationAdmission {
    if !receiver_operation_admitted(expected, durable, kind) {
        return ReceiverOperationAdmission::Refuse;
    }
    match supported {
        None => ReceiverOperationAdmission::CheckSupport,
        Some(true) => ReceiverOperationAdmission::Proceed,
        Some(false) => ReceiverOperationAdmission::Refuse,
    }
}

// Rule — Run displacement handling on absence or error, skipping it only for a qualified claim.
#[cfg_attr(verus_keep_ghost, verus_spec(displaced => ensures receiver_qualification_displaced_rule(qualified, displaced)))]
pub fn receiver_qualification_displaced<Claim, Error>(
    qualified: &Result<Option<Claim>, Error>,
) -> bool {
    !matches!(qualified, Ok(Some(_)))
}

// Rule — Count a scoped execution only while its original claim remains the effective outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(counted => ensures scoped_execution_counted_rule(outcome, counted)))]
pub fn scoped_execution_counted(outcome: Outcome) -> bool {
    !matches!(outcome, Outcome::StaleFence | Outcome::Superseded)
}

// Rule — A due page belongs to the requested placement only at the exact current revision.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures due_page_revision_current_rule(requested, observed, current)))]
pub fn due_page_revision_current(requested: u64, observed: Option<u64>) -> bool {
    observed == Some(requested)
}

// Rule — A Sandbox sweep requires at least one installed operation, retirement or credential handler.
#[cfg_attr(verus_keep_ghost, verus_spec(registered => ensures sweep_handlers_registered_rule(operations, retirements, credentials, registered)))]
pub fn sweep_handlers_registered(operations: bool, retirements: bool, credentials: bool) -> bool {
    operations || retirements || credentials
}

// Rule — Discover at most four pages and follow only a returned cursor after the first page.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures scoped_sweep_page_rule(index, has_next, read)))]
pub fn scoped_sweep_page(index: usize, has_next: bool) -> bool {
    index < 4 && (index == 0 || has_next)
}

// Rule — Keep the first observed error and count exactly one successful completed claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_sweep_step_rule(first_error, outcome, result)))]
pub fn scoped_sweep_step<Error>(
    first_error: Option<Error>,
    outcome: Result<bool, Error>,
) -> (usize, Option<Error>) {
    match outcome {
        Ok(true) => (1, first_error),
        Ok(false) => (0, first_error),
        Err(error) => match first_error {
            Some(first) => (0, Some(first)),
            None => (0, Some(error)),
        },
    }
}

// Rule — Each completed maintenance pass contributes its original count and only its first error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_maintenance_step_rule(first_error, outcome, result)))]
pub fn scoped_maintenance_step<Error>(
    first_error: Option<Error>,
    outcome: Result<usize, Error>,
) -> (usize, Option<Error>) {
    match outcome {
        Ok(count) => (count, first_error),
        Err(error) => scoped_sweep_step(first_error, Err(error)),
    }
}

// Rule — An empty sealed retirement page skips the current retention-policy read.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures sealed_retirement_policy_needed_rule(numbered, read)))]
pub fn sealed_retirement_policy_needed(numbered: usize) -> bool {
    numbered != 0
}

// Rule — A pinned rollback runs only the named operation after its lease enters fencing rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures scoped_rollback_matches_lease_rule(expected, lease, accepted)))]
pub fn scoped_rollback_matches_lease(expected: Option<&str>, lease: &ActiveOpLease) -> bool {
    let observed = lease.observe();
    rollback_requested(
        expected,
        observed.id,
        matches!(observed.phase, OpExecPhase::FencingRollback),
    )
}

// Rule — A numbered Sandbox claim can enter execution only on its recorded worker.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures worker_execution_owner_rule(lease, holder, owned)))]
pub fn worker_execution_owner(lease: &ActiveOpLease, holder: &str) -> bool {
    lease.observe().owner == holder
}

// Rule — An applied or replayed claim permits execution and either custody refusal retains its exact outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures worker_claim_refusal_rule(confirmed, refusal)))]
pub fn worker_claim_refusal(confirmed: Confirmed<()>) -> Option<Outcome> {
    match confirmed {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => None,
        Confirmed::StaleFence => Some(Outcome::StaleFence),
        Confirmed::Superseded => Some(Outcome::Superseded),
    }
}

// Rule — A worker without a renewal coordinator can run standalone when renewable work is disabled or in a test build.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures standalone_execution_allowed_rule(renewable_work, test_build, allowed)))]
pub fn standalone_execution_allowed(renewable_work: bool, test_build: bool) -> bool {
    !renewable_work || test_build
}

// Rule — Apply and replay carry the entire renewed lease, and each refused write stops with its exact outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_renewal_result_rule(confirmation, result)))]
pub fn worker_renewal_result<Lease>(confirmation: Confirmed<Lease>) -> Result<Lease, Outcome> {
    match confirmation {
        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => Ok(lease),
        Confirmed::StaleFence => Err(Outcome::StaleFence),
        Confirmed::Superseded => Err(Outcome::Superseded),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopedClaimAction {
    Corrupt,
    ObservePlacement,
    Release,
    Skip,
    Execute,
}

// Rule — Require the exact claim before reading placement, then apply the original operation pin.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures scoped_claim_action_rule(claim, sandbox, member, expected, placed, action)))]
pub fn scoped_claim_action(
    claim: ReceiverClaim<'_>,
    sandbox: &str,
    member: &str,
    expected: Option<&str>,
    placed: Option<bool>,
) -> ScopedClaimAction {
    if !claim_matches(claim.sandbox, sandbox, claim.lease.observe().owner, member) {
        return ScopedClaimAction::Corrupt;
    }
    match placed {
        None => ScopedClaimAction::ObservePlacement,
        Some(false) => ScopedClaimAction::Release,
        Some(true) if scoped_rollback_matches_lease(expected, claim.lease) => {
            ScopedClaimAction::Execute
        }
        Some(true) => ScopedClaimAction::Skip,
    }
}

// Rule — Keep the exact reclaimed claim from Applied or Replayed and refuse every other result.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures reclaimed_receiver_rule(confirmation, claim)))]
pub fn reclaimed_receiver<Claim>(confirmation: Confirmed<Claim>) -> Option<Claim> {
    match confirmation {
        Confirmed::Applied(claim) | Confirmed::Replayed(claim) => Some(claim),
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}

// Rule — Successful absence proceeds to provider entry; custody loss and retries stop acquisition.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures stopped_provider_observation_rule(&observed, &outcome)))]
pub fn stopped_provider_observation<Proof, Delay, Wake>(
    observed: Result<Option<Proof>, PhaseBError<Delay, Wake>>,
) -> Result<Option<Option<Proof>>, ImageRecoveryFailure> {
    let carried = match observed {
        Ok(proof) => Ok(Some(proof)),
        Err(error) => Err(error),
    };
    classify_image_recovery(carried)
}

// Rule — The bound receiver reports a custody witness only for an executing Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(witness => ensures bound_receiver_witness_rule(kind, phase, witness)))]
pub fn bound_receiver_witness(kind: MajorOpKind, phase: OpExecPhase) -> Option<&'static str> {
    if matches!(kind, MajorOpKind::PauseSandbox) && matches!(phase, OpExecPhase::Executing) {
        Some("custody_confirmed")
    } else {
        None
    }
}

// Rule — An undispatched Create reports a witness only while executing.
#[cfg_attr(verus_keep_ghost, verus_spec(witness => ensures undispatched_create_witness_rule(phase, witness)))]
pub fn undispatched_create_witness(phase: OpExecPhase) -> Option<&'static str> {
    if matches!(phase, OpExecPhase::Executing) {
        Some("undispatched_create_confirmed")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmedReceiverTarget {
    Refuse,
    CheckPlacement,
    Accept,
}

// Rule — Only the exact receiver handle and runtime identity can reach the final placement check.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures confirmed_receiver_target_rule(sandbox, generation, requested, observed, placed, route)))]
pub fn confirmed_receiver_target(
    sandbox: &str,
    generation: u64,
    requested: ReceiverIdentity<'_>,
    observed: WorkerReceiverAuthority<'_>,
    placed: Option<bool>,
) -> ConfirmedReceiverTarget {
    let token = observed.token;
    if observed.handle != requested.runtime
        || token.sandbox != sandbox
        || token.generation != generation
        || token.boot != requested.boot
        || token.home != requested.home
    {
        return ConfirmedReceiverTarget::Refuse;
    }
    match placed {
        None => ConfirmedReceiverTarget::CheckPlacement,
        Some(true) => ConfirmedReceiverTarget::Accept,
        Some(false) => ConfirmedReceiverTarget::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverRenewedWindow<Deadline> {
    pub(super) deadline: Deadline,
}

// Rule — Retain the original deadline only for a matching renewed acknowledgement under placement.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures receiver_renewed_window_rule(placed, pinned, renewed, deadline, &window)))]
pub fn receiver_renewed_window<Deadline>(
    placed: bool,
    pinned: ReceiverAcknowledgement<'_>,
    renewed: ReceiverAcknowledgement<'_>,
    deadline: Deadline,
) -> Option<ReceiverRenewedWindow<Deadline>> {
    if renewed_receiver_matches(placed, pinned, renewed) {
        Some(ReceiverRenewedWindow { deadline })
    } else {
        None
    }
}

/// The observed receiver or the durable proof that cold provisioning is undispatched.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverAuthorityObservation<'a> {
    Bound(WorkerReceiverAuthority<'a>),
    UndispatchedCreate,
}

/// The original claim and its checked authority, ready for the clock sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverAuthorityWindow<'a> {
    claim: ReceiverClaim<'a>,
    checked: Option<WorkerReceiverToken<'a>>,
}

// Rule — Only a valid bound token or an eligible cold allocation reaches the clock.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures receiver_authority_window_rule(claim, observed, &window)))]
pub fn receiver_authority_window<'a>(
    claim: ReceiverClaim<'a>,
    observed: ReceiverAuthorityObservation<'a>,
) -> Option<ReceiverAuthorityWindow<'a>> {
    let checked = match observed {
        ReceiverAuthorityObservation::Bound(observed) => {
            let Some(token) = worker_receiver_token(
                claim.lease.observe().owner,
                claim.epoch,
                claim.sandbox,
                observed,
            ) else {
                return None;
            };
            Some(token)
        }
        ReceiverAuthorityObservation::UndispatchedCreate => {
            let target = match claim.target {
                ReceiverQuiescence::Allocation {
                    claim, controller, ..
                } => TakeoverTarget::Allocation {
                    claim_present: claim.is_some(),
                    controller_present: controller.is_some(),
                },
                ReceiverQuiescence::RetainedRuntime(_) => TakeoverTarget::RetainedRuntime,
                ReceiverQuiescence::AgentSlot { .. } => TakeoverTarget::AgentSlot,
            };
            // A positive window isolates the existing target eligibility rule. The caller
            // samples the real deadline only after eligibility succeeds.
            if !worker_unbound_create_authorizes(claim.lease.observe().kind, target, 1) {
                return None;
            }
            None
        }
    };
    Some(ReceiverAuthorityWindow { claim, checked })
}

// Rule — Require a live window and the exact retained target for a checked Pause receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_authority_live_rule(&window, remaining, accepted)))]
pub fn receiver_authority_live(window: ReceiverAuthorityWindow<'_>, remaining: u128) -> bool {
    let claim = window.claim;
    let kind = claim.lease.observe().kind;
    match window.checked {
        Some(checked) => {
            let retained = match claim.target {
                ReceiverQuiescence::RetainedRuntime(identity) => Some(RetainedReceiver {
                    identity,
                    generation: claim.generation,
                }),
                _ => None,
            };
            worker_receiver_authorizes(kind, retained, checked, remaining)
        }
        None => receiver_window_live(remaining),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiverDispatchSource<Deadline, Stopped, Receiver> {
    Provider {
        deadline: Deadline,
        stopped: Option<Stopped>,
    },
    Bound {
        deadline: Deadline,
        receiver: Receiver,
    },
    UndispatchedCreate {
        deadline: Deadline,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ReceiverDispatch<Deadline, Stopped, Receiver> {
    pub deadline: Deadline,
    pub stopped: Option<Stopped>,
    pub witness: Option<&'static str>,
    pub receiver: Option<Receiver>,
}

// Rule — Carry the selected deadline and its exact evidence. Report a witness only for its executing route.
#[cfg_attr(verus_keep_ghost, verus_spec(dispatch => ensures receiver_dispatch_rule(source, kind, phase, dispatch)))]
pub fn receiver_dispatch<Deadline, Stopped, Receiver>(
    source: ReceiverDispatchSource<Deadline, Stopped, Receiver>,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> ReceiverDispatch<Deadline, Stopped, Receiver> {
    match source {
        ReceiverDispatchSource::Provider { deadline, stopped } => ReceiverDispatch {
            deadline,
            stopped,
            witness: None,
            receiver: None,
        },
        ReceiverDispatchSource::Bound { deadline, receiver } => ReceiverDispatch {
            deadline,
            stopped: None,
            witness: bound_receiver_witness(kind, phase),
            receiver: Some(receiver),
        },
        ReceiverDispatchSource::UndispatchedCreate { deadline } => ReceiverDispatch {
            deadline,
            stopped: None,
            witness: undispatched_create_witness(phase),
            receiver: None,
        },
    }
}

// Rule — A receiver grant keeps both the admitted and candidate revisions, with the canonical shard still assigned.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_grant_in_scope_rule(scope, admitted_revision, candidate_revision, shard, canonical_shard, accepted)))]
pub fn receiver_grant_in_scope(
    scope: &WorkScope<'_>,
    admitted_revision: u64,
    candidate_revision: u64,
    shard: u16,
    canonical_shard: u16,
) -> bool {
    scope.placement_revision == admitted_revision
        && scope.accepts_placement(candidate_revision, shard, canonical_shard)
}

// Rule — Read durable receiver custody only for the placed Sandbox and original owner.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures scoped_receiver_read_rule(parent, member, claim, placed, read)))]
pub fn scoped_receiver_read(
    parent: &str,
    member: &str,
    claim: ReceiverClaim<'_>,
    placed: bool,
) -> bool {
    placed
        && receiver_scope_identity_matches(
            parent,
            member,
            claim.sandbox,
            claim.lease.observe().owner,
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ScopedReceiverReadback {
    Refuse,
    CheckPlacement,
    Adopt,
}

// Rule — Adopt only exact renewed custody and require a new placement observation for that custody.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures scoped_receiver_readback_rule(observed, expected, placed, route)))]
pub fn scoped_receiver_readback(
    observed: ReceiverClaim<'_>,
    expected: ReceiverClaim<'_>,
    placed: Option<bool>,
) -> ScopedReceiverReadback {
    if !receiver_operation_renews(observed, expected) {
        return ScopedReceiverReadback::Refuse;
    }
    match placed {
        None => ScopedReceiverReadback::CheckPlacement,
        Some(false) => ScopedReceiverReadback::Refuse,
        Some(true) => ScopedReceiverReadback::Adopt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefreshedGrantReadback {
    Refuse,
    ConfirmOnly,
    Adopt,
}

// Rule — Foreign custody stops immediately. A matching readback is adopted only with a held grant.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures refreshed_grant_readback_rule(observed, expected, held, route)))]
pub fn refreshed_grant_readback(
    observed: ReceiverClaim<'_>,
    expected: ReceiverClaim<'_>,
    held: bool,
) -> RefreshedGrantReadback {
    if !receiver_operation_renews(observed, expected) {
        RefreshedGrantReadback::Refuse
    } else if held {
        RefreshedGrantReadback::Adopt
    } else {
        RefreshedGrantReadback::ConfirmOnly
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverClaimGate {
    Refuse,
    ObservePlacement,
    Proceed,
}

// Rule — Only an applied or replayed confirmation may read placement or proceed under a current assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures receiver_claim_gate_rule(confirmed, placed, route)))]
pub fn receiver_claim_gate(confirmed: Confirmed<()>, placed: Option<bool>) -> ReceiverClaimGate {
    if reclaimed_receiver(confirmed).is_none() {
        return ReceiverClaimGate::Refuse;
    }
    match placed {
        None => ReceiverClaimGate::ObservePlacement,
        Some(true) => ReceiverClaimGate::Proceed,
        Some(false) => ReceiverClaimGate::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverRollbackEntry {
    Refuse,
    Continue,
    Reread { discard_clock: bool },
}

// Rule — A committed rollback write is adopted. Losing the deadline fence stops entry, while losing the issuance race leaves execution in place.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures receiver_rollback_entry_rule(plan, confirmed, route)))]
pub fn receiver_rollback_entry(
    plan: ReceiverRollbackPlan,
    confirmed: Confirmed<RollbackCause>,
) -> ReceiverRollbackEntry {
    let committed = reclaimed_receiver(confirmed).is_some();
    match plan {
        ReceiverRollbackPlan::FenceDeadline => {
            if committed {
                ReceiverRollbackEntry::Reread {
                    discard_clock: true,
                }
            } else {
                ReceiverRollbackEntry::Refuse
            }
        }
        ReceiverRollbackPlan::CheckPredecessorIssuance if committed => {
            ReceiverRollbackEntry::Reread {
                discard_clock: false,
            }
        }
        _ => ReceiverRollbackEntry::Continue,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderPreparation {
    Replay,
    ReadAdmission,
    ReadAdmissionAndClock,
}

// Rule — A replay skips fresh admission and time. Fresh Revive and image update also read the clock.
#[cfg_attr(verus_keep_ghost, verus_spec(preparation => ensures provider_preparation_rule(kind, replayed, preparation)))]
pub fn provider_preparation(kind: MajorOpKind, replayed: bool) -> ProviderPreparation {
    if replayed {
        ProviderPreparation::Replay
    } else if provider_startup_window_required(kind, replayed) {
        ProviderPreparation::ReadAdmissionAndClock
    } else {
        ProviderPreparation::ReadAdmission
    }
}

// Rule — Provider work needs live placement and a positive remaining window.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures receiver_provider_window_rule(placed, remaining_ns, open)))]
pub fn receiver_provider_window(placed: bool, remaining_ns: u128) -> bool {
    placed && receiver_window_live(remaining_ns)
}

// Rule — Only a published source with a live provider deadline needs stopped-source evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures stopped_provider_window_rule(deadline, unpublished, window)))]
pub fn stopped_provider_window<Deadline>(
    deadline: Option<Deadline>,
    unpublished: bool,
) -> Option<Deadline> {
    if unpublished {
        None
    } else {
        deadline
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservedProviderEntry<Deadline, Proof> {
    Refuse,
    Enter {
        deadline: Deadline,
        stopped: Option<Proof>,
    },
    ChallengeReceiver,
}

// Rule — Only missing provider finality becomes unavailable with the retained-provider diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(detail => ensures provider_unavailable_detail_rule(failure, detail)))]
pub fn provider_unavailable_detail(failure: ImageRecoveryFailure) -> Option<&'static str> {
    match failure {
        ImageRecoveryFailure::RetainedRuntimeUnverified => None,
        ImageRecoveryFailure::ProviderFinalityMissing => {
            Some("retained provider evidence could not be qualified")
        }
    }
}

// Rule — Preserve direct provider evidence, or request only the receiver challenge.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures provider_dispatch_source_rule(observed, &route)))]
pub fn provider_dispatch_source<Deadline, Proof, Receiver>(
    observed: ObservedProviderEntry<Deadline, Proof>,
) -> Option<Option<ReceiverDispatchSource<Deadline, Proof, Receiver>>> {
    match observed {
        ObservedProviderEntry::Refuse => None,
        ObservedProviderEntry::Enter { deadline, stopped } => {
            Some(Some(ReceiverDispatchSource::Provider { deadline, stopped }))
        }
        ObservedProviderEntry::ChallengeReceiver => Some(None),
    }
}

// Rule — Preserve the selected live deadline and stopped proof, or use the exact replay placement.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures provider_entry_outcome_rule(entry, remaining, replay, outcome)))]
pub fn provider_entry_outcome<Deadline, Proof>(
    entry: ProviderEntry<Deadline, Proof>,
    remaining: u128,
    replay: Option<Deadline>,
) -> ObservedProviderEntry<Deadline, Proof> {
    match entry {
        ProviderEntry::CheckStopped(deadline, proof) if receiver_window_live(remaining) => {
            ObservedProviderEntry::Enter {
                deadline,
                stopped: Some(proof),
            }
        }
        ProviderEntry::CheckUnpublished(deadline) if receiver_window_live(remaining) => {
            ObservedProviderEntry::Enter {
                deadline,
                stopped: None,
            }
        }
        ProviderEntry::ReadReplayPlacement => match replay {
            Some(deadline) => ObservedProviderEntry::Enter {
                deadline,
                stopped: None,
            },
            None => ObservedProviderEntry::Refuse,
        },
        ProviderEntry::ChallengeReceiver => ObservedProviderEntry::ChallengeReceiver,
        _ => ObservedProviderEntry::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverRefreshProgress {
    KeepClock,
    ResampleClock,
    Readback,
}

// Rule — Keep the clock when neither refresh ran, resample after attempts without progress, and read back after either advance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_refresh_progress_rule(observed, result)))]
pub fn receiver_refresh_progress(observed: (Option<bool>, Option<bool>)) -> ReceiverRefreshProgress {
    match observed {
        (Some(true), _) | (_, Some(true)) => ReceiverRefreshProgress::Readback,
        (None, None) => ReceiverRefreshProgress::KeepClock,
        _ => ReceiverRefreshProgress::ResampleClock,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperationGrantRenewal<Claim> {
    Renewed(Claim),
    AtDeadline,
    Mismatch,
}

// Rule — Adopt the original renewed claim, keep existing custody at the deadline, and exit on mismatch.
#[cfg_attr(verus_keep_ghost, verus_spec(readback => ensures operation_grant_readback_rule(renewal, readback)))]
pub fn operation_grant_readback<Claim>(
    renewal: OperationGrantRenewal<Claim>,
) -> Option<Option<Claim>> {
    match renewal {
        OperationGrantRenewal::Renewed(claim) => Some(Some(claim)),
        OperationGrantRenewal::AtDeadline => Some(None),
        OperationGrantRenewal::Mismatch => None,
    }
}

// Rule — Use the exact renewed claim, or the incumbent when renewal reaches the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures receiver_initial_renewal_rule(incumbent, renewal, claim)))]
pub fn receiver_initial_renewal<Claim>(
    incumbent: Claim,
    renewal: OperationGrantRenewal<Claim>,
) -> Option<Claim> {
    match operation_grant_readback(renewal) {
        Some(Some(renewed)) => Some(renewed),
        Some(None) => Some(incumbent),
        None => None,
    }
}

// Rule — Build the receiver window from the exact lease bounds and the two saturated clock observations.
#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures receiver_grant_clock_window_rule(lease, server_ms, elapsed_ms, placement_ms, window)))]
pub fn receiver_grant_clock_window(
    lease: &ActiveOpLease,
    server_ms: i64,
    elapsed_ms: u128,
    placement_ms: u128,
) -> ReceiverGrantWindow {
    let lease = lease.observe();
    ReceiverGrantWindow {
        phase: lease.phase,
        lease_until_ms: lease.until_ms,
        deadline_at_ms: lease.deadline_ms,
        server_now_ms: advance_receiver_server_time(server_ms, elapsed_ms),
        placement_remaining_ms: advance_receiver_server_time(0, placement_ms),
    }
}
