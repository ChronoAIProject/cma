//! Owner overrides are revisioned separately from the platform settings document.

use super::*;
use crate::SubjectId;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_quotas_spec.rs");

/// The largest revision that the JSON client can round-trip exactly.
pub const MAX_OWNER_QUOTA_REVISION: u64 = (1_u64 << 53) - 1;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SandboxQuotaOverride {
    pub revision: u64,
    pub limit: Option<u16>,
}

impl SandboxQuotaOverride {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_quota_rule(self, default, public_limit, result)))]
    pub fn effective_limit(self, default: u16, public_limit: Option<u16>) -> u16 {
        crate::rules::effective_quota(default, self.limit, public_limit)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerSandboxQuota {
    pub owner: SubjectId,
    pub revision: u64,
    pub default_limit: u16,
    pub override_limit: Option<u16>,
    pub effective_limit: u16,
}

#[async_trait::async_trait]
pub trait SandboxQuotaStore: Send + Sync {
    async fn read_quota(
        &self,
        owner: &SubjectId,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError>;

    /// Compare and set under the same owner fence as new Sandbox admission.
    /// Clearing a limit must preserve the new revision.
    async fn change_quota(
        &self,
        owner: &SubjectId,
        expected_revision: u64,
        limit: Option<u16>,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError>;
}

impl PlatformSettingsService {
    // formal: no decision — Store the supplied quota port as the service's quota store.
    pub fn with_sandbox_quotas(mut self, store: Arc<dyn SandboxQuotaStore>) -> Self {
        self.sandbox_quotas = Some(store);
        self
    }

    pub async fn sandbox_quota(
        &self,
        caller: &Caller,
        owner: SubjectId,
    ) -> Result<OwnerSandboxQuota, CoreError> {
        self.owner_quota(caller, owner, None).await
    }

    pub async fn change_sandbox_quota(
        &self,
        caller: &Caller,
        owner: SubjectId,
        expected_revision: u64,
        limit: Option<u16>,
    ) -> Result<OwnerSandboxQuota, CoreError> {
        self.owner_quota(caller, owner, Some((expected_revision, limit)))
            .await
    }

    async fn owner_quota(
        &self,
        caller: &Caller,
        owner: SubjectId,
        change: Option<(u64, Option<u16>)>,
    ) -> Result<OwnerSandboxQuota, CoreError> {
        caller.require(Capability::ConfigurePlatform)?;
        let id = owner.as_str();
        if id.is_empty() || id.len() > 256 || id.trim() != id || id.chars().any(char::is_control) {
            return Err(CoreError::InvalidRequest("Invalid owner ID.".into()));
        }
        if change.is_some_and(|(revision, _)| revision >= MAX_OWNER_QUOTA_REVISION) {
            return Err(CoreError::InvalidRequest("Invalid quota revision.".into()));
        }
        let store = self
            .sandbox_quotas
            .as_ref()
            .ok_or_else(|| CoreError::RuntimeUnavailable("Sandbox quotas unavailable".into()))?;
        let default_limit =
            u16::try_from(self.current().await?.settings.limits.max_sandboxes_per_user)
                .map_err(|_| CoreError::RuntimeUnavailable("Invalid Sandbox limit".into()))?;
        let (quota, public_limit) = match change {
            Some((expected, limit)) => store.change_quota(&owner, expected, limit).await,
            None => store.read_quota(&owner).await,
        }
        .map_err(store_failed)?;
        let action = if change.is_some() {
            ActivityAction::Configure
        } else {
            ActivityAction::Read
        };
        let mut record = ActivityRecord::new(action, ActivityOutcome::Succeeded)
            .by(caller.subject.clone())
            .on(ActivityTarget::Subject(owner.clone()));
        record.detail.record(DetailKey::Setting, "sandbox_quota");
        record
            .detail
            .record(DetailKey::Revision, quota.revision.to_string());
        record.detail.record(
            DetailKey::Limit,
            quota
                .limit
                .map_or_else(|| "default".into(), |limit| limit.to_string()),
        );
        self.activity
            .record(&record)
            .await
            .map_err(|error| CoreError::RuntimeUnavailable(error.to_string()))?;
        Ok(OwnerSandboxQuota {
            owner,
            revision: quota.revision,
            default_limit,
            override_limit: quota.limit,
            effective_limit: quota.effective_limit(default_limit, public_limit),
        })
    }
}
