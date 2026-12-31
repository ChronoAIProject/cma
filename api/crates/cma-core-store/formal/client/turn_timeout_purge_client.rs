use cma_core_store::turn_timeout_purge::rules::{
    classify_row, decoded_row_matches, decoded_row_purgeable, purge_selector, RowDisposition, TimeoutShape,
};
use vstd::prelude::*;

verus! {

fn purge_selector_keeps_both_sandbox_addresses(sandbox: &str) {
    let general = purge_selector(sandbox);
    let example = purge_selector("sbx-a");
    assert(general.sandbox@ == sandbox@ && example.sandbox@ == "sbx-a"@ && example.disjunction@ == "$or"@ && example.mirrored_field@ == "sandbox_id"@ && example.retained_field@ == "record.sandbox_id"@); // checks turn_timeout_purge_selector_rule with turn_timeout_purge_client::purge_selector_keeps_both_sandbox_addresses in turn_timeout_purge::purge_read_checks_both_sandbox_addresses
}

fn purge_row_requires_matching_mirrors_and_exact_shape() {
    let absent = classify_row("sbx-a", Some("sbx-a"), Some("sbx-a"), TimeoutShape::Absent);
    let present = classify_row("sbx-a", Some("sbx-a"), Some("sbx-a"), TimeoutShape::Present);
    let invalid = classify_row("sbx-a", Some("sbx-a"), Some("sbx-a"), TimeoutShape::Invalid);
    let wrong_top = classify_row("sbx-a", Some("sbx-b"), Some("sbx-a"), TimeoutShape::Absent);
    let wrong_record = classify_row("sbx-a", Some("sbx-a"), Some("sbx-b"), TimeoutShape::Absent);
    let missing = classify_row("sbx-a", Some("sbx-a"), None, TimeoutShape::Absent);
    assert(absent is Allow && present is Decode && invalid is Refuse && wrong_top is Refuse && wrong_record is Refuse && missing is Refuse); // checks turn_timeout_purge_row_rule with turn_timeout_purge_client::purge_row_requires_matching_mirrors_and_exact_shape in turn_timeout_purge::purge_row_refuses_malformed_or_disagreeing_evidence
}

fn decoded_purge_agent_requires_original_sandbox_and_timeout(expected: &str, observed: &str) {
    let actual = decoded_row_matches(expected, observed, true);
    let same = decoded_row_matches("sbx-a", "sbx-a", true);
    let foreign = decoded_row_matches("sbx-a", "sbx-b", true);
    let absent = decoded_row_matches("sbx-a", "sbx-a", false);
    assert(actual == (expected@ == observed@) && same && !foreign && !absent); // checks turn_timeout_purge_decoded_rule with turn_timeout_purge_client::decoded_purge_agent_requires_original_sandbox_and_timeout in turn_timeout_purge::purge_decoded_agent_requires_sandbox_and_timeout
}

fn purge_waits_for_a_settled_timeout() {
    let settled = decoded_row_purgeable("sbx-a", "sbx-a", true, false);
    let open = decoded_row_purgeable("sbx-a", "sbx-a", true, true);
    let foreign = decoded_row_purgeable("sbx-a", "sbx-b", true, false);
    let absent = decoded_row_purgeable("sbx-a", "sbx-a", false, false);
    assert(settled && !open && !foreign && !absent); // checks turn_timeout_purge_settled_rule with turn_timeout_purge_client::purge_waits_for_a_settled_timeout in turn_timeout_purge::only_a_settled_timeout_of_the_same_agent_allows_the_purge
}

}
