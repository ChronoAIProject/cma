use cma_core_store::command_reconcile_heads::{
    coordinate, head_identity, optional_coordinate, placement_parent, plan_head_scan,
    working_without_approval, ApprovalField, HeadScan, StoredCoordinate,
};
use vstd::prelude::*;

verus! {
    fn check_scan_bound(count: usize, maximum: usize) {
        let refused = plan_head_scan(51, 50);
        assert(refused == HeadScan::TooMany); // checks reconcile_scan_rule with command_reconcile_heads_client::check_scan_bound in command_reconcile_heads::empty_and_oversized_head_requests_need_no_database
        let allowed = plan_head_scan(50, 50);
        assert(allowed == HeadScan::Read);
        let empty = plan_head_scan(0, 50);
        assert(empty == HeadScan::Empty);
        let result = plan_head_scan(count, maximum);
        assert((result == HeadScan::Read) == (0 < count && count <= maximum));
    }

    fn check_identity(id: &str, observed: Option<i64>, expected: i64) {
        proof! { reveal_strlit("agt_a"); }
        let wrong = head_identity("agt_a", Some(2), 1);
        assert(wrong.is_none()); // checks reconcile_identity_rule with command_reconcile_heads_client::check_identity in command_reconcile_heads::missing_wrong_typed_negative_or_unknown_fields_cannot_skip_reconciliation
        let current = head_identity("agt_a", Some(1), 1);
        assert(current == Some("agt_a"));
        let result = head_identity(id, observed, expected);
        assert(result.is_some() == (id@.len() > 0 && observed == Some(expected)));
        if let Some(actual) = result {
            assert(actual == id);
        }
    }

    fn check_coordinate(value: Option<i64>) {
        let negative = coordinate(Some(-1));
        assert(negative.is_none()); // checks reconcile_coordinate_rule with command_reconcile_heads_client::check_coordinate in command_reconcile_heads::missing_wrong_typed_negative_or_unknown_fields_cannot_skip_reconciliation
        let zero = coordinate(Some(0));
        assert(zero == Some(0));
        let result = coordinate(value);
        if let Some(number) = result {
            assert(value == Some(number as i64));
        } else {
            assert(value.is_none() || value.unwrap() < 0);
        }
    }

    fn check_optional_coordinate(value: StoredCoordinate) {
        let malformed = optional_coordinate(StoredCoordinate::Invalid);
        assert(malformed.is_none()); // checks reconcile_optional_coordinate_rule with command_reconcile_heads_client::check_optional_coordinate in command_reconcile_heads::projection_accepts_known_statuses_and_explicit_null_optional_fields
        let absent = optional_coordinate(StoredCoordinate::Absent);
        assert(absent == Some(None));
        let present = optional_coordinate(StoredCoordinate::Integer(7));
        assert(present == Some(Some(7)));
        let result = optional_coordinate(value);
        assert((result == Some(None)) == matches!(value, StoredCoordinate::Absent));
    }

    fn check_placement(parent: &str, stored: Option<&str>, observed: Option<u64>, shard: u64) {
        proof! { reveal_strlit("sbx_a"); }
        let wrong = placement_parent("sbx_a", Some("sbx_a"), Some(4), 3);
        assert(wrong.is_none()); // checks reconcile_parent_rule with command_reconcile_heads_client::check_placement in command_reconcile_heads::placement_hint_requires_matching_parent_and_shard
        let matched = placement_parent("sbx_a", Some("sbx_a"), Some(3), 3);
        assert(matched == Some("sbx_a"));
        let result = placement_parent(parent, stored, observed, shard);
        if let Some(id) = result {
            assert(stored.is_some() && stored.unwrap()@ == id@ && observed == Some(shard));
        }
        assert(result.is_some() == (parent@.len() > 0 && stored.is_some() && stored.unwrap()@ == parent@ && observed == Some(shard)));
    }

    fn check_approval_hint(working: bool, approval: ApprovalField) {
        let with_approval = working_without_approval(true, ApprovalField::Present);
        assert(!with_approval); // checks reconcile_approval_rule with command_reconcile_heads_client::check_approval_hint in command_reconcile_heads::external_approval_and_native_waits_require_immediate_reconciliation
        let ordinary = working_without_approval(true, ApprovalField::Absent);
        assert(ordinary);
        let paused = working_without_approval(false, ApprovalField::Absent);
        assert(!paused);
        let result = working_without_approval(working, approval);
        assert(result == (working && matches!(approval, ApprovalField::Absent)));
    }
}
