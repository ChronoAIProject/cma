//! Poll only the Gateway projection through renewable service authentication.
use crate::service_auth::ServiceAuth;
use cma_runtime_policy::{ContractError, Projection, RuntimePolicyReader, Scope, SnapshotCell};
use futures_util::FutureExt;
use std::{
    panic::AssertUnwindSafe,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::watch, task::JoinHandle};

const PATH: &str = "/api/v1/cmaeg/platform-runtime-switches";
const INTERVAL: Duration = Duration::from_millis(1750);
const MAX_RESTART_DELAY: Duration = Duration::from_secs(16);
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
        Self::from_origin(&config.management.cma_base_url, auth)
    }

    pub(super) fn from_origin(origin: &str, auth: &ServiceAuth) -> Result<Self, &'static str> {
        if !matches!(auth, ServiceAuth::Account(_)) {
            return Err(
                "platform runtime switches require renewable Gateway service authentication",
            );
        }
        let endpoint = reqwest::Url::parse(origin)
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
        let (stop, mut stopped) = watch::channel(false);
        let task = tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = stopped.wait_for(|stopped| *stopped) => {}
                () = self.supervise() => {}
            }
        });
        (cell, Worker { stop, task })
    }

    async fn supervise(&self) {
        let mut restart_delay = INTERVAL;
        loop {
            let result = AssertUnwindSafe(self.run(&mut restart_delay))
                .catch_unwind()
                .await;
            self.policy.mark_stale();
            metrics::counter!("cmaeg_runtime_switch_worker_exits_total").increment(1);
            tracing::warn!(
                panicked = result.is_err(),
                delay_ms = restart_delay.as_millis() as u64,
                "runtime switch projection worker will restart"
            );
            tokio::time::sleep(restart_delay).await;
            restart_delay = (restart_delay * 2).min(MAX_RESTART_DELAY);
        }
    }

    async fn run(&self, restart_delay: &mut Duration) {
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
            // A complete polling turn, including publication, is evidence the
            // worker recovered. Transport refusals already mark the cell stale.
            *restart_delay = INTERVAL;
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

pub(crate) struct Worker {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Worker {
    pub(crate) async fn stop(mut self) {
        self.stop.send_replace(true);
        match tokio::time::timeout(IO_LIMIT, &mut self.task).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::error!(%error, "runtime switch projection supervisor exited")
            }
            Err(_) => tracing::warn!("runtime switch projection supervisor stop timed out"),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod tests;
