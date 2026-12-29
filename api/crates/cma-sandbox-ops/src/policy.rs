use std::sync::Arc;
use std::time::Duration;

use layer2_core::sandbox::{SandboxPolicy, SandboxPolicySource};
use layer2_core::{CoreError, PlatformSettingsService, ServiceId, StoreError};

use crate::rules::{automatic_pause_grace, policy_limits, PolicyLimits};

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
    // formal: core — Async live settings read, Duration and legacy policy construction apply the proved owner/visitor/retention projection | rules::policy_limits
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

    // formal: core — Async live settings and RFC3339 clock parsing feed the proved grace rule | rules::automatic_pause_grace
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

// formal: blocked — Legacy CoreError and StoreError variants and Display conversion | policy_cases::policy_refuses_limits_that_do_not_fit_the_domain_model
fn settings_error(error: CoreError) -> StoreError {
    match error {
        CoreError::RuntimeUnavailable(detail) => StoreError::Unavailable(detail),
        other => StoreError::Malformed(other.to_string()),
    }
}

// formal: no decision — Format the supplied field into a fixed range error
fn out_of_range(field: &str) -> StoreError {
    StoreError::Malformed(format!(
        "platform setting {field} exceeds the sandbox policy representation"
    ))
}
