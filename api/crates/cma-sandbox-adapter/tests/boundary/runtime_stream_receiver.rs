use cma_sandbox_adapter::{
    model_pod_binding::PodBinding,
    runtime_stream_receiver::{verify_paused_receiver_absent, ReceiverSubject},
    runtime_stream_receiver_policy::{
        receiver_captured_identity, receiver_transition_generation, retired_member_state,
        retired_pod_absence, retired_receiver_identity, retired_second_read_needed,
        ReceiverTransition,
    },
};
use serde_json::json;
use std::{cell::RefCell, future::ready};

fn captured() -> PodBinding {
    PodBinding {
        sandbox_name: "sandbox".into(),
        sandbox_uid: "member-uid".into(),
        pod_name: "previous-pod".into(),
        pod_uid: "pod-uid".into(),
        pod_ip: "192.0.2.2".parse().unwrap(),
        runtime_generation: Some(2),
        runtime_container_id: None,
        runtime_restart_count: None,
    }
}

#[test]
fn retired_receiver_policy_keeps_each_original_witness() {
    let mut binding = captured();
    for (generation, captured_generation, expected) in [
        (2, Some(2), true),
        (2, Some(1), false),
        (2, None, false),
        (0, Some(0), false),
    ] {
        binding.runtime_generation = captured_generation;
        assert_eq!(
            retired_receiver_identity(
                "sandbox", "member-uid", &binding.sandbox_name, &binding.sandbox_uid,
                &binding.pod_uid, generation, binding.runtime_generation,
            ),
            expected,
        );
    }
    for (name, deleting, sandbox, expected) in [
        ("sandbox", true, Some("logical"), true),
        ("other", true, Some("logical"), false),
        ("sandbox", false, Some("logical"), false),
        ("sandbox", true, Some("other"), false),
        ("sandbox", true, None, false),
    ] {
        assert_eq!(
            retired_member_state(name, "sandbox", deleting, sandbox, "logical"),
            expected,
        );
    }
    for (captured_name, first, second, read_second, absent) in [
        ("sandbox", Some("31"), None, false, true),
        ("previous-pod", Some("31"), Some("32"), true, true),
        ("previous-pod", Some("31"), None, true, false),
        ("previous-pod", None, Some("32"), false, false),
    ] {
        assert_eq!(retired_second_read_needed("sandbox", captured_name, first), read_second);
        assert_eq!(retired_pod_absence("sandbox", captured_name, first, second), absent);
    }
}

#[test]
fn receiver_subject_rule_distinguishes_transition_generations() {
    for captured in [None, Some(0), Some(1), Some(2), Some(3)] {
        assert_eq!(
            receiver_transition_generation(ReceiverTransition::Replacement, captured, 2),
            captured == Some(1)
        );
        assert_eq!(
            receiver_transition_generation(ReceiverTransition::Pause, captured, 2),
            matches!(captured, Some(1 | 2))
        );
        assert_eq!(
            receiver_transition_generation(ReceiverTransition::Retirement, captured, 2),
            captured == Some(2)
        );
    }
    assert!(receiver_captured_identity(
        "sandbox", "uid", "sandbox", "uid", "pod"
    ));
    assert!(!receiver_captured_identity(
        "sandbox", "uid", "other", "uid", "pod"
    ));
    assert!(!receiver_captured_identity(
        "sandbox", "uid", "sandbox", "other", "pod"
    ));
    assert!(!receiver_captured_identity(
        "sandbox", "uid", "sandbox", "uid", ""
    ));
}

#[tokio::test]
async fn pause_receiver_requires_the_suspended_member_and_both_absences() {
    for (generation, second_absent, expected, expected_reads) in [
        (
            "2",
            true,
            Ok(()),
            &["member", "sandbox", "previous-pod", "member"][..],
        ),
        (
            "2",
            false,
            Err("Suspended Sandbox receiver absence is unconfirmed"),
            &["member", "sandbox", "previous-pod"][..],
        ),
        (
            "3",
            true,
            Err("Suspended Sandbox receiver absence is unconfirmed"),
            &["member"][..],
        ),
    ] {
        let object: kube::api::DynamicObject = serde_json::from_value(json!({
            "apiVersion": "agents.x-k8s.io/v1beta1",
            "kind": "Sandbox",
            "metadata": {
                "name": "sandbox",
                "uid": "member-uid",
                "resourceVersion": "21",
                "annotations": { "cma/sandbox": "logical", "cma/runtime-generation": generation }
            },
            "spec": { "operatingMode": "Suspended" },
        }))
        .unwrap();
        let captured = captured();
        let reads = RefCell::new(Vec::new());
        let result = verify_paused_receiver_absent(
            ReceiverSubject {
                name: "sandbox",
                uid: "member-uid",
                sandbox_id: "logical",
                generation: 2,
                captured: &captured,
            },
            || {
                reads.borrow_mut().push("member");
                ready(Ok(Some(object.clone())))
            },
            |name| {
                reads.borrow_mut().push(name);
                ready(Ok(
                    (name == "sandbox" || second_absent).then(|| "witness".to_owned())
                ))
            },
            str::to_owned,
            str::to_owned,
        )
        .await;
        assert_eq!(
            result.as_ref().map_err(String::as_str),
            expected.as_ref().map_err(|e| *e)
        );
        assert_eq!(reads.into_inner(), expected_reads);
    }
}
