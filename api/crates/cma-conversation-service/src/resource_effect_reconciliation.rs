use std::sync::Arc;

use crate::effect_intent_identity::{
    EffectAuthority, EffectExecution, EffectGrant, EffectIntent, EffectReceiver, EffectShare,
};
use crate::resource_effect_rules::{
    effect_completion, effect_ledger_capture, effect_ledger_step, effect_observation_plan,
    effect_page_size, retained_effect_terminal, EffectCapture, EffectCompletion, EffectObservationPlan,
    ProviderOutcome,
};
use layer2_core::resource_access::execution::resource_execution_wire as wire;
use layer2_core::resource_access::execution::{
    ExecutionError, ExecutionResult, ResourceExecutionStore, MAX_PAGE_MEMBERS,
};
use futures_util::{stream, StreamExt};
use layer2_core::resource_access::execution::{
    EffectRecordV1, MemberPermitV1, MAX_EFFECT_OBSERVATIONS,
};
use std::time::Duration;

const RECONCILIATION_CONCURRENCY: usize = 4;
const LEDGER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const STATUS_CONCURRENCY: usize = 16;
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct ProviderEffectObservation {
    pub intent: wire::EffectIntentV1,
    pub outcome: wire::EffectOutcome,
    pub evidence_digest: wire::Digest,
}

/// Implementations authenticate status from the original provider for this exact
/// intent. Missing/unsupported lookup returns None or an error, never Rejected.
/// This port must not submit, retry, cancel or compensate a provider operation.
#[async_trait::async_trait]
pub trait EffectStatusProvider: Send + Sync {
    async fn status(
        &self,
        intent: &wire::EffectIntentV1,
    ) -> ExecutionResult<Option<ProviderEffectObservation>>;
}

pub struct EffectReconciler {
    store: Arc<dyn ResourceExecutionStore>,
    provider: Arc<dyn EffectStatusProvider>,
    status_slots: tokio::sync::Semaphore,
    reconciliation_slots: tokio::sync::Semaphore,
}

#[derive(Debug, PartialEq, Eq)]
pub struct EffectProgress {
    pub terminal: u32,
    pub unresolved: u32,
    pub failures: Vec<(wire::OpaqueId, ExecutionError)>,
}

impl EffectReconciler {
    // formal: no decision — Retain supplied dependencies with the original semaphore capacities.
    pub fn new(
        store: Arc<dyn ResourceExecutionStore>,
        provider: Arc<dyn EffectStatusProvider>,
    ) -> Self {
        Self {
            store,
            provider,
            status_slots: tokio::sync::Semaphore::new(STATUS_CONCURRENCY),
            reconciliation_slots: tokio::sync::Semaphore::new(RECONCILIATION_CONCURRENCY),
        }
    }

    /// Reconcile the bounded ledger captured for a known durable registration.
    /// This does not discover registrations or establish revocation finality.
    // formal: core — Keep the original bounded capture before driving each provider observation. | resource_effect_rules::effect_completion
    pub async fn reconcile(
        &self,
        registration: &wire::Digest,
    ) -> ExecutionResult<EffectProgress> {
        let _attempt = self
            .reconciliation_slots
            .try_acquire()
            .map_err(|_| ExecutionError::Capacity)?;
        let effects = tokio::time::timeout(LEDGER_READ_TIMEOUT, self.capture(registration))
            .await
            .unwrap_or(Err(ExecutionError::Unavailable))?;
        // Validate the full captured ledger before querying any external status.
        let mut results = stream::iter(effects.into_iter().map(|effect| async move {
            let id = effect.permission.intent.effect_id.clone();
            let result = self.observe(effect).await;
            (id, result)
        }))
        .buffer_unordered(STATUS_CONCURRENCY);
        let mut progress = EffectProgress {
            terminal: 0,
            unresolved: 0,
            failures: Vec::new(),
        };
        while let Some((id, result)) = results.next().await {
            match effect_completion(result) {
                EffectCompletion::Terminal => progress.terminal += 1,
                EffectCompletion::Unresolved => progress.unresolved += 1,
                EffectCompletion::Failed(error) => {
                    progress.unresolved += 1;
                    progress.failures.push((id, error));
                }
            }
        }
        Ok(progress)
    }

    // formal: core — Validate the retained execution permit, bounded pages, ordinal and unique effect identity before provider reads. | resource_effect_rules::effect_ledger_capture, resource_effect_rules::effect_ledger_step
    async fn capture(&self, registration: &wire::Digest) -> ExecutionResult<Vec<EffectRecordV1>> {
        let member = self
            .store
            .record(registration)
            .await?
            .ok_or(ExecutionError::Corrupt)?;
        member.validate()?;
        let wanted = registration.as_str();
        let actual = member.registration.as_str();
        if effect_ledger_capture::<()>(wanted, actual, None) != EffectCapture::ObservePermit {
            return Err(ExecutionError::EvidenceMismatch);
        }
        let permit = match &member.permit {
            Some(MemberPermitV1::Execution { ticket }) => Some(ticket),
            _ => None,
        };
        let EffectCapture::Use(ticket) = effect_ledger_capture(wanted, actual, Some(permit)) else {
            return Err(ExecutionError::EvidenceMismatch);
        };
        let mut effects = Vec::with_capacity(member.effect_count as usize);
        let mut identities = Vec::new();
        let mut after = 0;
        while after < member.effect_count {
            let limit = (member.effect_count - after).min(MAX_PAGE_MEMBERS);
            let page = self.store.effects_for(registration, after, limit).await?;
            if !effect_page_size(limit, page.len()) {
                return Err(ExecutionError::Corrupt);
            }
            for effect in page {
                effect.validate()?;
                effect.permission.intent.validate_for(ticket)?;
                let id = effect.permission.intent.effect_id.as_str();
                if !effect_ledger_step(after, effect.permission.ledger_sequence.get(), &identities, id) {
                    return Err(ExecutionError::EvidenceMismatch);
                }
                identities.push(id.to_owned());
                after += 1;
                effects.push(effect);
            }
        }
        Ok(effects)
    }

    // formal: core — Keep a terminal retained observation without a repeated provider read. | resource_effect_rules::retained_effect_terminal
    async fn observe(&self, effect: EffectRecordV1) -> ExecutionResult<bool> {
        if effect
            .observations
            .last()
            .is_some_and(|old| retained_effect_terminal(provider_outcome(old.outcome)))
        {
            return Ok(true);
        }
        let _slot = self
            .status_slots
            .acquire()
            .await
            .map_err(|_| ExecutionError::Unavailable)?;
        tokio::time::timeout(STATUS_TIMEOUT, self.refresh(effect))
            .await
            .unwrap_or(Err(ExecutionError::Unknown))
    }

    // formal: core — Reconcile the exact retained intent, status and digest with its original terminal reserve. | resource_effect_rules::effect_observation_plan
    async fn refresh(&self, mut effect: EffectRecordV1) -> ExecutionResult<bool> {
        let previous = effect.observations.last();
        let status = self
            .provider
            .status(&effect.permission.intent)
            .await?
            .ok_or(ExecutionError::Unknown)?;
        let resolved = match effect_observation_plan(
            intent_fields(&effect.permission.intent),
            intent_fields(&status.intent),
            provider_outcome(status.outcome),
            status.evidence_digest.as_str(),
            previous.map(|old| (provider_outcome(old.outcome), old.evidence_digest.as_str())),
            effect.observations.len(),
            MAX_EFFECT_OBSERVATIONS,
        ) {
            EffectObservationPlan::EvidenceMismatch => return Err(ExecutionError::EvidenceMismatch),
            EffectObservationPlan::Duplicate => return Ok(false),
            EffectObservationPlan::Capacity => return Err(ExecutionError::Capacity),
            EffectObservationPlan::Append { terminal } => terminal,
        };
        let observation = wire::EffectObservationV1 {
            protocol: wire::PROTOCOL_VERSION,
            permission_id: effect.permission.permission_id.clone(),
            execution: effect.permission.intent.execution.clone(),
            effect_id: effect.permission.intent.effect_id.clone(),
            sequence: wire::Generation::new(effect.observations.len() as u64 + 1)?,
            outcome: status.outcome,
            evidence_digest: status.evidence_digest,
        };
        effect.observe(&observation)?;
        // An uncertain/concurrent append is not success. The next pass reloads
        // the same ledger; it never recovers by reissuing an effect permission.
        self.store.observe_effect(&observation).await?;
        Ok(resolved)
    }
}

// formal: blocked — Keep each raw Wire provider outcome. | Wire EffectOutcome | The producer defines the original variants. | resource_effect_reconciliation::tests::raw_provider_status_keeps_every_outcome
fn provider_outcome(outcome: wire::EffectOutcome) -> ProviderOutcome {
    match outcome {
        wire::EffectOutcome::Prepared => ProviderOutcome::Prepared,
        wire::EffectOutcome::SubmissionUnknown => ProviderOutcome::SubmissionUnknown,
        wire::EffectOutcome::Submitted => ProviderOutcome::Submitted,
        wire::EffectOutcome::CommitConfirmed => ProviderOutcome::CommitConfirmed,
        wire::EffectOutcome::Rejected => ProviderOutcome::Rejected,
        wire::EffectOutcome::ReconciliationRequired => ProviderOutcome::ReconciliationRequired,
    }
}

// formal: blocked — Keep the original provider intent, execution and receiver fields. | Wire EffectIntentV1 | The original Wire variants select the identity projection. | resource_effect_reconciliation::tests::raw_effect_keeps_identity_for_each_receiver_operation_and_key
fn intent_fields(intent: &wire::EffectIntentV1) -> EffectIntent<'_> {
    let execution = &intent.execution;
    let receiver = &execution.receiver;
    EffectIntent {
        id: intent.effect_id.as_str(),
        execution: EffectExecution {
            command: execution.command_id.as_str(),
            fingerprint: execution.command_fingerprint.as_str(),
            dispatch: execution.dispatch_sequence.get(),
            prompt: execution.prompt_id.as_str(),
            turn: execution.turn_id.as_str(),
            agent: execution.agent_id.as_str(),
            receiver: EffectReceiver {
                kind: match receiver.kind {
                    wire::ReceiverKind::Runtime => 0,
                    wire::ReceiverKind::ReleaseProducer => 1,
                },
                instance: receiver.instance.as_str(),
                incarnation: receiver.incarnation.as_str(),
                boot: receiver.boot.as_str(),
            },
            attempt: execution.attempt.get(),
        },
        registration: intent.registration.as_str(),
        grant: grant_fields(&intent.grant),
        operation: match intent.operation {
            wire::EffectOperationClass::ModelRequest => 0,
            wire::EffectOperationClass::ToolRequest => 1,
            wire::EffectOperationClass::RepositoryRequest => 2,
        },
        request: intent.request_digest.as_str(),
        provider_idempotency: intent.provider_idempotency.as_ref().map(wire::Digest::as_str),
    }
}

// formal: blocked — Keep the original authority variant and scope. | Wire ExecutionBasisV1 | The original Wire grant selects the projection. | resource_effect_reconciliation::tests::raw_grant_keeps_each_authority_scope_and_capability
fn grant_fields(grant: &wire::ExecutionBasisV1) -> EffectGrant<'_> {
    match grant {
        wire::ExecutionBasisV1::Share { grant } => EffectGrant::Share(EffectShare {
            origin: grant.family.origin.as_str(),
            share: grant.family.share_id.as_str(),
            generation: grant.family.generation.get(),
            share_revision: grant.share_revision.get(),
            target: grant.target_ancestry.as_str(),
            capability: capability_kind(grant.capability),
            policy_revision: grant.policy_revision.get(),
            actor: grant.actor.as_str(),
        }),
        wire::ExecutionBasisV1::IndependentOwner { owner, actor, target_ancestry, capability } => {
            EffectGrant::Owner(EffectAuthority {
                owner: owner.as_str(), actor: actor.as_str(), target: target_ancestry.as_str(),
                capability: capability_kind(*capability),
            })
        }
        wire::ExecutionBasisV1::Independent { authority, owner, actor, target_ancestry, capability } => {
            let fields = EffectAuthority {
                owner: owner.as_str(), actor: actor.as_str(), target: target_ancestry.as_str(),
                capability: capability_kind(*capability),
            };
            match authority {
                wire::IndependentAuthorityV1::GlobalOperator => EffectGrant::Operator(fields),
                wire::IndependentAuthorityV1::OwningOrganization { issuer, organization, role } => {
                    EffectGrant::Organization {
                        authority: fields, issuer: issuer.as_str(), organization: organization.as_str(),
                        role: role.as_str(),
                    }
                }
                wire::IndependentAuthorityV1::ExternalBinding { binding, generation } => EffectGrant::Binding {
                    authority: fields, binding: binding.as_str(), generation: generation.get(),
                },
            }
        }
    }
}

// formal: blocked — Preserve the original capability tags. | Wire ProtectedCapability | The original Wire variant is projected directly. | resource_effect_reconciliation::tests::raw_grant_keeps_each_authority_scope_and_capability
fn capability_kind(capability: wire::ProtectedCapability) -> u8 {
    match capability {
        wire::ProtectedCapability::ReadDetails => 0,
        wire::ProtectedCapability::ReadHistory => 1,
        wire::ProtectedCapability::ReadArtifacts => 2,
        wire::ProtectedCapability::ReadFiles => 3,
        wire::ProtectedCapability::Prompt => 4,
        wire::ProtectedCapability::ResolveApproval => 5,
        wire::ProtectedCapability::OperateAgent => 6,
    }
}

#[cfg(test)]
#[path = "resource_effect_reconciliation_tests.rs"]
mod tests;
