use cma_sandbox_adapter::receiver_renewal::{
    matches_renewal_exchange, matches_renewal_pod, RenewalPod, RenewalPodIp, RenewalReceiver,
};

#[test]
fn requires_the_exact_receiver_and_issued_nonce() {
    let original = RenewalReceiver {
        handle: "runtime",
        protocol: 1,
        sandbox_id: "sandbox",
        generation: 3,
        boot_id: "boot",
        home_identity: "home",
        member: "member",
        epoch: 4,
    };
    assert!(matches_renewal_exchange(
        original,
        original,
        Some("issued"),
        Some("issued")
    ));
    assert!(matches_renewal_exchange(original, original, None, None));
    assert!(!matches_renewal_exchange(
        original,
        original,
        None,
        Some("issued")
    ));
    assert!(!matches_renewal_exchange(
        original,
        original,
        Some("issued"),
        Some("other")
    ));
    for other in [
        RenewalReceiver {
            handle: "other",
            ..original
        },
        RenewalReceiver {
            protocol: 3,
            ..original
        },
        RenewalReceiver {
            sandbox_id: "other",
            ..original
        },
        RenewalReceiver {
            generation: 4,
            ..original
        },
        RenewalReceiver {
            boot_id: "other",
            ..original
        },
        RenewalReceiver {
            home_identity: "other",
            ..original
        },
        RenewalReceiver {
            member: "other",
            ..original
        },
        RenewalReceiver {
            epoch: 5,
            ..original
        },
    ] {
        assert!(!matches_renewal_exchange(
            original,
            other,
            Some("issued"),
            Some("issued")
        ));
    }
}

#[test]
fn selects_only_the_exact_rejected_pod_incarnation() {
    let pod = RenewalPod {
        handle: "runtime",
        transport_epoch: 1,
        transport_sandbox_id: Some("sandbox"),
        request_digest: Some("request"),
        sandbox_name: "sandbox",
        sandbox_uid: "sandbox-uid",
        pod_name: "pod",
        pod_uid: "pod-uid",
        ip: RenewalPodIp::V4(0x0a01_0203),
        generation: Some(3),
        container_id: Some("container"),
        restart_count: Some(0),
    };
    assert!(matches_renewal_pod(pod, pod));
    for successor in [
        RenewalPod {
            handle: "other",
            ..pod
        },
        RenewalPod {
            transport_epoch: 2,
            ..pod
        },
        RenewalPod {
            transport_sandbox_id: None,
            ..pod
        },
        RenewalPod {
            request_digest: Some("other"),
            ..pod
        },
        RenewalPod {
            sandbox_name: "other",
            ..pod
        },
        RenewalPod {
            sandbox_uid: "other",
            ..pod
        },
        RenewalPod {
            pod_name: "other",
            ..pod
        },
        RenewalPod {
            pod_uid: "other",
            ..pod
        },
        RenewalPod {
            ip: RenewalPodIp::V4(0x0a01_0204),
            ..pod
        },
        RenewalPod {
            ip: RenewalPodIp::V6(0x0a01_0203),
            ..pod
        },
        RenewalPod {
            generation: Some(4),
            ..pod
        },
        RenewalPod {
            container_id: None,
            ..pod
        },
        RenewalPod {
            restart_count: Some(1),
            ..pod
        },
    ] {
        assert!(!matches_renewal_pod(pod, successor));
    }
}

#[test]
fn revive_receiver_requires_completed_proofs_in_order() {
    use cma_sandbox_adapter::receiver_renewal::{advances_revive_receiver, ReviveReceiverStage::*};

    let stages = [
        Prepared,
        Challenged,
        ConfirmQualified,
        Acknowledged,
        Qualified,
        Sending,
    ];
    for (from, current) in stages.into_iter().enumerate() {
        for (to, next) in stages.into_iter().enumerate() {
            assert_eq!(advances_revive_receiver(current, next), to == from + 1);
        }
    }
}

#[test]
fn revive_send_requires_live_placement_before_the_deadline() {
    use cma_sandbox_adapter::receiver_renewal::authorizes_prepared_revive_send;
    assert!(!authorizes_prepared_revive_send(0, true));
    assert!(authorizes_prepared_revive_send(1, true));
    assert!(!authorizes_prepared_revive_send(1, false));
}

#[test]
fn late_revive_grant_refresh_respects_the_hard_stop_and_strict_coverage() {
    use cma_sandbox_adapter::receiver_renewal::{plan_late_revive_grant, ReviveGrantAction::*};
    let plan = |hard, operation, placement, retry| {
        plan_late_revive_grant(hard, operation, placement, 1_000, 2_000, retry)
    };
    assert_eq!(plan(10_000, 0, 4_000, true), Refuse);
    assert_eq!(plan(1_000, 4_000, 4_000, true), Refuse);
    assert_eq!(plan(10_000, 1_000, 4_000, false), Refuse);
    assert_eq!(plan(10_000, 1_001, 4_000, false), Admit);
    assert_eq!(plan(10_000, 2_000, 2_000, true), Admit);
    assert_eq!(plan(10_000, 4_000, 1_000, false), Refuse);
    assert_eq!(plan(10_000, 4_000, 0, true), Refuse);
    assert_eq!(
        plan(10_000, 1_500, 1_500, true),
        Refresh {
            operation: true,
            placement: true
        }
    );
    assert_eq!(
        plan(10_000, 1_500, 4_000, true),
        Refresh {
            operation: true,
            placement: false
        }
    );
    assert_eq!(
        plan(10_000, 4_000, 1_500, true),
        Refresh {
            operation: false,
            placement: true
        }
    );
}

#[test]
fn revive_refuses_pending_before_send() {
    use cma_sandbox_adapter::receiver_renewal::{
        prepared_revive_poll_allowed, ReviveReceiverStage::*,
    };
    assert!(!prepared_revive_poll_allowed(Qualified, true));
    assert!(prepared_revive_poll_allowed(Sending, true));
    assert!(prepared_revive_poll_allowed(Qualified, false));
}

#[test]
fn revive_requires_admitted_target_and_distinct_streams() {
    use cma_sandbox_adapter::receiver_renewal::matches_prepared_revive_streams;
    assert!(!matches_prepared_revive_streams(
        "sandbox",
        2,
        Some("sandbox"),
        Some(2),
        Some((3, 3))
    ));
    assert!(!matches_prepared_revive_streams(
        "sandbox",
        2,
        Some("sandbox"),
        Some(1),
        None
    ));
    assert!(!matches_prepared_revive_streams(
        "sandbox",
        2,
        Some("other"),
        Some(2),
        None
    ));
    assert!(matches_prepared_revive_streams(
        "sandbox",
        2,
        Some("sandbox"),
        Some(2),
        Some((3, 4))
    ));
}

#[test]
fn late_acquisition_requires_executing_claimed_revive() {
    use cma_sandbox_adapter::receiver_renewal::admits_late_revive_acquisition;
    assert!(!admits_late_revive_acquisition(true, false, "a", "a"));
    assert!(!admits_late_revive_acquisition(false, true, "a", "a"));
    assert!(!admits_late_revive_acquisition(true, true, "a", "b"));
    assert!(admits_late_revive_acquisition(true, true, "a", "a"));
}
