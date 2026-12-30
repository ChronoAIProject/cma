//! Owner overrides are revisioned separately from the platform settings document.

use super::*;
use crate::SubjectId;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_quotas_spec.rs");

/// The largest revision that the JSON client can round-trip exactly.
pub use crate::rules::MAX_OWNER_QUOTA_REVISION;
use crate::rules::{
    owner_quota_default, owner_quota_operation, owner_quota_preflight, OwnerQuotaOperation,
    OwnerQuotaRefusal,
};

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
        let store = owner_quota_preflight(
            owner.as_str(),
            change.map(|(revision, _)| revision),
            self.sandbox_quotas.as_ref(),
        )
        .map_err(|refusal| match refusal {
            OwnerQuotaRefusal::InvalidOwner => {
                CoreError::InvalidRequest("Invalid owner ID.".into())
            }
            OwnerQuotaRefusal::InvalidRevision => {
                CoreError::InvalidRequest("Invalid quota revision.".into())
            }
            OwnerQuotaRefusal::StoreUnavailable => {
                CoreError::RuntimeUnavailable("Sandbox quotas unavailable".into())
            }
        })?;
        let default_limit =
            owner_quota_default(self.current().await?.settings.limits.max_sandboxes_per_user)
                .map_err(|message| CoreError::RuntimeUnavailable(message.into()))?;
        let (result, action) = match owner_quota_operation(change) {
            OwnerQuotaOperation::Change { revision, limit } => (
                store.change_quota(&owner, revision, limit).await,
                ActivityAction::Configure,
            ),
            OwnerQuotaOperation::Read => (store.read_quota(&owner).await, ActivityAction::Read),
        };
        let (quota, public_limit) = result.map_err(store_failed)?;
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
