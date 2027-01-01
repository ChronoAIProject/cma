use cma_operation_runner::agent_ownership::Member;
use cma_operation_runner::shard_lifecycle::{
    lifecycle_generations_match, lifecycle_lane_wake, lifecycle_scope_holds,
    lifecycle_scope_windows, local_lanes_wake, shard_bucket_owner, shard_gained_bucket,
    shard_jump_step, shard_lane_plan, shard_member_offset, shard_member_rank,
    shard_revision_advance, shard_revision_notice, shard_sample_window, standalone_membership,
    ShardLanePlan,
};
use cma_operation_runner::shard_router::assignment::{shard_assignments, shard_slot, BUCKETS};

#[test]
fn generation_needs_the_same_placement() {
    assert!(lifecycle_generations_match(u64::MAX, u64::MAX));
    assert!(!lifecycle_generations_match(9, 10));
    assert!(!lifecycle_generations_match(10, 9));
}

#[test]
fn both_scope_deadlines_must_be_live() {
    assert!(lifecycle_scope_windows(1, 1));
    assert!(!lifecycle_scope_windows(0, i128::MAX));
    assert!(!lifecycle_scope_windows(i128::MAX, 0));
    assert!(!lifecycle_scope_windows(1, i128::MIN));
}

#[test]
fn only_a_revised_placement_requests_a_lane_readiness_sample() {
    for (revised, requested, expected) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        assert_eq!(lifecycle_lane_wake(revised, requested), expected);
    }
}

#[test]
fn sample_requires_inclusive_start_and_strict_expiry() {
    assert!(shard_sample_window(0, 1));
    assert!(shard_sample_window(i128::MIN, 1));
    assert!(!shard_sample_window(0, 0));
    assert!(!shard_sample_window(1, 3));
}

#[test]
fn revision_notices_carry_only_the_new_value() {
    assert_eq!(shard_revision_notice(9, 10), Some(10));
    assert_eq!(shard_revision_notice(10, 10), None);
    assert_eq!(shard_revision_notice(u64::MAX, 0), Some(0));
}

fn routing_member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: 1,
        relay_address: "fixture".into(),
        expires_at_ms: 5,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 1,
    }
}

#[test]
fn standalone_requires_its_exact_singleton() {
    let local = routing_member("local");
    let other = routing_member("other");
    assert!(standalone_membership(false, "local", &[]));
    assert!(standalone_membership(true, "local", &[&local]));
    assert!(!standalone_membership(true, "local", &[&other]));
    assert!(!standalone_membership(true, "local", &[&local, &other]));
}

#[test]
fn rank_uses_the_first_exact_identity() {
    let members = [routing_member("other"), routing_member("local"), routing_member("local")];
    assert_eq!(shard_member_rank("local", &members), Some(1));
    assert_eq!(shard_member_rank("absent", &members), None);
}

#[test]
fn member_offset_preserves_signed_saturation() {
    assert_eq!(shard_member_offset(5, 6), 1);
    assert_eq!(shard_member_offset(5, 5), 0);
    assert_eq!(shard_member_offset(5, 4), u64::MAX);
    assert_eq!(shard_member_offset(i64::MAX, i64::MIN), 1 << 63);
    assert_eq!(shard_member_offset(i64::MIN, i64::MAX), i64::MAX as u64);
}

#[test]
fn only_a_local_revised_gap_skips_bucket_comparison() {
    use ShardLanePlan::{CompareAssignments, Quiet, Wake};
    assert_eq!(shard_lane_plan(true, 1, u64::MAX - 2, u64::MAX), Wake);
    assert_eq!(shard_lane_plan(true, 1, u64::MAX - 1, u64::MAX), CompareAssignments);
    assert_eq!(shard_lane_plan(true, 1, 9, 8), CompareAssignments);
    assert_eq!(shard_lane_plan(true, 1, 9, 9), CompareAssignments);
    assert_eq!(shard_lane_plan(true, 0, 8, 10), Quiet);
    assert_eq!(shard_lane_plan(false, 1, 8, 10), Quiet);
}

#[test]
fn local_wake_requires_a_new_bucket() {
    assert!(!shard_gained_bucket(&[], &[]));
    assert!(shard_gained_bucket(&[], &[0]));
    assert!(!shard_gained_bucket(&[2, 4], &[4]));
    assert!(!shard_gained_bucket(&[0, 2, 4, 1023], &[0, 2, 4, 1023]));
    assert!(shard_gained_bucket(&[2, 4], &[2, 3, 4]));
    assert!(shard_gained_bucket(&[2, 4], &[2, 4, 5]));
    assert!(shard_gained_bucket(&[2, 4], &[1, 2]));
}

#[test]
fn jump_step_keeps_wrapping_key_and_integer_floor() {
    assert_eq!(shard_jump_step(0, 0), (1, 2_147_483_648));
    assert_eq!(shard_jump_step(1, 0), (2_862_933_555_777_941_758, 6));
    assert_eq!(shard_jump_step(u64::MAX, 4), (15_583_810_517_931_609_860, 5));
    assert_eq!(shard_jump_step(1, 8_589_934_591), (2_862_933_555_777_941_758, 0));
}

#[test]
fn revision_advances_only_for_a_changed_view() {
    assert_eq!(shard_revision_advance(9, false), Some(9));
    assert_eq!(shard_revision_advance(9, true), Some(10));
    assert_eq!(shard_revision_advance(u64::MAX, false), Some(u64::MAX));
    assert_eq!(shard_revision_advance(u64::MAX - 1, true), Some(u64::MAX));
    assert_eq!(shard_revision_advance(u64::MAX, true), None);
}

#[test]
fn bucket_owner_reads_the_addressed_member() {
    let members = [routing_member("first"), routing_member("second")];
    let table = [1, 0, 2];
    assert_eq!(shard_bucket_owner(Some(&table), &members, 0), Some(&members[1]));
    assert_eq!(shard_bucket_owner(Some(&table), &members, 1), Some(&members[0]));
    assert!(shard_bucket_owner(Some(&table), &members, 2).is_none());
    assert!(shard_bucket_owner(Some(&table), &members, 3).is_none());
    assert!(shard_bucket_owner(None, &members, 0).is_none());
    assert!(shard_bucket_owner(Some(&[]), &members, 0).is_none());
}

#[test]
fn a_slot_stays_below_the_member_count() {
    assert_eq!(shard_slot(7, 0), None);
    let most = u32::MAX as usize;
    assert!(shard_slot(7, most).is_some_and(|slot| slot < most));
    if let Some(above) = most.checked_add(1) {
        assert_eq!(shard_slot(7, above), None);
    }
    assert_eq!(shard_slot(1, 8), Some(6));
    for bucket in 0..1024 {
        let mut previous = shard_slot(bucket, 1).unwrap();
        assert_eq!(previous, 0);
        for members in 2..=40 {
            let slot = shard_slot(bucket, members).unwrap();
            assert!(slot == previous || slot == members - 1);
            previous = slot;
        }
    }
}

#[test]
fn every_bucket_has_one_owner_and_a_rank_lists_its_own() {
    assert_eq!(shard_assignments(0, Some(0)), (None, Vec::new()));
    let most = u32::MAX as usize;
    let (table, own) = shard_assignments(most, Some(0));
    let table = table.unwrap();
    assert!(table.iter().all(|&slot| slot < most));
    assert_eq!(own.len(), table.iter().filter(|&&slot| slot == 0).count());
    if let Some(above) = most.checked_add(1) {
        assert_eq!(shard_assignments(above, Some(0)), (None, Vec::new()));
    }
    for members in [1, 3, 8] {
        let mut owners = [0; BUCKETS];
        for rank in 0..members {
            let (table, own) = shard_assignments(members, Some(rank));
            let table = table.unwrap();
            assert!(own.windows(2).all(|pair| pair[0] < pair[1]));
            for bucket in own.into_iter().map(usize::from) {
                assert_eq!(table[bucket], rank);
                owners[bucket] += 1;
            }
        }
        assert_eq!(owners, [1; BUCKETS]);
        assert!(shard_assignments(members, None).1.is_empty());
    }
}

#[test]
fn the_local_lanes_wake_only_for_a_serving_member() {
    assert!(local_lanes_wake(true, true, true));
    assert!(!local_lanes_wake(false, true, true));
    assert!(!local_lanes_wake(true, false, true));
    assert!(!local_lanes_wake(true, true, false));
}

#[test]
fn a_scope_needs_one_generation_and_two_live_deadlines() {
    assert!(lifecycle_scope_holds(9, 9, 1, 1));
    assert!(!lifecycle_scope_holds(9, 10, 1, 1));
    assert!(!lifecycle_scope_holds(10, 9, 1, 1));
    assert!(!lifecycle_scope_holds(9, 9, 0, 1));
    assert!(!lifecycle_scope_holds(9, 9, 1, 0));
}
