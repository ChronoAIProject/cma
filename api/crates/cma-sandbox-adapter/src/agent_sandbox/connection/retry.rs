#[cfg(test)]
use http::Method;
use http::{Request, Response};
use kube::client::{retry::RetryPolicy, Body};
use tower::{
    retry::{Policy, RetryLayer},
    BoxError,
};

use crate::retry::native_pool_write_uri;
#[cfg(test)]
use crate::{native_pool_write, NATIVE_POOL_API_VERSION as API_VERSION};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_spec.rs");

/// The configured Kubernetes clients never replay a request with this marker.
#[derive(Clone)]
pub struct SingleCreateDispatch;

#[derive(Clone)]
pub struct NativeRetry(RetryPolicy);

// formal: no decision — Construct the Tower layer around Kubernetes' configured server retry policy.
pub fn layer() -> RetryLayer<NativeRetry> {
    RetryLayer::new(NativeRetry(RetryPolicy::server_retry()))
}

impl<R> Policy<Request<Body>, Response<R>, BoxError> for NativeRetry {
    type Future = tokio::time::Sleep;

    // formal: no decision — Forward the unchanged request and result to kube's backoff policy.
    fn retry(
        &mut self,
        request: &mut Request<Body>,
        result: &mut Result<Response<R>, BoxError>,
    ) -> Option<Self::Future> {
        self.0.retry(request, result)
    }

    // formal: core — Read the request extension, method and URI and apply the proved retry-clone rule. | agent_sandbox::connection::retry::permits_retry_clone
    fn clone_request(&mut self, request: &Request<Body>) -> Option<Request<Body>> {
        // A resend can hide an earlier applied write behind a final 409.
        // Single-dispatch Creates (numbered allocations and the guarded
        // NetworkPolicy) and native pool writes are sent once, so their
        // caller reconciles the original response, or its absence.
        if !permits_retry_clone(
            request.extensions().get::<SingleCreateDispatch>().is_some(),
            request.method().as_str(),
            request.uri().path(),
        ) {
            return None;
        }
        <RetryPolicy as Policy<Request<Body>, Response<R>, BoxError>>::clone_request(
            &mut self.0,
            request,
        )
    }
}

/// Native writes and explicitly single-dispatch requests bypass retry cloning.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    native_retry_clone_rule(marked, method, path, result),
))]
pub fn permits_retry_clone(marked: bool, method: &str, path: &str) -> bool {
    !marked && !native_pool_write_uri(method, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_create_request_cannot_be_retried_by_the_client() {
        let mut request = Request::post("/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes")
            .body(Body::from(b"{}".to_vec()))
            .unwrap();
        let mut policy = NativeRetry(RetryPolicy::server_retry());
        assert!(
            <NativeRetry as Policy<Request<Body>, Response<()>, BoxError>>::clone_request(
                &mut policy,
                &request,
            )
            .is_some()
        );
        request.extensions_mut().insert(SingleCreateDispatch);
        assert!(
            <NativeRetry as Policy<Request<Body>, Response<()>, BoxError>>::clone_request(
                &mut policy,
                &request,
            )
            .is_none()
        );
    }

    #[test]
    fn pool_api_version_alias_preserves_the_exact_const() {
        const VERSION: &str = API_VERSION;
        assert_eq!(VERSION, "extensions.agents.x-k8s.io/v1beta1");
    }

    #[test]
    fn scopes_single_dispatch_to_native_pool_mutations() {
        for resource in ["sandboxclaims", "sandboxwarmpools", "sandboxtemplates"] {
            for suffix in ["", "/fixture", "/fixture/status"] {
                let path = format!("/apis/{API_VERSION}/namespaces/test/{resource}{suffix}");
                for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
                    let request = Request::builder()
                        .method(method)
                        .uri(&path)
                        .body(Body::empty())
                        .unwrap();
                    assert!(native_pool_write(&request));
                }
                let read = Request::get(&path).body(Body::empty()).unwrap();
                assert!(!native_pool_write(&read));
            }
        }
        for path in [
            "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/fixture",
            "/apis/other.example/v1beta1/namespaces/test/sandboxclaims/fixture",
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/sandboxclaims/unrelated/fixture",
        ] {
            let request = Request::patch(path).body(Body::empty()).unwrap();
            assert!(!native_pool_write(&request));
        }
    }

    #[test]
    fn retry_policy_refuses_unmarked_pool_writes_and_keeps_other_clone_candidates() {
        let pool = "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims/fixture";
        let other = "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/fixture";
        for (method, path, expected) in [
            (Method::PATCH, pool, false),
            (Method::GET, pool, true),
            (Method::PATCH, other, true),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::from(b"{}".to_vec()))
                .unwrap();
            let mut policy = NativeRetry(RetryPolicy::server_retry());
            let clone =
                <NativeRetry as Policy<Request<Body>, Response<()>, BoxError>>::clone_request(
                    &mut policy,
                    &request,
                );
            assert_eq!(clone.is_some(), expected, "{} {path}", request.method());
        }
    }
}
