use cma_sandbox_domain::lease::lease_renews_rule;

verus! {

pub open spec fn held_operation_rule(kind: ControlKind, scheduled: AgentStatus, held: Option<MajorOpKind>) -> bool {
    if kind is Stop && scheduled is Stopping {
        held == Some(MajorOpKind::StopAgent)
    } else if kind is Delete && (scheduled is Deleting || scheduled is Deleted) {
        held == Some(MajorOpKind::DeleteAgent)
    } else {
        held is None
    }
}

pub open spec fn operation_over_rule(kind: MajorOpKind, status: AgentStatus, over: bool) -> bool {
    over <==> (kind is StopAgent && status is Stopped) || (kind is DeleteAgent && status is Deleted)
}

pub open spec fn held_receipt_rule(
    held: MajorOpKind, control: &ScheduledControl<'_>, stored: Option<(&str, MajorOpKind)>,
    states: (AgentState, AgentState), receipt: Option<u64>,
) -> bool {
    let same = stored matches Some((operation, kind)) && operation@ == control.operation@ && kind == held;
    if same && states.0.revision >= states.1.revision && control.target_revision < u64::MAX {
        receipt == Some((control.target_revision + 1) as u64)
    } else {
        receipt is None
    }
}

#[verifier::prophetic]
pub open spec fn held_outcome_rule<D: FnOnce() -> bool, E: FnOnce() -> bool>(
    held: MajorOpKind, status: AgentStatus, settled: D, unchanged: E, kept: bool,
) -> bool {
    if status is Deleted && settled.ensures((), false) {
        !kept
    } else if operation_over_rule(held, status, true) {
        kept
    } else {
        unchanged.ensures((), kept)
    }
}

#[verifier::prophetic]
pub open spec fn workflow_outcome_rule<E: FnOnce() -> bool, C: FnOnce() -> bool>(
    current: u64, scheduled: u64, unchanged: E, continues: C, kept: bool,
) -> bool {
    if current < scheduled {
        !kept
    } else {
        ||| kept && unchanged.ensures((), true)
        ||| unchanged.ensures((), false) && continues.ensures((), kept)
    }
}

#[verifier::prophetic]
pub open spec fn control_kept_rule<R: FnOnce(u64) -> bool, S: FnOnce() -> bool, O: FnOnce() -> bool>(
    revision: Option<u64>, recorded: R, same: S, outcome: O, kept: bool,
) -> bool {
    match revision {
        Some(revision) => if kept {
            recorded.ensures((revision,), true) && same.ensures((), true) && outcome.ensures((), true)
        } else {
            recorded.ensures((revision,), false) || same.ensures((), false) || outcome.ensures((), false)
        },
        None => !kept,
    }
}

pub open spec fn same_creation<P, O>(current: Incarnation<'_, P, O>, expected: Incarnation<'_, P, O>) -> bool {
    &&& current.subject.agent@ == expected.subject.agent@
    &&& current.subject.worktree@ == expected.subject.worktree@
    &&& current.subject.workspace@ == expected.subject.workspace@
    &&& current.subject.sandbox@ == expected.subject.sandbox@
    &&& current.subject.owner@ == expected.subject.owner@
    &&& current.creation_key@ == expected.creation_key@
    &&& current.creation_fingerprint@ == expected.creation_fingerprint@
    &&& current.created_at@ == expected.created_at@
}

#[verifier::prophetic]
pub open spec fn incarnation_rule<'a, P, O, F: FnOnce(&'a P, &'a P) -> bool, G: FnOnce(&'a O, &'a O) -> bool>(
    current: Incarnation<'a, P, O>, expected: Incarnation<'a, P, O>, same_profile: F, same_origin: G, same: bool,
) -> bool {
    if same {
        &&& same_creation(current, expected)
        &&& same_profile.ensures((current.profile, expected.profile), true)
        &&& same_origin.ensures((current.origin, expected.origin), true)
    } else {
        ||| !same_creation(current, expected)
        ||| same_profile.ensures((current.profile, expected.profile), false)
        ||| same_origin.ensures((current.origin, expected.origin), false)
    }
}

#[verifier::prophetic]
pub open spec fn renewed_agent_rule<E: FnOnce() -> bool>(
    stored: Option<&ActiveOpLease>, lease: &ActiveOpLease, expected: Option<&ActiveOpLease>, otherwise_equal: E, kept: bool,
) -> bool {
    if stored is Some && lease_renews_rule(lease, stored->0, true)
        && (expected is Some ==> lease_renews_rule(expected->0, stored->0, true))
    {
        otherwise_equal.ensures((), kept)
    } else {
        !kept
    }
}

pub open spec fn origin_guard_rule<T>(stored: Option<T>, guard: OriginGuard<T>) -> bool {
    match stored {
        Some(fence) => guard == OriginGuard::Equal(fence),
        None => guard == OriginGuard::<T>::Absent,
    }
}

pub open spec fn control_fence_rule(fence: u64, next: Option<u64>) -> bool {
    if fence < i64::MAX {
        next == Some((fence + 1) as u64)
    } else {
        next is None
    }
}

pub open spec fn control_reservation_rule<T>(
    previous: MajorOpKind, purge: Option<T>, rollback: Option<T>, finished: Option<T>, reservation: Option<T>,
) -> bool {
    reservation == if previous is StartAgent {
        purge
    } else if previous is RestartAgent {
        if rollback is Some { rollback } else { finished }
    } else {
        None
    }
}

pub open spec fn reserved_successor_rule(
    stored: StoredReservation<'_>, operation: &str, previous: u64, successor: u64, fence: Option<u64>,
) -> bool {
    match stored {
        StoredReservation::Absent => fence == Some(successor),
        StoredReservation::Unreadable => fence is None,
        StoredReservation::Named { operation: named, fence: reserved } => {
            if !(named matches Some(named) && named@ == operation@) {
                fence == Some(successor)
            } else {
                match reserved {
                    None => fence is None,
                    Some(reserved) => if reserved > 0 {
                        control_fence_rule(if reserved > previous { reserved as u64 } else { previous }, fence)
                    } else {
                        fence is None
                    },
                }
            }
        },
    }
}

#[verifier::prophetic]
pub open spec fn proved_tail_rule<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    proved: Option<Option<&'a T>>, observed: Option<&'a T>, same: F, kept: bool,
) -> bool {
    match (proved, observed) {
        (Some(Some(stored)), Some(observed)) => same.ensures((stored, observed), kept),
        (Some(None), None) => kept,
        _ => !kept,
    }
}

}
