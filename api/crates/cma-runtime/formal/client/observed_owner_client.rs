use cma_runtime::decisions::Revocation;
use cma_runtime::observed_owner::*;
use vstd::prelude::*;

verus! {

pub fn check_exact_owner(left: ObservedOwner<'_>, right: ObservedOwner<'_>) {
    let equal = same_owner(left, right);
    assert(equal ==> left.member@ == right.member@); // checks exact_owner_rule with observed_owner_client::check_exact_owner in observed_owner::exact_owner_covers_every_agent_and_sandbox_field
    assert(equal ==> left.epoch == right.epoch && left.protocol == right.protocol);
    let owner = ObservedOwner { protocol: 1, member: "one", epoch: 7, identity: OwnerIdentity::Agent { agent: "agent" } };
    let another = ObservedOwner { member: "two", ..owner };
    let matched = same_owner(owner, owner);
    let foreign = same_owner(owner, another);
    proof {
        reveal_strlit("one");
        reveal_strlit("two");
    }
    assert(matched && !foreign);
}

pub fn check_observed_owner_admission(current: ObservedOwner<'_>, incoming: ObservedOwner<'_>, retired: bool) {
    let admitted = observed_owner_admissible(Some(current), incoming, retired);
    assert(admitted && incoming.epoch == current.epoch ==> !retired && current.member@ == incoming.member@); // checks observed_owner_admission_rule with observed_owner_client::check_observed_owner_admission in observed_owner::full_owner_admission_distinguishes_renewal_replacement_and_retirement
    assert(incoming.epoch > current.epoch ==> admitted);
    let initial = observed_owner_admissible(None, incoming, true);
    let renewal = observed_owner_admissible(Some(current), current, false);
    let retired = observed_owner_admissible(Some(current), current, true);
    assert(initial && renewal && !retired);
}

pub fn check_observed_owner_revocation(current: ObservedOwner<'_>, incoming: ObservedOwner<'_>) {
    let disposition = observed_owner_revocation(Some(current), incoming);
    assert(current.epoch == incoming.epoch && current.member@ != incoming.member@ ==> disposition is RefuseConflictingOwner); // checks observed_owner_revocation_rule with observed_owner_client::check_observed_owner_revocation in observed_owner::full_owner_revocation_refuses_another_member_at_the_same_epoch
    assert(incoming.epoch < current.epoch ==> disposition is IgnoreObsolete);
    let record = observed_owner_revocation(None, incoming);
    let exact = observed_owner_revocation(Some(current), current);
    let stale_owner = ObservedOwner { protocol: 1, member: "m", epoch: 0, identity: OwnerIdentity::Agent { agent: "a" } };
    let newer_owner = ObservedOwner { epoch: 1, ..stale_owner };
    let stale = observed_owner_revocation(Some(newer_owner), stale_owner);
    assert(record is Record && exact is Record && stale is IgnoreObsolete);
}

pub fn check_observed_supersession(announcement: Option<ObservedOwner<'_>>, owner: ObservedOwner<'_>, revoked: bool) {
    let superseded = observed_owner_supersedes(announcement, Some(owner), revoked);
    assert(superseded ==> announcement is Some); // checks observed_owner_supersession_rule with observed_owner_client::check_observed_supersession in observed_owner::full_owner_supersession_keeps_exact_live_renewals
    let live = observed_owner_supersedes(Some(owner), Some(owner), false);
    let retired = observed_owner_supersedes(Some(owner), Some(owner), true);
    let absent = observed_owner_supersedes(None, Some(owner), true);
    assert(!live && retired && !absent);
}

pub fn check_observed_session_list_supersession(total: usize, prefix: &[bool], sample: bool)
    requires
        prefix@.len() < total,
        forall |i: int| 0 <= i < prefix@.len() ==> !#[trigger] prefix@[i],
{
    let position = prefix.len();
    let result = observed_session_step(total, Some((position, sample)));
    let ghost observed = prefix@.push(sample);
    assert(observed[position as int] == sample);
    assert forall |i: int| 0 <= i < position implies !#[trigger] observed[i] by {
        assert(observed[i] == prefix@[i]);
    }
    let ghost superseded = exists |i: int| 0 <= i < observed.len() && #[trigger] observed[i];
    assert((result is Superseded) == superseded); // checks observed_session_list_supersession with observed_owner_client::check_observed_session_list_supersession in observed_owner::every_observed_session_can_refuse_the_effect
    assert((result is Clear) == (!superseded && observed.len() == total));
    assert((result is Read) == (!superseded && observed.len() < total));
    if let SessionScan::Read(index) = result {
        assert(index as int == observed.len() as int);
    }
}

pub fn observed_session_scan_examples() {
    let empty = observed_session_step(0, None);
    let start = observed_session_step(3, None);
    let first = observed_session_step(3, Some((0, true)));
    let middle = observed_session_step(3, Some((1, false)));
    let last = observed_session_step(3, Some((2, true)));
    let clear = observed_session_step(3, Some((2, false)));
    assert(empty is Clear && matches!(start, SessionScan::Read(0)));
    assert(first is Superseded && matches!(middle, SessionScan::Read(2)));
    assert(last is Superseded && clear is Clear);
}

pub fn check_observed_announcement(current: ObservedOwner<'_>, incoming: ObservedOwner<'_>, previous: bool, revoked: bool) {
    let advanced = observed_owner_advances(Some(current), incoming, previous, revoked);
    assert(advanced && current.epoch == incoming.epoch ==> revoked && !previous && current.member@ == incoming.member@); // checks observed_owner_announcement_rule with observed_owner_client::check_observed_announcement in observed_owner::full_owner_announcement_keeps_only_exact_same_epoch_revocation
    let first = observed_owner_advances(None, incoming, false, false);
    let same = observed_owner_advances(Some(current), current, false, false);
    let revoked = observed_owner_advances(Some(current), current, false, true);
    assert(first && !same && revoked);
}

pub fn check_owner_clock(current: Option<ObservedOwner<'_>>, session: ObservedOwner<'_>, required: bool, retired: bool) {
    let sampled = owner_session_needs_clock(current, Some(session), required, retired);
    assert(sampled ==> !retired); // checks owner_session_clock_rule with observed_owner_client::check_owner_clock in observed_owner::full_owner_deadline_is_read_only_for_the_current_bound_owner
    assert(sampled ==> current is Some && current->Some_0.member@ == session.member@ && required);
    let active = owner_session_needs_clock(Some(session), Some(session), true, false);
    let retired = owner_session_needs_clock(Some(session), Some(session), true, true);
    assert(active && !retired);
}

pub fn check_current_observed_session(owner: ObservedOwner<'_>, remaining: Option<u128>) {
    let allowed = observed_owner_session_current(Some(owner), Some(owner), true, false, 3, 2, remaining);
    assert(allowed ==> remaining is Some && remaining->Some_0 > 0); // checks observed_owner_session_rule with observed_owner_client::check_current_observed_session in observed_owner::full_owner_session_uses_strict_deadline_and_the_original_revision_rule
    let equal = observed_owner_session_current(Some(owner), Some(owner), true, false, 3, 2, Some(0));
    let future = observed_owner_session_current(Some(owner), Some(owner), true, false, 3, 2, Some(1));
    let absent = observed_owner_session_current(None, None, false, true, 3, 3, None);
    let stale = observed_owner_session_current(None, None, false, false, 3, 2, None);
    assert(!equal && future && absent && !stale);
}

}
