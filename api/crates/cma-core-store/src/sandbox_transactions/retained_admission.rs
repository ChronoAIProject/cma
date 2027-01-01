//! Admit a Pause, a Revive or an image update on a retained Sandbox.
//!
//! The operation is written together with the change of every Agent. An Agent
//! whose log has segments is published before its Sandbox, every other one
//! after it. Steps of other owners are passed as functions and run in the same
//! transaction.

use super::image_update_admission::receiver_epoch;
pub use super::lifecycle_command_rules::CreditHold;
use super::operation_phase_rules::fence_refusal;
use super::pause_source::can_admit_inactivity_pause;
pub use super::retained_admission_rules::RetainedPauseCause;
use super::retained_admission_rules::{
    following_generation, interruption_position, number_after, parking_step, pausable_generation,
    pause_accepts_cohort, pause_reason, pause_runtime_agrees, quiet_pause_step,
    revive_takes_followup, saved_generation, stored_pause_cause, update_parking_kind,
    update_parks_agent, AgentActivity, ParkedEntry, ParkingStep, PauseReason, QuietPause,
    SavedGeneration,
};
use super::retained_agents::rules::publishes_after_scope;
use super::retained_agents::{AgentChange, RetainedAgentCalls};
use super::revive_command_settlement::REVIVE_TRIGGER_COMMAND;
use super::revive_publication::admission::{
    RetainedOperation, ReviveAdmissionCalls, ReviveCandidate,
};
use super::revive_publication::rules::{planned_revive_matches, revived_agent_is_own};
use super::{conflict, corrupt, ApplyError};
use crate::agent_commands::records::integer;
use crate::agent_log_segments::read_format;
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::guarded::check_fence;
use crate::retained_revive_agents::{
    retained_agents, verify_pause_profile_roster, RetainedAgentPublication,
};
use crate::sandbox_storage::record_rules::stored_number_matches;
use crate::work_schema::envelope::rules::StoredGeneration;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AdmissionRequest, MajorOpKind};
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, Sandbox, SandboxReviveCause, Workspace,
};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;
use serde::Serialize;

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// Fields cleared when a new retained operation replaces the previous one.
pub const RETAINED_OPERATION_RESET_FIELDS: &[&str] = &[
    "op_retry_at_ms",
    "op_rollback_cause",
    "op_committed_phase",
    REVIVE_TRIGGER_COMMAND,
    "op_revive_dispatch",
    "op_revive_receipt_sha256",
    "op_revive_receiver_predecessor",
    "op_revive_rollback_sha256",
    "op_revive_rollback_suspend_permit",
    "op_runtime_transition_permit",
    "op_pause_receipt_sha256",
];

/// Compare a stored shard or epoch, accepting either BSON integer width.
// formal: core — Compare the signed integer read from the actual field. | sandbox_storage::record_rules::stored_number_matches
pub fn numeric_matches(value: &Bson, expected: i64) -> bool {
    stored_number_matches(integer(value), expected)
}

/// A Revive on the image that the Sandbox already ran. A caller that admits an
/// update of a paused Sandbox names its authorized target.
pub struct SameImageRevive<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub cause: SandboxReviveCause,
    pub at: &'a str,
    pub pending_followup_update: Option<&'a str>,
}

/// A Pause that keeps the Home. `C` is the evidence of a credit stop.
pub struct RetainedPause<'a, C> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub at: &'a str,
    pub cause: RetainedPauseCause<'a, C>,
    pub notice: Option<String>,
}

/// What the admission of a Pause did with the Agents and their Sandbox.
pub enum PauseCohortStage<'session> {
    Staged(&'session mut ClientSession, Sandbox),
    Held(CreditHold),
}

/// The name of the next operation, and the time of the database when it was read before.
#[derive(Clone, Copy)]
pub struct NextOperation<'a> {
    pub kind: MajorOpKind,
    pub id: &'a str,
    pub member: &'a str,
    pub admitted_at_ms: Option<i64>,
}

/// The turn that a Pause interrupted, with the log entry that ended it.
#[derive(Clone, Copy)]
pub struct InterruptedTurn<'a> {
    pub pause: &'a ActiveOpLease,
    pub previous: &'a Agent,
    pub agent_fence: u64,
    pub cutoff: &'a AgentLogEntry,
}

/// What every admission asks the owner of the operations.
pub struct AdmissionSteps<S> {
    /// Refuse a row that changed, or that this operation may not start from.
    pub validate: fn(&Document, &Sandbox, AdmissionRequest<'_>) -> Result<(), ApplyError>,
    pub successor: for<'a> fn(&'a S, &'a Document, NextOperation<'a>) -> Step<'a, ActiveOpLease>,
}

/// The steps of a Pause that belong to other owners. `L` is an audited Agent
/// log and `C` the evidence of a credit stop.
pub struct PauseAdmissionCalls<S, L, C> {
    pub steps: AdmissionSteps<S>,
    pub agents: RetainedAgentCalls<S, L>,
    pub read_workspace: fn(&Document) -> Result<Workspace, SandboxStoreError>,
    pub operation_fields: fn(&Document, &Sandbox, u64) -> Result<Document, ApplyError>,
    pub stage: for<'a> fn(&'a S, &'a mut ClientSession, RetainedOperation<'a>) -> Step<'a, ()>,
    /// Check the settled turns, the controls and the standing of the payer.
    pub hold_credit: for<'a, 's> fn(
        &'a S,
        &'a mut TransactionScope<'s>,
        &'a Sandbox,
        &'a [Agent],
        &'a C,
    ) -> Step<'a, Option<CreditHold>>,
    pub settle_turn: for<'a> fn(&'a S, &'a mut ClientSession, InterruptedTurn<'a>) -> Step<'a, ()>,
}

/// One Agent that the operation parks.
struct ParkedAgent<'a> {
    row: &'a Document,
    previous: &'a Agent,
    change: SandboxLifecycleAgentMutation,
}

// formal: no decision — Borrow what the Agent still has to do.
fn activity(agent: &Agent) -> AgentActivity<u64, &layer2_core::sandbox::AgentStopReason> {
    AgentActivity {
        active_turn: agent.conversation.active_turn,
        settled: agent.work.is_settled(),
        stop_reason: agent.requested_stop_reason.as_ref(),
        queued: agent.conversation.queued_messages.len(),
    }
}

/// The stored type of the generation, with both integer widths as one number.
// formal: blocked — Name what the row stores. | BSON | No choice here. pause_runtime_agrees and saved_generation judge it. | retained_admission::a_row_of_another_generation_admits_no_pause
fn stored_generation(row: &Document) -> StoredGeneration {
    match row.get("runtime_generation") {
        None => StoredGeneration::Absent,
        Some(Bson::Null) => StoredGeneration::Null,
        Some(Bson::Int32(value)) => StoredGeneration::Integer(i64::from(*value)),
        Some(Bson::Int64(value)) => StoredGeneration::Integer(*value),
        Some(_) => StoredGeneration::Other,
    }
}

// formal: no decision — Select every Agent of the Sandbox that still lives.
fn live_agents(sandbox: &Sandbox) -> Document {
    doc! {
        "sandbox_id": sandbox.id.as_str(),
        "status": {"$in": ["starting", "ready", "working", "waiting_approval", "paused"]},
    }
}

/// The pausing Sandbox and the fields of its operation.
#[doc(hidden)]
// formal: blocked — Judge the cause and the running runtime, start the Pause, then build the fields of its row. | BSON and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::pause_source::can_admit_inactivity_pause, sandbox_transactions::retained_admission_rules::pausable_generation, sandbox_transactions::retained_admission_rules::pause_runtime_agrees, sandbox_transactions::retained_admission_rules::pause_reason and sandbox_transactions::retained_admission_rules::stored_pause_cause. | retained_admission::a_row_of_another_generation_admits_no_pause
pub fn pausing_sandbox<C>(
    expected: &Sandbox,
    row: &Document,
    request: RetainedPause<'_, C>,
    lease: &ActiveOpLease,
    operation_fields: fn(&Document, &Sandbox, u64) -> Result<Document, ApplyError>,
) -> Result<(Sandbox, Document), ApplyError> {
    let eligible_at = match request.cause {
        RetainedPauseCause::Inactivity { eligible_at } => {
            if !can_admit_inactivity_pause(
                layer2_core::seconds_from_rfc3339(request.at),
                layer2_core::seconds_from_rfc3339(eligible_at),
                expected.profile.always_on,
            ) {
                return Err(conflict());
            }
            Bson::from(eligible_at)
        }
        _ => Bson::Null,
    };
    let runtime = expected.runtime.as_ref().ok_or_else(conflict)?;
    let generation = pausable_generation(runtime.provision_generation).ok_or_else(conflict)?;
    let generation = signed(generation, "runtime generation").map_err(corrupt)?;
    if !pause_runtime_agrees(&runtime.runtime_version, stored_generation(row), generation) {
        return Err(conflict());
    }
    let mut next = expected.clone();
    next.begin_pause(request.at.into(), request.notice, lease.clone())
        .map_err(|_| conflict())?;
    let mut fields = operation_fields(row, &next, request.owner_epoch)?;
    let observed = signed(request.owner_epoch, "owner epoch").map_err(corrupt)?;
    let epoch = receiver_epoch(row, expected, request.owner_member, observed)?;
    fields.insert("owner_epoch", epoch);
    fields.insert("runtime_generation", generation);
    fields.insert("runtime_image", &runtime.runtime_version);
    let reason = pause_reason(&request.cause);
    fields.insert("op_pause_cause", stored_pause_cause(reason));
    fields.insert("op_pause_eligible_at", eligible_at);
    let original = QuiescenceTarget::RetainedRuntime {
        runtime_id: runtime.runtime_id.clone(),
        boot_id: runtime.boot_id.clone().ok_or_else(conflict)?,
        home_identity: next
            .retained_home_recovery()
            .ok_or_else(conflict)?
            .home_identity
            .clone(),
    };
    fields.insert(
        "op_quiescence_target",
        bson::serialize_to_bson(&original).map_err(corrupt)?,
    );
    fields.insert("op_revive_credential_renewal", Bson::Null);
    next.hydrate_operation_lease(Some(lease.clone()));
    Ok((next, fields))
}

/// Write the pausing Sandbox in the running transaction.
// formal: blocked — Stage the operation that pausing_sandbox built. | MongoDB transaction | No choice here. | retained_admission::a_refused_pause_writes_nothing
pub async fn stage_pausing_sandbox<S, L, C>(
    store: &S,
    session: &mut ClientSession,
    (expected, row): (&Sandbox, &Document),
    request: RetainedPause<'_, C>,
    lease: &ActiveOpLease,
    calls: &PauseAdmissionCalls<S, L, C>,
) -> Result<Sandbox, ApplyError> {
    let (next, fields) = pausing_sandbox(expected, row, request, lease, calls.operation_fields)?;
    let operation = RetainedOperation {
        previous: expected,
        row,
        next: &next,
        lease,
        fields,
    };
    (calls.stage)(store, session, operation).await?;
    Ok(next)
}

/// What a Pause makes of one Agent. An Agent that it keeps has no change.
///
/// A starting Agent has its own admission and waits for an active Sandbox. It
/// is kept across the Pause and across its cancellation.
#[doc(hidden)]
// formal: core — Refuse a foreign Agent as corrupt, then keep, refuse or park it. | sandbox_transactions::retained_admission_rules::parking_step
pub fn paused_change(
    sandbox: &Sandbox,
    agent: &Agent,
    at: &str,
) -> Result<Option<SandboxLifecycleAgentMutation>, ApplyError> {
    if !revived_agent_is_own(
        (agent.sandbox_id.as_str(), agent.owner.as_str()),
        (sandbox.id.as_str(), sandbox.owner.as_str()),
    ) {
        return Err(corrupt("Pause Agent lineage differs from the parent"));
    }
    match parking_step(
        agent.status,
        agent.conversation.active_turn,
        agent.conversation.turn_timeout.as_ref(),
    ) {
        ParkingStep::Keep => Ok(None),
        ParkingStep::Refuse => Err(conflict()),
        ParkingStep::Park => prepare_parked_agent(agent, at).map(Some),
    }
}

/// What an image update makes of one Agent. Every Agent must be idle.
#[doc(hidden)]
// formal: core — Refuse an Agent that an update may not park. | sandbox_transactions::retained_admission_rules::update_parks_agent
pub fn updated_change(
    sandbox: &Sandbox,
    agent: &Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, ApplyError> {
    if !update_parks_agent(
        (agent.sandbox_id.as_str(), agent.owner.as_str()),
        (sandbox.id.as_str(), sandbox.owner.as_str()),
        agent.status,
        &activity(agent),
        agent.conversation.turn_timeout.as_ref(),
    ) {
        return Err(conflict());
    }
    prepare_parked_agent(agent, at)
}

/// Refuse a Pause that waits for quiet while one of its Agents still works.
#[doc(hidden)]
// formal: core — Only a waiting Pause needs the stored cohort. | sandbox_transactions::retained_admission_rules::quiet_pause_step
pub fn require_quiet_agents(reason: PauseReason, agents: &[Agent]) -> Result<(), ApplyError> {
    let mut step = quiet_pause_step(reason, None);
    if step == QuietPause::Check {
        let observed: Vec<_> = agents
            .iter()
            .map(|agent| (agent.status, activity(agent)))
            .collect();
        step = quiet_pause_step(reason, Some(pause_accepts_cohort(&observed)));
    }
    match step {
        QuietPause::Accept => Ok(()),
        QuietPause::Check | QuietPause::Refuse => Err(conflict()),
    }
}

/// The log entry that ended the running turn of a parked Agent.
#[doc(hidden)]
// formal: blocked — Find the first interruption in the new entries and take its sequence. | Layer 2 AgentLogKind | Decided by sandbox_transactions::retained_admission_rules::interruption_position and sandbox_transactions::retained_admission_rules::number_after. | retained_admission::the_cutoff_keeps_the_sequence_of_its_entry
pub fn interrupted_turn(
    previous: &Agent,
    logs: &[AgentLogKind],
    at: &str,
) -> Result<Option<AgentLogEntry>, ApplyError> {
    let entries = logs.iter().map(|kind| match kind {
        AgentLogKind::TurnInterrupted { .. } => ParkedEntry::TurnInterrupted,
        _ => ParkedEntry::Other,
    });
    let entries: Vec<_> = entries.collect();
    let Some(index) = interruption_position(&entries) else {
        return Ok(None);
    };
    let seq = number_after(previous.conversation.last_seq, index as u64)
        .and_then(|before| number_after(before, 1))
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    Ok(Some(AgentLogEntry {
        agent_id: previous.id.clone(),
        seq,
        appended_at: at.to_owned(),
        kind: logs[index].clone(),
    }))
}

/// Park one Agent and close what only the outgoing runtime could settle.
#[doc(hidden)]
// formal: blocked — End the turn, the open write and the first message, then pause the Agent and count its new entries. | Layer 2 Agent aggregate | Decided by sandbox_transactions::retained_admission_rules::number_after. | retained_admission::parking_forgets_a_write_the_outgoing_runtime_cannot_report
pub fn prepare_parked_agent(
    current: &Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, ApplyError> {
    let mut agent = current.clone();
    let mut logs = Vec::with_capacity(3);
    logs.extend(agent.conversation.interrupt_active_turn());
    // Nothing that only the outgoing runtime could settle stays open across the park.
    agent.conversation.drop_unresolved_operation();
    let first = agent.conversation.fail_interrupted_first_message(at);
    logs.extend(first.map_err(corrupt)?);
    agent.conversation.turn_timeout = None;
    agent
        .transition(AgentStatus::Paused, at.to_owned(), None)
        .map_err(|_| conflict())?;
    logs.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Paused,
    });
    agent.conversation.last_seq = number_after(agent.conversation.last_seq, logs.len() as u64)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent.work.settle(at.to_owned());
    agent.work.next_fence = number_after(agent.work.next_fence, 1).ok_or_else(conflict)?;
    agent.validate_conversation().map_err(corrupt)?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs,
    })
}

/// Whether the cause of a Revive is an explicit request.
// formal: blocked — Read the request from the actual cause. | Layer 2 SandboxReviveCause | Decided by sandbox_transactions::retained_admission_rules::revive_takes_followup. | retained_admission::only_an_explicit_request_takes_a_different_image
fn explicit_request(cause: SandboxReviveCause) -> bool {
    match cause {
        SandboxReviveCause::ExplicitRequest => true,
        SandboxReviveCause::AgentMessage
        | SandboxReviveCause::WorkspaceCreation
        | SandboxReviveCause::AgentCreation
        | SandboxReviveCause::TriggerLaunch
        | SandboxReviveCause::ImageDrift
        | SandboxReviveCause::RuntimeLost => false,
    }
}

/// The reviving Sandbox with its next generation and the update that waits for it.
#[doc(hidden)]
// formal: blocked — Judge the waiting update, take the next generation, then start the Revive. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::retained_admission_rules::revive_takes_followup, sandbox_transactions::retained_admission_rules::saved_generation and sandbox_transactions::retained_admission_rules::following_generation. | retained_admission::a_revive_takes_the_next_unused_generation
pub fn reviving_sandbox(
    expected: &Sandbox,
    row: &Document,
    request: &SameImageRevive<'_>,
    lease: &ActiveOpLease,
) -> Result<Sandbox, ApplyError> {
    let image = expected
        .retained_runtime_binding()
        .map(|binding| binding.runtime_version.as_str())
        .ok_or_else(conflict)?;
    let requested = explicit_request(request.cause);
    if !revive_takes_followup(request.pending_followup_update, image, requested) {
        return Err(conflict());
    }
    let used = match saved_generation(stored_generation(row)) {
        SavedGeneration::Used(used) => used,
        SavedGeneration::Negative => {
            return Err(corrupt("negative Sandbox runtime generation"));
        }
        SavedGeneration::Invalid => return Err(corrupt("invalid Sandbox runtime generation")),
    };
    let generation = following_generation(used, expected.lifecycle.runtime_generation_high_water)
        .ok_or_else(conflict)?;
    let mut next = expected.clone();
    next.begin_revive(request.at.into(), lease.clone())
        .map_err(|_| conflict())?;
    next.lifecycle.runtime_generation_high_water = generation;
    next.hydrate_pending_followup_update(request.pending_followup_update.map(str::to_owned))
        .map_err(|_| conflict())?;
    Ok(next)
}

/// The Sandbox row whose update parks the Agents.
#[doc(hidden)]
// formal: no decision — Name the Sandbox, its owner and the running update.
pub fn updating_sandbox(sandbox: &Sandbox, lease: &ActiveOpLease) -> Result<Document, ApplyError> {
    Ok(doc! {
        "_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(),
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_fence": signed(lease.op_fence, "Sandbox fence").map_err(corrupt)?,
        "op_lease.op_kind": "update_sandbox_image",
        "op_lease.phase": "executing",
    })
}

impl CoreStore {
    /// Admit a Pause and park its Agents in the transaction of this scope.
    // formal: blocked — Read the Sandbox, number its Pause, then stage every participant. An unstaged Pause is a conflict. | MongoDB driver and async function | No choice here. The row is judged by the owner of the operations and the Agents by stage_pause_cohort. | retained_admission::an_unanswered_read_admits_nothing
    pub async fn admit_retained_pause<'session, S, L, C>(
        &self,
        store: &S,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: RetainedPause<'_, C>,
        admitted_at_ms: Option<i64>,
        calls: &PauseAdmissionCalls<S, L, C>,
    ) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
        let parent = scope
            .find_one(
                &self.sandboxes(),
                doc! {"_id": expected.id.as_str(), "owner": expected.owner.as_str()},
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        (calls.steps.validate)(&parent, expected, AdmissionRequest::Pause)?;
        let next = NextOperation {
            kind: MajorOpKind::PauseSandbox,
            id: request.operation_id,
            member: request.owner_member,
            admitted_at_ms,
        };
        let lease = (calls.steps.successor)(store, &parent, next).await?;
        let PauseCohortStage::Staged(session, pausing) = self
            .stage_pause_cohort(store, scope, (expected, &parent), request, &lease, calls)
            .await?
        else {
            return Err(conflict());
        };
        Ok((session, pausing, lease))
    }

    /// Park the Agents of a Sandbox and write its Pause. A busy answer leaves
    /// every row as it was.
    // formal: blocked — Judge the Agents in their stored order, publish those with segments, write the Sandbox, then fence every parked Agent. | MongoDB transaction | Decided by sandbox_transactions::retained_admission_rules::quiet_pause_step, sandbox_transactions::retained_admission_rules::pause_accepts_cohort and sandbox_transactions::retained_admission_rules::parking_step. | retained_admission::an_unanswered_read_admits_nothing
    pub async fn stage_pause_cohort<'session, S, L, C>(
        &self,
        store: &S,
        mut scope: TransactionScope<'session>,
        (expected, parent): (&Sandbox, &Document),
        request: RetainedPause<'_, C>,
        lease: &ActiveOpLease,
        calls: &PauseAdmissionCalls<S, L, C>,
    ) -> Result<PauseCohortStage<'session>, ApplyError> {
        // A durable command can commit a terminal refusal only before any child has been parked.
        if self
            .pending_legacy_reuse(&expected.id, scope.session())
            .await
            .map_err(ApplyError::Driver)?
        {
            return Ok(PauseCohortStage::Held(CreditHold::Busy));
        }
        verify_pause_profile_roster(
            &mut scope,
            &self.workspaces(),
            &self.agents(),
            &expected.id,
            &expected.owner,
            calls.read_workspace,
            calls.agents.read_agent,
        )
        .await?;
        let rows = retained_agents(&mut scope, &self.agents(), live_agents(expected)).await?;
        let agents = rows
            .iter()
            .map(calls.agents.read_agent)
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        if let RetainedPauseCause::CreditStop(credit) = &request.cause {
            if let Some(hold) =
                (calls.hold_credit)(store, &mut scope, expected, &agents, credit).await?
            {
                return Ok(PauseCohortStage::Held(hold));
            }
        }
        require_quiet_agents(pause_reason(&request.cause), &agents)?;
        let at = request.at;
        let mut parked = Vec::with_capacity(rows.len());
        for (row, previous) in rows.iter().zip(&agents) {
            let Some(change) = paused_change(expected, previous, at)? else {
                continue;
            };
            let agent = ParkedAgent {
                row,
                previous,
                change,
            };
            let publication = RetainedAgentPublication::PauseAdmission;
            self.publish_parked_agent(
                store,
                &mut scope,
                lease,
                (&agent, at),
                publication,
                &calls.agents,
            )
            .await?;
            parked.push(agent);
        }
        let session = scope.release();
        let pausing =
            stage_pausing_sandbox(store, session, (expected, parent), request, lease, calls)
                .await?;
        for agent in &parked {
            let change = agent.change(at);
            let agent_fence = self
                .fence_retained_agent(store, session, agent.row, change, lease, &calls.agents)
                .await?;
            if let Some(cutoff) = interrupted_turn(agent.previous, &agent.change.logs, at)? {
                let turn = InterruptedTurn {
                    pause: lease,
                    previous: agent.previous,
                    agent_fence,
                    cutoff: &cutoff,
                };
                (calls.settle_turn)(store, session, turn).await?;
            }
        }
        Ok(PauseCohortStage::Staged(session, pausing))
    }

    /// Publish an Agent whose log has segments before its Sandbox is written.
    // formal: blocked — Leave an Agent without segments to the fence after the Sandbox. | MongoDB transaction | Decided by sandbox_transactions::retained_agents::rules::publishes_after_scope. | retained_admission::an_unanswered_read_admits_nothing
    async fn publish_parked_agent<S, L>(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
        lease: &ActiveOpLease,
        (agent, at): (&ParkedAgent<'_>, &str),
        publication: RetainedAgentPublication<'_>,
        calls: &RetainedAgentCalls<S, L>,
    ) -> Result<(), ApplyError> {
        if publishes_after_scope(read_format(agent.row).map_err(ApplyError::Domain)?) {
            return Ok(());
        }
        self.publish_retained_agent(store, scope, lease, agent.change(at), publication, calls)
            .await
    }

    /// Park every idle Agent after the update of its Sandbox was staged. The
    /// caller commits the returned session together with the receipt of the update.
    // formal: blocked — Check the fence and the staged Sandbox, then park each Agent in its stored order. | MongoDB transaction | Decided by sandbox_transactions::retained_admission_rules::update_parking_kind, sandbox_transactions::operation_phase_rules::fence_refusal and sandbox_transactions::retained_admission_rules::update_parks_agent. | retained_admission::another_operation_parks_no_agent
    pub async fn park_idle_update_agents<'session, S, L>(
        &self,
        store: &S,
        mut scope: TransactionScope<'session>,
        sandbox: &Sandbox,
        (lease, at): (&ActiveOpLease, &str),
        read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
        calls: &RetainedAgentCalls<S, L>,
    ) -> Result<&'session mut ClientSession, ApplyError> {
        if !update_parking_kind(lease.op_kind) {
            return Err(conflict());
        }
        let (sandboxes, id) = (self.sandboxes(), sandbox.id.as_str());
        let fence = check_fence(&sandboxes, scope.session(), id, lease.op_fence).await?;
        if fence_refusal::<()>(fence).is_some() {
            return Err(conflict());
        }
        let parent = scope
            .find_one(&sandboxes, updating_sandbox(sandbox, lease)?)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        if read_sandbox(&parent).map_err(ApplyError::Domain)? != *sandbox {
            return Err(conflict());
        }
        let rows = retained_agents(&mut scope, &self.agents(), live_agents(sandbox)).await?;
        let mut parked = Vec::with_capacity(rows.len());
        for row in &rows {
            let previous = (calls.read_agent)(row).map_err(ApplyError::Domain)?;
            let change = updated_change(sandbox, &previous, at)?;
            let agent = ParkedAgent {
                row,
                previous: &previous,
                change,
            };
            let publication = RetainedAgentPublication::UpdateAdmission;
            self.publish_parked_agent(store, &mut scope, lease, (&agent, at), publication, calls)
                .await?;
            let change = agent.change;
            parked.push((row, previous, change));
        }
        let session = scope.release();
        for (row, previous, change) in &parked {
            let change = AgentChange {
                current: previous,
                change,
                at,
            };
            self.fence_retained_agent(store, session, row, change, lease, calls)
                .await?;
        }
        Ok(session)
    }

    /// Admit a Revive beside the receipt of its caller, after the authorization
    /// and the release checks. The caller owns the transaction and every wake
    /// after its commit.
    // formal: blocked — Read the paused row, number its Revive, then stage it. | MongoDB driver and async function | No choice here. The row is judged by the owner of the operations and the Revive by stage_same_image_revive. | retained_admission::a_refused_revive_numbers_no_operation
    pub async fn admit_same_image_revive<S, P: Serialize>(
        &self,
        store: &S,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
        admitted_at_ms: Option<i64>,
        (calls, steps): (&ReviveAdmissionCalls<S, P>, &AdmissionSteps<S>),
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = (calls.read_row)(store, session, expected).await?;
        let next = NextOperation {
            kind: MajorOpKind::ReviveSandbox,
            id: request.operation_id,
            member: request.owner_member,
            admitted_at_ms,
        };
        let lease = (steps.successor)(store, &row, next).await?;
        let next = self
            .stage_same_image_revive(store, session, (expected, &row), request, &lease, calls)
            .await?;
        Ok((next, lease))
    }

    /// Stage the Revive that a command planned. It must be exactly that plan.
    // formal: blocked — Judge the row, stage the Revive of a message and compare it with the plan. | MongoDB transaction and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::revive_publication::rules::planned_revive_matches. | retained_admission::a_refused_row_stages_no_command_revive
    pub async fn stage_command_revive<S, P: Serialize>(
        &self,
        store: &S,
        session: &mut ClientSession,
        (current, row): (&Sandbox, &Document),
        (planned, owner_epoch): (&Sandbox, fn(&Document) -> Result<u64, ApplyError>),
        (calls, steps): (&ReviveAdmissionCalls<S, P>, &AdmissionSteps<S>),
    ) -> Result<(), ApplyError> {
        (steps.validate)(row, current, AdmissionRequest::Revive)?;
        let lease = planned.in_flight_operation().ok_or_else(conflict)?;
        let request = SameImageRevive {
            operation_id: &lease.op_id,
            owner_member: &lease.owner_member,
            owner_epoch: owner_epoch(row)?,
            cause: SandboxReviveCause::AgentMessage,
            at: &planned.updated_at,
            pending_followup_update: None,
        };
        let next = self
            .stage_same_image_revive(store, session, (current, row), request, lease, calls)
            .await?;
        if !planned_revive_matches(&next, planned, |next, planned| next == planned) {
            return Err(conflict());
        }
        Ok(())
    }

    /// Stage a numbered Revive on the image that the Sandbox ran.
    // formal: blocked — Stage the Revive that reviving_sandbox planned. | MongoDB transaction | No choice here. | retained_admission::a_refused_revive_numbers_no_operation
    pub async fn stage_same_image_revive<S, P: Serialize>(
        &self,
        store: &S,
        session: &mut ClientSession,
        (expected, row): (&Sandbox, &Document),
        request: SameImageRevive<'_>,
        lease: &ActiveOpLease,
        calls: &ReviveAdmissionCalls<S, P>,
    ) -> Result<Sandbox, ApplyError> {
        let next = reviving_sandbox(expected, row, &request, lease)?;
        let revive = ReviveCandidate {
            current: expected,
            row,
            next: &next,
            lease,
            owner_epoch: request.owner_epoch,
        };
        self.stage_revive(store, session, revive, calls).await?;
        Ok(next)
    }
}

impl ParkedAgent<'_> {
    // formal: no decision — Borrow the Agent, its change and its time.
    fn change<'a>(&'a self, at: &'a str) -> AgentChange<'a> {
        AgentChange {
            current: self.previous,
            change: &self.change,
            at,
        }
    }
}
