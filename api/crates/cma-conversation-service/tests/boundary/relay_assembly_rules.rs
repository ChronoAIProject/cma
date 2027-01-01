use cma_conversation_service::relay_assembly_rules::*;


#[test]
fn only_the_matching_member_strictly_before_expiry_is_available() {
    let matching = relay_member_admission("replica-a", "replica-a", 14, 15, false);
    let expired = relay_member_admission("replica-a", "replica-a", 15, 15, false);
    let draining = relay_member_admission("replica-a", "replica-a", 14, 15, true);
    let foreign = relay_member_admission("replica-a", "replica-b", 14, 15, false);
    assert!(matching && !expired && !draining && !foreign);
}

#[test]
fn whichever_lease_ends_earlier_limits_the_route() {
    let owner = relay_owner_expiry(31, 39);
    let member = relay_owner_expiry(42, 39);
    let same = relay_owner_expiry(39, 39);
    assert!(owner == 31 && member == 39 && same == 39);
}

#[test]
fn zero_and_negative_lifetimes_refuse() {
    let live = relay_owner_lifetime(14);
    let now = relay_owner_lifetime(0);
    let expired = relay_owner_lifetime(-2);
    assert!(live == Some(14) && now == None && expired == None);
}

#[test]
fn elapsed_time_and_signed_clock_each_saturate_at_their_limit() {
    let ordinary = relay_sample_clock(100, 14);
    let elapsed = relay_sample_clock(-2, u128::MAX);
    let clock = relay_sample_clock(i64::MAX - 1, 14);
    assert!(ordinary == 114 && elapsed == i64::MAX - 2 && clock == i64::MAX);
}

#[test]
fn diagnostics_hash_only_enabled_peer_requests() {
    let peer = relay_owner_diagnostic(Some(41u64), true);
    let local = relay_owner_diagnostic(None::<u64>, true);
    let disabled = relay_owner_diagnostic(Some(12u64), false);
    assert!(peer == Some(41) && local == None && disabled == None);
}

#[test]
fn currency_precedes_exact_agent_instance_epoch_and_protocol() {
    let expired = relay_resolved_authority(false, ("agent", "local", 8, 1), ("agent", "other", 9, 2));
    let exact = relay_resolved_authority(true, ("agent", "local", 9, 2), ("agent", "local", 9, 2));
    let agent = relay_resolved_authority(true, ("prior", "local", 9, 2), ("agent", "local", 9, 2));
    let instance = relay_resolved_authority(true, ("agent", "other", 9, 2), ("agent", "local", 9, 2));
    let epoch = relay_resolved_authority(true, ("agent", "local", 8, 2), ("agent", "local", 9, 2));
    let protocol = relay_resolved_authority(true, ("agent", "local", 9, 1), ("agent", "local", 9, 2));
    assert!(expired == ResolvedAuthority::Stale && exact == ResolvedAuthority::Use && agent == ResolvedAuthority::WrongToken && instance == ResolvedAuthority::WrongToken && epoch == ResolvedAuthority::WrongToken && protocol == ResolvedAuthority::WrongToken);
}

#[test]
fn closed_readiness_ignores_even_a_carried_membership_sample() {
    let closed = relay_owner_read(false, Some(19u64));
    let carried = relay_owner_read(true, Some(17u64));
    let fresh = relay_owner_read(true, None::<u64>);
    assert!(closed == OwnerRead::Refuse && carried == OwnerRead::UseMembership(17) && fresh == OwnerRead::ReadMembership);
}

#[test]
fn the_earliest_live_membership_match_wins() {
    let later = relay_first_live_member("replica-a", 14, &[
        ("replica-a", 14, false), ("replica-b", 29, false),
        ("replica-a", 19, true), ("replica-a", 17, false), ("replica-a", 23, false),
    ]);
    let early = relay_first_live_member("replica-a", 14, &[
        ("replica-a", 17, false), ("replica-a", 14, false), ("replica-a", 23, false),
    ]);
    let missing = relay_first_live_member("replica-a", 14, &[
        ("replica-a", 14, false), ("replica-b", 31, false), ("replica-a", 29, true),
    ]);
    let empty = relay_first_live_member("replica-a", 14, &[]);
    assert!(later == Some(3) && early == Some(0) && missing == None && empty == None);
}
