verus! {

pub open spec fn grant_subject_result(observed: u64, subject: GrantSubject, named: bool) -> bool {
    match subject {
        GrantSubject::Active { committed } => named == committed,
        GrantSubject::Operation { kind, phase, generation, source } => match source {
            GrantSource::RetainedRuntime { recorded, replacement } =>
                named == if kind is ReviveSandbox { replacement && observed == generation } else { recorded },
            GrantSource::Allocation => named == if kind is UpdateSandboxImage {
                observed > 0 && (observed < generation || (phase is Executing && observed == generation)
                    || (phase is FencingRollback && observed == generation + 1))
            } else {
                observed == generation
            },
            GrantSource::AgentSlot => !named,
        },
    }
}

pub open spec fn custody_grant_result(
    sandbox: &str, custody: crate::receiver::ReceiverGrantCustody<'_>, grant: crate::receiver::ReceiverGrantObservation<'_>,
    subject: GrantSubject, matches: bool,
) -> bool {
    matches <==> (exists |owned: bool| #[trigger] crate::receiver::receiver_grant_matches_result(sandbox, custody, grant, owned) && owned)
        && (exists |named: bool| #[trigger] grant_subject_result(grant.generation, subject, named) && named)
}

pub open spec fn same_owner_result(left: SandboxOwnerToken<'_>, right: SandboxOwnerToken<'_>, same: bool) -> bool {
    same <==> (left.protocol, left.epoch, left.generation) == (right.protocol, right.epoch, right.generation)
        && left.member@ == right.member@ && left.sandbox@ == right.sandbox@
        && left.boot@ == right.boot@ && left.home@ == right.home@
}

pub open spec fn one_owner(left: SandboxOwnerToken<'_>, right: SandboxOwnerToken<'_>) -> bool {
    exists |same: bool| #[trigger] same_owner_result(left, right, same) && same
}

pub open spec fn same_receiver_result(
    expected: Option<(SandboxOwnerToken<'_>, &str)>, observed: (SandboxOwnerToken<'_>, &str), same: bool,
) -> bool {
    same <==> (expected matches Some(named) && named.1@ == observed.1@ && one_owner(named.0, observed.0))
}

pub open spec fn pinned_renewal_result(
    acknowledged: SandboxOwnerToken<'_>, pinned: SandboxOwnerToken<'_>, handle: &str, pinned_handle: &str,
    placed: bool, admitted: bool,
) -> bool {
    admitted <==> placed && handle@ == pinned_handle@ && one_owner(acknowledged, pinned)
}

pub open spec fn operation_renewal_result(in_scope: bool, valid_owner: bool, handle: &str, admitted: bool) -> bool {
    !admitted <==> (!in_scope || !valid_owner || handle@.len() == 0)
}

pub open spec fn unclaimed_allocation_result(target: crate::receiver::TakeoverTarget, unclaimed: bool) -> bool {
    unclaimed <==> (target matches crate::receiver::TakeoverTarget::Allocation { claim_present, controller_present }
        && !(claim_present || controller_present))
}

pub open spec fn confirmable_grant_result(member: &str, holder: &str, matched: bool, usable: bool) -> bool {
    !usable <==> (member@ != holder@ || !matched)
}

pub open spec fn challenge_covered_result(prepared: bool, covered: bool, challenged: bool) -> bool {
    !challenged <==> (prepared && !covered)
}

pub open spec fn pinned_start_result(remaining_ns: u128, member: &str, holder: &str, matched: bool, starts: bool) -> bool {
    !starts <==> (remaining_ns == 0 || member@ != holder@ || !matched)
}

pub open spec fn pinned_challenge_result(
    accepted: bool, owner: SandboxOwnerToken<'_>, challenged: SandboxOwnerToken<'_>, nonce: &str,
    window_open: bool, next: PinnedChallenge,
) -> bool {
    &&& (next is Conflict <==> !accepted)
    &&& (next is Confirm <==> accepted && window_open && nonce@.len() > 0 && one_owner(owner, challenged))
}

pub open spec fn clamped(value: int) -> int {
    if value > i64::MAX { i64::MAX as int } else if value < i64::MIN { i64::MIN as int } else { value }
}

pub open spec fn bounded_time_result(value: i128, bounded: i64) -> bool {
    bounded as int == clamped(value as int)
}

pub open spec fn late_revive_times_result(
    server_ms: i64, elapsed_ms: u128, deadline_at_ms: i64, lease_until_ms: i64, placement_ms: u128,
    times: LateReviveTimes,
) -> bool {
    let clock = clamped(server_ms + clamped(elapsed_ms as int));
    &&& times.hard == clamped(deadline_at_ms - clock)
    &&& times.operation == clamped(lease_until_ms - clock)
    &&& times.placement == clamped(placement_ms as int)
}

pub open spec fn carried_remaining_result(remaining_ms: u128, remaining: u64) -> bool {
    &&& (remaining_ms <= u64::MAX ==> remaining as int == remaining_ms as int)
    &&& (remaining_ms > u64::MAX ==> remaining == u64::MAX)
}

pub open spec fn renewal_due_result<T>(planned: Option<T>, now: T, due: T) -> bool {
    &&& (planned is None ==> due == now)
    &&& (planned is Some ==> planned == Some(due))
}

pub open spec fn kept_clock_result<T>(sampled: Option<T>, clock: ServerClock<T>) -> bool {
    &&& (clock is Read <==> sampled is None)
    &&& (clock matches ServerClock::Keep(kept) ==> sampled == Some(kept))
}

pub open spec fn late_revive_current_result<P>(stored: bool, renews: bool, placement: Option<P>, current: Option<P>) -> bool {
    &&& (stored && renews ==> current == placement)
    &&& (!(stored && renews) ==> current is None)
}

}
