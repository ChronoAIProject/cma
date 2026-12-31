//! Accepted-work mutations within the caller's exclusive transaction. These
//! helpers never commit, infer an unknown outcome, or activate a runtime.
use super::{
    accepted_authority::rules::recorded_result,
    admission_source::recovery_settlement_source_ready,
    authority::{self, Authority, RecoveryAuthority, RecoveryStore},
    receipts,
    records::{self, result_phase, StoredRecovery},
    settlement_claim::recovery_claim_is_terminal,
    settlement_quota::{recovery_needs_live_slot, recovery_workspace_quota_refusal},
    source,
};
use crate::{
    agent_access_requests::worker_rules::next_claim_revision,
    agent_log_segments::{
        capture,
        publication::{self, PublicationIdentity},
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{
            self,
            rules::{publication_source, stored_exactly},
            AggregateUpdate, PublicationInput, PublicationStore,
        },
        writer_plan::AppendCapacity,
        TransactionLogError,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        agent_capacity_recovery::{
            ports::ClaimOutcome,
            state::{
                RecoveryClaim, RecoveryConfirmation, RecoveryPhase, RecoveryRequest, RecoveryWork,
            },
        },
        store::SandboxStoreError,
        Agent, AgentLogEntry,
    },
    SandboxId, WorkspaceId,
};

#[doc(hidden)]
pub mod rules;
use rules::{claim_is_superseded, granted_lease, Lease};

/// Count the live Agents of a Workspace inside the caller's transaction, with every retained
/// reservation. The application owns the count.
pub type LiveAgents<S> = for<'a> fn(
    &'a S,
    &'a SandboxId,
    &'a WorkspaceId,
    &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<u64, TransactionLogError>>;

pub struct ClaimRequest<'a> {
    pub authorized: &'a dyn RecoveryAuthority,
    pub request: &'a RecoveryRequest,
    pub holder: &'a str,
    pub now: &'a str,
    pub expires_at: &'a str,
}

/// Caller must first reconcile any uncertain prior attempt. Admission gates do
/// not cancel accepted work. Returned proposals grant no runtime authority until
/// the caller establishes the exact transaction outcome.
// formal: core — Return finished work as it is, supersede the work of an ended Agent and lease only other work. | Layer 2 recovery work | Capture the access and read the recorded work first. The domain grants the lease or keeps the work waiting. Also decided by agent_capacity_recovery::settlement::rules::claim_is_superseded, agent_capacity_recovery::settlement::rules::granted_lease, agent_access_requests::worker_rules::next_claim_revision. | agent_capacity_recovery::settlement_claim::recovery_claim_is_terminal
pub async fn claim<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    input: ClaimRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<ClaimOutcome, TransactionLogError> {
    input.authorized.require_request(input.request)?;
    let current = authority::capture(
        &store.lineage,
        input.authorized,
        &input.request.agent_id,
        scope,
    )
    .await?;
    let work = read_work(store, input.request, current.context()?.agent, scope).await?;
    if recovery_claim_is_terminal(result_phase(work.phase)) {
        return Ok(ClaimOutcome::Terminal(Box::new(work)));
    }
    let context = current.context()?;
    if claim_is_superseded(context.classify(input.now).into()) {
        let mut next_work = work.clone();
        next_work.phase = RecoveryPhase::Superseded;
        next_work.lease = None;
        next_work.revision =
            next_claim_revision(work.revision).ok_or(SandboxStoreError::Conflict)?;
        let next = advance(context.agent, input.now)?;
        let step = Step {
            authorized: input.authorized,
            current: &current,
            work: &work,
            next_work: &next_work,
            next: &next,
            logs: &[],
            now: input.now,
        };
        persist(store, live_agents, scope, step).await?;
        return Ok(ClaimOutcome::Terminal(Box::new(next_work)));
    }
    let claim = work
        .claim(&context, input.holder, input.now, input.expires_at)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let claim = match granted_lease(claim) {
        Lease::Granted(claim) => claim,
        Lease::Waiting => return Ok(ClaimOutcome::Waiting(Box::new(work))),
    };
    let step = Step {
        authorized: input.authorized,
        current: &current,
        work: &work,
        next_work: &claim.work,
        next: &claim.agent,
        logs: &[],
        now: input.now,
    };
    persist(store, live_agents, scope, step).await?;
    Ok(ClaimOutcome::Claimed(Box::new(claim)))
}

// formal: blocked — Complete the recorded work with its one log row. | Layer 2 recovery work | The domain decides the completion and the kind of the row, and every refusal of it is a conflict. The recorded work comes from read_work, and persist decides the write. | recovery_settlement::accepted_work_needs_its_recorded_result
pub async fn complete<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    authorized: &dyn RecoveryAuthority,
    claim: &RecoveryClaim,
    confirmation: &RecoveryConfirmation,
    now: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryWork, TransactionLogError> {
    let request = &claim.work.request;
    authorized.require_request(request)?;
    let current = authority::capture(&store.lineage, authorized, &request.agent_id, scope).await?;
    let work = read_work(store, request, current.context()?.agent, scope).await?;
    let (next_work, next, kind) = work
        .complete(&current.context()?, claim, confirmation, now)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let logs = [AgentLogEntry {
        agent_id: next.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: now.into(),
        kind,
    }];
    let step = Step {
        authorized,
        current: &current,
        work: &work,
        next_work: &next_work,
        next: &next,
        logs: &logs,
        now,
    };
    persist(store, live_agents, scope, step).await?;
    Ok(next_work)
}

// formal: core — Give the lease back only for exactly the recorded work of this claim. | Layer 2 recovery work | The domain checks the current claim and sets the time of the next attempt. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn retry<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    authorized: &dyn RecoveryAuthority,
    claim: &RecoveryClaim,
    now: &str,
    retry_at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryWork, TransactionLogError> {
    let request = &claim.work.request;
    authorized.require_request(request)?;
    let current = authority::capture(&store.lineage, authorized, &request.agent_id, scope).await?;
    let work = read_work(store, request, current.context()?.agent, scope).await?;
    if !stored_exactly(Some(&work), &claim.work, <RecoveryWork as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    claim
        .require_current(&current.context()?, now)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let lease = claim
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let next_work = work
        .retry(&lease.holder, lease.fence, now, retry_at)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let next = advance(&claim.agent, now)?;
    let step = Step {
        authorized,
        current: &current,
        work: &work,
        next_work: &next_work,
        next: &next,
        logs: &[],
        now,
    };
    persist(store, live_agents, scope, step).await?;
    Ok(next_work)
}

// formal: core — Accepted work without a recorded result is refused. | MongoDB driver | Read the verified result on the caller's transaction. | agent_capacity_recovery::accepted_authority::rules::recorded_result
async fn read_work<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    request: &RecoveryRequest,
    current: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryWork, TransactionLogError> {
    let stored = receipts::read(store.log, store.core, current, request, scope).await?;
    let stored = recorded_result(stored).map_err(|_| SandboxStoreError::Conflict)?;
    Ok(stored.work)
}

#[doc(hidden)]
// formal: core — Give the Agent exactly the next revision and the supplied time. | Layer 2 Agent | Copy the Agent and refuse a revision that has no successor. | agent_access_requests::worker_rules::next_claim_revision
pub fn advance(current: &Agent, now: &str) -> Result<Agent, SandboxStoreError> {
    let mut next = current.clone();
    next.revision = next_claim_revision(next.revision).ok_or(SandboxStoreError::Conflict)?;
    next.updated_at = now.into();
    Ok(next)
}

/// One step of accepted work: what was read, and what replaces it.
#[doc(hidden)]
pub struct Step<'a> {
    pub authorized: &'a dyn RecoveryAuthority,
    pub current: &'a Authority,
    pub work: &'a RecoveryWork,
    pub next_work: &'a RecoveryWork,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
    pub now: &'a str,
}

#[doc(hidden)]
// formal: core — Write the step only from the segmented source and over exactly the recorded work. | MongoDB driver, BSON and SHA-256 | Fence the parents before the count, and ask the authority last before the single publication. Also decided by agent_capacity_recovery::settlement_quota::recovery_needs_live_slot, agent_capacity_recovery::settlement_quota::recovery_workspace_quota_refusal, agent_capacity_recovery::admission_source::recovery_settlement_source_ready, agent_log_segments::writer_commit::rules::publication_source. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn persist<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    scope: &mut TransactionScope<'_>,
    step: Step<'_>,
) -> Result<(), TransactionLogError> {
    let Step {
        authorized,
        current,
        work,
        next_work,
        next,
        logs,
        now,
    } = step;
    let context = current.context()?;
    authority::fence_parents(&store.lineage, current, scope).await?;
    if recovery_needs_live_slot(context.agent.status, next.status) {
        // A snapshot predating another admission must lose the parent write
        // before counting. Acceptance of recovery did not reserve a live slot.
        let (sandbox, workspace) = (&context.sandbox.id, &context.workspace.id);
        let live = live_agents(store.log, sandbox, workspace, scope).await?;
        let limit = context.sandbox.limits.max_agents_per_workspace;
        if let Some(live) = recovery_workspace_quota_refusal(live, limit) {
            return Err(SandboxStoreError::AgentLimitReached { limit, live }.into());
        }
    }
    let captured = capture::capture_transaction(store.log, context.agent, scope).await?;
    if !recovery_settlement_source_ready(publication_source(captured.format())) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let key = work
        .request
        .key()
        .map_err(|_| SandboxStoreError::Conflict)?;
    let operation = PublicationIdentity {
        key: receipts::step_key(&key, next_work.revision),
        fingerprint: publication::request_digest(&(work, next_work, logs))?,
        appended_at: now.into(),
    };
    let prior = records::read(store.core, &key, context.agent, scope).await?;
    let prior = recorded_result(prior).map_err(|_| SandboxStoreError::Conflict)?;
    if !stored_exactly(Some(&prior.work), work, <RecoveryWork as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let stored = StoredRecovery::new(next, next_work.clone(), logs, now)?;
    let prepared = writer_commit::prepare(
        store.log,
        scope,
        &captured,
        PublicationInput {
            operation: &operation,
            current: context.agent,
            next,
            logs,
            capacity: AppendCapacity::Normal,
            result_digest: stored.result.digest(next_work)?,
        },
        None,
        None,
    )
    .await?;
    let filter = source::fence_filter_scoped(store.log, context.agent, scope).await?;
    records::replace(store.core, &prior, &stored, scope).await?;
    authority::require(authorized)?;
    let aggregate = AggregateUpdate {
        filter,
        fields: S::replacement_fields(next)?,
    };
    writer_commit::persist(store.log, scope, prepared, aggregate).await?;
    Ok(())
}
