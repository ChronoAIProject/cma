use cma_sandbox_adapter::{
    home_export_job_release_policy::ExportPodFields,
    home_snapshot_job_cleanup::{
        export_job_inventory, release_export_job, ExportInventoryError, ExportReleaseError,
    },
};
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::Pod;
use kube::{client::Body, Api, Client, ResourceExt};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tower::service_fn;

fn pod(uid: Option<&str>, version: Option<&str>, deleting: bool) -> Pod {
    serde_json::from_value(json!({"metadata": {
        "name": "exporter", "uid": uid, "resourceVersion": version,
        "deletionTimestamp": deleting.then_some("2026-12-31T00:00:00Z"),
    }}))
    .unwrap()
}

#[tokio::test]
async fn exporter_release_uses_exact_provider_observations() {
    let actual = ExportPodFields {
        digest: "digest",
        name: "exporter",
        uid: "original",
    };
    for (status, reason, version, deleting, observed, deletes, reads, complete) in [
        (409u16, "NotFound", Some("01"), false, None, 1, 0, true),
        (404, "Conflict", Some("01"), false, None, 1, 0, false),
        (
            200,
            "",
            Some("01"),
            false,
            Some(Some("replacement")),
            1,
            1,
            true,
        ),
        (
            200,
            "",
            Some("01"),
            false,
            Some(Some("original")),
            1,
            1,
            false,
        ),
        (200, "", Some("01"), true, Some(Some("")), 0, 1, false),
        (200, "", Some("01"), true, Some(None), 0, 1, false),
        (200, "", Some("01"), true, None, 0, 1, true),
        (200, "", Some(""), true, None, 0, 0, false),
        (200, "", None, false, None, 0, 0, false),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed_calls = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            let calls = observed_calls.clone();
            async move {
                calls.fetch_add(1, Ordering::Relaxed);
                assert_eq!(request.method(), Method::DELETE);
                assert_eq!(
                    request.uri().path(),
                    "/api/v1/namespaces/native/pods/exporter"
                );
                let body = request.into_body().collect_bytes().await.unwrap();
                let params: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(
                    params["preconditions"],
                    json!({"uid": "original", "resourceVersion": "01"})
                );
                assert!(params.get("propagationPolicy").is_none());
                let response = json!({"apiVersion": "v1", "kind": "Status",
                    "status": if status == 200 { "Success" } else { "Failure" },
                    "reason": reason, "message": "fixture", "code": status,
                });
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&response).unwrap()))
                        .unwrap(),
                )
            }
        });
        let pods = Api::namespaced(Client::new(service, "native"), "native");
        let reads_seen = Cell::new(0);
        let current = pod(Some("original"), version, deleting);
        let result = release_export_job(&pods, Some(actual), actual, &current, async {
            reads_seen.set(reads_seen.get() + 1);
            Ok::<_, ()>(observed.map(|uid| pod(uid, Some("02"), false)))
        })
        .await;
        assert_eq!(result.is_ok(), complete, "{status} {reason} {observed:?}");
        assert_eq!(calls.load(Ordering::Relaxed), deletes);
        assert_eq!(reads_seen.get(), reads);
        if !complete {
            match (deletes, reads) {
                (1, 0) => assert!(
                    matches!(result, Err(ExportReleaseError::Delete(kube::Error::Api(error)))
                    if error.reason == "Conflict" && error.code == 404)
                ),
                (_, 1) => assert!(matches!(result, Err(ExportReleaseError::Pending))),
                _ => assert!(matches!(result, Err(ExportReleaseError::Conflict))),
            }
        }
    }
}

#[tokio::test]
async fn exporter_inventory_refuses_repeated_continuations_and_completed_name_conflicts() {
    for (second_name, continuation, succeeds) in [
        ("another", "", true),
        ("exporter", "next", false),
        ("another", "next", false),
    ] {
        let count = Arc::new(AtomicUsize::new(0));
        let requests = count.clone();
        let service = service_fn(move |request: Request<Body>| {
            let first = requests.fetch_add(1, Ordering::Relaxed) == 0;
            async move {
                assert_eq!(request.method(), Method::GET);
                assert_eq!(request.uri().path(), "/api/v1/namespaces/native/pods");
                let query: std::collections::BTreeMap<_, _> =
                    url::form_urlencoded::parse(request.uri().query().unwrap().as_bytes())
                        .into_owned()
                        .collect();
                assert_eq!(
                    query.get("labelSelector").map(String::as_str),
                    Some("cma/home-export-managed-by=controller")
                );
                assert_eq!(query.get("limit").map(String::as_str), Some("200"));
                assert_eq!(
                    query.get("continue").map(String::as_str),
                    (!first).then_some("next")
                );
                let response = json!({"apiVersion": "v1", "kind": "PodList",
                    "metadata": {"continue": if first { "next" } else { continuation }},
                    "items": [{"metadata": {"name": if first { "exporter" } else { second_name }}}],
                });
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(200)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&response).unwrap()))
                        .unwrap(),
                )
            }
        });
        let pods = Api::namespaced(Client::new(service, "native"), "native");
        let result = export_job_inventory(&pods, "controller", |pod| {
            let name = pod.name_any();
            Ok::<_, ()>((name.clone(), name))
        })
        .await;
        assert_eq!(count.load(Ordering::Relaxed), 2);
        if succeeds {
            assert_eq!(result.unwrap(), ["exporter", "another"]);
        } else {
            assert!(matches!(result, Err(ExportInventoryError::Conflict)));
        }
    }
}
