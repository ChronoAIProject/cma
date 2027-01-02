//! Qualify the exact Agent reservation before constructing its failed state.

use super::{
    rules::{
        prepared_agent_lease_matches, startup_child_admitted, startup_failure_class,
        startup_failure_route, startup_identity, StartupIdentity,
    },
    CreateStartup,
};
use crate::conversation_terminal_text::rules::next_sequence;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, AgentOrigin, Sandbox, SandboxOrigin, SandboxStoreError, TypedFailure,
};
use layer2_core::SubjectId;

pub use super::rules::STARTUP_UNCLAIMED;

// formal: core — Retain the original lifecycle key or derive the existing ingress key. | owned string and key library | startup_identity selects the exact source and derivation arguments. | create_rollback::rules::startup_identity
pub fn startup_operation_id(origin: &AgentOrigin, owner: &SubjectId, creation_key: &str) -> String {
    let lifecycle = match origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    match startup_identity(lifecycle, owner.as_str(), creation_key) {
        StartupIdentity::Recorded(id) => id.into(),
        StartupIdentity::Ingress { owner, route, key } => {
            layer2_core::DeterministicKeyTree::ingress_scope_key(owner, route, key)
        }
    }
}

// formal: core — Require the exact prepared Agent lease before any effect. | Layer 2 Agent and operation key types | prepared_agent_lease_matches checks the original key and lease observation. | create_rollback::rules::prepared_agent_lease_matches
pub fn matches_prepared_agent(agent: &layer2_core::sandbox::Agent, lease: &ActiveOpLease) -> bool {
    let expected = startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key);
    prepared_agent_lease_matches(&expected, &lease.observe())
}

impl CreateStartup {
    // formal: blocked — Settle the exact admitted startup child in first-message, work, Agent failure and sequence order. | Layer 2 Agent and FirstMessageRecord aggregates | Decided by create_rollback::rules::startup_child_admitted, create_rollback::rules::startup_failure_route, create_rollback::rules::startup_failure_class, cma_sandbox_domain::agent_transition::no_agent_runtime_effects, cma_sandbox_domain::first_message_validation::first_message_validation, cma_sandbox_domain::first_message_failure::first_message_startup_publication, cma_sandbox_domain::agent_transition::agent_work_settlement, cma_sandbox_domain::agent_transition::agent_failure_write and conversation_terminal_text::rules::next_sequence. | create_rollback::failed_child_preserves_first_message_agent_failure_and_sequence_precedence
    pub fn failed_child(
        &self,
        parent: &Sandbox,
        failure: &TypedFailure,
        at: &str,
    ) -> Result<layer2_core::sandbox::Agent, SandboxStoreError> {
        let agent = &self.agent;
        let parent_origin = match &parent.origin {
            SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
            _ => None,
        };
        let agent_origin = match &agent.origin {
            AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
            _ => None,
        };
        if !startup_child_admitted(
            (parent.id.as_str(), parent.owner.as_str(), parent_origin),
            (
                agent.sandbox_id.as_str(),
                agent.owner.as_str(),
                agent_origin,
            ),
            agent.status,
            matches_prepared_agent(agent, &self.lease),
            (
                agent.id.as_str(),
                self.receipt
                    .as_ref()
                    .map(|receipt| receipt.envelope.agent_id.as_str()),
                self.hold.is_some(),
            ),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let corrupt = |error: layer2_core::sandbox::SandboxModelError| {
            SandboxStoreError::Corrupt(error.to_string())
        };
        let mut failed = agent.clone();
        let mut reason = failure.clone();
        let route = startup_failure_route(
            parent.operation_lease().map(|lease| lease.op_kind),
            &self.lease.owner_member,
        );
        if let Some(class) = startup_failure_class(route, agent.has_no_runtime_effects())
            .map_err(|()| SandboxStoreError::Conflict)?
        {
            reason.class = class.into();
        }
        if let Some(first) = &mut failed.conversation.first_message {
            first.fail_startup(at.into()).map_err(corrupt)?;
        }
        failed.work.settle(at.into());
        failed.fail(reason, at.into()).map_err(corrupt)?;
        failed.conversation.last_seq = next_sequence(failed.conversation.last_seq)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        Ok(failed)
    }
}
