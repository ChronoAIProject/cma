use cma_operation_runner::fenced_timeout::turn_authority_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_current_turn_authority<'a, R, C, E,
    F: FnOnce(&'a R) -> Result<(), E>, G: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, remaining: u128, resource: F, credit: G, expired: E,
)
    requires current_authority_answers(authority, remaining, resource, credit),
{
    let ghost denied = expired;
    let ghost read_resource = resource;
    let ghost read_credit = credit;
    let result = current_turn_authority(authority, remaining, resource, credit, expired);
    let ghost exact = if remaining > 0 {
        match authority {
            TurnAuthority::Resource(value) => read_resource.ensures((value,), result),
            TurnAuthority::CreditInterrupt(value) => read_credit.ensures((value,), result),
        }
    } else {
        result == Err(denied)
    };
    assert(exact); // checks current_authority_rule with turn_authority_client::check_current_turn_authority in fenced_timeout::turn_authority::only_the_selected_live_authority_is_read
}

proof fn current_authority_has_one_answer<'a, R, C, E,
    F: FnOnce(&'a R) -> Result<(), E>, G: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, remaining: u128, resource: F, credit: G,
    expired: E, first: Result<(), E>, second: Result<(), E>,
)
    requires
        current_authority_answers(authority, remaining, resource, credit),
        current_authority_rule(authority, remaining, resource, credit, expired, first),
        current_authority_rule(authority, remaining, resource, credit, expired, second),
    ensures first == second,
{
}

pub fn check_credit_turn_window<E>(now: Option<u64>, deadline: Option<u64>, live: bool, expired: E)
    requires live_credit_window(now, deadline, live),
{
    let ghost denied = expired;
    let result = credit_turn_window(now, deadline, live, expired);
    let ghost permitted = now matches Some(at) && deadline matches Some(limit) && at < limit;
    assert(if permitted { result == Ok(()) } else { result == Err(denied) }); // checks credit_turn_window_rule with turn_authority_client::check_credit_turn_window in fenced_timeout::turn_authority::credit_window_requires_both_times_and_strict_order
}

pub fn check_validate_turn_snapshot<'a, 'snapshot, R, C, S, E,
    P: FnOnce() -> (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>),
    O: FnOnce() -> Result<S, E>, I: FnOnce() -> Result<S, E>, Q: FnOnce(S, S) -> bool,
    L: FnOnce() -> bool, T: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, current: Result<(), E>, policy: P, observed: O,
    original: I, scope: Q, ancestry: L, target: T, conflict: E,
)
    requires snapshot_answers(authority, current, policy, observed, original, scope, ancestry, target),
{
    let ghost entered = current;
    let ghost read_policy = policy;
    let ghost read_observed = observed;
    let ghost read_original = original;
    let ghost compare = scope;
    let ghost lineage = ancestry;
    let ghost confirm = target;
    let ghost denied = conflict;
    let result = validate_turn_snapshot(
        authority, current, policy, observed, original, scope, ancestry, target, conflict,
    );
    let ghost exact = match entered {
        Err(error) => result == Err(error),
        Ok(()) => exists|stamps: (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>)|
            #[trigger] read_policy.ensures((), stamps)
            && if stamps.0.sandbox@ == stamps.1.sandbox@ && stamps.0.created_at@ == stamps.1.created_at@
                && stamps.0.revision.unwrap_or(0) == stamps.1.revision.unwrap_or(0) {
                exists|right: Result<S, E>| #[trigger] read_observed.ensures((), right)
                    && match right {
                        Err(error) => result == Err(error),
                        Ok(right) => exists|left: Result<S, E>| #[trigger] read_original.ensures((), left)
                            && match left {
                                Err(error) => result == Err(error),
                                Ok(left) => exists|same: bool| #[trigger] compare.ensures((left, right), same)
                                    && if same {
                                        exists|exact: bool| #[trigger] lineage.ensures((), exact)
                                            && if exact {
                                                match authority {
                                                    TurnAuthority::Resource(_) => result == Ok(()),
                                                    TurnAuthority::CreditInterrupt(value) =>
                                                        confirm.ensures((value,), result),
                                                }
                                            } else {
                                                result == Err(denied)
                                            }
                                    } else {
                                        result == Err(denied)
                                    },
                            },
                    }
            } else {
                result == Err(denied)
            },
    };
    assert(exact); // checks snapshot_rule with turn_authority_client::check_validate_turn_snapshot in fenced_timeout::turn_authority::snapshot_rechecks_in_original_refusal_order
}

proof fn snapshot_has_one_answer<'a, 'snapshot, R, C, S, E,
    P: FnOnce() -> (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>),
    O: FnOnce() -> Result<S, E>, I: FnOnce() -> Result<S, E>, Q: FnOnce(S, S) -> bool,
    L: FnOnce() -> bool, T: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, current: Result<(), E>, policy: P, observed: O,
    original: I, scope: Q, ancestry: L, target: T, conflict: E, first: Result<(), E>, second: Result<(), E>,
)
    requires
        snapshot_answers(authority, current, policy, observed, original, scope, ancestry, target),
        snapshot_rule(authority, current, policy, observed, original, scope, ancestry, target, conflict, first),
        snapshot_rule(authority, current, policy, observed, original, scope, ancestry, target, conflict, second),
    ensures first == second,
{
}

}
