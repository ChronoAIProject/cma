use cma_sandbox_adapter::hosted_native_session_admission_policy::*;

#[test]
fn ordinary_reserve_preserves_refusal_and_teardown_wait() {
    use ReserveAdmission::*;
    for (total, live, ordinary, limit, expected) in [
        (11, 11, 11, 12, Available),
        (12, 11, 11, 12, WaitExiting),
        (12, 12, 11, 12, Refused),
        (12, 12, 12, 12, Refused),
        (13, 12, 11, 12, WaitExiting),
        (13, 12, 12, 12, Refused),
        (0, 0, 0, 0, Refused),
    ] {
        assert_eq!(
            ordinary_session_reserve(total, live, ordinary, limit),
            expected
        );
    }
}

#[test]
fn ephemeral_wait_precedes_eviction_at_the_class_limit() {
    use EphemeralAdmission::*;
    for (busy, allocated, class, physical, expected) in [
        (11, 15, 12, 16, Acquire),
        (11, 16, 12, 16, NeedEvict),
        (12, 15, 12, 16, Wait),
        (12, 16, 12, 16, Wait),
        (15, 16, 16, 16, NeedEvict),
        (16, 16, 16, 16, Wait),
    ] {
        assert_eq!(
            ephemeral_session_admission(busy, allocated, class, physical),
            expected
        );
    }
}

#[test]
fn pooled_teardown_consumes_only_a_closing_charge() {
    use ClosingState::*;
    for (state, marked, removes_charge) in [
        (Active, Some(Closing), false),
        (Closing, None, true),
        (Finished, None, false),
    ] {
        assert_eq!(pooled_mark_closing(state), marked);
        assert_eq!(pooled_finish_teardown(state), (Finished, removes_charge));
    }
}

#[test]
fn all_observed_busy_rows_count_once_and_exact_exclusion() {
    let rows = [
        SessionObservation {
            id: 1,
            busy: true,
            exiting: false,
            ordinary: true,
        },
        SessionObservation {
            id: 2,
            busy: true,
            exiting: true,
            ordinary: true,
        },
        SessionObservation {
            id: 3,
            busy: true,
            exiting: false,
            ordinary: false,
        },
        SessionObservation {
            id: 4,
            busy: false,
            exiting: false,
            ordinary: true,
        },
    ];
    assert_eq!(session_busy_counts(&rows, None), (3, 2, 1));
    assert_eq!(session_busy_counts(&rows, Some(1)), (2, 1, 0));
    assert_eq!(session_busy_counts(&rows, Some(2)), (2, 2, 1));
    assert_eq!(session_busy_counts(&rows, Some(3)), (2, 1, 1));
    assert_eq!(session_busy_counts(&rows, Some(4)), (3, 2, 1));
    assert_eq!(session_busy_counts(&rows, Some(9)), (3, 2, 1));
    assert_eq!(session_busy_counts(&[], None), (0, 0, 0));
}

#[test]
fn incarnation_checks_scan_later_same_runtime_slots() {
    use cma_sandbox_adapter::receiver_renewal::{RenewalPod, RenewalPodIp};
    let current = RenewalPod {
        handle: "runtime",
        transport_epoch: 1,
        transport_sandbox_id: None,
        request_digest: None,
        sandbox_name: "sandbox",
        sandbox_uid: "sandbox-uid",
        pod_name: "pod",
        pod_uid: "pod-uid",
        ip: RenewalPodIp::V4(7),
        generation: Some(1),
        container_id: Some("container"),
        restart_count: Some(0),
    };
    let old = RenewalPod {
        restart_count: Some(1),
        ..current
    };
    let different_runtime = RenewalPod {
        handle: "other",
        ..old
    };
    let uncaptured = RenewalPod {
        restart_count: Some(2),
        ..current
    };
    assert!(native_session_replaces(
        &[current, different_runtime, old],
        current
    ));
    assert!(!native_session_replaces(
        &[current, different_runtime],
        current
    ));
    assert!(native_session_contains(&[different_runtime, old], old));
    assert!(!native_session_contains(&[different_runtime, current], old));
    assert!(native_session_compatible(
        &[current, different_runtime, old],
        &[old],
        current
    ));
    assert!(!native_session_compatible(
        &[current, different_runtime, uncaptured],
        &[old],
        current
    ));
    assert!(!native_session_compatible(&[current, old], &[], current));
}

#[test]
fn idle_sibling_requires_all_observed_fields() {
    let accepted = IdleSiblingObservation {
        same_runtime: true,
        can_borrow: Some(true),
        same_identity: Some(true),
        same_binding: Some(true),
        reusable: Some(true),
        idle: Some(true),
        live_connection: Some(true),
    };
    assert!(idle_sibling_admitted(accepted));
    assert!(!idle_sibling_admitted(IdleSiblingObservation {
        same_runtime: false,
        ..accepted
    }));
    for refused in [None, Some(false)] {
        for row in [
            IdleSiblingObservation { can_borrow: refused, ..accepted },
            IdleSiblingObservation { same_identity: refused, ..accepted },
            IdleSiblingObservation { same_binding: refused, ..accepted },
            IdleSiblingObservation { reusable: refused, ..accepted },
            IdleSiblingObservation { idle: refused, ..accepted },
            IdleSiblingObservation { live_connection: refused, ..accepted },
        ] {
            assert!(!idle_sibling_admitted(row));
        }
    }
}
