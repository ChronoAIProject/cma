//! Poll only the Gateway projection through renewable service authentication.
use crate::service_auth::ServiceAuth;
use cma_runtime_policy::{ContractError, Projection, RuntimePolicyReader, Scope, SnapshotCell};
use futures_util::FutureExt;
use std::{
    panic::AssertUnwindSafe,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

const PATH: &str = "/api/v1/cmaeg/platform-runtime-switches";
const INTERVAL: Duration = Duration::from_millis(1750);
const IO_LIMIT: Duration = Duration::from_secs(1);
const BODY_LIMIT: usize = 4096;

pub(super) struct Refresh {
    client: reqwest::Client,
    endpoint: reqwest::Url,
    auth: ServiceAuth,
    policy: Arc<SnapshotCell>,
}

impl Refresh {
    pub(super) fn new(config: &crate::Config, auth: &ServiceAuth) -> Result<Self, &'static str> {
        if !matches!(auth, ServiceAuth::Account(_)) {
            return Err(
                "platform runtime switches require renewable Gateway service authentication",
            );
        }
        let endpoint = reqwest::Url::parse(&config.management.cma_base_url)
            .and_then(|url| url.join(PATH))
            .map_err(|_| "invalid runtime switch projection origin")?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| "runtime switch projection client unavailable")?;
        Ok(Self {
            client,
            endpoint,
            auth: auth.clone(),
            policy: Arc::new(SnapshotCell::platform(Scope::EventGateway)),
        })
    }

    pub(super) fn start(self) -> (Arc<SnapshotCell>, Worker) {
        let cell = self.policy.clone();
        let worker_policy = cell.clone();
        let task = tokio::spawn(async move {
            if AssertUnwindSafe(self.run()).catch_unwind().await.is_err() {
                worker_policy.mark_stale();
                metrics::counter!("cmaeg_runtime_switch_refresh_total", "outcome" => "worker_failed")
                    .increment(1);
                tracing::error!("runtime switch projection worker terminated");
            }
        });
        (cell, Worker(task))
    }

    async fn run(self) {
        let mut interval = tokio::time::interval(INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let outcome = self.refresh_once().await;
            metrics::counter!("cmaeg_runtime_switch_refresh_total", "outcome" => outcome)
                .increment(1);
            let policy = self.policy.for_operation(Instant::now());
            if let Some(version) = policy.version() {
                metrics::gauge!("cmaeg_runtime_switch_revision").set(version.revision.get() as f64);
            }
            if let Some(age) = policy.source_age() {
                metrics::gauge!("cmaeg_runtime_switch_source_age_seconds").set(age.as_secs_f64());
            }
        }
    }

    async fn refresh_once(&self) -> &'static str {
        let start = Instant::now();
        let result = tokio::time::timeout(IO_LIMIT, self.fetch()).await;
        let now = Instant::now();
        match result {
            Ok(Ok(projection)) => match self.policy.install_projection(
                projection,
                now,
                now.saturating_duration_since(start),
            ) {
                Ok(_) => "accepted",
                Err(ContractError::OlderRevision) => "older_revision",
                Err(_) => {
                    self.policy.mark_stale_since(start);
                    "refused"
                }
            },
            Ok(Err(reason)) => {
                self.policy.mark_stale_since(start);
                reason
            }
            Err(_) => {
                self.policy.mark_stale_since(start);
                "timeout"
            }
        }
    }

    async fn fetch(&self) -> Result<Projection, &'static str> {
        let token = self.auth.bearer().await.map_err(|_| "auth_unavailable")?;
        let mut response = self
            .client
            .get(self.endpoint.clone())
            .bearer_auth(token.as_str())
            .send()
            .await
            .map_err(|_| "unavailable")?;
        if response.status() != reqwest::StatusCode::OK {
            return Err("projection_refused");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "unavailable")? {
            if bytes.len().saturating_add(chunk.len()) > BODY_LIMIT {
                return Err("invalid_projection");
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| "invalid_projection")
    }
}

pub(crate) struct Worker(JoinHandle<()>);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::HeaderMap,
        routing::{get, post},
        Json, Router,
    };
    use cma_runtime_policy::{
        Freshness, RegistryV1, Revision, RuntimeSwitchKey, SnapshotVersion, ValidatedSnapshot,
    };

    #[tokio::test]
    async fn stale_successful_projection_cannot_renew_outbound_authority() {
        let manager = Arc::new(SnapshotCell::platform(Scope::AgentManager));
        let gateway = Arc::new(SnapshotCell::platform(Scope::EventGateway));
        let epoch = uuid::Uuid::new_v4();
        let install = |revision, source_age| {
            let version = SnapshotVersion::v1(epoch, Revision::new(revision).unwrap());
            let mut values = RegistryV1::defaults(Scope::AgentManager);
            values.insert(RuntimeSwitchKey::GatewayContextRetry, true);
            let snapshot =
                ValidatedSnapshot::from_effective(version, Scope::AgentManager, values).unwrap();
            manager
                .install(snapshot, Instant::now(), source_age)
                .unwrap();
        };
        install(1, Duration::from_secs(31));
        let app = Router::new()
            .route("/oauth/token", post(|| async {
                Json(serde_json::json!({
                    "access_token": "synthetic-policy-token", "token_type": "Bearer", "expires_in": 60,
                }))
            }))
            .route(PATH, get({
                let manager = manager.clone();
                move |headers: HeaderMap| {
                    assert_eq!(headers["authorization"], "Bearer synthetic-policy-token");
                    let value = manager.event_gateway_projection(Instant::now()).unwrap();
                    async move { Json(value) }
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let refresh = Refresh {
            client: reqwest::Client::new(),
            endpoint: format!("{origin}{PATH}").parse().unwrap(),
            auth: ServiceAuth::account(
                &origin,
                crate::config::ServiceAccountConfig {
                    client_id: "fixture".into(),
                    client_secret: cmaeg_core::channel::Secret::new("synthetic-account-material"),
                },
            )
            .unwrap(),
            policy: gateway.clone(),
        };
        assert!(!gateway.for_operation(Instant::now()).allows_new_outbound());
        for _ in 0..2 {
            assert_eq!(refresh.refresh_once().await, "accepted");
            let policy = gateway.for_operation(Instant::now());
            assert!(policy.source_age().unwrap() >= Duration::from_secs(31));
            assert_eq!(policy.freshness(), Freshness::Stale);
            assert_eq!(
                policy.enabled(RuntimeSwitchKey::GatewayContextRetry),
                Some(true)
            );
            assert!(!policy.allows_new_outbound());
        }
        install(2, Duration::ZERO);
        assert_eq!(refresh.refresh_once().await, "accepted");
        let policy = gateway.for_operation(Instant::now());
        assert_eq!(policy.version().unwrap().revision.get(), 2);
        assert!(policy.allows_new_outbound());
        server.abort();
        let _ = server.await;
    }
}
