use super::*;
use crate::platform_service::{SandboxQuotaOverride, SandboxQuotaStore, MAX_OWNER_QUOTA_REVISION};
use crate::StoreError;

#[async_trait]
impl SandboxQuotaStore for InMemorySandboxStore {
    async fn read_quota(
        &self,
        owner: &SubjectId,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        Ok((
            self.lock()
                .domain
                .sandbox_quotas
                .get(owner)
                .copied()
                .unwrap_or_default(),
            None,
        ))
    }

    async fn change_quota(
        &self,
        owner: &SubjectId,
        expected_revision: u64,
        limit: Option<u16>,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        let mut state = self.lock();
        let actual = state
            .domain
            .sandbox_quotas
            .get(owner)
            .map_or(0, |q| q.revision);
        if actual != expected_revision {
            return Err(StoreError::RevisionConflict {
                expected: expected_revision,
                actual,
            });
        }
        if actual >= MAX_OWNER_QUOTA_REVISION {
            return Err(StoreError::Malformed(
                "Sandbox quota revision exhausted".into(),
            ));
        }
        let quota = SandboxQuotaOverride {
            revision: actual + 1,
            limit,
        };
        state.domain.sandbox_quotas.insert(owner.clone(), quota);
        Ok((quota, None))
    }
}

pub(super) fn read(
    store: &InMemorySandboxStore,
    owner: &SubjectId,
) -> Result<crate::sandbox::SandboxCapacitySnapshot, SandboxStoreError> {
    let state = store.lock();
    let mut counts: Vec<(SandboxStatus, u64)> = Vec::new();
    let mut retiring_released = 0;
    for sandbox in state
        .domain
        .sandboxes
        .values()
        .filter(|sandbox| &sandbox.owner == owner && sandbox.retired_at.is_none())
    {
        if sandbox.retirement_released_owner_slot() {
            retiring_released += 1;
            continue;
        }
        if let Some((_, count)) = counts
            .iter_mut()
            .find(|(status, _)| status == &sandbox.status)
        {
            *count += 1;
        } else {
            counts.push((sandbox.status, 1));
        }
    }
    Ok(crate::sandbox::SandboxCapacitySnapshot {
        counts,
        retiring_released,
        quota: state
            .domain
            .sandbox_quotas
            .get(owner)
            .copied()
            .unwrap_or_default(),
        public_owner_limit: None,
        observed_at: crate::now_rfc3339(),
    })
}
