use cma_operation_runner::receiver::{receiver_grant_matches, ReceiverGrantCustody, ReceiverGrantObservation, TakeoverTarget};
use cma_operation_runner::receiver_custody_rules::*;
use cma_runtime_wire::owner_protocol::SandboxOwnerToken;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn named_subject(recorded: bool, replacement: bool) {
    let revive = GrantSubject::Operation { kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing, generation: 5, source: GrantSource::RetainedRuntime { recorded, replacement } };
    let revived = grant_subject_named(5, revive);
    let earlier = grant_subject_named(4, revive);
    let pause = grant_subject_named(4, GrantSubject::Operation { kind: MajorOpKind::PauseSandbox, phase: OpExecPhase::Executing, generation: 5, source: GrantSource::RetainedRuntime { recorded, replacement } });
    let create = grant_subject_named(4, GrantSubject::Operation { kind: MajorOpKind::ProvisionSandbox, phase: OpExecPhase::Executing, generation: 5, source: GrantSource::Allocation });
    let update = grant_subject_named(4, GrantSubject::Operation { kind: MajorOpKind::UpdateSandboxImage, phase: OpExecPhase::Executing, generation: 5, source: GrantSource::Allocation });
    let slot = grant_subject_named(5, GrantSubject::Operation { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, generation: 5, source: GrantSource::AgentSlot });
    let active = grant_subject_named(5, GrantSubject::Active { committed: recorded });
    assert(revived == replacement && !earlier && pause == recorded && !create && update && !slot && active == recorded); // checks grant_subject_result with receiver_custody_rules::named_subject in receiver_custody_rules::each_source_names_its_own_receiver
}

fn owned_grant(sandbox: &str, member: &str, boot: &str, home: &str)
    requires sandbox@.len() > 0, boot@.len() > 0, home@.len() > 0,
{
    let operation = || -> (custody: ReceiverGrantCustody<'_>) ensures custody == (ReceiverGrantCustody::Operation { member, epoch: 3, fence: 8 }) { ReceiverGrantCustody::Operation { member, epoch: 3, fence: 8 } };
    let grant = || -> (grant: ReceiverGrantObservation<'_>) ensures grant == (ReceiverGrantObservation { sandbox, member, epoch: 3, fence: 8, generation: 5, boot, home }) { ReceiverGrantObservation { sandbox, member, epoch: 3, fence: 8, generation: 5, boot, home } };
    let owned = receiver_grant_matches(sandbox, operation(), grant());
    let named = grant_subject_named(5, GrantSubject::Active { committed: true });
    let own = custody_grant_matches(sandbox, operation(), grant(), GrantSubject::Active { committed: true });
    let other_receiver = custody_grant_matches(sandbox, operation(), grant(), GrantSubject::Active { committed: false });
    let later = custody_grant_matches(sandbox, ReceiverGrantCustody::Active { observed_epoch: 4 }, grant(), GrantSubject::Active { committed: true });
    assert(owned && named && own && !other_receiver && !later); // checks custody_grant_result with receiver_custody_rules::owned_grant in receiver_custody_rules::a_grant_needs_its_owner_and_its_receiver
}

fn one_acknowledged_owner(owner: SandboxOwnerToken<'_>, handle: &str, other: &str)
    requires handle@ != other@, owner.epoch < 9, owner.generation < 9,
{
    let next_epoch = SandboxOwnerToken { protocol: owner.protocol, member: owner.member, epoch: 9, sandbox: owner.sandbox, generation: owner.generation, boot: owner.boot, home: owner.home };
    let next_runtime = SandboxOwnerToken { protocol: owner.protocol, member: owner.member, epoch: owner.epoch, sandbox: owner.sandbox, generation: 9, boot: owner.boot, home: owner.home };
    let same = same_owner(owner, owner);
    let newer = same_owner(owner, next_epoch);
    let replaced = same_owner(owner, next_runtime);
    assert(same && !newer && !replaced); // checks same_owner_result with receiver_custody_rules::one_acknowledged_owner in receiver_custody_rules::one_changed_field_is_another_owner
    let admitted = pinned_renewal_admitted(owner, owner, handle, handle, true);
    let changed = pinned_renewal_admitted(owner, next_epoch, handle, handle, true);
    let moved = pinned_renewal_admitted(owner, owner, handle, handle, false);
    let foreign = pinned_renewal_admitted(owner, owner, handle, other, true);
    assert(same_owner_result(owner, owner, true) && same_owner_result(owner, next_epoch, false));
    assert(admitted && !changed && !moved && !foreign); // checks pinned_renewal_result with receiver_custody_rules::one_acknowledged_owner in receiver_custody_rules::a_pinned_receiver_keeps_owner_handle_and_placement
}

fn named_receiver(owner: SandboxOwnerToken<'_>, handle: &str, other: &str)
    requires handle@ != other@, owner.epoch < 9,
{
    let next = SandboxOwnerToken { protocol: owner.protocol, member: owner.member, epoch: 9, sandbox: owner.sandbox, generation: owner.generation, boot: owner.boot, home: owner.home };
    let same = same_receiver(Some((owner, handle)), (owner, handle));
    let moved = same_receiver(Some((owner, other)), (owner, handle));
    let newer = same_receiver(Some((owner, handle)), (next, handle));
    let missing = same_receiver(None, (owner, handle));
    proof { assert(same_owner_result(owner, owner, true) && same_owner_result(owner, next, false)); }
    assert(same && !moved && !newer && !missing); // checks same_receiver_result with receiver_custody_rules::named_receiver in receiver_custody_rules::one_changed_field_is_another_owner
}

fn operation_receiver(handle: &str)
    requires handle@.len() > 0,
{
    let admitted = operation_renewal_admitted(true, true, handle);
    let outside = operation_renewal_admitted(false, true, handle);
    let invalid = operation_renewal_admitted(true, false, handle);
    let unnamed = operation_renewal_admitted(true, true, "");
    proof { reveal_strlit(""); }
    assert(admitted && !outside && !invalid && !unnamed); // checks operation_renewal_result with receiver_custody_rules::operation_receiver in receiver_custody_rules::an_operation_receiver_needs_scope_owner_and_handle
}

fn first_confirmation(member: &str, other: &str)
    requires member@ != other@,
{
    let open = unclaimed_allocation(TakeoverTarget::Allocation { claim_present: false, controller_present: false });
    let claimed = unclaimed_allocation(TakeoverTarget::Allocation { claim_present: true, controller_present: false });
    let controlled = unclaimed_allocation(TakeoverTarget::Allocation { claim_present: false, controller_present: true });
    let retained = unclaimed_allocation(TakeoverTarget::RetainedRuntime);
    let slot = unclaimed_allocation(TakeoverTarget::AgentSlot);
    assert(open && !claimed && !controlled && !retained && !slot); // checks unclaimed_allocation_result with receiver_custody_rules::first_confirmation in receiver_custody_rules::a_first_confirmation_needs_its_own_matching_grant
    let usable = confirmable_grant(member, member, true);
    let foreign = confirmable_grant(member, other, true);
    let changed = confirmable_grant(member, member, false);
    assert(usable && !foreign && !changed); // checks confirmable_grant_result with receiver_custody_rules::first_confirmation in receiver_custody_rules::a_first_confirmation_needs_its_own_matching_grant
    let plain = challenge_covered(false, false);
    let prepared = challenge_covered(true, true);
    let short = challenge_covered(true, false);
    assert(plain && prepared && !short); // checks challenge_covered_result with receiver_custody_rules::first_confirmation in receiver_custody_rules::a_first_confirmation_needs_its_own_matching_grant
}

fn living_grant(member: &str, other: &str)
    requires member@ != other@,
{
    let starts = pinned_renewal_starts(1, member, member, true);
    let ended = pinned_renewal_starts(0, member, member, true);
    let foreign = pinned_renewal_starts(1, member, other, true);
    let changed = pinned_renewal_starts(1, member, member, false);
    assert(starts && !ended && !foreign && !changed); // checks pinned_start_result with receiver_custody_rules::living_grant in receiver_custody_rules::a_renewal_starts_only_from_a_living_grant
}

fn answered_challenge(owner: SandboxOwnerToken<'_>, nonce: &str)
    requires nonce@.len() > 0, owner.epoch < 9,
{
    let other = SandboxOwnerToken { protocol: owner.protocol, member: owner.member, epoch: 9, sandbox: owner.sandbox, generation: owner.generation, boot: owner.boot, home: owner.home };
    let confirmed = pinned_challenge(true, owner, owner, nonce, true);
    let conflict = pinned_challenge(false, owner, other, nonce, false);
    let foreign = pinned_challenge(true, owner, other, nonce, true);
    let closed = pinned_challenge(true, owner, owner, nonce, false);
    let silent = pinned_challenge(true, owner, owner, "", true);
    proof { reveal_strlit(""); assert(same_owner_result(owner, owner, true) && same_owner_result(owner, other, false)); }
    assert(confirmed is Confirm && conflict is Conflict && foreign is Stop && closed is Stop && silent is Stop); // checks pinned_challenge_result with receiver_custody_rules::answered_challenge in receiver_custody_rules::a_wrong_lease_period_is_a_conflict_before_the_rest
}

fn bounded_times() {
    let high = bounded_time(9_223_372_036_854_775_808i128);
    let kept = bounded_time(-7i128);
    assert(high == i64::MAX && kept == -7); // checks bounded_time_result with receiver_custody_rules::bounded_times in receiver_custody_rules::late_revive_times_follow_the_server_clock
    let times = late_revive_times(1_000, 200, 1_500, 1_300, 90);
    assert(times.hard == 300 && times.operation == 100 && times.placement == 90); // checks late_revive_times_result with receiver_custody_rules::bounded_times in receiver_custody_rules::late_revive_times_follow_the_server_clock
    let ended = late_revive_times(1_000, 400, 1_500, 1_300, 90);
    assert(ended.hard == 100 && ended.operation == -100);
}

fn carried_time() {
    let kept = carried_remaining(90);
    let bounded = carried_remaining(18_446_744_073_709_551_616u128);
    assert(kept == 90 && bounded == u64::MAX); // checks carried_remaining_result with receiver_custody_rules::carried_time in receiver_custody_rules::one_receipt_keeps_its_clock_and_bounds_its_time
}

fn planned_renewal() {
    let planned = renewal_due_at(Some(7u8), 9);
    let missing = renewal_due_at(None, 9u8);
    assert(planned == 7 && missing == 9); // checks renewal_due_result with receiver_custody_rules::planned_renewal in receiver_custody_rules::one_receipt_keeps_its_clock_and_bounds_its_time
}

fn sampled_clock() {
    let kept = kept_clock(Some(7u8));
    let read = kept_clock::<u8>(None);
    assert(kept == ServerClock::Keep(7u8) && read is Read); // checks kept_clock_result with receiver_custody_rules::sampled_clock in receiver_custody_rules::one_receipt_keeps_its_clock_and_bounds_its_time
}

fn placed_late_revive(stored: bool, renews: bool) {
    let current = late_revive_current(stored, renews, Some(7u8));
    let unplaced = late_revive_current::<u8>(stored, renews, None);
    assert(current == (if stored && renews { Some(7u8) } else { None }) && unplaced is None); // checks late_revive_current_result with receiver_custody_rules::placed_late_revive in receiver_custody_rules::a_late_revive_needs_row_operation_and_placement
}

}
