use http::{Method, Request, Response};
use kube::client::{retry::RetryPolicy, Body};
use tower::{
    retry::{Policy, RetryLayer},
    BoxError,
};

use super::super::{allocation_dispatch::SingleCreateDispatch, pool::API_VERSION};

#[derive(Clone)]
pub(super) struct NativeRetry(RetryPolicy);

pub(super) fn layer() -> RetryLayer<NativeRetry> {
    RetryLayer::new(NativeRetry(RetryPolicy::server_retry()))
}

impl<R> Policy<Request<Body>, Response<R>, BoxError> for NativeRetry {
    type Future = tokio::time::Sleep;

    fn retry(
        &mut self,
        request: &mut Request<Body>,
        result: &mut Result<Response<R>, BoxError>,
    ) -> Option<Self::Future> {
        self.0.retry(request, result)
    }

    fn clone_request(&mut self, request: &Request<Body>) -> Option<Request<Body>> {
        // A resend can hide an earlier applied write behind a final 409.
        // Single-dispatch Creates (numbered allocations and the guarded
        // NetworkPolicy) and native pool writes are sent once, so their
        // caller reconciles the original response, or its absence.
        if request.extensions().get::<SingleCreateDispatch>().is_some()
            || native_pool_write(request)
        {
            return None;
        }
        <RetryPolicy as Policy<Request<Body>, Response<R>, BoxError>>::clone_request(
            &mut self.0,
            request,
        )
    }
}

fn native_pool_write(request: &Request<Body>) -> bool {
    matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) && matches!(
        request
            .uri()
            .path()
            .strip_prefix("/apis/")
            .and_then(|path| path.strip_prefix(API_VERSION))
            .and_then(|path| path.strip_prefix("/namespaces/"))
            .and_then(|path| path.split('/').nth(1)),
        Some("sandboxclaims" | "sandboxwarmpools" | "sandboxtemplates")
    )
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
