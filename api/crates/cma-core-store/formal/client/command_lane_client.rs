use cma_core_store::command_lane::{
    decode_counters, destructive_settlement, encode_counters, invalid_counters, lane_header_matches,
    valid_lane_lease, DestructiveKind, LaneLeaseFacts, SettlementLease, SettlementStatus,
    SettlementVerdict,
};
use vstd::prelude::*;

verus! {
    fn check_invalid_counters(last: Option<i64>, next: Option<i64>) {
        let absent = invalid_counters(Some(3), None);
        assert(!absent); // checks invalid_lane_counters_rule with command_lane_client::check_invalid_counters in command_lane::lane_counters_preserve_missing_fence_default_and_diagnostic_kind
        let below = invalid_counters(Some(3), Some(0));
        assert(below);
        let actual = invalid_counters(last, next);
        assert(actual == (last.is_some() && last.unwrap() <= 0 || next.is_some() && next.unwrap() <= 0));
    }

    fn check_lane_counters(last: i64, next: Option<i64>) {
        let legacy = decode_counters(3, None);
        assert(legacy == Some((3, 1))); // checks lane_counters_rule with command_lane_client::check_lane_counters in command_lane::lane_counters_preserve_missing_fence_default_and_diagnostic_kind
        let invalid = decode_counters(3, Some(0));
        assert(invalid.is_none());
        let actual = decode_counters(last, next);
        if let Some((order, fence)) = actual {
            assert(order as int == last as int && fence as int == next.unwrap_or(1) as int);
            assert(order > 0 && fence > 0);
        } else {
            assert(last < 1 || next.is_some() && next.unwrap() < 1);
        }
    }

    fn check_lane_encoding(last: u64, next: u64) {
        let overflow = encode_counters(4, 9_223_372_036_854_775_808u64);
        assert(overflow.is_none()); // checks lane_encoding_rule with command_lane_client::check_lane_encoding in command_lane::lane_write_preserves_signed_keys_and_refuses_out_of_range_counts
        let encoded = encode_counters(4, 7);
        assert(encoded == Some((4, 7)));
        let actual = encode_counters(last, next);
        assert(actual.is_some() == (last <= i64::MAX as u64 && next <= i64::MAX as u64));
        if let Some((order, fence)) = actual {
            assert(order as int == last as int && fence as int == next as int);
        }
    }

    fn check_lane_header(observed: Option<&str>, requested: &str, seen_version: Option<i64>, version: i64) {
        proof! { reveal_strlit("agt_other"); reveal_strlit("agt_lane"); }
        let other = lane_header_matches(Some("agt_other"), "agt_lane", Some(1), 1);
        assert(!other); // checks lane_header_rule with command_lane_client::check_lane_header in command_lane::lane_requires_the_exact_identity_and_schema
        let accepted = lane_header_matches(Some("agt_lane"), "agt_lane", Some(1), 1);
        assert(accepted);
        let actual = lane_header_matches(observed, requested, seen_version, version);
        assert(actual == (observed.is_some() && observed.unwrap()@ == requested@ && seen_version == Some(version)));
    }

    fn check_lane_lease(lease: LaneLeaseFacts<'_>, agent_id: &str, next_fence: u64) {
        let equal = LaneLeaseFacts { retained_agent_id: "agt_lane", fence: 7, expiry_valid: true };
        let stale = valid_lane_lease(equal, "agt_lane", 7);
        assert(!stale); // checks lane_lease_rule with command_lane_client::check_lane_lease in command_lane::lease_requires_the_lane_agent_a_prior_fence_and_valid_expiry
        let prior = LaneLeaseFacts { retained_agent_id: "agt_lane", fence: 6, expiry_valid: true };
        let admitted = valid_lane_lease(prior, "agt_lane", 7);
        assert(admitted);
        let ghost id = lease.retained_agent_id;
        let fence = lease.fence;
        let expiry_valid = lease.expiry_valid;
        let actual = valid_lane_lease(lease, agent_id, next_fence);
        assert(actual == (id@ == agent_id@ && expiry_valid && fence > 0 && fence < next_fence));
    }

    fn check_destructive_settlement(id: &str, lease: SettlementLease<'_>, status: Option<SettlementStatus>) {
        proof! { reveal_strlit("op_current"); }
        let stop = SettlementLease::Current { stored_op_id: "op_current", kind: DestructiveKind::Stop };
        let wrong_status = destructive_settlement("op_current", stop, Some(SettlementStatus::Deleting));
        assert(wrong_status == SettlementVerdict::Stale); // checks destructive_settlement_rule with command_lane_client::check_destructive_settlement in command_lane::destructive_settlement_requires_matching_authority_and_preserves_refusals
        let admissible = destructive_settlement("op_current", stop, Some(SettlementStatus::Stopping));
        assert(admissible == SettlementVerdict::Allowed);
        let missing = destructive_settlement("op_current", SettlementLease::Missing, None);
        assert(missing == SettlementVerdict::Stale);
        let corrupt = destructive_settlement("op_current", stop, None);
        assert(corrupt == SettlementVerdict::Corrupt);

        let actual = destructive_settlement(id, lease, status);
        match (lease, status) {
            (SettlementLease::Current { stored_op_id, kind }, Some(state)) => {
                if let SettlementVerdict::Allowed = actual {
                    assert(id@.len() > 0 && stored_op_id@ == id@);
                    match kind {
                        DestructiveKind::Stop => assert(matches!(state, SettlementStatus::Stopping | SettlementStatus::Stopped)),
                        DestructiveKind::Delete => assert(matches!(state, SettlementStatus::Deleting | SettlementStatus::Deleted)),
                        DestructiveKind::Other => assert(false),
                    }
                }
            }
            (SettlementLease::Missing, _) => assert(actual == SettlementVerdict::Stale),
            (SettlementLease::Malformed, _) | (SettlementLease::Current { .. }, None) =>
                assert(actual == SettlementVerdict::Corrupt),
        }
    }
}
