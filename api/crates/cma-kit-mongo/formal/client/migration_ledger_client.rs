use cma_kit_mongo::migration_ledger::{exact_fence_successor, reconcile_commit, validate_manifest, ReceiptField};

verus! {

pub fn check_manifest_completion(header: bool, completed: Option<bool>, receipt: ReceiptField) {
    let result = validate_manifest(header, completed, receipt);
    let ghost expected = if !header {
        Err("migration manifest checksum or shape drift")
    } else if completed.is_none() {
        Err("migration completion malformed")
    } else if completed == Some(true) && receipt is Present {
        Ok(true)
    } else if completed == Some(false) && receipt is Missing {
        Ok(false)
    } else {
        Err("migration completion receipt missing or premature")
    };
    assert(result == expected); // checks manifest_valid_rule with check_manifest_completion in migration_ledger::manifest_completion_requires_the_exact_receipt_shape
}

pub fn check_exact_fence(previous: i64, current: i64) {
    let result = exact_fence_successor(previous, current);
    assert(result == (previous < i64::MAX && current as int - previous as int == 1)); // checks exact_fence_successor_rule with check_exact_fence in migration_ledger::writer_fence_requires_the_immediate_successor
}

pub fn check_unknown_commit(observed: bool, error: u32) {
    let result = reconcile_commit(observed, error);
    assert(result == if observed { Ok(()) } else { Err(error) }); // checks commit_reconciliation_rule with check_unknown_commit in migration_ledger::unknown_commit_requires_matching_readback
}

}
