use super::*;
use crate::{
    shutdown::{signalled, ShutdownCoordinator},
    store::runtime_switches::{MongoRuntimeSwitchStore, RuntimeSwitchActivityProjection},
};
use axum::Router;
use futures_util::FutureExt;
use layer2_core::runtime_switches::{RuntimeSwitchService, RuntimeSwitchStore, SwitchFailure};
use std::{panic::AssertUnwindSafe, time::Duration};

const REFRESH_INTERVAL: Duration = Duration::from_millis(1750);
const IO_LIMIT: Duration = Duration::from_secs(1);

pub(crate) struct Refresh {
    store: Arc<MongoRuntimeSwitchStore>,
    policy: Arc<SnapshotCell>,
}

impl Refresh {
    pub(crate) async fn compose(
        database: mongodb::Database,
        policy: Arc<SnapshotCell>,
        writes: bool,
    ) -> Result<(Router, Option<Self>), String> {
        if policy.for_operation(Instant::now()).source() == SourceMode::Environment {
            return Ok((Router::new(), None));
        }
        let store = tokio::time::timeout(IO_LIMIT, MongoRuntimeSwitchStore::connect(database))
            .await
            .map_err(|_| "runtime switch storage activation timed out")?
            .map_err(|error| error.to_string())?;
        let refresh = Self {
            store: Arc::new(store),
            policy,
        };
        let service = RuntimeSwitchService::new(refresh.store.clone(), refresh.policy.clone())
            .with_writes_enabled(writes);
        Ok((
            layer1_public::rest::admin::runtime_switches::router(Arc::new(service)),
            Some(refresh),
        ))
    }

    pub(crate) fn spawn(self, shutdown: &mut ShutdownCoordinator) {
        let stop = shutdown.subscribe();
        let audit_stop = shutdown.subscribe();
        let source = self.store.clone();
        let policy = self.policy.clone();
        let worker_policy = policy.clone();
        shutdown.push(
            "runtime_switch_refresh",
            tokio::spawn(async move {
                tokio::select! {
                    _ = signalled(stop) => {}
                    result = AssertUnwindSafe(self.run()).catch_unwind() => {
                        if result.is_err() {
                            worker_policy.mark_stale();
                            metrics::counter!("cma_runtime_switch_refresh_total", "outcome" => "worker_failed")
                                .increment(1);
                            tracing::error!("runtime switch refresh worker terminated");
                        }
                    }
                }
            }),
        );
        shutdown.push(
            "runtime_switch_activity",
            tokio::spawn(async move {
                tokio::select! {
                    _ = signalled(audit_stop) => {}
                    result = AssertUnwindSafe(project(source, policy)).catch_unwind() => {
                        if result.is_err() {
                            metrics::counter!("cma_runtime_switch_activity_projection_total", "outcome" => "worker_failed")
                                .increment(1);
                            tracing::error!("runtime switch Activity projector terminated");
                        }
                    }
                }
            }),
        );
    }

    async fn run(self) {
        let mut interval = tokio::time::interval(REFRESH_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let started = Instant::now();
            let result = tokio::time::timeout(IO_LIMIT, self.store.read())
                .await
                .unwrap_or(Err(SwitchFailure::Unavailable))
                .and_then(|row| row.snapshot().map_err(|_| SwitchFailure::Malformed));
            let now = Instant::now();
            let outcome = match result {
                Ok(snapshot) => {
                    match self
                        .policy
                        .install(snapshot, now, now.saturating_duration_since(started))
                    {
                        Ok(_) => "accepted",
                        Err(cma_runtime_policy::ContractError::OlderRevision) => "older_revision",
                        Err(_) => {
                            self.policy.mark_stale_since(started);
                            "refused"
                        }
                    }
                }
                Err(error) => {
                    self.policy.mark_stale_since(started);
                    if error == SwitchFailure::Uninitialized {
                        "uninitialized"
                    } else {
                        "unavailable"
                    }
                }
            };
            metrics::counter!("cma_runtime_switch_refresh_total", "outcome" => outcome)
                .increment(1);
            let policy = self.policy.for_operation(now);
            if let Some(version) = policy.version() {
                metrics::gauge!("cma_runtime_switch_revision").set(version.revision.get() as f64);
            }
            if let Some(age) = policy.source_age() {
                metrics::gauge!("cma_runtime_switch_source_age_seconds").set(age.as_secs_f64());
            }
        }
    }
}

async fn project(store: Arc<MongoRuntimeSwitchStore>, policy: Arc<SnapshotCell>) {
    let projection = RuntimeSwitchActivityProjection::new(&store);
    loop {
        if let Some(epoch) = policy
            .for_operation(Instant::now())
            .version()
            .map(|version| version.epoch)
        {
            let result =
                tokio::time::timeout(IO_LIMIT, projection.project_page(&store, epoch)).await;
            let outcome = if matches!(result, Ok(Ok(_))) {
                "accepted"
            } else {
                "unavailable"
            };
            metrics::counter!("cma_runtime_switch_activity_projection_total", "outcome" => outcome)
                .increment(1);
        }
        tokio::time::sleep(REFRESH_INTERVAL).await;
    }
}
