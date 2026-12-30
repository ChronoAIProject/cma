use std::{error::Error as _, fmt, sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{request::Parts, Method, StatusCode, Uri},
    response::Response,
};
use cma_runtime_wire::runtime::GithubCredentialRoute;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tracing::Instrument as _;

#[path = "github_write_budget.rs"]
mod budget;
use budget::WriteBudget;
#[path = "github_write_observation.rs"]
mod observation;
pub(super) use observation::{Phase, WriteObservation};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn is_write(
    host: Option<&str>,
    model_proxy: bool,
    method: &Method,
    uri: &Uri,
    route: Option<&GithubCredentialRoute>,
) -> bool {
    !method.is_safe()
        && !model_proxy
        && match host {
            Some("api.github.com") => true,
            None => {
                let path = uri.path();
                path.starts_with("/api/v1/proxy/s/api-github/")
                    || path.starts_with("/proxy/s/api-github/")
                    || route.is_some_and(|route| {
                        super::github_scope::is_selected_route(host, model_proxy, uri, route)
                    })
            }
            _ => false,
        }
}

pub(super) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(CONNECT_TIMEOUT)
        .dns_resolver(Arc::new(ProxyDns))
        .build()
        .expect("GitHub write proxy HTTP client builds")
}

pub(super) async fn forward(
    client: &reqwest::Client,
    target: reqwest::Url,
    parts: Parts,
    body: Body,
    credential: &super::Credential,
    observation: &WriteObservation<'_>,
) -> Response {
    async {
        let budget = match WriteBudget::plan(&parts.headers, observation.received_at) {
            Ok(budget) => budget,
            Err(error) => return error.response(observation, Phase::Budget),
        };
        observation.validated_budget(budget.approval_seconds);
        let body = match budget
            .read_body(body, super::MAX_REQUEST_BYTES, observation)
            .await
        {
            Ok(body) => body,
            Err(response) => return response,
        };
        let mut outbound = reqwest::Request::new(parts.method, target);
        super::copy_request_headers(&parts.headers, outbound.headers_mut());
        if let Err(error) = super::insert_bearer(&mut outbound, credential) {
            observation.pre_dispatch_refusal(Phase::Prepare, "credential_header_invalid");
            return super::unusable_credential(error);
        }
        *outbound.body_mut() = Some(body.into());
        execute(
            client,
            outbound,
            budget,
            credential.value.as_bytes(),
            observation,
        )
        .await
    }
    .instrument(observation.span.clone())
    .await
}

async fn execute(
    client: &reqwest::Client,
    mut outbound: reqwest::Request,
    budget: WriteBudget,
    credential: &[u8],
    observation: &WriteObservation<'_>,
) -> Response {
    if let Err(error) = budget.prepare(&mut outbound) {
        return error.response(observation, Phase::Prepare);
    }
    let response = match tokio::time::timeout_at(budget.deadline, client.execute(outbound)).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => return transport_error(&error, observation),
        Err(_) => return ResponseDeadline::Headers.response(observation),
    };
    let status = response.status();
    if super::encoded(response.headers()) || super::headers_contain(response.headers(), credential)
    {
        return observation.failure(
            Phase::ResponseHeaders,
            StatusCode::BAD_GATEWAY,
            "github_proxy_response_refused",
            "The GitHub write response was refused at the credential boundary. Read the remote state before retrying.",
            false,
            Some(status),
        );
    }
    tracing::debug!(
        elapsed_ms = observation.elapsed_ms(),
        nyxid_http_status = status.as_u16(),
        "GitHub write response headers received"
    );
    match tokio::time::timeout_at(
        budget.deadline,
        complete_response(response, credential, observation),
    )
    .await
    {
        Ok(response) => response,
        Err(_) => ResponseDeadline::Body(status).response(observation),
    }
}

#[derive(Debug)]
struct DnsFailure;

impl fmt::Display for DnsFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GitHub proxy DNS lookup failed")
    }
}

impl std::error::Error for DnsFailure {}

struct ProxyDns;

impl Resolve for ProxyDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addresses = tokio::time::timeout(
                DNS_TIMEOUT,
                tokio::net::lookup_host((name.as_str().to_owned(), 0)),
            )
            .await
            .map_err(|_| DnsFailure)?
            .map_err(|_| DnsFailure)?;
            Ok(Box::new(addresses) as Addrs)
        })
    }
}

fn transport_error(error: &reqwest::Error, observation: &WriteObservation<'_>) -> Response {
    let mut cause = error.source();
    while let Some(error) = cause {
        if error.is::<DnsFailure>() {
            return observation.failure(
                Phase::Dns,
                StatusCode::BAD_GATEWAY,
                "github_proxy_dns",
                "DNS lookup for the GitHub connection proxy failed. Check service availability and retry.",
                true,
                None,
            );
        }
        cause = error.source();
    }
    if error.is_connect() {
        observation.failure(
            Phase::Connect,
            StatusCode::BAD_GATEWAY,
            "github_proxy_connect",
            "The GitHub connection proxy could not be reached. Check service availability and retry.",
            true,
            None,
        )
    } else if error.is_timeout() {
        ResponseDeadline::Headers.response(observation)
    } else {
        observation.failure(
            Phase::ResponseHeaders,
            StatusCode::BAD_GATEWAY,
            "github_proxy_response_lost",
            "The GitHub write lost its HTTP response. Read the remote state before retrying.",
            false,
            None,
        )
    }
}

enum ResponseDeadline {
    Headers,
    Body(StatusCode),
}

impl ResponseDeadline {
    fn response(self, observation: &WriteObservation<'_>) -> Response {
        let (phase, code, message, upstream_status) = match self {
            Self::Body(status) => (
                Phase::ResponseBody,
                "github_proxy_response_body_deadline",
                "The GitHub write response body did not finish before the deadline. Read the remote state before retrying.",
                Some(status),
            ),
            Self::Headers => (
                Phase::ResponseHeaders,
                "github_proxy_deadline",
                "The GitHub write received no HTTP response before its deadline. Read the remote state before retrying.",
                None,
            ),
        };
        observation.failure(
            phase,
            StatusCode::GATEWAY_TIMEOUT,
            code,
            message,
            false,
            upstream_status,
        )
    }
}

async fn complete_response(
    mut upstream: reqwest::Response,
    credential: &[u8],
    observation: &WriteObservation<'_>,
) -> Response {
    let upstream_status = upstream.status();
    let problem = |status, code, message| {
        observation.failure(
            Phase::ResponseBody,
            status,
            code,
            message,
            false,
            Some(upstream_status),
        )
    };
    let too_large = || {
        problem(
        StatusCode::BAD_GATEWAY,
        "github_proxy_response_too_large",
        "The GitHub write response exceeded the proxy limit. Read the remote state before retrying.",
    )
    };
    if upstream
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return too_large();
    }

    // Wait for the complete response before returning the provider's status.
    let mut body = Vec::new();
    loop {
        match upstream.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= MAX_RESPONSE_BYTES - body.len() => {
                body.extend_from_slice(&chunk);
            }
            Ok(Some(_)) => return too_large(),
            Ok(None) => break,
            Err(error) if error.is_timeout() => return ResponseDeadline::Body(upstream_status).response(observation),
            Err(_) => return problem(
                StatusCode::BAD_GATEWAY,
                "github_proxy_response_body_lost",
                "The GitHub write response body ended prematurely. Read the remote state before retrying.",
            ),
        }
    }
    if crate::upstream_guard::contains(&body, credential) {
        tracing::error!("upstream response contained protected credential material");
        return problem(
            StatusCode::BAD_GATEWAY,
            "github_proxy_response_refused",
            "The GitHub write response was refused at the credential boundary. Read the remote state before retrying.",
        );
    }

    let mut response = Response::new(Body::from(body));
    *response.status_mut() = upstream_status;
    super::copy_response_headers(upstream.headers(), response.headers_mut());
    tracing::debug!(
        outcome = "complete_http_response",
        nyxid_http_status = upstream_status.as_u16(),
        elapsed_ms = observation.elapsed_ms(),
        "GitHub write response received"
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn github_write_prepare_refuses_a_budget_that_expired_before_dispatch() {
        let received_at = tokio::time::Instant::now();
        let observation = WriteObservation::new(None, Some(1), received_at);
        let budget = WriteBudget::plan(&axum::http::HeaderMap::new(), received_at).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = format!("http://{}/write", listener.local_addr().unwrap());
        let outbound = reqwest::Request::new(Method::POST, target.parse().unwrap());
        tokio::time::advance(Duration::from_secs(20)).await;

        let response = execute(
            &client(),
            outbound,
            budget,
            b"synthetic-fixture",
            &observation,
        )
        .await;
        assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["code"], "github_proxy_write_budget_exhausted");
        assert_eq!(problem["retryable"], false);
        assert!(problem["upstream_http_status"].is_null());
        assert!(
            tokio::time::timeout(Duration::from_millis(1), listener.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn write_body_deadline_preserves_the_observed_upstream_status() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            assert!(socket.read(&mut request).await.unwrap() > 0);
            socket
                .write_all(
                    b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nContent-Type: application/json\r\n\r\n{",
                )
                .await
                .unwrap();
            std::future::pending::<()>().await;
        });
        let response = client()
            .post(format!("http://{address}/write"))
            .timeout(Duration::from_secs(1))
            .send()
            .await
            .unwrap();
        tokio::time::pause();
        let observation = WriteObservation::new(None, Some(1), tokio::time::Instant::now());
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            complete_response(response, b"synthetic-fixture", &observation),
        )
        .await;
        tokio::time::resume();
        upstream.abort();
        let result = result.unwrap();
        assert_eq!(result.status(), StatusCode::GATEWAY_TIMEOUT);
        let body = axum::body::to_bytes(result.into_body(), 4096)
            .await
            .unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(problem["code"], "github_proxy_response_body_deadline");
        assert_eq!(problem["upstream_http_status"], 201);
        assert_eq!(problem["retryable"], false);
    }

    #[tokio::test]
    async fn transport_errors_distinguish_dns_and_connection_refusal() {
        struct FailedLookup;

        impl Resolve for FailedLookup {
            fn resolve(&self, _name: Name) -> Resolving {
                Box::pin(async {
                    Err(Box::new(DnsFailure) as Box<dyn std::error::Error + Send + Sync>)
                })
            }
        }

        let client = reqwest::Client::builder()
            .no_proxy()
            .dns_resolver(Arc::new(FailedLookup))
            .build()
            .unwrap();
        let dns = client
            .post("http://github-proxy-fixture.invalid/write")
            .send()
            .await
            .unwrap_err();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let connect = client
            .post(format!("http://{address}/write"))
            .send()
            .await
            .unwrap_err();

        for (error, code) in [(dns, "github_proxy_dns"), (connect, "github_proxy_connect")] {
            let observation = WriteObservation::new(None, Some(1), tokio::time::Instant::now());
            let response = transport_error(&error, &observation);
            assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(problem["code"], code);
            assert_eq!(problem["retryable"], true);
            assert_eq!(problem["connection_id"], serde_json::Value::Null);
            assert!(!problem["message"].as_str().unwrap().contains(".invalid"));
        }
    }
}
