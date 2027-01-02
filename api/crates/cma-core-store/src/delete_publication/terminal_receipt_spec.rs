verus! {

pub open spec fn delete_receipt_subject_result(
    status: AgentStatus,
    deleted_at: Option<u64>,
    expected: DeleteReceiptIdentity<&str>,
    row: DeleteReceiptIdentity<Option<&str>>,
    result: bool,
) -> bool {
    result == (status is Deleted && deleted_at is Some
        && (row.agent matches Some(agent) && agent@ == expected.agent@)
        && (row.owner matches Some(owner) && owner@ == expected.owner@)
        && (row.sandbox matches Some(sandbox) && sandbox@ == expected.sandbox@)
        && (row.workspace matches Some(workspace) && workspace@ == expected.workspace@)
        && (row.worktree matches Some(worktree) && worktree@ == expected.worktree@))
}

pub open spec fn delete_receipt_marker_result(
    lease: &LeaseObservation,
    revision: u64,
    marker: DeleteReceiptMarker,
    result: bool,
) -> bool {
    result == (lease.kind is DeleteAgent && lease.phase is Executing
        && lease.id@.len() > 0 && 0 < lease.origin <= lease.fence
        && (marker.operation matches Some(operation) && operation@ == lease.id@)
        && (marker.write_fence matches Some(fence) && fence as int == lease.fence as int)
        && (marker.row_revision matches Some(row) && row as int == revision as int)
        && (marker.settled_revision matches Some(settled) && settled as int == revision as int))
}

pub open spec fn delete_receipt_next_result(
    evidence: DeleteReceiptEvidence,
    agent: &str,
    writer_fence: u64,
    result: DeleteReceiptNext,
) -> bool {
    let undispatched = evidence matches DeleteReceiptEvidence::Undispatched { fields } && fields == 1;
    let offline = evidence matches DeleteReceiptEvidence::Offline { fields, sandbox_fence }
        && fields == 2 && (sandbox_fence matches Some(fence) && fence > 0);
    let purged = evidence matches DeleteReceiptEvidence::Purged { fence, slot, operation: _ }
        && fence == writer_fence && slot@ == agent@;
    &&& (result is VerifyEmptyJournal <==> undispatched)
    &&& (result is Accept <==> offline)
    &&& (result is VerifyPurgeKey <==> purged)
    &&& (result matches DeleteReceiptNext::VerifyPurgeKey(key) ==>
        evidence matches DeleteReceiptEvidence::Purged { fence: _, slot: _, operation }
            && key@ == operation@)
}

}
