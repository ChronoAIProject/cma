//! Configuration selected by the Workspace scheduler before taking a work lease.
use std::time::Duration;

use layer2_core::sandbox::{store::WORK_LEASE_SECONDS, ProvisioningExecution};
use layer3_adapter::DEFAULT_TOTAL_TIMEOUT_SECONDS;

use super::config_rules::{
    workspace_execution_interval, workspace_pending_interval, workspace_replica_interval,
    WorkspaceInterval,
};

const DEFAULT_LEASE: Duration = Duration::from_secs(15 * 60);
const DEFAULT_RETRY: Duration = Duration::from_secs(30);
const DEFAULT_CUSTODY_RETRY: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct WorkspaceWorkerConfig {
    pub renewable_work: bool,
    pub prepare_observations: bool,
    pub execution: ProvisioningExecution,
    pub holder: String,
    pub deployment_id: String,
    pub lease_duration: Duration,
    pub retry_delay: Duration,
    pub custody_retry_delay: Duration,
}

impl WorkspaceWorkerConfig {
    // formal: blocked — Wait for Workspace custody with the smaller configured delay. | std::time::Duration to u128 nanoseconds | workspace_pending_interval selects exactly the earlier duration. | workspace_config::pending_delay_preserves_subsecond_limits
    pub fn pending_delay(&self) -> Duration {
        match workspace_pending_interval(
            self.retry_delay.as_nanos(),
            self.custody_retry_delay.as_nanos(),
        ) {
            WorkspaceInterval::Original => self.retry_delay,
            WorkspaceInterval::Alternate => self.custody_retry_delay,
        }
    }

    // formal: blocked — Construct the Workspace worker defaults and preserve caller identity. | generic Into<String>, ProvisioningExecution::default and std::time::Duration constants | Literal defaults and preserved caller fields are covered at the boundary. | workspace_config::worker_configuration_preserves_defaults_and_lease_order
    pub fn new(holder: impl Into<String>, deployment_id: impl Into<String>) -> Self {
        Self {
            renewable_work: false,
            prepare_observations: false,
            execution: ProvisioningExecution::default(),
            holder: holder.into(),
            deployment_id: deployment_id.into(),
            lease_duration: DEFAULT_LEASE,
            retry_delay: DEFAULT_RETRY,
            custody_retry_delay: DEFAULT_CUSTODY_RETRY,
        }
    }

    // formal: blocked — Select scoped duration when replica renewals are enabled. | WorkspaceWorkerConfig and std::time::Duration | workspace_replica_interval says when the previous lease duration is preserved. | workspace_config::worker_configuration_preserves_defaults_and_lease_order
    pub fn with_replicas(mut self, enabled: bool) -> Self {
        self.renewable_work = enabled;
        if workspace_replica_interval(enabled) == WorkspaceInterval::Alternate {
            self.lease_duration = Duration::from_secs(WORK_LEASE_SECONDS);
        }
        self
    }

    // formal: no decision — Carry the supplied observation flag to its corresponding field.
    pub fn with_prepare_observations(mut self, enabled: bool) -> Self {
        self.prepare_observations = enabled;
        self
    }

    // formal: blocked — Preserve renewable duration or meet the ordinary execution floor. | ProvisioningExecution and std::time::Duration to u128 nanoseconds | workspace_execution_interval proves the duration selection exactly. | workspace_config::worker_configuration_preserves_defaults_and_lease_order
    pub fn with_execution(mut self, execution: ProvisioningExecution) -> Self {
        self.execution = execution;
        let minimum = Duration::from_secs(DEFAULT_TOTAL_TIMEOUT_SECONDS + 60);
        if workspace_execution_interval(
            self.renewable_work,
            self.lease_duration.as_nanos(),
            minimum.as_nanos(),
        ) == WorkspaceInterval::Alternate
        {
            self.lease_duration = minimum;
        }
        self
    }
}
