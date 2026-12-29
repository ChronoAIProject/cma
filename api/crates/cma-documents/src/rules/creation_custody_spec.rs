verus! {
pub open spec fn creation_admission_result(deleted: bool, result: Result<(), DocumentError>) -> bool {
    result == if deleted { Err(DocumentError::NotFound) } else { Ok(()) }
}

pub open spec fn creation_inserted_result<T>(inserted: bool, view: T, result: Option<T>) -> bool {
    &&& (result == Some(view)) == inserted
    &&& (result is None) == !inserted
}

pub open spec fn creation_readback_result<T>(stored: Option<T>, result: Result<T, DocumentError>) -> bool {
    &&& (result == Err(DocumentError::Unavailable)) == (stored is None)
    &&& stored is Some ==> result == Ok(stored->Some_0)
}

pub open spec fn document_insert_result(write: Result<(), Option<i32>>, result: Result<bool, DocumentError>) -> bool {
    &&& (result == Ok(true)) == (write is Ok)
    &&& (result == Ok(false)) == (write == Err(Some(11_000)))
    &&& (result == Err(DocumentError::Unavailable)) == (write is Err && write != Err(Some(11_000)))
}

pub open spec fn document_replace_result(matched: u64, result: bool) -> bool {
    result == (matched == 1)
}

pub open spec fn transaction_insert_miss_result(duplicate: bool, unknown_commit: bool, result: bool) -> bool {
    result == (duplicate && !unknown_commit)
}

pub open spec fn quota_tombstone_result(stored_id: &str, stored_owner: &str, requested_id: &str, owner_hash: &str, result: Result<(), DocumentError>) -> bool {
    let same = stored_id@ == requested_id@ && stored_owner@ == owner_hash@;
    if same { result == Ok(()) } else { result == Err(DocumentError::NotFound) }
}

pub open spec fn deletion_writer_result(stored_owner: &str, expected_owner: &str, result: Result<(), DocumentError>) -> bool {
    result == if stored_owner@ == expected_owner@ { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn deletion_revision_bound_result(revision: u64, result: Result<(), DocumentError>) -> bool {
    result == if revision <= 9_223_372_036_854_775_807 { Ok(()) } else { Err(DocumentError::Capacity) }
}

pub open spec fn quota_tombstone_owner_result(stored_owner: &str, owner_hash: &str, result: Result<(), DocumentError>) -> bool {
    result == if stored_owner@ == owner_hash@ { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub open spec fn deletion_obligation_result(exact: bool, result: Result<(), DocumentError>) -> bool {
    result == if exact { Ok(()) } else { Err(DocumentError::Unavailable) }
}

pub open spec fn reclaim_slot_state_result(slot: Option<Result<(), DocumentError>>, result: Result<DocumentReclaimState, DocumentError>) -> bool {
    match result {
        Ok(DocumentReclaimState::Pending) => slot == Some(Ok(())),
        Ok(DocumentReclaimState::Released) => slot is None,
        Err(error) => slot == Some(Err(error)),
    }
}

pub open spec fn charge_parts_result(parts: Seq<Option<&str>>, result: Result<(&str, &str, &str), DocumentError>) -> bool {
    let complete = parts[0] is Some && parts[0]->Some_0@ == "object"@ && parts[1] is Some
        && parts[2] is Some && parts[3] is Some && parts[4] is None;
    &&& (result is Ok) == complete
    &&& complete ==> (result->Ok_0.0 == parts[1]->Some_0
        && result->Ok_0.1 == parts[2]->Some_0 && result->Ok_0.2 == parts[3]->Some_0)
    &&& !complete ==> result == Err(DocumentError::Corrupt)
}

pub open spec fn charge_row_result(exact: bool, result: Result<(), DocumentError>) -> bool {
    result == if exact { Ok(()) } else { Err(DocumentError::Corrupt) }
}
}
