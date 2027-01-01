//! The program's side of the Agent ownership store.

use super::sandbox_mongo::MongoSandboxStore;
use super::transaction_terminal::{AdmittedTransaction, GuardedSession};
pub(super) use cma_operation_runner::agent_ownership::incarnation::terminated_incarnation_filter;
pub(crate) use cma_operation_runner::agent_ownership::member_admission as admission;
use cma_operation_runner::agent_ownership::{
    records,
    store::{self, effects},
};
#[cfg(test)]
use layer2_core::agent_ownership::OwnershipStore;
use layer2_core::agent_ownership::{Member, Membership, OwnershipError, OwnershipLease};
use layer2_core::sandbox::{
    store::{SandboxCheckpointMutation, SandboxLifecycleMutation, SandboxStoreError},
    Agent, AgentLogKind,
};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};
use std::sync::Arc;
use tokio::time::Instant;

#[cfg(test)]
mod member_gate;
mod program_port;
#[cfg(test)]
use futures_util::TryStreamExt;

#[cfg(test)]
mod binding_diagnostics {
    use super::super::work_schema::require;
    use super::program_port::MAX_HOLDS;
    use super::*;
    use cma_operation_runner::agent_ownership::store::member_view::observed_owners;
    use layer2_core::binding_diagnostics::{MAX_HOLDS_PER_REPORTER, MAX_REPORTERS};
    use layer2_core::SubjectId;

    mod tests {
        include!("binding_diagnostics_tests.rs");
    }
}
#[cfg(feature = "qualification-hooks")]
mod qualification;
pub(in crate::store) use effects::WORK_EPOCH;
#[cfg(feature = "qualification-hooks")]
pub(crate) use qualification::prepare_qualification_renewal;
pub(crate) use store::active_member;
pub(in crate::store) use store::MEMBERS;
pub(super) use store::OWNERS;

pub(crate) type MongoAgentOwnership =
    store::MongoAgentOwnership<program_port::OwnershipStoreSession>;
pub(crate) type FenceError = store::FenceError<SandboxStoreError>;
pub(in crate::store) type ObservedFenceError = store::ObservedFenceError<SandboxStoreError>;
pub(in crate::store) type CapturedFenceError = effects::CapturedFenceError<SandboxStoreError>;

pub(super) fn member_from(row: &Document) -> Result<Member, OwnershipError> {
    records::member_from(row, super::sandbox_mongo::require_version)
}

pub(super) fn owner_from(row: &Document) -> Result<OwnershipLease, OwnershipError> {
    records::owner_from(row, super::sandbox_mongo::require_version)
}

impl MongoSandboxStore {
    fn member_admission(&self) -> Option<&admission::MemberAdmission> {
        self.agent_ownership
            .as_deref()
            .and_then(MongoAgentOwnership::member_admission)
    }

    pub(in crate::store) fn reopened_fence_members(
        &self,
        mutation: &SandboxLifecycleMutation,
    ) -> Vec<String> {
        effects::captured_members(self.member_admission(), opened_agents(mutation))
    }

    pub(in crate::store) fn checkpoint_fence_members(
        &self,
        mutation: &SandboxCheckpointMutation,
    ) -> Vec<String> {
        effects::captured_members(self.member_admission(), live_agents(mutation))
    }

    pub(in crate::store) async fn fence_reopened_owners(
        &self,
        mutation: &SandboxLifecycleMutation,
        session: &mut ClientSession,
    ) -> Result<(), CapturedFenceError> {
        effects::fence_captured(
            self.agent_ownership.as_deref(),
            opened_agents(mutation),
            session,
        )
        .await
    }

    pub(in crate::store) async fn fence_checkpoint_owners(
        &self,
        mutation: &SandboxCheckpointMutation,
        session: &mut ClientSession,
    ) -> Result<(), CapturedFenceError> {
        effects::fence_captured(
            self.agent_ownership.as_deref(),
            live_agents(mutation),
            session,
        )
        .await
    }

    pub(crate) fn agent_manager_instance(&self) -> Option<&str> {
        self.agent_manager_instance.as_deref()
    }

    pub(in crate::store) fn admitted_owner_member(&self, agent_id: &AgentId) -> Option<String> {
        effects::effect_member(self.member_admission(), Some(agent_id))
    }

    pub(in crate::store) fn admitted_current_owner_member(&self) -> Option<String> {
        effects::effect_member(self.member_admission(), None)
    }

    pub(in crate::store) async fn open_admitted_session(
        &self,
        member: Option<&str>,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), admission::AdmittedOpenError> {
        admission::admit_session(
            &self.client,
            self.member_admission(),
            member,
            deadline,
            operation,
        )
        .await
    }

    pub(in crate::store) async fn open_admitted_session_for_members(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), admission::AdmittedOpenError> {
        admission::admit_session_members(
            &self.client,
            self.member_admission(),
            members,
            deadline,
            operation,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn enable_agent_ownership(
        self,
        instance: String,
    ) -> Result<Self, OwnershipError> {
        MongoAgentOwnership::prepare_schema(&self.client.database(&self.agents.namespace().db))
            .await?;
        self.enable_agent_ownership_with_admission(instance, false)
            .await
    }

    pub(crate) async fn enable_agent_ownership_with_admission(
        mut self,
        instance: String,
        member_write_admission: bool,
    ) -> Result<Self, OwnershipError> {
        let mut ownership =
            MongoAgentOwnership::open_existing(&self.client, &self.agents.namespace().db)?;
        ownership.startup_document_containment = self.startup_document_containment;
        ownership.heartbeat_client = self.heartbeat_client.take();
        if member_write_admission {
            ownership.admission = Some(Arc::new(admission::MemberAdmission::new(instance.clone())));
        }
        self.agent_ownership = Some(Arc::new(ownership));
        self.agent_manager_instance = Some(instance);
        Ok(self)
    }

    pub(in crate::store) async fn fence_agent_effect_transaction(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        effects::fence_effect(
            self.agent_ownership.as_deref(),
            id,
            session,
            FenceError::Driver,
        )
        .await
    }

    pub(in crate::store) async fn fence_agent_effect_observed(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), ObservedFenceError> {
        effects::fence_effect(
            self.agent_ownership.as_deref(),
            id,
            session,
            ObservedFenceError::Read,
        )
        .await
    }

    pub(in crate::store) async fn require_agent_owner_in_session(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        effects::require_effect_owner(self.agent_ownership.as_deref(), id, session).await
    }

    pub(in crate::store) async fn verify_agent_owner_in_session(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        effects::verify_effect_owner(self.agent_ownership.as_deref(), id, session).await
    }

    pub(in crate::store) fn agent_work_owner_fields(
        &self,
        id: &AgentId,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        effects::stamp_work_owner(self.agent_ownership.as_deref(), id, fields)
    }

    pub(in crate::store) async fn recover_agent_work_owner(
        &self,
        agent: &mut Agent,
    ) -> Result<(), SandboxStoreError> {
        let revision = agent.revision as i64;
        let ownership = self.agent_ownership.as_deref();
        if !effects::keeps_work_claim(ownership, &self.agents, &agent.id, revision).await? {
            agent.work.lease = None;
        }
        Ok(())
    }
}

/// The Agents whose conversation this change opens.
fn opened_agents(mutation: &SandboxLifecycleMutation) -> impl Iterator<Item = &AgentId> + Send {
    mutation
        .agents
        .iter()
        .filter(|change| {
            change
                .logs
                .iter()
                .any(|log| matches!(log, AgentLogKind::ConversationOpened { .. }))
        })
        .map(|change| &change.agent.id)
}

/// The Agents whose live transport this checkpoint reads. An immutable exported
/// snapshot reads none.
fn live_agents(mutation: &SandboxCheckpointMutation) -> impl Iterator<Item = &AgentId> + Send {
    mutation
        .checkpoint
        .conversations
        .iter()
        .filter(|_| !mutation.nonblocking)
        .map(|conversation| &conversation.agent_id)
}

#[cfg(test)]
use {
    super::sandbox_mongo::{commit_transaction, is_transient, start_transaction, CommitOutcome},
    layer2_core::{
        agent_ownership::{
            HeartbeatError, LifecycleLeaseClaim, LifecycleResource, OwnershipFailure,
            OwnershipToken, DEFAULT_LEASE_MS, MEMBER_LEASE_MS, PROTOCOL_VERSION,
        },
        sandbox_shard_id,
    },
    mongodb::Client,
    records::{invalid, unavailable},
    store::{fence_write_error, known_aborted},
};

/// Fence once and keep the classification of callers without their own retry.
#[cfg(test)]
pub(crate) trait SingleFence {
    async fn fence_transaction(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError>;
}

#[cfg(test)]
impl SingleFence for MongoAgentOwnership {
    async fn fence_transaction(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        self.fence_transaction_typed(token, session)
            .await
            .map_err(FenceError::into_store)
    }
}

#[cfg(test)]
pub(crate) mod command_test_support;
#[cfg(test)]
mod fence_error_tests;
#[cfg(test)]
mod mongo_failure_containment_tests;
#[cfg(test)]
pub(crate) mod mongo_renewal_faults;
#[cfg(test)]
mod mongo_tests;
