use cma_runtime_wire::{
    prepared_agent_status::PreparedAgentStatusRequest, runtime_status::RuntimeStatusRequest,
    wire::RequestFrame, AgentSlot, ConversationId,
};
use cma_sandbox_adapter::{
    model_pod_binding::PodBinding,
    native_runtime_proof::{
        native_status_reply_is_current, native_status_target, prove_native_runtime,
    },
    runtime_proof_policy::{
        native_runtime_home_scope, native_runtime_origin_matches, native_runtime_template,
        native_status_admission, native_status_requires_assignment, native_status_scope,
        NativeStatusAdmission,
    },
};
use http::{Method, Request, Response};
use kube::{api::DynamicObject, client::Body, Api, Client};
use serde_json::json;
use std::{cell::Cell, convert::Infallible};
use tower::service_fn;

#[test]
fn native_status_routes_both_wire_frames_and_preserves_scope() {
    let runtime = RequestFrame::RuntimeStatus(RuntimeStatusRequest {
        sandbox_id: "runtime-sandbox".into(),
        generation: 7,
        home_identity: "runtime-home".into(),
    });
    let prepared = RequestFrame::PreparedAgentStatus(PreparedAgentStatusRequest {
        sandbox_id: "prepared-sandbox".into(),
        generation: 8,
        home_identity: "prepared-home".into(),
        boot_id: "b".repeat(32),
        workspace_id: "workspace".into(),
        slot: AgentSlot("agent".into()),
        open_rt_op_id: "c".repeat(64),
        conversation_id: ConversationId::new("conversation"),
        authority_fence: 9,
    });
    assert_eq!(
        native_status_target(&runtime),
        Some(("runtime-sandbox", 7, "runtime-home"))
    );
    assert_eq!(
        native_status_target(&prepared),
        Some(("prepared-sandbox", 8, "prepared-home"))
    );
    assert_eq!(native_status_target(&RequestFrame::Resources), None);
    assert!(!native_status_requires_assignment(false, false));
    assert!(native_status_requires_assignment(true, false));
    assert!(native_status_requires_assignment(false, true));
    assert!(native_status_requires_assignment(true, true));
    for (frame, route) in [
        (runtime, NativeStatusAdmission::RequiresAdmittedReads),
        (prepared, NativeStatusAdmission::RequiresAdmittedReads),
        (RequestFrame::Resources, NativeStatusAdmission::Exchange),
    ] {
        let status = native_status_target(&frame).is_some();
        assert_eq!(
            native_status_admission(false, status),
            NativeStatusAdmission::InvalidPlan
        );
        assert_eq!(native_status_admission(true, status), route);
    }
}

#[test]
fn native_status_scope_uses_exact_acknowledged_values() {
    let requested = ("sandbox", 7, "home");
    assert!(native_status_scope(requested, ("sandbox", 7, Some("home"))));
    assert!(!native_status_scope(requested, ("other", 7, Some("home"))));
    assert!(!native_status_scope(
        requested,
        ("sandbox", 8, Some("home"))
    ));
    assert!(!native_status_scope(
        requested,
        ("sandbox", 7, Some("other"))
    ));
    assert!(!native_status_scope(requested, ("sandbox", 7, None)));
}

#[test]
fn native_status_reply_checks_pod_before_assignment() {
    let assigned = PodBinding {
        sandbox_name: "sandbox".into(),
        sandbox_uid: "sandbox-uid".into(),
        pod_name: "pod".into(),
        pod_uid: "pod-uid".into(),
        pod_ip: "127.0.0.1".parse().unwrap(),
        runtime_generation: Some(7),
        runtime_container_id: Some("container".into()),
        runtime_restart_count: Some(0),
    };
    let mut replaced = assigned.clone();
    replaced.runtime_restart_count = Some(1);
    assert!(!native_status_reply_is_current(
        &replaced,
        &assigned,
        || { panic!("a replaced process must refuse before reading the current assignment") }
    ));
    for matches in [false, true] {
        let checked = Cell::new(false);
        assert_eq!(
            native_status_reply_is_current(&assigned, &assigned, || {
                assert!(!checked.replace(true));
                matches
            }),
            matches,
        );
        assert!(checked.get());
    }
}

#[test]
fn native_runtime_decisions_retain_scope_name_uid_and_template() {
    assert!(native_runtime_home_scope(true, Some("one"), "one"));
    assert!(!native_runtime_home_scope(false, Some("one"), "one"));
    assert!(!native_runtime_home_scope(true, Some("other"), "one"));
    assert!(!native_runtime_home_scope(true, None, "one"));
    assert!(native_runtime_origin_matches(
        Some("member"),
        "uid",
        "member",
        "uid"
    ));
    assert!(!native_runtime_origin_matches(None, "uid", "member", "uid"));
    assert!(!native_runtime_origin_matches(
        Some("other"),
        "uid",
        "member",
        "uid"
    ));
    assert!(!native_runtime_origin_matches(
        Some("member"),
        "other",
        "member",
        "uid"
    ));
    assert_eq!(native_runtime_template(true, Err("provider")), Ok(()));
    assert_eq!(
        native_runtime_template(false, Err("provider")),
        Err("provider")
    );
}

#[tokio::test]
async fn runtime_proof_keeps_home_before_pod_and_request_before_home_identity() {
    let service = service_fn(|request: Request<Body>| async move {
        assert_eq!(request.method(), Method::GET);
        assert_eq!(
            request.uri().path(),
            "/api/v1/namespaces/fixture/pods/member"
        );
        Ok::<_, Infallible>(Response::new(Body::from(
            br#"{"apiVersion":"v1","kind":"Pod","metadata":{"name":"member","uid":"pod-uid"}}"#
                .to_vec(),
        )))
    });
    let pods = Api::namespaced(Client::new(service, "fixture"), "fixture");
    let failed = prove_native_runtime(
        &pods,
        "member",
        std::future::ready(Err("home")),
        |_| panic!(),
        |_, _| panic!(),
        || panic!(),
        || panic!(),
    )
    .await;
    assert!(matches!(failed, Err("home")));

    let member: DynamicObject = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox", "metadata":{"name":"member","uid":"member-uid"},
    })).unwrap();
    let order = Cell::new(0);
    let proof = prove_native_runtime(
        &pods,
        "member",
        std::future::ready(Ok((member, None, false))),
        |observed| {
            assert_eq!(observed.metadata.uid.as_deref(), Some("member-uid"));
            order.set(1);
            Ok::<_, &str>(())
        },
        |_, response| {
            assert_eq!(order.replace(2), 1);
            let pod = response.unwrap().unwrap();
            Ok(PodBinding {
                sandbox_name: "member".to_owned(),
                sandbox_uid: "member-uid".to_owned(),
                pod_name: pod.metadata.name.unwrap(),
                pod_uid: pod.metadata.uid.unwrap(),
                pod_ip: "192.0.2.11".parse().unwrap(),
                runtime_generation: Some(1),
                runtime_container_id: Some("container".to_owned()),
                runtime_restart_count: Some(0),
            })
        },
        || {
            assert_eq!(order.replace(3), 2);
            Ok("request".to_owned())
        },
        || {
            assert_eq!(order.replace(4), 3);
            Ok("home".to_owned())
        },
    )
    .await
    .unwrap();
    assert_eq!(order.get(), 4);
    assert_eq!(proof.pod().pod_uid, "pod-uid");
    assert!(matches!(
        proof.matches_identities(|| Ok::<_, &str>("other".to_owned()), || panic!()),
        Ok(false)
    ));
    assert!(matches!(
        proof.matches_identities(|| Err("request error"), || panic!()),
        Err("request error")
    ));
    for (home, expected) in [("home", true), ("other", false)] {
        assert_eq!(
            proof.matches_identities(|| Ok::<_, ()>("request".to_owned()), || Ok(home.to_owned())),
            Ok(expected)
        );
    }
}
