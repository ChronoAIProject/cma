use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_sandbox_adapter::{
    home_delete_policy::{home_claim_absence, home_delete_authority, home_finality_scope, HomeClaimFields},
    home_finality_receipts::{delete_original_home_claim, HomeDeleteRequestError},
};
use http::{Method, Request, Response};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{client::Body, core::Status, Api, Client};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tower::service_fn;

#[test]
fn home_delete_checks_scope_and_operation_before_provider_io() {
    let valid = "x".repeat(512);
    let long = "x".repeat(513);
    assert!(home_delete_authority("home", "home", &valid));
    assert!(!home_delete_authority("home", "foreign", &valid));
    for invalid in ["", " leading-space", long.as_str()] {
        assert!(!home_delete_authority("home", "home", invalid));
        assert!(!home_delete_authority("home", "foreign", invalid));
    }
}

#[tokio::test]
async fn home_delete_fence_qualifies_the_actual_kubernetes_request() {
    let requests = Arc::new(AtomicUsize::new(0));
    for object_response in [true, false] {
        let response = if object_response {
            json!({"apiVersion": "v1", "kind": "PersistentVolumeClaim",
                "metadata": {"name": "pvc", "uid": "recorded-uid", "resourceVersion": "01"}})
        } else {
            json!({"apiVersion": "v1", "kind": "Status", "status": "Success", "code": 200})
        };
        let expected_digest = if object_response {
            provider_request_digest(
                &serde_json::from_value::<PersistentVolumeClaim>(response.clone()).unwrap(),
            )
        } else {
            provider_request_digest(&serde_json::from_value::<Status>(response.clone()).unwrap())
        }
        .unwrap();
        let calls = requests.clone();
        let service = service_fn(move |request: Request<Body>| {
            let calls = calls.clone();
            let response = response.clone();
            async move {
                calls.fetch_add(1, Ordering::Relaxed);
                assert_eq!(request.method(), Method::DELETE);
                assert_eq!(
                    request.uri().path(),
                    "/api/v1/namespaces/native/persistentvolumeclaims/pvc"
                );
                let body = request.into_body().collect_bytes().await.unwrap();
                let parameters: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(
                    parameters["preconditions"],
                    json!({"uid": "recorded-uid", "resourceVersion": "01"})
                );
                assert_eq!(parameters["propagationPolicy"], "Foreground");
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(200)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&response).unwrap()))
                        .unwrap(),
                )
            }
        });
        let claims = Api::namespaced(Client::new(service, "native"), "native");
        let recorded = HomeClaimFields {
            volume_id: "home",
            request_digest: "digest",
            reference: "pvc",
            generation: "recorded-uid",
            native: false,
        };
        let mut claim: PersistentVolumeClaim = serde_json::from_value(json!({
            "metadata": {"name": "pvc", "uid": "recorded-uid", "resourceVersion": "01"},
        }))
        .unwrap();
        let before = requests.load(Ordering::Relaxed);
        for observed in [
            HomeClaimFields {
                generation: "rebound",
                ..recorded
            },
            HomeClaimFields {
                native: true,
                ..recorded
            },
        ] {
            assert!(matches!(
                delete_original_home_claim(&claims, recorded, observed, &claim).await,
                Err(HomeDeleteRequestError::Ineligible)
            ));
        }
        claim.metadata.resource_version = Some(String::new());
        assert!(matches!(
            delete_original_home_claim(&claims, recorded, recorded, &claim).await,
            Err(HomeDeleteRequestError::Ineligible)
        ));
        assert_eq!(requests.load(Ordering::Relaxed), before);

        claim.metadata.resource_version = Some("01".into());
        let evidence = delete_original_home_claim(&claims, recorded, recorded, &claim)
            .await
            .unwrap();
        assert_eq!(evidence.resource_version, "01");
        assert_eq!(evidence.response_sha256, expected_digest);
        assert_eq!(requests.load(Ordering::Relaxed), before + 1);
    }
    assert!(!home_finality_scope("configured", "foreign"));
    assert_eq!(home_claim_absence(Ok::<_, u16>(None::<u32>)), Ok(true));
    assert_eq!(home_claim_absence(Ok::<_, u16>(Some(1u32))), Ok(false));
    assert_eq!(home_claim_absence(Err::<Option<u32>, _>(503u16)), Err(503));
}
