use cma_sandbox_adapter::funding::{apply, deadline, set_funded_deadline, FundingError};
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
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tower::service_fn;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn funding_does_not_format_expired_or_unbounded_deadlines() {
    let current = now();
    let mut spec = json!({"identity": "unchanged"});
    let original = spec.clone();
    assert!(apply(&mut spec, None).is_ok());
    assert_eq!(spec, original);
    for value in [current, current + 900, u64::MAX] {
        assert!(matches!(
            apply(&mut spec, Some(value)),
            Err(FundingError::Rejected(
                "funded deadline is expired or exceeds finite coverage"
            ))
        ));
        assert_eq!(spec, original);
    }
    let until = current + 60;
    let formatted = deadline(until).unwrap();
    assert!(apply(&mut spec, Some(until)).is_ok());
    assert_eq!(
        spec,
        json!({
            "identity": "unchanged", "shutdownPolicy": "Retain", "shutdownTime": formatted.as_str(),
        })
    );
}

#[tokio::test]
async fn funding_renewal_preserves_the_observed_fence() {
    let current = now();
    let deadline = deadline(current + 90).unwrap();
    let timestamp = |seconds| {
        OffsetDateTime::from_unix_timestamp(seconds)
            .unwrap()
            .format(&Rfc3339)
            .unwrap()
    };
    let expired = timestamp(current as i64 - 30);
    let older = timestamp(current as i64 + 60);
    let newer = timestamp(current as i64 + 120);
    for (policy, expiry, returned_uid, refused, writes) in [
        (json!(null), json!(null), "uid", None, 1),
        (json!("Retain"), json!(&older), "uid", None, 1),
        (json!("Retain"), json!(&newer), "uid", None, 0),
        (
            json!("Retain"),
            json!(&older),
            "replacement",
            Some("provider did not confirm the funded deadline"),
            1,
        ),
        (
            json!("Retain"),
            json!(&expired),
            "uid",
            Some("expired runtime generation cannot be extended"),
            0,
        ),
        (
            json!("Delete"),
            json!(null),
            "uid",
            Some("funded runtime shutdown policy changed"),
            0,
        ),
        (
            json!(true),
            json!(null),
            "uid",
            Some("funded runtime shutdown policy changed"),
            0,
        ),
        (
            json!(null),
            json!(123),
            "uid",
            Some("runtime expiry is invalid"),
            0,
        ),
        (
            json!(null),
            json!(&older),
            "uid",
            Some("funded runtime shutdown policy is absent"),
            0,
        ),
    ] {
        let observed: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
            "metadata": {"name": "member", "uid": "uid", "resourceVersion": "7"},
            "spec": {"shutdownPolicy": policy, "shutdownTime": expiry},
        }))
        .unwrap();
        let expected_time = deadline.as_str().to_owned();
        let calls = Arc::new(AtomicUsize::new(0));
        let recorded = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            let expected_time = expected_time.clone();
            recorded.fetch_add(1, Ordering::Relaxed);
            async move {
                assert_eq!(request.method(), Method::PATCH);
                assert_eq!(
                    request.uri().path(),
                    "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member"
                );
                let body = request.into_body().collect_bytes().await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap(),
                    json!({
                        "metadata": {"uid": "uid", "resourceVersion": "7"},
                        "spec": {"shutdownPolicy": "Retain", "shutdownTime": expected_time},
                    })
                );
                let returned = json!({
                    "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
                    "metadata": {"name": "member", "uid": returned_uid, "resourceVersion": "8"},
                    "spec": {"shutdownPolicy": "Retain", "shutdownTime": expected_time},
                });
                Ok::<_, Infallible>(Response::new(Body::from(
                    serde_json::to_vec(&returned).unwrap(),
                )))
            }
        });
        let api = Api::namespaced_with(
            Client::new(service, "fixture"),
            "fixture",
            &ApiResource::from_gvk_with_plural(
                &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
                "sandboxes",
            ),
        );
        let result = set_funded_deadline(&api, &observed, &deadline).await;
        if let Some(message) = refused {
            assert!(
                matches!(result, Err(FundingError::Rejected(actual)) if actual == message),
                "{result:?}"
            );
        } else {
            result.unwrap();
        }
        assert_eq!(calls.load(Ordering::Relaxed), writes);
    }
}
