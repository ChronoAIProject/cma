use std::cell::Cell;

use cma_sandbox_adapter::{
    native_home_store::{native_home_preflight, observe_named_home_absence, NativeHomeResources},
    native_home_store_policy::{
        native_home_accepts_scope, native_home_inventory_state, native_home_members_absent,
        native_home_no_receipt_needs_inventory, native_home_route, NativeHomeRoute,
        ReceiptlessHomeState,
    },
};
use http::{Method, Request, Response};
use kube::{
    api::DynamicObject,
    client::Body,
    core::{ApiResource, GroupVersionKind},
    Api, Client,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};
use tower::service_fn;

pub(super) fn fixture(script: Vec<(Method, &'static str, Value)>) -> (Client, impl FnOnce()) {
    fixture_status(
        script
            .into_iter()
            .map(|(method, path, value)| (method, path, 200, value))
            .collect(),
    )
}

pub(super) fn fixture_status(
    script: Vec<(Method, &'static str, u16, Value)>,
) -> (Client, impl FnOnce()) {
    let calls = Arc::new(Mutex::new(VecDeque::from(script)));
    let observed = calls.clone();
    let service = service_fn(move |request: Request<Body>| {
        let (method, path, status, value) = observed
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected provider call");
        assert_eq!(request.method(), method);
        assert_eq!(request.uri().path_and_query().unwrap().as_str(), path);
        async move {
            Ok::<_, Infallible>(
                Response::builder()
                    .status(status)
                    .body(Body::from(serde_json::to_vec(&value).unwrap()))
                    .unwrap(),
            )
        }
    });
    (Client::new(service, "fixture"), move || {
        assert!(calls.lock().unwrap().is_empty())
    })
}

pub(super) fn dynamic(
    client: Client,
    group: &str,
    version: &str,
    kind: &str,
    plural: &str,
) -> Api<DynamicObject> {
    Api::namespaced_with(
        client,
        "fixture",
        &ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(group, version, kind), plural),
    )
}

#[test]
fn native_home_route_keeps_scope_and_inventory_distinct() {
    assert!(matches!(
        native_home_route(true, Some("native"), "native", Some("legacy")),
        NativeHomeRoute::Native
    ));
    assert!(matches!(
        native_home_route(true, Some("legacy"), "native", Some("legacy")),
        NativeHomeRoute::ForeignNative
    ));
    assert!(matches!(
        native_home_route(true, None, "native", Some("legacy")),
        NativeHomeRoute::ForeignNative
    ));
    assert!(matches!(
        native_home_route(false, None, "native", Some("legacy")),
        NativeHomeRoute::Legacy
    ));
    assert!(matches!(
        native_home_route(false, Some("native"), "native", Some("legacy")),
        NativeHomeRoute::ForeignLegacy
    ));
    assert!(native_home_no_receipt_needs_inventory(false));
    assert!(!native_home_no_receipt_needs_inventory(true));
    assert!(native_home_accepts_scope(
        "native",
        "native",
        Some("legacy")
    ));
    assert!(native_home_accepts_scope(
        "legacy",
        "native",
        Some("legacy")
    ));
    assert!(!native_home_accepts_scope(
        "foreign",
        "native",
        Some("legacy")
    ));
    assert!(native_home_members_absent(0));
    assert!(!native_home_members_absent(1));
    assert!(matches!(
        native_home_inventory_state(None),
        ReceiptlessHomeState::NeedReceipt
    ));
    assert!(matches!(
        native_home_inventory_state(Some(true)),
        ReceiptlessHomeState::ClaimPending
    ));
    assert!(matches!(
        native_home_inventory_state(Some(false)),
        ReceiptlessHomeState::Absent
    ));
}

#[tokio::test]
async fn native_home_discovery_requires_the_sandbox_resource() {
    for (resource, expected) in [
        ("sandboxes", Ok(())),
        (
            "sandboxclaims",
            Err("agents.x-k8s.io/v1beta1 sandboxes CRD missing"),
        ),
    ] {
        let version = json!({"major":"1","minor":"31","gitVersion":"v1.31.0-fixture","gitCommit":"fixture",
            "gitTreeState":"clean","buildDate":"2026-01-01T00:00:00Z","goVersion":"fixture","compiler":"fixture","platform":"fixture"});
        let group = json!({"kind":"APIResourceList","apiVersion":"v1","groupVersion":"agents.x-k8s.io/v1beta1",
            "resources":[{"name":resource,"singularName":"fixture","namespaced":true,"kind":"Sandbox","verbs":["get"]}]});
        let (client, done) = fixture(vec![
            (Method::GET, "/version", version),
            (Method::GET, "/apis/agents.x-k8s.io/v1beta1", group),
        ]);
        let result = native_home_preflight(&client, |_| "provider".to_owned(), str::to_owned).await;
        assert_eq!(result, expected.map_err(str::to_owned));
        done();
    }
}

#[tokio::test]
async fn native_home_absence_stops_at_the_first_survivor() {
    const CLAIM: &str =
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim";
    const MEMBER: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member";
    const VOLUME: &str = "/api/v1/namespaces/fixture/persistentvolumeclaims/home";
    let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"});
    for survivor in [0, 1, 2, 3] {
        let locations = [
            (CLAIM, "extensions.agents.x-k8s.io/v1beta1", "SandboxClaim"),
            (MEMBER, "agents.x-k8s.io/v1beta1", "Sandbox"),
            (VOLUME, "v1", "PersistentVolumeClaim"),
        ];
        let calls = locations
            .into_iter()
            .enumerate()
            .take(survivor + 1)
            .map(|(index, (path, api, kind))| {
                let value = if index == survivor {
                    json!({"apiVersion":api,"kind":kind,"metadata":{"uid":"fixture"}})
                } else {
                    missing.clone()
                };
                (
                    Method::GET,
                    path,
                    if index == survivor { 200 } else { 404 },
                    value,
                )
            })
            .collect::<Vec<_>>();
        let (client, done) = fixture_status(calls);
        let claims = dynamic(
            client.clone(),
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let members = dynamic(
            client.clone(),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        let volumes = Api::namespaced(client, "fixture");
        let called = Cell::new(false);
        let result = observe_named_home_absence(
            NativeHomeResources {
                claims: &claims,
                members: &members,
                volumes: &volumes,
            },
            "claim",
            "member",
            || {
                called.set(true);
                Ok("home".into())
            },
            |_| "provider".to_owned(),
            str::to_owned,
        )
        .await;
        assert_eq!(called.get(), survivor >= 2);
        assert_eq!(
            result,
            if survivor == 3 {
                Ok(())
            } else {
                Err("native Claim, Sandbox and PVC absence is not established".to_owned())
            }
        );
        done();
    }
}

#[tokio::test]
async fn home_descendant_reads_stop_after_first_refusal_or_survivor() {
    use cma_sandbox_adapter::native_home_store::confirm_home_descendants_absent;
    use std::cell::RefCell;

    enum ObservationError {
        Rejected(&'static str),
        Unavailable(&'static str),
    }

    let calls = RefCell::new(Vec::new());
    for (first, member_count, stop_at) in [
        (Some("home"), 0, vec!["home"]),
        (Some("name"), 0, vec!["home", "name"]),
        (Some("members"), 0, vec!["home", "name", "members"]),
        (None, 1, vec!["home", "name", "members"]),
        (
            Some("volumes"),
            0,
            vec!["home", "name", "members", "volumes"],
        ),
        (None, 0, vec!["home", "name", "members", "volumes"]),
    ] {
        calls.borrow_mut().clear();
        let check = |name| {
            calls.borrow_mut().push(name);
            if first == Some(name) {
                Err(ObservationError::Rejected(name))
            } else {
                Ok(())
            }
        };
        let result = confirm_home_descendants_absent(
            async { check("home") },
            || check("name").map(|()| "original"),
            async { check("members").map(|()| vec![(); member_count]) },
            |name| async move {
                assert_eq!(name, "original");
                check("volumes")
            },
            ObservationError::Unavailable,
        )
        .await;
        assert_eq!(*calls.borrow(), stop_at);
        match (first, member_count) {
            (Some(stage), _) => assert!(
                matches!(result, Err(ObservationError::Rejected(message)) if message == stage)
            ),
            (None, 1) => assert!(matches!(
                result,
                Err(ObservationError::Unavailable(
                    "native allocation still has a Sandbox"
                ))
            )),
            _ => assert!(result.is_ok()),
        }
    }
}
