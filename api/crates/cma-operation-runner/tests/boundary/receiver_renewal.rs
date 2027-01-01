use cma_operation_runner::receiver_renewal::{accepts_pinned_receiver_offer, renewal_deadline};

#[test]
fn pinned_renewal_challenge_uses_installed_lease_and_actual_coverage() {
    use cma_operation_runner::receiver_renewal::pinned_renewal_challenge;
    use cma_runtime_wire::owner_protocol::SandboxReceiverLease::{Standard, Startup};

    for (lease, eligible, remaining, floor, expected) in [
        (Standard, false, 0, 4_000, Some(false)),
        (Standard, true, 8_000, 4_000, Some(false)),
        (Startup, false, 8_000, 4_000, None),
        (Startup, true, 3_999, 4_000, None),
        (Startup, true, 4_000, 4_000, Some(true)),
        (Startup, true, u64::MAX, u64::MAX, Some(true)),
    ] {
        assert_eq!(
            pinned_renewal_challenge(lease, eligible, remaining, floor),
            expected
        );
    }
}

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

#[test]
fn startup_renewal_requires_the_extended_grant() {
    use cma_operation_runner::receiver_renewal::renewal_lead_ms;
    use cma_runtime_wire::owner_protocol::SandboxReceiverLease;

    let started = 2_050_000_000;
    let received = 2_260_000_000;
    let finished = 2_580_000_000;
    let previous = 4_000_000_000;
    for grant in [5_000_000_000, 5_260_000_000] {
        assert_eq!(
            renewal_deadline(started, received, finished, previous, grant, 3_000),
            None,
        );
    }
    assert_eq!(
        renewal_deadline(started, received, finished, previous, 5_260_000_001, 3_000),
        Some(5_050_000_000),
    );
    assert_eq!(renewal_lead_ms(SandboxReceiverLease::Standard), 667);
    assert_eq!(renewal_lead_ms(SandboxReceiverLease::Startup), 2_000);
    assert_eq!(
        renewal_deadline(0, 0, 1_500_000_000, 1_500_000_000, 5_000_000_000, 3_000),
        None,
    );
}

#[test]
fn pinned_renewal_refuses_a_changed_offer() {
    use cma_runtime_wire::owner_protocol::SandboxReceiverLease::{Standard, Startup};

    assert!(accepts_pinned_receiver_offer(false, 1_000, Standard));
    assert!(accepts_pinned_receiver_offer(true, 1_000, Standard));
    assert!(accepts_pinned_receiver_offer(true, 3_000, Startup));
    assert!(!accepts_pinned_receiver_offer(true, 1_000, Startup));
    assert!(!accepts_pinned_receiver_offer(true, 3_000, Standard));
    assert!(!accepts_pinned_receiver_offer(false, 3_000, Startup));
    assert!(!accepts_pinned_receiver_offer(true, 2_000, Startup));
}
