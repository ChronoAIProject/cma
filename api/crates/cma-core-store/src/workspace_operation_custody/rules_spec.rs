verus! {

pub open spec fn stored_lease_rule(lease: NumberedLease<'_>, expected: MajorOpKind, valid: bool) -> bool {
    valid <==> {
        &&& lease.kind == expected
        &&& lease.operation@.len() > 0
        &&& lease.owner@.len() > 0
        &&& 0 < lease.origin <= lease.fence
    }
}

pub open spec fn acquired_lease_rule(stored: NumberedLease<'_>, acquired: NumberedLease<'_>, same: bool) -> bool {
    same <==> {
        &&& stored.operation@ == acquired.operation@
        &&& stored.kind == acquired.kind
        &&& stored.owner@ == acquired.owner@
        &&& stored.fence == acquired.fence
        &&& stored.origin == acquired.origin
    }
}

pub open spec fn claimable_operation_rule(lease: Option<()>, unclaimed: bool, claimable: bool) -> bool {
    claimable <==> (lease is None ==> unclaimed)
}

pub open spec fn removal_settlement_rule(status: WorkspaceStatus, kind: MajorOpKind, settles: bool) -> bool {
    settles <==> status is Removing && kind is RemoveWorkspace
}

pub open spec fn offline_settlement_rule(removal: OfflineRemoval<'_>, settles: bool) -> bool {
    settles <==> {
        &&& removal.parent_status is Paused
        &&& removal.parent_runtime is None
        &&& removal.sandbox@ == removal.parent@
        &&& removal.owner@ == removal.parent_owner@
        &&& removal.status is Removing
        &&& removal.kind is RemoveWorkspace
    }
}

pub open spec fn removal_directory_rule(name_is_valid: bool, path: &str, expected: &str, admitted: bool) -> bool {
    admitted <==> name_is_valid && path@ == expected@
}

/// Another member can take the custody over from its end on.
pub open spec fn custody_has_ended(until: i64, now: int) -> bool {
    until <= now
}

pub open spec fn initial_lease_rule(admitted_at_ms: i64, until: i64) -> bool {
    forall |now: int| #[trigger] custody_has_ended(until, now) <==> admitted_at_ms <= now
}

pub open spec fn removal_write_answer_rule<E>(write: Result<TransitionOutcome, E>, result: RemovalWrite<E>) -> bool {
    match write {
        Ok(TransitionOutcome::Applied) => result == RemovalWrite::Applied,
        Ok(TransitionOutcome::Superseded | TransitionOutcome::StaleFence) => result == RemovalWrite::Conflict,
        Err(error) => result == RemovalWrite::Failed(error),
    }
}

}
