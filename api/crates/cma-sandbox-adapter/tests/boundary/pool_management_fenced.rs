use cma_sandbox_adapter::{
    management_target::patch_fenced_pool_target,
    management_target_policy::{
        fenced_pool_patch_error_action, fenced_pool_target_action, FencedPoolPatchErrorAction,
        FencedPoolTargetAction,
    },
};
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
