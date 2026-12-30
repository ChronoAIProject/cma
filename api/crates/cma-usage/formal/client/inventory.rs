use cma_usage::{
    inventory_advance, inventory_limit, inventory_resume, InventoryIndex,
    usage_export::EvidenceError,
};
use vstd::prelude::*;

verus! {

fn check_inventory_limit(limit: usize) {
    let accepted = inventory_limit(limit);
    assert(accepted <==> 1 <= limit <= 32); // checks inventory_limit_rule as export_inventory_limit with check_inventory_limit in usage_compatibility::inventory::allocated_inventory_checks_custody_before_resuming
    let top = inventory_limit(32);
    let above = inventory_limit(33);
    assert(top && !above);
}

fn check_inventory_resume() {
    let state = InventoryIndex {
        version: Some(1), issuer: Some("issuer"), registered: Some(7),
        unresolved: Some(7), complete: Some(false), after: Some("cursor"),
    };
    let next = inventory_resume(state, "issuer");
    assert(next == Ok(Some(("cursor", 7)))); // checks inventory_resume_rule as export_inventory_resume with check_inventory_resume in usage_compatibility::inventory::allocated_inventory_checks_custody_before_resuming
    let finished = inventory_resume(InventoryIndex {
        version: Some(1), issuer: Some("issuer"), registered: Some(7),
        unresolved: Some(7), complete: Some(true), after: None,
    }, "issuer");
    assert(finished == Ok(None));
    let invalid = inventory_resume(InventoryIndex {
        version: Some(1), issuer: Some("issuer"), registered: Some(7),
        unresolved: Some(6), complete: Some(true), after: None,
    }, "issuer");
    assert(invalid == Err(EvidenceError::Corrupt));
}

fn check_inventory_advance(count: i64) {
    let next = inventory_advance(count, true);
    assert(next matches Ok(value) ==> value as int == count as int + 1); // checks inventory_advance_rule as export_inventory_advance with check_inventory_advance in usage_compatibility::inventory::allocated_inventory_counts_only_retained_streams
    let good = inventory_advance(7, true);
    let refused = inventory_advance(7, false);
    let overflow = inventory_advance(i64::MAX, true);
    assert(good == Ok(8) && refused == Err(EvidenceError::Corrupt) && overflow == Err(EvidenceError::Corrupt));
}

}
