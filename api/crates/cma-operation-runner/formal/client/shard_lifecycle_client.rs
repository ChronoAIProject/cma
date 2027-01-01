use cma_operation_runner::shard_lifecycle::{
    lifecycle_generations_match, lifecycle_lane_wake, lifecycle_scope_holds,
    lifecycle_scope_windows, local_lanes_wake, shard_bucket_owner, shard_gained_bucket,
    shard_jump_step, shard_lane_plan, shard_member_offset, shard_member_rank,
    shard_revision_advance, shard_revision_notice, shard_sample_window, standalone_membership,
};
use cma_sandbox_domain::ownership::Member;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_generations_match(member: u64, view: u64) {
    let matched = lifecycle_generations_match(member, view);
    assert(matched ==> member == view);
    let equal = lifecycle_generations_match(9, 9);
    assert(equal); // checks lifecycle_generations_match_result with check_lifecycle_generations_match in shard_lifecycle::generation_needs_the_same_placement
    let changed = lifecycle_generations_match(9, 10);
    assert(!changed);
}

pub fn check_lifecycle_scope_windows(member: i128, view: i128) {
    let live = lifecycle_scope_windows(member, view);
    assert(live ==> member > 0 && view > 0);
    let remaining = lifecycle_scope_windows(1, 1);
    assert(remaining); // checks lifecycle_scope_windows_result with check_lifecycle_scope_windows in shard_lifecycle::both_scope_deadlines_must_be_live
    let expired_member = lifecycle_scope_windows(0, 1);
    let expired_view = lifecycle_scope_windows(1, 0);
    assert(!expired_member && !expired_view);
}

pub fn check_lifecycle_lane_wake() {
    let revised = lifecycle_lane_wake(true, true);
    assert(revised); // checks lifecycle_lane_wake_result with check_lifecycle_lane_wake in shard_lifecycle::only_a_revised_placement_requests_a_lane_readiness_sample
    let unchanged = lifecycle_lane_wake(false, true);
    let quiet = lifecycle_lane_wake(true, false);
    assert(!unchanged && !quiet);
}

pub fn check_shard_sample_window() {
    let started = shard_sample_window(0, 1);
    assert(started); // checks shard_sample_window_result with check_shard_sample_window in shard_lifecycle::sample_requires_inclusive_start_and_strict_expiry
    let future = shard_sample_window(1, 2);
    let expired = shard_sample_window(-1, 0);
    assert(!future && !expired);
}

pub fn check_shard_revision_advance(previous: u64) {
    let advanced = shard_revision_advance(previous, true);
    assert(advanced matches Some(revision) ==> revision as int == previous as int + 1);
    let unchanged = shard_revision_advance(9, false);
    assert(unchanged == Some(9)); // checks shard_revision_advance_result with check_shard_revision_advance in shard_lifecycle::revision_advances_only_for_a_changed_view
    let exhausted = shard_revision_advance(u64::MAX, true);
    assert(exhausted is None);
}

pub fn check_shard_revision_notice() {
    let changed = shard_revision_notice(9, 10);
    assert(changed == Some(10)); // checks shard_revision_notice_result with check_shard_revision_notice in shard_lifecycle::revision_notices_carry_only_the_new_value
    let unchanged = shard_revision_notice(10, 10);
    assert(unchanged is None);
}

pub fn check_standalone_membership(local: &str, member: &Member) {
    let routed = standalone_membership(false, local, &[member]);
    assert(routed); // checks standalone_membership_result with check_standalone_membership in shard_lifecycle::standalone_requires_its_exact_singleton
    let absent = standalone_membership(true, local, &[]);
    assert(!absent);
    let observed = standalone_membership(true, local, &[member]);
    assert(observed <==> member.instance_id@ == local@);
}

pub fn check_shard_member_offset(sample_ms: i64, expiry_ms: i64) {
    let offset = shard_member_offset(sample_ms, expiry_ms);
    let ghost delta = expiry_ms as int - sample_ms as int;
    assert(0 <= delta <= i64::MAX as int ==> offset as int == delta);
    let capped = shard_member_offset(i64::MIN, i64::MAX);
    assert(capped == i64::MAX as u64); // checks shard_member_offset_result with check_shard_member_offset in shard_lifecycle::member_offset_preserves_signed_saturation
    let expired = shard_member_offset(5, 4);
    assert(expired == u64::MAX);
}

pub fn check_shard_lane_plan() {
    let adjacent = shard_lane_plan(true, 1, 8, 9);
    assert(adjacent is CompareAssignments); // checks shard_lane_plan_result with check_shard_lane_plan in shard_lifecycle::only_a_local_revised_gap_skips_bucket_comparison
    let skipped = shard_lane_plan(true, 1, 8, 10);
    assert(skipped is Wake);
    let empty = shard_lane_plan(true, 0, 8, 10);
    let unchanged = shard_lane_plan(false, 1, 8, 10);
    assert(empty is Quiet && unchanged is Quiet);
}

pub fn check_shard_gained_bucket() {
    let previous = [2u16, 4u16];
    let retained = [4u16];
    assert forall |left: int, right: int| 0 <= left < right < previous.len()
        implies #[trigger] previous@[left] < #[trigger] previous@[right] by {
        assert(left == 0 && right == 1);
    }
    let kept = shard_gained_bucket(&previous, &retained);
    assert(!kept); // checks shard_gained_bucket_result with check_shard_gained_bucket in shard_lifecycle::local_wake_requires_a_new_bucket
    let inserted = [3u16];
    let gained = shard_gained_bucket(&previous, &inserted);
    assert forall |index: int| 0 <= index < previous.len()
        implies (#[trigger] previous@[index]) != 3 by {
        assert(index == 0 || index == 1);
    }
    assert(gained);
}

pub fn check_shard_jump_step() {
    let first = shard_jump_step(1, 0);
    proof {
        assert(2_147_483_648int / (1 + 2_862_933_555_777_941_758int / 8_589_934_592int) == 6)
            by (compute_only);
    }
    assert(first.1 == 6); // checks shard_jump_step_result with check_shard_jump_step in shard_lifecycle::jump_step_keeps_wrapping_key_and_integer_floor
    assert(first.0 == 2_862_933_555_777_941_758u64);
    let wrapped = shard_jump_step(u64::MAX, 4);
    proof {
        assert((2_862_933_555_777_941_757int * u64::MAX as int + 1) % 18_446_744_073_709_551_616int
            == 15_583_810_517_931_609_860int) by (compute_only);
        assert(10_737_418_240int / (1 + 15_583_810_517_931_609_860int / 8_589_934_592int) == 5)
            by (compute_only);
    }
    assert(wrapped.0 == 15_583_810_517_931_609_860u64 && wrapped.1 == 5);
}

pub fn check_shard_bucket_owner(first: Member, second: Member) {
    let members = [first, second];
    let table = [1usize, 0, 2];
    let assigned = shard_bucket_owner(Some(&table), &members, 0);
    assert(assigned matches Some(member) && *member == members@[1]); // checks shard_bucket_owner_result with check_shard_bucket_owner in shard_lifecycle::bucket_owner_reads_the_addressed_member
    let absent = shard_bucket_owner(None, &members, 0);
    let invalid_rank = shard_bucket_owner(Some(&table), &members, 2);
    let past_table = shard_bucket_owner(Some(&table), &members, 3);
    assert(absent is None && invalid_rank is None && past_table is None);
}

pub fn check_shard_member_rank(member: Member) {
    let local = member.instance_id.as_str();
    let absent = shard_member_rank(local, &[]);
    assert(absent is None);
    let members = [member];
    let present = shard_member_rank(members[0].instance_id.as_str(), &members);
    assert(present == Some(0)); // checks shard_member_rank_result with check_shard_member_rank in shard_lifecycle::rank_uses_the_first_exact_identity
}

pub fn check_local_lanes_wake() {
    let wake = local_lanes_wake(true, true, true);
    let unchanged = local_lanes_wake(false, true, true);
    let quiet = local_lanes_wake(true, false, true);
    let ended = local_lanes_wake(true, true, false);
    assert(wake && !unchanged && !quiet && !ended); // checks local_lanes_wake_result with check_local_lanes_wake in shard_lifecycle::the_local_lanes_wake_only_for_a_serving_member
}

pub fn check_lifecycle_scope() {
    let paired = lifecycle_scope_holds(9, 9, 1, 1);
    let replaced = lifecycle_scope_holds(9, 10, 1, 1);
    let member = lifecycle_scope_holds(9, 9, 0, 1);
    let view = lifecycle_scope_holds(9, 9, 1, 0);
    assert(paired && !replaced && !member && !view); // checks lifecycle_scope_result with check_lifecycle_scope in shard_lifecycle::a_scope_needs_one_generation_and_two_live_deadlines
}

}
