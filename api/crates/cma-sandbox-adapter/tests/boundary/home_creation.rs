use cma_sandbox_adapter::{
    connection::single_create_request,
    home_creation_policy::{
        home_claim_route, home_receipt_route, home_recovered_claim_allowed, HomeClaimRoute,
        HomeReceiptRoute,
    },
    home_original_claim::{post_home_claim, HomePostError, HomePostEvidence},
};
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{client::Body, Api, Client, ResourceExt};
use serde_json::json;
use std::{cell::Cell, convert::Infallible};
use tower::service_fn;

#[tokio::test]
async fn home_creation_effect_routes_preserve_evidence() {
    for (prepared, require_ack, status, read) in [
        (true, true, 201, Ok(false)),
        (false, false, 201, Ok(false)),
        (true, true, 503, Ok(true)),
        (true, false, 503, Ok(true)),
        (false, false, 409, Ok(false)),
        (false, false, 503, Err("read failed")),
    ] {
        let service = service_fn(move |request: Request<Body>| async move {
            assert_eq!(request.method(), Method::POST);
            assert_eq!(
                request.uri().path(),
                "/api/v1/namespaces/native/persistentvolumeclaims"
            );
            assert_eq!(
                request.headers().contains_key("x-prepared-home-test"),
                prepared
            );
            let body = if status == 201 {
                json!({"apiVersion": "v1", "kind": "PersistentVolumeClaim",
                    "metadata": {"name": "home", "resourceVersion": "17"}})
            } else {
                json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                    "message": "POST failed", "reason": "FixtureError", "code": status})
            };
            Ok::<_, Infallible>(
                Response::builder()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
        });
        let client = Client::new(service, "native");
        let claims = Api::namespaced(client.clone(), "native");
        let desired: PersistentVolumeClaim =
            serde_json::from_value(json!({"metadata": {"name": "home"}})).unwrap();
        let request = prepared.then(|| {
            let mut request = single_create_request(&claims, &desired).unwrap();
            request
                .headers_mut()
                .insert("x-prepared-home-test", "present".parse().unwrap());
            request
        });
        let polls = Cell::new(0);
        let result = post_home_claim(&claims, &client, &desired, request, require_ack, async {
            polls.set(polls.get() + 1);
            read.map(|present| present.then(|| desired.clone()))
        })
        .await;
        assert_eq!(polls.get(), usize::from(status != 201 && !require_ack));
        match result {
            Ok(HomePostEvidence::Acknowledged(claim)) => {
                assert_eq!(status, 201);
                assert_eq!(claim.resource_version().as_deref(), Some("17"));
            }
            Ok(HomePostEvidence::Recovered(claim)) => {
                assert_eq!(read, Ok(true));
                assert!(!require_ack);
                assert_ne!(status, 201);
                assert_eq!(claim.name_any(), "home");
                assert_eq!(claim.resource_version(), None);
            }
            Err(HomePostError::Post(kube::Error::Api(error))) => {
                assert!(require_ack || read == Ok(false));
                assert_eq!(error.code, status);
            }
            Err(HomePostError::Recovery(error)) => assert_eq!(read, Err(error)),
            Err(error) => panic!("unexpected provider error {error:?}"),
        }
    }
    assert!(matches!(
        home_claim_route(Some("claim"), true),
        HomeClaimRoute::AlreadyPresent
    ));
    assert!(!home_recovered_claim_allowed(true));
    assert!(home_receipt_route(
        false,
        Some("op"),
        Some("wanted"),
        Some("foreign"),
        Some("2")
    )
    .is_none());
    assert!(home_receipt_route(false, Some("op"), Some("wanted"), Some("wanted"), None).is_none());
    assert!(matches!(
        home_receipt_route(false, Some("op"), Some("wanted"), Some("wanted"), Some("2")),
        Some(HomeReceiptRoute::WithReceipt {
            operation: "op",
            version: "2"
        })
    ));
}
