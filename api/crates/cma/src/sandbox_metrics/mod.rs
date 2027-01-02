//! Background reporting, isolated from Agent/lifecycle transactions.
#[path = "allocation_maintenance_ports.rs"]
mod allocation_maintenance;
mod diagnostics;
mod measured;
mod observer;
#[path = "projection_ports.rs"]
mod projection;
mod report;
#[cfg(test)]
mod report_trace_tests;
mod source;
#[path = "summary_ports.rs"]
mod summary;
#[path = "warmer_ports.rs"]
mod warmer;
use crate::{config::Config, store::usage_reports::ReportingStore};
use layer2_core::sandbox_metrics::{MetricsError, MetricsService};
use layer3_adapter::{
    agent_sandbox::{resolve_kubernetes_connection, AgentSandboxClient},
    sandbox_metrics::{MetricsClient, MetricsTransport},
};
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub(crate) struct MetricsWorkers {
    store: Arc<ReportingStore>,
    source: Option<MetricsClient>,
    native: Option<AgentSandboxClient>,
    cluster: String,
    enabled: bool,
    zero_list_mode: bool,
    measured: Option<crate::store::sandbox_usage_export::CaptureStore>,
}
impl MetricsWorkers {
    pub(crate) async fn new(
        config: &Config,
        capacity: Arc<layer3_adapter::agent_sandbox::RuntimeCapacityAuthority>,
    ) -> Result<Self, String> {
        let key = config
            .auth_encryption_key
            .metrics_cursor_key(&config.deployment_id);
        let store = ReportingStore::open_with_budgets(
            &config.mongodb_uri,
            &config.mongodb_database,
            &key,
            config.usage_metrics.budgets.clone(),
            config.usage_metrics.reporting_pool_size,
        )
        .await
        .map_err(|e| e.to_string())?;
        let store = store.with_view_policy(config.usage_metrics.views.clone());
        store
            .require_projection_schema()
            .await
            .map_err(|e| e.to_string())?;
        let enabled = config.usage_metrics.enabled;
        let (source, native) = if enabled {
            let source = if let Some(url) = &config.usage_metrics.source_url {
                MetricsClient::internal(url).map_err(|e| e.to_string())?
            } else {
                MetricsClient::new(MetricsTransport::KubernetesProxy(
                    resolve_kubernetes_connection(None)
                        .await
                        .map_err(|e| e.to_string())?
                        .client,
                ))
            };
            let native_config = config
                .runtime
                .agent_sandbox
                .clone()
                .ok_or("usage metrics requires the native Sandbox observer configuration")?;
            let connection =
                resolve_kubernetes_connection(config.runtime.agent_sandbox_connection.as_ref())
                    .await
                    .map_err(|e| e.to_string())?;
            let native = AgentSandboxClient::new_with_authority(
                connection.client,
                native_config,
                &connection.authority,
                capacity,
            )
            .map_err(|e| e.to_string())?;
            (Some(source), Some(native))
        } else {
            (None, None)
        };
        let measured = if config.usage_measured {
            Some(
                crate::store::sandbox_usage_export::CaptureStore::open(
                    &store.client,
                    &config.mongodb_database,
                    config
                        .usage_capture
                        .clone()
                        .ok_or("measured usage capture identity missing")?,
                )
                .await
                .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        Ok(Self {
            measured,
            store,
            source,
            native,
            cluster: config.usage_metrics.cluster.clone(),
            enabled,
            zero_list_mode: false,
        }
        .with_zero_list_mode(config.runtime.warm_pool_v2_enabled()))
    }

    pub(crate) fn with_zero_list_mode(mut self, enabled: bool) -> Self {
        self.zero_list_mode = enabled;
        self
    }

    pub(crate) fn with_measured_member(mut self, member: Option<&str>) -> Self {
        self.measured = self
            .measured
            .map(|capture| capture.with_measured_member(member));
        self
    }

    fn diagnostics_enabled(&self) -> bool {
        self.enabled && self.native.is_some() && !self.zero_list_mode
    }

    pub(crate) fn router(&self) -> axum::Router {
        layer1_public::rest::sandbox_metrics_router(MetricsService::new(self.store.clone()))
    }
    pub(crate) fn spawn(self, shutdown: &mut crate::shutdown::ShutdownCoordinator) {
        if self.store.view_policy.allocation_rollups_enabled {
            let worker = self.clone();
            let signal = shutdown.subscribe();
            shutdown.push(
                "allocation_history",
                tokio::spawn(async move {
                    tokio::select! { _ = crate::shutdown::signalled(signal) => {},
                    _ = worker.maintain_allocation_history() => {} }
                }),
            );
        }
        for slot in 0..self.store.budgets.workers {
            let worker = self.clone();
            let signal = shutdown.subscribe();
            shutdown.push("sandbox_metrics_reports", tokio::spawn(async move {
                tokio::select!{_ = crate::shutdown::signalled(signal)=>{},_ = layer2_core::diagnostic_context::DiagnosticContext::background("metrics").scope(worker.reports(slot))=>{}}
            }));
        }
        let worker = self.clone();
        let signal = shutdown.subscribe();
        shutdown.push(
            "sandbox_metrics_retire_reports",
            tokio::spawn(async move {
                tokio::select! {
                    _ = crate::shutdown::signalled(signal) => {},
                    _ = worker.retire_reports() => {},
                }
            }),
        );
        if self.store.view_policy.enabled && self.store.view_policy.warm_enabled {
            let worker = self.clone();
            let signal = shutdown.subscribe();
            shutdown.push("sandbox_metrics_warm_views", tokio::spawn(async move {
                tokio::select! { _ = crate::shutdown::signalled(signal) => {}, _ = worker.warm_views() => {} }
            }));
        }
        if self.measured.is_some() {
            let worker = self.clone();
            let signal = shutdown.subscribe();
            shutdown.push("sandbox_metrics_measured_evidence", tokio::spawn(async move {
                tokio::select! { _ = crate::shutdown::signalled(signal) => {}, _ = worker.measured_evidence() => {} }
            }));
        }
        for &task in background_tasks(self.enabled, self.diagnostics_enabled()) {
            let worker = self.clone();
            let signal = shutdown.subscribe();
            shutdown.push(task, tokio::spawn(async move {
                tokio::select!{_ = crate::shutdown::signalled(signal)=>{},_ = layer2_core::diagnostic_context::DiagnosticContext::background("metrics").with_phase(task).scope(worker.background(task))=>{}}
            }));
        }
    }
    async fn background(&self, task: &str) {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            // A delayed cycle must never inherit a later cycle's authority.
            let holder = format!("metrics-{task}-{}", uuid::Uuid::new_v4().simple());
            match self.store.lease(task, &holder, 70).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(task, %error, "sandbox metrics lease unavailable");
                    continue;
                }
            }
            let start = std::time::Instant::now();
            let result = tokio::time::timeout(Duration::from_secs(60), async {
                match task {
                    "observer" => self.observe(&holder).await,
                    "rollups" => self.collect(&holder, false).await,
                    "replay" => self.collect(&holder, true).await,
                    "diagnostics" if self.diagnostics_enabled() => self.diagnostics(&holder).await,
                    _ => Err(MetricsError::Unavailable),
                }
            })
            .await
            .unwrap_or(Err(MetricsError::Unavailable));
            tracing::info!(
                task,
                elapsed_ms = start.elapsed().as_millis() as u64,
                success = result.is_ok(),
                "sandbox metrics background cycle"
            );
            if let Err(error) = result {
                tracing::warn!(task,error=%error,"sandbox metrics cycle incomplete");
            }
            if let Err(error) = self.store.release(task, &holder).await {
                tracing::warn!(task, %error, "sandbox metrics lease release unconfirmed");
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn reports_fixture(store: Arc<ReportingStore>) {
    MetricsWorkers {
        store,
        source: None,
        native: None,
        measured: None,
        cluster: "fixture".into(),
        enabled: false,
        zero_list_mode: false,
    }
    .reports(0)
    .await;
}

#[cfg(test)]
pub(crate) async fn generate_fixture(
    store: Arc<ReportingStore>,
    lease: &crate::store::usage_reports::ReportLease,
) -> layer2_core::sandbox_metrics::Result<layer2_core::sandbox_metrics::Report> {
    generate_fixture_with_collection(store, lease, true).await
}

#[cfg(test)]
pub(crate) async fn generate_fixture_with_collection(
    store: Arc<ReportingStore>,
    lease: &crate::store::usage_reports::ReportLease,
    enabled: bool,
) -> layer2_core::sandbox_metrics::Result<layer2_core::sandbox_metrics::Report> {
    let worker = MetricsWorkers {
        store,
        source: None,
        native: None,
        measured: None,
        cluster: "fixture".into(),
        enabled,
        zero_list_mode: false,
    };
    tokio::time::timeout(Duration::from_secs(60), worker.generate(lease))
        .await
        .map_err(|_| MetricsError::Unavailable)?
}

#[cfg(test)]
pub(crate) use source::{collect_fixture, replay_fixture};
#[cfg(test)]
pub(crate) use warmer::warm_fixture;

#[cfg(test)]
pub(crate) use measured::measured_fixture;

fn background_tasks(enabled: bool, diagnostics_enabled: bool) -> &'static [&'static str] {
    match (enabled, diagnostics_enabled) {
        (true, true) => &["observer", "rollups", "replay", "diagnostics"],
        (true, false) => &["observer", "rollups", "replay"],
        (false, _) => &[],
    }
}

#[cfg(test)]
mod zero_list_tests {
    use super::background_tasks;

    #[test]
    fn wpv2_zero_list_mode_disables_pod_list_diagnostics_ticker() {
        assert_eq!(
            background_tasks(true, false),
            &["observer", "rollups", "replay"]
        );
        assert_eq!(
            background_tasks(true, true),
            &["observer", "rollups", "replay", "diagnostics"]
        );
        assert!(background_tasks(false, true).is_empty());
        assert!(background_tasks(false, false).is_empty());
    }
}
