verus! {

#[verifier::prophetic]
pub open spec fn turn_observation<O, F: FnOnce() -> O>(read: F) -> bool {
    &&& read.requires(())
    &&& exists|value: O| #[trigger] read.ensures((), value)
    &&& forall|one: O, other: O|
        #[trigger] read.ensures((), one) && #[trigger] read.ensures((), other)
            ==> one == other
}

#[verifier::prophetic]
pub open spec fn turn_question<Q, O, F: FnOnce(Q) -> O>(read: F, question: Q) -> bool {
    &&& read.requires((question,))
    &&& exists|value: O| #[trigger] read.ensures((question,), value)
    &&& forall|one: O, other: O|
        #[trigger] read.ensures((question,), one) && #[trigger] read.ensures((question,), other)
            ==> one == other
}

#[verifier::prophetic]
pub open spec fn current_authority_answers<'a, R, C, E,
    F: FnOnce(&'a R) -> Result<(), E>, G: FnOnce(&'a C) -> Result<(), E>,
>(authority: &'a TurnAuthority<R, C>, remaining: u128, resource: F, credit: G) -> bool {
    remaining > 0 ==> match authority {
        TurnAuthority::Resource(value) => turn_question(resource, value),
        TurnAuthority::CreditInterrupt(value) => turn_question(credit, value),
    }
}

#[verifier::prophetic]
pub open spec fn current_authority_rule<'a, R, C, E,
    F: FnOnce(&'a R) -> Result<(), E>, G: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, remaining: u128, resource: F, credit: G,
    expired: E, result: Result<(), E>,
) -> bool {
    if remaining == 0 {
        result == Err(expired)
    } else {
        match authority {
            TurnAuthority::Resource(value) => resource.ensures((value,), result),
            TurnAuthority::CreditInterrupt(value) => credit.ensures((value,), result),
        }
    }
}

pub open spec fn live_credit_window(now: Option<u64>, deadline: Option<u64>, live: bool) -> bool {
    live <==> (now matches Some(at) && deadline matches Some(limit) && at < limit)
}

pub open spec fn credit_turn_window_rule<E>(
    now: Option<u64>, deadline: Option<u64>, expired: E, result: Result<(), E>,
) -> bool {
    match (now, deadline) {
        (Some(at), Some(limit)) if at < limit => result == Ok(()),
        _ => result == Err(expired),
    }
}

pub open spec fn snapshot_policy_matches(expected: SnapshotPolicy, actual: SnapshotPolicy) -> bool {
    &&& expected.sandbox@ == actual.sandbox@
    &&& expected.created_at@ == actual.created_at@
    &&& expected.revision.unwrap_or(0) == actual.revision.unwrap_or(0)
}

#[verifier::prophetic]
pub open spec fn scope_answer<S, F: FnOnce(S, S) -> bool>(
    compare: F, original: S, observed: S,
) -> bool {
    &&& compare.requires((original, observed))
    &&& exists|same: bool| #[trigger] compare.ensures((original, observed), same)
    &&& forall|one: bool, other: bool|
        #[trigger] compare.ensures((original, observed), one)
            && #[trigger] compare.ensures((original, observed), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn snapshot_answers<'a, 'snapshot, R, C, S, E,
    P: FnOnce() -> (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>), O: FnOnce() -> Result<S, E>, I: FnOnce() -> Result<S, E>,
    Q: FnOnce(S, S) -> bool, L: FnOnce() -> bool, T: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, current: Result<(), E>, policy: P, observed: O,
    original: I, scope: Q, ancestry: L, target: T,
) -> bool {
    current is Ok ==> {
        &&& turn_observation(policy)
        &&& forall|stamps: (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>)|
            #[trigger] policy.ensures((), stamps) && snapshot_policy_matches(stamps.0, stamps.1) ==> {
            &&& turn_observation(observed)
            &&& forall|right: Result<S, E>| #[trigger] observed.ensures((), right) && right is Ok ==> {
                &&& turn_observation(original)
                &&& forall|left: Result<S, E>| #[trigger] original.ensures((), left) && left is Ok ==> {
                    &&& scope_answer(scope, left->Ok_0, right->Ok_0)
                    &&& forall|same: bool| #[trigger] scope.ensures((left->Ok_0, right->Ok_0), same)
                        && same ==> {
                            &&& turn_observation(ancestry)
                            &&& forall|exact: bool| #[trigger] ancestry.ensures((), exact) && exact ==>
                                match authority {
                                    TurnAuthority::Resource(_) => exact,
                                    TurnAuthority::CreditInterrupt(value) => turn_question(target, value),
                                }
                        }
                }
            }
        }
    }
}

#[verifier::prophetic]
pub open spec fn snapshot_target<'a, R, C, E, T: FnOnce(&'a C) -> Result<(), E>>(
    authority: &'a TurnAuthority<R, C>, target: T, result: Result<(), E>,
) -> bool {
    match authority {
        TurnAuthority::Resource(_) => result == Ok(()),
        TurnAuthority::CreditInterrupt(value) => target.ensures((value,), result),
    }
}

#[verifier::prophetic]
pub open spec fn snapshot_rule<'a, 'snapshot, R, C, S, E,
    P: FnOnce() -> (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>), O: FnOnce() -> Result<S, E>, I: FnOnce() -> Result<S, E>,
    Q: FnOnce(S, S) -> bool, L: FnOnce() -> bool, T: FnOnce(&'a C) -> Result<(), E>,
>(
    authority: &'a TurnAuthority<R, C>, current: Result<(), E>, policy: P, observed: O,
    original: I, scope: Q, ancestry: L, target: T, conflict: E, result: Result<(), E>,
) -> bool {
    match current {
        Err(error) => result == Err(error),
        Ok(()) => exists|stamps: (SnapshotPolicy<'snapshot>, SnapshotPolicy<'snapshot>)|
            #[trigger] policy.ensures((), stamps)
            && if snapshot_policy_matches(stamps.0, stamps.1) {
                exists|right: Result<S, E>| #[trigger] observed.ensures((), right)
                    && match right {
                        Err(error) => result == Err(error),
                        Ok(right) => exists|left: Result<S, E>| #[trigger] original.ensures((), left)
                            && match left {
                                Err(error) => result == Err(error),
                                Ok(left) => exists|same: bool| #[trigger] scope.ensures((left, right), same)
                                    && if same {
                                        exists|exact: bool| #[trigger] ancestry.ensures((), exact)
                                            && if exact {
                                                snapshot_target(authority, target, result)
                                            } else {
                                                result == Err(conflict)
                                            }
                                    } else {
                                        result == Err(conflict)
                                    },
                            },
                    }
            } else {
                result == Err(conflict)
            },
    }
}

}
