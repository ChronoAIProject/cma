use cma_sandbox_adapter::retiring_pod_policy::*;

#[test]
fn retiring_pod_owner_requires_exact_observations() {
    let exact = PodOwner {
        controller: Some(true),
        api_version: "agents.x-k8s.io/v1beta1",
        kind: "Sandbox",
        name: "sandbox",
        uid: "uid",
    };
    let original =
        retiring_pod_owner_matches("ns", "sandbox", "uid", Some("ns"), "sandbox", 1, exact);
    let stale = PodOwner {
        controller: Some(true),
        api_version: "agents.x-k8s.io/v1beta1",
        kind: "Sandbox",
        name: "sandbox",
        uid: "old-uid",
    };
    let foreign =
        retiring_pod_owner_matches("ns", "sandbox", "uid", Some("ns"), "sandbox", 1, stale);
    assert!(original && !foreign);
}

#[test]
fn retiring_pod_init_container_requires_exact_observations() {
    let ordinary = init_container_allows_shortening(None, false);
    let restartable = init_container_allows_shortening(Some("Always"), false);
    let hook = init_container_allows_shortening(None, true);
    assert!(ordinary && !restartable && !hook);
}

#[test]
fn retiring_pod_pod_spec_requires_exact_observations() {
    let standard = PodStopSpec {
        container_count: 1,
        runtime_name: Some("runtime"),
        command: Some("/supervisor"),
        lifecycle: false,
        shared_process_namespace: false,
        host_pid: false,
        init_containers: &[],
        grace_seconds: Some(16),
    };
    let too_short = PodStopSpec {
        grace_seconds: Some(15),
        ..standard
    };
    let allowed = retiring_pod_spec_allows_shortening(standard, "/supervisor");
    let refused = retiring_pod_spec_allows_shortening(too_short, "/supervisor");
    assert!(allowed && !refused);
}

#[test]
fn retiring_pod_deadline_requires_exact_observations() {
    let latest = retiring_stop_deadline_allows_shortening(Some((115, 100)), Some(30));
    let longer = retiring_stop_deadline_allows_shortening(Some((116, 100)), Some(30));
    let absent = retiring_stop_deadline_allows_shortening(None, None);
    let absent_grace = retiring_stop_deadline_allows_shortening(Some((116, 100)), None);
    assert!(!latest && longer && absent && !absent_grace);
}

#[test]
fn retiring_pod_api_result_requires_exact_observations() {
    let read = retiring_stop_error_action(Some(412), false);
    let delete = retiring_stop_error_action(Some(412), true);
    let forbidden = retiring_stop_error_action(Some(403), false);
    assert!(
        matches!(read, RetiringStopErrorAction::Kubernetes)
            && matches!(delete, RetiringStopErrorAction::Changed)
            && matches!(forbidden, RetiringStopErrorAction::Skip)
    );
}

#[test]
fn retiring_pod_fence_requires_exact_observations() {
    let present = fenced_delete_token_present(Some("revision"));
    let empty = fenced_delete_token_present(Some(""));
    let missing = fenced_delete_token_present(None);
    assert!(present && !empty && !missing);
}

#[tokio::test]
async fn retiring_stop_only_deletes_the_eligible_pod_with_observed_fences() {
    use cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM;
    use cma_sandbox_adapter::retiring_pod::stop_retiring_pod;
    use http::{Method, Request, Response};
    use kube::{
        api::DynamicObject,
        client::Body,
        core::{ApiResource, GroupVersionKind},
        Api, Client,
    };
    use serde_json::{json, Value};
    use std::{
        convert::Infallible,
        sync::{Arc, Mutex},
    };
    use tower::service_fn;

    let original = json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {
            "name": "sandbox", "namespace": "native", "uid": "current-pod",
            "resourceVersion": "58",
            "ownerReferences": [{
                "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                "name": "sandbox", "uid": "retained-sandbox", "controller": true
            }]
        },
        "spec": {
            "containers": [{"name": "runtime", "command": [DEFAULT_SUPERVISOR_PROGRAM]}],
            "terminationGracePeriodSeconds": 30
        }
    });

    for case in [
        "standard",
        "foreign-owner",
        "ambiguous-owner",
        "init-sidecar",
        "empty-init",
        "two-safe-init",
        "late-init-sidecar",
        "late-init-hook",
        "short-grace",
        "conflict",
    ] {
        let mut observed = original.clone();
        match case {
            "foreign-owner" => {
                observed["metadata"]["ownerReferences"][0]["uid"] = json!("previous")
            }
            "ambiguous-owner" => {
                let additional = observed["metadata"]["ownerReferences"][0].clone();
                observed["metadata"]["ownerReferences"]
                    .as_array_mut()
                    .unwrap()
                    .push(additional);
            }
            "init-sidecar" => {
                observed["spec"]["initContainers"] = json!([{"restartPolicy":"Always"}])
            }
            "empty-init" => observed["spec"]["initContainers"] = json!([]),
            "two-safe-init" => {
                observed["spec"]["initContainers"] =
                    json!([{"name": "first"}, {"name": "second", "restartPolicy": "Never"}])
            }
            "late-init-sidecar" => {
                observed["spec"]["initContainers"] =
                    json!([{"name": "first"}, {"name": "second", "restartPolicy": "Always"}])
            }
            "late-init-hook" => {
                observed["spec"]["initContainers"] = json!([
                    {"name": "first"},
                    {"name": "second", "lifecycle": {"preStop": {"exec": {"command": ["true"]}}}}
                ])
            }
            "short-grace" => {
                observed["metadata"]["deletionTimestamp"] = json!("2099-01-01T00:00:00Z");
                observed["metadata"]["deletionGracePeriodSeconds"] = json!(15);
            }
            _ => {}
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let captured = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            let observed = observed.clone();
            let captured = captured.clone();
            async move {
                let (parts, body) = request.into_parts();
                assert_eq!(parts.uri.path(), "/api/v1/namespaces/native/pods/sandbox");
                let body = body.collect_bytes().await.unwrap();
                let value = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                captured.lock().unwrap().push((parts.method.clone(), value));
                let (status, response) = match parts.method {
                    Method::GET => (200, observed),
                    Method::DELETE if case == "conflict" => (
                        409,
                        json!({
                            "apiVersion":"v1", "kind":"Status", "status":"Failure",
                            "reason":"Conflict", "message":"pod changed", "code":409
                        }),
                    ),
                    Method::DELETE => (
                        202,
                        json!({
                            "apiVersion":"v1", "kind":"Status", "status":"Success", "code":202
                        }),
                    ),
                    other => panic!("unexpected request method {other}"),
                };
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&response).unwrap()))
                        .unwrap(),
                )
            }
        });
        let pods: Api<DynamicObject> = Api::namespaced_with(
            Client::new(service, "native"),
            "native",
            &ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk("", "v1", "Pod"), "pods"),
        );
        let result = stop_retiring_pod(&pods, "native", "sandbox", "retained-sandbox").await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.first().unwrap().0, Method::GET, "{case}");
        if matches!(
            case,
            "standard" | "empty-init" | "two-safe-init" | "conflict"
        ) {
            assert_eq!(calls.len(), 2, "{case}");
            assert_eq!(calls[1].0, Method::DELETE, "{case}");
            assert_eq!(
                calls[1].1["preconditions"],
                json!({"uid":"current-pod", "resourceVersion":"58"})
            );
            assert_eq!(calls[1].1["propagationPolicy"], "Foreground");
            assert_eq!(calls[1].1["gracePeriodSeconds"], 15);
        } else {
            assert_eq!(calls.len(), 1, "{case}");
        }
        if case == "conflict" {
            assert!(matches!(
                result,
                Err(cma_sandbox_adapter::retiring_pod::RetiringPodError::Changed)
            ));
        } else {
            assert!(result.is_ok(), "{case}: {result:?}");
        }
    }
}
