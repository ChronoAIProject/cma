//! Qualify the exact Agent reservation before constructing its failed state.

use super::{
    rules::{
        prepared_agent_lease_matches, startup_identity, startup_lineage_matches,
        startup_receipt_matches, StartupIdentity,
    },
    CreateStartup,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    AgentOrigin, Sandbox, SandboxOrigin, SandboxStoreError, TypedFailure,
};
use layer2_core::SubjectId;

// Admission can happen on a member that does not own the parent's shard.
// An initial claim fills this vacancy under fence 1. A takeover after an
// actual dispatch must advance the fence.
pub const STARTUP_UNCLAIMED: &str = "unclaimed";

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
    // formal: open — Qualify the exact starting Agent and build its failure without changing the original child settlement order. | create_rollback::failed_child_retains_startup_lineage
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
        if !startup_lineage_matches(
            (parent.id.as_str(), parent.owner.as_str(), parent_origin),
            (
                agent.sandbox_id.as_str(),
                agent.owner.as_str(),
                agent_origin,
            ),
            agent.status,
        ) || !matches_prepared_agent(agent, &self.lease)
            || !startup_receipt_matches(
                agent.id.as_str(),
                self.receipt
                    .as_ref()
                    .map(|receipt| receipt.envelope.agent_id.as_str()),
                self.hold.is_some(),
            )
        {
            return Err(SandboxStoreError::Conflict);
        }
        let corrupt = |error: layer2_core::sandbox::SandboxModelError| {
            SandboxStoreError::Corrupt(error.to_string())
        };
        let mut failed = agent.clone();
        let mut reason = failure.clone();
        if parent
            .operation_lease()
            .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
        {
            if self.lease.owner_member != STARTUP_UNCLAIMED || !agent.has_no_runtime_effects() {
                return Err(SandboxStoreError::Conflict);
            }
            reason.class = "agent_parent_failed".into();
        }
        if let Some(first) = &mut failed.conversation.first_message {
            first.fail_startup(at.into()).map_err(corrupt)?;
        }
        failed.work.settle(at.into());
        failed.fail(reason, at.into()).map_err(corrupt)?;
        failed.conversation.last_seq = failed
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        Ok(failed)
    }
}
