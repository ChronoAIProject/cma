use crate::removal::removal_cascade_result;

verus! {

pub open spec fn removal_budget_sample_result<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    match result {
        Some(budget) => observed == Ok(budget),
        None => observed is Err,
    }
}

pub open spec fn removal_binding_read_result<E>(present: bool, observed: Result<bool, E>, result: Option<bool>) -> bool {
    match result {
        Some(affirmative) => present && (affirmative <==> observed == Ok(true)),
        None => !present,
    }
}

pub open spec fn removal_memory_offline_result<E>(observed: RemovalOfflineObservation<E>, result: Result<bool, E>) -> bool {
    match observed {
        RemovalOfflineObservation::Workspace(status) => result matches Ok(removed) && (removed <==> status is Removed),
        RemovalOfflineObservation::ParentNotReady => result matches Ok(removed) && !removed,
        RemovalOfflineObservation::Error(error) => result == Err(error),
    }
}

pub open spec fn removal_offline_effect_result<T>(status: WorkspaceStatus, effect: Option<T>, result: Option<T>) -> bool {
    (status is Removing ==> result == effect) && (!(status is Removing) ==> result is None)
}

pub open spec fn workspace_memory_pin_result(kind: MajorOpKind, target_allowed: bool, action: WorkspaceMemoryPin) -> bool {
    match action {
        WorkspaceMemoryPin::Conflict => !target_allowed,
        WorkspaceMemoryPin::InspectRemovalVictims => target_allowed && kind is RemoveWorkspace,
        WorkspaceMemoryPin::Pin => target_allowed && !(kind is RemoveWorkspace),
    }
}

#[verifier::prophetic]
pub open spec fn memory_removal_parent_comparison_one_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    locked: Option<&'a P>, captured: &'a P, same: F,
) -> bool {
    locked matches Some(observed) ==> {
        let pair = (observed, captured);
        &&& same.requires(pair)
        &&& same.ensures(pair, *observed == *captured)
        &&& forall |first: bool, second: bool|
            #[trigger] same.ensures(pair, first) && #[trigger] same.ensures(pair, second) ==> first == second
    }
}

pub open spec fn memory_removal_locked_parent_result<P>(
    locked: Option<&P>, captured: &P, matched: bool,
) -> bool {
    match locked {
        Some(observed) => matched <==> *observed == *captured,
        None => !matched,
    }
}

pub open spec fn removal_cascade_in_phase_result(
    victims_match: bool, terminal: bool, phase: OpExecPhase, action: RemovalCascade,
) -> bool {
    removal_cascade_result(victims_match, terminal, phase is FencingRollback, action)
}

#[verifier::prophetic]
pub open spec fn memory_removal_publication_reader_ready<F: FnOnce() -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, now: i64, deadline: i64, terminal: F,
) -> bool {
    (kind is RemoveWorkspace && (phase is FencingRollback || now < deadline)) ==> {
        &&& terminal.requires(())
        &&& forall |first: bool, second: bool|
            #[trigger] terminal.ensures((), first) && #[trigger] terminal.ensures((), second)
                ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn memory_removal_publication_result<F: FnOnce() -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, now: i64, deadline: i64, terminal: F, allowed: bool,
) -> bool {
    allowed <==> kind is RemoveWorkspace && (phase is FencingRollback || now < deadline)
        && (exists |answer: bool| #[trigger] terminal.ensures((), answer) && answer)
}

}
