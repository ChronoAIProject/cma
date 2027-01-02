use cma_sandbox_domain::work_lease_authority::{
    resolve_work_lease_lock, resolve_work_lease_read, validate_work_chain, work_deadline_is_live, work_lease_grant_accepted,
    work_chain_checks_available, work_chain_live_prefix, work_chain_result_rule, work_parent_matches, work_renewal_uses_request_window,
    WorkParentIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_work_lease_read(observed: Option<Result<Option<u64>, u8>>, timed_out: u8, missing: u8) {
    let timeout = resolve_work_lease_read::<u64, u8>(None, 11, 13);
    let failure = resolve_work_lease_read::<u64, u8>(Some(Err(19)), 11, 13);
    let absent = resolve_work_lease_read::<u64, u8>(Some(Ok(None)), 11, 13);
    let value = resolve_work_lease_read::<u64, u8>(Some(Ok(Some(37))), 11, 13);
    assert(timeout == Err(11) && failure == Err(19) && absent == Err(13) && value == Ok(37)); // checks work_lease_read_rule with check_work_lease_read in work_lease_authority_cases::bounded_reads_preserve_timeout_error_absence_and_payload

    let result = resolve_work_lease_read(observed, timed_out, missing);
    assert(result matches Ok(value) ==> observed == Some(Ok(Some(value))));
    assert(observed matches Some(Err(error)) ==> result == Err(error));
    assert(observed is None ==> result == Err(timed_out));
    assert(observed == Some(Ok(None)) ==> result == Err(missing));
}

pub fn check_work_lease_lock(observed: Result<u64, u8>, conflict: u16) {
    let guard = resolve_work_lease_lock::<u64, u8, u16>(Ok(37), 19);
    let poison = resolve_work_lease_lock::<u64, u8, u16>(Err(11), 19);
    let result = resolve_work_lease_lock(observed, conflict);
    assert(guard == Ok(37u64) && poison == Err(19u16) && ((observed matches Ok(held) && result == Ok(held)) || (observed is Err && result == Err(conflict)))); // checks work_lease_lock_rule with check_work_lease_lock in work_lease_authority_cases::poisoned_work_lease_lock_returns_only_the_authority_refusal
}

pub fn check_work_parent_binding(
    claimed: Option<WorkParentIdentity<'_>>,
    parent: WorkParentIdentity<'_>,
) {
    proof! { reveal_strlit("sandbox"); reveal_strlit("other"); reveal_strlit("owner"); }
    let exact = WorkParentIdentity { sandbox_id: "sandbox", owner: "owner" };
    let changed_sandbox = WorkParentIdentity { sandbox_id: "other", owner: "owner" };
    let changed_owner = WorkParentIdentity { sandbox_id: "sandbox", owner: "other" };
    let accepted = work_parent_matches(Some(exact), exact);
    let foreign_sandbox = work_parent_matches(Some(exact), changed_sandbox);
    let foreign_owner = work_parent_matches(Some(exact), changed_owner);
    let no_workspace = work_parent_matches(None, exact);
    assert(accepted && !foreign_sandbox && !foreign_owner && !no_workspace); // checks work_parent_binding_rule with check_work_parent_binding in work_lease_authority_cases::only_the_original_workspace_parent_and_owner_bind

    let bound = work_parent_matches(claimed, parent);
    assert(bound ==> (claimed matches Some(identity)
        && identity.sandbox_id@ == parent.sandbox_id@
        && identity.owner@ == parent.owner@));
}

pub fn check_work_deadline_live(closed: bool, nanos: u128) {
    let live = work_deadline_is_live(false, 1);
    let at_deadline = work_deadline_is_live(false, 0);
    let already_closed = work_deadline_is_live(true, 1);
    assert(live && !at_deadline && !already_closed); // checks work_deadline_live_rule with check_work_deadline_live in work_lease_authority_cases::scope_closure_and_exact_expiry_each_refuse

    let actual = work_deadline_is_live(closed, nanos);
    assert(actual ==> !closed && nanos > 0);
}

pub fn check_work_lease_grant(granted: u128, remaining: u128) {
    let at_maximum = work_lease_grant_accepted(15_000_000_000, 1);
    let oversized = work_lease_grant_accepted(15_000_000_001, 1);
    let expired = work_lease_grant_accepted(15_000_000_000, 0);
    assert(at_maximum && !oversized && !expired); // checks work_lease_grant_rule with check_work_lease_grant in work_lease_authority_cases::original_request_deadline_and_exact_maximum_bound_grants

    let accepted = work_lease_grant_accepted(granted, remaining);
    assert(accepted ==> remaining > 0 && granted <= 15_000_000_000);
}

pub fn check_work_renewal_cutoff(remaining: u128) {
    let short = work_renewal_uses_request_window(2_999_999_999);
    let same = work_renewal_uses_request_window(3_000_000_000);
    let long = work_renewal_uses_request_window(3_000_000_001);
    assert(!short && !same && long); // checks work_renewal_cutoff_rule with check_work_renewal_cutoff in work_lease_authority_cases::renewal_cutoff_keeps_the_earlier_deadline_at_the_nanosecond

    let request_window = work_renewal_uses_request_window(remaining);
    assert(request_window <==> remaining > 3_000_000_000);
}

pub fn check_work_chain_result() {
    let check = |entries: &Vec<u8>, index: usize| -> (result: Result<(), u8>)
        requires index < entries@.len(),
        ensures result == (if entries@[index as int] == 0 {
            Ok(())
        } else {
            Err(entries@[index as int])
        }),
    {
        let entry = entries[index];
        if entry == 0 { Ok(()) } else { Err(entry) }
    };
    let empty = validate_work_chain::<u8, u8, _>(None, check);
    let mut live = Vec::new();
    live.push(0u8);
    let accepted = validate_work_chain(Some(live), check);
    let mut failed = Vec::new();
    failed.push(0u8);
    failed.push(17u8);
    failed.push(23u8);
    let ghost original = failed;
    let refused = validate_work_chain(Some(failed), check);
    assert(original@ == seq![0u8, 17u8, 23u8]);
    assert forall |error: u8| #[trigger] check.ensures((&original, 0usize), Err(error)) implies false by {
        assert(original@[0] == 0u8);
    }
    assert forall |error: u8| #[trigger] check.ensures((&original, 1usize), Err(error)) implies error == 17u8 by {
        assert(original@[1] == 17u8);
    }
    assert(check.ensures((&original, 1usize), Ok::<(),u8>(())) ==> original@[1] == 0u8);
    assert(empty matches Ok(entries) && entries@.len() == 0);
    assert(accepted matches Ok(entries) && entries@ == seq![0u8]);
    assert((empty matches Ok(entries) && entries@.len() == 0) && (accepted matches Ok(entries) && entries@ == seq![0u8]) && refused == Err((1usize, 17u8))); // checks work_chain_result_rule with check_work_chain_result in work_lease_authority_cases::work_chain_defaults_to_empty_and_stops_on_the_first_failed_entry
}


spec fn work_chain_answer<T, E>(result: Result<Vec<T>, (usize, E)>) -> Result<Seq<T>, (usize, E)> {
    match result {
        Ok(entries) => Ok(entries@),
        Err(failure) => Err(failure),
    }
}

proof fn validate_work_chain_has_one_answer<T, E, Check: Fn(&Vec<T>, usize) -> Result<(), E>>(
    input: Option<Vec<T>>, check: Check, one: Result<Vec<T>, (usize, E)>, other: Result<Vec<T>, (usize, E)>,
)
    requires
        work_chain_checks_available(&input, check),
        work_chain_result_rule(&input, check, one),
        work_chain_result_rule(&input, check, other),
    ensures
        work_chain_answer(one) == work_chain_answer(other),
{
    match (&input, one, other) {
        (None, Ok(first), Ok(second)) => { assert(first@ =~= second@); },
        (Some(entries), Ok(_), Err((index, error))) => {
            assert(index < entries@.len());
            assert(work_chain_live_prefix(entries, check, entries@.len() as int));
            assert(check.ensures((entries, index), Ok::<(), E>(())));
            assert(check.ensures((entries, index), Err(error)));
        },
        (Some(entries), Err((index, error)), Ok(_)) => {
            assert(index < entries@.len());
            assert(work_chain_live_prefix(entries, check, entries@.len() as int));
            assert(check.ensures((entries, index), Ok::<(), E>(())));
            assert(check.ensures((entries, index), Err(error)));
        },
        (Some(entries), Err((i, _)), Err((j, _))) => {
            assert(i < j ==> check.ensures((entries, i), Ok::<(), E>(())));
            assert(j < i ==> check.ensures((entries, j), Ok::<(), E>(())));
        },
        _ => {},
    }
}

}
