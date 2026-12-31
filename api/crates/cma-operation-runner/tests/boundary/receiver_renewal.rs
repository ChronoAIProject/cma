use cma_operation_runner::receiver_renewal::renewal_deadline;

#[test]
fn renewal_refuses_expiry_and_inadequate_grant() {
    let receipt = 80_000_000;
    let previous = 667_000_000;
    let grant = 1_080_000_001;
    assert_eq!(
        renewal_deadline(0, receipt, previous - 1, previous, grant, 1_000),
        Some(1_000_000_000)
    );
    for (now, previous, grant, advertised_ms) in [
        (240_000_000, previous, 1_040_000_000, 1_000),
        (240_000_000, previous, grant - 1, 1_000),
        (previous, previous, grant, 1_000),
        (1_000_000_000, 1_100_000_000, grant, 1_000),
        (receipt - 1, previous, grant, 1_000),
        (240_000_000, previous, grant, 999),
        (240_000_000, previous, grant, 1_001),
    ] {
        assert_eq!(
            renewal_deadline(0, receipt, now, previous, grant, advertised_ms),
            None
        );
    }
    assert_eq!(
        renewal_deadline(
            u64::MAX - 4,
            u64::MAX - 3,
            u64::MAX - 2,
            u64::MAX,
            u64::MAX,
            1_000
        ),
        None
    );
}
