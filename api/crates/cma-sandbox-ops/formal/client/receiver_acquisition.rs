use cma_operation_runner::receiver::{CachedReceiver, ReceiverAcknowledgement, ReceiverIdentity, ReceiverQuiescence, WorkerReceiverAuthority};
use cma_runtime_wire::owner_protocol::OWNER_PROTOCOL_VERSION;
use cma_operation_runner::fenced_timeout::{image_recovery::ImageRecoveryFailure, Confirmed, Outcome, PhaseBError, RollbackCause};
use cma_operation_runner::receiver::{receiver_quiescence_frame, receiver_resource_frame, ProviderEntry, ReceiverClaim, ReceiverRollbackPlan};
use cma_sandbox_domain::lease::lease_facts;
use cma_sandbox_domain::{lease::{ActiveOpLease, MajorOpKind, OpExecPhase}, placement::WorkScope};
use cma_sandbox_ops::worker::receiver_acquisition_rules::{
    bound_receiver_witness, receiver_candidate_parent, receiver_candidate_scoped, receiver_grant_in_scope, receiver_operation_admitted,
    reclaimed_receiver, refreshed_grant_readback, stopped_provider_observation, undispatched_create_witness,
    receiver_claim_gate, receiver_provider_window, receiver_rollback_entry, stopped_provider_window,
    provider_dispatch_source, provider_entry_outcome, provider_preparation, provider_unavailable_detail, ObservedProviderEntry, ReceiverClaimGate, ReceiverRollbackEntry,
    RefreshedGrantReadback, OperationGrantRenewal, ReceiverRefreshProgress,
    operation_grant_readback, receiver_grant_clock_window, receiver_initial_renewal, receiver_refresh_progress,
    receiver_operation_support, receiver_qualification_displaced, scoped_execution_counted, due_page_revision_current, scoped_rollback_matches_lease, scoped_claim_action, sweep_handlers_registered, scoped_sweep_page, scoped_sweep_step, scoped_maintenance_step, sealed_retirement_policy_needed, ReceiverOperationAdmission,
    receiver_dispatch, ReceiverDispatchSource,
    scoped_receiver_read, scoped_receiver_readback, ScopedReceiverReadback,
    receiver_authority_live, receiver_authority_window, ReceiverAuthorityObservation, receiver_window_evidence,
    confirmed_receiver_target, receiver_renewed_window, receiver_renewed_deadline,
    pinned_provider_placement, PinnedProviderPlacement, confirmed_receiver_send,
    cached_receiver_slot, cached_receiver_return, receiver_binding_action, receiver_dispatch_witness,
    standalone_execution_allowed, worker_claim_refusal, worker_execution_owner, worker_renewal_result,
};
use vstd::prelude::*;

verus! {
pub fn check_standalone_execution_allowed_rule(renewable_work: bool, test_build: bool) {
    let standalone = standalone_execution_allowed(false, false);
    let fixture = standalone_execution_allowed(true, true);
    let refusal = standalone_execution_allowed(true, false);
    let allowed = standalone_execution_allowed(renewable_work, test_build);
    assert(standalone && fixture && !refusal && (allowed == (!renewable_work || test_build))); // checks standalone_execution_allowed_rule with receiver_acquisition::check_standalone_execution_allowed_rule in receiver_incarnation::standalone_execution_keeps_renewal_and_dispatch_results
}

pub fn check_worker_renewal_result_rule(confirmed: Confirmed<u64>) {
    let applied = worker_renewal_result(Confirmed::Applied(12u64));
    let replayed = worker_renewal_result(Confirmed::Replayed(29u64));
    let stale = worker_renewal_result::<u64>(Confirmed::StaleFence);
    let superseded = worker_renewal_result::<u64>(Confirmed::Superseded);
    let observed = worker_renewal_result(confirmed);
    assert(applied == Ok(12u64) && replayed == Ok(29u64) && stale == Err(Outcome::StaleFence) && superseded == Err(Outcome::Superseded)); // checks worker_renewal_result_rule with receiver_acquisition::check_worker_renewal_result_rule in receiver_incarnation::standalone_execution_keeps_renewal_and_dispatch_results
    assert(confirmed matches Confirmed::Applied(value) ==> observed == Ok(value));
    assert(confirmed matches Confirmed::Replayed(value) ==> observed == Ok(value));
}

pub fn check_worker_claim_refusal_rule(confirmed: Confirmed<()>) {
    let applied = worker_claim_refusal(Confirmed::Applied(()));
    let replay = worker_claim_refusal(Confirmed::Replayed(()));
    let stale = worker_claim_refusal(Confirmed::StaleFence);
    let superseded = worker_claim_refusal(Confirmed::Superseded);
    assert(applied is None && replay is None && stale == Some(Outcome::StaleFence) && superseded == Some(Outcome::Superseded)); // checks worker_claim_refusal_rule with receiver_acquisition::check_worker_claim_refusal_rule in receiver_incarnation::worker_execution_confirms_only_unscoped_claims
    let refusal = worker_claim_refusal(confirmed);
    assert(refusal is Some <==> (confirmed is StaleFence || confirmed is Superseded));
}

pub fn check_worker_execution_owner_rule(lease: &ActiveOpLease, holder: &str) {
    let owner = lease.observe().owner;
    let own = worker_execution_owner(lease, owner);
    assert(own); // checks worker_execution_owner_rule with receiver_acquisition::check_worker_execution_owner_rule in receiver_incarnation::worker_execution_requires_the_exact_lease_holder
    let admitted = worker_execution_owner(lease, holder);
    assert(admitted <==> holder@ == lease_facts(lease).4);
}

pub fn check_sealed_retirement_policy_needed_rule(numbered: usize) {
    let empty = sealed_retirement_policy_needed(0);
    let one = sealed_retirement_policy_needed(1);
    assert(!empty && one); // checks sealed_retirement_policy_needed_rule with receiver_acquisition::check_sealed_retirement_policy_needed_rule in receiver_incarnation::sealed_retirement_runs_only_the_current_page_with_its_policy
    let read = sealed_retirement_policy_needed(numbered);
    assert(read <==> numbered >= 1);
}

pub fn check_scoped_maintenance_step_rule(first: Option<u64>, outcome: Result<usize, u64>) {
    let reported = scoped_maintenance_step(Some(11u64), Ok(7));
    let failed = scoped_maintenance_step(None, Err(13u64));
    let prior = scoped_maintenance_step(Some(11u64), Err(13u64));
    assert(reported == (7, Some(11u64)) && failed == (0, Some(13u64)) && prior == (0, Some(11u64))); // checks scoped_maintenance_step_rule with receiver_acquisition::check_scoped_maintenance_step_rule in receiver_incarnation::scoped_maintenance_keeps_the_first_error_and_effect_order
    let (count, error) = scoped_maintenance_step(first, outcome);
    assert(outcome matches Ok(completed) ==> count == completed);
    assert(first is Some ==> error == first);
}

pub fn check_scoped_sweep_page_rule(index: usize, next: bool) {
    let first = scoped_sweep_page(0, false);
    let last = scoped_sweep_page(3, true);
    let cap = scoped_sweep_page(4, true);
    let end = scoped_sweep_page(1, false);
    assert(first && last && !cap && !end); // checks scoped_sweep_page_rule with receiver_acquisition::check_scoped_sweep_page_rule in receiver_incarnation::scoped_sweep_follows_placement_and_page_stop_order
    let read = scoped_sweep_page(index, next);
    assert(read <==> (index == 0 || (index < 4 && next)));
}

pub fn check_scoped_sweep_step_rule(first: Option<u64>, outcome: Result<bool, u64>) {
    let done = scoped_sweep_step(Some(17u64), Ok(true));
    let skipped = scoped_sweep_step(None::<u64>, Ok(false));
    let failed = scoped_sweep_step(None, Err(41u64));
    let later = scoped_sweep_step(Some(17u64), Err(41u64));
    assert(done == (1, Some(17u64)) && skipped == (0, None) && failed == (0, Some(41u64)) && later == (0, Some(17u64))); // checks scoped_sweep_step_rule with receiver_acquisition::check_scoped_sweep_step_rule in receiver_incarnation::scoped_sweep_follows_placement_and_page_stop_order
    let (count, error) = scoped_sweep_step(first, outcome);
    assert(count == if outcome == Ok(true) { 1usize } else { 0usize });
    assert(first is Some ==> error == first);
}

pub fn check_sweep_handlers_registered_rule(operations: bool, retirements: bool, credentials: bool) {
    let none = sweep_handlers_registered(false, false, false);
    let operation = sweep_handlers_registered(true, false, false);
    let retirement = sweep_handlers_registered(false, true, false);
    let credential = sweep_handlers_registered(false, false, true);
    assert(!none && operation && retirement && credential); // checks sweep_handlers_registered_rule with receiver_acquisition::check_sweep_handlers_registered_rule in receiver_incarnation::sweep_entry_observes_scope_time_and_handlers_in_order
    let registered = sweep_handlers_registered(operations, retirements, credentials);
    assert(registered <==> (operations || retirements || credentials));
}

pub fn check_scoped_claim_action_rule(claim: ReceiverClaim<'_>, sandbox: &str, member: &str, expected: Option<&str>, placed: Option<bool>) {
    let lease = claim.lease.observe();
    let pending = scoped_claim_action(claim, claim.sandbox, lease.owner, None, None);
    let lost = scoped_claim_action(claim, claim.sandbox, lease.owner, None, Some(false));
    let live = scoped_claim_action(claim, claim.sandbox, lease.owner, None, Some(true));
    assert(pending is ObservePlacement && lost is Release && live is Execute); // checks scoped_claim_action_rule with receiver_acquisition::check_scoped_claim_action_rule in receiver_incarnation::scoped_claim_checks_identity_before_placement_and_pin
    let action = scoped_claim_action(claim, sandbox, member, expected, placed);
    assert((claim.sandbox@ != sandbox@ || lease_facts(claim.lease).4 != member@) ==> action is Corrupt);
    assert((claim.sandbox@ == sandbox@ && lease_facts(claim.lease).4 == member@ && placed == Some(true)) ==>
        (action is Execute <==> (expected is None ||
            (expected.unwrap()@ == lease_facts(claim.lease).0 && lease_facts(claim.lease).7 is FencingRollback))));
}

pub fn check_scoped_rollback_matches_lease_rule(expected: &str, lease: &ActiveOpLease) {
    let discovery = scoped_rollback_matches_lease(None, lease);
    let pinned = scoped_rollback_matches_lease(Some(expected), lease);
    assert(discovery && (pinned <==> expected@ == lease_facts(lease).0 && lease_facts(lease).7 is FencingRollback)); // checks scoped_rollback_matches_lease_rule with receiver_acquisition::check_scoped_rollback_matches_lease_rule in receiver_incarnation::scoped_rollback_uses_the_persisted_operation_and_phase
    let actual = lease.observe();
    let same = scoped_rollback_matches_lease(Some(actual.id), lease);
    assert(same <==> lease_facts(lease).7 is FencingRollback);
}

pub fn check_scoped_execution_counted_rule(outcome: Outcome) {
    let published = scoped_execution_counted(Outcome::Published);
    let rolled_back = scoped_execution_counted(Outcome::RolledBack);
    let retry = scoped_execution_counted(Outcome::RetryScheduled);
    let quiescence = scoped_execution_counted(Outcome::AwaitingQuiescence);
    let stale = scoped_execution_counted(Outcome::StaleFence);
    let superseded = scoped_execution_counted(Outcome::Superseded);
    assert(published && rolled_back && retry && quiescence && !stale && !superseded); // checks scoped_execution_counted_rule with receiver_acquisition::check_scoped_execution_counted_rule in receiver_incarnation::scoped_execution_releases_only_lost_or_failed_claims
    let counted = scoped_execution_counted(outcome);
    assert(!counted <==> (outcome is StaleFence || outcome is Superseded));
}

pub fn check_due_page_revision_current_rule(requested: u64, observed: Option<u64>) {
    let same = due_page_revision_current(7, Some(7));
    let missing = due_page_revision_current(7, None);
    let earlier = due_page_revision_current(7, Some(6));
    let later = due_page_revision_current(7, Some(8));
    assert(same && !missing && !earlier && !later); // checks due_page_revision_current_rule with receiver_acquisition::check_due_page_revision_current_rule in receiver_incarnation::due_page_keeps_the_cursor_until_matching_readback
    let current = due_page_revision_current(requested, observed);
    assert(current <==> observed == Some(requested));
}

pub fn check_provider_unavailable_detail_rule(failure: ImageRecoveryFailure) {
    let unverified = provider_unavailable_detail(ImageRecoveryFailure::RetainedRuntimeUnverified);
    let finality = provider_unavailable_detail(ImageRecoveryFailure::ProviderFinalityMissing);
    assert(unverified is None && finality == Some("retained provider evidence could not be qualified")); // checks provider_unavailable_detail_rule with receiver_acquisition::check_provider_unavailable_detail_rule in receiver_incarnation::receiver_entry_keeps_replay_and_fresh_observations_in_order
    let ghost observed = failure;
    let detail = provider_unavailable_detail(failure);
    assert(detail is None <==> observed is RetainedRuntimeUnverified);
    assert(detail == Some("retained provider evidence could not be qualified") <==> observed is ProviderFinalityMissing);
}

pub fn check_provider_dispatch_source_rule(observed: ObservedProviderEntry<u64, u64>) {
    let direct = provider_dispatch_source::<u64, u64, u64>(ObservedProviderEntry::Enter { deadline: 17, stopped: Some(41) });
    let replay = provider_dispatch_source::<u64, u64, u64>(ObservedProviderEntry::Enter { deadline: 29, stopped: None });
    let refused = provider_dispatch_source::<u64, u64, u64>(ObservedProviderEntry::Refuse);
    let challenge = provider_dispatch_source::<u64, u64, u64>(ObservedProviderEntry::ChallengeReceiver);
    assert(direct == Some(Some(ReceiverDispatchSource::Provider { deadline: 17, stopped: Some(41) })) && replay == Some(Some(ReceiverDispatchSource::Provider { deadline: 29, stopped: None })) && refused is None && challenge == Some(None)); // checks provider_dispatch_source_rule with receiver_acquisition::check_provider_dispatch_source_rule in receiver_incarnation::provider_dispatch_polls_only_the_selected_challenge
    let ghost observed_entry = observed;
    let route = provider_dispatch_source::<u64, u64, u64>(observed);
    assert(route is None <==> observed_entry is Refuse);
    assert(route == Some(None) <==> observed_entry is ChallengeReceiver);
    assert(observed_entry matches ObservedProviderEntry::Enter { deadline, stopped } ==>
        route == Some(Some(ReceiverDispatchSource::Provider { deadline, stopped })));
}

pub fn check_receiver_dispatch_witness_rule(remaining: u128, witness: Option<&str>) {
    let spent = receiver_dispatch_witness(0, Some("custody_confirmed"));
    let live = receiver_dispatch_witness(1, Some("custody_confirmed"));
    let silent = receiver_dispatch_witness(1, None);
    assert(spent is None && live == Some(Some("custody_confirmed")) && silent == Some(None)); // checks receiver_dispatch_witness_rule with receiver_acquisition::check_receiver_dispatch_witness_rule in receiver_incarnation::placed_dispatch_checks_expiry_before_witness_and_effect
    let dispatch = receiver_dispatch_witness(remaining, witness);
    assert(dispatch is Some <==> remaining >= 1);
    assert(dispatch matches Some(event) ==> event == witness);
}

pub fn check_receiver_binding_action_rule(pinned: u64, committed: u64, binding: Option<bool>) {
    let unchanged = receiver_binding_action(7, 7, None);
    let older = receiver_binding_action(7, 6, None);
    let newer = receiver_binding_action(7, 8, None);
    let matched = receiver_binding_action(7, 8, Some(true));
    let missing = receiver_binding_action(7, 8, Some(false));
    assert(unchanged is Proceed && older is ReadBinding && newer is ReadBinding && matched is Proceed && missing is Refuse); // checks receiver_binding_action_rule with receiver_acquisition::check_receiver_binding_action_rule in receiver_incarnation::receiver_confirmation_reads_binding_only_after_an_epoch_change
    let action = receiver_binding_action(pinned, committed, binding);
    assert(action is Proceed <==> pinned == committed || binding == Some(true));
    assert(action is ReadBinding <==> pinned != committed && binding is None);
    assert(action is Refuse <==> pinned != committed && binding == Some(false));
}

pub fn check_cached_receiver_slot_rule(
    scope_epoch: u64, parent: &str, candidate: &str, requested: CachedReceiver<'_>,
    cached: CachedReceiver<'_>, remaining: Option<u128>,
) {
    let pending = cached_receiver_slot(requested.epoch, "parent", "parent", CachedReceiver { ..requested }, CachedReceiver { ..requested }, None);
    let at_floor = cached_receiver_slot(requested.epoch, "parent", "parent", CachedReceiver { ..requested }, CachedReceiver { ..requested }, Some(250_000_000));
    let over_floor = cached_receiver_slot(requested.epoch, "parent", "parent", CachedReceiver { ..requested }, CachedReceiver { ..requested }, Some(250_000_001));
    let foreign_parent = cached_receiver_slot(requested.epoch, "parent", "different-parent", CachedReceiver { ..requested }, CachedReceiver { ..requested }, Some(250_000_001));
    assert(pending is ReadClock && at_floor is Refuse && over_floor is Take && foreign_parent is Refuse); // checks cached_receiver_slot_rule with receiver_acquisition::check_cached_receiver_slot_rule in receiver_placement::cached_receiver_rechecks_claim_placement_and_lease
    let ghost exact = parent@ == candidate@ && requested.epoch == scope_epoch
        && (requested.member@, requested.epoch, requested.sandbox@, requested.generation,
            requested.identity.runtime@, requested.identity.boot@, requested.identity.home@)
        == (cached.member@, cached.epoch, cached.sandbox@, cached.generation,
            cached.identity.runtime@, cached.identity.boot@, cached.identity.home@);
    let route = cached_receiver_slot(scope_epoch, parent, candidate, requested, cached, remaining);
    assert(route is ReadClock <==> exact && remaining is None);
    assert(route is Take <==> exact && remaining is Some && remaining.unwrap() > 250_000_000);
    assert(route is Refuse <==> !exact || remaining is Some && remaining.unwrap() <= 250_000_000);
}

pub fn check_cached_receiver_return_rule(confirmed: Confirmed<()>, placed: Option<bool>, remaining: Option<u128>) {
    let applied = cached_receiver_return(Confirmed::Applied(()), None, None);
    let replayed = cached_receiver_return(Confirmed::Replayed(()), Some(true), Some(1));
    let stale = cached_receiver_return(Confirmed::StaleFence, Some(true), Some(1));
    let unplaced = cached_receiver_return(Confirmed::Applied(()), Some(false), Some(1));
    let expired = cached_receiver_return(Confirmed::Applied(()), Some(true), Some(0));
    assert(applied is CheckPlacement && replayed is Return && stale is Refuse && unplaced is Refuse && expired is Refuse); // checks cached_receiver_return_rule with receiver_acquisition::check_cached_receiver_return_rule in receiver_placement::cached_receiver_rechecks_claim_placement_and_lease
    let route = cached_receiver_return(confirmed, placed, remaining);
    let ghost published = confirmed is Applied || confirmed is Replayed;
    assert(route is CheckPlacement <==> published && placed is None);
    assert(route is ReadClock <==> published && placed == Some(true) && remaining is None);
    assert(route is Return <==> published && placed == Some(true) && remaining is Some && remaining.unwrap() > 0);
    assert(route is Refuse <==> !published || placed == Some(false) || (placed == Some(true) && remaining == Some(0)));
}

pub fn check_confirmed_receiver_send_rule(
    pinned: &str, requested: &str, placed: Option<bool>, remaining: Option<u128>,
) {
    let checked = confirmed_receiver_send("runtime", "runtime", None, None);
    let placed_live = confirmed_receiver_send("runtime", "runtime", Some(true), None);
    let dispatch = confirmed_receiver_send("runtime", "runtime", Some(true), Some(1));
    let expired = confirmed_receiver_send("runtime", "runtime", Some(true), Some(0));
    let not_placed = confirmed_receiver_send("runtime", "runtime", Some(false), Some(1));
    let other = confirmed_receiver_send("runtime", "runtime-other", Some(true), Some(1));
    assert(checked is ReadPlacement && placed_live is ReadLease && dispatch is Dispatch && expired is Refuse && not_placed is Refuse && other is Refuse); // checks confirmed_receiver_send_rule with receiver_acquisition::check_confirmed_receiver_send_rule in receiver_incarnation::receiver_send_reads_placement_before_the_lease_clock
    let action = confirmed_receiver_send(pinned, requested, placed, remaining);
    assert(action is ReadPlacement <==> pinned@ == requested@ && placed is None);
    assert(action is ReadLease <==> pinned@ == requested@ && placed == Some(true) && remaining is None);
    assert(action is Dispatch <==> pinned@ == requested@ && placed == Some(true) && remaining is Some && remaining.unwrap() > 0);
    assert(action is Refuse <==> pinned@ != requested@ || placed == Some(false) || (placed == Some(true) && remaining == Some(0)));
}

pub fn check_pinned_provider_placement_rule(
    pinned: ReceiverClaim<'_>, requested: ReceiverClaim<'_>, placement: Option<bool>,
) {
    let pending = pinned_provider_placement(pinned, pinned, None);
    let live = pinned_provider_placement(pinned, pinned, Some(true));
    let lost = pinned_provider_placement(pinned, pinned, Some(false));
    let newer = ReceiverClaim { epoch: 2, ..pinned };
    let earlier = ReceiverClaim { epoch: 1, ..pinned };
    let wrong_epoch = pinned_provider_placement(earlier, newer, Some(true));
    assert(pending is CheckPlacement && live is Accept && lost is Refuse && wrong_epoch is Refuse); // checks pinned_provider_placement_rule with receiver_acquisition::check_pinned_provider_placement_rule in receiver_incarnation::provider_placement_checks_custody_before_the_router

    let decision = pinned_provider_placement(pinned, requested, placement);
    let ghost before = lease_facts(pinned.lease);
    let ghost after = lease_facts(requested.lease);
    let ghost same_custody = (pinned.sandbox@, pinned.generation, pinned.attempt, pinned.epoch,
        receiver_resource_frame(pinned.resource), receiver_quiescence_frame(pinned.target))
        == (requested.sandbox@, requested.generation, requested.attempt, requested.epoch,
            receiver_resource_frame(requested.resource), receiver_quiescence_frame(requested.target))
        && (before.0, before.1, before.2, before.3, before.4, before.6, before.7)
            == (after.0, after.1, after.2, after.3, after.4, after.6, after.7);
    assert(decision is Accept <==> same_custody && placement == Some(true));
    assert(decision is CheckPlacement <==> same_custody && placement is None);
    assert(decision is Refuse <==> !same_custody || placement == Some(false));
}

pub fn check_receiver_grant_clock_window_rule(lease: &ActiveOpLease, sampled: i64, elapsed: u128, remaining: u128) {
    let fixture = receiver_grant_clock_window(lease, 17, 5, 29);
    let saturated = receiver_grant_clock_window(lease, i64::MAX - 1, 9, u128::MAX);
    assert(fixture.server_now_ms == 22 && fixture.placement_remaining_ms == 29 && saturated.server_now_ms == i64::MAX && saturated.placement_remaining_ms == i64::MAX); // checks receiver_grant_clock_window_rule with receiver_acquisition::check_receiver_grant_clock_window_rule in receiver_incarnation::receiver_challenge_window_keeps_lease_and_clock_observations
    let window = receiver_grant_clock_window(lease, sampled, elapsed, remaining);
    let observed = lease.observe();
    assert(window.phase == observed.phase);
    assert(window.lease_until_ms == observed.until_ms && window.deadline_at_ms == observed.deadline_ms);
    assert(sampled <= window.server_now_ms && window.placement_remaining_ms >= 0);
    assert(remaining <= i64::MAX as u128 ==> window.placement_remaining_ms as u128 == remaining);
}

pub fn check_receiver_refresh_progress_rule(observed: (Option<bool>, Option<bool>)) {
    let skipped = receiver_refresh_progress((None, None));
    let attempted = receiver_refresh_progress((None, Some(false)));
    let first_advance = receiver_refresh_progress((Some(true), Some(false)));
    let second_advance = receiver_refresh_progress((Some(false), Some(true)));
    assert(skipped is KeepClock && attempted is ResampleClock && first_advance is Readback && second_advance is Readback); // checks receiver_refresh_progress_rule with receiver_acquisition::check_receiver_refresh_progress_rule in receiver_placement::receiver_refresh_keeps_effect_order_and_readback
    let result = receiver_refresh_progress(observed);
    assert(result is KeepClock <==> observed.0 == None && observed.1 == None);
    assert(observed.0 == Some(true) ==> result is Readback);
    assert(observed.1 == Some(true) ==> result is Readback);
    assert(result is ResampleClock <==>
        !(observed.0 == None && observed.1 == None) &&
        observed.0 != Some(true) && observed.1 != Some(true));
}

pub fn check_operation_grant_readback_rule(renewal: OperationGrantRenewal<u64>) {
    let renewed = operation_grant_readback(OperationGrantRenewal::Renewed(37u64));
    let at_deadline = operation_grant_readback::<u64>(OperationGrantRenewal::AtDeadline);
    let mismatch = operation_grant_readback::<u64>(OperationGrantRenewal::Mismatch);
    assert(renewed == Some(Some(37u64)) && at_deadline == Some(None) && mismatch is None); // checks operation_grant_readback_rule with receiver_acquisition::check_operation_grant_readback_rule in receiver_placement::receiver_refresh_keeps_effect_order_and_readback
    let ghost input = renewal;
    let result = operation_grant_readback(renewal);
    assert(input matches OperationGrantRenewal::Renewed(current) ==> result == Some(Some(current)));
    assert(result is None <==> input is Mismatch);
}

pub fn check_receiver_initial_renewal_rule(incumbent: u64, renewal: OperationGrantRenewal<u64>) {
    let at_deadline = receiver_initial_renewal(17u64, OperationGrantRenewal::AtDeadline);
    let renewed = receiver_initial_renewal(17u64, OperationGrantRenewal::Renewed(31u64));
    let mismatched = receiver_initial_renewal(17u64, OperationGrantRenewal::Mismatch);
    assert(at_deadline == Some(17u64) && renewed == Some(31u64) && mismatched is None); // checks receiver_initial_renewal_rule with receiver_acquisition::check_receiver_initial_renewal_rule in receiver_placement::worker_lease_execution_keeps_the_selected_claim_and_clock
    let ghost input = renewal;
    let claim = receiver_initial_renewal(incumbent, renewal);
    assert(input is AtDeadline ==> claim == Some(incumbent));
    assert(input matches OperationGrantRenewal::Renewed(written) ==> claim == Some(written));
    assert(claim is None <==> input is Mismatch);
}

pub fn check_receiver_candidate_parent_rule(candidate: &str, parent: &str) {
    let actual = receiver_candidate_parent(candidate, parent);
    let exact = receiver_candidate_parent("a", "a");
    let foreign = receiver_candidate_parent("a", "b");
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign); // checks receiver_candidate_parent_rule with receiver_acquisition::check_receiver_candidate_parent_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual == (candidate@ == parent@));
}

pub fn check_receiver_candidate_scoped_rule(
    scope: &WorkScope<'_>, candidate: &str, parent: &str, revision: u64, recorded: u16, canonical: u16,
) {
    let actual = receiver_candidate_scoped(scope, candidate, parent, revision, recorded, canonical);
    let buckets = [7u16];
    let fixture = WorkScope { member_instance_id: "member", protocol: 1, buckets: &buckets, placement_revision: 3 };
    let exact = receiver_candidate_scoped(&fixture, "a", "a", 3, 7, 7);
    let foreign_parent = receiver_candidate_scoped(&fixture, "b", "a", 3, 7, 7);
    let stale_revision = receiver_candidate_scoped(&fixture, "a", "a", 2, 7, 7);
    let foreign_shard = receiver_candidate_scoped(&fixture, "a", "a", 3, 7, 8);
    let absent_bucket = receiver_candidate_scoped(&fixture, "a", "a", 3, 8, 8);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign_parent && !stale_revision && !foreign_shard && !absent_bucket); // checks receiver_candidate_scoped_rule with receiver_acquisition::check_receiver_candidate_scoped_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual ==> candidate@ == parent@ && revision == scope.placement_revision && recorded == canonical);
    assert(scope.buckets@.len() == 0 ==> !actual);
}

pub fn check_receiver_operation_admitted_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind) {
    let actual = receiver_operation_admitted(expected, durable, kind);
    let exact = receiver_operation_admitted(Some("a"), "a", MajorOpKind::ReviveSandbox);
    let foreign = receiver_operation_admitted(Some("b"), "a", MajorOpKind::ReviveSandbox);
    let discovered = receiver_operation_admitted(None, "a", MajorOpKind::PauseSandbox);
    let retirement = receiver_operation_admitted(None, "a", MajorOpKind::RetireSandbox);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact && !foreign && discovered && !retirement); // checks receiver_operation_admitted_rule with receiver_acquisition::check_receiver_operation_admitted_rule in receiver_placement::receiver_acquisition_checks_the_parent_and_durable_operation
    assert(actual == (match expected { Some(pinned) => pinned@ == durable@, None => true }
        && !(kind is RetireSandbox)));
}

pub fn check_receiver_operation_support_rule(expected: Option<&str>, durable: &str, kind: MajorOpKind, supported: Option<bool>) {
    let route = receiver_operation_support(expected, durable, kind, supported);
    let exact = receiver_operation_support(Some("a"), "a", MajorOpKind::PauseSandbox, Some(true));
    let foreign = receiver_operation_support(Some("b"), "a", MajorOpKind::PauseSandbox, Some(true));
    let unavailable = receiver_operation_support(None, "a", MajorOpKind::PauseSandbox, Some(false));
    let to_check = receiver_operation_support(None, "a", MajorOpKind::PauseSandbox, None);
    let retirement = receiver_operation_support(None, "a", MajorOpKind::RetireSandbox, Some(true));
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(exact is Proceed && foreign is Refuse && unavailable is Refuse && to_check is CheckSupport && retirement is Refuse && (route is Proceed ==> supported == Some(true) && !(kind is RetireSandbox) && (expected is None || expected.unwrap()@ == durable@))); // checks receiver_operation_support_rule with receiver_acquisition::check_receiver_operation_support_rule in receiver_placement::receiver_admission_observes_only_an_eligible_provider
}

pub fn check_receiver_qualification_displaced_rule(qualified: &Result<Option<u64>, u64>) {
    let claimed = receiver_qualification_displaced::<u64,u64>(&Ok(Some(17u64)));
    let absent = receiver_qualification_displaced::<u64,u64>(&Ok(None));
    let failure = receiver_qualification_displaced::<u64,u64>(&Err(31u64));
    let displaced = receiver_qualification_displaced(qualified);
    assert(!claimed && absent && failure && (!displaced <==> (*qualified matches Ok(Some(_))))); // checks receiver_qualification_displaced_rule with receiver_acquisition::check_receiver_qualification_displaced_rule in receiver_placement::receiver_admission_observes_only_an_eligible_provider
}

pub fn check_reclaimed_receiver_rule(confirmation: Confirmed<u64>) {
    let actual = reclaimed_receiver(confirmation);
    let applied = reclaimed_receiver(Confirmed::Applied(17u64));
    let replayed = reclaimed_receiver(Confirmed::Replayed(23u64));
    let stale = reclaimed_receiver::<u64>(Confirmed::StaleFence);
    let superseded = reclaimed_receiver::<u64>(Confirmed::Superseded);
    assert(applied == Some(17u64) && replayed == Some(23u64) && stale is None && superseded is None); // checks reclaimed_receiver_rule with receiver_acquisition::check_reclaimed_receiver_rule in receiver_placement::receiver_reclaim_reads_and_writes_only_the_selected_route
    assert(match confirmation {
        Confirmed::Applied(written) | Confirmed::Replayed(written) => actual == Some(written),
        Confirmed::StaleFence | Confirmed::Superseded => actual is None,
    });
}

pub fn check_stopped_provider_observation_rule(observed: Result<Option<u64>, PhaseBError<u64, u64>>) {
    let absent = stopped_provider_observation::<u64, u64, u64>(Ok(None));
    let present = stopped_provider_observation::<u64, u64, u64>(Ok(Some(37u64)));
    let lost = stopped_provider_observation::<u64, u64, u64>(Err(PhaseBError::CustodyLost));
    assert(absent == Ok(Some(None)) && present == Ok(Some(Some(37u64))) && lost == Ok(None)); // checks stopped_provider_observation_rule with receiver_acquisition::check_stopped_provider_observation_rule in receiver_placement::receiver_provider_qualification_keeps_raw_results_and_witnesses
    let ghost original = observed;
    let result = stopped_provider_observation(observed);
    assert(result == match original {
        Ok(proof) => Ok(Some(proof)),
        Err(PhaseBError::RetainedRuntimeUnverified) => Err(ImageRecoveryFailure::RetainedRuntimeUnverified),
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => Err(ImageRecoveryFailure::ProviderFinalityMissing),
        Err(PhaseBError::CustodyLost | PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. }) => Ok(None),
    });
}

pub fn check_bound_receiver_witness_rule(kind: MajorOpKind, phase: OpExecPhase) {
    let actual = bound_receiver_witness(kind, phase);
    let pause = bound_receiver_witness(MajorOpKind::PauseSandbox, OpExecPhase::Executing);
    let rollback = bound_receiver_witness(MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback);
    let revive = bound_receiver_witness(MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
    assert(pause is Some && pause.unwrap()@ == "custody_confirmed"@ && rollback is None && revive is None); // checks bound_receiver_witness_rule with receiver_acquisition::check_bound_receiver_witness_rule in receiver_placement::receiver_provider_qualification_keeps_raw_results_and_witnesses
    assert((actual is Some) == (kind is PauseSandbox && phase is Executing));
    assert(actual is Some ==> actual.unwrap()@ == "custody_confirmed"@);
}

pub fn check_undispatched_create_witness_rule(phase: OpExecPhase) {
    let actual = undispatched_create_witness(phase);
    let executing = undispatched_create_witness(OpExecPhase::Executing);
    let rollback = undispatched_create_witness(OpExecPhase::FencingRollback);
    assert(executing is Some && executing.unwrap()@ == "undispatched_create_confirmed"@ && rollback is None); // checks undispatched_create_witness_rule with receiver_acquisition::check_undispatched_create_witness_rule in receiver_placement::receiver_provider_qualification_keeps_raw_results_and_witnesses
    assert((actual is Some) == (phase is Executing));
    assert(actual is Some ==> actual.unwrap()@ == "undispatched_create_confirmed"@);
}

pub fn check_confirmed_receiver_target_rule(
    sandbox: &str, generation: u64, requested: ReceiverIdentity<'_>,
    observed: WorkerReceiverAuthority<'_>, placement: Option<bool>,
) {
    let same = ReceiverIdentity { runtime: observed.handle, boot: observed.token.boot, home: observed.token.home };
    let ready = confirmed_receiver_target(observed.token.sandbox, observed.token.generation, same, observed, None);
    let accepted = confirmed_receiver_target(observed.token.sandbox, observed.token.generation, same, observed, Some(true));
    let lost = confirmed_receiver_target(observed.token.sandbox, observed.token.generation, same, observed, Some(false));
    let route = confirmed_receiver_target(sandbox, generation, requested, observed, placement);
    assert(ready is CheckPlacement && accepted is Accept && lost is Refuse && (observed.handle@ != requested.runtime@ || observed.token.sandbox@ != sandbox@ || observed.token.generation != generation || observed.token.boot@ != requested.boot@ || observed.token.home@ != requested.home@ ==> route is Refuse)); // checks confirmed_receiver_target_rule with receiver_acquisition::check_confirmed_receiver_target_rule in receiver_incarnation::confirmed_receiver_requires_the_exact_target_before_placement
}

pub fn check_receiver_renewed_window_rule(
    placed: bool, pinned: ReceiverAcknowledgement<'_>, renewed: ReceiverAcknowledgement<'_>, deadline: u64,
) {
    let live = receiver_renewed_window(placed, pinned, renewed, deadline);
    assert((live is Some ==> placed) && (live is Some ==> receiver_renewed_deadline(&live.unwrap()) == deadline)); // checks receiver_renewed_window_rule with receiver_acquisition::check_receiver_renewed_window_rule in receiver_incarnation::renewed_receiver_reads_the_two_live_windows_in_order
}

pub fn check_receiver_authority_window_rule(
    claim: ReceiverClaim<'_>, observed: WorkerReceiverAuthority<'_>,
) {
    let undispatched = receiver_authority_window(claim, ReceiverAuthorityObservation::UndispatchedCreate);
    let kind = claim.lease.observe().kind;
    let ghost eligible = kind is ProvisionSandbox && (claim.target matches ReceiverQuiescence::Allocation { claim: None, controller: None, .. });
    let malformed = WorkerReceiverAuthority {
        token: cma_runtime_wire::owner_protocol::SandboxOwnerToken {
            protocol: 0,
            member: observed.token.member,
            epoch: observed.token.epoch,
            sandbox: observed.token.sandbox,
            generation: observed.token.generation,
            boot: observed.token.boot,
            home: observed.token.home,
        },
        handle: observed.handle,
    };
    let refused = receiver_authority_window(claim, ReceiverAuthorityObservation::Bound(malformed));
    let bound = receiver_authority_window(claim, ReceiverAuthorityObservation::Bound(observed));
    assert((undispatched is Some <==> eligible) && (undispatched is Some ==> receiver_window_evidence(&undispatched.unwrap()) == (claim, None)) && refused is None && (bound is Some ==> receiver_window_evidence(&bound.unwrap()) == (claim, Some(observed))) && (observed.token.protocol != OWNER_PROTOCOL_VERSION ==> bound is None) && (observed.token.epoch != claim.epoch || observed.token.sandbox@ != claim.sandbox@ ==> bound is None)); // checks receiver_authority_window_rule with receiver_acquisition::check_receiver_authority_window_rule in receiver_incarnation::receiver_authority_requires_the_owner_window_and_exact_target
}

pub fn check_receiver_authority_live_rule(claim: ReceiverClaim<'_>, observed: WorkerReceiverAuthority<'_>, remaining: u128) {
    let cold = ReceiverClaim {
        sandbox: claim.sandbox,
        resource: claim.resource,
        target: ReceiverQuiescence::Allocation { id: "allocation", claim: None, controller: None },
        lease: claim.lease,
        epoch: claim.epoch,
        generation: claim.generation,
        attempt: claim.attempt,
    };
    let window = receiver_authority_window(cold, ReceiverAuthorityObservation::UndispatchedCreate);
    let expired_window = receiver_authority_window(cold, ReceiverAuthorityObservation::UndispatchedCreate);
    if let (Some(window), Some(expired_window)) = (window, expired_window) {
        let live = receiver_authority_live(window, 1);
        let expired = receiver_authority_live(expired_window, 0);
        assert(live && !expired); // checks receiver_authority_live_rule with receiver_acquisition::check_receiver_authority_live_rule in receiver_incarnation::receiver_authority_requires_the_owner_window_and_exact_target
    }

    if let Some(window) = receiver_authority_window(claim, ReceiverAuthorityObservation::Bound(observed)) {
        let actual = receiver_authority_live(window, remaining);
        let kind = claim.lease.observe().kind;
        assert(actual ==> remaining > 0);
        assert(kind is PauseSandbox && actual ==> (claim.target matches ReceiverQuiescence::RetainedRuntime(identity)
            && observed.handle@ == identity.runtime@ && observed.token.boot@ == identity.boot@
            && observed.token.home@ == identity.home@ && observed.token.generation == claim.generation));
    }
}

pub fn check_receiver_dispatch_rule(
    source: ReceiverDispatchSource<u64, u64, u64>, kind: MajorOpKind, phase: OpExecPhase,
) {
    let provider = receiver_dispatch::<u64, u64, u64>(ReceiverDispatchSource::Provider { deadline: 17, stopped: Some(23) }, kind, phase);
    let bound = receiver_dispatch::<u64, u64, u64>(ReceiverDispatchSource::Bound { deadline: 37, receiver: 43 }, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
    let rollback = receiver_dispatch::<u64, u64, u64>(ReceiverDispatchSource::Bound { deadline: 53, receiver: 59 }, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback);
    let create = receiver_dispatch::<u64, u64, u64>(ReceiverDispatchSource::UndispatchedCreate { deadline: 61 }, MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
    assert(provider.deadline == 17 && provider.stopped == Some(23u64) && provider.receiver is None && provider.witness is None && bound.deadline == 37 && bound.receiver == Some(43u64) && bound.witness.unwrap()@ == "custody_confirmed"@ && rollback.witness is None && create.deadline == 61 && create.receiver is None && create.witness.unwrap()@ == "undispatched_create_confirmed"@); // checks receiver_dispatch_rule with receiver_acquisition::check_receiver_dispatch_rule in receiver_placement::dispatch_selection_carries_only_the_selected_evidence
    let ghost input = source;
    let dispatch = receiver_dispatch(source, kind, phase);
    assert(dispatch.receiver is Some <==> input is Bound);
    assert(dispatch.stopped is Some ==> (input matches ReceiverDispatchSource::Provider { stopped: Some(_), .. }));
}

pub fn check_receiver_grant_in_scope_rule(scope: &WorkScope<'_>, admitted: u64, candidate: u64, recorded: u16, canonical: u16) {
    let result = receiver_grant_in_scope(scope, admitted, candidate, recorded, canonical);
    let buckets = [7u16];
    let fixture = WorkScope { member_instance_id: "member", protocol: 1, buckets: &buckets, placement_revision: 3 };
    let exact = receiver_grant_in_scope(&fixture, 3, 3, 7, 7);
    let other_admission = receiver_grant_in_scope(&fixture, 2, 3, 7, 7);
    let other_candidate = receiver_grant_in_scope(&fixture, 3, 2, 7, 7);
    let foreign_shard = receiver_grant_in_scope(&fixture, 3, 3, 8, 7);
    let absent_bucket = receiver_grant_in_scope(&fixture, 3, 3, 8, 8);
    assert(exact && !other_admission && !other_candidate && !foreign_shard && !absent_bucket); // checks receiver_grant_in_scope_rule with receiver_acquisition::check_receiver_grant_in_scope_rule in receiver_placement::receiver_grant_keeps_the_admitted_revision_and_canonical_shard
    assert(result ==> admitted == scope.placement_revision && candidate == scope.placement_revision && recorded == canonical);
    assert(scope.buckets@.len() == 0 ==> !result);
    assert(scope.buckets@.len() == 1 ==> (result <==> admitted == scope.placement_revision && candidate == scope.placement_revision && recorded == canonical && scope.buckets@[0] == recorded));
}

pub fn check_scoped_receiver_read_rule(parent: &str, member: &str, claim: ReceiverClaim<'_>, placed: bool) {
    let sampled = claim.lease.observe();
    let accepted = scoped_receiver_read(parent, member, claim, placed);
    let live = scoped_receiver_read(claim.sandbox, sampled.owner, claim, true);
    let displaced = scoped_receiver_read(claim.sandbox, sampled.owner, claim, false);
    assert(live && !displaced && (accepted <==> placed && parent@ == claim.sandbox@ && member@ == sampled.owner@)); // checks scoped_receiver_read_rule with receiver_acquisition::check_scoped_receiver_read_rule in receiver_incarnation::scoped_receiver_readback_rechecks_only_renewed_custody
}

pub fn check_scoped_receiver_readback_rule(observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>, placement: Option<bool>) {
    let reread = scoped_receiver_readback(expected, expected, None);
    let admitted = scoped_receiver_readback(expected, expected, Some(true));
    let lost = scoped_receiver_readback(expected, expected, Some(false));
    let route = scoped_receiver_readback(observed, expected, placement);
    assert(reread is CheckPlacement && admitted is Adopt && lost is Refuse && (observed.epoch != expected.epoch ==> route is Refuse) && (route is Adopt ==> placement == Some(true))); // checks scoped_receiver_readback_rule with receiver_acquisition::check_scoped_receiver_readback_rule in receiver_incarnation::scoped_receiver_readback_rechecks_only_renewed_custody
    assert(route is CheckPlacement ==> placement is None);
}

pub fn check_refreshed_grant_readback_rule(exact: ReceiverClaim<'_>, observed: ReceiverClaim<'_>, held: bool) {
    let adopted = refreshed_grant_readback(exact, exact, true);
    let confirm = refreshed_grant_readback(exact, exact, false);
    let wrong_epoch = ReceiverClaim { epoch: if exact.epoch == 0 { 1 } else { 0 }, ..exact };
    let wrong = refreshed_grant_readback(wrong_epoch, exact, true);
    assert(adopted is Adopt && confirm is ConfirmOnly && wrong is Refuse); // checks refreshed_grant_readback_rule with receiver_acquisition::check_refreshed_grant_readback_rule in receiver_incarnation::refreshed_grant_readback_keeps_custody_and_clock_order

    let result = refreshed_grant_readback(observed, exact, held);
    assert(result is Adopt ==> held && observed.epoch == exact.epoch && observed.attempt == exact.attempt);
    assert(result is ConfirmOnly ==> !held && observed.epoch == exact.epoch && observed.attempt == exact.attempt);
    assert(observed.sandbox@ != exact.sandbox@ || observed.generation != exact.generation ==> result is Refuse);
}

pub fn check_receiver_claim_gate_rule(confirmation: Confirmed<()>, placement: Option<bool>) {
    let pending = receiver_claim_gate(Confirmed::Applied(()), None);
    let blocked = receiver_claim_gate(Confirmed::Replayed(()), Some(false));
    let live = receiver_claim_gate(Confirmed::Replayed(()), Some(true));
    let stale = receiver_claim_gate(Confirmed::StaleFence, Some(true));
    let superseded = receiver_claim_gate(Confirmed::Superseded, None);
    assert(pending is ObservePlacement && blocked is Refuse && live is Proceed && stale is Refuse && superseded is Refuse); // checks receiver_claim_gate_rule with receiver_acquisition::check_receiver_claim_gate_rule in receiver_placement::receiver_confirmation_checks_placement_after_a_committed_claim

    let result = receiver_claim_gate(confirmation, placement);
    assert(result is Proceed ==> placement == Some(true));
    assert(result is ObservePlacement ==> placement is None);
    assert(confirmation is StaleFence || confirmation is Superseded ==> result is Refuse);
}

pub fn check_receiver_rollback_entry_rule(plan: ReceiverRollbackPlan, fence: Confirmed<RollbackCause>) {
    let deadline = receiver_rollback_entry(ReceiverRollbackPlan::FenceDeadline, Confirmed::Applied(RollbackCause::Deadline));
    let stopped = receiver_rollback_entry(ReceiverRollbackPlan::FenceDeadline, Confirmed::Superseded);
    let accepted = receiver_rollback_entry(ReceiverRollbackPlan::CheckPredecessorIssuance, Confirmed::StaleFence);
    let issuance = receiver_rollback_entry(ReceiverRollbackPlan::CheckPredecessorIssuance, Confirmed::Replayed(RollbackCause::CreateCredentialExpiry));
    assert((deadline matches ReceiverRollbackEntry::Reread { discard_clock: true }) && stopped is Refuse && accepted is Continue && (issuance matches ReceiverRollbackEntry::Reread { discard_clock: false })); // checks receiver_rollback_entry_rule with receiver_acquisition::check_receiver_rollback_entry_rule in receiver_placement::receiver_rollback_uses_the_selected_fence_and_reread
    let ghost initial = plan;
    let actual = receiver_rollback_entry(plan, fence);
    assert(actual is Reread ==> (fence is Applied || fence is Replayed));
    assert(actual matches ReceiverRollbackEntry::Reread { discard_clock } ==> (discard_clock <==> initial is FenceDeadline));
}

pub fn check_provider_preparation_rule(kind: MajorOpKind, replayed: bool) {
    let actual = provider_preparation(kind, replayed);
    let replay = provider_preparation(MajorOpKind::ReviveSandbox, true);
    let revive = provider_preparation(MajorOpKind::ReviveSandbox, false);
    let update = provider_preparation(MajorOpKind::UpdateSandboxImage, false);
    let pause = provider_preparation(MajorOpKind::PauseSandbox, false);
    assert(replay is Replay && revive is ReadAdmissionAndClock && update is ReadAdmissionAndClock && pause is ReadAdmission && (actual is Replay <==> replayed) && (actual is ReadAdmission <==> !replayed && !(kind is ReviveSandbox) && !(kind is UpdateSandboxImage))); // checks provider_preparation_rule with receiver_acquisition::check_provider_preparation_rule in receiver_incarnation::receiver_preparation_preserves_replay_and_fresh_read_order
}

pub fn check_receiver_provider_window_rule(placed: bool, remaining_ns: u128) {
    let live = receiver_provider_window(true, 1);
    let expired = receiver_provider_window(true, 0);
    let foreign = receiver_provider_window(false, 1);
    assert(live && !expired && !foreign); // checks receiver_provider_window_rule with receiver_acquisition::check_receiver_provider_window_rule in receiver_placement::provider_window_requires_placement_and_a_live_exact_deadline
    let actual = receiver_provider_window(placed, remaining_ns);
    assert(actual == (placed && remaining_ns >= 1));
}

pub fn check_stopped_provider_window_rule(deadline: Option<u64>, unpublished: bool) {
    let published = stopped_provider_window(Some(17u64), false);
    let skipped = stopped_provider_window(Some(17u64), true);
    let absent = stopped_provider_window::<u64>(None, false);
    assert(published == Some(17u64) && skipped is None && absent is None); // checks stopped_provider_window_rule with receiver_acquisition::check_stopped_provider_window_rule in receiver_placement::provider_window_requires_placement_and_a_live_exact_deadline
    let actual = stopped_provider_window(deadline, unpublished);
    assert(actual is Some ==> actual == deadline);
    assert(unpublished ==> actual is None);
}

pub fn check_provider_entry_outcome_rule(entry: ProviderEntry<u64, u64>, remaining: u128, replay: Option<u64>) {
    let stopped = provider_entry_outcome(ProviderEntry::CheckStopped(17u64, 23u64), 1, Some(89u64));
    let expired = provider_entry_outcome(ProviderEntry::CheckStopped(17u64, 23u64), 0, Some(89u64));
    let placed = provider_entry_outcome::<u64, u64>(ProviderEntry::ReadReplayPlacement, 0, Some(89u64));
    let refused = provider_entry_outcome::<u64, u64>(ProviderEntry::Refuse, 1, Some(89u64));
    assert((stopped matches ObservedProviderEntry::Enter {deadline: 17u64, stopped: Some(23u64)}) && expired is Refuse && (placed matches ObservedProviderEntry::Enter {deadline: 89u64, stopped: None}) && refused is Refuse); // checks provider_entry_outcome_rule with receiver_acquisition::check_provider_entry_outcome_rule in receiver_placement::provider_entry_reads_only_its_selected_deadline
    let ghost input = entry;
    let observed = provider_entry_outcome(entry, remaining, replay);
    assert(observed is ChallengeReceiver <==> input is ChallengeReceiver);
    assert(match input {
        ProviderEntry::CheckStopped(deadline, proof) => match observed {
            ObservedProviderEntry::Enter { deadline: chosen, stopped } =>
                remaining > 0 && chosen == deadline && stopped == Some(proof),
            _ => true,
        },
        _ => true,
    });
}
}
