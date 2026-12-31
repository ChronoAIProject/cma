use cma_sandbox_contract::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
};

#[test]
fn observed_receiver_evidence_pins_capacity_overlap_and_bytes() {
    use cma_sandbox_contract::owner_protocol::decision_rules::*;
    let max = "é".repeat(256);
    assert_eq!(
        receiver_incarnation(&max, "pod", Some("container"), Some(0)),
        Some(("container", 0))
    );
    assert_eq!(
        receiver_incarnation(&(max + "a"), "pod", Some("container"), Some(0)),
        None
    );
    assert_eq!(
        receiver_incarnation("runtime", "", Some("container"), Some(0)),
        None
    );
    assert_eq!(
        receiver_incarnation("runtime", "pod", Some("container"), Some(-1)),
        None
    );
    assert_eq!(receiver_incarnation("runtime", "pod", None, Some(1)), None);
    assert_eq!(
        receiver_incarnation("runtime", "pod", Some("container"), None),
        None
    );
    assert!(!retain_overlap(false, 0));
    assert!(retain_overlap(false, 1));
    assert!(retain_overlap(true, 0));
    assert!(!retained_confirmation(false, false, false));
    assert!(retained_confirmation(false, false, true));
    assert!(retained_confirmation(true, false, false));
    assert!(may_record_first::<u8>(None));
    assert!(!may_record_first(Some(&42)));
    assert!(track_receiver(63, false));
    assert!(!track_receiver(64, false));
    assert!(track_receiver(64, true));
}
#[test]
fn receiver_history_preserves_sent_and_success_separately() {
    use cma_sandbox_contract::owner_protocol::decision_rules::{
        confirmed_history, failure_history, failure_history_from_lookup,
    };

    let states = [(false, false), (true, false), (false, true), (true, true)];
    for first in states {
        assert_eq!(confirmed_history(first, false), (true, first.1));
        assert_eq!(confirmed_history(first, true), (true, true));
        assert_eq!(failure_history_from_lookup(first, None, false), first);
        assert_eq!(failure_history_from_lookup(first, None, true), (true, true));
        for history in states {
            assert_eq!(
                failure_history_from_lookup(first, Some(history), false),
                (first.0 || history.0, first.1 || history.1)
            );
            assert_eq!(
                failure_history_from_lookup(first, Some(history), true),
                (true, true)
            );
            assert_eq!(
                failure_history(first, history, false),
                (first.0 || history.0, first.1 || history.1)
            );
            assert_eq!(failure_history(first, history, true), (true, true));
        }
    }
}
#[test]
fn receiver_key_retains_each_identity_dimension() {
    use cma_sandbox_contract::owner_protocol::decision_rules::native_receiver_key;

    let runtime = "é".repeat(256);
    assert_eq!(
        native_receiver_key(&runtime, "pod-7", Some("container-2"), Some(i32::MAX)),
        Some((runtime.as_str(), "pod-7", "container-2", i32::MAX))
    );
    assert_eq!(native_receiver_key("runtime", "pod", None, Some(0)), None);
    assert_eq!(
        native_receiver_key("runtime", "pod", Some("container"), None),
        None
    );
    assert_eq!(
        native_receiver_key("runtime", "pod", Some("container"), Some(-1)),
        None
    );
    assert_eq!(
        native_receiver_key(&(runtime + "a"), "pod", Some("container"), Some(0)),
        None
    );
}
#[test]
fn confirmation_capacity_distinguishes_insert_and_refresh() {
    use cma_sandbox_contract::owner_protocol::decision_rules::{
        confirmation_entry, confirmation_update,
    };

    let receiver = "receiver";
    for count in [0, 63, 64, 65, usize::MAX] {
        for succeeded in [false, true] {
            assert_eq!(
                confirmation_entry::<&str>(None, count, Some((true, true)), succeeded),
                None
            );
            assert_eq!(
                confirmation_entry(Some(&receiver), count, None, succeeded),
                (count < 64).then_some((&receiver, (true, succeeded)))
            );
            assert_eq!(
                confirmation_entry(Some(&receiver), count, Some((true, true)), succeeded),
                Some((&receiver, (true, true)))
            );
            let fresh = confirmation_update(count, None, succeeded);
            assert_eq!(fresh, (count < 64).then_some((true, succeeded)));
            assert_eq!(
                confirmation_update(count, Some((true, false)), succeeded),
                Some((true, succeeded))
            );
            assert_eq!(
                confirmation_update(count, Some((true, true)), succeeded),
                Some((true, true))
            );
        }
    }
}
#[test]
fn ownership_evidence_uses_only_the_exact_bounded_incarnation() {
    use cma_runtime_wire::owner_protocol::TransportOwner;
    use cma_runtime_wire::runtime::RuntimeHandle;
    use cma_sandbox_contract::agent_sandbox::model_pod_binding::PodBinding;
    use cma_sandbox_contract::owner_protocol::{OwnershipEvidence, OwnershipReceiver};

    let owner = TransportOwner {
        protocol: 1,
        agent_id: "agent".into(),
        instance_id: "manager".into(),
        epoch: 3,
    };
    let failure = OwnershipFailure::new(OwnershipPhase::Confirm, OwnershipFailureReason::Deadline);
    let runtime = RuntimeHandle::new("runtime");
    let mut binding = PodBinding {
        sandbox_name: "sandbox".into(),
        sandbox_uid: "sandbox-uid".into(),
        pod_name: "pod".into(),
        pod_uid: "pod-uid".into(),
        pod_ip: "192.0.2.1".parse().unwrap(),
        runtime_generation: Some(3),
        runtime_container_id: Some("α".repeat(256)),
        runtime_restart_count: Some(0),
    };

    let original = OwnershipReceiver::from_native(&runtime, &binding).unwrap();
    assert_eq!(original.runtime_id(), "runtime");
    let with_other_pod = PodBinding {
        pod_uid: "other-pod".into(),
        ..binding.clone()
    };
    let with_other_container = PodBinding {
        runtime_container_id: Some("other-container".into()),
        ..binding.clone()
    };
    for source in [&with_other_pod, &with_other_container] {
        let changed = OwnershipReceiver::from_native(&runtime, source).unwrap();
        assert_eq!(changed.runtime_id(), "runtime");
        assert_ne!(changed, original);
    }
    binding.runtime_restart_count = Some(1);
    let successor = OwnershipReceiver::from_native(&runtime, &binding).unwrap();
    assert_ne!(successor, original);
    let evidence = OwnershipEvidence::default();
    evidence.confirmation(Some(&original), true);
    evidence.record(owner.clone(), Some(successor.clone()), failure, true);
    let first = evidence.first_failure().unwrap();
    assert_eq!(first.receiver(), Some(&successor));
    assert!(!first.confirmation_sent());
    assert!(!first.previously_confirmed());
    evidence.confirmation(Some(&successor), false);
    let first = evidence.first_failure().unwrap();
    assert!(first.confirmation_sent());
    assert!(!first.previously_confirmed());

    binding.runtime_container_id = Some("α".repeat(257));
    let absent = OwnershipReceiver::from_native(&runtime, &binding);
    assert!(absent.is_none());
    let uncertain = OwnershipEvidence::default();
    uncertain.confirmation(absent.as_ref(), false);
    uncertain.record(owner, absent, failure, false);
    let first = uncertain.first_failure().unwrap();
    assert!(first.receiver().is_none());
    assert!(first.confirmation_sent());
    assert!(first.previously_confirmed());
    assert!(!first.challenge_valid());
}

#[test]
fn ownership_phase_label() {
    assert_eq!(OwnershipPhase::Challenge.as_str(), "challenge");
    assert_eq!(OwnershipPhase::Confirm.as_str(), "confirm");
    assert_eq!(OwnershipPhase::Renew.as_str(), "renew");
    assert_eq!(OwnershipPhase::Revoke.as_str(), "revoke");
}

#[test]
fn ownership_reason_label() {
    assert_eq!(
        OwnershipFailureReason::MissingRoute.as_str(),
        "missing_route"
    );
    assert_eq!(
        OwnershipFailureReason::ProtocolMismatch.as_str(),
        "protocol_mismatch"
    );
    assert_eq!(
        OwnershipFailureReason::LeaseMismatch.as_str(),
        "lease_mismatch"
    );
    assert_eq!(
        OwnershipFailureReason::HttpAuthRefused.as_str(),
        "http_auth_refused"
    );
    assert_eq!(OwnershipFailureReason::HttpRefused.as_str(), "http_refused");
    assert_eq!(
        OwnershipFailureReason::MalformedReply.as_str(),
        "malformed_reply"
    );
    assert_eq!(
        OwnershipFailureReason::LocalCapacityRefused.as_str(),
        "local_capacity_refused"
    );
    assert_eq!(
        OwnershipFailureReason::TransportUnavailable.as_str(),
        "transport_unavailable"
    );
    assert_eq!(OwnershipFailureReason::Deadline.as_str(), "deadline");
    assert_eq!(
        OwnershipFailureReason::AuthorityLost.as_str(),
        "authority_lost"
    );
}

#[test]
fn ownership_http() {
    use OwnershipFailureReason::*;
    for status in 0..=u16::MAX {
        let failure = OwnershipFailure::http(OwnershipPhase::Renew, status);
        let expected = match status {
            401 | 403 => HttpAuthRefused,
            404 => MissingRoute,
            _ => HttpRefused,
        };
        assert_eq!(failure.phase, OwnershipPhase::Renew);
        assert_eq!(failure.reason, expected);
        assert_eq!(failure.http_status, Some(status));
        assert_eq!(failure.protocol, None);
        assert_eq!(failure.lease_ms, None);
    }
}

#[test]
fn ownership_snapshots_keep_the_observed_protocol_and_lease() {
    let mut failure =
        OwnershipFailure::new(OwnershipPhase::Revoke, OwnershipFailureReason::Deadline);
    assert_eq!(
        (failure.http_status, failure.protocol, failure.lease_ms),
        (None, None, None)
    );
    failure.protocol = Some(7);
    failure.lease_ms = Some(10_001);
    let updated = failure.with_status(401).with_status(403);
    assert_eq!(
        updated,
        OwnershipFailure {
            http_status: Some(403),
            ..failure
        }
    );
    assert_eq!(updated.reason, OwnershipFailureReason::Deadline);
}

#[test]
fn negotiation_count_keeps_the_original_boundaries() {
    use cma_sandbox_contract::owner_protocol::decision_rules::{
        begin_negotiation, end_negotiation,
    };
    assert_eq!(begin_negotiation(false, 0), (false, Some(1)));
    assert_eq!(begin_negotiation(false, 8), (true, Some(9)));
    assert_eq!(begin_negotiation(true, usize::MAX), (true, None));
    assert_eq!(end_negotiation(0), None);
    assert_eq!(end_negotiation(1), Some(0));
    assert_eq!(end_negotiation(8), Some(7));
}

#[test]
fn explicit_settlement_evidence_wins_over_the_failure_category() {
    use cma_sandbox_contract::owner_protocol::ownership_settlement_class;
    use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure as Failure;
    let original = OwnershipFailure::new(OwnershipPhase::Renew, OwnershipFailureReason::Deadline);
    assert_eq!(
        ownership_settlement_class(original, Some(Failure::Invalid)),
        Failure::Invalid
    );
    assert_eq!(
        ownership_settlement_class(original, None),
        Failure::Deadline
    );
}

#[test]
fn default_port_exposes_the_closed_revoke_fault_kind() {
    use cma_sandbox_contract::owner_protocol::RevokeQualificationFault;
    assert_ne!(RevokeQualificationFault::Stale, RevokeQualificationFault::Invalid);
}
