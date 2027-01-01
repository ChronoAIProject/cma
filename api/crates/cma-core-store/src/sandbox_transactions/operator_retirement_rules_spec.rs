verus! {

#[verifier::prophetic]
pub open spec fn operator_predecessor_clear_rule<P, E, F: FnOnce(P, P) -> bool, G: FnOnce() -> Result<bool, E>>(
    current: P, expected: P, same: F, provision: bool, reuse_cleanup: bool, retiring: G,
    result: Result<(), PredecessorRefusal<E>>,
) -> bool {
    let other_work = provision || reuse_cleanup;
    let read = !other_work && same.ensures((current, expected), true);
    match result {
        Ok(_) => read && retiring.ensures((), Ok::<bool, E>(false)),
        Err(PredecessorRefusal::Conflict) => other_work || same.ensures((current, expected), false)
            || (read && retiring.ensures((), Ok::<bool, E>(true))),
        Err(PredecessorRefusal::Unreadable(error)) => read && retiring.ensures((), Err::<bool, E>(error)),
    }
}

pub open spec fn creates_sandbox_rule(kind: MajorOpKind, creates: bool) -> bool {
    creates == (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
}

pub open spec fn adopted_create_rollback_rule(create: &CreateRollback<'_>, adopted: bool) -> bool {
    let rolling_back = create.status is Provisioning && create.kind is ProvisionSandbox
        && create.phase is FencingRollback;
    let same_dispatch = (create.dispatch_operation matches Some(id) && id@ == create.operation@)
        && (create.dispatch_origin matches Some(fence) && fence as int == create.origin as int);
    adopted == (rolling_back && create.detached_authority && same_dispatch)
}

pub open spec fn create_dispatch_clear_rule(
    status: SandboxStatus, kind: MajorOpKind, adopted_rollback: bool, allocation_dispatch: bool,
    home_dispatch: bool, clear: bool,
) -> bool {
    !clear == (sandbox_operation_owns_work(status, kind, true) && !adopted_rollback
        && (allocation_dispatch || home_dispatch))
}

pub open spec fn create_dispatch_plan_rule(
    create: &CreateRollback<'_>, allocation_dispatch: bool, home_dispatch: bool, plan: Option<bool>,
) -> bool {
    let live_dispatch = sandbox_operation_owns_work(create.status, create.kind, true)
        && (allocation_dispatch || home_dispatch);
    match plan {
        None => live_dispatch && adopted_create_rollback_rule(create, false),
        Some(adopted) => adopted_create_rollback_rule(create, adopted) && (!live_dispatch || adopted),
    }
}

pub open spec fn same_mint_dispatch(marker: MintMarker<'_>, debt_key: &str, prepared: bool) -> bool {
    match marker {
        MintMarker::Absent => !prepared,
        MintMarker::Key(key) => prepared && key@ == debt_key@,
        MintMarker::Invalid => false,
    }
}

pub open spec fn create_guard_clear_rule(facts: &CreateGuardFacts<'_>, clear: bool) -> bool {
    match facts.guard {
        GuardEvidence::Refused => !clear,
        GuardEvidence::Missing => clear == (facts.marker is Absent
            && (sandbox_operation_owns_work(facts.status, facts.kind, false)
                || facts.credential is Provided || facts.credential is Binding)),
        GuardEvidence::Stored { debt_key, status, prepared } => {
            let settled = status matches Some(status) && status@ == "settled"@;
            let pending = status matches Some(status) && status@ == "guard_pending"@;
            clear == (same_mint_dispatch(facts.marker, debt_key, prepared)
                && (settled || (pending && (prepared ==> facts.adopted_rollback))))
        },
    }
}

/// The record has one comparison. Only the expected one without other provider work has one reading of its retirement.
#[verifier::prophetic]
pub open spec fn operator_predecessor_answers<P, E, F: FnOnce(P, P) -> bool, G: FnOnce() -> Result<bool, E>>(
    current: P, expected: P, same: F, provision: bool, reuse_cleanup: bool, retiring: G,
) -> bool {
    &&& crate::rules::answers_one_result_for(same, current, expected)
    &&& same.ensures((current, expected), true) && !provision && !reuse_cleanup ==> crate::rules::answers_one_result(retiring)
}

}
