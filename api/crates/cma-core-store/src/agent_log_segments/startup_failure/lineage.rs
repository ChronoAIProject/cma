//! Refuse a claimed startup whose parents changed before its Agent was opened.
use cma_kit_mongo::{record_bson, signed, transactions::is_transaction_write_conflict};
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::sandbox::{
    agent_io::{CommandFailure, CommandFailureCode},
    lifecycle::ActiveOpLease,
    store::{AgentStartupClaim, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind, AgentPreparationStage, AgentStatus, SandboxEventKind,
    TypedFailure, Workspace, WorktreeStatus,
};
use mongodb::bson::{doc, Bson, Document};
use tokio::time::Instant;

use super::{
    application::{CheckSkills, FailCommand, ParentHold, StartingLog, StartupEnd},
    attempt::{await_attempt, rules::final_commit, OpenSession},
    claim::StartupHierarchy,
    notice::evidence::matches_startup_record,
    projection::{
        classification::{invalid, unavailable, ApplyError},
        publish_starting_change,
    },
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_failure_pacing::ownership::SETTLED_OPERATION,
    agent_log_segments::{
        log_store::{core_store, AgentLogs},
        publication,
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
        writer_plan::AppendCapacity,
    },
    agent_log_storage::publication_admission::PublicationIdentity,
    agent_stop_evidence::rules::required_value,
    conversation_checkpoint_storage::carry_fields,
    conversation_terminal_text::rules::next_sequence,
    guarded::{
        check_fence, lifecycle_admission_filter, transition_with_fence_where, GuardedWriteError,
    },
    sandbox_storage::{
        agent_records::agent_replacement_fields, retirement_receipt::TRANSACTION_ATTEMPTS,
    },
    sandbox_transactions::operation_phase_rules::{confirmed_transition, fence_refusal},
    transaction_terminal::{
        publication::{commit_transaction, confirm_precommit_abort},
        with_member_permit, GuardedSession, GuardedTerminal,
    },
    worktrees::worktree_replacement_fields,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    command_waits, lineage_step, refusal_admitted, refusal_end, same_operation, same_parents,
    unopened_startup, Lineage, LineageStep, ParentIdentity, RefusalEnd, StartedCommand,
};

/// What the refusal of a startup asks of the application.
pub struct LineageSteps<A> {
    pub open_session: OpenSession<A>,
    pub check_skills: CheckSkills,
    /// The parents are also read below a Workspace of another owner.
    pub parents: ParentHold<A>,
    pub end: StartupEnd<A>,
}

/// The parents that a refusal found. Its fingerprint and every later attempt depend on them.
#[derive(serde::Serialize, PartialEq, Eq)]
struct RejectedParents {
    sandbox_revision: u64,
    workspace: Workspace,
    worktree_revision: u64,
}

/// One refusal with the time that all its attempts write.
struct Refusal<'a> {
    claim: &'a AgentStartupClaim,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
    at: &'a str,
}

// formal: core — Compare a stored lease with the claimed one. | ActiveOpLease | Renewal may move only its end. | agent_log_segments::startup_failure::lineage::rules::same_operation
pub fn same_startup_operation(stored: &ActiveOpLease, claimed: &ActiveOpLease) -> bool {
    same_operation(&stored.observe(), &claimed.observe())
}

// formal: core — Compare the stored parents with the claimed ones by what never changes below a startup. | Typed parent records | The runtime and the home are compared by the equality of their types. | agent_log_segments::startup_failure::lineage::rules::same_parents
pub fn same_startup_parent_identity(held: &StartupHierarchy, claim: &AgentStartupClaim) -> bool {
    let (sandbox, workspace) = (&held.sandbox, &held.workspace);
    same_parents(
        &ParentIdentity {
            sandbox: sandbox.id.as_str(),
            sandbox_created: &sandbox.created_at,
            sandbox_fence: held.sandbox_fence,
            runtime: sandbox.runtime.as_ref(),
            generation: sandbox.lifecycle.runtime_generation_high_water,
            home: &sandbox.lifecycle.home,
            workspace: workspace.id.as_str(),
            workspace_name: &workspace.name,
            workspace_created: &workspace.created_at,
            workspace_fence: held.workspace_fence,
        },
        &ParentIdentity {
            sandbox: claim.sandbox.id.as_str(),
            sandbox_created: &claim.sandbox.created_at,
            sandbox_fence: claim.sandbox_fence,
            runtime: claim.sandbox.runtime.as_ref(),
            generation: claim.sandbox.lifecycle.runtime_generation_high_water,
            home: &claim.sandbox.lifecycle.home,
            workspace: claim.workspace.id.as_str(),
            workspace_name: &claim.workspace.name,
            workspace_created: &claim.workspace.created_at,
            workspace_fence: claim.workspace_fence,
        },
        (
            |held, claimed| held == claimed,
            |held, claimed| held == claimed,
        ),
    )
}

// formal: core — Select the row that was read while its lease and its deadline are live. | BSON | A row without a revision is refused. The server compares every field. | agent_stop_evidence::rules::required_value
pub fn startup_write_filter(
    row: &Document,
    claim: &AgentStartupClaim,
) -> Result<Document, GuardedWriteError> {
    let refused = |error: &dyn std::fmt::Display| GuardedWriteError::Invalid(error.to_string());
    Ok(doc! {
        "_id": claim.agent.id.as_str(),
        "status": "starting",
        "revision": required_value(row.get("revision"), refused(&"missing Agent revision"))?,
        "op_lease": row.get_document("op_lease").map_err(|error| refused(&error))?,
        "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(|error| refused(&error))?,
        "$expr": {"$and": [
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
            {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
        ]},
    })
}

/// Every attempt writes the same time. True means that the refusal is stored.
// formal: core — Refuse the startup while its operation is current. | tokio clock and MongoDB driver | Each attempt names its own rule, refusal_end. An ended operation opens no other session. | agent_log_segments::startup_failure::lineage::rules::refusal_admitted
pub async fn reject_lineage<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    steps: &LineageSteps<A>,
    claim: &AgentStartupClaim,
    scope_is_current: &(dyn Fn() -> bool + Sync),
    at: &str,
    deadline: Instant,
) -> Result<bool, SandboxStoreError> {
    let lease = &claim.lease;
    let untouched = claim.agent.has_no_runtime_effects();
    if !refusal_admitted(lease.op_kind, lease.phase, untouched) {
        return Ok(false);
    }
    let refusal = Refusal {
        claim,
        scope_is_current,
        at,
    };
    let mut rejected = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        await_attempt(deadline, attempt).await?;
        if !scope_is_current() {
            return Ok(false);
        }
        let member = &lease.owner_member;
        let (mut session, admission) = (steps.open_session)(
            store.application,
            member,
            deadline,
            "startup_reject_lineage",
        )
        .await?;
        let refused = refusal.attempt(store, steps, &mut session, &mut rejected, attempt);
        if let Some(refused) = with_member_permit(admission, refused).await? {
            return Ok(refused);
        }
    }
    Err(SandboxStoreError::Conflict)
}

impl Refusal<'_> {
    // formal: core — Write the refusal once and commit only a current one. | MongoDB driver | The commit names its own rule, final_commit. A write conflict starts again only after a confirmed abort. | agent_log_segments::startup_failure::lineage::rules::refusal_end
    async fn attempt<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &LineageSteps<A>,
        session: &mut GuardedSession,
        rejected: &mut Option<RejectedParents>,
        attempt: usize,
    ) -> Result<Option<bool>, SandboxStoreError> {
        let mut scope = TransactionScope::start(session)
            .await
            .map_err(unavailable)?;
        let written = self.write(store, steps, &mut scope, rejected).await;
        let session = scope.release();
        let current = (self.scope_is_current)();
        let refused = refusal_end(
            written,
            conflicting,
            || current,
            attempt,
            TRANSACTION_ATTEMPTS,
        );
        match refused {
            RefusalEnd::Commit => {}
            RefusalEnd::Keep => {
                session.abort_guarded().await.map_err(unavailable)?;
                return Ok(Some(false));
            }
            RefusalEnd::Repeat(error) => {
                if confirm_precommit_abort(session).await {
                    return Ok(None);
                }
                return Err(error.into_store());
            }
            RefusalEnd::Fail(error) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return Err(error.into_store());
            }
        }
        let committed = final_commit(commit_transaction(session).await).map_err(unavailable)?;
        Ok(committed.then_some(true))
    }

    // formal: core — Publish the refusal of an unopened startup below changed parents. | MongoDB driver | The fence, the row, the parents and the first command are checked in this order before any write. The receiver is fenced before the parents. | agent_log_segments::startup_failure::lineage::rules::command_waits
    async fn write<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &LineageSteps<A>,
        scope: &mut TransactionScope<'_>,
        rejected: &mut Option<RejectedParents>,
    ) -> Result<bool, ApplyError> {
        let (claim, check_skills) = (self.claim, steps.check_skills);
        let LineageSteps {
            parents: hold, end, ..
        } = steps;
        let Some((row, current)) = self.unopened(store, check_skills, scope).await? else {
            return Ok(false);
        };
        let found = (hold.read)(store.application, &current, scope.session()).await?;
        let Some((held, parents)) = self.changed(found, rejected.as_ref())? else {
            return Ok(false);
        };
        let parents = rejected.insert(parents);
        let command =
            (end.read_command)(store.application, &row, &current, scope.session()).await?;
        let stored = StartedCommand {
            receipt: command.receipt.as_ref(),
            hold: command.hold.as_deref(),
        };
        let claimed = StartedCommand {
            receipt: claim.first_command.as_ref(),
            hold: claim.first_command_hold.as_deref(),
        };
        let same = |stored: &_, claimed: &_| stored == claimed;
        let member = &claim.lease.owner_member;
        let (epoch, fence_receiver) = (claim.receiver_epoch, hold.fence_receiver);
        if !command_waits(&stored, &claimed, command.pending, same)
            || !fence_receiver(
                store.application,
                &current.id,
                member,
                epoch,
                scope.session(),
            )
            .await?
            || !(hold.pin)(store.application, &held, scope.session()).await?
        {
            return Ok(false);
        }
        self.publish(store, end, scope, &row, &current, parents)
            .await?;
        Ok(true)
    }

    /// An open pin can outlive its writer and may already have reached the receiver. Such an
    /// operation still needs the ordinary rollback and Purge.
    // formal: core — Read the claimed Agent only while nothing of its startup is stored. | BSON, MongoDB driver and the application's skill policy | A changed fence reads no row. | agent_log_segments::startup_failure::lineage::rules::unopened_startup
    async fn unopened<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        check_skills: CheckSkills,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<(Document, Agent)>, ApplyError> {
        let claim = self.claim;
        let id = claim.agent.id.as_str();
        let held = check_fence(store.agents, scope.session(), id, claim.lease.op_fence).await?;
        if fence_refusal::<()>(held).is_some() {
            return Ok(None);
        }
        let live = |end: &str| doc! {"$gt": [end, {"$toLong": "$$NOW"}]};
        let filter = doc! {
            "_id": id, "status": "starting",
            "revision": signed(claim.agent.revision, "Agent revision").map_err(invalid)?,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
            "startup_open_payload": {"$exists": false},
            "startup_open_provenance": {"$exists": false},
            "startup_purge_reservation": {"$exists": false},
            "runtime_attachment": {"$in": [Bson::Null]},
            "$expr": {"$and": [live("$op_lease.lease_until_ms"), live("$op_lease.deadline_at_ms")]},
        };
        let read = store.agents.find_one(filter);
        let read = read.comment("agent.startup_lineage");
        let Some(row) = read.session(scope.session()).await? else {
            return Ok(None);
        };
        let current = P::read_agent(&row)?;
        let stored = current.operation_lease().map(ActiveOpLease::observe);
        let unopened = unopened_startup(
            current.has_no_runtime_effects(),
            stored.as_ref(),
            &claim.lease.observe(),
            || matches_startup_record(&row, &current, claim, check_skills),
        )?;
        Ok(unopened.then_some((row, current)))
    }

    // formal: core — Return the parents that refuse this startup. | Typed parent records | A repeated attempt that finds other parents is a conflict. | agent_log_segments::startup_failure::lineage::rules::lineage_step
    fn changed(
        &self,
        found: Option<StartupHierarchy>,
        rejected: Option<&RejectedParents>,
    ) -> Result<Option<(StartupHierarchy, RejectedParents)>, ApplyError> {
        let claim = self.claim;
        let found = found.map(|held| {
            let parents = RejectedParents {
                sandbox_revision: held.sandbox.revision,
                workspace: held.workspace.clone(),
                worktree_revision: held.worktree.revision,
            };
            (held, parents)
        });
        let lineage = found.as_ref().map(|(held, parents)| {
            let lineage = Lineage {
                claimed_parents: same_startup_parent_identity(held, claim)
                    && held.worktree == claim.worktree,
                owner: held.workspace.owner.as_str(),
                agent_owner: claim.agent.owner.as_str(),
                commit: held.workspace.resolved_commit.as_deref(),
                base: held.worktree.base_commit.as_str(),
            };
            (lineage, parents)
        });
        let lineage = lineage
            .as_ref()
            .map(|(lineage, parents)| (lineage, *parents));
        match lineage_step(lineage, rejected, |before, now| before == now) {
            LineageStep::Keep => Ok(None),
            LineageStep::Conflict => Err(SandboxStoreError::Conflict.into()),
            LineageStep::Reject => Ok(found),
        }
    }

    // formal: core — Fail the Agent, its Worktree and its first command, then end the lease. | BSON and MongoDB driver | Every write must match its exact row, and any other result is a conflict. | sandbox_transactions::operation_phase_rules::confirmed_transition
    async fn publish<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        end: &StartupEnd<A>,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
        parents: &RejectedParents,
    ) -> Result<(), ApplyError> {
        let claim = self.claim;
        let lease = &claim.lease;
        let (next, log) = self.failed(current)?;
        let mut fields = agent_replacement_fields(&next)?;
        carry_fields(row, current, &next, &mut fields)?;
        let id = current.id.as_str();
        let mut predicate = startup_write_filter(row, claim)?;
        predicate.insert("startup_open_payload", doc! {"$exists": false});
        predicate.insert("startup_open_provenance", doc! {"$exists": false});
        let filter = lifecycle_admission_filter(id, Some(lease.op_fence), "starting", predicate)?;
        let key = lease
            .effect_keys(id)
            .supervisor_operation_key("reject_startup_lineage");
        let operation = PublicationIdentity {
            key: key.to_string(),
            fingerprint: publication::request_digest(&(lease.op_fence, parents, &log))?,
            appended_at: self.at.to_owned(),
        };
        let input = PublicationInput {
            operation: &operation,
            current,
            next: &next,
            logs: std::slice::from_ref(&log),
            capacity: AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(&next)?,
        };
        let aggregate = AggregateUpdate { fields, filter };
        let starting = StartingLog {
            store,
            complete: end.complete_log,
        };
        publish_starting_change(&starting, scope, row, input, aggregate).await?;
        self.fail_worktree(store, scope).await?;
        let ended = SandboxEventKind::AgentStatusChanged {
            agent_id: current.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        };
        let (sandbox, at) = (&current.sandbox_id, self.at.to_owned());
        (end.append_event)(store.application, scope.session(), sandbox, at, ended)
            .await
            .map_err(ApplyError::event)?;
        self.fail_command(store.application, end.fail_command, scope)
            .await?;
        let revision = signed(next.revision, "Agent revision").map_err(invalid)?;
        let own = doc! {
            "revision": revision,
            "op_lease": row.get_document("op_lease").map_err(invalid)?,
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        };
        let settled = doc! {
            "$set": {(SETTLED_OPERATION): {
                "operation_id": &lease.op_id,
                "op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
                "observation_generation": revision,
            }},
            "$unset": {
                "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
                "op_lease.phase": "", "op_lease.admitted_fence": "", "startup_receiver_epoch": "",
            },
        };
        let agents = store.agents;
        let (session, fence) = (scope.session(), lease.op_fence);
        let ended = transition_with_fence_where(agents, session, id, fence, "failed", own, settled);
        if confirmed_transition(ended.await?) != Confirmed::Applied(()) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Fail the Agent with one log row for its preparation. | Layer 2 Agent | The failure is the same for every changed parent. | conversation_terminal_text::rules::next_sequence
    fn failed(&self, current: &Agent) -> Result<(Agent, AgentLogEntry), ApplyError> {
        let failure = TypedFailure {
            class: "agent_lineage_invalid".into(),
            detail: "agent parent records do not describe the same runtime resources".into(),
        };
        let mut next = current.clone();
        next.fail(failure.clone(), self.at.to_owned())
            .map_err(invalid)?;
        next.work.settle(self.at.to_owned());
        next.conversation.last_seq = next_sequence(current.conversation.last_seq)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let log = AgentLogEntry {
            agent_id: current.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: self.at.to_owned(),
            kind: AgentLogKind::InitialPreparationFailed {
                stage: AgentPreparationStage::AddWorktree,
                failure,
            },
        };
        Ok((next, log))
    }

    // formal: core — Fail exactly the claimed Worktree. | Layer 2 Worktree and MongoDB driver | The filter names its status and its revision. | agent_access_requests::worker_rules::exactly_one_match
    async fn fail_worktree(
        &self,
        store: AgentLogs<'_, impl Sync, impl ReadPort>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(), ApplyError> {
        let claimed = &self.claim.worktree;
        let mut failed = claimed.clone();
        failed.transition(WorktreeStatus::Failed).map_err(invalid)?;
        let filter = doc! {
            "_id": claimed.id.as_str(), "status": "creating",
            "revision": signed(claimed.revision, "Worktree revision").map_err(invalid)?,
        };
        let update = doc! {"$set": worktree_replacement_fields(&failed)?};
        let trees = core_store(store).worktree_rows();
        let written = scope.update_one(&trees, filter, update).await?;
        if !exactly_one_match(written.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    // formal: blocked — Fail the first command of the claim, if it has one. | Application command store | The command was compared with the claim before. | agent_startup_lineage::a_refused_startup_fails_only_its_waiting_command
    async fn fail_command<A>(
        &self,
        store: &A,
        fail_command: FailCommand<A>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(), ApplyError> {
        let claim = self.claim;
        let Some(receipt) = &claim.first_command else {
            return Ok(());
        };
        let failure = CommandFailure {
            code: CommandFailureCode::AgentUnavailable,
            at: self.at.to_owned(),
        };
        let (fence, hold) = (claim.lease.op_fence, claim.first_command_hold.as_deref());
        fail_command(store, scope.session(), fence, receipt, hold, &failure)
            .await
            .map_err(ApplyError::command)
    }
}

// formal: blocked — Ask the driver whether its own error is a write conflict. | MongoDB driver | Decided by cma_kit_mongo::transactions::is_transaction_write_conflict. An error of the store never is. | agent_startup_lineage::a_refusal_is_committed_only_while_it_is_current
fn conflicting(error: &ApplyError) -> bool {
    matches!(error, ApplyError::Driver(error) if is_transaction_write_conflict(error))
}
