use cma_core_store::operation_rules::control_publication_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_lease_filter() {
    let fields = LeaseFields {
        id: Some(&1u8), kind: Some(&2u8), fence: Some(&3u8), owner: Some(&4u8),
        deadline: Some(&5u8), phase: Some(&6u8), admitted: None, expiry: 17,
    };
    let filter = lease_filter(fields);
    assert(filter is Some && filter->Some_0.minimum.2 == 17); // checks control_lease_filter_rule with control_publication_rules_client::check_lease_filter in control_publication_rules::control_lease_requires_all_fields_and_original_fence
    assert(filter->Some_0.origin.1 is Absent && filter->Some_0.minimum.0@ == "$gte"@);
    let missing = lease_filter(LeaseFields { owner: None, ..fields });
    assert(missing is None);
}

pub fn check_legacy_summary() {
    let invalid = legacy_summary(Some((&1u8, Some(false))));
    assert(invalid is Scan); // checks control_summary_rule with control_publication_rules_client::check_legacy_summary in control_publication_rules::control_history_scans_without_semantic_evidence
    let complete = legacy_summary(Some((&1u8, Some(true))));
    assert(complete == LegacySummary::<u8>::Use(&1u8));
    let absent = legacy_summary(None::<(&u8, Option<bool>)>);
    assert(absent is Scan);
}

pub fn check_legacy_tail() {
    let absent = legacy_tail(true, false, None, Some(&1u8), true);
    assert(absent is NoMatch); // checks control_tail_rule with control_publication_rules_client::check_legacy_tail in control_publication_rules::control_tail_requires_a_matching_head
    let read = legacy_tail(true, true, None, Some(&1u8), false);
    assert(read is ReadTail);
    let empty = legacy_tail::<u8>(true, true, Some(None), None, false);
    assert(empty is Verified);
    let mismatch = legacy_tail(true, true, Some(Some(&1u8)), Some(&2u8), false);
    assert(mismatch is NoMatch);
}

pub fn check_legacy_write() {
    let lost = legacy_write_step(true, Some(true), true, Some(0), false);
    assert(lost is Conflict); // checks control_legacy_write_rule with control_publication_rules_client::check_legacy_write in control_publication_rules::control_legacy_write_requires_guarded_row_before_history
    let matched = legacy_write_step(true, Some(true), true, Some(1), false);
    assert(matched is InsertHistory);
    let row_only = legacy_write_step(false, None, true, Some(1), false);
    assert(row_only is RowOnly);
}

pub fn check_control_capture_source() {
    let observed = &17u64;
    let earlier = &16u64;
    let source = control_capture_source(observed, earlier);
    assert(source == observed && source != earlier); // checks control_capture_source_rule with control_publication_rules_client::check_control_capture_source in control_publication_rules::control_history_captures_its_transaction_agent
}

}
