use std::sync::Arc;
use std::time::Duration;

use layer2_core::sandbox::{SandboxPolicy, SandboxPolicySource};
use layer2_core::{CoreError, PlatformSettingsService, ServiceId, StoreError};

use crate::rules::{
    automatic_pause_grace, policy_limits, policy_settings_error, PolicyLimits,
    SettingsReadFailure, SettingsStoreFailure,
};

/// Translate every live platform-settings read into the sandbox policy shape.
pub struct LiveSandboxPolicy {
    settings: Arc<PlatformSettingsService>,
    baseline_services: Vec<ServiceId>,
}

impl LiveSandboxPolicy {
    // formal: no decision — Store supplied settings service and baseline services
    pub fn new(settings: Arc<PlatformSettingsService>, baseline_services: Vec<ServiceId>) -> Self {
        Self {
            settings,
            baseline_services,
        }
    }
}

#[async_trait::async_trait]
impl SandboxPolicySource for LiveSandboxPolicy {
    // formal: blocked — Async platform settings read and legacy Duration/policy projection wrap the proved range and retention rule | policy_cases::policy_reads_live_limits_retention_and_configured_services
    async fn current_sandbox_policy(&self) -> Result<SandboxPolicy, StoreError> {
        let stored = self.settings.current().await.map_err(settings_error)?;
        let (max_sandboxes_per_owner, max_sandboxes_per_visitor, retention_seconds) =
            match policy_limits(
                stored.settings.limits.max_sandboxes_per_user,
                stored.settings.limits.visitor_max_sandboxes,
                stored.settings.retention.checkpoint_grace_days,
            ) {
                PolicyLimits::OwnerOutOfRange => {
                    return Err(out_of_range("limits.max_sandboxes_per_user"))
                }
                PolicyLimits::VisitorOutOfRange => {
                    return Err(out_of_range("limits.visitor_max_sandboxes"))
                }
                PolicyLimits::Limits {
                    owner,
                    visitor,
                    retention_seconds,
                } => (owner, visitor, retention_seconds),
            };

        Ok(SandboxPolicy {
            max_sandboxes_per_owner,
            max_sandboxes_per_visitor,
            inactivity_pause_after_seconds: stored.settings.inactivity.pause_after_seconds,
            checkpoint_interval_seconds: stored.settings.checkpoints.interval_seconds,
            retention_grace: Duration::from_secs(retention_seconds),
            baseline_services: self.baseline_services.clone(),
        })
    }

    // formal: blocked — Async platform settings read and RFC3339 parsing wrap the proved grace rule | policy_cases::automatic_pause_requires_enablement_and_a_complete_grace_period
    async fn automatic_pause_allowed(&self, now: &str) -> Result<bool, StoreError> {
        let stored = self.settings.current().await.map_err(settings_error)?;
        let inactivity = &stored.settings.inactivity;
        let started = inactivity
            .grace_started_at
            .as_deref()
            .filter(|_| inactivity.auto_pause_enabled)
            .and_then(layer2_core::seconds_from_rfc3339);
        let now = started.and_then(|_| layer2_core::seconds_from_rfc3339(now));
        Ok(automatic_pause_grace(
            inactivity.auto_pause_enabled,
            started,
            now,
            inactivity.pause_after_seconds,
        ))
    }
}

// formal: core — Project the CoreError tag and its exact detail or Display text into the verified retryability rule | rules::policy_settings_error
fn settings_error(error: CoreError) -> StoreError {
    let observed = match error {
        CoreError::RuntimeUnavailable(detail) => SettingsReadFailure::RuntimeUnavailable(detail),
        other => SettingsReadFailure::Other(other.to_string()),
    };
    match policy_settings_error(observed) {
        SettingsStoreFailure::Unavailable(detail) => StoreError::Unavailable(detail),
        SettingsStoreFailure::Malformed(detail) => StoreError::Malformed(detail),
    }
}

// formal: blocked — Format the supplied field through std::fmt into the fixed range error | policy_cases::simultaneous_out_of_range_limits_report_owner_first
fn out_of_range(field: &str) -> StoreError {
    StoreError::Malformed(format!(
        "platform setting {field} exceeds the sandbox policy representation"
    ))
}
