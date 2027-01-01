use cma_sandbox_adapter::{
    cleanup_inventory_policy::member_pod_absence_proved,
    native_cleanup_inventory::{
        cleanup_member, cleanup_members, complete, member_successor_pod, pod_absence_version,
        prove_retirement_volumes_absent, CleanupInventoryError, RetainedClaim, RetainedHome,
    },
    NATIVE_POOL_API_VERSION,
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
    let calls = Arc::new(Mutex::new(VecDeque::from(script)));
    let observed = calls.clone();
    let service = service_fn(move |request: Request<Body>| {
        let (method, path, value) = observed
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected provider call");
        assert_eq!(request.method(), method);
        assert_eq!(request.uri().path_and_query().unwrap().as_str(), path);
        async move {
            Ok::<_, Infallible>(Response::new(Body::from(
                serde_json::to_vec(&value).unwrap(),
            )))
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

fn pod(uid: &str, namespace: &str, version: &str, owner: Option<&str>) -> Value {
    let references = owner.into_iter().map(|uid| json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox", "name":"member", "uid":uid,
    })).collect::<Vec<_>>();
    json!({
        "apiVersion":"v1", "kind":"Pod",
        "metadata":{"name":"member", "uid":uid, "namespace":namespace,
                    "resourceVersion":version, "ownerReferences":references},
    })
}

fn pvc(name: &str, uid: &str, owner: Option<&str>) -> Value {
    let mut response = pod(uid, "fixture", "7", owner);
    response["kind"] = json!("PersistentVolumeClaim");
    response["metadata"]["name"] = json!(name);
    response
}

fn member() -> Value {
    json!({
        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "metadata":{
            "name":"member", "uid":"member-uid", "namespace":"fixture", "resourceVersion":"14",
            "ownerReferences":[{"apiVersion":NATIVE_POOL_API_VERSION, "kind":"SandboxClaim",
                                "name":"claim", "uid":"claim-uid", "controller":true}],
        },
    })
}

fn claim() -> RetainedClaim<'static> {
    RetainedClaim {
        name: "claim",
        uid: "claim-uid",
        sandbox_name: Some("member"),
        native_home: true,
    }
}

#[tokio::test]
async fn cleanup_checks_captured_pod_before_absence() {
    let path = "/api/v1/namespaces/fixture/pods/member";
    let (client, done) = fixture(vec![
        (Method::GET, path, pod("old", "fixture", "5", None)),
        (
            Method::GET,
            path,
            pod("other", "fixture", "6", Some("member-uid")),
        ),
        (
            Method::GET,
            path,
            pod("other", "fixture", "7", Some("foreign")),
        ),
        (Method::GET, path, pod("other", "fixture", "0", None)),
        (Method::GET, path, pod("old", "wrong", "9", None)),
    ]);
    let api = dynamic(client, "", "v1", "Pod", "pods");
    for expected in [
        None,
        None,
        Some("7".to_owned()),
        Some("absent-get".to_owned()),
    ] {
        let actual = pod_absence_version(&api, "fixture", "member", "member-uid", Some("old"))
            .await;
        let Ok(actual) = actual else {
            panic!("named Pod read must return its absence observation");
        };
        assert_eq!(actual, expected);
        assert_eq!(member_pod_absence_proved(actual.as_deref()), expected.is_some());
    }
    assert!(matches!(
        pod_absence_version(&api, "fixture", "member", "member-uid", Some("old")).await,
        Err(CleanupInventoryError::Rejected(
            "native Pod is outside its namespace"
        ))
    ));
    done();
}

#[tokio::test]
async fn cleanup_successor_requires_new_owned_pod() {
    let path = "/api/v1/namespaces/fixture/pods/member";
    let (client, done) = fixture(vec![
        (
            Method::GET,
            path,
            pod("old", "fixture", "5", Some("member-uid")),
        ),
        (Method::GET, path, pod("new", "fixture", "6", Some("other"))),
        (
            Method::GET,
            path,
            pod("new", "fixture", "7", Some("member-uid")),
        ),
    ]);
    let api = dynamic(client, "", "v1", "Pod", "pods");
    for message in [
        "Revive predecessor Pod remains present",
        "Revive successor Pod is absent",
    ] {
        assert!(
            matches!(member_successor_pod(&api, "fixture", "member", "member-uid", "old").await,
                         Err(CleanupInventoryError::Unavailable(actual)) if actual == message)
        );
    }
    let result = member_successor_pod(&api, "fixture", "member", "member-uid", "old")
        .await
        .ok()
        .unwrap();
    assert_eq!(result.metadata.uid.as_deref(), Some("new"));
    done();
}

#[tokio::test]
async fn cleanup_preserves_the_exact_retired_home() {
    let path = "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member";
    for (uid, native, owner, expected) in [
        (
            "other",
            true,
            Some("member-uid"),
            Some("retirement home UID changed"),
        ),
        (
            "old",
            true,
            None,
            Some("native retirement PVCs remain present"),
        ),
        ("old", false, None, None),
    ] {
        let (client, done) = fixture(vec![(Method::GET, path, pvc("home-member", uid, owner))]);
        let api = Api::namespaced(client, "fixture");
        let result = prove_retirement_volumes_absent(
            &api,
            "fixture",
            "member",
            "member-uid",
            RetainedHome {
                name: "home-member",
                uid: "old",
                native,
            },
        )
        .await;
        match (expected, result) {
            (None, Ok(())) => {}
            (
                Some("retirement home UID changed"),
                Err(CleanupInventoryError::Rejected("retirement home UID changed")),
            ) => {}
            (
                Some("native retirement PVCs remain present"),
                Err(CleanupInventoryError::Unavailable("native retirement PVCs remain present")),
            ) => {}
            _ => panic!("unexpected retirement result"),
        }
        done();
    }
}

#[test]
fn cleanup_refuses_another_claim_owner() {
    let exact: DynamicObject = serde_json::from_value(member()).unwrap();
    assert!(cleanup_member("fixture", &exact, &claim()).is_ok());
    let mut reference = exact.metadata.owner_references.as_ref().unwrap()[0].clone();
    for change in ["wrong-name", "wrong-uid", "not-controller"] {
        let mut candidate = exact.clone();
        match change {
            "wrong-name" => reference.name = "other".into(),
            "wrong-uid" => reference.uid = "foreign".into(),
            _ => reference.controller = None,
        }
        candidate.metadata.owner_references = Some(vec![reference.clone()]);
        assert!(matches!(
            cleanup_member("fixture", &candidate, &claim()),
            Err(CleanupInventoryError::Rejected(
                "native cleanup member has another owner"
            ))
        ));
        reference = exact.metadata.owner_references.as_ref().unwrap()[0].clone();
    }
    let mut no_version = exact.clone();
    no_version.metadata.resource_version = None;
    assert!(cleanup_member("fixture", &no_version, &claim()).is_err());
    let mut duplicate = exact.clone();
    duplicate
        .metadata
        .owner_references
        .as_mut()
        .unwrap()
        .push(reference);
    assert!(cleanup_member("fixture", &duplicate, &claim()).is_err());
}

#[tokio::test]
async fn cleanup_reads_exact_members_before_returning_them() {
    let mut first = member();
    first["metadata"]["name"] = json!("claim");
    first["metadata"]["uid"] = json!("claim-member");
    let mut volume = pvc("home-claim", "first-pvc", None);
    volume["metadata"]["deletionTimestamp"] = json!("2026-12-31T19:00:00Z");
    let (client, done) = fixture(vec![
        (
            Method::GET,
            "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/claim",
            first,
        ),
        (
            Method::GET,
            "/api/v1/namespaces/fixture/persistentvolumeclaims/home-claim",
            volume,
        ),
        (
            Method::GET,
            "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member",
            member(),
        ),
        (
            Method::GET,
            "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member",
            pvc("home-member", "second-pvc", None),
        ),
    ]);
    let members = dynamic(
        client.clone(),
        "agents.x-k8s.io",
        "v1beta1",
        "Sandbox",
        "sandboxes",
    );
    let volumes = Api::namespaced(client, "fixture");
    let result = cleanup_members(
        &members,
        &volumes,
        "fixture",
        claim(),
        |member, pvc, uid| {
            assert!(pvc.metadata.deletion_timestamp.is_none());
            let name = member.metadata.name.as_deref().unwrap();
            assert_eq!(
                pvc.metadata.name.as_deref(),
                Some(format!("home-{name}").as_str())
            );
            assert_eq!(pvc.metadata.uid.as_deref(), Some(uid));
            Ok::<_, ()>(())
        },
    )
    .await
    .ok()
    .unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(
        (
            &*result[0].name,
            &*result[0].uid,
            result[0].pvc_uid.as_deref()
        ),
        ("claim", "claim-member", Some("first-pvc"))
    );
    assert_eq!(
        (
            &*result[1].name,
            &*result[1].uid,
            result[1].pvc_uid.as_deref()
        ),
        ("member", "member-uid", Some("second-pvc"))
    );
    done();
}

#[tokio::test]
async fn cleanup_list_returns_only_a_qualified_snapshot() {
    let first = json!({
        "apiVersion":"v1", "kind":"PodList", "metadata":{"resourceVersion":"7","continue":"after"},
        "items":[pod("first","fixture","7",None)],
    });
    let second = json!({
        "apiVersion":"v1", "kind":"PodList", "metadata":{"resourceVersion":"7"},
        "items":[pod("second","fixture","7",None)],
    });
    let (client, done) = fixture(vec![
        (
            Method::GET,
            "/api/v1/namespaces/fixture/pods?&limit=200",
            first,
        ),
        (
            Method::GET,
            "/api/v1/namespaces/fixture/pods?&limit=200&continue=after",
            second,
        ),
    ]);
    let api = dynamic(client, "", "v1", "Pod", "pods");
    let results = complete(&api).await.ok().unwrap();
    assert_eq!(
        results
            .iter()
            .map(|pod| pod.metadata.uid.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    done();
}

#[tokio::test]
async fn cleanup_rejects_missing_namespace_before_identity() {
    let pods_path = "/api/v1/namespaces/fixture/pods/member";
    let volume_path = "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member";
    let mut pod = pod("old", "fixture", "9", Some("member-uid"));
    pod["metadata"].as_object_mut().unwrap().remove("namespace");
    let mut volume = pvc("home-member", "replacement", Some("member-uid"));
    volume["metadata"]
        .as_object_mut()
        .unwrap()
        .remove("namespace");
    let (client, done) = fixture(vec![
        (Method::GET, pods_path, pod.clone()),
        (Method::GET, pods_path, pod),
        (Method::GET, volume_path, volume),
    ]);
    let pods = dynamic(client.clone(), "", "v1", "Pod", "pods");
    let volumes = Api::namespaced(client, "fixture");
    assert!(matches!(
        pod_absence_version(&pods, "fixture", "member", "member-uid", Some("old")).await,
        Err(CleanupInventoryError::Rejected(
            "native Pod is outside its namespace"
        ))
    ));
    assert!(matches!(
        member_successor_pod(&pods, "fixture", "member", "member-uid", "old").await,
        Err(CleanupInventoryError::Rejected(
            "native Pod is outside its namespace"
        ))
    ));
    assert!(matches!(
        prove_retirement_volumes_absent(
            &volumes,
            "fixture",
            "member",
            "member-uid",
            RetainedHome {
                name: "home-member",
                uid: "old",
                native: true
            },
        )
        .await,
        Err(CleanupInventoryError::Rejected(
            "retirement PVC is outside its namespace"
        ))
    ));
    done();
}
