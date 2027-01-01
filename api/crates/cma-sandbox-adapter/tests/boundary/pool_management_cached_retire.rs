use cma_sandbox_adapter::{
    management_observation::delete_cached_pool_definition,
    management_target_policy::{cached_pool_retirement, CachedPoolDelete, CachedPoolRetirement},
};
use http::Method;
use serde_json::json;

use super::{failure, provider};

#[test]
fn cached_retirement_requires_the_original_uid_before_writing() {
    for (wanted, found, deleting) in [
        (Some("original"), Some("replacement"), false),
        (Some("original"), Some("replacement"), true),
        (Some("original"), None, true),
        (None, Some(""), false),
        (None, None, false),
    ] {
        assert!(matches!(
            cached_pool_retirement(wanted, found, deleting),
            CachedPoolRetirement::ReadLive
        ));
    }
    assert!(matches!(
        cached_pool_retirement(None, None, true),
        CachedPoolRetirement::Pending
    ));
    assert!(matches!(
        cached_pool_retirement(Some("original"), Some("original"), false),
        CachedPoolRetirement::Delete("original")
    ));
}

#[tokio::test]
async fn cached_delete_uses_only_the_original_uid_and_preserves_provider_replies() {
    let acknowledged = json!({"apiVersion":"v1","kind":"Status","status":"Success"});
    for (status, response, expected) in [
        (200, acknowledged, Some(CachedPoolDelete::Pending)),
        (404, failure(404, "Gone"), Some(CachedPoolDelete::Absent)),
        (
            409,
            failure(409, "Conflict"),
            Some(CachedPoolDelete::ReadLive),
        ),
        (
            412,
            failure(412, "PreconditionFailed"),
            Some(CachedPoolDelete::ReadLive),
        ),
        (503, failure(503, "ProviderFailure"), None),
    ] {
        let (api, requests) = provider(vec![(status, response)]);
        let result = delete_cached_pool_definition(&api, "original", "bound-pool").await;
        match expected {
            Some(expected) => assert_eq!(result.unwrap(), expected),
            None => assert!(matches!(
                result,
                Err(kube::Error::Api(error)) if error.code == 503 && error.message == "ProviderFailure"
            )),
        }
        assert_eq!(
            *requests.lock().unwrap(),
            [(
                Method::DELETE,
                json!({"propagationPolicy":"Foreground","preconditions":{"uid":"bound-pool"}}),
            )]
        );
    }
}
