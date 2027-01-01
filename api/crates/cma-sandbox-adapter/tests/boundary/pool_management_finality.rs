use cma_sandbox_adapter::{
    management_observation::confirm_pool_removal, management_target_policy::PoolRemovalStatus,
};
use http::Method;
use serde_json::{json, Value};

use super::{failure, named_provider, pool, provider};

#[tokio::test]
async fn retirement_readback_requires_both_names_and_pool_first_results() {
    let absent = (404, failure(404, "NotFound"));
    let pool_error = (417, failure(417, "pool-error"));
    let template_error = (503, failure(503, "template-error"));
    let pool_present = (200, json!(pool("bound-pool", "7", 0)));
    let template_present = (
        200,
        json!({
            "apiVersion": "agents.x-k8s.io/v1alpha1",
            "kind": "SandboxTemplate",
            "metadata": {"name":"original-template","uid":"bound-template"}
        }),
    );
    for (left, right, expected) in [
        (pool_error, template_error.clone(), Err((417, "pool-error"))),
        (
            pool_present,
            template_error.clone(),
            Ok(PoolRemovalStatus::PendingPoolDeletion),
        ),
        (absent.clone(), template_error, Err((503, "template-error"))),
        (
            absent.clone(),
            template_present,
            Ok(PoolRemovalStatus::PendingTemplateDeletion),
        ),
        (absent.clone(), absent, Ok(PoolRemovalStatus::Removed)),
    ] {
        let (pools, pool_requests) = provider(vec![left]);
        let (templates, template_requests) =
            named_provider("SandboxTemplate", "original-template", vec![right]);
        let result = confirm_pool_removal(&pools, &templates, "original", "original-template")
            .await
            .map_err(|error| {
                let kube::Error::Api(status) = error else {
                    panic!("unexpected provider error {error}");
                };
                (status.code, status.message)
            });
        assert_eq!(
            result,
            expected.map_err(|(code, message)| (code, message.to_owned()))
        );
        assert_eq!(*pool_requests.lock().unwrap(), [(Method::GET, Value::Null)]);
        assert_eq!(
            *template_requests.lock().unwrap(),
            [(Method::GET, Value::Null)]
        );
    }
}
