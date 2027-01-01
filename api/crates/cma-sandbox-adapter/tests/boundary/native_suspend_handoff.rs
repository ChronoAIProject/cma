use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::{
    suspend_handoff::{PreparedKey, SuspendHandoff, SuspendedKey},
    suspend_handoff_policy::{handoff_cache_should_prune, handoff_is_fresh},
    suspension_patch::{patch_suspended_member, prepare_suspend_patch, SuspensionPatchError},
    suspension_policy::{
        must_recheck_suspension, permit_identity_matches, prepared_suspend_conflict,
        successor_matches, suspend_observed_mode, suspension_owner_matches,
        suspension_patch_uid_matches, suspension_poll_action, transition_version_route,
        SuspendObservedMode, SuspensionPollAction, TransitionVersion,
    },
    suspension_wait::wait_suspended_member,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, client::Body, Api, Client};
use serde_json::json;
use std::{
    collections::VecDeque,
    convert::Infallible,
    future::ready,
    sync::{Arc, Mutex},
    time::Duration,
};
use tower::service_fn;

fn observed(name: &str, version: &str) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {"name": name, "resourceVersion": version}
    }))
    .unwrap()
}

#[test]
fn handoff_expires_at_five_seconds() {
    assert!(handoff_is_fresh(0));
    assert!(handoff_is_fresh(4_999_999_999));
    assert!(!handoff_is_fresh(5_000_000_000));
    assert!(!handoff_is_fresh(5_000_000_001));
}

#[test]
fn handoff_pruning_starts_at_256_entries() {
    assert!(!handoff_cache_should_prune(255));
    assert!(handoff_cache_should_prune(256));
    assert!(handoff_cache_should_prune(257));
}

#[test]
fn prepared_and_suspended_handoffs_use_exact_keys_once() {
    let cache = SuspendHandoff::default();
    let prepared = PreparedKey {
        runtime: RuntimeHandle("original".into()),
        request_sha256: "original-request".into(),
        home_identity: "original-home".into(),
        resource_version: "7".into(),
        operation_id: "original-operation".into(),
    };
    let suspended = SuspendedKey {
        runtime: prepared.runtime.clone(),
        request_sha256: prepared.request_sha256.clone(),
        home_identity: prepared.home_identity.clone(),
    };
    let desired = observed("desired", "7");
    let first = observed("observed", "7");
    let second = observed("observed", "8");
    cache.store_prepared(prepared.clone(), desired.clone(), first.clone());
    cache.store_suspended(suspended.clone(), desired.clone(), second.clone());
    for wrong in [
        PreparedKey {
            runtime: RuntimeHandle("other".into()),
            ..prepared.clone()
        },
        PreparedKey {
            request_sha256: "other-request".into(),
            ..prepared.clone()
        },
        PreparedKey {
            home_identity: "other-home".into(),
            ..prepared.clone()
        },
        PreparedKey {
            resource_version: "8".into(),
            ..prepared.clone()
        },
        PreparedKey {
            operation_id: "other-operation".into(),
            ..prepared.clone()
        },
    ] {
        assert!(cache.take_prepared(&wrong).is_none());
    }
    for wrong in [
        SuspendedKey {
            runtime: RuntimeHandle("other".into()),
            ..suspended.clone()
        },
        SuspendedKey {
            request_sha256: "other-request".into(),
            ..suspended.clone()
        },
        SuspendedKey {
            home_identity: "other-home".into(),
            ..suspended.clone()
        },
    ] {
        assert!(cache.take_suspended(&wrong).is_none());
    }
    assert_eq!(
        cache.take_prepared(&prepared),
        Some((desired.clone(), first))
    );
    assert!(cache.take_prepared(&prepared).is_none());
    assert_eq!(cache.take_suspended(&suspended), Some((desired, second)));
    assert!(cache.take_suspended(&suspended).is_none());
}

#[test]
fn invalidate_clears_only_the_original_runtime() {
    let cache = SuspendHandoff::default();
    let original = RuntimeHandle("original".into());
    let foreign = RuntimeHandle("foreign".into());
    let mut keys = Vec::new();
    for runtime in [original.clone(), foreign] {
        let prepared = PreparedKey {
            runtime: runtime.clone(),
            request_sha256: "request".into(),
            home_identity: "home".into(),
            resource_version: "9".into(),
            operation_id: "operation".into(),
        };
        let suspended = SuspendedKey {
            runtime,
            request_sha256: "request".into(),
            home_identity: "home".into(),
        };
        cache.store_prepared(
            prepared.clone(),
            observed("desired", "9"),
            observed("original", "9"),
        );
        cache.store_suspended(
            suspended.clone(),
            observed("desired", "9"),
            observed("current", "10"),
        );
        keys.push((prepared, suspended));
    }
    cache.invalidate(&original);
    assert!(cache.take_prepared(&keys[0].0).is_none());
    assert!(cache.take_suspended(&keys[0].1).is_none());
    assert_eq!(
        cache.take_prepared(&keys[1].0),
        Some((observed("desired", "9"), observed("original", "9"))),
    );
    assert_eq!(
        cache.take_suspended(&keys[1].1),
        Some((observed("desired", "9"), observed("current", "10"))),
    );
}

#[test]
fn transition_permit_identity_requires_the_original_fields() {
    assert!(permit_identity_matches(
        "runtime", "runtime", "uid", "uid", 2, "7", true
    ));
    assert!(!permit_identity_matches(
        "runtime", "other", "uid", "uid", 2, "7", true
    ));
    assert!(!permit_identity_matches(
        "runtime", "runtime", "uid", "foreign", 2, "7", true
    ));
    assert!(!permit_identity_matches(
        "runtime", "runtime", "uid", "uid", 0, "7", true
    ));
    assert!(!permit_identity_matches(
        "runtime", "runtime", "uid", "uid", 2, "", true
    ));
    assert!(!permit_identity_matches(
        "runtime", "runtime", "uid", "uid", 2, "7", false
    ));
}

#[test]
fn transition_version_retains_the_original_version_and_refusal_order() {
    assert!(matches!(
        transition_version_route(None, Some("7")),
        TransitionVersion::Missing
    ));
    assert!(matches!(
        transition_version_route(Some(""), Some("7")),
        TransitionVersion::Missing
    ));
    assert!(matches!(
        transition_version_route(Some("8"), Some("7")),
        TransitionVersion::Changed
    ));
    assert!(matches!(
        transition_version_route(Some("7"), Some("7")),
        TransitionVersion::Current("7")
    ));
    assert!(matches!(
        transition_version_route(Some("8"), None),
        TransitionVersion::Current("8")
    ));
}

#[test]
fn successor_must_advance_generation_and_keep_the_original_shape() {
    assert!(successor_matches(2, 3, 1, true));
    assert!(!successor_matches(2, 2, 1, true));
    assert!(!successor_matches(2, 1, 1, true));
    assert!(!successor_matches(2, 3, 0, true));
    assert!(!successor_matches(2, 3, 1, false));
}

#[test]
fn suspension_recheck_starts_at_five_seconds() {
    assert!(must_recheck_suspension(false, 0));
    assert!(!must_recheck_suspension(true, 4_999_999_999));
    assert!(must_recheck_suspension(true, 5_000_000_000));
    assert!(must_recheck_suspension(true, 5_000_000_001));
}

#[test]
fn suspension_matches_only_the_original_owner_uid() {
    assert!(suspension_owner_matches("original", "original"));
    assert!(!suspension_owner_matches("replacement", "original"));
}

#[test]
fn suspension_completion_requires_fresh_member_evidence() {
    use SuspensionPollAction::{Complete, ConfirmMember, Wait};
    assert!(matches!(
        suspension_poll_action(true, true, true, true),
        Wait
    ));
    assert!(matches!(
        suspension_poll_action(false, true, false, false),
        Complete
    ));
    assert!(matches!(
        suspension_poll_action(false, true, true, true),
        Complete
    ));
    assert!(matches!(
        suspension_poll_action(false, true, false, true),
        ConfirmMember
    ));
    assert!(matches!(
        suspension_poll_action(false, false, false, false),
        ConfirmMember
    ));
}

#[tokio::test(start_paused = true)]
async fn pod_absence_reconfirms_the_actual_suspended_member() {
    for (replies, reads, starts_verified) in [
        (vec![Some(&["original"][..]), None], 1, true),
        (vec![Some(&["replacement"][..])], 1, true),
        (vec![Some(&[][..])], 1, true),
        (vec![None], 0, true),
        (vec![Some(&["replacement", "original"][..]), None], 2, false),
        (vec![Some(&["original", "replacement"][..]), None], 2, false),
    ] {
        let replies = Arc::new(Mutex::new(VecDeque::from(replies)));
        let provider = Arc::clone(&replies);
        let svc = service_fn(move |request: http::Request<Body>| {
            assert_eq!(request.method(), http::Method::GET);
            assert_eq!(
                request.uri().path(),
                "/api/v1/namespaces/fixture/pods/member"
            );
            let (status, response) = match provider.lock().unwrap().pop_front().unwrap() {
                Some(uids) => {
                    let owners: Vec<_> = uids
                        .iter()
                        .map(|uid| json!({
                            "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"member","uid":uid
                        }))
                        .collect();
                    (200, json!({
                        "apiVersion":"v1","kind":"Pod",
                        "metadata":{"name":"member","ownerReferences":owners}
                    }))
                }
                None => (
                    404,
                    json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":404,"reason":"NotFound"}),
                ),
            };
            async move {
                Ok::<_, Infallible>(
                    http::Response::builder()
                        .status(status)
                        .body(Body::from(response.to_string().into_bytes()))
                        .unwrap(),
                )
            }
        });
        let pods: Api<Pod> = Api::namespaced(Client::new(svc, "fixture"), "fixture");
        let confirmations = std::cell::Cell::new(0);
        let desired = observed("member", "7");
        let actual = wait_suspended_member(
            &pods,
            "member",
            "original",
            &desired,
            starts_verified.then(|| desired.clone()),
            || {
                confirmations.set(confirmations.get() + 1);
                if confirmations.get() == reads {
                    assert!(replies.lock().unwrap().is_empty());
                }
                let version = (7 + confirmations.get()).to_string();
                ready(Ok(Some(observed("member", &version))))
            },
            |member, expected| {
                assert_eq!(member.metadata.name, expected.metadata.name);
                Ok(())
            },
            |_| "provider error",
            |error| error,
            |_| Duration::from_millis(1),
        )
        .await
        .unwrap();
        assert_eq!(confirmations.get(), reads);
        assert_eq!(
            actual.metadata.resource_version.as_deref(),
            Some((7 + reads).to_string().as_str())
        );
        assert!(replies.lock().unwrap().is_empty());
    }
}

#[test]
fn prepared_suspension_retries_only_conflict() {
    assert!(prepared_suspend_conflict(Some(409)));
    assert!(!prepared_suspend_conflict(Some(403)));
    assert!(!prepared_suspend_conflict(Some(412)));
    assert!(!prepared_suspend_conflict(None));
}

#[test]
fn suspension_patch_requires_the_same_optional_uid() {
    assert!(suspension_patch_uid_matches(
        Some("original"),
        Some("original")
    ));
    assert!(!suspension_patch_uid_matches(
        Some("replacement"),
        Some("original")
    ));
    assert!(!suspension_patch_uid_matches(None, Some("original")));
    assert!(suspension_patch_uid_matches(None, None));
}

#[tokio::test]
async fn suspension_patch_checks_uid_and_limits_conflict_fallback() {
    for (status, observed_uid) in [
        (200, "original"),
        (200, "replacement"),
        (409, ""),
        (403, ""),
    ] {
        let member_path = "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member";
        let service = service_fn(move |request: http::Request<Body>| async move {
            assert_eq!(request.method(), http::Method::PATCH);
            assert_eq!(request.uri().path(), member_path);
            let patch: serde_json::Value =
                serde_json::from_slice(&request.into_body().collect_bytes().await.unwrap())
                    .unwrap();
            assert_eq!(
                patch["metadata"],
                json!({"uid":"original","resourceVersion":"7"})
            );
            assert_eq!(patch["spec"], json!({"operatingMode":"Suspended"}));
            let response = if status == 200 {
                json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "metadata":{"name":"member","uid":observed_uid,"resourceVersion":"8"},
                    "spec":{"operatingMode":"Suspended"}})
            } else {
                let reason = if status == 409 {
                    "Conflict"
                } else {
                    "Forbidden"
                };
                json!({"apiVersion":"v1","kind":"Status","status":"Failure","code":status,"reason":reason})
            };
            Ok::<_, Infallible>(
                http::Response::builder()
                    .status(status)
                    .body(Body::from(response.to_string().into_bytes()))
                    .unwrap(),
            )
        });
        let resource = kube::api::ApiResource::from_gvk_with_plural(
            &kube::core::GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
            "sandboxes",
        );
        let members = Api::namespaced_with(Client::new(service, "fixture"), "fixture", &resource);
        let mut actual = observed("member", "7");
        actual.metadata.uid = Some("original".to_owned());
        let result = patch_suspended_member(
            &members, "member", &actual,
            json!({"metadata":{"uid":"original","resourceVersion":"7"},"spec":{"operatingMode":"Suspended"}}),
        ).await;
        match (status, observed_uid) {
            (200, "original") => {
                let updated = result.unwrap();
                assert_eq!(updated.metadata.uid.as_deref(), Some("original"));
                assert_eq!(updated.metadata.resource_version.as_deref(), Some("8"));
            }
            (200, _) => {
                let error = result.unwrap_err();
                assert!(matches!(error, SuspensionPatchError::UidChanged));
                assert!(!error.prepared_conflict());
            }
            (code, _) => {
                let error = result.unwrap_err();
                assert!(
                    matches!(&error, SuspensionPatchError::Provider(kube::Error::Api(response)) if response.code == code)
                );
                assert_eq!(error.prepared_conflict(), code == 409);
            }
        }
    }
}

#[test]
fn suspend_mode_requires_a_running_or_suspended_member() {
    assert!(matches!(
        suspend_observed_mode(Some("Running")),
        SuspendObservedMode::Running
    ));
    assert!(matches!(
        suspend_observed_mode(Some("Suspended")),
        SuspendObservedMode::Suspended
    ));
    assert!(matches!(
        suspend_observed_mode(Some("Unknown")),
        SuspendObservedMode::Unsupported
    ));
    assert!(matches!(
        suspend_observed_mode(None),
        SuspendObservedMode::Unsupported
    ));
}

#[test]
fn ordinary_suspend_checks_the_observed_mode_before_the_version() {
    for (mode, expected_callbacks) in [
        (Some("Running"), &["spec", "version"][..]),
        (Some("Suspended"), &["spec"][..]),
        (Some("Unknown"), &[][..]),
        (None, &[][..]),
    ] {
        let mut actual = observed("member", "7");
        actual.metadata.uid = Some("original".to_owned());
        actual.data["spec"]["operatingMode"] = json!(mode);
        let mut desired = observed("member", "7");
        let checked = std::cell::RefCell::new(Vec::new());
        let patch = prepare_suspend_patch(
            &mut desired,
            &actual,
            |original, desired| {
                checked.borrow_mut().push("spec");
                assert_eq!(
                    original.data["spec"]["operatingMode"],
                    desired.data["spec"]["operatingMode"]
                );
                Ok(())
            },
            |original| {
                checked.borrow_mut().push("version");
                Ok(original.metadata.resource_version.as_deref().unwrap())
            },
            |reason| reason,
        );
        match mode {
            Some("Running") => assert_eq!(
                patch.unwrap(),
                Some(json!({
                    "metadata":{"uid":"original","resourceVersion":"7"},"spec":{"operatingMode":"Suspended"}
                }))
            ),
            Some("Suspended") => assert_eq!(patch.unwrap(), None),
            _ => assert_eq!(patch.unwrap_err(), "Sandbox operating mode is unsupported"),
        }
        assert_eq!(checked.take(), expected_callbacks);
    }
}
