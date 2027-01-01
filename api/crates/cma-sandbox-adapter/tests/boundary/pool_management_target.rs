use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use cma_sandbox_adapter::{
    management_observation::{
        create_pool_definition, ensure_pool_definition, read_bound_pool_definitions,
        verify_pool_spec_pair, BoundPoolReadError, PoolObservationError,
    },
    management_status::native_pool_target,
    management_target::{apply_pool_target, PoolTargetError},
    management_target_policy::*,
    pool_model_verify::PoolVerificationError,
};
use http::{Request, Response};
use kube::{
    api::{ApiResource, DynamicObject, GroupVersionKind},
    client::Body,
    Api, Client, ResourceExt,
};
use serde_json::{json, Value};
use tower::service_fn;

#[path = "pool_management_cached_retire.rs"]
mod pool_management_cached_retire;
#[path = "pool_management_fenced.rs"]
mod pool_management_fenced;
#[path = "pool_management_reconcile.rs"]
mod pool_management_reconcile;
#[path = "pool_management_finality.rs"]
mod pool_management_finality;
#[path = "pool_management_zero.rs"]
mod pool_management_zero;

fn pool(uid: &str, version: &str, replicas: u32) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1alpha1",
        "kind": "SandboxWarmPool",
        "metadata": {"name": "original", "namespace": "native", "uid": uid, "resourceVersion": version},
        "spec": {"replicas": replicas}
    }))
    .unwrap()
}

fn failure(code: u16, reason: &str) -> Value {
    json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
        "code": code, "reason": reason, "message": reason})
}

type Requests = Arc<Mutex<Vec<(http::Method, Value)>>>;

fn provider(replies: Vec<(u16, Value)>) -> (Api<DynamicObject>, Requests) {
    named_provider("SandboxWarmPool", "original", replies)
}

fn named_provider(
    kind: &str,
    name: &str,
    replies: Vec<(u16, Value)>,
) -> (Api<DynamicObject>, Requests) {
    let resource =
        ApiResource::from_gvk(&GroupVersionKind::gvk("agents.x-k8s.io", "v1alpha1", kind));
    let collection = format!(
        "/apis/agents.x-k8s.io/v1alpha1/namespaces/native/{}",
        resource.plural
    );
    let named = format!("{collection}/{name}");
    let recorded = Requests::default();
    let requests = recorded.clone();
    let replies = Arc::new(Mutex::new(VecDeque::from(replies)));
    let service = service_fn(move |request: Request<Body>| {
        let expected = if request.method() == http::Method::POST {
            collection.as_str()
        } else {
            named.as_str()
        };
        assert_eq!(request.uri().path(), expected);
        let (status, reply) = replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected provider call");
        let requests = requests.clone();
        async move {
            let (parts, body) = request.into_parts();
            let bytes = body.collect_bytes().await.unwrap();
            let payload = if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            };
            requests.lock().unwrap().push((parts.method, payload));
            Ok::<_, Infallible>(
                Response::builder()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&reply).unwrap()))
                    .unwrap(),
            )
        }
    });
    (
        Api::namespaced_with(Client::new(service, "native"), "native", &resource),
        recorded,
    )
}

#[tokio::test]
async fn pool_replica_updates_preserve_retirement_and_patch_preconditions() {
    let expected_patch = json!({
        "metadata": {"uid": "bound-pool", "resourceVersion": "7"},
        "spec": {"replicas": 0}
    });
    for marker in ["cma/native-pool-retiring", "cma/native-cold-pool-retiring"] {
        let mut original = pool("bound-pool", "7", 2);
        original.metadata.annotations = Some([(marker.into(), "false".into())].into());
        let (api, calls) = provider(vec![]);
        assert!(matches!(
            apply_pool_target(&api, original.clone(), &pool("unused", "0", 2)).await,
            Err(PoolTargetError::Retiring)
        ));
        assert!(calls.lock().unwrap().is_empty());

        let mut response = original.clone();
        response.metadata.resource_version = Some("8".into());
        response.data["spec"]["replicas"] = json!(0);
        let (api, calls) = provider(vec![(200, json!(response))]);
        assert!(apply_pool_target(&api, original, &pool("unused", "0", 0))
            .await
            .is_ok());
        assert_eq!(
            *calls.lock().unwrap(),
            [(http::Method::PATCH, expected_patch.clone())]
        );
    }

    let (api, calls) = provider(vec![]);
    assert!(
        apply_pool_target(&api, pool("bound-pool", "7", 2), &pool("unused", "0", 2))
            .await
            .is_ok()
    );
    assert!(calls.lock().unwrap().is_empty());

    let mut invalid_target = pool("unused", "0", 1001);
    let (api, calls) = provider(vec![]);
    assert!(matches!(
        apply_pool_target(&api, pool("bound-pool", "7", 2), &invalid_target).await,
        Err(PoolTargetError::InvalidTarget)
    ));
    invalid_target.metadata.name = Some("different-pool".into());
    assert!(matches!(
        apply_pool_target(&api, pool("bound-pool", "7", 2), &invalid_target).await,
        Err(PoolTargetError::Verification(
            PoolVerificationError::Identity
        ))
    ));
    assert!(calls.lock().unwrap().is_empty());

    let mut response = pool("bound-pool", "8", 3);
    response.metadata.annotations =
        Some([("cma/native-pool-retiring".into(), String::new())].into());
    let (api, calls) = provider(vec![(200, json!(response))]);
    assert!(matches!(
        apply_pool_target(&api, pool("bound-pool", "7", 2), &pool("unused", "0", 3)).await,
        Err(PoolTargetError::Retiring)
    ));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn pool_replica_updates_preserve_recovery_and_error_order() {
    let original = pool("bound-pool", "7", 2);
    let desired = pool("unused", "0", 3);
    let lost = (504, failure(504, "Timeout"));
    let expected_patch = json!({
        "metadata": {"uid": "bound-pool", "resourceVersion": "7"},
        "spec": {"replicas": 3}
    });
    for (status, readback, accepted, provider_code) in [
        (200, json!(pool("bound-pool", "8", 3)), true, 0),
        (200, json!(pool("bound-pool", "8", 2)), false, 504),
        (200, json!(pool("different-pool", "8", 3)), false, 504),
        (404, failure(404, "NotFound"), false, 504),
        (429, failure(429, "TooManyRequests"), false, 429),
    ] {
        let (api, calls) = provider(vec![lost.clone(), (status, readback)]);
        let result = apply_pool_target(&api, original.clone(), &desired).await;
        if accepted {
            let updated = result.unwrap();
            assert_eq!(updated.metadata.uid.as_deref(), Some("bound-pool"));
            assert_eq!(updated.metadata.resource_version.as_deref(), Some("8"));
        } else {
            assert!(
                matches!(result, Err(PoolTargetError::Provider(kube::Error::Api(error))) if error.code == provider_code)
            );
        }
        assert_eq!(
            *calls.lock().unwrap(),
            [
                (http::Method::PATCH, expected_patch.clone()),
                (http::Method::GET, Value::Null),
            ]
        );
    }

    let (api, calls) = provider(vec![(200, json!(pool("different-pool", "8", 3)))]);
    assert!(matches!(
        apply_pool_target(&api, original.clone(), &desired).await,
        Err(PoolTargetError::Replaced)
    ));
    assert_eq!(calls.lock().unwrap().len(), 1);

    let (api, calls) = provider(vec![(200, json!(pool("bound-pool", "8", 2)))]);
    assert!(matches!(
        apply_pool_target(&api, original, &desired).await,
        Err(PoolTargetError::Verification(
            PoolVerificationError::ConfigurationDrift
        ))
    ));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[test]
fn pool_target_rules_keep_both_markers_and_original_uid() {
    assert!(pool_admission_is_open(false, false));
    for markers in [(true, false), (false, true), (true, true)] {
        assert!(!pool_admission_is_open(markers.0, markers.1));
        assert!(!pool_target_admission_allowed(1, markers));
        assert!(pool_target_admission_allowed(0, markers));
    }
    let original = Some("bound");
    assert!(pool_target_uid_matches(original, original));
    assert!(pool_target_uid_matches(None, None));
    assert!(!pool_target_uid_matches(original, None));
    assert!(!pool_target_uid_matches(None, original));
    assert!(!pool_target_uid_matches(original, Some("other")));
    assert!(pool_target_recovery_matches(original, original, Some(true)));
    assert!(!pool_target_recovery_matches(
        original,
        Some("other"),
        Some(true)
    ));
    assert!(!pool_target_recovery_matches(
        original,
        original,
        Some(false)
    ));
    assert!(!pool_target_recovery_matches(original, original, None));
}

#[tokio::test]
async fn pool_target_patch_decision_preserves_qualified_json_equality() {
    let rendered = [
        json!(0),
        json!(-0_i64),
        json!(2),
        json!(2_i64),
        json!(2_u64),
        json!(1000),
    ];
    for actual in &rendered {
        for desired in &rendered {
            let mut original = pool("bound-pool", "7", 2);
            original.data["spec"]["replicas"] = actual.clone();
            let mut requested = pool("unused", "0", 2);
            requested.data["spec"]["replicas"] = desired.clone();
            let actual_target = native_pool_target(&original).unwrap();
            let desired_target = native_pool_target(&requested).unwrap();
            assert_eq!(
                pool_target_needs_patch(actual_target, desired_target),
                actual != desired
            );
        }
    }

    for desired in [json!(2.0), json!("2"), json!(-1), json!(1001), json!(null)] {
        let (api, calls) = provider(vec![]);
        let original = pool("bound-pool", "7", 2);
        let mut requested = pool("unused", "0", 2);
        requested.data["spec"]["replicas"] = desired;
        assert!(matches!(
            apply_pool_target(&api, original, &requested).await,
            Err(PoolTargetError::InvalidTarget)
        ));
        assert!(calls.lock().unwrap().is_empty());
    }
}

#[test]
fn resize_seed_check_requires_positive_target_and_relevant_resources() {
    for (replicas, healthy, drift, expected) in [
        (1, true, false, true),
        (1000, false, true, true),
        (1, false, false, false),
        (0, true, false, false),
        (0, false, true, false),
    ] {
        assert_eq!(pool_resize_checks_seed(replicas, healthy, drift), expected);
    }
}

#[test]
fn seed_rule_requires_original_live_ready_snapshot() {
    for (uid, deleting, format, ready, expected) in [
        (Some("uid"), false, Some("1"), Some(true), true),
        (Some("other"), false, Some("1"), Some(true), false),
        (None, false, Some("1"), Some(true), false),
        (Some("uid"), true, Some("1"), Some(true), false),
        (Some("uid"), false, Some("2"), Some(true), false),
        (Some("uid"), false, None, Some(true), false),
        (Some("uid"), false, Some("1"), Some(false), false),
        (Some("uid"), false, Some("1"), None, false),
    ] {
        assert_eq!(
            pool_seed_matches("uid", uid, deleting, format, ready),
            expected
        );
    }
}

#[tokio::test]
async fn pool_observation_never_creates_after_a_failed_or_replaced_read() {
    let desired = pool("unused", "0", 3);
    let read = json!(pool("retained", "7", 3));
    let (api, calls) = provider(vec![(200, read.clone())]);
    let found = ensure_pool_definition(&api, &desired).await.unwrap();
    assert_eq!(found.metadata.uid.as_deref(), Some("retained"));
    assert_eq!(*calls.lock().unwrap(), [(http::Method::GET, Value::Null)]);

    let (api, calls) = provider(vec![(429, failure(429, "TooManyRequests"))]);
    assert!(matches!(
        ensure_pool_definition(&api, &desired).await,
        Err(PoolObservationError::Provider(kube::Error::Api(error))) if error.code == 429
    ));
    assert_eq!(*calls.lock().unwrap(), [(http::Method::GET, Value::Null)]);

    let mut foreign = pool("other", "8", 3);
    foreign.metadata.namespace = Some("foreign".into());
    let (api, calls) = provider(vec![(200, json!(foreign))]);
    assert!(matches!(
        ensure_pool_definition(&api, &desired).await,
        Err(PoolObservationError::Verification(
            PoolVerificationError::Identity
        ))
    ));
    assert_eq!(*calls.lock().unwrap(), [(http::Method::GET, Value::Null)]);

    let (api, calls) = provider(vec![(404, failure(404, "NotFound")), (201, read)]);
    assert!(ensure_pool_definition(&api, &desired).await.is_ok());
    assert_eq!(
        *calls.lock().unwrap(),
        [
            (http::Method::GET, Value::Null),
            (http::Method::POST, json!(desired))
        ]
    );
}

#[tokio::test]
async fn pool_create_recovers_once_and_preserves_provider_error_order() {
    let desired = pool("unused", "0", 3);
    let exact = pool("recovered", "9", 3);
    for (code, reply, accepted, refusal) in [
        (200, json!(exact), true, 0),
        (404, failure(404, "NotFound"), false, 504),
        (429, failure(429, "TooManyRequests"), false, 429),
        (200, json!(pool("recovered", "9", 2)), false, 0),
    ] {
        let (api, calls) = provider(vec![(504, failure(504, "Timeout")), (code, reply)]);
        let result = create_pool_definition(&api, &desired).await;
        if accepted {
            let observed = result.unwrap();
            assert_eq!(observed.metadata.uid.as_deref(), Some("recovered"));
            assert_eq!(observed.metadata.resource_version.as_deref(), Some("9"));
        } else if refusal != 0 {
            assert!(matches!(
                result, Err(PoolObservationError::Provider(kube::Error::Api(error))) if error.code == refusal
            ));
        } else {
            assert!(matches!(
                result,
                Err(PoolObservationError::Verification(
                    PoolVerificationError::ConfigurationDrift
                ))
            ));
        }
        assert_eq!(
            *calls.lock().unwrap(),
            [
                (http::Method::POST, json!(desired)),
                (http::Method::GET, Value::Null)
            ]
        );
    }

    let (api, calls) = provider(vec![(201, json!(pool("wrong-spec", "8", 2)))]);
    assert!(matches!(
        create_pool_definition(&api, &desired).await,
        Err(PoolObservationError::Verification(
            PoolVerificationError::ConfigurationDrift
        ))
    ));
    assert_eq!(
        *calls.lock().unwrap(),
        [(http::Method::POST, json!(desired))]
    );
}

#[test]
fn bound_pool_spec_verification_keeps_template_and_retirement_error_priority() {
    let template = pool("template", "7", 2);
    let actual = pool("pool", "8", 2);
    let mut desired_template = pool("unused-template", "0", 3);
    desired_template.types.as_mut().unwrap().kind = "SandboxTemplate".into();
    let mut desired_pool = pool("unused-pool", "0", 3);
    desired_pool.types.as_mut().unwrap().kind = "SandboxClaim".into();
    assert!(matches!(
        verify_pool_spec_pair(&template, &desired_template, &actual, &desired_pool),
        Err(BoundPoolSpecError::Verification(
            PoolVerificationError::ConfigurationDrift
        ))
    ));
    assert!(matches!(
        verify_pool_spec_pair(&template, &template, &actual, &desired_pool),
        Err(BoundPoolSpecError::Verification(
            PoolVerificationError::Conflict
        ))
    ));
    for marker in ["cma/native-pool-retiring", "cma/native-cold-pool-retiring"] {
        let mut retiring = actual.clone();
        retiring.metadata.annotations = Some([(marker.into(), String::new())].into());
        assert!(verify_pool_spec_pair(&template, &template, &retiring, &actual).is_ok());
        assert!(matches!(
            verify_pool_spec_pair(&template, &desired_template, &retiring, &desired_pool),
            Err(BoundPoolSpecError::Retiring)
        ));
    }
}

#[tokio::test]
async fn bound_pool_read_checks_original_identity_and_error_order() {
    let mut desired_template = pool("original-template-uid", "2", 0);
    desired_template.metadata.name = Some("original-template".into());
    desired_template.types.as_mut().unwrap().kind = "SandboxTemplate".into();

    for case in [
        "both_failed",
        "replaced_template",
        "foreign_template",
        "pool_failure",
        "replaced_pool",
        "invalid_target",
        "retiring",
        "cold_retiring",
        "open_survivor",
        "complete",
    ] {
        let mut template = desired_template.clone();
        let mut observed = pool("original-pool-uid", "7", 2);
        if case == "foreign_template" {
            template.metadata.namespace = Some("foreign".into());
        }
        if case == "replaced_template" {
            template.metadata.uid = Some("replacement".into());
        }
        if case == "replaced_pool" {
            observed.metadata.uid = Some("replacement".into());
        }
        if case == "invalid_target" {
            observed.data["spec"]["replicas"] = json!(1001);
        }
        if matches!(
            case,
            "retiring" | "cold_retiring" | "complete" | "invalid_target"
        ) {
            let marker = if case == "cold_retiring" {
                "cma/native-cold-pool-retiring"
            } else {
                "cma/native-pool-retiring"
            };
            observed.metadata.annotations = Some([(marker.into(), String::new())].into());
        }
        let template_reply = match case {
            "both_failed" => (429, failure(429, "template unavailable")),
            "retiring" | "cold_retiring" | "open_survivor" => {
                (404, failure(404, "NotFound"))
            }
            _ => (200, json!(template)),
        };
        let pool_reply = match case {
            "both_failed" | "replaced_template" | "foreign_template" | "pool_failure" => {
                (403, failure(403, "pool unavailable"))
            }
            _ => (200, json!(observed)),
        };
        let (templates, template_calls) =
            named_provider("SandboxTemplate", "original-template", vec![template_reply]);
        let (pools, pool_calls) = provider(vec![pool_reply]);
        let mut renders = 0;
        let result = read_bound_pool_definitions(
            &templates,
            &pools,
            ("original-template", "original-template-uid"),
            ("original", "original-pool-uid"),
            &desired_template,
            |expected_template, replicas| {
                renders += 1;
                assert_eq!(
                    expected_template.uid().as_deref(),
                    Some("original-template-uid")
                );
                assert_eq!(replicas, 2);
                Ok::<_, ()>(pool("unused", "0", replicas))
            },
        )
        .await;

        match case {
            "both_failed" => assert!(matches!(
                result, Err(BoundPoolReadError::Provider(kube::Error::Api(error))) if error.code == 429
            )),
            "pool_failure" => assert!(matches!(
                result, Err(BoundPoolReadError::Provider(kube::Error::Api(error))) if error.code == 403
            )),
            "replaced_template" | "replaced_pool" => {
                assert!(matches!(result, Err(BoundPoolReadError::Replaced)))
            }
            "foreign_template" => assert!(matches!(
                result,
                Err(BoundPoolReadError::Verification(
                    PoolVerificationError::Identity
                ))
            )),
            "invalid_target" => assert!(matches!(result, Err(BoundPoolReadError::InvalidTarget))),
            "retiring" | "cold_retiring" => {
                assert!(matches!(result, Err(BoundPoolReadError::Retiring)))
            }
            _ => {
                let verified = result.unwrap();
                assert_eq!(verified.template.is_some(), case == "complete");
                assert_eq!(
                    verified.pool.unwrap().0.uid().as_deref(),
                    Some("original-pool-uid")
                );
            }
        }
        assert_eq!(
            renders,
            usize::from(matches!(
                case,
                "retiring" | "cold_retiring" | "complete" | "open_survivor"
            )),
            "{case}"
        );
        assert_eq!(
            *template_calls.lock().unwrap(),
            [(http::Method::GET, Value::Null)]
        );
        assert_eq!(
            *pool_calls.lock().unwrap(),
            [(http::Method::GET, Value::Null)]
        );
    }
}
