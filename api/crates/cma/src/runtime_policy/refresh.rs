use super::*;
use crate::{
    shutdown::ShutdownCoordinator,
    store::runtime_switches::{MongoRuntimeSwitchStore, RuntimeSwitchActivityProjection},
    worker_supervision::{self, Activity, Workers},
};
use axum::Router;
use layer2_core::runtime_switches::{RuntimeSwitchService, RuntimeSwitchStore, SwitchFailure};
use std::time::Duration;
use tokio::sync::watch;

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

    pub(crate) fn spawn(self, shutdown: &mut ShutdownCoordinator, workers: &Workers) {
        let audit = (self.store.clone(), self.policy.clone());
        let refresh = workers.get("runtime_switch_refresh");
        shutdown.push(
            "runtime_switch_refresh",
            worker_supervision::spawn(
                self,
                refresh,
                shutdown.subscribe(),
                |refresh, activity, stop| Box::pin(refresh.run(activity, stop)),
                |_| Box::pin(async {}),
            ),
        );
        shutdown.push(
            "runtime_switch_activity",
            worker_supervision::spawn(
                audit,
                workers.get("runtime_switch_activity"),
                shutdown.subscribe(),
                |(store, policy), activity, _| Box::pin(project(store, policy, activity)),
                |_| Box::pin(async {}),
            ),
        );
    }

    async fn run(&self, activity: Activity, stop: watch::Receiver<bool>) {
        let _attempt = RefreshAttempt {
            policy: &self.policy,
            stop,
        };
        let mut interval = tokio::time::interval(REFRESH_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            activity.waiting(REFRESH_INTERVAL + IO_LIMIT, "poll");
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
            activity.scheduled();
        }
    }
}

struct RefreshAttempt<'a> {
    policy: &'a SnapshotCell,
    stop: watch::Receiver<bool>,
}

impl Drop for RefreshAttempt<'_> {
    fn drop(&mut self) {
        // A dropped or panicked attempt leaves its installed snapshot intact.
        // An orderly generation stop is already covered by the authority age.
        if !*self.stop.borrow() && self.stop.has_changed().is_ok() {
            self.policy.mark_stale();
        }
    }
}

async fn project(store: &MongoRuntimeSwitchStore, policy: &SnapshotCell, activity: Activity) {
    let projection = RuntimeSwitchActivityProjection::new(store);
    loop {
        activity.waiting(REFRESH_INTERVAL + IO_LIMIT, "projection");
        if let Some(epoch) = policy
            .for_operation(Instant::now())
            .version()
            .map(|version| version.epoch)
        {
            let result =
                tokio::time::timeout(IO_LIMIT, projection.project_page(store, epoch)).await;
            let outcome = if matches!(result, Ok(Ok(_))) {
                "accepted"
            } else {
                "unavailable"
            };
            metrics::counter!("cma_runtime_switch_activity_projection_total", "outcome" => outcome)
                .increment(1);
        }
        activity.scheduled();
        tokio::time::sleep(REFRESH_INTERVAL).await;
    }
}
