use cma_sandbox_adapter::{
    metric_candidates::{metric_candidate, metric_candidates},
    metric_observation::{metric_identity, metric_runtime, MetricIdentity},
    metric_policy::*,
    model_pod_binding::PodBinding,
};
use http::{Request, Response};
use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::DynamicObject,
    client::Body,
    core::{ApiResource, GroupVersionKind},
    Api, Client,
};
use serde_json::{json, Value};
use std::{collections::VecDeque, convert::Infallible, sync::Mutex};
use tower::service_fn;

fn binding() -> PodBinding {
    PodBinding {
        sandbox_name: "member".into(),
        sandbox_uid: "member-uid".into(),
        pod_name: "member".into(),
        pod_uid: "pod-uid".into(),
        pod_ip: "192.0.2.2".parse().unwrap(),
        runtime_generation: Some(1),
        runtime_container_id: Some("container-id".into()),
        runtime_restart_count: Some(0),
    }
}

fn pod() -> Value {
    json!({
        "apiVersion":"v1","kind":"Pod",
        "metadata":{
            "name":"member","namespace":"fixture","uid":"pod-uid",
            "ownerReferences":[{
                "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "name":"member","uid":"member-uid","controller":true
            }]
        },
        "spec":{
            "containers":[{"name":"runtime","resources":{"limits":{"cpu":"1250m","memory":"4Gi"}}}],
            "volumes":[{"name":"home","persistentVolumeClaim":{"claimName":"home-member"}}]
        }
    })
}

fn member() -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"member","namespace":"fixture","uid":"member-uid",
                    "annotations":{"cma/sandbox":"sandbox","cma/runtime-generation":"1"}}
    }))
    .unwrap()
}

fn fixture(script: Vec<(&'static str, Value)>) -> Client {
    let script = Mutex::new(VecDeque::from(script));
    let service = service_fn(move |request: Request<Body>| {
        let (path, value) = script
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected provider read");
        assert_eq!(request.method(), http::Method::GET);
        assert_eq!(request.uri().path(), path);
        async move { Ok::<_, Infallible>(Response::new(Body::from(value.to_string().into_bytes()))) }
    });
    Client::new(service, "fixture")
}

#[tokio::test]
async fn metric_observation_keeps_original_resource_and_incarnation_checks() {
    assert!(metric_nonempty(Some("opaque")));
    assert!(!metric_nonempty(Some("")));
    assert!(!metric_nonempty(None));
    for bits in [
        0,
        1,
        0x7fef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0x7ff8_0000_0000_0000,
        0x8000_0000_0000_0000,
        (-1.0f64).to_bits(),
    ] {
        let value = f64::from_bits(bits);
        assert_eq!(
            metric_positive_finite(bits),
            value.is_finite() && value > 0.0
        );
    }
    let member = member();
    let pods = Api::namespaced(
        fixture(vec![("/api/v1/namespaces/fixture/pods/member", pod())]),
        "fixture",
    );
    let result = metric_runtime(
        &pods,
        &member,
        "sandbox",
        1,
        "home-member",
        || Ok(()),
        |pod, name| pod.metadata.name.as_deref() == Some(name),
        |_, _| Ok(binding()),
        |_| "provider",
        |message| {
            if message == "metric runtime incarnation absent" {
                "incarnation"
            } else {
                "identity"
            }
        },
        |_| "missing",
    )
    .await
    .unwrap();
    assert_eq!(result.cpu_limit_cores, Some(1.25));
    assert_eq!(result.memory_limit_bytes, Some(4_294_967_296.0));
    let pods = Api::namespaced(fixture(vec![]), "fixture");
    let refusal = metric_runtime(
        &pods,
        &member,
        "sandbox",
        0,
        "home-member",
        || Ok(()),
        |_, _| true,
        |_, _| Ok(binding()),
        |_| "provider",
        |_| "identity",
        |_| "missing",
    )
    .await;
    assert!(matches!(refusal, Err("identity")));
    assert!(!metric_incarnation(Some(""), Some(0)));
    assert!(!metric_incarnation(Some("container-id"), None));
    assert!(metric_incarnation(Some("container-id"), Some(0)));
    assert!(!metric_home_volume("home", Some("other"), "home-member"));
    assert!(!metric_single_runtime(2, Some("runtime")));
}

#[tokio::test]
async fn metric_identity_retains_home_on_runtime_refusal() {
    let read_home = async {
        Ok((
            MetricIdentity {
                namespace: "fixture".into(),
                deployment: "fixture".into(),
                native_sandbox_uid: "member-uid".into(),
                claim_uid: "claim-uid".into(),
                pvc_name: "home-member".into(),
                pvc_uid: "volume-uid".into(),
                runtime: None,
            },
            member(),
        ))
    };
    let identity = metric_identity(
        read_home,
        Some(((), 1)),
        async |_, _, _| Err("runtime unavailable"),
        |_| "identity timeout",
    )
    .await
    .unwrap();
    assert_eq!(identity.pvc_uid, "volume-uid");
    assert!(identity.runtime.is_none());
}

#[tokio::test]
async fn metric_census_keeps_exact_owner_scope_and_limits() {
    let empty = Api::namespaced(fixture(vec![]), "fixture");
    assert!(matches!(
        metric_candidates(
            &empty,
            true,
            || panic!("LIST selector read in zero-LIST mode"),
            None,
            |_| Box::pin(async { panic!("item proof ran in zero-LIST mode") }),
            |_| "provider",
            |_| "zero LIST",
        )
        .await,
        Err("zero LIST")
    ));
    let actual_pod: Pod = serde_json::from_value(pod()).unwrap();
    for namespace in [Some("fixture"), Some("other"), None] {
        let mut volume = json!({
            "apiVersion":"v1","kind":"PersistentVolumeClaim",
            "metadata":{
                "name":"home-member","uid":"volume-uid",
                "ownerReferences":&actual_pod.metadata.owner_references,
            }
        });
        if let Some(namespace) = namespace {
            volume["metadata"]["namespace"] = json!(namespace);
        }
        let client = fixture(vec![
            (
                "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member",
                json!(member()),
            ),
            (
                "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member",
                volume,
            ),
        ]);
        let members = Api::namespaced_with(
            client.clone(),
            "fixture",
            &ApiResource::from_gvk_with_plural(
                &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
                "sandboxes",
            ),
        );
        let volumes = Api::namespaced(client, "fixture");
        let result = metric_candidate(
            &actual_pod,
            "fixture",
            "deployment",
            &members,
            &volumes,
            |_, name, uid| name == "member" && uid == "member-uid",
            async |_| Ok((false, "claim-uid".into())),
            |_, _| Ok(binding()),
            |_| "provider",
            |_| "identity",
        )
        .await;
        if namespace == Some("fixture") {
            let result = result.unwrap();
            assert_eq!(
                (result.pvc_name.as_str(), result.pvc_uid.as_str()),
                ("home-member", "volume-uid")
            );
            assert_eq!(result.cpu_limit, Some(1.25));
        } else {
            assert!(matches!(result, Err("identity")));
        }
    }
    assert!(metric_home_name("home"));
    assert!(!metric_home_name("other"));
    assert!(!metric_exact_text(None, "member-uid"));
    assert!(!metric_sandbox_owner(
        2,
        "Sandbox",
        "agents.x-k8s.io/v1beta1",
        Some(true)
    ));
}
