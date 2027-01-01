use std::{cell::Cell, convert::Infallible};

use cma_sandbox_adapter::{
    native_reconciliation::{read_legacy_origin, retain_reclaimed_claim},
    reconciliation_policy::{reconcile_claim_identity, reconcile_retained_identity},
};
use http::{Method, Request, Response};
use kube::{client::Body, Api, Client};
use serde_json::{json, Value};
use tower::service_fn;

use super::native_cleanup_inventory::{dynamic, fixture};

fn claim(uid: &str, annotation: Option<&str>) -> Value {
    let mut value = json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
        "metadata":{"name":"claim","uid":uid,"resourceVersion":"7"}
    });
    if let Some(annotation) = annotation {
        value["metadata"]["annotations"]["cma/native-cleanup"] = json!(annotation);
    }
    value
}

#[tokio::test]
async fn only_the_original_claim_can_publish_its_cleanup_plan() {
    for (uid, annotation, patch_response, expected) in [
        ("original", Some("5"), None, Ok(Some(5))),
        ("other", None, None, Err("orphan claim UID changed")),
        (
            "original",
            None,
            Some(claim("original", Some("5"))),
            Ok(Some(5)),
        ),
        (
            "original",
            Some("4"),
            Some(claim("other", Some("5"))),
            Err("native cleanup plan was not retained"),
        ),
        (
            "original",
            Some("4"),
            Some(claim("original", Some("4"))),
            Err("native cleanup plan was not retained"),
        ),
        (
            "original",
            Some("4"),
            Some(claim("original", None)),
            Err("native cleanup plan was not retained"),
        ),
    ] {
        let object = claim(uid, annotation);
        let patch_expected = patch_response.is_some();
        let patches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed_patches = patches.clone();
        let client = Client::new(
            service_fn(move |request: Request<Body>| {
                assert_eq!(request.uri().path(), "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim");
                let object = object.clone();
                let patch_response = patch_response.clone();
                let observed_patches = observed_patches.clone();
                async move {
                    let response = match *request.method() {
                        Method::GET => object,
                        Method::PATCH => {
                            let patch: Value = serde_json::from_slice(
                                &request.into_body().collect_bytes().await.unwrap(),
                            )
                            .unwrap();
                            assert_eq!(
                                patch,
                                json!({"metadata": {
                                    "uid":"original","resourceVersion":"7","annotations":{"cma/native-cleanup":"5"}
                                }})
                            );
                            observed_patches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            patch_response.expect("unexpected plan write")
                        }
                        _ => panic!("unexpected provider method"),
                    };
                    Ok::<_, Infallible>(Response::new(Body::from(
                        response.to_string().into_bytes(),
                    )))
                }
            }),
            "fixture",
        );
        let claims = dynamic(
            client,
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let parsed = Cell::new(false);
        let planned = Cell::new(false);
        let result = retain_reclaimed_claim(
            &claims,
            "claim",
            "original",
            |actual| {
                assert_eq!(actual, annotation);
                parsed.set(true);
                Ok(actual
                    .and_then(|source| source.parse::<u8>().ok())
                    .unwrap_or_default())
            },
            |_| {
                planned.set(true);
                std::future::ready(Ok(5))
            },
            |_| "unexpected provider failure",
            |message| match message {
                "orphan claim UID changed" => "orphan claim UID changed",
                "native cleanup plan was not retained" => "native cleanup plan was not retained",
                _ => panic!("unexpected refusal {message}"),
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(parsed.get(), uid == "original");
        assert_eq!(planned.get(), uid == "original");
        assert_eq!(
            patches.load(std::sync::atomic::Ordering::Relaxed),
            usize::from(patch_expected)
        );
    }
}

#[tokio::test]
async fn only_the_original_retained_volume_supplies_home_authority() {
    for (uid, annotation, expected) in [
        (Some("original"), None, Ok(None)),
        (Some("original"), Some("42"), Ok(Some(42))),
        (
            Some("original"),
            Some("{"),
            Err("invalid native retained home origin"),
        ),
        (
            Some("other"),
            Some("{"),
            Err("retained cleanup volume UID changed"),
        ),
        (None, None, Err("retained cleanup volume UID changed")),
    ] {
        let mut object = json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{
            "name":"home","uid":uid
        }});
        if let Some(annotation) = annotation {
            object["metadata"]["annotations"]["cma/native-home-origin"] = json!(annotation);
        }
        let (client, done) = fixture(vec![(
            Method::GET,
            "/api/v1/namespaces/fixture/persistentvolumeclaims/home",
            object,
        )]);
        let volumes = Api::namespaced(client, "fixture");
        let result = read_legacy_origin::<u8, _>(
            &volumes,
            "home",
            "original",
            |_| "unexpected provider failure",
            |message| match message {
                "retained cleanup volume UID changed" => "retained cleanup volume UID changed",
                "invalid native retained home origin" => "invalid native retained home origin",
                _ => panic!("unexpected refusal {message}"),
            },
        )
        .await;
        assert_eq!(result, expected);
        done();
    }
}

#[test]
fn reconciliation_authority_matches_complete_identity_pairs() {
    assert!(reconcile_claim_identity(
        Some(("name", "uid")),
        "name",
        "uid"
    ));
    assert!(!reconcile_claim_identity(
        Some(("other", "uid")),
        "name",
        "uid"
    ));
    assert!(!reconcile_claim_identity(
        Some(("name", "other")),
        "name",
        "uid"
    ));
    assert!(!reconcile_claim_identity(None, "name", "uid"));
    assert!(reconcile_retained_identity("name", "uid", "name", "uid"));
    assert!(!reconcile_retained_identity("other", "uid", "name", "uid"));
    assert!(!reconcile_retained_identity("name", "other", "name", "uid"));
}
