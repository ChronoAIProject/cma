//! Record the Open of a restarting Agent before the runtime gets it, and prove the record after an unknown commit.
use cma_kit_mongo::{record_bson, transactions::is_transient};
use layer2_core::{
    sandbox::{
        store::{AgentControlTarget, AgentRestartDispatch, AgentRestartWork, SandboxStoreError},
        Agent, AgentCleanupDebt, AgentStatus, AgentWorkReceipt, Sandbox, Worktree,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::{AgentOpenRequest, RuntimeOptions};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};

use super::restart_rollback::{number, unavailable};
use crate::{
    agent_control_attempt::{
        lineage_history,
        rules::{attempt_repeats, reported_error},
        BodyError,
    },
    agent_control_lineage::{
        fence::{fence_lineage, FencePurpose},
        matches_retained_runtime,
        snapshot::{load_control_snapshot, ControlSnapshot, LineageReaders},
    },
    agent_log_segments::{
        log_store::SegmentLogStore,
        publication::{request_digest, result_digest, PublicationIdentity},
        read_format,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{
            publish_existing, rules::stored_exactly, AggregateUpdate, PublicationInput,
            PublicationStore, Recorded,
        },
        writer_plan::capacity::AppendCapacity,
    },
    agent_log_storage::legacy_append::carry_integrity_for_revision,
    agent_restart_dispatch::live_restart_expression,
    agent_restart_work::{read_work, valid_open, DISPATCH_FIELD},
    agent_stop_evidence::rules::required_value,
    agent_worker_store::work_claim::rules::next_revision,
    agent_worker_transaction::{
        owner_stop::FenceEffect,
        publication_write::rules::{published_log, PublishedLog},
    },
    conversation_checkpoint_storage::carry_fields,
    sandbox_storage::agent_records::agent_replacement_fields,
    transaction_terminal::{guarded::GuardedTerminal as _, publication::commit_transaction},
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

pub mod rules;
use rules::{
    dispatch_end, dispatch_permitted, dispatch_step, kept_receipts, publication_proved,
    DispatchEnd, DispatchParents, DispatchStep, DispatchTimes,
};

/// The options with which the application starts this Agent.
pub type LaunchOptions = fn(&Agent, &Sandbox, &Worktree) -> RuntimeOptions;

/// What the application adds to the record of an Open.
pub struct DispatchSteps<S> {
    pub readers: LineageReaders,
    pub runtime_options: LaunchOptions,
    pub fence_effect: FenceEffect<S>,
}

/// A record whose commit has no answer, and the time at which it can be read.
pub struct UnconfirmedDispatch {
    agent: Agent,
    publication: Option<Recorded>,
    at: Timestamp,
}

/// What one transaction made of the record.
pub enum DispatchAttempt {
    Recorded(Box<Agent>),
    Again,
    Unconfirmed(Box<UnconfirmedDispatch>),
}

/// The Agent with its recorded Open. An earlier record is not written again.
struct Dispatched {
    agent: Agent,
    publication: Option<Recorded>,
    written: bool,
}

/// Refuse a value that is not exactly the expected one.
// formal: core — Refuse an absent value and every other one as a conflict. | Layer 2 equality of the compared type | The type compares itself. | agent_log_segments::writer_commit::rules::stored_exactly
pub(super) fn unchanged<T: PartialEq>(
    stored: Option<&T>,
    expected: &T,
) -> Result<(), SandboxStoreError> {
    if stored_exactly(stored, expected, <T as PartialEq>::eq) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// End an attempt that its transaction refused: run it again, or report why it was refused.
// formal: core — Run again only after a transient driver error, and report every other one. | MongoDB driver error labels | A domain refusal keeps its value, a driver error its text. Also decided by agent_control_attempt::rules::reported_error. | agent_control_attempt::rules::attempt_repeats
fn refused(error: BodyError) -> Result<DispatchAttempt, SandboxStoreError> {
    if attempt_repeats(&error, is_transient) {
        return Ok(DispatchAttempt::Again);
    }
    Err(reported_error(error, unavailable, unavailable))
}

/// Read the work of the Agent that this worker claimed.
// formal: core — Return the Restart only of the claimed Agent as it was claimed. | MongoDB driver and BSON | A missing Agent is not found. The work is read after the comparison. Also decided by agent_stop_evidence::rules::required_value. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn load_restart_work(
    core: &CoreStore,
    readers: LineageReaders,
    claimed: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    let row = core
        .agents()
        .find_one(doc! {"_id": claimed.id.as_str()})
        .await
        .map_err(unavailable)?;
    let row = required_value(row, SandboxStoreError::NotFound)?;
    unchanged(Some(&(readers.agent)(&row)?), claimed)?;
    read_work(&row, claimed)
}

/// Record the Open in one transaction of this session.
// formal: core — Answer with the record after its commit, run again without one, and read back only a written record without an answer. | MongoDB driver | A refused body is aborted before its error is judged. A commit without an answer and without a time is unavailable. Also decided by agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_dispatch::rules::dispatch_end
pub async fn attempt<S>(
    source: (&S, &CoreStore),
    steps: &DispatchSteps<S>,
    request: &AgentRestartDispatch,
    session: &mut ClientSession,
) -> Result<DispatchAttempt, SandboxStoreError>
where
    S: PublicationStore<Identity = TransactionIdentity>,
{
    let scope = match TransactionScope::start(session).await {
        Ok(scope) => scope,
        Err(error) => return refused(error.into()),
    };
    let dispatched = match record_open(source, steps, request, scope).await {
        Ok(dispatched) => dispatched,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return refused(error);
        }
    };
    let Dispatched {
        agent,
        publication,
        written,
    } = dispatched;
    match dispatch_end(written, commit_transaction(session).await) {
        DispatchEnd::Recorded => Ok(DispatchAttempt::Recorded(Box::new(agent))),
        DispatchEnd::Again => Ok(DispatchAttempt::Again),
        DispatchEnd::Failed(error) => Err(unavailable(error)),
        DispatchEnd::ReadBack(error) => {
            let at = required_value(session.operation_time(), unavailable(error))?;
            let unconfirmed = UnconfirmedDispatch {
                agent,
                publication,
                at,
            };
            Ok(DispatchAttempt::Unconfirmed(Box::new(unconfirmed)))
        }
    }
}

/// Write the Open into the row of its Agent, or find it there, and hold the owner and the parents.
// formal: core — Write a new Open, find the same one under its live lease, and refuse another one. | MongoDB driver and BSON | The Agent and its Restart must be the claimed ones, and the Open must be permitted, before the first write. The owner is held before the parents. Also decided by agent_log_segments::writer_commit::rules::stored_exactly and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_dispatch::rules::dispatch_step
async fn record_open<S>(
    (store, core): (&S, &CoreStore),
    steps: &DispatchSteps<S>,
    request: &AgentRestartDispatch,
    mut scope: TransactionScope<'_>,
) -> Result<Dispatched, BodyError>
where
    S: PublicationStore<Identity = TransactionIdentity>,
{
    let target = AgentControlTarget::from(&request.claimed);
    let current = load_control_snapshot(core, steps.readers, &target, scope.session(), false)
        .await
        .map_err(lineage_history)?;
    unchanged(Some(&current.agent), &request.claimed)?;
    let work = read_work(&current.row, &current.agent)?;
    unchanged(Some(&work), &request.work)?;
    permitted(&current, &work, request, steps.runtime_options)?;
    let recorded = work.dispatched_open.as_ref();
    let equal = <AgentOpenRequest as PartialEq>::eq;
    let dispatched = match dispatch_step(recorded, &request.open, equal) {
        DispatchStep::Refuse => return Err(SandboxStoreError::Conflict.into()),
        DispatchStep::Repeat => {
            let live = scope
                .find_one(&core.agents(), repeated_filter(&current.agent, &work)?)
                .await?;
            required_value(live, SandboxStoreError::Conflict)?;
            Dispatched {
                agent: current.agent.clone(),
                publication: None,
                written: false,
            }
        }
        DispatchStep::Write => write_open((store, core), &mut scope, &current, request).await?,
    };
    let session = scope.release();
    (steps.fence_effect)(store, &current.agent.id, session).await?;
    let marker = work
        .lease
        .effect_keys(current.agent.id.as_str())
        .supervisor_operation_key("restart_dispatch");
    let purpose = FencePurpose::Restart;
    fence_lineage(core, &current, marker.as_str(), purpose, session)
        .await
        .map_err(lineage_history)?;
    Ok(dispatched)
}

/// Report a conflict unless this Open may be sent to these parents at this time.
// formal: core — Permit the Open only of a live Restart on the parents that it left. | Layer 2 aggregates, timestamp decoder and Runtime Wire digest | A Restart without its source is a conflict. Also decided by agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_dispatch::rules::dispatch_permitted
fn permitted(
    current: &ControlSnapshot,
    work: &AgentRestartWork,
    request: &AgentRestartDispatch,
    runtime_options: LaunchOptions,
) -> Result<(), SandboxStoreError> {
    let (agent, sandbox, worktree) = (&current.agent, &current.sandbox, &current.worktree);
    let conflict = || SandboxStoreError::Conflict;
    let source = required_value(work.acceptance.source.as_ref(), conflict())?;
    let times = DispatchTimes {
        updated: seconds_from_rfc3339(&agent.updated_at),
        dispatched: seconds_from_rfc3339(&request.dispatched_at),
    };
    let parents = DispatchParents {
        sandbox: sandbox.status,
        operation: sandbox.operation_lease(),
        capture: sandbox.lifecycle.checkpoint_capture.as_ref(),
        delivered: sandbox.credential.delivered,
        workspace: current.workspace.status,
        worktree_revision: worktree.revision,
        source_revision: source.worktree_revision,
    };
    let open = &request.open;
    if dispatch_permitted(
        &work.lease.observe(),
        times,
        &parents,
        || valid_open(agent, &work.acceptance, open),
        || open.options == runtime_options(agent, sandbox, worktree),
        || matches_retained_runtime(sandbox, source.runtime()),
        || agent.validate_prerequisites(worktree).is_ok(),
    ) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: blocked — Name the restarting Agent under the live lease of its Restart. | BSON and MongoDB filter | The whole lease is compared, and its end with the clock of the server. | restart_dispatch_record::a_recorded_open_is_used_again_without_a_write
fn repeated_filter(agent: &Agent, work: &AgentRestartWork) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": agent.id.as_str(),
        "status": AgentStatus::Restarting.as_str(),
        "op_lease": record_bson(&work.lease).map_err(SandboxStoreError::Corrupt)?,
        "$expr": live_restart_expression(),
    })
}

/// Whether each receipt is of a process effect, in the order of the receipts.
// formal: blocked — Ask Layer 2 for each receipt whether its effect opens or closes a process. | layer2_core::sandbox::AgentWorkReceipt::is_process_effect | The named test passes all six effects through it and through the choice of the receipts that stay. | restart_dispatch_record::only_an_open_and_a_close_leave_the_receipts
fn process_effects(receipts: &[AgentWorkReceipt]) -> Vec<bool> {
    receipts
        .iter()
        .map(AgentWorkReceipt::is_process_effect)
        .collect()
}

/// The Agent at its next revision, whose only unresolved process effect is this Open.
// formal: core — Give the Agent the next revision. | Layer 2 Agent | A full revision is a conflict. The receipts of earlier process effects end, and the Open becomes a debt. Also decided by agent_control_transaction::restart_dispatch::rules::kept_receipts. | agent_worker_store::work_claim::rules::next_revision
fn opening(agent: &Agent, request: &AgentRestartDispatch) -> Result<Agent, SandboxStoreError> {
    let mut next = agent.clone();
    let revision = next_revision(next.revision);
    next.revision = revision.ok_or(SandboxStoreError::Conflict)?;
    next.updated_at.clone_from(&request.dispatched_at);
    let receipts = &agent.work.receipts;
    let kept = kept_receipts(&process_effects(receipts));
    next.work.receipts = kept.iter().map(|&at| receipts[at].clone()).collect();
    let open = &request.open;
    let debt = AgentCleanupDebt::open(open.operation_id.clone(), open.request_sha256.clone());
    next.work.cleanup_debt.push(debt);
    Ok(next)
}

// formal: blocked — Encode the Agent with its Open, and name the row that it replaces. | BSON and MongoDB filter | The row must still have the revision, the log position and the live lease, and no record of an Open, no channel cleanup and no channel seal. | restart_dispatch_record::a_new_open_is_recorded_with_its_agent
fn opened_row(
    current: &ControlSnapshot,
    next: &Agent,
    request: &AgentRestartDispatch,
) -> Result<AggregateUpdate, SandboxStoreError> {
    let agent = &current.agent;
    let mut fields = agent_replacement_fields(next)?;
    fields.insert(
        DISPATCH_FIELD,
        record_bson(&request.open).map_err(SandboxStoreError::Corrupt)?,
    );
    carry_fields(&current.row, agent, next, &mut fields)?;
    let revision = number(agent.revision, "Agent revision")?;
    let sequence = number(next.conversation.last_seq, "Agent log sequence")?;
    let filter = doc! {
        "_id": next.id.as_str(),
        "revision": revision,
        "last_seq": sequence,
        "record.conversation.last_seq": sequence,
        "status": AgentStatus::Restarting.as_str(),
        "op_lease": record_bson(&request.work.lease).map_err(SandboxStoreError::Corrupt)?,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
        (DISPATCH_FIELD): {"$exists": false},
        "$expr": live_restart_expression(),
    };
    Ok(AggregateUpdate { filter, fields })
}

/// Write the Agent with its Open in the format of its log. No log entry is written.
// formal: core — Write the Open as the format of the log asks for. | MongoDB driver, BSON and SHA-256 | A legacy row that no longer matches is a conflict. A segmented log records the publication under the dispatch of this Restart. Also decided by worktrees::rules::cas_matched_one. | agent_worker_transaction::publication_write::rules::published_log
async fn write_open<S>(
    (store, core): (&S, &CoreStore),
    scope: &mut TransactionScope<'_>,
    current: &ControlSnapshot,
    request: &AgentRestartDispatch,
) -> Result<Dispatched, BodyError>
where
    S: PublicationStore<Identity = TransactionIdentity>,
{
    let next = opening(&current.agent, request)?;
    let update = opened_row(current, &next, request)?;
    let segmented = read_format(&current.row)?.is_some();
    let publication = if let PublishedLog::Legacy = published_log::<()>(None, segmented) {
        let AggregateUpdate {
            mut filter,
            mut fields,
        } = update;
        filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        carry_integrity_for_revision(&current.row, &current.agent, &next, &mut fields)?;
        let written = scope
            .update_one(&core.agents(), filter, doc! {"$set": fields})
            .await?;
        if !cas_matched_one(written.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        None
    } else {
        let identity = PublicationIdentity {
            key: format!("{}:dispatch", request.work.acceptance.operation_id),
            fingerprint: request_digest(&request.open)?,
            appended_at: request.dispatched_at.clone(),
        };
        let input = PublicationInput {
            operation: &identity,
            current: &current.agent,
            next: &next,
            logs: &[],
            capacity: AppendCapacity::Normal,
            result_digest: result_digest(&next)?,
        };
        Some(publish_existing(store, scope, input, update).await?)
    };
    Ok(Dispatched {
        agent: next,
        publication,
        written: true,
    })
}

/// Look for a record without an answer in one snapshot at its own time.
// formal: core — Confirm the record only with its Agent, its accepted Restart, its Open and its publication. | MongoDB driver and BSON | A missing Agent is not found, and every difference is a conflict. Also decided by agent_log_segments::writer_commit::rules::stored_exactly and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_dispatch::rules::publication_proved
pub async fn read_back<S: SegmentLogStore>(
    (store, core): (&S, &CoreStore),
    readers: LineageReaders,
    request: &AgentRestartDispatch,
    unconfirmed: UnconfirmedDispatch,
) -> Result<Agent, SandboxStoreError> {
    let mut session = store
        .client()
        .start_session()
        .snapshot(true)
        .snapshot_time(unconfirmed.at)
        .await
        .map_err(unavailable)?;
    let row = core
        .agents()
        .find_one(doc! {"_id": unconfirmed.agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?;
    let row = required_value(row, SandboxStoreError::NotFound)?;
    let agent = (readers.agent)(&row)?;
    let observed = read_work(&row, &agent)?;
    unchanged(Some(&agent), &unconfirmed.agent)?;
    unchanged(Some(&observed.acceptance), &request.work.acceptance)?;
    unchanged(observed.dispatched_open.as_ref(), &request.open)?;
    let found = match &unconfirmed.publication {
        Some(publication) => Some(publication.matches(store, &mut session).await?),
        None => None,
    };
    if !publication_proved(found) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(agent)
}
