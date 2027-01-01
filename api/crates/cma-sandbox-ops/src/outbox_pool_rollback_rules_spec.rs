verus! {

pub open spec fn rollback_guard_route_rule(status: OutboxStatus, route: RollbackGuardRoute) -> bool {
    match route {
        RollbackGuardRoute::Activate => status is GuardPending,
        RollbackGuardRoute::Settlement => status is Settled,
        RollbackGuardRoute::Pending => status is Pending || status is DeadLetter,
    }
}

pub open spec fn rollback_original_evidence_rule(evidence: &str, settled: Option<&str>) -> bool {
    let usable = evidence@.len() > 0 && evidence@ != "pool_claim_adopted"@;
    match settled {
        None => !usable,
        Some(selected) => usable && selected@ == evidence@,
    }
}

pub open spec fn rollback_guard_sandbox_rule(
    kind: CompensationDebtKind, actual: &str, requested: &str, admitted: bool,
) -> bool {
    admitted <==> kind is PoolClaimCleanup && actual@ == requested@
}

pub open spec fn rollback_guard_claim_rule(
    stored: RollbackGuardClaim<'_>, expected: RollbackGuardClaim<'_>, admitted: bool,
) -> bool {
    admitted <==> stored.key@ == expected.key@ && stored.name@ == expected.name@
}

pub open spec fn rollback_post_executing_rule(
    status: Option<&str>, lease: Option<RollbackLeaseObservation<'_>>,
    original: RollbackPostOrigin<'_>, executing: bool,
) -> bool {
    let live_phase = status is Some && status.unwrap()@ == "provisioning"@;
    executing <==> (live_phase && (match lease {
        None => false,
        Some(lease) => {
            let exact_phase = lease.phase is Some && lease.phase.unwrap()@ == "executing"@;
            let operation = match original.operation {
                Some(id) => id@.len() > 0 ==> lease.operation is Some && lease.operation.unwrap()@ == id@,
                None => true,
            };
            let fence = match original.fence {
                Some(fence) => fence > 0 ==> lease.admitted_fence == Some(fence) || lease.write_fence == Some(fence),
                None => true,
            };
            exact_phase && operation && fence
        }
    }))
}

pub open spec fn rollback_unsent_journal_rule(
    expected: RollbackClaimIdentity<'_>, original: RollbackPostOrigin<'_>,
    guard: Option<RollbackJournalGuard<'_>>, dispatch: Option<RollbackDispatchObservation<'_>>,
    qualified: bool,
) -> bool {
    qualified == match (original.operation, original.fence, guard, dispatch) {
        (Some(operation), Some(fence), Some(guard), Some(dispatch)) =>
            operation@.len() > 0 && fence > 0
            && guard.identity.debt_key@ == expected.debt_key@
            && guard.identity.claim_key@ == expected.claim_key@
            && guard.identity.pool@ == expected.pool@
            && guard.identity.normalized_claim@ == expected.normalized_claim@
            && guard.operation@ == operation@ && guard.fence as int == fence as int
            && dispatch.version == Some(1)
            && dispatch.origin.operation is Some && dispatch.origin.operation.unwrap()@ == operation@
            && dispatch.origin.fence == Some(fence),
        _ => false,
    }
}

pub open spec fn checkpoint_entry<'a>(field: &'static str, value: Option<&'a str>) -> Seq<(&'static str, &'a str)> {
    match value {
        Some(value) => seq![(field, value)],
        None => Seq::empty(),
    }
}

pub open spec fn pool_checkpoint_fields_rule<'a>(observed: PoolCheckpointFields<'a>, fields: Vec<(&'static str, &'a str)>) -> bool {
    fields@ =~= checkpoint_entry("payload.claim_uid", observed.claim_uid)
        + checkpoint_entry("payload.last_known_sandbox_name", observed.sandbox_name)
        + checkpoint_entry("payload.last_known_sandbox_uid", observed.sandbox_uid)
        + checkpoint_entry("payload.last_known_pvc_uid", observed.pvc_uid)
}

pub open spec fn rollback_checkpoint_required_rule(count: usize, write: bool) -> bool {
    !write <==> count == 0
}

pub open spec fn rollback_checkpoint_uid_rule(recorded: Option<&str>, observed: Option<&str>, allowed: bool) -> bool {
    allowed <==> recorded is None
        || (recorded is Some && observed is Some && recorded.unwrap()@ == observed.unwrap()@)
}

pub open spec fn rollback_journal_match_rule(count: u64, confirmed: bool) -> bool {
    confirmed <==> count == 1
}

pub open spec fn rollback_debt_kind_rule(kind: CompensationDebtKind, pool_claim: bool) -> bool {
    pool_claim <==> kind is PoolClaimCleanup
}

pub open spec fn rollback_settlement_key_rule(actual: &str, expected: &str, admitted: bool) -> bool {
    admitted <==> actual@ == expected@
}

pub open spec fn rollback_nonempty_uid_rule(observed: Option<&str>, uid: Option<&str>) -> bool {
    match uid {
        Some(uid) => uid@.len() > 0 && observed == Some(uid),
        None => observed is None || observed.unwrap()@.len() == 0,
    }
}

pub open spec fn rollback_evidence_uid_rule(evidence: &[u8], claim: &[u8], start: Option<usize>) -> bool {
    let absence = b"k8s-claim-absent:"@;
    let uid = b":uid:"@;
    let after_absence = evidence@.skip(absence.len() as int);
    let after_claim = after_absence.skip(claim@.len() as int);
    let offset = absence.len() + claim@.len() + uid.len();
    let recognized = crate::rules::prefix_matches(evidence@, absence)
        && crate::rules::prefix_matches(after_absence, claim@)
        && crate::rules::prefix_matches(after_claim, uid)
        && offset < evidence@.len();
    match start {
        Some(start) => recognized && start == offset,
        None => !recognized,
    }
}

pub open spec fn rollback_activation_commit_rule(state: &RollbackClaimGuardState, commit: bool) -> bool {
    commit <==> state is ActivatedPending
}

pub open spec fn rollback_parent_required_rule(prepared_refill: bool, required: bool) -> bool {
    required <==> !prepared_refill
}

}
