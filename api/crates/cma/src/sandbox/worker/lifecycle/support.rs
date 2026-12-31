use layer2_core::sandbox::store::{
    PageRequest, SandboxStore, SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use layer2_core::sandbox::{Agent, Sandbox};

use super::super::SandboxWorker;
use crate::sandbox::worker::fenced_timeout::PhaseBError;
use layer3_adapter::AdapterError;

impl SandboxWorker {
    pub(super) async fn lifecycle_agents(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let mut agents = Vec::new();
        let mut cursor = None;
        loop {
            let page = self
                .dependencies
                .store
                .sandbox_agents(
                    &sandbox.id,
                    &PageRequest::new(200, cursor).map_err(|_| SandboxStoreError::InvalidPage)?,
                )
                .await?;
            agents.extend(page.items);
            if !cma_sandbox_ops::worker::authority_rules::lifecycle_roster_fits(
                agents.len(),
                MAX_SANDBOX_LIFECYCLE_AGENTS,
            ) {
                return Err(SandboxStoreError::Corrupt(
                    "sandbox has too many lifecycle agents".into(),
                ));
            }
            let Some(next) = page.next else {
                break;
            };
            cursor = Some(next);
        }
        if agents.iter().any(|agent| {
            !cma_sandbox_ops::worker::authority_rules::claim_matches(
                agent.sandbox_id.as_str(),
                sandbox.id.as_str(),
                agent.owner.as_str(),
                sandbox.owner.as_str(),
            )
        }) {
            return Err(SandboxStoreError::Corrupt(
                "sandbox lifecycle agent lineage is inconsistent".into(),
            ));
        }
        Ok(agents)
    }

    pub(super) async fn lifecycle_state_matches(
        &self,
        expected: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        Ok(
            SandboxStore::get_sandbox(self.dependencies.store.as_ref(), &expected.id)
                .await?
                .is_some_and(|stored| {
                    layer2_core::sandbox::store::sandbox_content_matches(Some(&stored), expected)
                }),
        )
    }
}

pub(super) fn model_error(error: layer2_core::sandbox::SandboxModelError) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::reopen_publication::retained_reopen_agent_mutations;

#[derive(Debug, thiserror::Error)]
pub(crate) enum RetainedEffectError {
    #[error("retained operation lost custody")]
    CustodyLost,
    #[error(transparent)]
    Adapter(#[from] AdapterError),
}

impl RetainedEffectError {
    pub(super) fn phase_b(self) -> PhaseBError {
        match self {
            Self::CustodyLost => PhaseBError::CustodyLost,
            Self::Adapter(error) => retained_phase_b_error(error),
        }
    }
}

pub(super) fn retained_store_error(error: SandboxStoreError) -> RetainedEffectError {
    match error {
        SandboxStoreError::Conflict | SandboxStoreError::NotFound => {
            RetainedEffectError::CustodyLost
        }
        SandboxStoreError::Unavailable(message) => AdapterError::Unavailable(message).into(),
        other => AdapterError::Rejected(other.to_string()).into(),
    }
}

pub(super) fn retained_scope_error(error: PhaseBError) -> RetainedEffectError {
    match error {
        PhaseBError::CustodyLost => RetainedEffectError::CustodyLost,
        PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. } => {
            AdapterError::Unavailable("provider scope temporarily unavailable".into()).into()
        }
        PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry => {
            AdapterError::Rejected("provider scope refused".into()).into()
        }
        PhaseBError::RetainedRuntimeUnverified => {
            AdapterError::Rejected(SandboxStoreError::RetainedRuntimeUnverified.to_string()).into()
        }
    }
}

pub(super) fn retained_phase_b_error(error: AdapterError) -> PhaseBError {
    match error {
        AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
        AdapterError::Unavailable(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::TransactionCleanupCapacityExhausted => {
            PhaseBError::RetryAfter(std::time::Duration::from_secs(1))
        }
        _ => PhaseBError::Fatal,
    }
}
