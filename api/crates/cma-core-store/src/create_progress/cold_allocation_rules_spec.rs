verus! {

#[verifier::prophetic]
pub open spec fn unbound_route_rule<F: FnOnce() -> bool>(
    phase: OpExecPhase, owner_epoch: u64, dispatch_is_valid: F, route: UnboundRoute,
) -> bool {
    match route {
        UnboundRoute::Executing => phase is Executing,
        UnboundRoute::Rollback => phase is FencingRollback && owner_epoch != 0 && dispatch_is_valid.ensures((), true),
        UnboundRoute::Refuse => phase is FencingRollback
            && (owner_epoch == 0 || dispatch_is_valid.ensures((), false)),
    }
}

pub open spec fn allocation_read_rule(owner_epoch: u64, phase: OpExecPhase, read: bool) -> bool {
    read <==> owner_epoch != 0 && phase is Executing
}

/// Each pair is either the same or not.
#[verifier::prophetic]
pub open spec fn single_answer<D, F: Fn(D, D) -> bool>(same: F) -> bool {
    forall|a: D, b: D| !(#[trigger] same.ensures((a, b), true) && #[trigger] same.ensures((a, b), false))
}

#[verifier::prophetic]
pub open spec fn cold_allocation_rule<D, F: Fn(D, D) -> bool>(
    stored: StoredMarker<D>, plain: D, journaled: D, same: F, allocation: Result<ColdAllocation, ()>,
) -> bool {
    match stored {
        StoredMarker::Missing => allocation == Ok::<_, ()>(ColdAllocation::Undispatched),
        StoredMarker::Document(marker) => match allocation {
            Ok(ColdAllocation::Undispatched) => false,
            Ok(ColdAllocation::Recorded) => same.ensures((marker, plain), true) || same.ensures((marker, journaled), true),
            Err(()) => same.ensures((marker, plain), false) && same.ensures((marker, journaled), false),
        },
        StoredMarker::Other => allocation is Err,
    }
}

pub open spec fn first_send_rule(observed: Option<ColdAllocation>, open: bool) -> bool {
    open <==> observed == Some(ColdAllocation::Undispatched)
}

pub open spec fn recorded_send_rule(observed: Option<ColdAllocation>, recorded: bool) -> bool {
    recorded <==> observed == Some(ColdAllocation::Recorded)
}

pub open spec fn claim_absent_rule(lease_exists: bool, debt_exists: Option<bool>, absent: bool) -> bool {
    absent <==> !lease_exists && debt_exists == Some(false)
}

pub open spec fn claim_guard_read_rule(kind: MajorOpKind, phase: OpExecPhase, read: bool) -> bool {
    read <==> kind is ProvisionSandbox && phase is FencingRollback
}

#[verifier::prophetic]
pub open spec fn claim_finality_rule<D, F: FnOnce(D, D) -> bool>(
    marker: Option<D>, journaled: D, same: F, pre_upgrade: bool, post: Option<ClaimPost<'_>>,
    finality: ClaimFinality<&str>,
) -> bool {
    match post {
        None => match finality {
            ClaimFinality::Unsent => !pre_upgrade
                && (marker matches Some(stored) && same.ensures((stored, journaled), true)),
            ClaimFinality::Ambiguous => pre_upgrade || marker is None
                || (marker matches Some(stored) && same.ensures((stored, journaled), false)),
            _ => false,
        },
        Some(post) => if post.refused == Some(true) {
            finality is Refused
        } else {
            match post.claim_uid {
                Some(uid) if uid@.len() > 0 => finality matches ClaimFinality::Observed { claim_uid } && claim_uid@ == uid@,
                _ => finality is Ambiguous,
            }
        },
    }
}

pub open spec fn cleanup_owner_rule(cleanup: CleanupOwner<'_>, claim_key: &str, sandbox_id: &str, own: bool) -> bool {
    own <==> cleanup.claim_key@ == claim_key@ && cleanup.sandbox_id@ == sandbox_id@ && !cleanup.is_prepared_refill
}

pub open spec fn debt_origin_rule(owner: &str, operation_id: &str, origin_fence: u64, valid: bool) -> bool {
    valid <==> owner@.len() > 0 && operation_id@.len() > 0 && origin_fence != 0
}

pub open spec fn absence_is_certified(finality: ClaimFinality<&str>, absent_uid: Option<String>) -> bool {
    match finality {
        ClaimFinality::Unsent | ClaimFinality::Refused => true,
        ClaimFinality::Observed { claim_uid } => absent_uid matches Some(absent) && absent@ == claim_uid@,
        ClaimFinality::Ambiguous => absent_uid matches Some(absent) && absent@.len() > 0,
    }
}

#[verifier::prophetic]
pub open spec fn claim_absence_rule<E, F: FnOnce(E) -> Option<String>>(
    settlement: GuardSettlement<E>, finality: ClaimFinality<&str>, absent_uid: F, absence: ClaimAbsence,
) -> bool {
    &&& absence.notify == (settlement is Pending || settlement is ActivatedPending)
    &&& match settlement {
        GuardSettlement::Settled(evidence) => exists|uid: Option<String>| #[trigger] absent_uid.ensures((evidence,), uid)
            && absence.certified == absence_is_certified(finality, uid),
        _ => !absence.certified,
    }
}

}
