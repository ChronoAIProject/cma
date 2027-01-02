verus! {

pub open spec fn memory_initialization_reconcile_result<U,P,T,E>(observed: MemoryReconcileObservation<'_,U,P,T,E>, next: MemoryReconcileNext<U,P,T,E>) -> bool {
    match observed {
        MemoryReconcileObservation::Pin(None) => next is Continue,
        MemoryReconcileObservation::Pin(Some(pin)) => next == MemoryReconcileNext::ReadParent(pin),
        MemoryReconcileObservation::Parent { pin, owner, parent } => match parent {
            Some((actual, status, parent)) if actual@ == owner@ => {
                if status is Retiring || status is Retired { next is Continue } else { next == MemoryReconcileNext::CheckTarget { pin, parent } }
            },
            _ => next is Conflict,
        },
        MemoryReconcileObservation::Target(Ok(target)) => next == MemoryReconcileNext::Compare(Some(target)),
        MemoryReconcileObservation::Target(Err(MemoryReconcileTargetError::Conflict)) => next == MemoryReconcileNext::Compare(None),
        MemoryReconcileObservation::Target(Err(MemoryReconcileTargetError::Other(error))) => next == MemoryReconcileNext::Error(error),
    }
}

pub open spec fn memory_workspace_claim_route_result<T>(kind: Option<MajorOpKind>, effect: Option<T>, route: MemoryClaimRoute<T>) -> bool {
    match (kind, effect) {
        (Some(MajorOpKind::CreateWorkspace), effect) => route == MemoryClaimRoute::Create(effect),
        (Some(_), Some(effect)) => route == MemoryClaimRoute::Remove(effect),
        _ => route is Decline,
    }
}

pub open spec fn memory_numbered_expiry_result(expiry: i64, value: Option<u64>) -> bool {
    if expiry < 0 { value is None } else { value == Some(expiry as u64) }
}

#[verifier::prophetic]
pub open spec fn memory_workspace_expectation_bound<W,F: FnOnce(W,W) -> bool>(expected: Option<W>, current: W, same: F) -> bool {
    expected matches Some(expected) ==> {
        &&& same.requires((expected,current))
        &&& forall|first:bool,second:bool| #[trigger] same.ensures((expected,current),first) && #[trigger] same.ensures((expected,current),second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn memory_workspace_expectation_result<W,F: FnOnce(W,W) -> bool>(expected: Option<W>, current: W, same:F, agrees:bool) -> bool {
    match expected {
        None => agrees,
        Some(expected) => same.ensures((expected,current),agrees),
    }
}

pub open spec fn memory_timestamp_millis_result(seconds: Option<u64>, value: Option<i64>) -> bool {
    let representable = (seconds matches Some(seconds) && (seconds as int) * 1_000 <= i64::MAX as int);
    &&& (value is Some <==> representable)
    &&& (value matches Some(value) ==> (seconds matches Some(seconds) && value as int == seconds as int * 1_000))
}

pub open spec fn memory_expiry_write_result<T>(phase: Option<OpExecPhase>, effect: Option<T>, write: Option<(T,OpExecPhase)>) -> bool {
    match (phase, effect) {
        (Some(phase), Some(effect)) => write == Some((effect, phase)),
        _ => write is None,
    }
}

pub open spec fn memory_ready_commit_result<C,E>(normalized: Result<(),E>, stored: Option<C>, commit: Result<C,MemoryReadyCommitError<E>>) -> bool {
    match (normalized, stored) {
        (Err(error), _) => commit == Err(MemoryReadyCommitError::Invalid(error)),
        (Ok(()), Some(stored)) => commit == Ok(stored),
        (Ok(()), None) => commit == Err(MemoryReadyCommitError::Missing),
    }
}

pub open spec fn memory_discard_write_result<W,T,E>(published: Result<W,E>, effect: T, operation: &str, fence: u64, result: Result<(W,T,&str,u64),E>) -> bool {
    match published {
        Ok(workspace) => result == Ok((workspace, effect, operation, fence)),
        Err(error) => result == Err(error),
    }
}

pub open spec fn lifecycle_workspace_child_result(child: LifecycleWorkspaceChild<'_>, allowed: bool) -> bool {
    allowed <==> child.parent_owner@ == child.child_owner@
        && child.parent_id@ == child.child_parent@
        && child.profile_slot is Some
        && child.profile_matches
        && (child.status is Preparing || child.status is Ready)
        && !child.failed && !child.removed
}

pub open spec fn lifecycle_workspace_deferral_result(lifecycle: bool, child: bool, status: WorkspaceStatus, recovery: bool, credential: bool, runtime: bool, deferred: bool) -> bool {
    deferred <==> lifecycle && child && status is Preparing && !recovery && (!credential || !runtime)
}

}
