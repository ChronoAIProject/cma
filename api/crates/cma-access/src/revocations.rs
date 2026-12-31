//! Owner management projection over the execution store. Only the transactional
//! finalizer can create an effective receipt; observation never drives effects.

use cma_runtime_wire::resource_execution_protocol as wire;
use cma_types::resource_access::ResourceSelector;
use std::{
    collections::BTreeSet,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use crate::rules::{
    execution_page_limit, frozen_member_ordinals, member_page_check_tail, require_member_page_end,
    require_member_page_ordinal, revocation_effects_supported, revocation_members_supported,
    RevocationStage, MAX_FAMILY_MEMBERS, MAX_MEMBER_EFFECTS, MAX_PAGE_MEMBERS,
    next_retained_ordinal,
};
use crate::{
    CallerContext,
    revocation_status_rules::{
        RevocationIntentView, member_revocation_page, next_revocation_page,
        qualified_revocation_refresh, require_effect_page,
    },
    rules::{self, PageAction, RevocationRead},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum ExecutionError {
    #[cfg_attr(not(verus_keep_ghost), error("resource execution policy is disabled"))]
    Disabled,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution authority is closing")
    )]
    Closing { operation: wire::Digest },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution authority is no longer current")
    )]
    AuthorityChanged,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution evidence does not match")
    )]
    EvidenceMismatch,
    #[cfg_attr(not(verus_keep_ghost), error("resource execution capacity reached"))]
    Capacity,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution data is inconsistent")
    )]
    Corrupt,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution idempotency key conflicts")
    )]
    IdempotencyConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution transaction outcome is unknown")
    )]
    Unknown,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("resource execution store is unavailable")
    )]
    Unavailable,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Protocol(wire::ProtocolError),
}

impl From<wire::ProtocolError> for ExecutionError {
    // formal: no decision — Wrap the unchanged wire protocol error.
    fn from(error: wire::ProtocolError) -> Self {
        Self::Protocol(error)
    }
}

pub type ExecutionResult<T> = Result<T, ExecutionError>;

const STATUS_READ_BUDGET: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct RevocationStatus<R> {
    pub operation_id: String,
    pub selector: ResourceSelector,
    pub share_id: String,
    pub expected_revision: u64,
    pub stage: RevocationStage,
    pub participants: u32,
    pub stopped: u32,
    pub unresolved_effects: u32,
    pub deadline_unix_ms: u64,
    pub deadline_exceeded: bool,
    pub receipt: Option<R>,
}

/// The stable identity and observation bounds of a revocation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub struct FrozenRevocation<'a, I> {
    pub intent: I,
    pub key: &'a wire::RevocationKeyV1,
    pub epoch: wire::Generation,
    pub members: u32,
    pub frozen_at_unix_ms: u64,
    pub deadline_unix_ms: u64,
}

pub trait RevocationRecord: Send + Sync {
    type Receipt: Clone + Send + Sync;

    fn frozen(&self) -> FrozenRevocation<'_, RevocationIntentView<'_>>;
    fn selector(&self) -> &ResourceSelector;
    fn expected_revision(&self) -> u64;
    fn erased_ordinals(&self) -> &BTreeSet<u32>;
    /// The durable receipt exists exactly in the effective phase.
    fn receipt(&self) -> Option<&Self::Receipt>;
    /// Successful validation guarantees at most 64 frozen members and erased
    /// ordinals within that cohort.
    fn validate(&self) -> ExecutionResult<()>;
    fn deadline_exceeded_at(&self, unix_ms: u64) -> ExecutionResult<bool>;
}

pub trait RevocationMember<O>: Send + Sync {
    fn ordinal(&self) -> u32;
    fn epoch(&self) -> wire::Generation;
    fn completed(&self) -> bool;
    fn check_barrier(&self, operation: &O) -> ExecutionResult<()>;
    fn registration(&self) -> &wire::Digest;
    fn basis(&self) -> &wire::ExecutionBasisV1;
    fn key(&self) -> &wire::MemberKey;
    /// Number of effects in the validated member record, at most 128.
    fn effect_count(&self) -> u32;
}

pub trait RevocationEffect: Send {
    fn validate(&self) -> ExecutionResult<()>;
    fn evidence(&self) -> EffectEvidence<'_>;
}

/// Validated effect identity and most recent receiver observation.
pub struct EffectEvidence<'a> {
    pub registration: &'a wire::Digest,
    pub basis: &'a wire::ExecutionBasisV1,
    pub execution: &'a wire::ExecutionKey,
    pub sequence: wire::Generation,
    pub outcome: Option<wire::EffectOutcome>,
}

/// The coordinator checks current owner authority on each status read.
#[async_trait::async_trait]
pub trait RevocationLedger: Send + Sync {
    type Operation: RevocationRecord;
    type Member: RevocationMember<Self::Operation>;
    type Effect: RevocationEffect;
    type Command: Send;

    async fn begin(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        command: Self::Command,
    ) -> ExecutionResult<Self::Operation>;

    async fn current(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        selector: &ResourceSelector,
        id: &wire::Digest,
    ) -> ExecutionResult<Self::Operation>;

    async fn frozen_members(
        &self,
        id: &wire::Digest,
        after: u32,
        limit: u32,
    ) -> ExecutionResult<Vec<Self::Member>>;
    async fn effects_for(
        &self,
        registration: &wire::Digest,
        after: u32,
        limit: u32,
    ) -> ExecutionResult<Vec<Self::Effect>>;
}

pub struct ResourceRevocationService<L> {
    ledger: L,
}

impl<L: RevocationLedger> ResourceRevocationService<L> {
    // formal: no decision — Retain the supplied read and request authority.
    pub fn new(ledger: L) -> Self {
        Self { ledger }
    }

    // formal: blocked — Validate the record, walk the exact retained cohort, and distinguish Pending, EvidenceReceived and Effective. | ordered revocation | RevocationLedger::frozen_members and RevocationMember::check_barrier supply the cohort observations. next_revocation_page binds the exact live cursor and remaining cohort. erased_member_count, next_retained_ordinal, member_revocation_page, revocation_member, revocation_totals and revocation_stage prove the initial count, retained ordinal, page and publication decisions. | revocations::status_requires_a_complete_cohort_before_publishing_receipt
    async fn project(
        &self,
        operation: &L::Operation,
    ) -> ExecutionResult<RevocationStatus<<L::Operation as RevocationRecord>::Receipt>> {
        operation.validate()?;
        let frozen = operation.frozen();
        let erased: Vec<_> = operation.erased_ordinals().iter().copied().collect();
        let mut after = 0;
        let mut stopped = rules::erased_member_count(erased.len())?;
        let mut unresolved_effects = 0;
        while let Some((cursor, limit)) = next_revocation_page(after, frozen.members) {
            let page = self
                .ledger
                .frozen_members(&frozen.key.operation_id, cursor, limit)
                .await?;
            match member_revocation_page(page.len(), cursor, frozen.members, &erased) {
                PageAction::End => break,
                PageAction::Corrupt => return Err(ExecutionError::Corrupt),
                PageAction::Read => {}
            }
            for member in page {
                if !rules::revocation_member(
                    next_retained_ordinal(after, frozen.members, &erased),
                    member.ordinal(),
                    member.epoch(),
                    frozen.epoch,
                ) {
                    return Err(ExecutionError::EvidenceMismatch);
                }
                member.check_barrier(operation)?;
                let completed = member.completed();
                let pending = self.unresolved(&member).await?;
                // The production ledger validates at most 64 frozen members
                // and 128 effects per member before returning them. Erased
                // ordinals and retained members are disjoint.
                (stopped, unresolved_effects) =
                    rules::revocation_totals(stopped, unresolved_effects, completed, pending);
                after = member.ordinal();
            }
        }
        let receipt = operation.receipt();
        let stage = rules::revocation_stage(frozen.members, stopped, receipt.is_some())
            .ok_or(ExecutionError::EvidenceMismatch)?;
        Ok(RevocationStatus {
            operation_id: frozen.key.operation_id.as_str().into(),
            selector: operation.selector().clone(),
            share_id: frozen.key.family.share_id.as_str().into(),
            expected_revision: operation.expected_revision(),
            stage,
            participants: frozen.members,
            stopped,
            unresolved_effects,
            deadline_unix_ms: frozen.deadline_unix_ms,
            deadline_exceeded: operation.deadline_exceeded_at(unix_millis(SystemTime::now())?)?,
            receipt: receipt.cloned(),
        })
    }

    // formal: blocked — Count only effects for this member whose terminal observation is missing. | RevocationLedger async port | next_revocation_page binds the same effect cursor and bound before the read. require_effect_page accepts only a nonempty bounded response. revocation_effect proves member identity, order and accumulation. | revocations::status_counts_only_retained_effects_without_a_terminal_outcome
    async fn unresolved(&self, member: &L::Member) -> ExecutionResult<u32> {
        let mut after = 0;
        let mut unresolved = 0;
        let effect_count = member.effect_count();
        while let Some((cursor, limit)) = next_revocation_page(after, effect_count) {
            let page = self
                .ledger
                .effects_for(member.registration(), cursor, limit)
                .await?;
            require_effect_page(page.len())?;
            for effect in page {
                effect.validate()?;
                let evidence = effect.evidence();
                // Both counters start at zero. Each retained effect preserves
                // unresolved <= after, including across page boundaries.
                let (next, pending) = rules::revocation_effect(
                    rules::RevocationEffectIdentity {
                        registration: evidence.registration,
                        grant: evidence.basis,
                        execution: evidence.execution,
                    },
                    rules::RevocationMemberIdentity {
                        registration: member.registration(),
                        basis: member.basis(),
                        member: member.key(),
                        effect_count,
                    },
                    evidence.sequence.get(),
                    after,
                    evidence.outcome,
                    unresolved,
                )
                .ok_or(ExecutionError::EvidenceMismatch)?;
                unresolved = pending;
                after = next;
            }
        }
        Ok(unresolved)
    }

    // formal: blocked — Begin revocation and read the status of the exact returned operation. | ordered revocation | RevocationLedger::begin supplies the operation and ResourceRevocationService::status performs the subsequent async read. Exact handoff of the selector and operation identity is open. | revocations::request_uses_the_returned_operation_and_stops_on_begin_refusal
    pub async fn request(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        command: L::Command,
    ) -> ExecutionResult<RevocationStatus<<L::Operation as RevocationRecord>::Receipt>> {
        let operation = self.ledger.begin(context, credential, command).await?;
        self.status(
            context,
            credential,
            operation.selector(),
            operation.frozen().key.operation_id.as_str(),
        )
        .await
    }

    // formal: blocked — Require current owner authority before and after evidence reads and retry only for monotone erasure. | ordered revocation | Tokio timeout and RevocationLedger::current supply polling and owner authority. revocation_refresh and revocation_read prove the erased-set disposition, authority refusal priority and exact value passed to reuse or retry. qualified_revocation_refresh proves complete frozen intent and metadata equality and selects the exact erased-set disposition. | revocations::status_retries_only_monotone_erasure_of_the_same_operation
    pub async fn status(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        selector: &ResourceSelector,
        operation: &str,
    ) -> ExecutionResult<RevocationStatus<<L::Operation as RevocationRecord>::Receipt>> {
        let id = rules::decoded_revocation_id(wire::Digest::new(operation))?;
        tokio::time::timeout(STATUS_READ_BUDGET, async {
            let mut operation = self
                .ledger
                .current(context, credential, selector, &id)
                .await?;
            loop {
                rules::require_revocation_id(
                    id.as_str(),
                    operation.frozen().key.operation_id.as_str(),
                )?;
                let projection = self.project(&operation).await;
                // Erasure can commit between the evidence reads. Recheck authority
                // and retry when the same operation gained erased ordinals.
                let current = self
                    .ledger
                    .current(context, credential, selector, &id)
                    .await
                    .map(|current| {
                        let previous_erased: Vec<_> =
                            operation.erased_ordinals().iter().copied().collect();
                        let current_erased: Vec<_> =
                            current.erased_ordinals().iter().copied().collect();
                        let refresh = qualified_revocation_refresh(
                            &operation.frozen(),
                            &current.frozen(),
                            &previous_erased,
                            &current_erased,
                        );
                        (current, refresh)
                    });
                match rules::revocation_read(projection, current, ExecutionError::EvidenceMismatch)?
                {
                    RevocationRead::Reuse(projection) => return Ok(projection),
                    RevocationRead::Retry(current) => operation = current,
                }
            }
        })
        .await
        .map_err(|_| ExecutionError::Unavailable)?
    }
}

// formal: core — Convert epoch duration and enforce the storage range. | rules::persisted_unix_millis
pub fn unix_millis(now: SystemTime) -> ExecutionResult<u64> {
    let duration = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ExecutionError::Unavailable)?;
    rules::persisted_unix_millis(duration.as_millis()).ok_or(ExecutionError::Unavailable)
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for ExecutionError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for ExecutionError {}
