//! Accepted-work mutations within the caller's exclusive transaction. These
//! helpers never commit, infer an unknown outcome, or activate a runtime.
use super::authority::RecoveryAuthority;
use super::{authority, receipts, records, source};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_log_integrity::{AppendCapacity, TransactionLogError},
    agent_log_segments::{
        capture,
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput},
    },
    agents::agent_replacement_fields,
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::{
    agent_access_requests::worker_rules::next_claim_revision,
    agent_capacity_recovery::{
        admission_source::recovery_settlement_source_ready,
        settlement_claim::recovery_claim_is_terminal,
        settlement_quota::{recovery_needs_live_slot, recovery_workspace_quota_refusal},
    },
    agent_log_segments::writer_commit::rules::publication_source,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::{
        ports::ClaimOutcome,
        state::{
            RecoveryClaim, RecoveryConfirmation, RecoveryPhase, RecoveryRequest, RecoveryWork,
        },
        CapacityRecoveryDisposition,
    },
    store::SandboxStoreError,
    Agent, AgentLogEntry,
};

pub(in crate::store) struct ClaimRequest<'a> {
    pub authorized: &'a dyn RecoveryAuthority,
    pub request: &'a RecoveryRequest,
    pub holder: &'a str,
    pub now: &'a str,
    pub expires_at: &'a str,
}

/// Caller must first reconcile any uncertain prior attempt. Admission gates do
/// not cancel accepted work. Returned proposals grant no runtime authority until
/// the caller establishes the exact transaction outcome.
pub(in crate::store) async fn claim(
    store: &MongoSandboxStore,
    input: ClaimRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<ClaimOutcome, TransactionLogError> {
    input.authorized.require_request(input.request)?;
    let current = authority::capture(
        &authority::records(store),
        input.authorized,
        &input.request.agent_id,
        scope,
    )
    .await?;
    let work = read_work(store, input.request, current.context()?.agent, scope).await?;
    if recovery_claim_is_terminal(records::result_phase(work.phase)) {
        return Ok(ClaimOutcome::Terminal(Box::new(work)));
    }
    let context = current.context()?;
    if matches!(
        context.classify(input.now),
        CapacityRecoveryDisposition::CleanupOnly | CapacityRecoveryDisposition::TerminalPreserved
    ) {
        let mut next_work = work.clone();
        next_work.phase = RecoveryPhase::Superseded;
        next_work.lease = None;
        next_work.revision =
            next_claim_revision(work.revision).ok_or(SandboxStoreError::Conflict)?;
        let next = advance(context.agent, input.now)?;
        persist(
            store,
            scope,
            Step {
                authorized: input.authorized,
                current: &current,
                work: &work,
                next_work: &next_work,
                next: &next,
                logs: &[],
                now: input.now,
            },
        )
        .await?;
        return Ok(ClaimOutcome::Terminal(Box::new(next_work)));
    }
    let Some(claim) = work
        .claim(&context, input.holder, input.now, input.expires_at)
        .map_err(|_| SandboxStoreError::Conflict)?
    else {
        return Ok(ClaimOutcome::Waiting(Box::new(work)));
    };
    persist(
        store,
        scope,
        Step {
            authorized: input.authorized,
            current: &current,
            work: &work,
            next_work: &claim.work,
            next: &claim.agent,
            logs: &[],
            now: input.now,
        },
    )
    .await?;
    Ok(ClaimOutcome::Claimed(Box::new(claim)))
}

pub(in crate::store) async fn complete(
    store: &MongoSandboxStore,
    authorized: &dyn RecoveryAuthority,
    claim: &RecoveryClaim,
    confirmation: &RecoveryConfirmation,
    now: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryWork, TransactionLogError> {
    authorized.require_request(&claim.work.request)?;
    let current = authority::capture(
        &authority::records(store),
        authorized,
        &claim.work.request.agent_id,
        scope,
    )
    .await?;
    let work = read_work(store, &claim.work.request, current.context()?.agent, scope).await?;
    let (next_work, next, kind) = work
        .complete(&current.context()?, claim, confirmation, now)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let logs = [AgentLogEntry {
        agent_id: next.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: now.into(),
        kind,
    }];
    persist(
        store,
        scope,
        Step {
            authorized,
            current: &current,
            work: &work,
            next_work: &next_work,
            next: &next,
            logs: &logs,
            now,
        },
    )
    .await?;
    Ok(next_work)
}

pub(in crate::store) async fn retry(
    store: &MongoSandboxStore,
    authorized: &dyn RecoveryAuthority,
    claim: &RecoveryClaim,
    now: &str,
    retry_at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryWork, TransactionLogError> {
    authorized.require_request(&claim.work.request)?;
    let current = authority::capture(
        &authority::records(store),
        authorized,
        &claim.work.request.agent_id,
        scope,
    )
    .await?;
    let work = read_work(store, &claim.work.request, current.context()?.agent, scope).await?;
    if work != claim.work {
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
    persist(
        store,
        scope,
        Step {
            authorized,
            current: &current,
            work: &work,
            next_work: &next_work,
            next: &next,
            logs: &[],
            now,
        },
    )
    .await?;
    Ok(next_work)
}

async fn read_work(
    store: &MongoSandboxStore,
    request: &RecoveryRequest,
    current: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryWork, TransactionLogError> {
    let stored = receipts::read(store, store.core(), current, request, scope)
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(stored.work)
}

fn advance(current: &Agent, now: &str) -> Result<Agent, SandboxStoreError> {
    let mut next = current.clone();
    next.revision = next_claim_revision(next.revision).ok_or(SandboxStoreError::Conflict)?;
    next.updated_at = now.into();
    Ok(next)
}

struct Step<'a> {
    authorized: &'a dyn RecoveryAuthority,
    current: &'a authority::Authority,
    work: &'a RecoveryWork,
    next_work: &'a RecoveryWork,
    next: &'a Agent,
    logs: &'a [AgentLogEntry],
    now: &'a str,
}

async fn persist(
    store: &MongoSandboxStore,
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
    authority::fence_parents(&authority::records(store), current, scope).await?;
    if recovery_needs_live_slot(context.agent.status, next.status) {
        // A snapshot predating another admission must lose the parent write
        // before counting. Acceptance of recovery did not reserve a live slot.
        let live = scope
            .live_agents(store, &context.sandbox.id, &context.workspace.id)
            .await?;
        let limit = context.sandbox.limits.max_agents_per_workspace;
        if let Some(live) = recovery_workspace_quota_refusal(live, limit) {
            return Err(SandboxStoreError::AgentLimitReached { limit, live }.into());
        }
    }
    let captured = capture::capture_transaction(store, context.agent, scope).await?;
    if !recovery_settlement_source_ready(publication_source(captured.format())) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let operation = PublicationIdentity {
        key: format!(
            "{}:step:{}",
            work.request
                .key()
                .map_err(|_| SandboxStoreError::Conflict)?,
            next_work.revision
        ),
        fingerprint: publication::request_digest(&(work, next_work, logs))?,
        appended_at: now.into(),
    };
    let key = work
        .request
        .key()
        .map_err(|_| SandboxStoreError::Conflict)?;
    let prior = records::read(store.core(), &key, context.agent, scope)
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    if prior.work != *work {
        return Err(SandboxStoreError::Conflict.into());
    }
    let stored = records::StoredRecovery::new(next, next_work.clone(), logs, now)?;
    let prepared = writer_commit::prepare(
        store,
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
    let filter = source::fence_filter_scoped(store, context.agent, scope).await?;
    records::replace(store.core(), &prior, &stored, scope).await?;
    authority::require(authorized)?;
    writer_commit::persist(
        store,
        scope,
        prepared,
        AggregateUpdate {
            filter,
            fields: agent_replacement_fields(next)?,
        },
    )
    .await?;
    Ok(())
}
