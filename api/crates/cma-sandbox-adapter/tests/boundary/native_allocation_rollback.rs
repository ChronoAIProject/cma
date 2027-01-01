use std::{
    convert::Infallible,
    sync::atomic::{AtomicUsize, Ordering},
    sync::Arc,
};

use cma_sandbox_adapter::{
    allocation_rollback_policy::*,
    native_allocation_rollback::{
        controller_absence_version, delete_observed_controller, observed_controller_scope,
        refused_pod_absence_version,
    },
};
use http::{Method, Request, Response};
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy},
    client::Body,
    Api, Client,
};
use serde_json::{json, Value};
use tower::service_fn;

use super::native_home_store::dynamic;

fn response(status: u16, object: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(Body::from(object.to_string().into_bytes()))
        .unwrap()
}

fn provider_status(status: u16) -> Value {
    json!({"apiVersion":"v1","kind":"Status","status":"Failure",
           "code":status,"reason":if status == 404 { "NotFound" } else { "Fixture" },
           "message":"fixture"})
}

fn controller(deleting: bool) -> Value {
    let mut object = json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"controller","namespace":"fixture","uid":"uid","resourceVersion":"7",
            "annotations":{"cma/sandbox":"sbx_original","cma/runtime-generation":"3"}
        }
    });
    if deleting {
        object["metadata"]["deletionTimestamp"] = json!("2025-01-01T00:00:00Z");
    }
    object
}

#[test]
fn rollback_routes_preserve_each_original_receipt() {
    assert!(matches!(
        rollback_direct_runtime(Some("controller"), true, Some("runtime")),
        RollbackDirectRuntime::CheckName("controller", "runtime")
    ));
    assert!(matches!(
        rollback_direct_runtime(Some("controller"), false, Some("runtime")),
        RollbackDirectRuntime::Direct("runtime")
    ));
    assert!(matches!(
        rollback_direct_runtime(None, true, Some("runtime")),
        RollbackDirectRuntime::None
    ));
    assert!(matches!(
        rollback_claim_route(Some("post"), Some("target"), Some("runtime"), false),
        RollbackClaimRoute::CheckNative("post", "target", Some("runtime"))
    ));
    assert!(matches!(
        rollback_claim_route(Some("post"), Some("target"), Some("runtime"), true),
        RollbackClaimRoute::CheckNative("post", "target", None)
    ));
    assert!(matches!(
        rollback_claim_route(Some("post"), None::<&str>, Some("runtime"), false),
        RollbackClaimRoute::Pending
    ));
    assert!(matches!(
        rollback_claim_route(None::<&str>, Some("target"), Some("runtime"), false),
        RollbackClaimRoute::Pending
    ));
    assert!(matches!(
        rollback_claim_route(None::<&str>, None::<&str>, Some("runtime"), true),
        RollbackClaimRoute::DirectOnly
    ));
    assert_eq!(
        rollback_finish_native(Some("controller"), Some("claim")),
        Some((Some("controller"), "claim"))
    );
    assert_eq!(
        rollback_finish_native(None::<&str>, Some("claim")),
        Some((None, "claim"))
    );
    assert_eq!(
        rollback_finish_native(Some("controller"), None::<&str>),
        None
    );
}

#[tokio::test]
async fn rollback_observations_keep_original_scope_and_identity() {
    let object: DynamicObject = serde_json::from_value(controller(false)).unwrap();
    assert!(observed_controller_scope(&object, "sbx_original", 3));
    assert!(!observed_controller_scope(&object, "sbx_other", 3));
    assert!(!observed_controller_scope(&object, "sbx_original", 4));
    assert!(rollback_runtime_claims_controller(
        "controller",
        "controller"
    ));
    assert!(!rollback_runtime_claims_controller("other", "controller"));
    assert!(rollback_bound_runtime_matches(
        "controller",
        "uid",
        "controller",
        "uid"
    ));
    assert!(!rollback_bound_runtime_matches(
        "controller",
        "other",
        "controller",
        "uid"
    ));
    assert!(rollback_refused_without_identity(false, false));
    assert!(!rollback_refused_without_identity(true, false));
    assert!(!rollback_refused_without_identity(false, true));
    assert!(rollback_refused_row_current(Some(true)));
    assert!(!rollback_refused_row_current(Some(false)));
    assert!(!rollback_refused_row_current(None));
    assert!(rollback_live_post_current(Some(true), Some("uid"), "uid"));
    assert!(!rollback_live_post_current(Some(false), Some("uid"), "uid"));
    assert!(!rollback_live_post_current(None, None, "uid"));
    assert!(!rollback_live_post_current(
        Some(true),
        Some("other"),
        "uid"
    ));
    assert!(!rollback_live_post_current(Some(true), None, "uid"));
    let original = RollbackAllocationFields {
        scope: "scope",
        namespace: "fixture",
        sandbox_id: "sandbox",
        allocation_id: "allocation",
        operation_id: "operation",
        originating_fence: 7,
        runtime_generation: 3,
    };
    assert!(rollback_within_original_allocation(
        true, original, original, true
    ));
    assert!(!rollback_within_original_allocation(
        false, original, original, true
    ));
    assert!(!rollback_within_original_allocation(
        true, original, original, false
    ));
    for observed in [
        RollbackAllocationFields {
            scope: "other",
            ..original
        },
        RollbackAllocationFields {
            namespace: "other",
            ..original
        },
        RollbackAllocationFields {
            sandbox_id: "other",
            ..original
        },
        RollbackAllocationFields {
            allocation_id: "other",
            ..original
        },
        RollbackAllocationFields {
            operation_id: "other",
            ..original
        },
        RollbackAllocationFields {
            originating_fence: 8,
            ..original
        },
        RollbackAllocationFields {
            runtime_generation: 4,
            ..original
        },
    ] {
        assert!(!rollback_within_original_allocation(
            true, observed, original, true
        ));
    }

    for (status, expected) in [
        (200u16, Ok(None)),
        (404, Ok(Some("absent-get".to_owned()))),
        (503, Err(503)),
    ] {
        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                assert_eq!(request.method(), Method::GET);
                assert_eq!(
                    request.uri().path(),
                    "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/controller"
                );
                async move {
                    let object = if status == 200 {
                        controller(false)
                    } else {
                        provider_status(status)
                    };
                    Ok::<_, Infallible>(response(status, object))
                }
            }),
            "fixture",
        );
        let controllers = dynamic(client, "agents.x-k8s.io", "v1beta1", "Sandbox", "sandboxes");
        let result = controller_absence_version(&controllers, "controller")
            .await
            .map_err(|error| match error {
                kube::Error::Api(status) => status.code,
                other => panic!("unexpected controller error {other}"),
            });
        assert_eq!(result, expected);
    }
}

#[tokio::test]
async fn rollback_deletes_only_the_one_observed_controller() {
    for (deleting, status, expected) in [
        (true, 200u16, Ok(())),
        (false, 200, Ok(())),
        (false, 404, Ok(())),
        (false, 409, Err(409)),
    ] {
        let sends = Arc::new(AtomicUsize::new(0));
        let observed = sends.clone();
        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                assert!(!deleting);
                assert_eq!(request.method(), Method::DELETE);
                assert!(request.uri().path().ends_with("/sandboxes/controller"));
                let observed = observed.clone();
                async move {
                    let request: Value =
                        serde_json::from_slice(&request.into_body().collect_bytes().await.unwrap())
                            .unwrap();
                    assert_eq!(request["propagationPolicy"], "Foreground");
                    assert_eq!(
                        request["preconditions"],
                        json!({"uid":"uid","resourceVersion":"7"})
                    );
                    observed.fetch_add(1, Ordering::Relaxed);
                    let object = if status == 200 {
                        controller(false)
                    } else {
                        provider_status(status)
                    };
                    Ok::<_, Infallible>(response(status, object))
                }
            }),
            "fixture",
        );
        let controllers = dynamic(client, "agents.x-k8s.io", "v1beta1", "Sandbox", "sandboxes");
        let original: DynamicObject = serde_json::from_value(controller(deleting)).unwrap();
        let result =
            delete_observed_controller(&controllers, "controller", &original, |original| {
                assert!(!deleting);
                DeleteParams {
                    propagation_policy: Some(PropagationPolicy::Foreground),
                    preconditions: Some(Preconditions {
                        uid: original.metadata.uid.clone(),
                        resource_version: original.metadata.resource_version.clone(),
                    }),
                    ..Default::default()
                }
            })
            .await
            .map_err(|error| match error {
                kube::Error::Api(status) => status.code,
                other => panic!("unexpected delete error {other}"),
            });
        assert_eq!(result, expected);
        assert_eq!(sends.load(Ordering::Relaxed), usize::from(!deleting));
    }
}

#[tokio::test]
async fn rollback_pod_read_does_not_prove_absence_when_related() {
    for (namespace, pod_name, owner_type, version, expected) in [
        ("fixture", "controller", "Other", "7", None),
        ("foreign", "other", "Other", "7", None),
        ("fixture", "other", "Sandbox", "7", None),
        ("fixture", "other", "Other", "7", Some("7")),
        ("fixture", "other", "Other", "0", Some("absent-get")),
    ] {
        let pod = json!({"apiVersion":"v1","kind":"Pod","metadata":{
            "name":pod_name,"namespace":namespace,"uid":"pod-uid","resourceVersion":version,
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1",
                "kind":owner_type,"name":"controller","uid":"uid"}]
        }});
        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                assert_eq!(request.method(), Method::GET);
                assert_eq!(
                    request.uri().path(),
                    "/api/v1/namespaces/fixture/pods/controller"
                );
                let pod = pod.clone();
                async move { Ok::<_, Infallible>(response(200, pod)) }
            }),
            "fixture",
        );
        let pods = Api::namespaced(client, "fixture");
        assert_eq!(
            refused_pod_absence_version(&pods, "controller", "fixture")
                .await
                .unwrap()
                .as_deref(),
            expected,
        );
    }
    assert!(rollback_pod_closes_absence(
        Some("fixture"),
        "fixture",
        "other",
        "controller",
        Some("hash"),
        "hash"
    ));
}
