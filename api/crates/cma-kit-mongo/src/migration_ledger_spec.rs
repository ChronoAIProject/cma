verus! {

pub open spec fn completion_confirmed_rule(manifest_complete: bool, receipt_found: bool, result: Result<bool, &'static str>) -> bool {
    match result {
        Ok(confirmed) => confirmed == manifest_complete && (!confirmed || receipt_found),
        Err(text) => manifest_complete && !receipt_found && text == "completion receipt missing",
    }
}

pub open spec fn claim_allowed_rule(observation: ClaimObservation, result: Result<(), ClaimRefusal>) -> bool {
    match result {
        Ok(()) => matches!(observation, ClaimObservation::AbortBarrier { unsettled: false } | ClaimObservation::Manifest { complete: false }),
        Err(ClaimRefusal::Unsettled) => observation == ClaimObservation::AbortBarrier { unsettled: true },
        Err(ClaimRefusal::Completed) => observation == ClaimObservation::Manifest { complete: true },
    }
}

pub open spec fn manifest_valid_rule(
    header_matches: bool,
    completed: Option<bool>,
    receipt: ReceiptField,
    result: Result<bool, &'static str>,
) -> bool {
    match (header_matches, completed, receipt) {
        (false, _, _) => result == Err("migration manifest checksum or shape drift"),
        (true, None, _) => result == Err("migration completion malformed"),
        (true, Some(false), ReceiptField::Missing) => result == Ok(false),
        (true, Some(true), ReceiptField::Present) => result == Ok(true),
        _ => result == Err("migration completion receipt missing or premature"),
    }
}

pub open spec fn exact_fence_successor_rule(previous: i64, current: i64, result: bool) -> bool {
    result == (current as int == previous as int + 1)
}

pub open spec fn commit_reconciliation_rule<E>(receipt_matches: bool, unresolved: E, result: Result<(), E>) -> bool {
    result == if receipt_matches { Ok(()) } else { Err(unresolved) }
}

}
