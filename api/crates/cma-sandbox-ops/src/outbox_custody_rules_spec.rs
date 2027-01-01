verus! {

pub open spec fn custody_write_route_rule(
    status: OutboxStatus, kind: Option<&str>, caller_tx: bool, route: CustodyWriteRoute,
) -> bool {
    let custody = status is Settled && kind is Some
        && (kind.unwrap()@ == "credential_revoke"@ || kind.unwrap()@ == "home_storage_release"@);
    match route {
        CustodyWriteRoute::Ordinary => !custody,
        CustodyWriteRoute::CallerTransaction => custody && caller_tx,
        CustodyWriteRoute::StartCustody => custody && !caller_tx,
    }
}

pub open spec fn custody_parent_effect_rule(
    kind: CompensationDebtKind, invalid: bool, route: Result<CustodyParentEffect, CustodyInvalidPayload>,
) -> bool {
    match route {
        Err(CustodyInvalidPayload::Home) => invalid && kind is HomeStorageRelease,
        Err(CustodyInvalidPayload::Credential) => invalid && !(kind is HomeStorageRelease),
        Ok(CustodyParentEffect::Home) => !invalid && kind is HomeStorageRelease,
        Ok(CustodyParentEffect::Credential) => !invalid && !(kind is HomeStorageRelease),
    }
}

pub open spec fn custody_write_matched_rule(count: u64, applied: bool) -> bool {
    applied <==> count == 1
}

pub open spec fn custody_attempt_left_rule(attempt: usize, budget: usize, retry: bool) -> bool {
    retry <==> attempt as int + 1 < budget as int
}

pub open spec fn custody_commit_route_rule<E>(commit: CustodyCommit<E>, retry: bool, route: CustodyCommitRoute<E>) -> bool {
    match route {
        CustodyCommitRoute::Applied => commit is Confirmed,
        CustodyCommitRoute::Retry => commit is Retry && retry,
        CustodyCommitRoute::ReadBack(error) => commit == CustodyCommit::Unknown(error),
        CustodyCommitRoute::Fail(error) => commit == CustodyCommit::Failed(error)
            || (commit == CustodyCommit::Retry(error) && !retry),
    }
}

pub open spec fn custody_exact_readback_rule<E>(found: bool, error: E, result: Result<(), E>) -> bool {
    match result {
        Ok(()) => found,
        Err(original) => !found && original == error,
    }
}

pub open spec fn custody_abort_route_rule<E>(staged: CustodyStageAbort<E>, retry: bool, route: CustodyAbortRoute<E>) -> bool {
    match route {
        CustodyAbortRoute::Superseded => staged is NotCurrent || staged is Superseded,
        CustodyAbortRoute::Retry => staged is Transient && retry,
        CustodyAbortRoute::Fail(error) => staged == CustodyStageAbort::Failed(error)
            || (staged == CustodyStageAbort::Transient(error) && !retry),
    }
}

pub open spec fn custody_lineage_rule(issuance: bool, supplement: bool, lineage: bool) -> bool {
    !lineage <==> !issuance && !supplement
}

pub open spec fn custody_supplement_unlinked_rule(authorized: bool, unlinked: bool) -> bool {
    unlinked != authorized
}

}
