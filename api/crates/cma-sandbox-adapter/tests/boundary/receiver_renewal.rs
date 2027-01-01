use cma_sandbox_contract::error::AdapterError;
use cma_sandbox_adapter::receiver_renewal::{
    accepts_sandbox_challenge, matches_renewal_exchange, matches_renewal_pod,
    renewal_binding_disposition, RenewalBindingDisposition, RenewalPod, RenewalPodIp, RenewalReceiver,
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
fn sandbox_challenge_requires_an_exact_receiver_and_opted_in_lease() {
    let receiver = RenewalReceiver {
        handle: "runtime",
        protocol: 1,
        sandbox_id: "sandbox",
        generation: 3,
        boot_id: "boot",
        home_identity: "home",
        member: "member",
        epoch: 4,
    };
    for (startup, lease, parsed, expected) in [
        (false, 1_000, true, true),
        (true, 1_000, true, true),
        (true, 3_000, true, true),
        (false, 3_000, true, false),
        (true, 3_001, true, false),
        (true, 3_000, false, false),
    ] {
        assert_eq!(accepts_sandbox_challenge(receiver, receiver, startup, lease, parsed), expected);
    }
    for changed in [
        RenewalReceiver { handle: "other", ..receiver },
        RenewalReceiver { protocol: 2, ..receiver },
        RenewalReceiver { sandbox_id: "other", ..receiver },
        RenewalReceiver { generation: 4, ..receiver },
        RenewalReceiver { boot_id: "other", ..receiver },
        RenewalReceiver { home_identity: "other", ..receiver },
        RenewalReceiver { member: "other", ..receiver },
        RenewalReceiver { epoch: 5, ..receiver },
    ] {
        assert!(!accepts_sandbox_challenge(receiver, changed, true, 3_000, true));
    }
}

#[test]
fn only_replaced_or_rejected_bindings_discard_the_original_receiver() {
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
        generation: Some(2),
        container_id: Some("container"),
        restart_count: Some(0),
    };
    assert!(matches!(
        renewal_binding_disposition(pod, Ok(pod)),
        RenewalBindingDisposition::Current
    ));
    let successor = RenewalPod { pod_uid: "successor", ..pod };
    assert!(matches!(
        renewal_binding_disposition(pod, Ok(successor)),
        RenewalBindingDisposition::Discard(AdapterError::AccessRevoked)
    ));
    let rejected = AdapterError::Rejected("original provider refusal".into());
    assert!(matches!(
        renewal_binding_disposition(pod, Err(rejected.clone())),
        RenewalBindingDisposition::Discard(error) if error == rejected
    ));
    for original in [
        AdapterError::Unavailable("original provider outage".into()),
        AdapterError::AccessRevoked,
    ] {
        assert!(matches!(
            renewal_binding_disposition(pod, Err(original.clone())),
            RenewalBindingDisposition::Propagate(error) if error == original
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
fn revive_transport_falls_back_only_for_an_incomplete_control_binding() {
    use cma_sandbox_adapter::receiver_renewal::reusable_native_binding;
    assert!(reusable_native_binding(false, true, true, Some(9), Some(0)));
    assert!(!reusable_native_binding(false, true, true, None, Some(0)));
    assert!(!reusable_native_binding(
        false,
        true,
        true,
        Some(0),
        Some(0)
    ));
    assert!(!reusable_native_binding(
        false,
        true,
        true,
        Some(9),
        Some(-1)
    ));
    assert!(!reusable_native_binding(
        false,
        true,
        false,
        Some(9),
        Some(0)
    ));
    assert!(reusable_native_binding(
        true,
        false,
        false,
        Some(9),
        Some(0)
    ));
}
