use cma_sandbox_adapter::{
    metric_candidates::{metric_candidate, metric_candidates, MetricCandidate},
    metric_observation::{metric_identity, metric_runtime, MetricIdentity, MetricRuntime},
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
use std::{collections::VecDeque, convert::Infallible, sync::Mutex, time::Duration};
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

#[tokio::test(start_paused = true)]
async fn metric_identity_retains_home_on_runtime_refusal() {
    let runtime = || MetricRuntime {
        pod: binding(),
        generation: 77,
        cpu_limit_cores: Some(1.25),
        memory_limit_bytes: Some(4_294_967_296.),
    };
    let read_home = || async {
        Ok((
            MetricIdentity {
                namespace: "fixture".into(),
                deployment: "fixture".into(),
                native_sandbox_uid: "member-uid".into(),
                claim_uid: "claim-uid".into(),
                pvc_name: "home-member".into(),
                pvc_uid: "volume-uid".into(),
                runtime: Some(MetricRuntime {
                    generation: 12,
                    ..runtime()
                }),
            },
            member(),
        ))
    };
    let read_runtime = |member: DynamicObject, request, generation| async move {
        assert_eq!(member.metadata.uid.as_deref(), Some("member-uid"));
        assert_eq!(generation, 77);
        match request {
            "active" => Ok(runtime()),
            "refused" => Err("runtime unavailable"),
            "slow" => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                Ok(runtime())
            }
            _ => panic!("unexpected runtime call"),
        }
    };
    for (request, generation, seconds) in [
        (None, Some(12), 0),
        (Some(("active", 77)), Some(77), 0),
        (Some(("refused", 77)), None, 0),
        (Some(("slow", 77)), None, 2),
    ] {
        let started = tokio::time::Instant::now();
        let identity = metric_identity(read_home(), request, read_runtime, |_| "outer timeout")
            .await
            .unwrap();
        assert_eq!(started.elapsed(), Duration::from_secs(seconds));
        assert_eq!(identity.pvc_uid, "volume-uid");
        assert_eq!(identity.pvc_name, "home-member");
        assert_eq!(identity.claim_uid, "claim-uid");
        assert_eq!(
            identity.runtime.as_ref().map(|value| value.generation),
            generation
        );
        if let Some(value) = identity.runtime {
            assert_eq!(value.pod.pod_uid, "pod-uid");
            assert_eq!(value.cpu_limit_cores, Some(1.25));
        }
    }
    let result = metric_identity(
        async { Err("home refused") },
        Some(("active", 77)),
        |_, _, _| async { panic!("runtime read after Home refusal") },
        |_| "outer timeout",
    )
    .await;
    assert!(matches!(result, Err("home refused")));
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

#[tokio::test]
async fn metric_census_preserves_mixed_page_and_provider_failure() {
    const INCOMING: &str = "in +/%=";
    const OUTGOING: &str = "next +/%=";
    let mut allowed = pod();
    allowed["metadata"]["name"] = json!("allowed");
    let mut refused = pod();
    refused["metadata"]["name"] = json!("refused");
    let mut missing = pod();
    missing["metadata"]["name"] = json!("missing");
    let page = json!({
        "apiVersion":"v1","kind":"PodList","metadata":{"continue":OUTGOING},
        "items":[refused, allowed, missing],
    });
    let client = Client::new(
        service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), http::Method::GET);
            assert_eq!(request.uri().path(), "/api/v1/namespaces/fixture/pods");
            let query: std::collections::BTreeMap<_, _> =
                url::form_urlencoded::parse(request.uri().query().unwrap().as_bytes()).collect();
            assert_eq!(
                query.get("labelSelector").map(|value| value.as_ref()),
                Some("fixture=owned")
            );
            assert_eq!(query.get("limit").map(|value| value.as_ref()), Some("100"));
            let reply = match query.get("continue").map(|value| value.as_ref()) {
                Some(INCOMING) => Response::new(Body::from(page.to_string().into_bytes())),
                Some(OUTGOING) => Response::builder()
                    .status(403)
                    .body(Body::from(
                        json!({
                            "apiVersion":"v1","kind":"Status","status":"Failure",
                            "message":"page disallowed","reason":"Forbidden","code":403,
                        })
                        .to_string()
                        .into_bytes(),
                    ))
                    .unwrap(),
                other => panic!("unexpected cursor: {other:?}"),
            };
            std::future::ready(Ok::<_, Infallible>(reply))
        }),
        "fixture",
    );
    let pods = Api::namespaced(client, "fixture");
    let first = metric_candidates(
        &pods,
        false,
        || "fixture=owned".into(),
        Some(INCOMING),
        |pod| {
            Box::pin(async move {
                match pod.metadata.name.as_deref() {
                    Some("allowed") => Ok(MetricCandidate {
                        namespace: "fixture".into(),
                        deployment: "deployment".into(),
                        native_uid: "native-uid".into(),
                        controller_uid: "binding-uid".into(),
                        pod: binding(),
                        pvc_name: "bound-home".into(),
                        pvc_uid: "volume-uid".into(),
                        unassigned_pool: false,
                        cpu_limit: Some(1.25),
                        memory_limit: None,
                    }),
                    Some("refused") => Err("ownership refused"),
                    Some("missing") => Err("volume missing"),
                    other => panic!("unexpected Pod: {other:?}"),
                }
            })
        },
        |_| "provider",
        |_| "timeout",
    )
    .await
    .unwrap();
    assert_eq!(first.unproven, 2);
    assert_eq!(first.next.as_deref(), Some(OUTGOING));
    let [admitted] = first.items.as_slice() else {
        panic!("expected one candidate");
    };
    assert_eq!(admitted.native_uid, "native-uid");
    assert_eq!(admitted.controller_uid, "binding-uid");
    assert_eq!(admitted.pod.pod_uid, "pod-uid");
    assert_eq!(admitted.pvc_name, "bound-home");
    assert_eq!(admitted.pvc_uid, "volume-uid");
    assert_eq!(admitted.cpu_limit, Some(1.25));

    let second = metric_candidates(
        &pods,
        false,
        || "fixture=owned".into(),
        first.next.as_deref(),
        |_| panic!("candidate qualification after a failed page"),
        |error| match error {
            kube::Error::Api(status) => (status.code, status.message),
            other => panic!("unexpected provider failure: {other}"),
        },
        |message| (0, message.to_owned()),
    )
    .await;
    assert!(matches!(second, Err((403, message)) if message == "page disallowed"));
}
