#[test]
fn answer_context_requires_order_and_signed_storage_bounds() {
    use cma_sandbox_domain::answer_context::answer_context_coordinates_valid;

    let max = i64::MAX as u64;
    for (turn, answer, allowed) in [
        (0, 0, false),
        (0, 1, false),
        (1, 1, false),
        (2, 1, false),
        (1, 2, true),
        (max - 1, max, true),
        (max - 1, max + 1, false),
        (max, max + 1, false),
        (max, u64::MAX, false),
    ] {
        assert_eq!(
            answer_context_coordinates_valid(turn, answer),
            allowed,
            "{turn}, {answer}"
        );
    }
}
