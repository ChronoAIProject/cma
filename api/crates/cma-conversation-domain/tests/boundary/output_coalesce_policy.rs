use cma_conversation_domain::output_coalesce_policy::admits_output_coalesce_policy;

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
