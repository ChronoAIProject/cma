use cma_sandbox_adapter::{
    management_observation::observe_reconcile_pool_definition,
    management_target_policy::pool_reconcile_fence_valid,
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
