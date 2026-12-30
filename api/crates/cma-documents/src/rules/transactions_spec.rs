verus! {
pub open spec fn commit_action_result<T>(state: CommitState, uncertain: UncertainCommit, staged: T, result: Result<CommitAction<T>, DocumentError>) -> bool {
    let reconciliation = state is Unknown && uncertain is Reconcile;
    &&& (result == Ok(CommitAction::Return(staged))) == (state is Committed)
    &&& (result == Ok(CommitAction::Retry)) == (state is Retry)
    &&& (result == Ok(CommitAction::Reconcile)) == reconciliation
    &&& (result == Err(DocumentError::Unavailable)) == (state is Failed || (state is Unknown && !reconciliation))
}

pub open spec fn authority_replaced_result(matched: u64, result: Result<(), DocumentError>) -> bool {
    result == if matched == 1 { Ok(()) } else { Err(DocumentError::Conflict) }
}

pub open spec fn publication_cas_result(matched: u64, result: bool) -> bool {
    result == (matched > 0)
}

pub open spec fn deletion_slot_result(documents: u64, result: Result<(), DocumentError>) -> bool {
    &&& (result == Ok(())) == (documents > 0)
    &&& (result == Err(DocumentError::Corrupt)) == (documents == 0)
}

pub open spec fn enable_generations_result(enabled: bool, stored: Result<bool, DocumentError>, result: Result<bool, DocumentError>) -> bool {
    &&& (result == Ok(true)) == (enabled && stored == Ok(false))
    &&& (result == Ok(false)) == (!enabled || stored == Ok(true))
    &&& match result {
        Err(error) => enabled && stored == Err(error),
        _ => !enabled || stored is Ok,
    }
}

pub open spec fn settlement_binding_result(current: SettlementBinding, claim: SettlementBinding, result: Result<(), DocumentError>) -> bool {
    let installed = current.activation@ == claim.activation@ && current.inventory@ == claim.inventory@;
    let physical = current.namespace@ == claim.namespace@ && current.bound_at_millis == claim.bound_at_millis;
    result == if installed && physical { Ok(()) } else { Err(DocumentError::Conflict) }
}

pub open spec fn document_debit_result(planned: i64, deleted: Option<u64>, result: Result<(), DocumentError>) -> bool {
    let authorized = (planned == 1 && deleted == Some(1)) || (planned != 1 && deleted is None);
    result == if authorized { Ok(()) } else { Err(DocumentError::Corrupt) }
}
}
