use cma_conversation_domain::output_coalesce_policy::{
    admits_output_coalesce_policy, quiet_output_has_room,
};

#[test]
fn age_and_frame_bounds_are_inclusive() {
    for (age_ns, frames, accepted) in [
        (999_999, 1, false),
        (1_000_000, 1, true),
        (1_000_001, 16, true),
        (1_000_000_000, 128, true),
        (1_000_000_001, 128, false),
        (500_000_000, 0, false),
        (500_000_000, 129, false),
        (500_000_000, usize::MAX, false),
        (u128::MAX, 1, false),
    ] {
        assert_eq!(admits_output_coalesce_policy(age_ns, frames), accepted);
    }
}

#[test]
fn a_quiet_frame_leaves_one_slot_for_the_write() {
    for (buffered, limit, allowed) in [
        (0, 0, false),
        (0, 1, false),
        (0, 2, true),
        (1, 2, false),
        (126, 128, true),
        (127, 128, false),
        (128, 128, false),
        (usize::MAX - 2, usize::MAX, true),
        (usize::MAX - 1, usize::MAX, false),
        (usize::MAX, usize::MAX, false),
    ] {
        assert_eq!(quiet_output_has_room(buffered, limit), allowed);
    }
}
