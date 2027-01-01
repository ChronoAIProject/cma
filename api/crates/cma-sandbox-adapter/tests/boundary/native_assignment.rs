use cma_sandbox_adapter::{
    model_pod_binding::PodBinding,
    native_assignment::assign_native_runtime,
    native_runtime_proof::{prove_native_runtime, NativeRuntimeProof},
};
use http::{Request, Response};
use kube::{api::DynamicObject, client::Body, Api, Client};
use serde_json::json;
use std::{cell::Cell, convert::Infallible, future::ready};
use tower::service_fn;

fn member(annotation: &str, image: &str) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "metadata":{"name":"member","uid":"member-uid","annotations":{"test/owner":annotation}},
        "spec":{"image":image},
    }))
    .unwrap()
}

fn binding(pod_uid: &str) -> PodBinding {
    PodBinding {
        sandbox_name: "member".to_owned(),
        sandbox_uid: "member-uid".to_owned(),
        pod_name: "member".to_owned(),
        pod_uid: pod_uid.to_owned(),
        pod_ip: "192.0.2.11".parse().unwrap(),
        runtime_generation: Some(1),
        runtime_container_id: Some("container".to_owned()),
        runtime_restart_count: Some(0),
    }
}

async fn proof(pod_uid: &str, annotation: &str, image: &str) -> NativeRuntimeProof {
    let service = service_fn(|_: Request<Body>| async move {
        Ok::<_, Infallible>(Response::new(Body::from(
            br#"{"apiVersion":"v1","kind":"Pod","metadata":{"name":"member"}}"#.to_vec(),
        )))
    });
    prove_native_runtime(
        &Api::namespaced(Client::new(service, "fixture"), "fixture"),
        "member",
        ready(Ok((member(annotation, image), None, false))),
        |_| Ok::<_, ()>(()),
        |_, result| {
            assert!(result.unwrap().is_some());
            Ok(binding(pod_uid))
        },
        || Ok("request".to_owned()),
        || Ok("home".to_owned()),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn native_assignment_refusal_precedes_delivery() {
    let member = member("owner", "image");
    let binding = binding("pod-uid");
    for (policy, expected) in [
        (Err("template"), "template"),
        (Err("hold"), "validate"),
        (Ok(()), "validate"),
    ] {
        let found = assign_native_runtime(
            &member,
            &binding,
            false,
            ready(policy),
            || Err("validate"),
            || panic!(),
            || ready(Err::<NativeRuntimeProof, _>("proof")),
            |proof| proof,
            |error| *error == "hold",
            |_, _| panic!(),
            || ready(Ok::<(), _>(())),
            |_| "unused",
        )
        .await;
        assert_eq!(found, Err(expected));
    }
}

#[tokio::test]
async fn native_assignment_preserves_the_preflight_and_post_delivery_evidence() {
    let member = member("owner", "image");
    let binding = binding("pod-uid");
    let pool = assign_native_runtime(
        &member,
        &binding,
        true,
        ready(Ok(())),
        || Ok(()),
        || Ok(()),
        || ready(Err::<NativeRuntimeProof, _>("unexpected proof")),
        |proof| proof,
        |_| false,
        |observed, policy| {
            assert_eq!(observed, &member);
            policy
        },
        || ready(Ok("receipt")),
        |message| {
            if message.contains("before") {
                "before"
            } else {
                "after"
            }
        },
    )
    .await;
    assert_eq!(pool, Ok("receipt"));

    let wrong = proof("wrong-pod", "owner", "image").await;
    let before = assign_native_runtime(
        &member,
        &binding,
        false,
        ready(Ok(())),
        || Ok(()),
        || panic!(),
        {
            let mut before = Some(wrong);
            move || ready(Ok(before.take().unwrap()))
        },
        |proof| proof,
        |_| false,
        |_, policy| policy,
        || -> std::future::Ready<Result<(), &str>> {
            panic!("delivery ran before the Pod qualified")
        },
        |message| {
            if message.contains("before") {
                "before"
            } else {
                "after"
            }
        },
    )
    .await;
    assert_eq!(before, Err("before"));

    for (pod, owner, image, expected) in [
        ("pod-uid", "owner", "image", Ok("receipt")),
        ("changed", "owner", "image", Err("after")),
        ("pod-uid", "other", "image", Err("after")),
        ("pod-uid", "owner", "other", Err("after")),
    ] {
        let mut evidence = [
            proof("pod-uid", "owner", "image").await,
            proof(pod, owner, image).await,
        ]
        .into_iter();
        let sent = Cell::new(false);
        let actual = assign_native_runtime(
            &member,
            &binding,
            false,
            ready(Ok(())),
            || Ok(()),
            || panic!(),
            || ready(Ok(evidence.next().unwrap())),
            |proof| proof,
            |_| false,
            |observed, policy| {
                assert_eq!(observed, &member);
                policy
            },
            || {
                sent.set(true);
                ready(Ok("receipt"))
            },
            |_| "after",
        )
        .await;
        assert!(sent.get());
        assert!(evidence.next().is_none());
        assert_eq!(actual, expected);
    }
}
