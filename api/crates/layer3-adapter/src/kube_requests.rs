//! Count every attempted Kubernetes request at the client dispatch boundary.
//!
//! `cma_kube_requests_total{verb,resource,scope}` counts one attempt when the
//! request enters the transport, whatever its response, and again for each
//! retry. `verb` is the logical Kubernetes verb, so a collection LIST and a
//! WATCH stay distinct from a named GET. `resource` is the canonical plural,
//! with any subresource after a slash. `scope` is `namespace` or `cluster`.
use std::task::{Context, Poll};

use http::{Method, Request, Uri};
use kube::client::{retry::RetryPolicy, ClientBuilder};
use tower::{buffer::BufferLayer, retry::RetryLayer, Layer, Service};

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

/// Build a client whose every attempt, including each retry, is counted.
/// Retries keep the client's default server-retry policy.
pub fn client(mut config: kube::Config) -> kube::Result<kube::Client> {
    let retry = std::mem::take(&mut config.default_retry);
    let builder = ClientBuilder::try_from(config)?.with_layer(&KubeRequestLayer);
    if retry {
        // The default stack erases its service type; the buffer lets the
        // retry layer share that transport across attempts.
        Ok(builder
            .with_layer(&BufferLayer::new(1024))
            .with_layer(&RetryLayer::new(RetryPolicy::server_retry()))
            .build())
    } else {
        Ok(builder.build())
    }
}

/// Count each request that reaches the wrapped transport.
#[derive(Clone, Copy, Debug, Default)]
pub struct KubeRequestLayer;

impl<S> Layer<S> for KubeRequestLayer {
    type Service = KubeRequestCounter<S>;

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

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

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
pub(crate) fn classify(method: &Method, uri: &Uri) -> (&'static str, String, &'static str) {
    let Some((scope, resource, named)) = resource_path(uri.path()) else {
        return ("get", "discovery".to_owned(), "cluster");
    };
    let watch = uri.query().is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair == "watch=true" || pair == "watch=1")
    });
    let verb = match *method {
        Method::GET | Method::HEAD if watch => "watch",
        Method::GET | Method::HEAD if named => "get",
        Method::GET | Method::HEAD => "list",
        Method::POST => "create",
        Method::PUT => "update",
        Method::PATCH => "patch",
        Method::DELETE if named => "delete",
        Method::DELETE => "deletecollection",
        _ => "other",
    };
    (verb, resource, scope)
}

/// `(scope, resource[/subresource], named)` of a core or group API path,
/// found after any proxy prefix in front of `/api` or `/apis`.
fn resource_path(path: &str) -> Option<(&'static str, String, bool)> {
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let start = segments
        .iter()
        .position(|part| *part == "api" || *part == "apis")?;
    let skip = if segments[start] == "api" { 2 } else { 3 };
    let rest = segments.get(start + skip..)?;
    let (scope, resource, tail) = match rest {
        [] => return None,
        ["namespaces", _, resource, tail @ ..] => ("namespace", *resource, tail),
        [resource, tail @ ..] => ("cluster", *resource, tail),
    };
    let label = match tail.get(1) {
        Some(subresource) => format!("{resource}/{subresource}"),
        None => resource.to_owned(),
    };
    let bounded = label
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"./-".contains(&byte));
    Some((
        scope,
        if bounded { label } else { "other".to_owned() },
        !tail.is_empty(),
    ))
}

#[cfg(test)]
#[path = "kube_requests_tests.rs"]
mod tests;
