use cma_sandbox_adapter::{
    home_export_job_shape::HomeClaimMode,
    home_volume_store_policy::{
        home_allocation_observation, home_scope_decision, home_template_qualified,
        HomeAllocationObservation, HomeScopeDecision,
    },
};

#[test]
fn direct_scope_requires_legacy_authority() {
    for recorded in [None, Some("current")] {
        assert!(matches!(
            home_scope_decision(HomeClaimMode::LegacySnapshot, recorded, "current"),
            HomeScopeDecision::Direct
        ));
    }
    assert!(matches!(
        home_scope_decision(HomeClaimMode::LegacySnapshot, Some("foreign"), "current"),
        HomeScopeDecision::Foreign
    ));
    for mode in [
        HomeClaimMode::NativeVctEmpty,
        HomeClaimMode::NativeVctFullHome,
    ] {
        assert!(matches!(
            home_scope_decision(mode, Some("foreign"), "current"),
            HomeScopeDecision::Native
        ));
    }
}

#[test]
fn template_requires_every_observed_field() {
    let expected = "original";
    assert!(home_template_qualified(
        expected,
        Some(expected),
        false,
        Some("1"),
        Some(true)
    ));
    for (uid, deleting, marker, ready) in [
        (None, false, Some("1"), Some(true)),
        (Some("replacement"), false, Some("1"), Some(true)),
        (Some(expected), true, Some("1"), Some(true)),
        (Some(expected), false, None, Some(true)),
        (Some(expected), false, Some("2"), Some(true)),
        (Some(expected), false, Some("1"), None),
        (Some(expected), false, Some("1"), Some(false)),
    ] {
        assert!(!home_template_qualified(
            expected, uid, deleting, marker, ready
        ));
    }
}

#[test]
fn ordinary_and_adopted_conflict_without_selection() {
    assert!(matches!(
        home_allocation_observation(None::<String>, None),
        HomeAllocationObservation::Absent
    ));
    assert!(
        matches!(home_allocation_observation(Some(String::from("ordinary")), None), HomeAllocationObservation::Present(row) if row == "ordinary")
    );
    assert!(
        matches!(home_allocation_observation(None, Some(String::from("adopted"))), HomeAllocationObservation::Present(row) if row == "adopted")
    );
    assert!(matches!(
        home_allocation_observation(
            Some(String::from("ordinary")),
            Some(String::from("adopted"))
        ),
        HomeAllocationObservation::Conflicting
    ));
}

#[test]
fn release_requires_the_observed_version_even_before_reread() {
    use cma_sandbox_adapter::home_volume_store_policy::{home_claim_release, HomeClaimRelease};
    for deleting in [false, true] {
        assert!(matches!(
            home_claim_release(None, deleting),
            HomeClaimRelease::MissingVersion
        ));
        assert!(matches!(
            home_claim_release(Some(""), deleting),
            HomeClaimRelease::MissingVersion
        ));
    }
    assert!(matches!(
        home_claim_release(Some("81"), true),
        HomeClaimRelease::Observe
    ));
    assert!(matches!(
        home_claim_release(Some("81"), false),
        HomeClaimRelease::Delete { version: "81" }
    ));
}

#[test]
fn provider_status_preserves_rejection_codes() {
    use cma_sandbox_adapter::home_volume_store_policy::home_provider_rejection_status;
    for status in [400, 401, 403, 422] {
        assert_eq!(home_provider_rejection_status(Some(status)), Some(status));
    }
    for status in [None, Some(404), Some(405), Some(409), Some(429), Some(500)] {
        assert_eq!(home_provider_rejection_status(status), None);
    }
}

#[tokio::test]
async fn read_claim_preserves_the_namespaced_provider_result() {
    use cma_runtime_wire::home_volume::HomeVolumeScope;
    use cma_sandbox_adapter::home_volumes::PersistentHomeProvider;
    use kube::{client::Body, Client};
    use serde_json::json;
    use std::convert::Infallible;
    use tower::service_fn;

    for (status, reason) in [(200, ""), (404, "NotFound"), (403, "Forbidden")] {
        let service = service_fn(move |request: http::Request<Body>| async move {
            assert_eq!(request.method(), http::Method::GET);
            assert_eq!(
                request.uri().path(),
                "/api/v1/namespaces/fixture/persistentvolumeclaims/home"
            );
            let body = if status == 200 {
                json!({"apiVersion": "v1", "kind": "PersistentVolumeClaim",
                    "metadata": {"name": "home", "uid": "original", "resourceVersion": "07"}})
            } else {
                json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
                    "code": status, "reason": reason, "message": "fixture"})
            };
            Ok::<_, Infallible>(
                http::Response::builder()
                    .status(status)
                    .body(Body::from(body.to_string().into_bytes()))
                    .unwrap(),
            )
        });
        let client = Client::new(service, "fixture");
        let scope = HomeVolumeScope::from_authority("test", &["fixture"]).unwrap();
        let provider =
            PersistentHomeProvider::new(client, "fixture".into(), "controller".into(), scope);
        match provider.read_claim("home").await {
            Ok(Some(claim)) => {
                assert_eq!(status, 200);
                assert_eq!(claim.metadata.uid.as_deref(), Some("original"));
                assert_eq!(claim.metadata.resource_version.as_deref(), Some("07"));
            }
            Ok(None) => assert_eq!(status, 404),
            Err(kube::Error::Api(observed)) => {
                assert_eq!(status, 403);
                assert_eq!(observed.code, 403);
                assert_eq!(observed.reason, "Forbidden");
            }
            Err(error) => panic!("unexpected provider response: {error:?}"),
        }
    }
}
