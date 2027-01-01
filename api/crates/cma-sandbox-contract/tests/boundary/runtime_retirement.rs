use cma_runtime_wire::{owner_protocol::TransportOwner, runtime::RuntimeHandle};
use cma_sandbox_contract::runtime_retirement::{
    retirement_challenge_unavailable, retirement_receiver_identity, ChallengeRefusal,
    RetirementPod, RetirementReceiver, RetirementReceiverIdentity,
    RetirementReceiverIdentityFault::*,
};

#[test]
fn retirement_receiver_keeps_its_stored_runtime_pod_and_owner() {
    let mut receiver = RetirementReceiver {
        runtime: RuntimeHandle::new("fixture-runtime"),
        pod: RetirementPod::by_uid("fixture-pod".into()),
        owner: TransportOwner {
            protocol: 1,
            agent_id: "fixture-agent".into(),
            instance_id: "fixture-instance".into(),
            epoch: 3,
        },
    };

    let uid_only = concat!(
        r#"{"runtime":"fixture-runtime","pod":{"uid":"fixture-pod"},"#,
        r#""owner":{"protocol":1,"agent_id":"fixture-agent","instance_id":"fixture-instance","epoch":3}}"#,
    );
    assert_eq!(serde_json::to_string(&receiver).unwrap(), uid_only);
    assert_eq!(
        serde_json::from_str::<RetirementReceiver>(uid_only).unwrap(),
        receiver
    );

    receiver.pod.container_id = Some("fixture-container".into());
    receiver.pod.restart_count = Some(0);
    let incarnation = concat!(
        r#"{"runtime":"fixture-runtime","pod":{"uid":"fixture-pod","#,
        r#""container_id":"fixture-container","restart_count":0},"#,
        r#""owner":{"protocol":1,"agent_id":"fixture-agent","instance_id":"fixture-instance","epoch":3}}"#,
    );
    assert_eq!(serde_json::to_string(&receiver).unwrap(), incarnation);
    assert_eq!(
        serde_json::from_str::<RetirementReceiver>(incarnation).unwrap(),
        receiver
    );

    let mut unexpected = serde_json::to_value(&receiver).unwrap();
    unexpected["unexpected"] = true.into();
    assert!(serde_json::from_value::<RetirementReceiver>(unexpected).is_err());
}

#[test]
fn challenge_status_keeps_the_two_original_evidence_sets() {
    use ChallengeRefusal::*;

    for (status, refusal, unavailable) in [
        (0u16, None, false),
        (200, None, false),
        (400, None, false),
        (401, Some(Authentication), false),
        (402, None, false),
        (403, Some(Authentication), false),
        (404, Some(NotFound), true),
        (405, Some(MethodNotAllowed), false),
        (406, None, false),
        (409, None, false),
        (499, None, false),
        (500, Some(ServerError), true),
        (503, Some(ServerError), true),
        (599, Some(ServerError), true),
        (600, None, false),
        (u16::MAX, None, false),
    ] {
        assert_eq!(ChallengeRefusal::from_status(status), refusal, "{status}");
        assert_eq!(
            retirement_challenge_unavailable(status),
            unavailable,
            "{status}"
        );
    }

    for (refusal, retained_name) in [
        (Authentication, "authentication"),
        (NotFound, "not_found"),
        (MethodNotAllowed, "method_not_allowed"),
        (ServerError, "server_error"),
    ] {
        let stored = serde_json::json!(retained_name);
        assert_eq!(serde_json::to_value(refusal).unwrap(), stored);
        assert_eq!(
            serde_json::from_value::<ChallengeRefusal>(stored).unwrap(),
            refusal
        );
    }
}

#[test]
fn only_a_receiver_with_neither_incarnation_field_is_uid_only() {
    let uid_only = RetirementPod::by_uid("pod-fixture".into());
    assert_eq!(
        serde_json::to_value(&uid_only).unwrap(),
        serde_json::json!({"uid": "pod-fixture"})
    );

    for (fields, expected) in [
        (serde_json::json!({"uid": "pod-fixture"}), true),
        (
            serde_json::json!({"uid": "pod-fixture", "container_id": "container-fixture"}),
            false,
        ),
        (
            serde_json::json!({"uid": "pod-fixture", "restart_count": 0}),
            false,
        ),
        (
            serde_json::json!({"uid": "pod-fixture", "container_id": "container-fixture", "restart_count": 0}),
            false,
        ),
    ] {
        let receiver: RetirementPod = serde_json::from_value(fields.clone()).unwrap();
        assert_eq!(receiver.is_uid_only(), expected);
        assert_eq!(serde_json::to_value(receiver).unwrap(), fields);
    }
    assert!(serde_json::from_value::<RetirementPod>(serde_json::json!({
        "uid": "pod-fixture", "unexpected": true,
    }))
    .is_err());
}

#[test]
fn receiver_identity_keeps_refusal_order_and_original_incarnation() {
    assert_eq!(
        retirement_receiver_identity("", None, None),
        Err(MissingContainer),
    );
    assert_eq!(
        retirement_receiver_identity("", Some(""), None),
        Err(MissingRestartCount),
    );
    for (uid, container, restarts) in [
        ("", "container-fixture", 0),
        ("pod-fixture", "", 0),
        ("pod-fixture", "container-fixture", -1),
    ] {
        assert_eq!(
            retirement_receiver_identity(uid, Some(container), Some(restarts)),
            Err(InvalidIdentity),
        );
    }
    for restart_count in [0, 3] {
        assert_eq!(
            retirement_receiver_identity(
                "pod-fixture",
                Some("container-fixture"),
                Some(restart_count)
            ),
            Ok(RetirementReceiverIdentity {
                pod_uid: "pod-fixture",
                container_id: "container-fixture",
                restart_count,
            }),
        );
    }
}
