use cma_sandbox_adapter::{
    pool_claim_guard::{observe_pool_claim, PoolClaimGuardError},
    pool_claim_guard_policy::pool_claim_guard_enabled,
    pool_model_records::NativePoolClaim,
};
use http::{Method, Request, Response};
use kube::{
    api::DynamicObject,
    client::Body,
    core::{ApiResource, GroupVersionKind},
    Api, Client, ResourceExt,
};
use serde_json::json;
use std::{
    convert::Infallible,
    future::ready,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tower::service_fn;

fn claim(sandbox: Option<&str>) -> NativePoolClaim<&'static str> {
    NativePoolClaim {
        request: "original request",
        name: "original claim".into(),
        uid: "claim-uid".into(),
        resource_version: "17".into(),
        sandbox_name: sandbox.map(str::to_owned),
    }
}

#[tokio::test]
async fn native_claim_guard_uses_original_assignment_before_pod() {
    assert!(!pool_claim_guard_enabled(false, false));
    assert!(!pool_claim_guard_enabled(false, true));
    assert!(!pool_claim_guard_enabled(true, false));
    assert!(pool_claim_guard_enabled(true, true));

    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let service = service_fn(move |request: Request<Body>| {
        assert_eq!(request.method(), Method::GET);
        count.fetch_add(1, Ordering::Relaxed);
        let (code, value) = match request.uri().path() {
            "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member" => (
                200,
                json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox", "metadata":{"name":"member","uid":"member-uid"}}),
            ),
            "/api/v1/namespaces/fixture/pods/member" => (
                429,
                json!({"apiVersion":"v1","kind":"Status","code":429,"status":"Failure","reason":"TooManyRequests","message":"rate"}),
            ),
            path => panic!("unexpected read {path}"),
        };
        async move {
            Ok::<_, Infallible>(
                Response::builder()
                    .status(code)
                    .body(Body::from(serde_json::to_vec(&value).unwrap()))
                    .unwrap(),
            )
        }
    });
    let client = Client::new(service, "fixture");
    let members = Api::namespaced_with(
        client.clone(),
        "fixture",
        &ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
            "sandboxes",
        ),
    );
    let pods: Api<DynamicObject> = Api::namespaced_with(
        client,
        "fixture",
        &ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk("", "v1", "Pod"), "pods"),
    );
    let refused_claim = observe_pool_claim::<&str, (), &str, _>(
        &members,
        &pods,
        ready(Err("claim refused")),
        |_, _| panic!(),
        |_, _, _| panic!(),
        |_, _| panic!(),
    )
    .await;
    assert!(matches!(
        refused_claim,
        Err(PoolClaimGuardError::Authority("claim refused"))
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    let no_assignment = observe_pool_claim::<_, (), &str, _>(
        &members,
        &pods,
        ready(Ok(claim(None))),
        |_, _| panic!(),
        |_, _, _| panic!(),
        |_, _| panic!(),
    )
    .await;
    assert!(matches!(
        no_assignment,
        Err(PoolClaimGuardError::Unassigned)
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let changed = observe_pool_claim::<_, (), &str, _>(
        &members,
        &pods,
        ready(Ok(claim(Some("member")))),
        |member, claim| {
            assert_eq!(member.uid().as_deref(), Some("member-uid"));
            assert_eq!(claim.name, "original claim");
            assert_eq!(claim.uid, "claim-uid");
            assert_eq!(claim.request, "original request");
            Err("wrong authority")
        },
        |_, _, _| panic!(),
        |_, _| panic!(),
    )
    .await;
    assert!(matches!(
        changed,
        Err(PoolClaimGuardError::Authority("wrong authority"))
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    let rate = observe_pool_claim::<_, (), &str, _>(
        &members,
        &pods,
        ready(Ok(claim(Some("member")))),
        |_, _| Ok(()),
        |_, _, _| panic!(),
        |_, _| panic!(),
    )
    .await;
    assert!(
        matches!(rate, Err(PoolClaimGuardError::Provider(kube::Error::Api(error))) if error.code == 429)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 4);

    let client = Client::new(
        service_fn(|request: Request<Body>| async move {
            let value = if request.uri().path().contains("/sandboxes/") {
                json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","metadata":{"name":"member","uid":"member-uid"}})
            } else {
                json!({"apiVersion":"v1","kind":"Pod","metadata":{"name":"member","uid":"pod-uid"}})
            };
            Ok::<_, Infallible>(Response::new(Body::from(
                serde_json::to_vec(&value).unwrap(),
            )))
        }),
        "fixture",
    );
    let members = Api::namespaced_with(
        client.clone(),
        "fixture",
        &ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
            "sandboxes",
        ),
    );
    let pods = Api::namespaced_with(
        client,
        "fixture",
        &ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk("", "v1", "Pod"), "pods"),
    );
    for owned in [false, true] {
        let result = observe_pool_claim::<_, _, &str, _>(
            &members,
            &pods,
            ready(Ok(claim(Some("member")))),
            |_, _| Ok(()),
            |pod, name, uid| {
                assert_eq!(name, "member");
                assert_eq!(uid, "member-uid");
                assert_eq!(pod.uid().as_deref(), Some("pod-uid"));
                owned
            },
            |_, pod| Ok(pod.uid().unwrap()),
        )
        .await;
        if owned {
            assert!(matches!(result, Ok(uid) if uid == "pod-uid"));
        } else {
            assert!(matches!(result, Err(PoolClaimGuardError::PodUnavailable)));
        }
    }
}
