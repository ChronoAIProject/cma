use cma_sandbox_adapter::{
    management_observation::read_live_pool_pair, management_target_policy::bound_zero_status,
};

use super::{failure, named_provider, pool};
use kube::{api::DynamicObject, Error};
use serde_json::{json, Value};

#[tokio::test]
async fn bound_zero_reads_keep_the_original_objects_and_provider_error() {
    let pool = pool("bound-pool", "7", 0);
    let template = json!({
        "apiVersion": "agents.x-k8s.io/v1alpha1",
        "kind": "SandboxTemplate",
        "metadata": {"name": "original-template", "uid": "bound-template"}
    });
    let missing = (404, failure(404, "NotFound"));
    let deleted = |mut object: Value| {
        object["metadata"]["deletionTimestamp"] = json!("2026-01-01T00:00:00Z");
        (200, object)
    };
    for (pool_reply, template_reply, present) in [
        ((200, json!(&pool)), (200, template.clone()), true),
        (missing.clone(), (200, template.clone()), false),
        ((200, json!(&pool)), missing.clone(), false),
        (deleted(json!(&pool)), (200, template.clone()), false),
        ((200, json!(&pool)), deleted(template.clone()), false),
    ] {
        let (pools, pool_calls) = named_provider("SandboxWarmPool", "original", vec![pool_reply]);
        let (templates, template_calls) =
            named_provider("SandboxTemplate", "original-template", vec![template_reply]);
        let pair = read_live_pool_pair(&pools, &templates, "original", "original-template")
            .await
            .unwrap();
        assert_eq!(pair.is_some(), present);
        if let Some((actual_pool, actual_template)) = pair {
            assert_eq!(actual_pool, pool);
            assert_eq!(
                actual_template,
                serde_json::from_value::<DynamicObject>(template.clone()).unwrap()
            );
        }
        assert_eq!(
            *pool_calls.lock().unwrap(),
            [(http::Method::GET, Value::Null)]
        );
        assert_eq!(
            *template_calls.lock().unwrap(),
            [(http::Method::GET, Value::Null)]
        );
    }
    let (pools, _) = named_provider(
        "SandboxWarmPool",
        "original",
        vec![(403, failure(403, "Forbidden"))],
    );
    let (templates, _) = named_provider("SandboxTemplate", "original-template", vec![missing]);
    assert!(matches!(
        read_live_pool_pair(&pools, &templates, "original", "original-template").await,
        Err(Error::Api(status)) if status.code == 403 && status.message == "Forbidden"
    ));
}

#[test]
fn bound_zero_checks_the_current_binding_and_replica_counts() {
    assert!(bound_zero_status(true, true, 0, 0));
    assert!(!bound_zero_status(false, true, 0, 0));
    assert!(!bound_zero_status(true, false, 0, 0));
    assert!(!bound_zero_status(true, true, 1, 0));
    assert!(!bound_zero_status(true, true, 0, 1));
}
