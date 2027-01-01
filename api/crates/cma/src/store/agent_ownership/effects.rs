//! Ownership proof joins the same transaction as each transport-derived effect.
use super::super::sandbox_mongo::MongoSandboxStore;
use super::admission::MemberAdmission;
use super::*;
use layer2_core::agent_ownership::execution_owner;
use layer2_core::sandbox::store::SandboxStoreError;
use std::collections::BTreeSet;

pub(in crate::store) const WORK_EPOCH: &str = "agent_manager_work_epoch";

pub(in crate::store) enum CapturedFenceError {
    NeedMembers(Vec<String>),
    Fence(FenceError),
}

pub(super) async fn fence_captured_tokens(
    ownership: &MongoAgentOwnership,
    mut tokens: Vec<OwnershipToken>,
    session: &mut ClientSession,
) -> Result<(), CapturedFenceError> {
    tokens.sort_by(|left, right| {
        left.instance_id
            .cmp(&right.instance_id)
            .then_with(|| left.agent_id.cmp(&right.agent_id))
            .then_with(|| left.epoch.cmp(&right.epoch))
    });
    let missing: Vec<String> = tokens
        .iter()
        .filter(|token| {
            ownership.uses_member_admission(&token.instance_id)
                && !super::super::transaction_terminal::session_is_admitted_for(
                    session.id(),
                    &token.instance_id,
                )
        })
        .map(|token| token.instance_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !missing.is_empty() {
        return Err(CapturedFenceError::NeedMembers(missing));
    }
    // One member fence per captured group. The owner update still matches every
    // exact epoch, and a partial match aborts the entire caller transaction.
    for group in tokens.chunk_by(|a, b| a.instance_id == b.instance_id) {
        ownership
            .fence_transaction_observed(group, session)
            .await
            .map_err(ObservedFenceError::into_fence_error)
            .map_err(CapturedFenceError::Fence)?;
    }
    Ok(())
}

impl MongoSandboxStore {
    pub(in crate::store) fn reopened_fence_members(
        &self,
        mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
    ) -> Vec<String> {
        let Some(ownership) = self.agent_ownership.as_deref() else {
            return Vec::new();
        };
        let mut members = BTreeSet::new();
        for change in mutation.agents.iter().filter(|change| {
            change.logs.iter().any(|log| {
                matches!(
                    log,
                    layer2_core::sandbox::AgentLogKind::ConversationOpened { .. }
                )
            })
        }) {
            if let Some(token) = layer2_core::agent_ownership::observed_transport(&change.agent.id)
                .filter(|token| ownership.uses_member_admission(&token.instance_id))
            {
                members.insert(token.instance_id);
            }
        }
        members.into_iter().collect()
    }

    pub(in crate::store) fn checkpoint_fence_members(
        &self,
        mutation: &layer2_core::sandbox::store::SandboxCheckpointMutation,
    ) -> Vec<String> {
        let Some(ownership) = self.agent_ownership.as_deref() else {
            return Vec::new();
        };
        if mutation.nonblocking {
            return Vec::new();
        }
        let mut members = BTreeSet::new();
        for conversation in &mutation.checkpoint.conversations {
            if let Some(token) =
                layer2_core::agent_ownership::observed_transport(&conversation.agent_id)
                    .filter(|token| ownership.uses_member_admission(&token.instance_id))
            {
                members.insert(token.instance_id);
            }
        }
        members.into_iter().collect()
    }

    pub(in crate::store) async fn fence_reopened_owners(
        &self,
        mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
        session: &mut ClientSession,
    ) -> Result<(), CapturedFenceError> {
        let Some(ownership) = &self.agent_ownership else {
            return Ok(());
        };
        let mut tokens = Vec::new();
        for change in &mutation.agents {
            if change.logs.iter().any(|log| {
                matches!(
                    log,
                    layer2_core::sandbox::AgentLogKind::ConversationOpened { .. }
                )
            }) {
                let token = layer2_core::agent_ownership::observed_transport(&change.agent.id)
                    .ok_or(CapturedFenceError::Fence(FenceError::Domain(
                        SandboxStoreError::Conflict,
                    )))?;
                tokens.push(token);
            }
        }
        fence_captured_tokens(ownership, tokens, session).await
    }

    pub(in crate::store) async fn fence_checkpoint_owners(
        &self,
        mutation: &layer2_core::sandbox::store::SandboxCheckpointMutation,
        session: &mut ClientSession,
    ) -> Result<(), CapturedFenceError> {
        let Some(ownership) = &self.agent_ownership else {
            return Ok(());
        };
        // Immutable exported snapshots do not read a live Agent transport.
        if mutation.nonblocking {
            return Ok(());
        }
        let mut tokens = Vec::with_capacity(mutation.checkpoint.conversations.len());
        for conversation in &mutation.checkpoint.conversations {
            let token = layer2_core::agent_ownership::observed_transport(&conversation.agent_id)
                .ok_or(CapturedFenceError::Fence(FenceError::Domain(
                    SandboxStoreError::Conflict,
                )))?;
            tokens.push(token);
        }
        fence_captured_tokens(ownership, tokens, session).await
    }

    pub(crate) fn agent_manager_instance(&self) -> Option<&str> {
        self.agent_manager_instance.as_deref()
    }

    pub(in crate::store) fn admitted_owner_member(&self, agent_id: &AgentId) -> Option<String> {
        let ownership = self.agent_ownership.as_deref()?;
        let owner = execution_owner()?;
        (owner.agent_id == *agent_id
            && ownership.uses_member_admission(&owner.instance_id)
            && !ownership.local_effect(&owner.instance_id))
        .then_some(owner.instance_id)
    }

    pub(in crate::store) fn admitted_current_owner_member(&self) -> Option<String> {
        let ownership = self.agent_ownership.as_deref()?;
        let owner = execution_owner()?;
        (ownership.uses_member_admission(&owner.instance_id)
            && !ownership.local_effect(&owner.instance_id))
        .then_some(owner.instance_id)
    }

    /// The local permits for writes to member rows.
    pub(in crate::store) fn member_write_admission(&self) -> Option<&MemberAdmission> {
        let ownership = self.agent_ownership.as_deref();
        ownership.and_then(MongoAgentOwnership::member_admission)
    }

    pub(in crate::store) async fn open_admitted_session(
        &self,
        member: Option<&str>,
        deadline: tokio::time::Instant,
        operation: &'static str,
    ) -> Result<
        (
            crate::store::transaction_terminal::GuardedSession,
            Option<crate::store::transaction_terminal::AdmittedTransaction>,
        ),
        super::admission::AdmittedOpenError,
    > {
        super::admission::admit_session(
            &self.client,
            self.member_write_admission(),
            member,
            deadline,
            operation,
        )
        .await
    }

    pub(in crate::store) async fn open_admitted_session_for_members(
        &self,
        members: &[&str],
        deadline: tokio::time::Instant,
        operation: &'static str,
    ) -> Result<
        (
            crate::store::transaction_terminal::GuardedSession,
            Option<crate::store::transaction_terminal::AdmittedTransaction>,
        ),
        super::admission::AdmittedOpenError,
    > {
        super::admission::admit_session_members(
            &self.client,
            self.member_write_admission(),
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
            ownership.admission = Some(std::sync::Arc::new(
                super::admission::MemberAdmission::new(instance.clone()),
            ));
        }
        self.agent_ownership = Some(std::sync::Arc::new(ownership));
        self.agent_manager_instance = Some(instance);
        Ok(self)
    }

    pub(in crate::store) async fn fence_agent_effect_transaction(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        self.fence_agent_effect_observed(id, session)
            .await
            .map_err(ObservedFenceError::into_fence_error)
    }

    pub(in crate::store) async fn fence_agent_effect_observed(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), ObservedFenceError> {
        let Some(store) = &self.agent_ownership else {
            return Ok(());
        };
        let token = execution_owner()
            .filter(|owner| owner.agent_id == *id)
            .ok_or(ObservedFenceError::Fence(FenceError::Domain(
                SandboxStoreError::Conflict,
            )))?;
        store
            .fence_transaction_observed(std::slice::from_ref(&token), session)
            .await
    }

    /// An adoption snapshot requires the same Agent authority as publication.
    /// Its checks grant no permission to publish outside this transaction.
    pub(in crate::store) async fn require_agent_owner_in_session(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        let Some(store) = &self.agent_ownership else {
            return Ok(());
        };
        let authority = layer2_core::agent_ownership::execution_authority()
            .filter(|owner| owner.token.agent_id == *id && owner.is_current())
            .ok_or(FenceError::Domain(SandboxStoreError::Conflict))?;
        store.check_in_session(&authority.token, session).await
    }

    /// Revalidate the task's captured owner epoch inside a snapshot transaction
    /// without contending on the shared manager member write fence.
    pub(in crate::store) async fn verify_agent_owner_in_session(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        let Some(authority) = layer2_core::agent_ownership::execution_authority()
            .filter(|authority| authority.token.agent_id == *id)
        else {
            return Ok(());
        };
        if !authority.is_current() {
            return Err(FenceError::Domain(SandboxStoreError::Conflict));
        }
        let Some(ownership) = &self.agent_ownership else {
            return Ok(());
        };
        ownership.check_in_session(&authority.token, session).await
    }

    pub(in crate::store) fn agent_work_owner_fields(
        &self,
        id: &AgentId,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        if self.agent_ownership.is_some() {
            let token = execution_owner()
                .filter(|owner| owner.agent_id == *id)
                .ok_or(SandboxStoreError::Conflict)?;
            fields.insert(
                WORK_EPOCH,
                i64::try_from(token.epoch).map_err(|_| SandboxStoreError::Conflict)?,
            );
        }
        Ok(())
    }

    /// A successor must not wait for an old owner's 18-minute lifecycle claim.
    /// Persisting its new claim fences both owner epoch and Agent revision.
    pub(in crate::store) async fn recover_agent_work_owner(
        &self,
        agent: &mut layer2_core::sandbox::Agent,
    ) -> Result<(), SandboxStoreError> {
        let Some(store) = &self.agent_ownership else {
            return Ok(());
        };
        let token = execution_owner()
            .filter(|owner| owner.agent_id == agent.id)
            .ok_or(SandboxStoreError::Conflict)?;
        store.check(&token).await.map_err(effect_error)?;
        let row = self
            .agents
            .find_one(doc! {"_id": agent.id.as_str(), "revision": agent.revision as i64})
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::Conflict)?;
        if row.get_i64(WORK_EPOCH).ok() != i64::try_from(token.epoch).ok() {
            agent.work.lease = None;
        }
        Ok(())
    }
}

fn effect_error(error: OwnershipError) -> SandboxStoreError {
    match error {
        OwnershipError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
        _ => SandboxStoreError::Conflict,
    }
}

impl MongoAgentOwnership {
    pub(super) async fn check_in_session(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        let member = self
            .members
            .find_one(doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        if member.is_none() {
            return Err(FenceError::Domain(SandboxStoreError::Conflict));
        }
        let owner = self
            .owners
            .find_one(
                token_filter(token).map_err(|_| FenceError::Domain(SandboxStoreError::Conflict))?,
            )
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        if owner.is_none() {
            return Err(FenceError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }
}
