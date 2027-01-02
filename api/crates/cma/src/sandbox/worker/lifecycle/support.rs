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
// formal: open — cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_agent_postimage and select_revive_publication_agent retain the exact Agent, outcome, sequence and error order. The Agent model transition and conversation validation decisions remain open. | sandbox::worker::lifecycle::reopen_owned::tests::retained_publication_keeps_fault_postimages_and_first_model_refusal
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
        retained_reopen_agent_postimage, select_revive_publication_agent, ReopenAgentPostimage,
        ReopenAgentPostimageStep, ReviveAgentPublicationState,
    };
    use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
    use layer2_core::sandbox::{AgentLogKind, TypedFailure};
    use layer3_adapter::wire::v4::{AgentFault, AgentReopenOutcome, Reopened};

    let positions = current_agents
        .iter()
        .map(|agent| (super::reopen_owned::agent_publication_position(agent), agent))
        .collect::<Vec<_>>();
    let route = retained_reopen_agent_postimage::<
        Agent,
        &Reopened,
        &AgentFault,
        SandboxLifecycleAgentMutation,
        layer2_core::sandbox::SandboxModelError,
    >;
    verified
        .outcomes()
        .iter()
        .map(|(position, outcome)| {
            let current = select_revive_publication_agent(position.publication_position(), &positions)
                .map(|current| {
                    (current, ReviveAgentPublicationState {
                        status: current.status,
                        active_turn: current.conversation.active_turn,
                        has_turn_timeout: current.conversation.turn_timeout.is_some(),
                        generation: current.conversation.runtime_generation,
                        revision: current.revision,
                        sequence: current.conversation.last_seq,
                    })
                });
            let outcome = match outcome {
                AgentReopenOutcome::Reopened(opened) => Ok(opened),
                AgentReopenOutcome::AgentFault(fault) => Err(fault),
            };
            let (applied, expected_revision, sequence, mut logs, from, to) =
                match route(ReopenAgentPostimage::Selected { current, generation, outcome, at }) {
                    ReopenAgentPostimageStep::Conflict => return Err(SandboxStoreError::Conflict),
                    ReopenAgentPostimageStep::Open {
                        current, expected_revision, at, receipt, generation, sequence, from, to,
                    } => {
                        let mut next = current.clone();
                        next.conversation.runtime_generation = Some(generation);
                        let logs = vec![AgentLogKind::ConversationOpened {
                            conversation_id: receipt.conversation_id.0.to_string(),
                            runtime_generation: generation,
                        }];
                        let applied = next.transition(to, at.to_owned(), None).map(|()| next);
                        (applied, expected_revision, sequence, logs, from, to)
                    }
                    ReopenAgentPostimageStep::Fail {
                        current, expected_revision, at, receipt, revision, sequence, from, to,
                    } => {
                        // Keep the original conversation and runtime generation on a fault.
                        let mut next = current.clone();
                        next.status = to;
                        next.failure = Some(TypedFailure {
                            class: receipt.code.clone(),
                            detail: receipt.detail.clone(),
                        });
                        next.revision = revision;
                        next.updated_at = at.to_owned();
                        (Ok(next), expected_revision, sequence, Vec::with_capacity(1), from, to)
                    }
                    _ => unreachable!("the retained Agent and its outcome were just selected"),
                };
            let (mut next, sequence) = match route(ReopenAgentPostimage::Applied(applied, sequence)) {
                ReopenAgentPostimageStep::SetSequence(agent, sequence) => (agent, sequence),
                ReopenAgentPostimageStep::Model(error) => return Err(model_error(error)),
                ReopenAgentPostimageStep::SequenceConflict => {
                    return Err(SandboxStoreError::SequenceConflict)
                }
                _ => unreachable!("the Agent model transition just completed"),
            };
            logs.push(AgentLogKind::StatusChanged { from, to });
            next.conversation.last_seq = sequence;
            let validation = next.validate_conversation();
            let material = SandboxLifecycleAgentMutation {
                expected_revision,
                agent: next,
                logs,
            };
            match route(ReopenAgentPostimage::Validated(validation, material)) {
                ReopenAgentPostimageStep::Publish(mutation) => Ok(mutation),
                ReopenAgentPostimageStep::Model(error) => Err(model_error(error)),
                _ => unreachable!("the Agent conversation was just validated"),
            }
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
    pub(in crate::sandbox) fn phase_b(self) -> PhaseBError {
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
