use cma_usage::budget::{parent_view_rules::stored_parent_view_is_valid, stored_parent_rules::{stored_parent_key_match_rule, ParentKey}};
use vstd::prelude::*;

verus! {

fn parent_view_refuses_a_present_raw_certificate_without_a_decoded_proof(
    key: &ParentKey<'_>, stored: &str,
)
    requires key.turn > 0, stored_parent_key_match_rule(key, Some(stored), true),
{
    let proof = 17_u8;
    let absent = stored_parent_view_is_valid(
        key, Some(stored), (None, None),
        || -> (good: bool) ensures good { true }, None::<&u8>,
        |_: &u8| -> (good: bool) ensures good { true },
        || -> (present: bool) ensures !present { false },
    );
    let raw_only = stored_parent_view_is_valid(
        key, Some(stored), (None, None),
        || -> (good: bool) ensures good { true }, None::<&u8>,
        |_: &u8| -> (good: bool) ensures good { true },
        || -> (present: bool) ensures present { true },
    );
    let decoded = stored_parent_view_is_valid(
        key, Some(stored), (None, None),
        || -> (good: bool) ensures good { true }, Some(&proof),
        |_: &u8| -> (good: bool) ensures good { true },
        || -> (present: bool) ensures present { true },
    );
    assert(absent); // checks stored_parent_view_rule as stored_parent_view_rule with parent_view_rules_client::parent_view_refuses_a_present_raw_certificate_without_a_decoded_proof in retained_parent_view::stored_parent_checks_only_the_selected_certification
    assert(!raw_only);
    assert(decoded);
}

}
