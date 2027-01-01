use cma_sandbox_adapter::{
    management_target::{
        observe_fenced_pool_target, patch_fenced_pool_target, reconcile_existing_fenced_pool,
        reconcile_fenced_pool_patch, FencedPoolObservation, FencedPoolObservationError,
        FencedPoolPatchError, FencedPoolReconcileError, POOL_OP_FENCE_ANNOTATION,
    },
    management_target_policy::{
        fenced_pool_patch_error_action, fenced_pool_target_action, FencedPoolPatchErrorAction,
        FencedPoolTargetAction,
    },
    pool_model_verify::PoolVerificationError,
    v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite},
};
use kube::ResourceExt;
use serde_json::json;

use super::{failure, pool, provider};

#[tokio::test]
async fn fenced_pool_patch_uses_original_preconditions() {
    let returned_pool = pool("bound-pool", "8", 3);
    let (api, calls) = provider(vec![(200, json!(&returned_pool))]);
    let result = patch_fenced_pool_target(&api, "original", Some("bound-pool"), Some("7"), 91, 3)
        .await
        .unwrap();
    assert_eq!(result, returned_pool);
    assert_eq!(
        *calls.lock().unwrap(),
        [(
            http::Method::PATCH,
            json!({
                "metadata": {
                    "uid": "bound-pool",
                    "resourceVersion": "7",
                    "annotations": {"cma/pool-op-fence": "91"}
                },
                "spec": {"replicas": 3}
            })
        )]
    );

    let (api, calls) = provider(vec![(412, failure(412, "PreconditionFailed"))]);
    assert!(matches!(
        patch_fenced_pool_target(&api, "original", None, None, 1, 0).await,
        Err(kube::Error::Api(status)) if status.code == 412 && status.message == "PreconditionFailed"
    ));
    assert_eq!(
        *calls.lock().unwrap(),
        [(
            http::Method::PATCH,
            json!({
                "metadata": {
                    "uid": null, "resourceVersion": null, "annotations": {"cma/pool-op-fence": "1"}
                },
                "spec": {"replicas": 0}
            })
        )]
    );
}

#[test]
fn fenced_pool_actions_keep_the_one_reread() {
    use FencedPoolTargetAction::{Keep, Patch, Reread};
    assert_eq!(fenced_pool_target_action(1, 1, Some(5), 5, true), Keep);
    assert_eq!(fenced_pool_target_action(1, 1, Some(4), 5, true), Reread);
    assert_eq!(fenced_pool_target_action(1, 1, Some(4), 5, false), Keep);
    assert_eq!(fenced_pool_target_action(1, 1, Some(6), 5, true), Patch);
    assert_eq!(fenced_pool_target_action(1, 1, None, 5, true), Patch);
    assert_eq!(fenced_pool_target_action(1, 0, Some(5), 5, true), Patch);

    for code in [404, 409, 412] {
        assert_eq!(
            fenced_pool_patch_error_action(Some(code), true),
            FencedPoolPatchErrorAction::Reread
        );
    }
    assert_eq!(
        fenced_pool_patch_error_action(Some(412), false),
        FencedPoolPatchErrorAction::PreconditionFailed
    );
    for (status, retry) in [
        (Some(404), false),
        (Some(409), false),
        (Some(500), true),
        (None, true),
    ] {
        assert_eq!(
            fenced_pool_patch_error_action(status, retry),
            FencedPoolPatchErrorAction::ProviderError
        );
    }
}

#[test]
fn retirement_identity_prioritizes_the_original_scope_and_uid() {
    use cma_sandbox_adapter::management_target_policy::{
        pool_retirement_identity, ExpectedPoolRetirement, ObservedPoolRetirement,
        PoolRetirementIdentity::{DefinitionMismatch, Foreign, Original, Replaced},
    };
    let expected = ExpectedPoolRetirement {
        namespace: "native",
        owner: "owner",
        uid: Some("pool-uid"),
        kind: "SandboxWarmPool",
        config_digest: "config",
    };
    let original = ObservedPoolRetirement {
        namespace: Some("native"),
        owner: Some("owner"),
        uid: Some("pool-uid"),
        kind: Some("SandboxWarmPool"),
        config_digest: Some("config"),
    };
    for (observed, result) in [
        (original, Original),
        (
            ObservedPoolRetirement {
                namespace: None,
                uid: None,
                ..original
            },
            Foreign,
        ),
        (
            ObservedPoolRetirement {
                owner: Some("another-owner"),
                uid: None,
                ..original
            },
            Foreign,
        ),
        (
            ObservedPoolRetirement {
                uid: Some("replacement"),
                kind: None,
                ..original
            },
            Replaced,
        ),
        (
            ObservedPoolRetirement {
                uid: None,
                ..original
            },
            Replaced,
        ),
        (
            ObservedPoolRetirement {
                kind: None,
                ..original
            },
            DefinitionMismatch,
        ),
        (
            ObservedPoolRetirement {
                config_digest: Some("different"),
                ..original
            },
            DefinitionMismatch,
        ),
    ] {
        assert_eq!(pool_retirement_identity(expected, observed), result);
    }
    assert_eq!(
        pool_retirement_identity(
            ExpectedPoolRetirement {
                uid: None,
                ..expected
            },
            ObservedPoolRetirement {
                uid: None,
                ..original
            },
        ),
        Original
    );
}

#[tokio::test]
async fn named_pool_delete_checks_preconditions_and_original_reply() {
    use cma_sandbox_adapter::{
        management_observation::delete_live_pool_definition,
        management_target_policy::NamedPoolDeleteError, retiring_pod::RetiringPodError,
    };
    let original = pool("bound-pool", "7", 0);
    let success = json!({"apiVersion":"v1", "kind":"Status", "status":"Success"});
    for (status, message) in [
        (200, "Success"),
        (404, "Gone"),
        (412, "PreconditionFailed"),
        (409, "Conflict"),
        (500, "ProviderFailure"),
    ] {
        let response = if status == 200 {
            success.clone()
        } else {
            failure(status, message)
        };
        let (api, requests) = provider(vec![(status, response)]);
        let result = delete_live_pool_definition(&api, "original", &original).await;
        match status {
            200 => assert!(matches!(result, Ok(true))),
            404 => assert!(matches!(result, Ok(false))),
            412 => assert!(matches!(
                result,
                Err(NamedPoolDeleteError::PreconditionFailed)
            )),
            _ => assert!(matches!(
                result,
                Err(NamedPoolDeleteError::Failure(RetiringPodError::Kubernetes(kube::Error::Api(error))))
                    if error.code == status && error.message == message
            )),
        }
        assert_eq!(
            *requests.lock().unwrap(),
            [(
                http::Method::DELETE,
                json!({"propagationPolicy":"Foreground",
                    "preconditions":{"uid":"bound-pool","resourceVersion":"7"}})
            )]
        );
    }
    let (api, requests) = provider(vec![]);
    let mut no_version = original;
    no_version.metadata.resource_version = None;
    assert!(matches!(
        delete_live_pool_definition(&api, "original", &no_version).await,
        Err(NamedPoolDeleteError::Failure(
            RetiringPodError::MissingResourceVersion
        ))
    ));
    no_version.metadata.deletion_timestamp =
        Some(serde_json::from_value(json!("2026-01-01T00:00:00Z")).unwrap());
    assert!(matches!(
        delete_live_pool_definition(&api, "original", &no_version).await,
        Ok(true)
    ));
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn fenced_reconcile_patch_checks_provider_reply_before_recording_written() {
    let original = pool("bound-pool", "7", 2);
    let desired = pool("desired", "0", 3);
    let updated = pool("bound-pool", "8", 3);
    let prior = PoolWriteDecision::Unchanged {
        pool_uid: Some("prior".into()),
    };
    let patch = json!({
        "metadata": {
            "uid": "bound-pool", "resourceVersion": "7", "annotations": {"cma/pool-op-fence": "91"}
        },
        "spec": {"replicas": 3}
    });
    for (code, response, cache_retry) in [
        (200, json!(&updated), false),
        (200, json!(pool("replacement", "8", 99)), false),
        (200, json!(pool("bound-pool", "8", 99)), false),
        (404, failure(404, "NotFound"), true),
        (409, failure(409, "Conflict"), true),
        (412, failure(412, "PreconditionFailed"), true),
        (404, failure(404, "NotFound"), false),
        (409, failure(409, "Conflict"), false),
        (412, failure(412, "PreconditionFailed"), false),
        (503, failure(503, "Unavailable"), true),
    ] {
        let written = code == 200 && response == json!(&updated);
        let (api, calls) = provider(vec![(code, response.clone())]);
        let mut trace = PoolReconcileTrace {
            pool: Some(prior.clone()),
            creates_unanswered: vec![ProviderWrite::PoolCreate],
            ..PoolReconcileTrace::default()
        };

        let result =
            reconcile_fenced_pool_patch(&api, &original, &desired, 91, 3, &mut trace, cache_retry)
                .await;
        match (code, cache_retry) {
            (200, _) if written => assert!(matches!(result, Ok(Some(row)) if row == updated)),
            (200, _) if response["metadata"]["uid"] == "replacement" => {
                assert!(matches!(result, Err(FencedPoolPatchError::Replaced)));
            }
            (200, _) => assert!(matches!(
                result,
                Err(FencedPoolPatchError::Verification(
                    PoolVerificationError::ConfigurationDrift
                ))
            )),
            (404 | 409 | 412, true) => assert!(matches!(result, Ok(None))),
            (412, false) => assert!(matches!(
                result,
                Err(FencedPoolPatchError::PreconditionFailed)
            )),
            _ => assert!(
                matches!(result, Err(FencedPoolPatchError::Provider(kube::Error::Api(status)))
                if status.code == code && status.message == response["message"].as_str().unwrap())
            ),
        }
        let expected = if written {
            PoolWriteDecision::Written {
                pool_uid: Some("bound-pool".into()),
            }
        } else {
            prior.clone()
        };
        assert_eq!(trace.pool, Some(expected));
        assert_eq!(trace.writes_attempted, [ProviderWrite::PoolPatch]);
        assert_eq!(trace.creates_unanswered, [ProviderWrite::PoolCreate]);
        assert_eq!(
            *calls.lock().unwrap(),
            [(http::Method::PATCH, patch.clone())]
        );
    }
}

#[test]
fn fenced_pool_observation_preserves_refusal_order_and_inputs() {
    use FencedPoolObservationError::{InvalidFence, InvalidTarget, Superseded};

    let valid = pool("bound-pool", "7", 2);
    let uid = Some("bound-pool".to_owned());
    for (deleting, raw_fence, replicas, result, decision) in [
        (
            true,
            Some("invalid"),
            json!(null),
            Err(Superseded),
            Some(PoolWriteDecision::RefusedDeleting {
                pool_uid: uid.clone(),
            }),
        ),
        (false, Some("invalid"), json!(null), Err(InvalidFence), None),
        (
            false,
            Some("92"),
            json!(null),
            Err(Superseded),
            Some(PoolWriteDecision::RefusedStaleFence {
                pool_uid: uid.clone(),
                held_fence: 91,
                observed_fence: 92,
            }),
        ),
        (false, Some("91"), json!("2"), Err(InvalidTarget), None),
        (
            false,
            None,
            json!(2),
            Ok(FencedPoolObservation {
                fence: None,
                replicas: 2,
            }),
            None,
        ),
        (
            false,
            Some("90"),
            json!(3),
            Ok(FencedPoolObservation {
                fence: Some(90),
                replicas: 3,
            }),
            None,
        ),
        (
            false,
            Some("91"),
            json!(4),
            Ok(FencedPoolObservation {
                fence: Some(91),
                replicas: 4,
            }),
            None,
        ),
    ] {
        let mut actual = valid.clone();
        actual.data["spec"]["replicas"] = replicas;
        if let Some(raw) = raw_fence {
            actual
                .annotations_mut()
                .insert(POOL_OP_FENCE_ANNOTATION.into(), raw.into());
        }
        if deleting {
            actual.metadata.deletion_timestamp =
                Some(serde_json::from_value(json!("2026-01-01T00:00:00Z")).unwrap());
        }
        let mut trace = PoolReconcileTrace::default();
        assert_eq!(observe_fenced_pool_target(&actual, 91, &mut trace), result);
        assert_eq!(trace.pool, decision);
        assert!(trace.writes_attempted.is_empty());
        assert!(trace.creates_unanswered.is_empty());
    }
}

#[tokio::test]
async fn fenced_pool_reconcile_requalifies_the_named_reread() {
    let mut cached = pool("cached", "7", 3);
    cached
        .annotations_mut()
        .insert(POOL_OP_FENCE_ANNOTATION.into(), "90".into());
    let live = pool("bound-live", "8", 2);
    let updated = pool("bound-live", "9", 3);
    let desired = pool("desired", "0", 3);
    let rendered = std::cell::RefCell::new(Vec::new());
    let render = |replicas| {
        rendered.borrow_mut().push(replicas);
        Ok::<_, &'static str>(pool("baseline", "0", replicas))
    };

    let (api, calls) = provider(vec![(200, json!(&live)), (200, json!(&updated))]);
    let mut trace = PoolReconcileTrace::default();
    let result = reconcile_existing_fenced_pool(
        &api,
        cached.clone(),
        &desired,
        91,
        3,
        &mut trace,
        true,
        render,
    )
    .await
    .unwrap();
    assert_eq!(result, updated);
    assert_eq!(*rendered.borrow(), [3, 2]);
    assert_eq!(trace.writes_attempted, [ProviderWrite::PoolPatch]);
    assert_eq!(
        trace.pool,
        Some(PoolWriteDecision::Written {
            pool_uid: Some("bound-live".into())
        })
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [
            (http::Method::GET, serde_json::Value::Null),
            (
                http::Method::PATCH,
                json!({
                    "metadata": {
                        "uid": "bound-live", "resourceVersion": "8",
                        "annotations": {"cma/pool-op-fence": "91"}
                    },
                    "spec": {"replicas": 3}
                })
            ),
        ]
    );

    let mut live_equal = pool("bound-live", "8", 3);
    live_equal
        .annotations_mut()
        .insert(POOL_OP_FENCE_ANNOTATION.into(), "90".into());
    let (api, calls) = provider(vec![(200, json!(&live_equal))]);
    let mut trace = PoolReconcileTrace::default();
    let result = reconcile_existing_fenced_pool(
        &api,
        cached.clone(),
        &desired,
        91,
        3,
        &mut trace,
        true,
        render,
    )
    .await
    .unwrap();
    assert_eq!(result, live_equal);
    assert!(trace.writes_attempted.is_empty());
    assert_eq!(
        trace.pool,
        Some(PoolWriteDecision::Unchanged {
            pool_uid: Some("bound-live".into())
        })
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [(http::Method::GET, serde_json::Value::Null)]
    );

    let (api, calls) = provider(vec![(404, failure(404, "NotFound"))]);
    let mut trace = PoolReconcileTrace::default();
    let missing = reconcile_existing_fenced_pool(
        &api,
        cached.clone(),
        &desired,
        91,
        3,
        &mut trace,
        true,
        render,
    )
    .await;
    assert!(matches!(missing, Err(FencedPoolReconcileError::Missing)));
    assert!(trace.writes_attempted.is_empty());
    assert_eq!(
        *calls.lock().unwrap(),
        [(http::Method::GET, serde_json::Value::Null)]
    );

    let (api, calls) = provider(vec![]);
    let mut trace = PoolReconcileTrace::default();
    let invalid_baseline =
        reconcile_existing_fenced_pool(&api, cached, &desired, 91, 3, &mut trace, true, |_| {
            Err("original render refusal")
        })
        .await;
    assert!(matches!(
        invalid_baseline,
        Err(FencedPoolReconcileError::Render("original render refusal"))
    ));
    assert!(trace.writes_attempted.is_empty());
    assert!(calls.lock().unwrap().is_empty());
}
