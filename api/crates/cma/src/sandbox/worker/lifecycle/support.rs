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
            if agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS {
                return Err(SandboxStoreError::Corrupt(
                    "sandbox has too many lifecycle agents".into(),
                ));
            }
            let Some(next) = page.next else {
                break;
            };
            cursor = Some(next);
        }
        if agents
            .iter()
            .any(|agent| agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner)
        {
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

/// Prepare every slot outcome before the parent, Agent logs, command
/// settlement, and exact tombstone acknowledgement commit together.
pub(in crate::sandbox) fn retained_reopen_agent_mutations(
    verified: &super::publish_active::VerifiedRetainedReopen,
    current_agents: &[layer2_core::sandbox::Agent],
    generation: u64,
    at: &str,
) -> std::result::Result<
    Vec<layer2_core::sandbox::store::SandboxLifecycleAgentMutation>,
    layer2_core::sandbox::store::SandboxStoreError,
> {
    use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, TypedFailure};
    use layer3_adapter::wire::v4::AgentReopenOutcome;

    verified
        .outcomes()
        .iter()
        .map(|(position, outcome)| {
            let current = current_agents
                .iter()
                .find(|agent| agent.id == position.id)
                .filter(|agent| position.matches(agent))
                .ok_or(SandboxStoreError::Conflict)?;
            let previous_generation = current
                .conversation
                .runtime_generation
                .filter(|previous| *previous > 0)
                .ok_or(SandboxStoreError::Conflict)?;
            if current.status != AgentStatus::Paused
                || current.conversation.active_turn.is_some()
                || current.conversation.turn_timeout.is_some()
            {
                return Err(SandboxStoreError::Conflict);
            }
            // Agent restarts advance conversation.runtime_generation independently of
            // Sandbox provision_generation, so reopen must strictly advance past the
            // prior conversation generation while staying at least at the new boot's generation.
            let conversation_generation = previous_generation
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?
                .max(generation);

            let mut next = current.clone();
            let mut logs = Vec::with_capacity(2);
            match outcome {
                AgentReopenOutcome::Reopened(opened) => {
                    next.conversation.runtime_generation = Some(conversation_generation);
                    logs.push(AgentLogKind::ConversationOpened {
                        conversation_id: opened.conversation_id.0.to_string(),
                        runtime_generation: conversation_generation,
                    });
                    next.transition(AgentStatus::Ready, at.to_owned(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                }
                AgentReopenOutcome::AgentFault(fault) => {
                    // The failed slot keeps its original conversation and
                    // does not claim the replacement generation.
                    next.status = AgentStatus::Failed;
                    next.failure = Some(TypedFailure {
                        class: fault.code.clone(),
                        detail: fault.detail.clone(),
                    });
                    next.revision = next
                        .revision
                        .checked_add(1)
                        .ok_or(SandboxStoreError::Conflict)?;
                    next.updated_at = at.to_owned();
                }
            }
            logs.push(AgentLogKind::StatusChanged {
                from: current.status,
                to: next.status,
            });
            next.conversation.last_seq = next
                .conversation
                .last_seq
                .checked_add(logs.len() as u64)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            next.validate_conversation()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(SandboxLifecycleAgentMutation {
                expected_revision: current.revision,
                agent: next,
                logs,
            })
        })
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RetainedEffectError {
    #[error("retained operation lost custody")]
    CustodyLost,
    #[error(transparent)]
    Adapter(#[from] AdapterError),
}

impl RetainedEffectError {
    pub(super) fn phase_b(self, checks_spending: bool) -> PhaseBError {
        match self {
            Self::CustodyLost => PhaseBError::CustodyLost,
            Self::Adapter(error) => retained_phase_b_error(error, checks_spending),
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

pub(in crate::sandbox) fn retained_phase_b_error(
    error: AdapterError,
    checks_spending: bool,
) -> PhaseBError {
    match error {
        AdapterError::StaleFence { .. } => PhaseBError::CustodyLost,
        AdapterError::RuntimePodAuthorityLost if checks_spending => PhaseBError::CustodyLost,
        AdapterError::Unavailable(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::TransactionCleanupCapacityExhausted => {
            PhaseBError::RetryAfter(std::time::Duration::from_secs(1))
        }
        _ => PhaseBError::Fatal,
    }
}

pub(in crate::sandbox) fn spending_phase_b_error(
    error: crate::sandbox::funding::FundingError,
) -> PhaseBError {
    match error {
        crate::sandbox::funding::FundingError::Unfunded(_) => PhaseBError::Fatal,
        _ => PhaseBError::RetryAfter(std::time::Duration::from_secs(1)),
    }
}
