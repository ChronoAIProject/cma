//! Connect the revocation service to the live owner checks and execution ledger.

use super::{execution::*, *};
use cma_access::revocation_status_rules::RevocationIntentView;
use cma_access::revocations::{
    EffectEvidence, FrozenRevocation, RevocationEffect, RevocationLedger, RevocationMember,
    RevocationRecord,
};
use layer3_adapter::resource_execution_protocol as wire;
use std::{collections::BTreeSet, sync::Arc};

pub use cma_access::revocations::RevocationStage;
pub type RevocationStatus = cma_access::revocations::RevocationStatus<ShareMutationReceipt>;

#[async_trait::async_trait]
pub trait ResourceRevocations: Send + Sync {
    async fn request(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        command: ShareCommand,
    ) -> ExecutionResult<RevocationStatus>;
    async fn status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        selector: &ResourceSelector,
        operation: &str,
    ) -> ExecutionResult<RevocationStatus>;
}

pub struct ResourceRevocationService(cma_access::revocations::ResourceRevocationService<Ledger>);

impl ResourceRevocationService {
    pub async fn new(
        access: ResourceAccessService,
        store: Arc<dyn ResourceExecutionStore>,
    ) -> ExecutionResult<Self> {
        let policy = ResourceExecutionPolicy::enforce(store.clone(), false).await?;
        Ok(Self(
            cma_access::revocations::ResourceRevocationService::new(Ledger {
                coordinator: ResourceExecutionCoordinator::new(access, policy),
                store,
            }),
        ))
    }
}

#[async_trait::async_trait]
impl ResourceRevocations for ResourceRevocationService {
    async fn request(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        command: ShareCommand,
    ) -> ExecutionResult<RevocationStatus> {
        self.0.request(context, credential, command).await
    }

    async fn status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        selector: &ResourceSelector,
        operation: &str,
    ) -> ExecutionResult<RevocationStatus> {
        self.0
            .status(context, credential, selector, operation)
            .await
    }
}

struct Ledger {
    coordinator: ResourceExecutionCoordinator,
    store: Arc<dyn ResourceExecutionStore>,
}

#[async_trait::async_trait]
impl RevocationLedger for Ledger {
    type Operation = RevocationOperationV1;
    type Member = ExecutionRecordV1;
    type Effect = EffectRecordV1;
    type Command = ShareCommand;

    async fn begin(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        command: Self::Command,
    ) -> ExecutionResult<Self::Operation> {
        self.coordinator
            .begin_revocation(context, credential, command)
            .await
    }

    async fn current(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        selector: &ResourceSelector,
        id: &wire::Digest,
    ) -> ExecutionResult<Self::Operation> {
        self.coordinator
            .revocation_status(context, credential, selector, id)
            .await
    }

    async fn frozen_members(
        &self,
        id: &wire::Digest,
        after: u32,
        limit: u32,
    ) -> ExecutionResult<Vec<Self::Member>> {
        self.store.frozen_members(id, after, limit).await
    }

    async fn effects_for(
        &self,
        registration: &wire::Digest,
        after: u32,
        limit: u32,
    ) -> ExecutionResult<Vec<Self::Effect>> {
        self.store.effects_for(registration, after, limit).await
    }
}

impl RevocationRecord for RevocationOperationV1 {
    type Receipt = ShareMutationReceipt;

    fn frozen(&self) -> FrozenRevocation<'_, RevocationIntentView<'_>> {
        FrozenRevocation {
            intent: intent_view(&self.intent),
            key: &self.key,
            epoch: self.epoch,
            members: self.frozen_members,
            frozen_at_unix_ms: self.frozen_at_unix_ms,
            deadline_unix_ms: self.deadline_unix_ms,
        }
    }
    fn selector(&self) -> &ResourceSelector {
        &self.intent.selector
    }
    fn expected_revision(&self) -> u64 {
        self.intent.expected_share_revision
    }
    fn erased_ordinals(&self) -> &BTreeSet<u32> {
        &self.erased_ordinals
    }
    fn receipt(&self) -> Option<&Self::Receipt> {
        match &self.phase {
            RevocationPhaseV1::Effective { receipt } => Some(receipt),
            RevocationPhaseV1::Pending => None,
        }
    }
    fn validate(&self) -> ExecutionResult<()> {
        self.validate()
    }
    fn deadline_exceeded_at(&self, unix_ms: u64) -> ExecutionResult<bool> {
        self.deadline_exceeded_at(unix_ms)
    }
}

/// Project every persisted intent field without interpreting or normalizing it.
fn intent_view(intent: &RevocationIntentV1) -> RevocationIntentView<'_> {
    let RevocationIntentV1 {
        selector,
        owner,
        actor,
        key_sha256,
        change,
        expected_share_revision,
        sandbox_id,
        sandbox_created_at,
        ancestry,
        original_policy_revision,
        proposed_id,
        requested_at,
        fingerprint,
    } = intent;
    let selector = match selector {
        ResourceSelector::Agent { agent_id } => (0, agent_id.as_str()),
        ResourceSelector::Sandbox { sandbox_id } => (1, sandbox_id.as_str()),
    };
    let owner = match owner {
        ResourceOwner::Person { subject } => (0, subject.as_str()),
        ResourceOwner::Organization { subject } => (1, subject.as_str()),
    };
    let (actor_kind, actor_fields) = match actor {
        ResourceActor::Human { subject } => (0, [Some(subject.as_str()), None, None, None, None]),
        ResourceActor::Api {
            subject,
            delegation_id,
        } => (
            1,
            [
                Some(subject.as_str()),
                delegation_id.as_deref(),
                None,
                None,
                None,
            ],
        ),
        ResourceActor::Trigger { subject, launch_id } => (
            2,
            [
                Some(subject.as_str()),
                Some(launch_id.as_str()),
                None,
                None,
                None,
            ],
        ),
        ResourceActor::Channel {
            bridge_id,
            grant_id,
            platform,
            chat_id,
            sender_id,
        } => (
            3,
            [
                Some(bridge_id.as_str()),
                Some(grant_id.as_str()),
                Some(platform.as_str()),
                Some(chat_id.as_str()),
                Some(sender_id.as_str()),
            ],
        ),
    };
    let (change_kind, change_fields, mode, audience) = match change {
        ShareChange::Create {
            target_org_id,
            mode,
        } => (
            0,
            [Some(target_org_id.as_str()), None, None],
            Some(*mode),
            None,
        ),
        ShareChange::CreateLink {
            audience,
            mode,
            token_sha256,
        } => (
            1,
            [Some(token_sha256.as_str()), None, None],
            Some(*mode),
            Some(audience),
        ),
        ShareChange::RedeemLink {
            share_id,
            token_sha256,
            subject,
        } => (
            2,
            [
                Some(share_id.as_str()),
                Some(token_sha256.as_str()),
                Some(subject.as_str()),
            ],
            None,
            None,
        ),
        ShareChange::SetMode { share_id, mode } => {
            (3, [Some(share_id.as_str()), None, None], Some(*mode), None)
        }
        ShareChange::Revoke { share_id } => (4, [Some(share_id.as_str()), None, None], None, None),
    };
    let change_mode = mode.map(|mode| match mode {
        ShareMode::View => 0,
        ShareMode::ViewWrite => 1,
        ShareMode::OrgRoles => 2,
    });
    let (audience_kind, audience_org, audience_users) = match audience {
        None => (None, None, Vec::new()),
        Some(AgentShareAudience::Public) => (Some(0), None, Vec::new()),
        Some(AgentShareAudience::Organization { organization_id }) => {
            (Some(1), Some(organization_id.as_str()), Vec::new())
        }
        Some(AgentShareAudience::Users { subjects }) => (
            Some(2),
            None,
            subjects.iter().map(|subject| subject.as_str()).collect(),
        ),
    };
    RevocationIntentView {
        selector,
        owner,
        actor_kind,
        actor_fields,
        key_sha256: key_sha256.as_str(),
        change_kind,
        change_fields,
        change_mode,
        audience_kind,
        audience_org,
        audience_users,
        expected_share_revision: *expected_share_revision,
        sandbox_id: sandbox_id.as_str(),
        sandbox_created_at,
        ancestry: ancestry.as_str(),
        original_policy_revision: *original_policy_revision,
        proposed_id: proposed_id.as_str(),
        requested_at,
        fingerprint: fingerprint.as_str(),
    }
}

impl RevocationMember<RevocationOperationV1> for ExecutionRecordV1 {
    fn ordinal(&self) -> u32 {
        self.ordinal
    }
    fn epoch(&self) -> wire::Generation {
        self.epoch
    }
    fn completed(&self) -> bool {
        self.completion.is_some()
    }
    fn check_barrier(&self, operation: &RevocationOperationV1) -> ExecutionResult<()> {
        let request = self.barrier_request(operation)?;
        if let Some(barrier) = &self.barrier {
            barrier.validate_for(&request)?;
        }
        Ok(())
    }
    fn registration(&self) -> &wire::Digest {
        &self.registration
    }
    fn basis(&self) -> &wire::ExecutionBasisV1 {
        &self.basis
    }
    fn key(&self) -> &wire::MemberKey {
        &self.member
    }
    fn effect_count(&self) -> u32 {
        self.effect_count
    }
}

impl RevocationEffect for EffectRecordV1 {
    fn validate(&self) -> ExecutionResult<()> {
        self.validate()
    }
    fn evidence(&self) -> EffectEvidence<'_> {
        EffectEvidence {
            registration: &self.permission.intent.registration,
            basis: &self.permission.intent.grant,
            execution: &self.permission.intent.execution,
            sequence: self.permission.ledger_sequence,
            outcome: self
                .observations
                .last()
                .map(|observation| observation.outcome),
        }
    }
}

#[cfg(test)]
mod tests;
