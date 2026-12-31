use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use cma_sandbox_adapter::{
    allocation_dispatch_policy::allocation_observed_uid_matches,
    native_allocation_dispatch::{
        observe_provider_post, read_original_post, request_digest, send_admitted_post, ProviderPost,
    },
    CreateDisposition,
};
use http::{Method, Request, Response};
use kube::{
    api::DynamicObject,
    client::Body,
    core::{ApiResource, GroupVersionKind},
    Api, Client,
};
use serde_json::json;
use tower::service_fn;

fn claim_api(client: Client) -> Api<DynamicObject> {
    let kind = GroupVersionKind::gvk("extensions.agents.x-k8s.io", "v1beta1", "SandboxClaim");
    Api::namespaced_with(
        client,
        "fixture",
        &ApiResource::from_gvk_with_plural(&kind, "sandboxclaims"),
    )
}

fn object(namespace: &str, name: &str, uid: &str, version: &str, marker: &str) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
        "metadata":{"namespace": namespace, "name": name, "uid": uid, "resourceVersion": version,
            "annotations":{"cma/create-allocation-dispatch": marker}},
        "spec":{"shutdownTime":"first","shutdownPolicy":"keep","runtime": "fixture"}
    }))
    .unwrap()
}

#[test]
fn provider_observation_preserves_original_identity() {
    for (namespace, name, uid, version, marker, accepted) in [
        ("fixture", "claim", "uid", "7", "marker", true),
        ("other", "claim", "uid", "7", "marker", false),
        ("fixture", "other", "uid", "7", "marker", false),
        ("fixture", "claim", "", "7", "marker", false),
        ("fixture", "claim", "uid", "", "marker", false),
        ("fixture", "claim", "uid", "0", "marker", false),
        ("fixture", "claim", "uid", "7", "other", false),
    ] {
        let source = object(namespace, name, uid, version, marker);
        let result = observe_provider_post(
            &source,
            "claim",
            "fixture",
            || {
                assert_eq!((namespace, name), ("fixture", "claim"));
                Ok("marker".to_owned())
            },
            |reason| {
                assert_eq!(
                    reason,
                    "provider object does not match the admitted Create POST"
                );
                "refused"
            },
        );
        if accepted {
            let actual = result.unwrap();
            assert_eq!(
                (actual.uid.as_str(), actual.resource_version.as_str()),
                ("uid", "7")
            );
        } else {
            assert_eq!(result.err(), Some("refused"));
        }
    }
    assert!(allocation_observed_uid_matches(None, "uid"));
    assert!(allocation_observed_uid_matches(Some("uid"), "uid"));
    assert!(!allocation_observed_uid_matches(Some("other"), "uid"));
}

#[test]
fn dispatch_digest_excludes_only_shutdown_fields() {
    let original = object("fixture", "claim", "uid", "7", "marker");
    let mut edited = original.clone();
    edited.data["spec"]["shutdownTime"] = json!("second");
    edited.data["spec"]["shutdownPolicy"] = json!("remove");
    assert_eq!(
        request_digest(&original).unwrap(),
        request_digest(&edited).unwrap()
    );
    edited.data["spec"]["runtime"] = json!("other");
    assert_ne!(
        request_digest(&original).unwrap(),
        request_digest(&edited).unwrap()
    );
    let changed_marker = object("fixture", "claim", "uid", "7", "other");
    assert_ne!(
        request_digest(&original).unwrap(),
        request_digest(&changed_marker).unwrap()
    );
}

#[tokio::test]
async fn post_replays_only_proved_unsent_and_never_resends_after_an_unknown_result() {
    for (statuses, expected, observed_failures) in [
        (vec![599u16, 201], "applied", 1),
        (vec![599, 599, 599], "exhausted", 2),
        (vec![403], "refused", 0),
        (vec![500], "observe", 0),
    ] {
        let events = Arc::new(Mutex::new(VecDeque::from(statuses)));
        let observed = events.clone();
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), Method::POST);
            assert_eq!(
                request.uri().path(),
                "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims"
            );
            let status = observed
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected Create POST");
            async move {
                let payload = if status == 201 {
                    serde_json::to_value(object("fixture", "claim", "uid", "7", "marker")).unwrap()
                } else {
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":status,
                           "reason":"Fixture","message":"fixture"})
                };
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Body::from(payload.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let api = claim_api(Client::new(service, "fixture"));
        let recorded = std::cell::Cell::new(0);
        let result = send_admitted_post(
            &api,
            &object("fixture", "claim", "uid", "7", "marker"),
            |returned| match returned {
                Ok(_) => CreateDisposition::Applied,
                Err(kube::Error::Api(status)) if status.code == 599 => CreateDisposition::NotSent,
                Err(kube::Error::Api(status)) if status.code == 403 => CreateDisposition::Refused,
                Err(_) => CreateDisposition::Unanswered,
            },
            |_| recorded.set(recorded.get() + 1),
        )
        .await
        .unwrap();
        let disposition = match result {
            ProviderPost::Applied(_) => "applied",
            ProviderPost::Refused(_) => "refused",
            ProviderPost::Exhausted(_) => "exhausted",
            ProviderPost::ReadOriginal => "observe",
        };
        assert_eq!(disposition, expected);
        assert_eq!(recorded.get(), observed_failures);
        assert!(events.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn readback_reads_only_the_original_name() {
    for (status, expected) in [
        (200u16, Ok(())),
        (404, Err("unconfirmed")),
        (503, Err("provider")),
    ] {
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), Method::GET);
            assert_eq!(
                request.uri().path(),
                "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim",
            );
            async move {
                let body = if status == 200 {
                    serde_json::to_vec(&object("fixture", "claim", "uid", "7", "marker")).unwrap()
                } else {
                    serde_json::to_vec(&json!({
                        "apiVersion":"v1","kind":"Status","status":"Failure","code":status,
                        "reason":if status == 404 { "NotFound" } else { "ServiceUnavailable" },
                        "message":"fixture"
                    }))
                    .unwrap()
                };
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Body::from(body))
                        .unwrap(),
                )
            }
        });
        let api = claim_api(Client::new(service, "fixture"));
        let result = read_original_post(
            &api,
            "claim",
            |error| {
                assert!(matches!(error, kube::Error::Api(response) if response.code == 503));
                "provider"
            },
            |detail| {
                assert_eq!(detail, "original Create POST remains unconfirmed");
                "unconfirmed"
            },
        )
        .await;
        assert_eq!(
            result.map(|object| {
                assert_eq!(object.metadata.uid.as_deref(), Some("uid"));
            }),
            expected
        );
    }
}
