verus! {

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
