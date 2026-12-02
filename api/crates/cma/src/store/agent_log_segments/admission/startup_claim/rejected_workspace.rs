use super::*;
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::agent_log_segments::{
    admission::first_message,
    publication::{self, PublicationIdentity},
    writer_commit::{self, AggregateUpdate, PublicationInput},
};
use crate::store::agent_worker_transaction::{segmented, StartupHierarchy};
use cma_am_mongo_primitives::guarded::transition_with_fence_where;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::{AgentLogEntry, AgentStatus, SandboxEventKind, WorktreeStatus};

pub(super) struct Rejection<'a> {
    pub row: &'a Document,
    pub agent: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub hierarchy: &'a StartupHierarchy,
    pub predicate: Document,
    pub now_ms: i64,
}

impl Rejection<'_> {
    pub(super) async fn settle(
        self,
        store: &MongoSandboxStore,
        member: &str,
        scope: &mut TransactionScope<'_>,
    ) -> Result<bool, GuardedWriteError> {
        let Self {
            row,
            agent,
            lease,
            hierarchy,
            predicate,
            now_ms,
        } = self;
        // An Open pin or rollback reservation requires the ordinary effect recovery path.
        if lease.phase != OpExecPhase::Executing
            || hierarchy.worktree.status != WorktreeStatus::Creating
            || agent.requested_stop_reason.is_some()
            || !agent.startup_has_no_runtime_effects()
            || [
                "startup_open_payload",
                "startup_open_provenance",
                "startup_purge_reservation",
                "runtime_attachment",
                "startup_ready_receipt",
                "op_rollback_cause",
            ]
            .iter()
            .any(|field| row.contains_key(field))
        {
            return Ok(false);
        }
        let filter = doc! {"$and": [
            predicate,
            doc! {"revision": i64::try_from(agent.revision).map_err(invalid)?,
                "op_lease": row.get_document("op_lease").map_err(invalid)?,
                "channel_history_seal": {"$exists": false}},
        ]};
        if transition_with_fence_where(
            &store.agents,
            scope.session(),
            agent.id.as_str(),
            lease.op_fence,
            "starting",
            filter.clone(),
            doc! {"$inc": {"agent_startup_claim_revision": 1_i64}},
        )
        .await?
            != TransitionOutcome::Applied
        {
            return Ok(false);
        }
        let epoch = store
            .agent_ownership
            .as_ref()
            .and_then(|_| execution_owner())
            .map(|owner| owner.epoch);
        if !agent_worker_transaction::fence_startup_receiver(
            store,
            &agent.id,
            member,
            epoch,
            scope.session(),
        )
        .await?
            || !agent_worker_transaction::pin_startup_hierarchy(store, hierarchy, scope.session())
                .await?
        {
            return Ok(false);
        }
        let first = first_message::command_witness(store, row, agent, scope.session()).await?;
        if first.receipt.is_some() && !first.pending {
            return Ok(false);
        }
        let elapsed = std::time::Duration::from_millis(u64::try_from(now_ms).map_err(invalid)?);
        let at = layer2_core::rfc3339_at(
            std::time::UNIX_EPOCH
                .checked_add(elapsed)
                .ok_or_else(|| invalid("invalid Agent startup rejection timestamp"))?,
        );
        let (next, logs) = agent
            .reject_startup_workspace(lease, &at)
            .map_err(invalid)?;
        if !publish_failure(store, scope, row, agent, &next, lease, &logs, filter).await? {
            return Ok(false);
        }
        if let Some(receipt) = first.receipt.as_ref() {
            store
                .settle_startup_failure(
                    scope.session(),
                    lease.op_fence,
                    receipt,
                    first.hold.as_deref(),
                    &CommandFailure {
                        at: at.clone(),
                        code: CommandFailureCode::AgentUnavailable,
                    },
                )
                .await
                .map_err(first_message::command_guard_error)?;
        }
        crate::store::sandbox_events::append_in_transaction(
            store,
            scope.session(),
            &agent.sandbox_id,
            at,
            SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from: AgentStatus::Starting,
                to: AgentStatus::Failed,
            },
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Driver(error) => error.into(),
            crate::store::sandbox_events::TransactionEventError::Domain(error) => invalid(error),
        })?;
        let finished = guarded_update!(
            &store.agents, scope.session(), agent.id.as_str(), lease.op_fence, "failed",
            doc! {
                "$set": {(SETTLED_OPERATION): {
                    "operation_id": &lease.op_id,
                    "op_fence": i64::try_from(lease.op_fence).map_err(invalid)?,
                    "observation_generation": i64::try_from(next.revision).map_err(invalid)?,
                }},
                "$unset": {
                    "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                    "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "", "op_lease.phase": "",
                    "op_lease.admitted_fence": "", "startup_receiver_epoch": "",
                },
            }
        ).await?;
        Ok(finished == TransitionOutcome::Applied)
    }
}

#[allow(clippy::too_many_arguments)]
async fn publish_failure(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    current: &Agent,
    next: &Agent,
    lease: &ActiveOpLease,
    logs: &[AgentLogEntry],
    filter: Document,
) -> Result<bool, GuardedWriteError> {
    let mut fields = agents::agent_replacement_fields(next).map_err(invalid)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        row,
        current,
        next,
        &mut fields,
    )
    .map_err(invalid)?;
    if crate::store::agent_log_segments::read_format(row)
        .map_err(invalid)?
        .is_none()
    {
        return segmented::write_startup_legacy(
            store,
            scope.session(),
            current,
            next,
            logs,
            fields,
            filter,
        )
        .await
        .map(|outcome| outcome == TransitionOutcome::Applied);
    }
    let operation = PublicationIdentity {
        key: lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("reject_agent_workspace")
            .to_string(),
        fingerprint: publication::request_digest(&(next, logs)).map_err(invalid)?,
        appended_at: next.updated_at.clone(),
    };
    writer_commit::publish_existing(
        store,
        scope,
        PublicationInput {
            operation: &operation,
            current,
            next,
            logs,
            capacity: crate::store::agent_log_integrity::AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(next).map_err(invalid)?,
        },
        AggregateUpdate { fields, filter },
    )
    .await
    .map_err(|error| match error {
        crate::store::agent_log_integrity::TransactionLogError::Driver(error) => error.into(),
        crate::store::agent_log_integrity::TransactionLogError::Domain(error) => invalid(error),
    })?;
    Ok(true)
}
