use super::{Gate, Generation, BOUNDED_REQUESTS};
use crate::{startup::http_server, startup::Dependency, with_request_context};
use axum::{
    routing::{get, post},
    Router,
};
use layer1_public::rest::HttpProblem;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use reqwest::{Client, Method, Response, StatusCode};
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::Notify, task::JoinHandle, time::Instant};

const AGENT_PATH: &str = "/api/v1/agents/example";
const CREATE_PATH: &str = "/api/v1/agents";

struct Listener {
    origin: String,
    client: Client,
    server: JoinHandle<std::io::Result<()>>,
}

impl Listener {
    async fn start(app: Router, max_age: Option<Duration>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(http_server(listener, app, max_age, std::future::pending()));
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            origin,
            client,
            server,
        }
    }

    async fn request(&self, method: Method, path: &str) -> Response {
        self.client
            .request(method, format!("{}{path}", self.origin))
            .send()
            .await
            .unwrap()
    }

    async fn assert_refused(&self, method: Method, path: &str, reason: &str) {
        let response = self.request(method, path).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()["retry-after"], "1");
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(
            body,
            serde_json::json!({"status": "not-ready", "reason": reason})
        );
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn assert_counts(metrics: &PrometheusHandle, expected: &[(&str, u64)]) {
    let text = metrics.render();
    let samples: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("cma_errors_total{"))
        .collect();
    assert_eq!(samples.len(), expected.len(), "{text}");
    for (code, count) in expected {
        let sample = format!(
            "cma_errors_total{{component=\"am\",error_code=\"{code}\",boundary=\"http\"}} {count}"
        );
        assert!(samples.contains(&sample.as_str()), "{text}");
    }
}

#[tokio::test]
async fn final_http_errors_include_gate_refusals_and_replacements() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let gate = Gate::new();
    let local = Router::new().route("/livez", get(|| async { StatusCode::OK }));
    let listener = Listener::start(local.merge(gate.router()), None).await;
    assert_eq!(
        listener.request(Method::GET, "/livez").await.status(),
        StatusCode::OK
    );
    listener
        .assert_refused(Method::GET, AGENT_PATH, "startup")
        .await;
    assert_counts(&handle, &[("unclassified", 1)]);

    let dependency = Dependency::default();
    let lose_dependency = dependency.clone();
    let generation = Generation::new(
        with_request_context(
            Router::new()
                .route(
                    AGENT_PATH,
                    get(|| async { HttpProblem::RequestBudgetUnavailable }),
                )
                .route(
                    "/api/v1/agents/rewrite",
                    get(move || async move {
                        lose_dependency.connectivity_lost();
                        HttpProblem::SandboxBackendUnavailable
                    }),
                ),
        ),
        None,
        None,
        Some(dependency.clone()),
    );
    dependency.checked(Instant::now(), true);
    assert!(gate.publish(generation));
    let response = listener.request(Method::GET, AGENT_PATH).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["code"], "request_budget_unavailable");
    assert_counts(
        &handle,
        &[("unclassified", 1), ("request_budget_unavailable", 1)],
    );

    let slots = gate
        .bounded
        .try_acquire_many(BOUNDED_REQUESTS as u32)
        .unwrap();
    listener
        .assert_refused(Method::GET, AGENT_PATH, "capacity")
        .await;
    drop(slots);
    assert_counts(
        &handle,
        &[("unclassified", 2), ("request_budget_unavailable", 1)],
    );

    listener
        .assert_refused(Method::GET, "/api/v1/agents/rewrite", "store")
        .await;
    assert_counts(
        &handle,
        &[("unclassified", 3), ("request_budget_unavailable", 1)],
    );
    listener
        .assert_refused(Method::GET, AGENT_PATH, "store")
        .await;
    gate.withdraw();
    listener
        .assert_refused(Method::GET, AGENT_PATH, "startup")
        .await;
    assert_counts(
        &handle,
        &[("unclassified", 5), ("request_budget_unavailable", 1)],
    );

    let quarantine = with_request_context(
        Router::new().route("/ready", get(|| async { StatusCode::SERVICE_UNAVAILABLE })),
    );
    assert!(gate.publish(Generation::new(quarantine, None, None, None)));
    assert_eq!(
        listener.request(Method::GET, "/ready").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    gate.close();
    listener
        .assert_refused(Method::GET, AGENT_PATH, "draining")
        .await;
    assert_counts(
        &handle,
        &[("unclassified", 7), ("request_budget_unavailable", 1)],
    );
}

#[tokio::test]
async fn final_http_errors_count_the_deadline_even_when_inner_work_finishes_later() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let gate = Gate::new();
    let listener = Listener::start(gate.router(), Some(Duration::from_secs(60))).await;
    use axum::response::IntoResponse;

    for (index, finish_with_error) in [false, true].into_iter().enumerate() {
        let finish = Arc::new(Notify::new());
        let handler_finish = finish.clone();
        let dependency = Dependency::default();
        dependency.checked(Instant::now(), true);
        let generation = Generation::new(
            with_request_context(Router::new().route(
                CREATE_PATH,
                post(move || async move {
                    handler_finish.notified().await;
                    if finish_with_error {
                        HttpProblem::RateLimited {
                            retry_after_seconds: 1,
                        }
                        .into_response()
                    } else {
                        StatusCode::OK.into_response()
                    }
                }),
            )),
            None,
            None,
            Some(dependency),
        );
        assert!(gate.publish(generation.clone()));
        listener
            .assert_refused(Method::POST, CREATE_PATH, "deadline")
            .await;
        let expected = [("unclassified", index as u64 + 1)];
        assert_counts(&handle, &expected);

        gate.withdraw();
        assert!(generation.join(Instant::now()).await.is_err());
        finish.notify_one();
        generation
            .join(Instant::now() + Duration::from_secs(5))
            .await
            .unwrap();
        assert_counts(&handle, &expected);
    }
}

#[tokio::test]
async fn final_http_errors_include_the_listener_without_a_recovery_gate() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = with_request_context(
        Router::new().route("/account", get(|| async { HttpProblem::MethodNotAllowed })),
    );
    let listener = Listener::start(app, None).await;
    assert_eq!(
        listener.request(Method::GET, "/account").await.status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_counts(&handle, &[("method_not_allowed", 1)]);
}
