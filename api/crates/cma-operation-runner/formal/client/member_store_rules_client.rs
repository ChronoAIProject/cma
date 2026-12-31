use cma_operation_runner::agent_ownership::{
    member_store_rules::{
        heartbeat_budget_ms, heartbeat_has_ended, heartbeat_match, heartbeat_read_ns,
        live_remaining_ms, member_change, member_expiry, member_serves, owned_lease_ms, readback_expiry, renewal_proof,
        unreadable_member, write_ends_first, HeartbeatMatch, HeartbeatValue, MemberExpiry, RenewalProof,
        UnreadableMember,
    },
};

verus! {

pub fn check_heartbeat_write() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let drain = member_change(true);
    let renew = member_change(false);
    assert(drain is Withdraw && renew is Renew); // checks member_change_result with check_heartbeat_write in member_store_rules::only_a_draining_heartbeat_withdraws_the_member
    let budget = heartbeat_budget_ms(251);
    let margin = heartbeat_budget_ms(250);
    assert(budget == Some(1i64) && margin is None); // checks heartbeat_budget_result with check_heartbeat_write in member_store_rules::a_heartbeat_keeps_the_response_margin
    let short = heartbeat_read_ns(7_000_001);
    let long = heartbeat_read_ns(9_000_000_000);
    let none = heartbeat_read_ns(999_999);
    assert(short == Some(7_000_001u64) && long == Some(3_000_000_000u64) && none is None); // checks heartbeat_read_result with check_heartbeat_write in member_store_rules::a_heartbeat_read_lasts_at_most_one_interval
    let miss = heartbeat_match(HeartbeatValue::Null, "a");
    let applied = heartbeat_match(HeartbeatValue::Member("a"), "a");
    let foreign = heartbeat_match(HeartbeatValue::Member("b"), "a");
    assert(miss is Miss && applied is Applied && foreign is Unexpected); // checks heartbeat_match_result with check_heartbeat_write in member_store_rules::a_heartbeat_applies_only_to_the_named_member
    let ended = heartbeat_has_ended(Some(50));
    let other = heartbeat_has_ended(Some(112));
    let silent = heartbeat_has_ended(None);
    assert(ended && !other && !silent); // checks heartbeat_ended_result with check_heartbeat_write in member_store_rules::only_the_stores_time_limit_ends_a_failed_heartbeat
}

pub fn check_heartbeat_readback() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let expiry = readback_expiry(Some(50), false, Some(1), Some("a"), "a", Some(9));
    let labelled = readback_expiry(Some(50), true, Some(1), Some("a"), "a", Some(9));
    let unordered = readback_expiry(Some(50), false, None, Some("a"), "a", Some(9));
    let foreign = readback_expiry(Some(50), false, Some(1), Some("b"), "a", Some(9));
    let other = readback_expiry(Some(64), false, Some(1), Some("a"), "a", Some(9));
    assert(expiry == Some(9i64) && labelled is None && unordered is None && foreign is None && other is None); // checks readback_expiry_result with check_heartbeat_readback in member_store_rules::a_readback_needs_the_exact_unconfirmed_write
    let proved = renewal_proof(Some((false, 20)), 10, 20, 9);
    let aged = renewal_proof(Some((false, 20)), 10, 20, 10);
    let other = renewal_proof(Some((false, 21)), 10, 20, 0);
    let draining = renewal_proof(Some((true, 20)), 10, 20, 0);
    let gone = renewal_proof(None, 10, 20, 0);
    assert(proved is Confirmed && aged is Unproved && other is Unproved && draining is Gone && gone is Gone); // checks renewal_proof_result with check_heartbeat_readback in member_store_rules::a_renewal_is_proved_by_its_exact_live_expiry
}

pub fn check_member_rows() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let live = member_serves(false, 11, 10);
    let draining = member_serves(true, 11, 10);
    let ended = member_serves(false, 10, 10);
    assert(live && !draining && !ended); // checks member_serves_result with check_member_rows in member_store_rules::a_member_serves_while_live_and_not_draining
    let strict = unreadable_member(false, Some(1));
    let foreign = unreadable_member(true, Some(2));
    let current = unreadable_member(true, Some(1));
    let absent = unreadable_member(true, None);
    assert(strict is Refuse && foreign is Incompatible && current is Hold && absent is Hold); // checks unreadable_member_result with check_member_rows in member_store_rules::an_unreadable_member_never_hides_another_protocol
    let wrong = member_expiry("a", "b", 1, 9, 10);
    let foreign = member_expiry("a", "a", 2, 9, 10);
    let live = member_expiry("a", "a", 1, 11, 10);
    let expired = member_expiry("a", "a", 1, 10, 10);
    assert(wrong is WrongMember && foreign is Incompatible && live is Live && expired is Expired); // checks member_expiry_result with check_member_rows in member_store_rules::an_expiry_is_proved_for_the_requested_member_only
    let left = live_remaining_ms(1);
    let ended = live_remaining_ms(0);
    assert(left == Some(1u64) && ended is None); // checks live_remaining_result with check_member_rows in member_store_rules::a_live_lease_has_time_left
}

pub fn check_store_leases() {
    let member = owned_lease_ms(3, 7);
    let owner = owned_lease_ms(7, 3);
    assert(member == 3 && owner == 3); // checks owned_lease_result with check_store_leases in member_store_rules::an_owner_never_outlives_its_member
    let write = write_ends_first(3, 7);
    let same = write_ends_first(7, 7);
    let call = write_ends_first(8, 7);
    assert(write && same && !call); // checks write_first_result with check_store_leases in member_store_rules::a_heartbeat_write_ends_with_its_call
}

}
