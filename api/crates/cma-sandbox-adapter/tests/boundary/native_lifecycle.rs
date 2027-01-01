use cma_sandbox_adapter::lifecycle_policy::*;

#[test]
fn native_client_requires_the_original_provider_evidence() {
    assert!(sandbox_client_authority(true, true, true, true, true));
    for (pools, capacity, config, scope, startup) in [
        (false, true, true, true, true),
        (true, false, true, true, true),
        (true, true, false, true, true),
        (true, true, true, false, true),
        (true, true, true, true, false),
    ] {
        assert!(!sandbox_client_authority(pools, capacity, config, scope, startup));
    }
    for (ns, owner, uid, version, expected) in [
        (Some("ns"), Some("owner"), Some("uid"), Some("1"), true),
        (None, Some("owner"), Some("uid"), Some("1"), false),
        (Some("other"), Some("owner"), Some("uid"), Some("1"), false),
        (Some("ns"), None, Some("uid"), Some("1"), false),
        (Some("ns"), Some("other"), Some("uid"), Some("1"), false),
        (Some("ns"), Some("owner"), None, Some("1"), false),
        (Some("ns"), Some("owner"), Some(""), Some("1"), false),
        (Some("ns"), Some("owner"), Some("uid"), None, false),
        (Some("ns"), Some("owner"), Some("uid"), Some(""), false),
    ] {
        assert_eq!(sandbox_owned_metadata(ns, "ns", owner, "owner", uid, version), expected);
    }
    for (uid, mode, owned, expected) in [
        (Some("uid"), Some("Suspended"), true, true),
        (Some("other"), Some("Suspended"), true, false),
        (None, Some("Suspended"), true, false),
        (Some("uid"), None, true, false),
        (Some("uid"), Some("Running"), true, false),
        (Some("uid"), Some("Suspended"), false, false),
    ] {
        assert_eq!(sandbox_suspended_prefetch(uid, "uid", mode, owned), expected);
    }
    assert!(sandbox_inventory_count_allowed(10_000));
    assert!(!sandbox_inventory_count_allowed(10_001));
    for (deleting, resumed, ready, expected) in [
        (false, true, None, true),
        (false, false, Some(true), true),
        (false, false, Some(false), false),
        (false, false, None, false),
        (true, true, None, false),
        (true, false, Some(true), false),
    ] {
        assert_eq!(sandbox_ready_for_binding(deleting, resumed, ready), expected);
    }
}

#[test]
fn native_request_policy_keeps_original_authority_and_limits() {
    assert!(allocation_sandbox_key_matches(Some("original"), "original"));
    for key in [Some("replacement"), Some(""), None] {
        assert!(!allocation_sandbox_key_matches(key, "original"));
    }
    assert!(!allocation_sandbox_key_matches(Some(""), ""));
    for (quantity, allowed) in [
        (None, false), (Some(0), false), (Some(1), true), (Some(1_048_576), true),
        (Some(1_048_577), false),
    ] {
        assert_eq!(sandbox_resource_size_allowed(quantity), allowed);
    }
    for (owner, command, timeout, token, allowed) in [
        (Some("original"), 1, false, false, true),
        (Some("replacement"), 1, false, false, false),
        (None, 1, false, false, false),
        (Some("original"), 0, false, false, false),
        (Some("original"), 1, true, false, false),
        (Some("original"), 1, false, true, false),
    ] {
        assert_eq!(
            sandbox_provider_request_allowed(owner, "original", command, timeout, token),
            allowed,
        );
    }
}

#[test]
fn native_deployment_and_handle_require_all_identity_fields() {
    for (namespace, deployment, account, class, secret, bytes, allowed) in [
        (true, true, true, None, true, 32, true),
        (true, true, true, Some(true), true, 8192, true),
        (false, true, true, None, true, 32, false),
        (true, false, true, None, true, 32, false),
        (true, true, false, None, true, 32, false),
        (true, true, true, Some(false), true, 32, false),
        (true, true, true, None, false, 32, false),
        (true, true, true, None, true, 31, false),
        (true, true, true, None, true, 8193, false),
    ] {
        assert_eq!(
            sandbox_deployment_allowed(namespace, deployment, account, class, secret, bytes),
            allowed
        );
    }
    for (name, uid, allowed) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
        (false, false, false),
    ] {
        assert_eq!(sandbox_handle_identity_allowed(name, uid), allowed);
    }
}

#[test]
fn native_lifecycle_keeps_original_authority() {
    let original = LifecycleIncarnation {
        scope: "provider",
        namespace: "fixture",
        name: "member",
        uid: "uid",
        generation: 3,
        identity_digest: "digest",
    };
    assert!(lifecycle_incarnation_matches(original, original));
    for observed in [
        LifecycleIncarnation {
            scope: "other",
            ..original
        },
        LifecycleIncarnation {
            namespace: "other",
            ..original
        },
        LifecycleIncarnation {
            name: "other",
            ..original
        },
        LifecycleIncarnation {
            uid: "other",
            ..original
        },
        LifecycleIncarnation {
            generation: 4,
            ..original
        },
        LifecycleIncarnation {
            identity_digest: "other",
            ..original
        },
    ] {
        assert!(!lifecycle_incarnation_matches(observed, original));
    }
    assert!(lifecycle_annotation_matches(
        "spec", "spec", None, "expected"
    ));
    assert!(lifecycle_annotation_matches(
        "owner",
        "spec",
        Some("expected"),
        "expected"
    ));
    assert!(!lifecycle_annotation_matches(
        "owner", "spec", None, "expected"
    ));
    assert_eq!(
        lifecycle_create_authority(true, Some("key")),
        CreateAuthority::Journaled("key")
    );
    assert_eq!(
        lifecycle_create_authority(true, None),
        CreateAuthority::Missing
    );
    assert_eq!(
        lifecycle_create_authority(false, Some("key")),
        CreateAuthority::Ordinary(Some("key"))
    );
    assert_eq!(
        lifecycle_create_authority(false, None),
        CreateAuthority::Ordinary(None)
    );
    assert!(lifecycle_api_resource("sandboxes", "sandboxes"));
    assert!(!lifecycle_api_resource("sandboxes", "sandboxclaims"));
    assert!(lifecycle_member_exists(Some("original"), "original"));
    assert!(!lifecycle_member_exists(Some("replacement"), "original"));
    assert!(!lifecycle_member_exists(None, "original"));
    assert_eq!(lifecycle_mode(true), "Suspended");
    assert_eq!(lifecycle_mode(false), "Running");
    assert!(lifecycle_missing_delete(404));
    for status in [400, 403, 409, 410, 422, 429, 500] {
        assert!(!lifecycle_missing_delete(status));
    }
    assert!(admitted_metadata_matches(
        "a",
        "a",
        false,
        Some("b"),
        Some("b")
    ));
    assert!(admitted_metadata_matches("a", "a", false, None, None));
    assert!(!admitted_metadata_matches(
        "a",
        "a",
        true,
        Some("b"),
        Some("b")
    ));
    assert!(!admitted_metadata_matches(
        "b",
        "a",
        false,
        Some("b"),
        Some("b")
    ));
    assert!(!admitted_metadata_matches("a", "a", false, None, Some("b")));
    assert!(legacy_volume_scope_matches(
        Some("ns"),
        "ns",
        Some("deploy"),
        "deploy",
        false,
        Some("id"),
        "id"
    ));
    assert!(!legacy_volume_scope_matches(
        Some("ns"),
        "ns",
        Some("deploy"),
        "deploy",
        false,
        Some("other"),
        "id"
    ));
    assert!(!legacy_volume_scope_matches(
        None,
        "ns",
        Some("deploy"),
        "deploy",
        false,
        Some("id"),
        "id"
    ));
    assert!(!legacy_volume_scope_matches(
        Some("ns"),
        "ns",
        Some("other"),
        "deploy",
        false,
        Some("id"),
        "id"
    ));
    assert!(!legacy_volume_scope_matches(
        Some("ns"),
        "ns",
        Some("deploy"),
        "deploy",
        true,
        Some("id"),
        "id"
    ));
}

#[test]
fn spec_stamp_exception_still_requires_the_separate_spec_check() {
    use cma_sandbox_adapter::lifecycle::{validate_admitted, LifecycleError};
    use serde_json::json;

    let desired: kube::api::DynamicObject = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"member","annotations":{"spec":"expected","owner":"retained"}},
        "spec": {},
    }))
    .unwrap();
    let mut actual = desired.clone();
    actual
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .insert("spec".into(), "other".into());
    let check = |matches| {
        validate_admitted(
            &actual,
            &desired,
            "upgrade",
            "spec",
            || Ok(matches),
            |_| Ok(()),
            |_, _| true,
            || LifecycleError::Rejected("drift"),
        )
    };
    assert!(check(true).is_ok());
    assert!(matches!(
        check(false),
        Err(LifecycleError::Rejected(
            "Sandbox identity conflicts with its creation request"
        ))
    ));
}

#[tokio::test]
async fn named_create_keeps_receipt_and_readback_distinct() {
    use cma_sandbox_adapter::lifecycle::{create_or_observe, create_receipted, LifecycleError};
    use http::{Method, Request, Response};
    use kube::{client::Body, Client};
    use serde_json::json;
    use std::{
        collections::VecDeque,
        convert::Infallible,
        sync::{Arc, Mutex},
    };
    use tower::service_fn;

    for (receipted, steps, expected) in [
        (false, vec![(Method::GET, 200u16)], Ok("uid")),
        (true, vec![(Method::GET, 200)], Err(0)),
        (
            true,
            vec![(Method::GET, 404), (Method::POST, 200)],
            Ok("uid"),
        ),
        (
            true,
            vec![(Method::GET, 404), (Method::POST, 503)],
            Err(503),
        ),
        (
            false,
            vec![(Method::GET, 404), (Method::POST, 503), (Method::GET, 200)],
            Ok("uid"),
        ),
        (
            false,
            vec![(Method::GET, 404), (Method::POST, 503), (Method::GET, 404)],
            Err(503),
        ),
        (
            false,
            vec![(Method::GET, 404), (Method::POST, 503), (Method::GET, 403)],
            Err(403),
        ),
    ] {
        let object = json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
            "metadata":{"name":"member","namespace":"fixture","uid":"uid","resourceVersion":"7"}});
        let desired = serde_json::from_value(object.clone()).unwrap();
        let steps = Arc::new(Mutex::new(VecDeque::from(steps)));
        let queue = steps.clone();
        let service = service_fn(move |request: Request<Body>| {
            let (method, status) = queue
                .lock()
                .unwrap()
                .pop_front()
                .expect("extra provider call");
            assert_eq!(request.method(), method);
            let suffix = if method == Method::GET {
                "/sandboxes/member"
            } else {
                "/sandboxes"
            };
            assert!(request.uri().path().ends_with(suffix));
            let row = if status == 200 {
                object.clone()
            } else {
                let reason = match status {
                    404 => "NotFound",
                    403 => "Forbidden",
                    _ => "ServiceUnavailable",
                };
                json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":status,"reason":reason})
            };
            async move {
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Body::from(row.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let api = super::native_cleanup_inventory::dynamic(
            Client::new(service, "fixture"),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        let result = if receipted {
            create_receipted(&api, &desired).await
        } else {
            create_or_observe(&api, &desired).await
        };
        let actual = result
            .map(|row| row.metadata.uid.unwrap())
            .map_err(|error| match error {
                LifecycleError::Rejected(
                    "existing Sandbox cannot acquire a new creation receipt",
                ) => 0,
                LifecycleError::Provider(kube::Error::Api(error)) => error.code,
                error => panic!("unexpected Lifecycle error: {error:?}"),
            });
        assert_eq!(actual, expected.map(str::to_owned));
        assert!(steps.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn receipted_delete_keeps_provider_preconditions_and_response() {
    use cma_sandbox_adapter::lifecycle::{delete_receipted, LifecycleError};
    use http::{Method, Request, Response};
    use kube::{client::Body, Client};
    use serde_json::json;
    use std::convert::Infallible;
    use tower::service_fn;

    let object = json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"member","namespace":"fixture","uid":"uid","resourceVersion":"7"}});
    let observed = serde_json::from_value(object.clone()).unwrap();
    let status = json!({"apiVersion":"v1","kind":"Status","status":"Success"});
    let missing = json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","code":404});
    for (code, reply) in [(200, object), (200, status), (404, missing)] {
        let body = reply.to_string();
        let service = service_fn(move |request: Request<Body>| {
            assert_eq!(request.method(), Method::DELETE);
            assert!(request.uri().path().ends_with("/sandboxes/member"));
            let body = body.clone();
            async move {
                let bytes = request.into_body().collect_bytes().await.unwrap();
                let sent: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(
                    sent["preconditions"],
                    json!({"uid":"uid","resourceVersion":"7"})
                );
                assert_eq!(sent["propagationPolicy"], "Foreground");
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(code)
                        .body(Body::from(body.into_bytes()))
                        .unwrap(),
                )
            }
        });
        let api = super::native_cleanup_inventory::dynamic(
            Client::new(service, "fixture"),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        match delete_receipted(&api, &observed).await {
            Ok(digest) if code == 200 => {
                let expected = if reply["kind"] == "Sandbox" {
                    cma_runtime_wire::provider_finality::provider_request_digest(&observed).unwrap()
                } else {
                    let status: kube::core::Status = serde_json::from_value(reply).unwrap();
                    cma_runtime_wire::provider_finality::provider_request_digest(&status).unwrap()
                };
                assert_eq!(digest, expected);
            }
            Err(LifecycleError::Provider(kube::Error::Api(error))) => assert_eq!(error.code, code),
            other => panic!("unexpected DELETE result: {other:?}"),
        }
    }
}

#[tokio::test]
async fn lifecycle_discovery_requires_every_original_resource() {
    use cma_sandbox_adapter::lifecycle::{preflight, LifecycleError};
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::APIResourceList;
    use serde_json::json;

    fn catalog(names: &[&str]) -> APIResourceList {
        serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "APIResourceList", "groupVersion": "fixture/v1",
            "resources": names.iter().map(|name| json!({
                "name": name, "singularName": "", "namespaced": true, "kind": "fixture", "verbs": []
            })).collect::<Vec<_>>()
        }))
        .unwrap()
    }

    let missing_core = preflight(
        async { Ok::<_, LifecycleError>(()) },
        async { Ok(catalog(&["other"])) },
        async { panic!("extensions must follow the original Sandbox discovery") },
    )
    .await;
    assert!(matches!(
        missing_core,
        Err(LifecycleError::Unavailable(
            "agents.x-k8s.io/v1beta1 sandboxes CRD missing"
        ))
    ));
    let ready = preflight(
        async { Ok::<_, LifecycleError>(()) },
        async { Ok(catalog(&["other", "sandboxes"])) },
        async { Ok(catalog(&["other", "sandboxwarmpools", "sandboxclaims"])) },
    )
    .await;
    assert!(ready.is_ok());
    for missing in ["sandboxclaims", "sandboxwarmpools"] {
        let result = preflight(
            async { Ok::<_, LifecycleError>(()) },
            async { Ok(catalog(&["sandboxes"])) },
            async { Ok(catalog(&[missing, "other"])) },
        )
        .await;
        assert!(matches!(
            result,
            Err(LifecycleError::Unavailable(
                "extensions.agents.x-k8s.io/v1beta1 warm pool CRDs missing"
            ))
        ));
    }
}

#[test]
fn lifecycle_checks_every_submitted_annotation() {
    let spec = ("spec", None, "expected");
    let exact = ("name", Some("expected"), "expected");
    let drift = ("other", Some("changed"), "expected");
    assert!(lifecycle_annotations_match(&[spec, exact], "spec"));
    assert!(!lifecycle_annotations_match(&[spec, exact, drift], "spec"));
    assert!(!lifecycle_annotations_match(&[drift, exact, spec], "spec"));
}
