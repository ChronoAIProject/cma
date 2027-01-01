use cma_sandbox_adapter::hosted_provider_receiver_selection_policy::*;
use cma_sandbox_adapter::receiver_renewal::{RenewalPod, RenewalPodIp};

#[test]
fn receiver_identity_preserves_all_coordinates() {
    let pod = RetirementIdentity {
        uid: "uid-a",
        container: Some("container-a"),
        restart: Some(0),
    };
    for changed in [
        RetirementIdentity {
            uid: "uid-b",
            ..pod
        },
        RetirementIdentity {
            container: None,
            ..pod
        },
        RetirementIdentity {
            container: Some(""),
            ..pod
        },
        RetirementIdentity {
            restart: None,
            ..pod
        },
        RetirementIdentity {
            restart: Some(1),
            ..pod
        },
    ] {
        assert!(!retirement_identity_matches(changed, pod));
    }
    assert!(retirement_identity_matches(pod, pod));
    let native = NativeIdentity {
        epoch: 3,
        sandbox: Some("sandbox-a"),
        request_digest: Some("digest-a"),
    };
    for changed in [
        NativeIdentity { epoch: 4, ..native },
        NativeIdentity {
            sandbox: Some(""),
            ..native
        },
        NativeIdentity {
            sandbox: None,
            ..native
        },
        NativeIdentity {
            request_digest: None,
            ..native
        },
        NativeIdentity {
            request_digest: Some("digest-b"),
            ..native
        },
    ] {
        assert!(!native_identity_matches(changed, native));
    }
    assert!(native_identity_matches(native, native));
}

#[test]
fn selected_receiver_requires_exact_pod_and_ip_family() {
    let pod = RetirementIdentity {
        uid: "uid-a",
        container: Some("container-a"),
        restart: Some(0),
    };
    for (observation, address, host, exact) in [
        (
            Some(pod),
            RenewalPodIp::V4(7),
            Some(RenewalPodIp::V4(7)),
            true,
        ),
        (
            Some(pod),
            RenewalPodIp::V6(7),
            Some(RenewalPodIp::V6(7)),
            true,
        ),
        (
            Some(pod),
            RenewalPodIp::V4(7),
            Some(RenewalPodIp::V6(7)),
            false,
        ),
        (
            Some(pod),
            RenewalPodIp::V6(7),
            Some(RenewalPodIp::V6(8)),
            false,
        ),
        (Some(pod), RenewalPodIp::V4(7), None, false),
        (None, RenewalPodIp::V4(7), Some(RenewalPodIp::V4(7)), false),
        (
            Some(RetirementIdentity {
                restart: Some(1),
                ..pod
            }),
            RenewalPodIp::V4(7),
            Some(RenewalPodIp::V4(7)),
            false,
        ),
    ] {
        assert_eq!(
            selected_receiver_matches(observation, pod, address, host),
            exact
        );
    }
}

#[test]
fn retry_snapshot_requires_every_original_observation() {
    let pod = RenewalPod {
        handle: "runtime-a",
        transport_epoch: 0,
        transport_sandbox_id: None,
        request_digest: None,
        sandbox_name: "sandbox-a",
        sandbox_uid: "sandbox-uid-a",
        pod_name: "pod-a",
        pod_uid: "uid-a",
        ip: RenewalPodIp::V4(7),
        generation: Some(2),
        container_id: Some("container-a"),
        restart_count: Some(0),
    };
    let target = RetirementTarget {
        handle: "runtime-a",
        identity: RetirementIdentity {
            uid: "uid-a",
            container: Some("container-a"),
            restart: Some(0),
        },
    };
    let original = ReceiverSnapshot {
        retirement: Some(target),
        identity: Some(NativeIdentity {
            epoch: 3,
            sandbox: Some("sandbox-a"),
            request_digest: Some("digest-a"),
        }),
        binding: Some(pod),
    };
    assert!(receiver_snapshot_matches(original, original));
    assert!(retry_receiver_matches(original, original));
    for different in [
        ReceiverSnapshot {
            retirement: None,
            ..original
        },
        ReceiverSnapshot {
            retirement: Some(RetirementTarget {
                handle: "runtime-b",
                ..target
            }),
            ..original
        },
        ReceiverSnapshot {
            identity: None,
            ..original
        },
        ReceiverSnapshot {
            binding: None,
            ..original
        },
        ReceiverSnapshot {
            binding: Some(RenewalPod {
                pod_uid: "uid-b",
                ..pod
            }),
            ..original
        },
        ReceiverSnapshot {
            binding: Some(RenewalPod {
                ip: RenewalPodIp::V6(7),
                ..pod
            }),
            ..original
        },
        ReceiverSnapshot {
            binding: Some(RenewalPod {
                generation: Some(3),
                ..pod
            }),
            ..original
        },
        ReceiverSnapshot {
            binding: Some(RenewalPod {
                restart_count: Some(1),
                ..pod
            }),
            ..original
        },
    ] {
        assert!(!receiver_snapshot_matches(original, different));
        assert!(!retry_receiver_matches(original, different));
    }
    let unbound = ReceiverSnapshot {
        retirement: None,
        identity: None,
        binding: None,
    };
    assert!(receiver_snapshot_matches(unbound, unbound));
    assert!(!retry_receiver_matches(unbound, unbound));
}

#[test]
fn retry_control_preserves_url_and_token_absence() {
    let original = "http://fixture.invalid/";
    assert!(retry_control_matches(original, Some(original), None, None));
    assert!(retry_control_matches(
        original,
        Some(original),
        Some("token"),
        Some("token")
    ));
    assert!(!retry_control_matches(original, None, None, None));
    assert!(!retry_control_matches(
        original,
        Some("http://other.invalid/"),
        None,
        None
    ));
    assert!(!retry_control_matches(
        original,
        Some(original),
        None,
        Some("")
    ));
    assert!(!retry_control_matches(
        original,
        Some(original),
        Some("a"),
        Some("b")
    ));
}

#[test]
fn acknowledgement_and_live_owner_require_exact_coordinates() {
    use cma_sandbox_adapter::hosted_acp_declaration::ReadyOwner;
    let original = || ReadyOwner {
        protocol: 1,
        agent_id: "agent",
        instance_id: "instance",
        epoch: 3,
    };
    assert_eq!(
        owner_acknowledgement_refusal(1, 1, original(), original()),
        None
    );
    assert!(current_receiver_owner_matches(Some(original()), original()));
    assert!(receiver_lease_owner_matches(
        original(),
        original(),
        "agent"
    ));
    assert!(!current_receiver_owner_matches(None, original()));
    for changed in [
        ReadyOwner {
            protocol: 2,
            ..original()
        },
        ReadyOwner {
            agent_id: "other",
            ..original()
        },
        ReadyOwner {
            instance_id: "other",
            ..original()
        },
        ReadyOwner {
            epoch: 4,
            ..original()
        },
    ] {
        let foreign = || ReadyOwner {
            protocol: changed.protocol,
            agent_id: changed.agent_id,
            instance_id: changed.instance_id,
            epoch: changed.epoch,
        };
        assert_eq!(
            owner_acknowledgement_refusal(2, 1, foreign(), original()),
            Some(AcknowledgementRefusal::ProtocolMismatch)
        );
        assert_eq!(
            owner_acknowledgement_refusal(1, 1, foreign(), original()),
            Some(AcknowledgementRefusal::AuthorityLost)
        );
        assert!(!current_receiver_owner_matches(Some(foreign()), original()));
        assert!(!receiver_lease_owner_matches(
            foreign(),
            original(),
            "agent"
        ));
    }
    assert!(!receiver_lease_owner_matches(
        original(),
        original(),
        "other"
    ));
}

#[test]
fn native_lease_requires_nonempty_sandbox_and_positive_generation() {
    assert_eq!(native_lease_identity(None), Ok(None));
    for (sandbox, generation, expected) in [
        (None, Some(1), Err(())),
        (Some(""), Some(1), Err(())),
        (Some("sandbox"), None, Err(())),
        (Some("sandbox"), Some(0), Err(())),
        (Some("sandbox"), Some(1), Ok(Some(("sandbox", 1)))),
        (
            Some("sandbox"),
            Some(u64::MAX),
            Ok(Some(("sandbox", u64::MAX))),
        ),
    ] {
        assert_eq!(
            native_lease_identity(Some(NativeLeaseObservation {
                sandbox,
                generation
            })),
            expected
        );
    }
}

#[test]
fn held_receiver_cache_requires_both_current_observations() {
    for prerequisite in [false, true] {
        for observed in [None, Some(false), Some(true)] {
            assert_eq!(
                held_receiver_cache_admitted(prerequisite, observed),
                prerequisite && observed == Some(true)
            );
        }
    }
}
