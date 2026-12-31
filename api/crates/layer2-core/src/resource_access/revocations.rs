//! Connect the revocation service to the live owner checks and execution ledger.

use super::{execution::*, *};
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
    type Intent = RevocationIntentV1;
    type Receipt = ShareMutationReceipt;

    fn frozen(&self) -> FrozenRevocation<'_, Self::Intent> {
        FrozenRevocation {
            intent: &self.intent,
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
    fn next_retained_ordinal(&self, after: u32) -> Option<u32> {
        self.next_retained_ordinal(after)
    }
    fn deadline_exceeded_at(&self, unix_ms: u64) -> ExecutionResult<bool> {
        self.deadline_exceeded_at(unix_ms)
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
