use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use cma_sandbox_adapter::{
    home_annotation_patch_policy::{
        home_annotation_has_claim_version, home_annotation_metadata_conflicts,
        home_annotation_retains_original_identity, HomeAnnotationOriginIdentity,
    },
    native_home_annotation_patch::{
        patch_home_origin, sandbox_identity_present, HomeAnnotationTarget,
    },
};
use http::{Method, Request, Response};
use kube::{api::DynamicObject, client::Body, Client};
use serde_json::{json, Value};
use tower::service_fn;

use super::native_home_store::dynamic;

fn claim(uid: &str, version: &str, annotated: bool) -> Value {
    let mut row = json!({"apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
        "metadata":{"name":"claim","uid":uid,"resourceVersion":version}
    });
    if annotated {
        row["metadata"]["annotations"]["cma/native-home-origin"] = json!("encoded");
    }
    row
}

#[test]
fn sandbox_identity_uses_the_original_three_metadata_fields() {
    let mut object: DynamicObject = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","metadata":{
            "labels":{"cma/control-plane":"owner"},
            "annotations":{"cma/sandbox":"sandbox","cma/runtime-generation":"7"}
        }
    }))
    .unwrap();
    assert!(sandbox_identity_present(&object, "owner", "sandbox", "7"));
    object
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .remove("cma/runtime-generation");
    assert!(!sandbox_identity_present(&object, "owner", "sandbox", "7"));
    assert!(!home_annotation_metadata_conflicts(
        None,
        Some("sandbox"),
        None,
        "owner",
        "sandbox",
        "7"
    ));
    assert!(home_annotation_metadata_conflicts(
        None,
        Some("other"),
        None,
        "owner",
        "sandbox",
        "7"
    ));
}

#[test]
fn home_origin_retains_every_identity_field() {
    let original = HomeAnnotationOriginIdentity {
        claim_name: "claim",
        claim_uid: "claim-uid",
        sandbox_name: Some("member"),
        sandbox_uid: "member-uid",
        pvc_uid: "pvc-uid",
    };
    assert!(home_annotation_retains_original_identity(
        original, original
    ));
    for changed in [
        HomeAnnotationOriginIdentity {
            claim_name: "other",
            ..original
        },
        HomeAnnotationOriginIdentity {
            claim_uid: "other",
            ..original
        },
        HomeAnnotationOriginIdentity {
            sandbox_name: None,
            ..original
        },
        HomeAnnotationOriginIdentity {
            sandbox_uid: "other",
            ..original
        },
        HomeAnnotationOriginIdentity {
            pvc_uid: "other",
            ..original
        },
    ] {
        assert!(!home_annotation_retains_original_identity(
            changed, original
        ));
    }
    assert!(home_annotation_has_claim_version("7"));
    assert!(!home_annotation_has_claim_version(""));
}

#[tokio::test]
async fn claim_patch_rechecks_the_original_identity_after_conflict() {
    for (fresh_uid, expected) in [("uid", Ok(())), ("other", Err("different object"))] {
        let conflict = json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                              "code":409,"reason":"Conflict","message":"fixture"});
        let mut script = VecDeque::from([
            (Method::PATCH, 409u16, conflict, Some("7")),
            (Method::GET, 200, claim(fresh_uid, "8", false), None),
        ]);
        if fresh_uid == "uid" {
            script.push_back((Method::PATCH, 200, claim("uid", "9", true), Some("8")));
        }
        let calls = Arc::new(Mutex::new(script));
        let observed = calls.clone();
        let service = service_fn(move |request: Request<Body>| {
            let (method, code, row, version) =
                observed.lock().unwrap().pop_front().expect("extra call");
            async move {
                assert_eq!(request.method(), method);
                assert_eq!(request.uri().path(), "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/claim");
                if let Some(version) = version {
                    let body: Value =
                        serde_json::from_slice(&request.into_body().collect_bytes().await.unwrap())
                            .unwrap();
                    assert_eq!(
                        body,
                        json!({"metadata":{"uid":"uid","resourceVersion":version,
                            "annotations":{"cma/native-home-origin":"encoded"}
                        }})
                    );
                }
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(code)
                        .body(Body::from(row.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let api = dynamic(
            Client::new(service, "fixture"),
            "extensions.agents.x-k8s.io",
            "v1beta1",
            "SandboxClaim",
            "sandboxclaims",
        );
        let initial = serde_json::from_value(claim("uid", "7", false)).unwrap();
        let result = patch_home_origin(
            &api,
            initial,
            "encoded",
            "sandbox",
            "7",
            HomeAnnotationTarget::Claim,
            |_| panic!("no previously published origin"),
            |_| Ok(()),
            |_| "provider error",
            |_| "invalid",
            |_| "unavailable",
            |detail| {
                assert_eq!(detail, "native v2 Home annotation object changed");
                "different object"
            },
        )
        .await;
        assert_eq!(
            result.map(|row| {
                assert_eq!(row.metadata.resource_version.as_deref(), Some("9"));
            }),
            expected
        );
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn home_annotation_reuses_or_patches_and_checks_exact_visibility() {
    for (sandbox, published, initial_identity, returned, writes, validations, expected) in [
        (false, Some("encoded"), false, None, 0, 0, Ok("encoded")),
        (false, Some("previous"), false, None, 0, 1, Ok("previous")),
        (true, Some("encoded"), true, None, 0, 0, Ok("encoded")),
        (
            true,
            Some("encoded"),
            false,
            Some(("encoded", true)),
            1,
            0,
            Ok("encoded"),
        ),
        (
            true,
            Some("previous"),
            true,
            Some(("encoded", true)),
            1,
            1,
            Ok("encoded"),
        ),
        (
            true,
            None,
            false,
            Some(("encoded", false)),
            1,
            0,
            Err("native v2 Home annotation is not visible after patch"),
        ),
        (
            false,
            None,
            false,
            Some(("previous", false)),
            1,
            0,
            Err("native v2 Home annotation is not visible after patch"),
        ),
    ] {
        let (group, kind, plural) = if sandbox {
            ("agents.x-k8s.io", "Sandbox", "sandboxes")
        } else {
            (
                "extensions.agents.x-k8s.io",
                "SandboxClaim",
                "sandboxclaims",
            )
        };
        let row = |published: Option<&str>, identity: bool, version: &str| {
            let mut object = json!({"apiVersion":format!("{group}/v1beta1"),"kind":kind,
                "metadata":{"name":"original","uid":"uid","resourceVersion":version}});
            if let Some(text) = published {
                object["metadata"]["annotations"]["cma/native-home-origin"] = json!(text);
            }
            if identity {
                object["metadata"]["labels"]["cma/control-plane"] = json!("owner");
                object["metadata"]["annotations"]["cma/sandbox"] = json!("sandbox");
                object["metadata"]["annotations"]["cma/runtime-generation"] = json!("7");
            }
            object
        };
        let patch_result = returned.map(|(text, identity)| row(Some(text), identity, "8"));
        let patch_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = patch_count.clone();
        let service = service_fn(move |request: Request<Body>| {
            observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let payload = patch_result.clone().expect("unexpected patch");
            async move {
                assert_eq!(request.method(), Method::PATCH);
                assert!(request.uri().path().ends_with("/original"));
                let body: Value =
                    serde_json::from_slice(&request.into_body().collect_bytes().await.unwrap())
                        .unwrap();
                assert_eq!(body["metadata"]["uid"], "uid");
                assert_eq!(body["metadata"]["resourceVersion"], "7");
                assert_eq!(
                    body["metadata"]["annotations"]["cma/native-home-origin"],
                    "encoded"
                );
                Ok::<_, Infallible>(Response::new(Body::from(payload.to_string().into_bytes())))
            }
        });
        let api = dynamic(
            Client::new(service, "fixture"),
            group,
            "v1beta1",
            kind,
            plural,
        );
        let validated = std::cell::Cell::new(0);
        let result = patch_home_origin(
            &api,
            serde_json::from_value(row(published, initial_identity, "7")).unwrap(),
            "encoded",
            "sandbox",
            "7",
            if sandbox {
                HomeAnnotationTarget::Sandbox {
                    deployment: "owner",
                }
            } else {
                HomeAnnotationTarget::Claim
            },
            |text| {
                assert_eq!(text, "previous");
                validated.set(validated.get() + 1);
                Ok(())
            },
            |_| Ok(()),
            |_| "provider error",
            |_| "invalid object",
            |reason| {
                assert_eq!(
                    reason,
                    "native v2 Home annotation is not visible after patch"
                );
                "native v2 Home annotation is not visible after patch"
            },
            |_| "different object",
        )
        .await;
        assert_eq!(
            result.map(|row| row
                .metadata
                .annotations
                .unwrap()
                .remove("cma/native-home-origin")
                .unwrap()),
            expected.map(str::to_owned)
        );
        assert_eq!(validated.get(), validations);
        assert_eq!(
            patch_count.load(std::sync::atomic::Ordering::Relaxed),
            writes
        );
    }
}
