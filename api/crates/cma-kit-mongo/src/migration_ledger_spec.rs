use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn migration_index_rule(ids: Seq<&str>, supplied: &str, result: Option<usize>) -> bool {
    match result {
        Some(index) => {
            &&& index < ids.len()
            &&& ids[index as int]@ == supplied@
            &&& forall |earlier: int| 0 <= earlier < index ==> (#[trigger] ids[earlier])@ != supplied@
        },
        None => forall |index: int| 0 <= index < ids.len() ==> (#[trigger] ids[index])@ != supplied@,
    }
}

pub open spec fn completion_confirmed_rule(manifest_complete: bool, receipt_found: bool, result: Result<bool, &'static str>) -> bool {
    match result {
        Ok(confirmed) => confirmed == manifest_complete && (!confirmed || receipt_found),
        Err(text) => manifest_complete && !receipt_found && text == "completion receipt missing",
    }
}

pub open spec fn claim_allowed_rule(observation: ClaimObservation, result: Result<(), ClaimRefusal>) -> bool {
    match observation {
        ClaimObservation::AbortBarrier { unsettled } =>
            result == if unsettled { Err(ClaimRefusal::Unsettled) } else { Ok(()) },
        ClaimObservation::Manifest { complete } =>
            result == if complete { Err(ClaimRefusal::Completed) } else { Ok(()) },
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
