//! Authorization, auditing, and optimistic concurrency for platform settings.

use std::sync::Arc;

use crate::{
    ActivityAction, ActivityOutcome, ActivityRecord, ActivityService, ActivityTarget, Caller,
    Capability, CoreError, DetailKey, PlatformSettings, StoreError,
};

mod changes;
mod sandbox_quotas;
pub use changes::{PlatformSettingChange, PlatformSettingChanges};
pub use sandbox_quotas::{
    OwnerSandboxQuota, SandboxQuotaOverride, SandboxQuotaStore, MAX_OWNER_QUOTA_REVISION,
};

const TRIGGER_CAS_ATTEMPTS: usize = 4;
const SETTINGS_TARGET: &str = "platform_settings";
const TRIGGERS_TARGET: &str = "triggers";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlatformSettings {
    pub revision: u64,
    pub settings: PlatformSettings,
    pub changes: PlatformSettingChanges,
}

#[async_trait::async_trait]
pub trait PlatformSettingsStore: Send + Sync {
    async fn read(&self) -> Result<StoredPlatformSettings, StoreError>;
    /// Commit the revision, field attribution and Configure activity together.
    async fn replace_audited(
        &self,
        expected_revision: u64,
        settings: &PlatformSettings,
        changes: &PlatformSettingChanges,
        audit: &ActivityRecord,
    ) -> Result<StoredPlatformSettings, StoreError>;
}

/// Read-only admission limits of the serving process. Never persisted with user settings.
#[derive(Debug, Clone, Copy)]
pub struct RuntimeLimits {
    pub streams: usize,
    pub stream_reserve: usize,
    pub requests: usize,
    pub request_reserve: usize,
    pub unpooled_request_reserve: usize,
    pub connections: usize,
    pub connection_reserve: usize,
}

pub struct PlatformSettingsService {
    store: Arc<dyn PlatformSettingsStore>,
    sandbox_quotas: Option<Arc<dyn SandboxQuotaStore>>,
    activity: Arc<ActivityService>,
    ordinary_relay_default: u16,
    runtime_limits: Option<RuntimeLimits>,
    model_budget_writes_enabled: bool,
    model_request_budget_writes_enabled: bool,
    platform_spend_writes_enabled: bool,
    owner_day_timezone_catalog_enabled: bool,
}

impl PlatformSettingsService {
    // formal: no decision — Bind the supplied stores and use the fixed initial settings of the service.
    pub fn new(store: Arc<dyn PlatformSettingsStore>, activity: Arc<ActivityService>) -> Self {
        Self {
            store,
            sandbox_quotas: None,
            activity,
            ordinary_relay_default: crate::platform::DEFAULT_ORDINARY_RELAY_REQUESTS,
            runtime_limits: None,
            model_budget_writes_enabled: false,
            model_request_budget_writes_enabled: false,
            platform_spend_writes_enabled: false,
            owner_day_timezone_catalog_enabled: false,
        }
    }

    // formal: no decision — Replace only the serving process's relay default with the supplied limit.
    pub fn with_ordinary_relay_default(mut self, limit: u16) -> Self {
        self.ordinary_relay_default = limit;
        self
    }

    // formal: no decision — Return the serving process's configured relay default.
    pub fn ordinary_relay_default(&self) -> u16 {
        self.ordinary_relay_default
    }

    // formal: no decision — Store the supplied limits as the runtime limits.
    pub fn with_runtime_limits(mut self, limits: RuntimeLimits) -> Self {
        self.runtime_limits = Some(limits);
        self
    }

    // formal: no decision — Return the optional runtime limits supplied by composition.
    pub fn runtime_limits(&self) -> Option<RuntimeLimits> {
        self.runtime_limits
    }

    /// Enable only after compatible serving and rollback readers are established.
    // formal: no decision — Store the supplied model-budget rollout flag.
    pub fn with_model_budget_writes_enabled(mut self, enabled: bool) -> Self {
        self.model_budget_writes_enabled = enabled;
        self
    }

    // formal: no decision — Return the configured model-budget write flag.
    pub fn model_budget_writes_enabled(&self) -> bool {
        self.model_budget_writes_enabled
    }

    /// Request policy needs its own compatible rollback reader after the foundation.
    // formal: no decision — Store the supplied model-request rollout flag.
    pub fn with_model_request_budget_writes_enabled(mut self, enabled: bool) -> Self {
        self.model_request_budget_writes_enabled = enabled;
        self
    }

    pub fn model_request_budget_writes_enabled(&self) -> bool {
        crate::rules::budget_sub_rollout_enabled(
            self.model_budget_writes_enabled,
            self.model_request_budget_writes_enabled,
        )
    }

    /// Cloud spend fields need a later reader baseline than the foundation.
    // formal: no decision — Store the supplied cloud-spend rollout flag.
    pub fn with_platform_spend_writes_enabled(mut self, enabled: bool) -> Self {
        self.platform_spend_writes_enabled = enabled;
        self
    }

    pub fn platform_spend_writes_enabled(&self) -> bool {
        crate::rules::budget_sub_rollout_enabled(
            self.model_budget_writes_enabled,
            self.platform_spend_writes_enabled,
        )
    }

    // formal: no decision — Store the supplied owner time-zone catalogue flag.
    pub fn with_owner_day_timezone_catalog_enabled(mut self, enabled: bool) -> Self {
        self.owner_day_timezone_catalog_enabled = enabled;
        self
    }

    pub fn owner_day_timezones(&self) -> Option<&'static [String]> {
        self.owner_day_timezone_catalog_enabled
            .then(crate::budget::owner_day_timezones)
    }

    /// Read policy for another application service, without opening an
    /// unauthenticated operator entry point.
    pub async fn current(&self) -> Result<StoredPlatformSettings, CoreError> {
        self.store.read().await.map_err(store_failed)
    }

    pub async fn read(&self, caller: &Caller) -> Result<StoredPlatformSettings, CoreError> {
        caller.require(Capability::ConfigurePlatform)?;
        let stored = self.current().await?;
        let audit = activity(
            caller,
            ActivityAction::Read,
            SETTINGS_TARGET,
            stored.revision,
            None,
        );
        self.record(&audit).await?;
        Ok(stored)
    }

    pub async fn configure_platform(
        &self,
        caller: &Caller,
        expected_revision: u64,
        settings: &PlatformSettings,
    ) -> Result<StoredPlatformSettings, CoreError> {
        caller.require(Capability::ConfigurePlatform)?;
        self.check_budget_writes(settings)?;
        let current = self.current().await?;
        self.commit_settings(caller, expected_revision, current, settings.clone())
            .await
    }

    /// Merge an operator edit against the same revision used for validation and attribution.
    pub async fn edit_platform<E: From<CoreError>>(
        &self,
        caller: &Caller,
        expected_revision: u64,
        merge: impl FnOnce(&PlatformSettings) -> Result<PlatformSettings, E>,
    ) -> Result<StoredPlatformSettings, E> {
        caller.require(Capability::ConfigurePlatform)?;
        let current = self.current().await?;
        crate::rules::settings_edit_revision(current.revision, expected_revision).map_err(
            |(expected, actual)| store_failed(StoreError::RevisionConflict { expected, actual }),
        )?;
        let settings = merge(&current.settings)?;
        self.check_budget_writes(&settings)?;
        Ok(self
            .commit_settings(caller, expected_revision, current, settings)
            .await?)
    }

    fn check_budget_writes(&self, settings: &PlatformSettings) -> Result<(), CoreError> {
        let budget = &settings.model_budget;
        crate::rules::admit_budget_write(
            self.model_budget_writes_enabled,
            self.model_request_budget_writes_enabled,
            self.platform_spend_writes_enabled,
            !budget.is_empty_disabled(),
            !budget.request_models.is_empty(),
            budget
                .platform
                .as_ref()
                .is_some_and(|platform| platform.cloud.is_some()),
            CoreError::ModelBudgetWritesUnavailable,
        )
    }

    async fn commit_settings(
        &self,
        caller: &Caller,
        expected_revision: u64,
        current: StoredPlatformSettings,
        mut effective: PlatformSettings,
    ) -> Result<StoredPlatformSettings, CoreError> {
        use crate::rules::{inactivity_grace, GraceUpdate};
        effective.inactivity.grace_started_at = match inactivity_grace(
            current.settings.inactivity.auto_pause_enabled,
            current.settings.inactivity.pause_after_seconds,
            effective.inactivity.auto_pause_enabled,
            effective.inactivity.pause_after_seconds,
            current.settings.inactivity.grace_started_at.is_some(),
        ) {
            GraceUpdate::Clear => None,
            GraceUpdate::Start => Some(crate::now_rfc3339()),
            GraceUpdate::Preserve => current.settings.inactivity.grace_started_at.clone(),
        };
        effective.validate()?;
        crate::rules::settings_edit_revision(current.revision, expected_revision).map_err(
            |(expected, actual)| store_failed(StoreError::RevisionConflict { expected, actual }),
        )?;
        let changes = changes::changes(&current, &effective, caller);
        let audit = activity(
            caller,
            ActivityAction::Configure,
            SETTINGS_TARGET,
            crate::rules::change_revision(expected_revision),
            Some((DetailKey::Setting, SETTINGS_TARGET)),
        );
        self.store
            .replace_audited(expected_revision, &effective, &changes, &audit)
            .await
            .map_err(mutation_failed)
    }

    pub async fn pause_triggers(
        &self,
        caller: &Caller,
    ) -> Result<StoredPlatformSettings, CoreError> {
        caller.require(Capability::ConfigurePlatform)?;
        self.set_trigger_pause(caller, true).await
    }

    pub async fn resume_triggers(
        &self,
        caller: &Caller,
    ) -> Result<StoredPlatformSettings, CoreError> {
        caller.require(Capability::ConfigurePlatform)?;
        self.set_trigger_pause(caller, false).await
    }

    async fn set_trigger_pause(
        &self,
        caller: &Caller,
        paused: bool,
    ) -> Result<StoredPlatformSettings, CoreError> {
        for _ in 0..TRIGGER_CAS_ATTEMPTS {
            let current = self.current().await?;
            let plan = crate::rules::trigger_pause_audit(
                current.settings.triggers.orchestration_paused,
                paused,
                current.revision,
            );
            let audit = activity(
                caller,
                ActivityAction::Configure,
                TRIGGERS_TARGET,
                plan.revision,
                Some((DetailKey::Status, plan.status)),
            );
            if !plan.write {
                self.record(&audit).await?;
                return Ok(current);
            }
            let mut settings = current.settings.clone();
            settings.triggers.orchestration_paused = paused;
            let changes = changes::changes(&current, &settings, caller);
            match self
                .store
                .replace_audited(current.revision, &settings, &changes, &audit)
                .await
            {
                Ok(stored) => return Ok(stored),
                Err(StoreError::RevisionConflict { .. }) => continue,
                Err(error) => return Err(mutation_failed(error)),
            }
        }
        Err(CoreError::InvalidState(
            "platform settings kept changing while trigger orchestration was updated".into(),
        ))
    }

    async fn record(&self, audit: &ActivityRecord) -> Result<(), CoreError> {
        self.activity
            .record(audit)
            .await
            .map_err(|error| CoreError::RuntimeUnavailable(error.to_string()))
    }
}

fn activity(
    caller: &Caller,
    action: ActivityAction,
    target: &str,
    revision: u64,
    detail: Option<(DetailKey, &str)>,
) -> ActivityRecord {
    let mut record = ActivityRecord::new(action, ActivityOutcome::Succeeded)
        .by(caller.subject.clone())
        .on(ActivityTarget::Resource(target.into()));
    record
        .detail
        .record(DetailKey::Revision, revision.to_string());
    if let Some((key, value)) = detail {
        record.detail.record(key, value);
    }
    record
}

fn mutation_failed(error: StoreError) -> CoreError {
    match error {
        StoreError::ReferenceUnavailable(detail) => CoreError::InvalidRequest(detail),
        error => store_failed(error),
    }
}

fn store_failed(error: StoreError) -> CoreError {
    match error {
        StoreError::RevisionConflict { expected, actual } => CoreError::InvalidState(format!(
            "platform settings changed: expected revision {expected}, found {actual}"
        )),
        error => CoreError::RuntimeUnavailable(error.to_string()),
    }
}

#[cfg(test)]
mod tests;
