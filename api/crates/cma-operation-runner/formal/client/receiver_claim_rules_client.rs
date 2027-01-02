use cma_operation_runner::fenced_timeout::{Confirmed, PhaseBError};
use cma_operation_runner::receiver::TakeoverTarget;
use cma_operation_runner::receiver_claim_rules::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    placement::{observed_scope_result, WorkScope},
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

fn placed_candidate(scope: &WorkScope<'_>, id: &str, sandbox: &str, revision: u64, shard: u16, canonical: u16) {
    let admitted = candidate_admitted(scope, id, sandbox, revision, shard, canonical);
    assert(id@ == sandbox@ && !observed_scope_result(scope, revision, shard, canonical, false) ==> admitted); // checks candidate_admitted_result with receiver_claim_rules::placed_candidate in receiver_claim_rules::a_worker_reads_and_claims_only_an_admitted_candidate
    assert(id@ != sandbox@ ==> !admitted);
    assert(!observed_scope_result(scope, revision, shard, canonical, true) ==> !admitted);
}

fn claimable_incumbent(kind: MajorOpKind) {
    let any = incumbent_claimable(None, "first", MajorOpKind::PauseSandbox, true);
    assert(any); // checks incumbent_claimable_result with receiver_claim_rules::claimable_incumbent in receiver_claim_rules::a_worker_reads_and_claims_only_an_admitted_candidate
    let retired = incumbent_claimable(None, "first", MajorOpKind::RetireSandbox, true);
    assert(!retired);
    let unsupported = incumbent_claimable(Some("first"), "first", kind, false);
    assert(!unsupported);
    let other = incumbent_claimable(Some("first"), "second", kind, true);
    proof { reveal_strlit("first"); reveal_strlit("second"); assert("first"@.len() != "second"@.len()); }
    assert(!other);
}

fn confirmed_claim(value: u64) {
    let applied = confirmed_value(Confirmed::Applied(value));
    assert(applied == Some(value)); // checks confirmed_value_result with receiver_claim_rules::confirmed_claim in receiver_claim_rules::only_confirmed_writes_and_renewals_keep_a_claim
    let replayed = confirmed_value(Confirmed::Replayed(value));
    assert(replayed == Some(value));
    let stale = confirmed_value(Confirmed::<u64>::StaleFence);
    let superseded = confirmed_value(Confirmed::<u64>::Superseded);
    assert(stale is None && superseded is None);
}

fn claim_after_renewal(updated: u64, incumbent: u64) {
    let renewed = renewed_claim(LeaseRenewal::Renewed(updated), incumbent);
    assert(renewed is Some && renewed->Some_0.claim == updated && renewed->Some_0.renewed); // checks renewed_claim_result with receiver_claim_rules::claim_after_renewal in receiver_claim_rules::only_confirmed_writes_and_renewals_keep_a_claim
    let kept = renewed_claim(LeaseRenewal::AtDeadline, incumbent);
    assert(kept is Some && kept->Some_0.claim == incumbent && !kept->Some_0.renewed);
    let lost = renewed_claim(LeaseRenewal::Mismatch, incumbent);
    assert(lost is None);
}

fn source_evidence(evidence: u64, delay: u64) {
    let observed = stopped_source::<u64, u64, u64>(Ok(evidence));
    assert(observed == StoppedSource::Observed(evidence));
    let lost = stopped_source::<u64, u64, u64>(Err(PhaseBError::CustodyLost));
    let later = stopped_source::<u64, u64, u64>(Err(PhaseBError::RetryAfter(delay)));
    let native = stopped_source::<u64, u64, u64>(Err(PhaseBError::RetryNativeHomeAt { ready_at: delay, class: None }));
    assert(lost is Yield && later is Yield && native is Yield);
    let unverified = stopped_source::<u64, u64, u64>(Err(PhaseBError::RetainedRuntimeUnverified));
    assert(unverified is RuntimeUnverified); // checks stopped_source_result with receiver_claim_rules::source_evidence in receiver_claim_rules::the_provider_entry_reads_only_its_own_evidence
    let fatal = stopped_source::<u64, u64, u64>(Err(PhaseBError::Fatal));
    let expired = stopped_source::<u64, u64, u64>(Err(PhaseBError::CreateCredentialExpiry));
    assert(fatal is Unqualified && expired is Unqualified);
}

fn unpublished_target() {
    let fresh = unpublished_target_read(false);
    assert(fresh); // checks unpublished_target_read_result with receiver_claim_rules::unpublished_target in receiver_claim_rules::the_provider_entry_reads_only_its_own_evidence
    let replayed = unpublished_target_read(true);
    assert(!replayed);
}

fn source_window(until: u64) {
    let published = stopped_source_window(Some(until), false);
    assert(published == Some(until)); // checks stopped_source_window_result with receiver_claim_rules::source_window in receiver_claim_rules::the_provider_entry_reads_only_its_own_evidence
    let unpublished = stopped_source_window(Some(until), true);
    let absent = stopped_source_window(None::<u64>, false);
    assert(unpublished is None && absent is None);
}

fn current_placement(scope: &WorkScope<'_>, scanned: u64, revision: u64, shard: u16, canonical: u16) {
    let placed = candidate_still_placed(Some(scope), scanned, revision, shard, canonical);
    assert(scope.placement_revision == scanned && !observed_scope_result(scope, revision, shard, canonical, false) ==> placed); // checks candidate_still_placed_result with receiver_claim_rules::current_placement in receiver_claim_rules::a_challenge_needs_the_scanned_placement
    assert(scope.placement_revision != scanned ==> !placed);
    let absent = candidate_still_placed(None, scanned, revision, shard, canonical);
    assert(!absent);
}

fn operation_reread() {
    let renewed = claim_reread(true, 0);
    assert(renewed); // checks claim_reread_result with receiver_claim_rules::operation_reread in receiver_claim_rules::a_challenge_needs_the_scanned_placement
    let extended = claim_reread(false, 1);
    let unchanged = claim_reread(false, 0);
    assert(extended && !unchanged);
}

fn witness_of_entry(kind: MajorOpKind) {
    let pause = entry_witness(MajorOpKind::PauseSandbox, OpExecPhase::Executing, true);
    assert(pause is Some && pause->Some_0@ == "custody_confirmed"@); // checks entry_witness_result with receiver_claim_rules::witness_of_entry in receiver_claim_rules::the_entry_witness_names_the_confirmed_custody
    let undispatched = entry_witness(kind, OpExecPhase::Executing, false);
    assert(undispatched is Some && undispatched->Some_0@ == "undispatched_create_confirmed"@);
    let revive = entry_witness(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, true);
    let rollback = entry_witness(kind, OpExecPhase::FencingRollback, false);
    assert(revive is None && rollback is None);
}

fn reason_of_placement_end() {
    let withdrawn = placement_end(None);
    assert(withdrawn@ == "placement expired or withdrawn"@); // checks placement_end_result with receiver_claim_rules::reason_of_placement_end in receiver_claim_rules::the_end_of_a_placement_names_its_reason
    let moved = placement_end(Some(false));
    assert(moved@ == "shard left the lease member"@);
    let passed = placement_end(Some(true));
    assert(passed@ == "placement deadline passed or its watch closed"@);
}

fn permit_of_transition(permit: u64) {
    let suspend = replayed_permit(Some((ReplayedTransition::Suspend, permit)), ReplayedTransition::Suspend);
    assert(suspend == Some(permit)); // checks replayed_permit_result with receiver_claim_rules::permit_of_transition in receiver_claim_rules::a_launch_permit_is_replayed_only_for_its_transition
    let other = replayed_permit(Some((ReplayedTransition::Suspend, permit)), ReplayedTransition::Resume);
    let absent = replayed_permit(None::<(ReplayedTransition, u64)>, ReplayedTransition::Resume);
    assert(other is None && absent is None);
}

fn custody_entry(owner: &str, member: &str) {
    let held = operation_custody_entry(true, 1, member, member);
    assert(held); // checks operation_custody_entry_result with receiver_claim_rules::custody_entry in receiver_claim_rules::an_operation_grant_needs_its_exact_holder
    let child = operation_custody_entry(false, 1, member, member);
    let unestablished = operation_custody_entry(true, 0, member, member);
    assert(!child && !unestablished);
    let other = operation_custody_entry(true, 1, owner, member);
    assert(owner@ != member@ ==> !other);
}

fn active_grant(epoch: u64, write_fence: u64, other: u64) {
    let same = active_grant_kept(epoch, write_fence, epoch, write_fence);
    assert(same); // checks active_grant_kept_result with receiver_claim_rules::active_grant in receiver_claim_rules::a_grant_is_kept_only_with_its_exact_pin
    let epoch_moved = active_grant_kept(epoch, write_fence, other, write_fence);
    let fence_moved = active_grant_kept(epoch, write_fence, epoch, other);
    assert(other != epoch ==> !epoch_moved);
    assert(other != write_fence ==> !fence_moved);
}

fn exact_grant(pinned: GrantPin<'_>, current: GrantPin<'_>) {
    let same = grant_kept(pinned, pinned);
    assert(same); // checks grant_kept_result with receiver_claim_rules::exact_grant in receiver_claim_rules::a_grant_is_kept_only_with_its_exact_pin
    let kept = grant_kept(pinned, current);
    assert(pinned.handle@ != current.handle@ ==> !kept);
    assert(pinned.sandbox@ != current.sandbox@ ==> !kept);
    assert(pinned.generation != current.generation ==> !kept);
    assert(pinned.boot@ != current.boot@ ==> !kept);
    assert(pinned.home@ != current.home@ ==> !kept);
    assert(pinned.member@ != current.member@ ==> !kept);
    assert(pinned.epoch != current.epoch ==> !kept);
    assert(pinned.write_fence != current.write_fence ==> !kept);
}

fn read_of_grant(renew: bool) {
    let operation = grant_read(false, renew);
    assert(operation is ObserveOperation); // checks grant_read_result with receiver_claim_rules::read_of_grant in receiver_claim_rules::a_grant_is_kept_only_with_its_exact_pin
    let extended = grant_read(true, true);
    let read = grant_read(true, false);
    assert(extended is RenewActive);
    assert(read is ReadActive);
}

fn undispatched_source() {
    let cold = undispatched_create_source(MajorOpKind::ProvisionSandbox, TakeoverTarget::Allocation { claim_present: false, controller_present: false });
    assert(cold); // checks undispatched_create_source_result with receiver_claim_rules::undispatched_source in receiver_claim_rules::only_a_cold_create_can_be_undispatched
    let claimed = undispatched_create_source(MajorOpKind::ProvisionSandbox, TakeoverTarget::Allocation { claim_present: true, controller_present: false });
    let controlled = undispatched_create_source(MajorOpKind::ProvisionSandbox, TakeoverTarget::Allocation { claim_present: false, controller_present: true });
    let prepared = undispatched_create_source(MajorOpKind::ClaimPreparedSandbox, TakeoverTarget::Allocation { claim_present: false, controller_present: false });
    assert(!claimed && !controlled && !prepared);
    let retained = undispatched_create_source(MajorOpKind::ProvisionSandbox, TakeoverTarget::RetainedRuntime);
    let slot = undispatched_create_source(MajorOpKind::ProvisionSandbox, TakeoverTarget::AgentSlot);
    assert(!retained && !slot);
}

fn undispatched_read() {
    let executing = undispatched_create_read(OpExecPhase::Executing);
    assert(executing is Unbound); // checks undispatched_create_read_result with receiver_claim_rules::undispatched_read in receiver_claim_rules::only_a_cold_create_can_be_undispatched
    let rollback = undispatched_create_read(OpExecPhase::FencingRollback);
    assert(rollback is Rollback);
}

fn parent_custody() {
    let active = receiver_parent(SandboxStatus::Active);
    assert(active is Active); // checks receiver_parent_result with receiver_claim_rules::parent_custody in receiver_claim_rules::a_receiver_needs_its_exact_parent_and_home
    let creating = receiver_parent(SandboxStatus::Provisioning);
    assert(creating is Creating);
    let pausing = receiver_parent(SandboxStatus::Pausing);
    assert(pausing is NoReceiver);
}

fn generation_of_create(admitted: u64, other: u64) {
    let same = created_generation(Some(admitted), admitted);
    assert(same); // checks created_generation_result with receiver_claim_rules::generation_of_create in receiver_claim_rules::a_receiver_needs_its_exact_parent_and_home
    let absent = created_generation(None, admitted);
    let changed = created_generation(Some(other), admitted);
    assert(!absent);
    assert(other != admitted ==> !changed);
}

fn native_binding(admitted: u64, runtime: &str, bound: &str) {
    let same = cold_native_binding(Some(admitted), admitted, true, bound, bound);
    assert(same); // checks cold_native_binding_result with receiver_claim_rules::native_binding in receiver_claim_rules::a_receiver_needs_its_exact_parent_and_home
    let absent = cold_native_binding(None, admitted, true, bound, bound);
    let booted = cold_native_binding(Some(admitted), admitted, false, bound, bound);
    assert(!absent && !booted);
    let moved = cold_native_binding(Some(admitted), admitted, true, runtime, bound);
    assert(runtime@ != bound@ ==> !moved);
}

fn evidence_of_home() {
    let unclaimed = home_evidence(false, false, false);
    assert(unclaimed is Unclaimed); // checks home_evidence_result with receiver_claim_rules::evidence_of_home in receiver_claim_rules::a_receiver_needs_its_exact_parent_and_home
    let claimed = home_evidence(true, true, true);
    assert(claimed is CompareClaim);
    let pooled = home_evidence(false, false, true);
    let claim_only = home_evidence(true, false, false);
    let authority_only = home_evidence(false, true, false);
    assert(pooled is Refuse && claim_only is Refuse && authority_only is Refuse);
}

fn retained_parent(runtime: &str) {
    let retained = retained_receiver(true, runtime);
    assert(runtime@.len() > 0 ==> retained); // checks retained_receiver_result with receiver_claim_rules::retained_parent in receiver_claim_rules::a_receiver_needs_its_exact_parent_and_home
    assert(runtime@.len() == 0 ==> !retained);
    let child = retained_receiver(false, runtime);
    assert(!child);
}

fn cold_evidence(parent: u64) {
    let native = cold_create_evidence(Some(parent));
    assert(native == ColdCreateEvidence::BoundNative(parent)); // checks cold_create_evidence_result with receiver_claim_rules::cold_evidence in receiver_claim_rules::only_a_cold_create_can_be_undispatched
    let allocated = cold_create_evidence(None::<u64>);
    assert(allocated is AllocatedRow);
}

fn placement_before_renewal() {
    let held = renewal_placement(Some(true));
    assert(held is Ok);
    let absent = renewal_placement(None);
    assert(absent is Err && absent->Err_0@ == "its placement is unavailable"@); // checks renewal_placement_result with receiver_claim_rules::placement_before_renewal in receiver_claim_rules::a_renewal_keeps_the_reason_of_its_end
    let moved = renewal_placement(Some(false));
    assert(moved is Err && moved->Err_0@ == "its placement changed"@);
}

fn answer_of_renewal(until: u64, error: u64) {
    let proved = renewal_answer::<u64, u64>(Ok(Some(until)), true);
    assert(proved == RenewalAnswer::<u64, u64>::Continue(until)); // checks renewal_answer_result with receiver_claim_rules::answer_of_renewal in receiver_claim_rules::a_renewal_keeps_the_reason_of_its_end
    let moved = renewal_answer::<u64, u64>(Ok(Some(until)), false);
    assert(moved is PlacementChanged);
    let missing = renewal_answer::<u64, u64>(Ok(None), true);
    assert(missing is NotProved);
    let failed = renewal_answer::<u64, u64>(Err(error), true);
    assert(failed == RenewalAnswer::<u64, u64>::Unavailable(error));
}

fn send_after_renewal(until: u64, held: bool) {
    let lost = renewed_send(None::<u64>, held);
    assert(lost is End);
    let released = renewed_send(Some(until), true);
    assert(released is ReturnReply); // checks renewed_send_result with receiver_claim_rules::send_after_renewal in receiver_claim_rules::a_held_reply_waits_for_the_proved_renewal
    let waiting = renewed_send(Some(until), false);
    assert(waiting == RenewedSend::Wait(until));
}

fn held_reply() {
    let waits = reply_waits(true);
    assert(waits); // checks reply_waits_result with receiver_claim_rules::held_reply in receiver_claim_rules::a_held_reply_waits_for_the_proved_renewal
    let returns = reply_waits(false);
    assert(!returns);
}

fn kept_deadline(previous: u64, renewed: u64) {
    let extended = later_deadline(previous, renewed, 1);
    assert(extended == renewed); // checks later_deadline_result with receiver_claim_rules::kept_deadline in receiver_claim_rules::a_held_reply_waits_for_the_proved_renewal
    let kept = later_deadline(previous, renewed, 0);
    assert(kept == previous);
}

fn limited_deadline(until: u64, limit: u64) {
    let cut = earlier_deadline(until, limit, 1);
    assert(cut == limit); // checks earlier_deadline_result with receiver_claim_rules::limited_deadline in receiver_claim_rules::a_grant_ends_at_its_earlier_limit
    let kept = earlier_deadline(until, limit, 0);
    assert(kept == until);
}

fn undispatched_create() {
    let refused = created_receiver_lent(true);
    assert(!refused); // checks created_receiver_lent_result with receiver_claim_rules::undispatched_create in receiver_claim_rules::only_a_dispatched_create_lends_its_receiver
    let lent = created_receiver_lent(false);
    assert(lent);
}

}
