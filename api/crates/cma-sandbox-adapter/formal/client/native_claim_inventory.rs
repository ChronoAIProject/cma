use cma_sandbox_adapter::claim_inventory_policy::*;
use vstd::prelude::*;

verus! {

pub fn list_requires_the_actual_nonzero_list_mode() {
    let allowed = claim_inventory_list_allowed(false);
    let refused = claim_inventory_list_allowed(true);
    assert(allowed && !refused); // checks claim_inventory_list_allowed_rule with native_claim_inventory::list_requires_the_actual_nonzero_list_mode in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

pub fn checks_deployment_before_claim_parsing() {
    let owned = claim_inventory_label(Some("current"), "current");
    let foreign = claim_inventory_label(Some("other"), "current");
    let missing = claim_inventory_label(None, "current");
    assert(owned && !foreign && !missing); // checks claim_inventory_label_rule with native_claim_inventory::checks_deployment_before_claim_parsing in native_claim_inventory::claim_fixture_checks_original_request_and_deployment
}

pub fn checks_exact_annotation_byte_limit() {
    let limit = claim_inventory_annotation(131_072);
    let above = claim_inventory_annotation(131_073);
    assert(limit && !above); // checks claim_inventory_annotation_rule with native_claim_inventory::checks_exact_annotation_byte_limit in native_claim_inventory::claim_fixture_checks_original_request_and_deployment
}

pub fn checks_exact_inventory_snapshot() {
    proof {
        reveal_strlit("7");
        reveal_strlit("8");
        reveal_strlit("");
    }
    let first = inventory_snapshot_version(None, Some("7"));
    let same = inventory_snapshot_version(Some("7"), Some("7"));
    let changed = inventory_snapshot_version(Some("7"), Some("8"));
    let blank = inventory_snapshot_version(None, Some(""));
    let missing = inventory_snapshot_version(Some("7"), None);
    assert(first == Ok("7") && same == Ok("7") && changed == Err(InventoryPageError::VersionChanged) && blank == Err(InventoryPageError::MissingVersion) && missing == Err(InventoryPageError::MissingVersion)); // checks inventory_snapshot_version_rule with native_claim_inventory::checks_exact_inventory_snapshot in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

pub fn checks_only_nonempty_identity() {
    proof {
        reveal_strlit("uid");
        reveal_strlit("");
    }
    let observed = inventory_identity(Some("uid"));
    let empty = inventory_identity(Some(""));
    let absent = inventory_identity(None);
    assert(observed == Ok("uid") && empty == Err(InventoryPageError::MissingIdentity) && absent == Err(InventoryPageError::MissingIdentity)); // checks inventory_identity_rule with native_claim_inventory::checks_only_nonempty_identity in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

pub fn checks_uid_cardinality_and_duplicate_precedence() {
    let duplicate = inventory_registered_identity(false, 10_001);
    let limit = inventory_registered_identity(true, 10_000);
    let above = inventory_registered_identity(true, 10_001);
    assert(duplicate == Err(InventoryPageError::RepeatedIdentity) && limit == Ok(()) && above == Err(InventoryPageError::IdentityLimit)); // checks inventory_registered_identity_rule with native_claim_inventory::checks_uid_cardinality_and_duplicate_precedence in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

pub fn checks_exact_nonempty_token() {
    proof {
        reveal_strlit("token");
        reveal_strlit("");
    }
    let retained = inventory_continuation(Some("token"));
    let empty = inventory_continuation(Some(""));
    let absent = inventory_continuation(None);
    assert(retained == Some("token") && empty.is_none() && absent.is_none()); // checks inventory_continuation_rule with native_claim_inventory::checks_exact_nonempty_token in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

pub fn checks_exact_token_byte_limit() {
    let limit = inventory_token_length(16_384);
    let above = inventory_token_length(16_385);
    assert(limit && !above); // checks inventory_token_length_rule with native_claim_inventory::checks_exact_token_byte_limit in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

pub fn checks_no_continued_hundredth_page() {
    let previous = inventory_next_page(true, 99);
    let hundredth = inventory_next_page(true, 100);
    let repeats = inventory_next_page(false, 100);
    assert(previous == Ok(()) && hundredth == Err(InventoryPageError::PageLimit) && repeats == Err(InventoryPageError::ContinuationDidNotAdvance)); // checks inventory_next_page_rule with native_claim_inventory::checks_no_continued_hundredth_page in native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
}

}
