//! Publish a pre-Ready challenge under the exact numbered startup custody.
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use cma_core_store::agent_log_segments::startup_failure::notice as shared;
use cma_core_store::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::store::{apply_agent_sign_in, AgentWorkMutation};
use layer2_core::sandbox::{AgentCleanupDebt, AgentLogEntry, AgentLogKind, Sandbox};
use layer3_adapter::wire::v4::OpenAgentSignInNotice;

use super::*;
use crate::store::agent_log_integrity::AppendCapacity;
use crate::store::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_commit::{AggregateUpdate, PublicationInput},
};
use crate::store::agents::agent_replacement_fields;
use crate::store::sandboxes::sandbox_replacement_fields;

pub(super) use evidence::starting_agent_for_failed_readback;
pub(crate) use evidence::startup_revision_filter;
use shared::{evidence, NOTICE};

/// Compare the stored Agent with the claimed one under the application's skill policy.
pub(in crate::store) fn matches_startup_record(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    evidence::matches_startup_record(
        row,
        current,
        claim,
        crate::sandbox::validate_skill_selection,
    )
}

impl MongoAgentStartupCustody {
    pub(crate) async fn publish_open_notice(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        notice: OpenAgentSignInNotice,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let store = &self.store;
        let deadline = store_deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if tokio::time::timeout_at(deadline, crate::store::contention::backoff(attempt))
                .await
                .is_err()
                || tokio::time::Instant::now() >= deadline
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (mut session, admission) = store
                .open_admitted_session(
                    Some(&claim.lease.owner_member),
                    deadline,
                    "startup_open_notice",
                )
                .await
                .map_err(|e| match e {
                    AdmittedOpenError::Timeout => SandboxStoreError::Conflict,
                    AdmittedOpenError::Driver(e) => unavailable(e),
                })?;
            let outcome = with_member_permit(admission, async {
                let mut scope = TransactionScope::start(&mut session)
                    .await
                    .map_err(unavailable)?;
                let custody = Rollback(StartupCustody {
                    claim,
                    context,
                    scope_is_current,
                });
                let result = custody
                    .write_open_notice(store, &mut scope, notice.clone())
                    .await;
                let session = scope.release();
                let confirmed = match result {
                    Ok(confirmed @ (Confirmed::Applied(()) | Confirmed::Replayed(()))) => confirmed,
                    Err(ApplyError::Driver(error)) if is_transient(&error) => {
                        let _ = session.abort_guarded().await;
                        return Ok(None);
                    }
                    result => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        return result.map(Some).map_err(ApplyError::into_store);
                    }
                };
                match commit_transaction(session).await {
                    CommitOutcome::Committed if scope_is_current() => Ok(Some(confirmed)),
                    CommitOutcome::Committed => Ok(Some(Confirmed::Superseded)),
                    CommitOutcome::Retry(_) => Ok(None),
                    CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                        Err(unavailable(error))
                    }
                }
            })
            .await?;
            if let Some(confirmed) = outcome {
                return Ok(confirmed);
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

impl Rollback<'_> {
    async fn write_open_notice(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        notice: OpenAgentSignInNotice,
    ) -> Result<Confirmed<()>, ApplyError> {
        let claim = self.claim;
        let lease = &self.context.lease;
        if !(self.scope_is_current)()
            || claim.lease.phase != OpExecPhase::Executing
            || !self.matches_claim_in_phase(OpExecPhase::Executing)
        {
            return Ok(Confirmed::Superseded);
        }
        match scope
            .check_lifecycle_fence(&store.agents, claim.agent.id.as_str(), lease.op_fence)
            .await?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        }
        let mut filter = lifecycle_admission_filter(
            claim.agent.id.as_str(),
            Some(lease.op_fence),
            AgentStatus::Starting.as_str(),
            self.lease_filter()?,
        )?;
        let Some(row) = scope.find_one(&store.agents, filter.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        let original = self.bind_open_pin(&row, &self.reservation()?)?;
        let Ok(open_digest) = original.get_str("open_payload_sha256") else {
            return Ok(Confirmed::Superseded);
        };
        let current = read_agent(&row)?;
        let kind = AgentLogKind::SignInRequired {
            url: notice.url,
            code: notice.code,
            message: notice.message,
        };
        let digest = layer2_core::profiles::content_digest(&kind).map_err(invalid)?;
        let replay = match row.get(NOTICE) {
            Some(Bson::Document(witness)) => {
                let operation = witness.get_str("operation_id").map_err(invalid)?;
                if operation == lease.op_id.as_str() {
                    let origin = signed(lease.originating_fence(), "Agent originating fence")
                        .map_err(invalid)?;
                    let revision = witness.get_i64("revision").map_err(invalid)?;
                    let prior = witness.get_i64("prior_revision").map_err(invalid)?;
                    if witness.get_i64("originating_fence").ok() != Some(origin)
                        || witness.get_str("open_payload_sha256").ok() != Some(open_digest)
                        || prior.checked_add(1) != Some(revision)
                        || !u64::try_from(revision).is_ok_and(|value| value <= current.revision)
                    {
                        return Err(SandboxStoreError::Conflict.into());
                    }
                    Some(witness)
                } else {
                    None
                }
            }
            Some(_) => return Err(invalid("Agent sign-in notice is not a document")),
            None => None,
        };
        if !matches_notice_agent(store, scope, &row, &current, claim, replay).await? {
            return Ok(Confirmed::Superseded);
        }
        let Some(hierarchy) = startup_hierarchy(store, &current, scope.session()).await? else {
            return Ok(Confirmed::Superseded);
        };
        // Reuse can advance the Workspace revision without changing the
        // Workspace selected for the original Open.
        let mut workspace = hierarchy.workspace.clone();
        workspace.revision = claim.workspace.revision;
        if hierarchy.workspace.revision < claim.workspace.revision
            || workspace != claim.workspace
            || hierarchy.worktree != claim.worktree
            || hierarchy.workspace_fence != claim.workspace_fence
            || hierarchy.sandbox_fence != claim.sandbox_fence
            || hierarchy.sandbox.runtime != claim.sandbox.runtime
            || hierarchy.sandbox.lifecycle.home != claim.sandbox.lifecycle.home
            || !(self.scope_is_current)()
            || !fence_startup_receiver(
                store,
                &current.id,
                &lease.owner_member,
                claim.receiver_epoch,
                scope.session(),
            )
            .await?
            || !pin_startup_hierarchy(store, &hierarchy, scope.session()).await?
        {
            return Ok(Confirmed::Superseded);
        }
        if let Some(witness) = replay {
            if hierarchy.sandbox.credential.sign_in
                != layer2_core::sandbox::SandboxSignInState::Required
                || !evidence::notice_log_matches(store, scope, &current, witness, &digest).await?
            {
                return Err(SandboxStoreError::Conflict.into());
            }
            return Ok(Confirmed::Replayed(()));
        }
        let mut next = current.clone();
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(|| invalid("Agent revision overflow"))?;
        next.updated_at = layer2_core::now_rfc3339().max(current.updated_at.clone());
        next.conversation.last_seq = next
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let witness = doc! {
            "operation_id": &lease.op_id,
            "originating_fence": signed(lease.originating_fence(), "Agent originating fence").map_err(invalid)?,
            "open_payload_sha256": open_digest,
            "notice_sha256": &digest,
            "prior_revision": signed(current.revision, "Agent prior revision").map_err(invalid)?,
            "revision": signed(next.revision, "Agent notice revision").map_err(invalid)?,
            "log_head": signed(next.conversation.last_seq, "Agent notice sequence").map_err(invalid)?,
        };
        let log = AgentLogEntry {
            agent_id: current.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: next.updated_at.clone(),
            kind: kind.clone(),
        };
        let open_key = original.get_str("open_action_key").map_err(invalid)?;
        let mut admitted = current.clone();
        // Decode the exact persisted Open pin into the domain intent used by
        // the numbered sign-in validator.
        admitted.work.cleanup_debt.push(AgentCleanupDebt::open(
            open_key.to_owned(),
            open_digest.to_owned(),
        ));
        record_sandbox_sign_in(
            store,
            scope,
            &hierarchy.sandbox,
            &admitted,
            &next,
            lease,
            vec![kind],
        )
        .await?;
        let mut fields = agent_replacement_fields(&next)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            &row,
            &current,
            &next,
            &mut fields,
        )?;
        fields.insert(NOTICE, &witness);
        // Use the exact read revision for the log/aggregate compare-and-set.
        filter.insert(
            "revision",
            signed(current.revision, "Agent revision").map_err(invalid)?,
        );
        let operation = PublicationIdentity {
            key: self
                .context
                .keys()
                .supervisor_operation_key("startup_sign_in_notice")
                .to_string(),
            fingerprint: publication::request_digest(&witness)?,
            appended_at: next.updated_at.clone(),
        };
        projection::publish_starting_change(
            store,
            scope,
            &row,
            PublicationInput {
                operation: &operation,
                current: &current,
                next: &next,
                logs: std::slice::from_ref(&log),
                capacity: AppendCapacity::Normal,
                result_digest: publication::result_digest(&witness)?,
            },
            AggregateUpdate { fields, filter },
        )
        .await?;
        Ok(Confirmed::Applied(()))
    }
}

// The challenge appends to the fresh record even if an owner title or a
// newly admitted first prompt advanced the revision while Open was held.
// Ready and rollback still verify their original aggregate snapshots.
async fn matches_notice_agent(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    replay: Option<&Document>,
) -> Result<bool, ApplyError> {
    use crate::store::agent_log_segments::admission::first_message::command_witness;
    use layer2_core::sandbox::FirstMessageDelivery;

    let binding =
        crate::store::trigger_first_messages::require_receipt(store, current, scope.session())
            .await?;
    let claimed = &claim.agent;
    if claimed.conversation.first_message == current.conversation.first_message
        && matches_startup_record(row, current, claim)?
    {
        return Ok(true);
    }
    if current.revision <= claimed.revision {
        return Ok(false);
    }
    let mut expected = claimed.clone();
    expected.revision = current.revision;
    expected.updated_at.clone_from(&current.updated_at);
    if claimed.work.resolved_skills.is_none()
        && crate::store::startup_open::matches_new_skill_pin(row, current, claim)?
    {
        expected
            .work
            .resolved_skills
            .clone_from(&current.work.resolved_skills);
    }
    if expected.title != current.title {
        expected.title.clone_from(&current.title);
        expected.conversation.last_seq = expected
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
    }
    if claimed.conversation.first_message.is_none() && current.conversation.first_message.is_some()
    {
        let pending = command_witness(store, row, current, scope.session()).await?;
        if claim.first_command.is_some()
            || claim.first_command_hold.is_some()
            || binding.is_none()
            || !pending.pending
            || !current
                .conversation
                .first_message
                .as_ref()
                .is_some_and(|first| {
                    first.state == FirstMessageDelivery::Queued
                        && first.attempt == 0
                        && first.recovery_generation == 0
                })
        {
            return Ok(false);
        }
        expected
            .conversation
            .first_message
            .clone_from(&current.conversation.first_message);
        expected.conversation.last_seq = expected
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
    }
    if let Some(witness) = replay {
        let head = expected
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        if witness.get_i64("log_head").ok()
            == Some(signed(head, "Agent notice sequence").map_err(invalid)?)
        {
            expected.conversation.last_seq = head;
        }
    }
    Ok(
        expected.conversation.first_message == current.conversation.first_message
            && record_bson(&expected).map_err(invalid)? == record_bson(current).map_err(invalid)?,
    )
}

async fn record_sandbox_sign_in(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    sandbox: &Sandbox,
    current: &Agent,
    next: &Agent,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    agent_logs: Vec<AgentLogKind>,
) -> Result<(), ApplyError> {
    let mut admitted = current.clone();
    admitted.hydrate_operation_lease(Some(lease.clone()));
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next.clone(),
        worktree: None,
        appended_at: next.updated_at.clone(),
        sandbox_event: None,
        agent_logs,
    };
    let Some(next) = apply_agent_sign_in(sandbox, &admitted, &mutation)? else {
        return Ok(());
    };
    let revision =
        signed(sandbox.revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    let written = scope
        .update_one(
            &store.sandboxes,
            doc! {"_id": sandbox.id.as_str(), "revision":revision, "status":"active"},
            doc! {"$set":sandbox_replacement_fields(&next)?},
        )
        .await?;
    if written.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }
    crate::store::sandbox_usage::save::record_saved(store, scope.session(), &next, sandbox.revision)
        .await
        .map_err(event_error)
}

pub(in crate::store) async fn record_startup_sign_in_complete(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    sandbox: &Sandbox,
    current: &Agent,
    next: &Agent,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<(), cma_core_store::guarded::GuardedWriteError> {
    use cma_core_store::guarded::GuardedWriteError;
    record_sandbox_sign_in(store, scope, sandbox, current, next, lease, Vec::new())
        .await
        .map_err(|error| match error {
            ApplyError::Driver(error) => GuardedWriteError::Mongo(error),
            error => GuardedWriteError::Invalid(error.into_store().to_string()),
        })
}
