//! Count every attempted Kubernetes request at the client dispatch boundary.
//!
//! `cma_kube_requests_total{verb,resource,scope}` counts one attempt when the
//! request enters the transport, whatever its response, and again for each
//! retry. `verb` is the logical Kubernetes verb, so a collection LIST and a
//! WATCH stay distinct from a named GET. `resource` is the canonical plural,
//! with any subresource after a slash. `scope` is `namespace` or `cluster`.
use std::task::{Context, Poll};

use http::{Method, Request, Uri};
use tower::{Layer, Service};

use crate::kube_request_fields::{
    kube_request_verb, kube_resource_fields, kube_resource_label_valid, kube_watch_pair,
};

/// Count each attempt and preserve the single-send contract for marked Creates.
pub use crate::agent_sandbox::connection::standard_client as client;

pub const KUBE_REQUESTS: &str = "cma_kube_requests_total";

/// Resources the Agent Manager reads, watches or deletes, initialized at zero.
const CENSUS_RESOURCES: [&str; 7] = [
    "sandboxes",
    "sandboxclaims",
    "sandboxwarmpools",
    "sandboxtemplates",
    "networkpolicies",
    "pods",
    "persistentvolumeclaims",
];
const CENSUS_VERBS: [&str; 4] = ["list", "watch", "get", "delete"];
const SCOPES: [&str; 2] = ["namespace", "cluster"];

/// Register the monitored request series at zero before the first scrape.
// formal: blocked — Register the fixed resource, verb and scope census with zero counters. | metrics | The recorder macro performs registration and the counter update. | kube_census_keeps_raw_resource_and_verb_rules
pub fn initialize() {
    for resource in CENSUS_RESOURCES {
        for verb in CENSUS_VERBS {
            for scope in SCOPES {
                metrics::counter!(
                    KUBE_REQUESTS,
                    "verb" => verb,
                    "resource" => resource,
                    "scope" => scope
                )
                .increment(0);
            }
        }
    }
}

/// Count each request that reaches the wrapped transport.
#[derive(Clone, Copy, Debug, Default)]
pub struct KubeRequestLayer;

impl<S> Layer<S> for KubeRequestLayer {
    type Service = KubeRequestCounter<S>;

    // formal: no decision — Store the supplied transport in the counter wrapper.
    fn layer(&self, inner: S) -> Self::Service {
        KubeRequestCounter { inner }
    }
}

#[derive(Clone, Debug)]
pub struct KubeRequestCounter<S> {
    inner: S,
}

impl<S, B> Service<Request<B>> for KubeRequestCounter<S>
where
    S: Service<Request<B>>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    // formal: blocked — Forward the transport's readiness result. | tower::Service | The generic service owns readiness and the opaque error value. | kube_census_keeps_raw_resource_and_verb_rules
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    // formal: core — Count the request under its logical verb before dispatch. | metrics and tower | The metrics recorder and transport each perform an external effect. | kube_request_fields::kube_request_verb
    fn call(&mut self, request: Request<B>) -> Self::Future {
        let (verb, resource, scope) = classify(request.method(), request.uri());
        metrics::counter!(
            KUBE_REQUESTS,
            "verb" => verb,
            "resource" => resource,
            "scope" => scope
        )
        .increment(1);
        self.inner.call(request)
    }
}

/// Classify one request as `(verb, resource, scope)`. Paths outside a
/// resource collection (discovery, version) count as `get` of `discovery`.
// formal: core — Classify the logical verb using the raw route and watch field. | http | Uri exposes the route and query; the raw watch-value check delegates to kube_watch_pair. | kube_request_fields::kube_request_verb
pub(crate) fn classify(method: &Method, uri: &Uri) -> (&'static str, String, &'static str) {
    let Some((scope, resource, named)) = resource_path(uri.path()) else {
        return ("get", "discovery".to_owned(), "cluster");
    };
    let watch = uri
        .query()
        .is_some_and(|query| query.split('&').any(kube_watch_pair));
    let verb = kube_request_verb(method.as_str(), named, watch);
    (verb, resource, scope)
}

/// `(scope, resource[/subresource], named)` of a core or group API path,
/// found after any proxy prefix in front of `/api` or `/apis`.
// formal: core — Preserve the selected resource and scope and apply the label alphabet. | string projection | Split supplies the raw path components and formatting joins resource and subresource. | kube_request_fields::kube_resource_fields
fn resource_path(path: &str) -> Option<(&'static str, String, bool)> {
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let (scope, resource, subresource, named) = kube_resource_fields(&segments)?;
    let label = match subresource {
        Some(subresource) => format!("{resource}/{subresource}"),
        None => resource.to_owned(),
    };
    let bounded = kube_resource_label_valid(label.as_bytes());
    Some((
        scope,
        if bounded { label } else { "other".to_owned() },
        named,
    ))
}

#[cfg(test)]
#[path = "kube_requests_tests.rs"]
mod tests;
