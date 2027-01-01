use cma_sandbox_adapter::{
    management_observation::{observe_reconcile_pool_definition, reconcile_create_pool_definition},
    management_target_policy::{pool_reconcile_fence_valid, PoolReconcileCreate},
    v2_trace::{PoolReconcileTrace, ProviderWrite},
};
use http::Method;
use serde_json::{json, Value};

use super::{failure, pool, provider};

#[test]
fn pool_reconcile_fence_has_a_byte_limit_and_a_positive_fence() {
    assert!(!pool_reconcile_fence_valid(0, 1));
    assert!(pool_reconcile_fence_valid(1, 1));
    assert!(pool_reconcile_fence_valid(128, 1));
    assert!(!pool_reconcile_fence_valid(129, 1));
    assert!(!pool_reconcile_fence_valid(1, 0));
}

#[tokio::test]
async fn named_definition_observation_preserves_the_synchronized_absence() {
    let original = pool("bound", "12", 1);
    let (api, calls) = provider(vec![]);
    for cached in [None, Some(original.clone())] {
        assert_eq!(
            observe_reconcile_pool_definition(&api, "original", Some(cached.clone()))
                .await
                .unwrap(),
            (cached, true)
        );
    }
    assert!(calls.lock().unwrap().is_empty());
    let (api, calls) = provider(vec![
        (200, json!(&original)),
        (404, failure(404, "NotFound")),
    ]);
    assert_eq!(
        observe_reconcile_pool_definition(&api, "original", None)
            .await
            .unwrap(),
        (Some(original), false)
    );
    assert_eq!(
        observe_reconcile_pool_definition(&api, "original", None)
            .await
            .unwrap(),
        (None, false)
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [(Method::GET, Value::Null), (Method::GET, Value::Null)]
    );
}

#[tokio::test]
async fn reconcile_create_retains_reply_kind_error_order_and_unanswered_write() {
    let desired = pool("desired", "1", 1);
    let actual = pool("delivered", "7", 1);

    for (resource, write) in [
        ("SandboxTemplate", ProviderWrite::TemplateCreate),
        ("SandboxWarmPool", ProviderWrite::PoolCreate),
    ] {
        let mut desired = desired.clone();
        desired.types.as_mut().unwrap().kind = resource.to_owned();
        let mut actual = actual.clone();
        actual.types.as_mut().unwrap().kind = resource.to_owned();
        let payload = json!(&desired);
        let (api, calls) = super::named_provider(resource, "original", vec![(201, json!(&actual))]);
        let mut trace = PoolReconcileTrace::default();
        let result = reconcile_create_pool_definition(&api, &desired, &mut trace, write).await;
        assert!(matches!(result, Ok(PoolReconcileCreate::Acknowledged(row)) if row == actual));
        assert_eq!(*calls.lock().unwrap(), [(Method::POST, payload.clone())]);
        assert_eq!(trace.writes_attempted, [write]);
        assert!(trace.creates_unanswered.is_empty());
        assert!(trace.pool.is_none());

        let (api, calls) = super::named_provider(
            resource,
            "original",
            vec![(504, failure(504, "Timeout")), (200, json!(&actual))],
        );
        let mut trace = PoolReconcileTrace::default();
        let result = reconcile_create_pool_definition(&api, &desired, &mut trace, write).await;
        assert!(matches!(result, Ok(PoolReconcileCreate::Recovered(row)) if row == actual));
        assert_eq!(
            *calls.lock().unwrap(),
            [(Method::POST, payload), (Method::GET, Value::Null)]
        );
        assert_eq!(trace.writes_attempted, [write]);
        assert_eq!(trace.creates_unanswered, [write]);
        assert!(trace.pool.is_none());
    }

    let payload = json!(&desired);
    for (post, read, expected, unanswered) in [
        ((504, "Timeout"), (404, "NotFound"), (504, "Timeout"), true),
        (
            (504, "Timeout"),
            (404, "unavailable"),
            (404, "unavailable"),
            true,
        ),
        (
            (504, "Timeout"),
            (429, "Throttled"),
            (429, "Throttled"),
            true,
        ),
        (
            (409, "Conflict"),
            (404, "NotFound"),
            (409, "Conflict"),
            false,
        ),
    ] {
        let (api, calls) = provider(vec![
            (post.0, failure(post.0, post.1)),
            (read.0, failure(read.0, read.1)),
        ]);
        let mut trace = PoolReconcileTrace::default();
        let write = ProviderWrite::PoolCreate;
        let result = reconcile_create_pool_definition(&api, &desired, &mut trace, write).await;
        assert!(matches!(result, Err(kube::Error::Api(status))
            if status.code == expected.0 && status.reason == expected.1 && status.message == expected.1));
        assert_eq!(
            *calls.lock().unwrap(),
            [(Method::POST, payload.clone()), (Method::GET, Value::Null)]
        );
        assert_eq!(trace.writes_attempted, [write]);
        let pending = if unanswered { vec![write] } else { vec![] };
        assert_eq!(trace.creates_unanswered, pending);
        assert!(trace.pool.is_none());
    }
}
