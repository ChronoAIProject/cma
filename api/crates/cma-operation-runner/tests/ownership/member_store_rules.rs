use cma_operation_runner::agent_ownership::{
    heartbeat_diagnostics::MONGO_MAX_TIME_MS_EXPIRED,
    member_store_rules::{
        heartbeat_budget_ms, heartbeat_has_ended, heartbeat_match, heartbeat_read_ns,
        live_remaining_ms, member_change, member_expiry, member_serves, owned_lease_ms,
        readback_expiry, renewal_proof, unreadable_member, write_ends_first, HeartbeatMatch,
        HeartbeatValue, MemberChange, MemberExpiry, RenewalProof, UnreadableMember,
    },
    HEARTBEAT_INTERVAL_MS, PROTOCOL_VERSION,
};

const ME: &str = "member-a";

#[test]
fn only_a_draining_heartbeat_withdraws_the_member() {
    assert_eq!(member_change(true), MemberChange::Withdraw);
    assert_eq!(member_change(false), MemberChange::Renew);
}

#[test]
fn a_heartbeat_keeps_the_response_margin() {
    assert_eq!(heartbeat_budget_ms(0), None);
    assert_eq!(heartbeat_budget_ms(250), None);
    assert_eq!(heartbeat_budget_ms(251), Some(1));
    assert_eq!(heartbeat_budget_ms(i64::MAX as u128 + 250), Some(i64::MAX));
    assert_eq!(heartbeat_budget_ms(i64::MAX as u128 + 251), None);
}

#[test]
fn a_heartbeat_read_lasts_at_most_one_interval() {
    let longest = HEARTBEAT_INTERVAL_MS * 1_000_000;
    assert_eq!(heartbeat_read_ns(0), None);
    assert_eq!(heartbeat_read_ns(999_999), None);
    assert_eq!(heartbeat_read_ns(1_000_000), Some(1_000_000));
    assert_eq!(heartbeat_read_ns(1_000_001), Some(1_000_001));
    for remaining in [longest.into(), u128::MAX] {
        assert_eq!(heartbeat_read_ns(remaining), Some(longest));
    }
}

#[test]
fn a_heartbeat_applies_only_to_the_named_member() {
    use HeartbeatMatch::{Applied, Miss, Unexpected};
    assert_eq!(heartbeat_match(HeartbeatValue::Null, ME), Miss);
    assert_eq!(heartbeat_match(HeartbeatValue::Member(ME), ME), Applied);
    let peer = HeartbeatValue::Member("member-b");
    assert_eq!(heartbeat_match(peer, ME), Unexpected);
    assert_eq!(heartbeat_match(HeartbeatValue::Other, ME), Unexpected);
}

#[test]
fn only_the_stores_time_limit_ends_a_failed_heartbeat() {
    assert!(heartbeat_has_ended(Some(MONGO_MAX_TIME_MS_EXPIRED)));
    assert!(!heartbeat_has_ended(Some(112)));
    assert!(!heartbeat_has_ended(None));
}

#[test]
fn a_readback_needs_the_exact_unconfirmed_write() {
    let limit = Some(MONGO_MAX_TIME_MS_EXPIRED);
    let read = |code, labelled, ordered, member, expires| {
        readback_expiry(code, labelled, ordered, member, ME, expires)
    };
    assert_eq!(read(limit, false, Some(0), Some(ME), Some(9)), Some(9));
    assert_eq!(read(limit, false, Some(0), Some(ME), None), None);
    assert_eq!(read(limit, true, Some(0), Some(ME), Some(9)), None);
    assert_eq!(read(limit, false, None, Some(ME), Some(9)), None);
    assert_eq!(read(limit, false, Some(0), Some("other"), Some(9)), None);
    assert_eq!(read(limit, false, Some(0), None, Some(9)), None);
    assert_eq!(read(Some(64), false, Some(0), Some(ME), Some(9)), None);
    assert_eq!(read(None, false, Some(0), Some(ME), Some(9)), None);
}

#[test]
fn a_renewal_is_proved_by_its_exact_live_expiry() {
    use RenewalProof::{Confirmed, Gone, Unproved};
    for (member, now, read_ms, proof) in [
        (Some((false, 20)), 10, 9, Confirmed),
        (Some((false, 20)), 10, 10, Unproved),
        (Some((false, 21)), 10, 0, Unproved),
        (Some((false, 20)), 20, 0, Gone),
        (Some((true, 20)), 10, 0, Gone),
        (None, 10, 0, Gone),
    ] {
        assert_eq!(renewal_proof(member, now, 20, read_ms), proof);
    }
    let widest = renewal_proof(Some((false, i64::MAX)), i64::MIN, i64::MAX, 0);
    assert_eq!(widest, Confirmed);
}

#[test]
fn a_member_serves_while_live_and_not_draining() {
    assert!(member_serves(false, 11, 10));
    assert!(!member_serves(false, 10, 10));
    assert!(!member_serves(true, 11, 10));
}

#[test]
fn an_unreadable_member_never_hides_another_protocol() {
    let current = Some(i64::from(PROTOCOL_VERSION));
    let other = Some(i64::from(PROTOCOL_VERSION) + 1);
    for protocol in [current, other, None] {
        assert_eq!(unreadable_member(false, protocol), UnreadableMember::Refuse);
    }
    assert_eq!(unreadable_member(true, current), UnreadableMember::Hold);
    assert_eq!(unreadable_member(true, None), UnreadableMember::Hold);
    assert_eq!(
        unreadable_member(true, other),
        UnreadableMember::Incompatible
    );
}

#[test]
fn an_expiry_is_proved_for_the_requested_member_only() {
    use MemberExpiry::{Expired, Incompatible, Live, WrongMember};
    let next = PROTOCOL_VERSION + 1;
    for (stored, protocol, expires, expiry) in [
        ("other", PROTOCOL_VERSION, 9, WrongMember),
        ("other", next, 9, WrongMember),
        (ME, next, 9, Incompatible),
        (ME, PROTOCOL_VERSION, 11, Live),
        (ME, PROTOCOL_VERSION, 10, Expired),
    ] {
        assert_eq!(member_expiry(ME, stored, protocol, expires, 10), expiry);
    }
}

#[test]
fn a_live_lease_has_time_left() {
    assert_eq!(live_remaining_ms(1), Some(1));
    assert_eq!(live_remaining_ms(0), None);
    assert_eq!(live_remaining_ms(i64::MIN), None);
}

#[test]
fn an_owner_never_outlives_its_member() {
    assert_eq!(owned_lease_ms(3, 7), 3);
    assert_eq!(owned_lease_ms(7, 3), 3);
    assert_eq!(owned_lease_ms(7, 7), 7);
}

#[test]
fn a_heartbeat_write_ends_with_its_call() {
    assert!(write_ends_first(3, 7));
    assert!(write_ends_first(7, 7));
    assert!(!write_ends_first(8, 7));
    // Both cutoffs have passed. The earlier one still counts.
    assert!(write_ends_first(-3, -1));
    assert!(!write_ends_first(-1, -3));
}
