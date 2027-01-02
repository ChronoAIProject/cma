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
// formal: open — The exact first Agent position and receipt plan are checked; model postimage validation and the whole mutation roster still need their contracts.
pub(in crate::sandbox) fn retained_reopen_agent_mutations(
    verified: &super::publish_active::VerifiedRetainedReopen,
    current_agents: &[layer2_core::sandbox::Agent],
    generation: u64,
    at: &str,
) -> std::result::Result<
    Vec<layer2_core::sandbox::store::SandboxLifecycleAgentMutation>,
    layer2_core::sandbox::store::SandboxStoreError,
> {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_agent_publication, select_revive_publication_agent, ReviveAgentPublication,
        ReviveAgentPublicationState,
    };
    use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, TypedFailure};
    use layer3_adapter::wire::v4::AgentReopenOutcome;

    let positions = current_agents
        .iter()
        .map(|agent| (super::reopen_owned::agent_publication_position(agent), agent))
        .collect::<Vec<_>>();
    verified
        .outcomes()
        .iter()
        .map(|(position, outcome)| {
            let current = select_revive_publication_agent(position.publication_position(), &positions)
                .ok_or(SandboxStoreError::Conflict)?;
            let outcome = match outcome {
                AgentReopenOutcome::Reopened(opened) => Ok(opened),
                AgentReopenOutcome::AgentFault(fault) => Err(fault),
            };
            let plan = revive_agent_publication(
                ReviveAgentPublicationState {
                    status: current.status,
                    active_turn: current.conversation.active_turn,
                    has_turn_timeout: current.conversation.turn_timeout.is_some(),
                    generation: current.conversation.runtime_generation,
                    revision: current.revision,
                    sequence: current.conversation.last_seq,
                },
                generation,
                outcome,
            );
            let mut next = current.clone();
            let mut logs = Vec::with_capacity(2);
            let sequence = match plan {
                ReviveAgentPublication::Conflict => return Err(SandboxStoreError::Conflict),
                ReviveAgentPublication::Opened {
                    receipt: opened,
                    generation: conversation_generation,
                    sequence,
                } => {
                    next.conversation.runtime_generation = Some(conversation_generation);
                    logs.push(AgentLogKind::ConversationOpened {
                        conversation_id: opened.conversation_id.0.to_string(),
                        runtime_generation: conversation_generation,
                    });
                    next.transition(AgentStatus::Ready, at.to_owned(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    sequence
                }
                ReviveAgentPublication::Fault { receipt: fault, revision, sequence } => {
                    // The failed slot keeps its original conversation and
                    // does not claim the replacement generation.
                    next.status = AgentStatus::Failed;
                    next.failure = Some(TypedFailure {
                        class: fault.code.clone(),
                        detail: fault.detail.clone(),
                    });
                    next.revision = revision;
                    next.updated_at = at.to_owned();
                    sequence
                }
            };
            logs.push(AgentLogKind::StatusChanged {
                from: current.status,
                to: next.status,
            });
            next.conversation.last_seq = sequence.ok_or(SandboxStoreError::SequenceConflict)?;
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
